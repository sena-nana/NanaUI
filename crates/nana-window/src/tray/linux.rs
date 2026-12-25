use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_lite::stream::StreamExt;
use zbus::interface;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str, Structure, Value};

use super::{
    Tray, TrayAttention, decode_png_rgba, rgba_to_sni_argb32, select_tray_icon_bytes,
    summarize_menu_entries,
};
use crate::session_bus;

const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const WATCHER_SERVICE: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

static ITEM_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct SniSnapshot {
    id: String,
    tray: Tray,
    revision: u32,
    pixmap: Option<(i32, i32, Vec<u8>)>,
    menu_entries: Vec<DbusMenuItem>,
}

#[derive(Clone)]
struct DbusMenuItem {
    id: i32,
    command_id: Option<u32>,
    label: String,
    is_separator: bool,
    enabled: bool,
    check_state: Option<bool>,
    children: Vec<DbusMenuItem>,
}

/// The item as it is served on the shared session bus.
struct Installed {
    connection: zbus::Connection,
    /// The well-known name the watcher and panels know the item by.
    name: String,
    shared: Arc<Mutex<SniSnapshot>>,
    /// Registers the item again when a panel's watcher (re)starts.
    _watcher: zbus::Task<()>,
}

static STATE: Mutex<Option<Installed>> = Mutex::new(None);

const TIMED_OUT: &str = "the session D-Bus did not answer in time";

pub(super) fn install(tray: &Tray) -> Result<(), String> {
    let mut state = STATE
        .lock()
        .map_err(|_| "tray state lock poisoned".to_string())?;
    if let Some(installed) = state
        .as_ref()
        .filter(|installed| !installed.connection.is_closed())
    {
        return session_bus::block(update_snapshot(installed, tray.clone()))
            .unwrap_or_else(|| Err(TIMED_OUT.into()));
    }
    *state = None;

    let id = format!(
        "nana-tray-{}-{}",
        std::process::id(),
        ITEM_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let name = format!("org.kde.StatusNotifierItem-{id}");
    let shared = Arc::new(Mutex::new(build_snapshot(id, tray.clone(), 1)?));
    let result =
        session_bus::block(serve(name.clone(), shared)).unwrap_or_else(|| Err(TIMED_OUT.into()));
    match result {
        Ok(installed) => {
            *state = Some(installed);
            Ok(())
        }
        Err(reason) => {
            // Whatever step it stopped at, leave nothing served.
            session_bus::block(async {
                if let Ok(connection) = session_bus::connection().await {
                    withdraw(&connection, &name).await;
                }
            });
            Err(reason)
        }
    }
}

pub(super) fn set_attention(attention: TrayAttention) -> bool {
    let Ok(state) = STATE.lock() else {
        return false;
    };
    let Some(installed) = state.as_ref() else {
        return false;
    };
    session_bus::block(update_attention(installed, attention)).unwrap_or(false)
}

pub(super) fn installed() -> Option<(String, Vec<String>)> {
    let state = STATE.lock().ok()?;
    let snap = state.as_ref()?.shared.lock().ok()?;
    Some((
        snap.tray.tooltip.clone(),
        summarize_menu_entries(&snap.tray.menu),
    ))
}

pub(super) fn remove() {
    let Ok(mut state) = STATE.lock() else {
        return;
    };
    if let Some(installed) = state.take() {
        session_bus::block(withdraw(&installed.connection, &installed.name));
    }
}

fn build_snapshot(id: String, tray: Tray, revision: u32) -> Result<SniSnapshot, String> {
    // Panel backgrounds on GNOME/KDE are usually dark unless overridden;
    // select light glyph when explicit variant or template mask exists.
    let light_panel = false;
    let selected = select_tray_icon_bytes(&tray, light_panel);
    let pixmap = if selected.is_empty() {
        None
    } else {
        let (w, h, rgba) = decode_png_rgba(selected.as_ref())
            .ok_or_else(|| "invalid tray PNG icon bytes".to_string())?;
        Some((w as i32, h as i32, rgba_to_sni_argb32(&rgba)))
    };
    let mut next_id = 1i32;
    let menu_entries = convert_menu_entries(&tray.menu, &mut next_id);
    Ok(SniSnapshot {
        id,
        tray,
        revision,
        pixmap,
        menu_entries,
    })
}

fn convert_menu_entries(entries: &[crate::MenuEntry], next_id: &mut i32) -> Vec<DbusMenuItem> {
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let node_id = *next_id;
        *next_id = next_id.saturating_add(1);
        match entry {
            crate::MenuEntry::Separator => out.push(DbusMenuItem {
                id: node_id,
                command_id: None,
                label: String::new(),
                is_separator: true,
                enabled: true,
                check_state: None,
                children: Vec::new(),
            }),
            crate::MenuEntry::Item {
                id,
                label,
                enabled,
                checked,
                ..
            } => out.push(DbusMenuItem {
                id: node_id,
                command_id: Some(*id),
                label: label.clone(),
                is_separator: false,
                enabled: *enabled,
                check_state: Some(*checked),
                children: Vec::new(),
            }),
            crate::MenuEntry::Submenu(menu) => {
                let children = convert_menu_entries(&menu.entries, next_id);
                out.push(DbusMenuItem {
                    id: node_id,
                    command_id: None,
                    label: menu.title.clone(),
                    is_separator: false,
                    enabled: true,
                    check_state: None,
                    children,
                });
            }
        }
    }
    out
}

fn find_item(items: &[DbusMenuItem], target_id: i32) -> Option<&DbusMenuItem> {
    for item in items {
        if item.id == target_id {
            return Some(item);
        }
        if let Some(found) = find_item(&item.children, target_id) {
            return Some(found);
        }
    }
    None
}

fn item_properties(item: &DbusMenuItem, filter: &[String]) -> HashMap<String, OwnedValue> {
    let want = |name: &str| filter.is_empty() || filter.iter().any(|key| key == name);
    let mut map = HashMap::new();
    if item.is_separator {
        if want("type") {
            map.insert("type".to_owned(), OwnedValue::from(Str::from("separator")));
        }
        if want("visible") {
            map.insert("visible".to_owned(), OwnedValue::from(true));
        }
        return map;
    }
    if want("label") {
        map.insert(
            "label".to_owned(),
            OwnedValue::from(Str::from(item.label.as_str())),
        );
    }
    if want("enabled") {
        map.insert("enabled".to_owned(), OwnedValue::from(item.enabled));
    }
    if want("visible") {
        map.insert("visible".to_owned(), OwnedValue::from(true));
    }
    if !item.children.is_empty() && want("children-display") {
        map.insert(
            "children-display".to_owned(),
            OwnedValue::from(Str::from("submenu")),
        );
    }
    if let Some(checked) = item.check_state {
        if want("toggle-type") {
            map.insert(
                "toggle-type".to_owned(),
                OwnedValue::from(Str::from("checkmark")),
            );
        }
        if want("toggle-state") {
            map.insert(
                "toggle-state".to_owned(),
                OwnedValue::from(if checked { 1i32 } else { 0i32 }),
            );
        }
    }
    map
}

fn menu_node_to_owned_value(
    item: &DbusMenuItem,
    remaining_depth: i32,
    filter: &[String],
) -> OwnedValue {
    let props = item_properties(item, filter);
    let children: Vec<OwnedValue> = if remaining_depth == 0 {
        Vec::new()
    } else {
        let next_depth = if remaining_depth < 0 {
            -1
        } else {
            remaining_depth - 1
        };
        item.children
            .iter()
            .map(|child| menu_node_to_owned_value(child, next_depth, filter))
            .collect()
    };
    let structure = Structure::from((item.id, props, children));
    Value::Structure(structure)
        .try_to_owned()
        .unwrap_or_else(|_| OwnedValue::from(0i32))
}

struct StatusNotifierItemIface {
    shared: Arc<Mutex<SniSnapshot>>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl StatusNotifierItemIface {
    #[zbus(property)]
    async fn category(&self) -> &'static str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    async fn id(&self) -> String {
        self.shared
            .lock()
            .map(|s| s.id.clone())
            .unwrap_or_else(|_| "nana-tray".into())
    }

    #[zbus(property)]
    async fn title(&self) -> String {
        self.shared
            .lock()
            .map(|s| s.tray.tooltip.clone())
            .unwrap_or_default()
    }

    #[zbus(property)]
    async fn status(&self) -> &'static str {
        self.shared
            .lock()
            .map(|s| s.tray.attention.as_sni_status())
            .unwrap_or("Active")
    }

    #[zbus(property)]
    async fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    async fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.shared
            .lock()
            .ok()
            .and_then(|s| s.pixmap.clone())
            .into_iter()
            .collect()
    }

    #[zbus(property)]
    async fn attention_icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    async fn attention_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.shared
            .lock()
            .ok()
            .filter(|s| matches!(s.tray.attention, TrayAttention::NeedsAttention))
            .and_then(|s| s.pixmap.clone())
            .into_iter()
            .collect()
    }

    #[zbus(property)]
    async fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        let title = self
            .shared
            .lock()
            .map(|s| s.tray.tooltip.clone())
            .unwrap_or_default();
        (String::new(), Vec::new(), title, String::new())
    }

    #[zbus(property)]
    async fn item_is_menu(&self) -> bool {
        self.shared
            .lock()
            .map(|s| s.tray.primary.is_none())
            .unwrap_or(true)
    }

    #[zbus(property)]
    async fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).expect("valid static menu path")
    }

    async fn activate(&self, _x: i32, _y: i32) {
        let primary = self.shared.lock().ok().and_then(|s| s.tray.primary);
        if let Some(id) = primary {
            crate::menu::push_activation(id);
            super::notify();
        }
    }

    async fn secondary_activate(&self, _x: i32, _y: i32) {}

    async fn context_menu(&self, _x: i32, _y: i32) {}

    async fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(signal)]
    async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
}

struct DbusMenuIface {
    shared: Arc<Mutex<SniSnapshot>>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl DbusMenuIface {
    #[zbus(property)]
    async fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    async fn text_direction(&self) -> &'static str {
        "ltr"
    }

    #[zbus(property)]
    async fn status(&self) -> &'static str {
        "normal"
    }

    async fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) {
        let Ok(snap) = self.shared.lock() else {
            return (0, (parent_id, HashMap::new(), Vec::new()));
        };
        let (root_id, props, children_slice): (i32, HashMap<String, OwnedValue>, &[DbusMenuItem]) =
            if parent_id == 0 {
                let mut root_props = HashMap::new();
                if !snap.menu_entries.is_empty() {
                    root_props.insert(
                        "children-display".to_owned(),
                        OwnedValue::from(Str::from("submenu")),
                    );
                }
                (0, root_props, &snap.menu_entries)
            } else if let Some(item) = find_item(&snap.menu_entries, parent_id) {
                (
                    item.id,
                    item_properties(item, &property_names),
                    &item.children,
                )
            } else {
                (parent_id, HashMap::new(), &[])
            };
        let child_values = if recursion_depth == 0 {
            Vec::new()
        } else {
            let next_depth = if recursion_depth < 0 {
                -1
            } else {
                recursion_depth - 1
            };
            children_slice
                .iter()
                .map(|child| menu_node_to_owned_value(child, next_depth, &property_names))
                .collect()
        };
        (snap.revision, (root_id, props, child_values))
    }

    async fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let Ok(snap) = self.shared.lock() else {
            return Vec::new();
        };
        ids.into_iter()
            .filter_map(|id| {
                find_item(&snap.menu_entries, id)
                    .map(|item| (id, item_properties(item, &property_names)))
            })
            .collect()
    }

    async fn get_property(&self, id: i32, name: &str) -> OwnedValue {
        let Ok(snap) = self.shared.lock() else {
            return OwnedValue::from(Str::from(""));
        };
        let filter = vec![name.to_owned()];
        find_item(&snap.menu_entries, id)
            .and_then(|item| item_properties(item, &filter).remove(name))
            .unwrap_or_else(|| OwnedValue::from(Str::from("")))
    }

    async fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        if event_id == "clicked"
            && let Ok(snap) = self.shared.lock()
            && let Some(item) = find_item(&snap.menu_entries, id)
            && let Some(command_id) = item.command_id
        {
            drop(snap);
            crate::menu::push_activation(command_id);
            super::notify();
        }
    }

    async fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        let mut unknown = Vec::new();
        for (id, event_id, _, _) in events {
            let mut matched = false;
            if let Ok(snap) = self.shared.lock()
                && let Some(item) = find_item(&snap.menu_entries, id)
            {
                matched = true;
                if event_id == "clicked"
                    && let Some(command_id) = item.command_id
                {
                    drop(snap);
                    crate::menu::push_activation(command_id);
                    super::notify();
                }
            }
            if !matched {
                unknown.push(id);
            }
        }
        unknown
    }

    async fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    async fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

/// Serve the item and its menu, take its name and register it.
async fn serve(name: String, shared: Arc<Mutex<SniSnapshot>>) -> Result<Installed, String> {
    let failed = |step: &'static str| move |error: zbus::Error| format!("{step} failed: {error}");
    let connection = session_bus::connection()
        .await
        .map_err(|error| format!("session D-Bus unavailable: {error}"))?;
    // Followed from before the question, so a watcher that restarts in between
    // is seen.
    let mut watchers = session_bus::owner_changes(&connection, WATCHER_SERVICE)
        .await
        .map_err(failed("following StatusNotifierWatcher"))?;
    let present = zbus::fdo::DBusProxy::new(&connection)
        .await
        .map_err(failed("org.freedesktop.DBus proxy"))?
        .name_has_owner(
            WATCHER_SERVICE
                .try_into()
                .map_err(|error| format!("invalid watcher bus name: {error}"))?,
        )
        .await
        .map_err(|error| format!("StatusNotifierWatcher lookup failed: {error}"))?;
    if !present {
        return Err("StatusNotifierWatcher is unavailable on session D-Bus".into());
    }
    let objects = connection.object_server();
    objects
        .at(
            SNI_PATH,
            StatusNotifierItemIface {
                shared: Arc::clone(&shared),
            },
        )
        .await
        .map_err(failed("serving the tray item"))?;
    objects
        .at(
            MENU_PATH,
            DbusMenuIface {
                shared: Arc::clone(&shared),
            },
        )
        .await
        .map_err(failed("serving the tray menu"))?;
    connection
        .request_name(name.as_str())
        .await
        .map_err(failed("taking the tray item's name"))?;
    register(&connection, &name)
        .await
        .map_err(failed("RegisterStatusNotifierItem"))?;
    let watcher = session_bus::spawn(
        &connection,
        {
            let (connection, name) = (connection.clone(), name.clone());
            async move {
                while let Some(change) = watchers.next().await {
                    if change.present {
                        // A watcher that refuses is not worth stopping for: the next one may accept.
                        let _ = register(&connection, &name).await;
                    }
                }
            }
        },
        "nana tray watcher",
    );
    Ok(Installed {
        connection,
        name,
        shared,
        _watcher: watcher,
    })
}

async fn register(connection: &zbus::Connection, name: &str) -> zbus::Result<()> {
    connection
        .call_method(
            Some(WATCHER_SERVICE),
            WATCHER_PATH,
            Some(WATCHER_SERVICE),
            "RegisterStatusNotifierItem",
            &(name,),
        )
        .await
        .map(|_| ())
}

/// Give up the item's name, which is how a watcher learns the item is gone,
/// and stop serving it.
async fn withdraw(connection: &zbus::Connection, name: &str) {
    let _ = connection.release_name(name).await;
    let objects = connection.object_server();
    let _ = objects.remove::<StatusNotifierItemIface, _>(SNI_PATH).await;
    let _ = objects.remove::<DbusMenuIface, _>(MENU_PATH).await;
}

async fn update_snapshot(installed: &Installed, tray: Tray) -> Result<(), String> {
    let (shared, conn) = (&installed.shared, &installed.connection);
    let (id, next_rev, status_str) = {
        let guard = shared
            .lock()
            .map_err(|_| "tray state lock poisoned".to_string())?;
        (
            guard.id.clone(),
            guard.revision.saturating_add(1),
            tray.attention.as_sni_status(),
        )
    };
    let next = build_snapshot(id, tray, next_rev)?;
    if let Ok(mut guard) = shared.lock() {
        *guard = next;
    }
    if let Ok(sni_iface) = conn
        .object_server()
        .interface::<_, StatusNotifierItemIface>(SNI_PATH)
        .await
    {
        let emitter = sni_iface.signal_emitter();
        let _ = StatusNotifierItemIface::new_icon(emitter).await;
        let _ = StatusNotifierItemIface::new_title(emitter).await;
        let _ = StatusNotifierItemIface::new_tool_tip(emitter).await;
        let _ = StatusNotifierItemIface::new_status(emitter, status_str).await;
    }
    if let Ok(menu_iface) = conn
        .object_server()
        .interface::<_, DbusMenuIface>(MENU_PATH)
        .await
    {
        let _ = DbusMenuIface::layout_updated(menu_iface.signal_emitter(), next_rev, 0).await;
    }
    Ok(())
}

async fn update_attention(installed: &Installed, attention: TrayAttention) -> bool {
    let (shared, conn) = (&installed.shared, &installed.connection);
    if let Ok(mut guard) = shared.lock() {
        guard.tray.attention = attention;
    } else {
        return false;
    }
    if let Ok(sni_iface) = conn
        .object_server()
        .interface::<_, StatusNotifierItemIface>(SNI_PATH)
        .await
    {
        let _ = StatusNotifierItemIface::new_status(
            sni_iface.signal_emitter(),
            attention.as_sni_status(),
        )
        .await;
    }
    true
}
