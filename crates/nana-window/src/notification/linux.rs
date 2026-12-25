use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_lite::future;
use futures_lite::stream::{Stream, StreamExt};
use zbus::zvariant::{OwnedValue, Str, Structure, Value};

use super::{
    EventHub, NotificationBackendKind, NotificationDismissReason, NotificationError,
    NotificationEvent, NotificationOutcome, NotificationPermission, NotificationRequest,
    NotificationSupport, decode_png_freedesktop_image_data, timeout_to_freedesktop_ms,
};
use crate::session_bus::{self, OwnerChange};

const NOTIF_SERVICE: &str = "org.freedesktop.Notifications";
const NOTIF_PATH: &str = "/org/freedesktop/Notifications";
const NOTIF_IFACE: &str = "org.freedesktop.Notifications";

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TrackedIds {
    /// Logical string id -> active freedesktop numeric id.
    by_logical: HashMap<String, u32>,
    /// Freedesktop numeric id -> logical string id.
    by_native: HashMap<u32, String>,
}

impl TrackedIds {
    fn new() -> Self {
        Self {
            by_logical: HashMap::new(),
            by_native: HashMap::new(),
        }
    }

    fn record(&mut self, logical: &str, native: u32) -> bool {
        let replaced = if let Some(prev) = self.by_logical.insert(logical.to_owned(), native) {
            if prev != native {
                self.by_native.remove(&prev);
            }
            true
        } else {
            false
        };
        self.by_native.insert(native, logical.to_owned());
        replaced
    }

    fn remove_by_native(&mut self, native: u32) -> Option<String> {
        let logical = self.by_native.remove(&native)?;
        if self.by_logical.get(&logical) == Some(&native) {
            self.by_logical.remove(&logical);
        }
        Some(logical)
    }

    /// Forget everything; the logical ids that were shown.
    fn take_all(&mut self) -> Vec<String> {
        self.by_native.clear();
        self.by_logical
            .drain()
            .map(|(logical, _)| logical)
            .collect()
    }

    fn remove_by_logical(&mut self, logical: &str) -> Option<u32> {
        let native = self.by_logical.remove(logical)?;
        self.by_native.remove(&native);
        Some(native)
    }
}

pub(super) struct LinuxNotificationBackend {
    hub: Arc<EventHub>,
    tracked: Arc<Mutex<TrackedIds>>,
    /// Follows the server's signals, from before the first notification.
    follower: Mutex<Option<(zbus::Connection, zbus::Task<()>)>>,
}

impl LinuxNotificationBackend {
    pub(super) fn new(hub: Arc<EventHub>) -> Self {
        Self {
            hub,
            tracked: Arc::new(Mutex::new(TrackedIds::new())),
            follower: Mutex::new(None),
        }
    }

    pub(super) fn support(&self) -> NotificationSupport {
        match probe_capabilities() {
            Ok(caps) => NotificationSupport {
                backend: NotificationBackendKind::FreedesktopNotifications,
                permission: NotificationPermission::Granted,
                supports_actions: caps.iter().any(|c| c == "actions"),
                supports_replace: true,
                supports_images: caps
                    .iter()
                    .any(|c| c == "body-images" || c == "icon-static" || c == "persistence"),
                unavailable_reason: None,
            },
            Err(reason) => NotificationSupport {
                backend: NotificationBackendKind::Unavailable,
                permission: NotificationPermission::Unsupported,
                supports_actions: false,
                supports_replace: false,
                supports_images: false,
                unavailable_reason: Some(reason),
            },
        }
    }

    pub(super) fn request_permission(&self) -> Result<NotificationPermission, NotificationError> {
        match self.support().backend {
            NotificationBackendKind::Unavailable => Err(NotificationError::Unavailable(
                "org.freedesktop.Notifications is unavailable".into(),
            )),
            _ => Ok(NotificationPermission::Granted),
        }
    }

    pub(super) fn present(
        &self,
        request: NotificationRequest,
    ) -> Result<NotificationOutcome, NotificationError> {
        let logical_id = request
            .tag
            .clone()
            .unwrap_or_else(|| format!("nana-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed)));
        self.send(&logical_id, request)
    }

    pub(super) fn update(
        &self,
        id: &str,
        request: NotificationRequest,
    ) -> Result<NotificationOutcome, NotificationError> {
        self.send(id, request)
    }

    pub(super) fn withdraw(&self, id: &str) -> Result<(), NotificationError> {
        let native_id = self
            .tracked
            .lock()
            .ok()
            .and_then(|mut map| map.remove_by_logical(id));
        let Some(native_id) = native_id else {
            return Ok(());
        };
        call(async move { close(&server().await?, native_id).await })
    }

    pub(super) fn clear(&self) -> Result<(), NotificationError> {
        let native_ids: Vec<u32> = self
            .tracked
            .lock()
            .map(|mut map| {
                let ids: Vec<u32> = map.by_native.keys().copied().collect();
                map.by_logical.clear();
                map.by_native.clear();
                ids
            })
            .unwrap_or_default();
        if native_ids.is_empty() {
            return Ok(());
        }
        call(async move {
            let server = server().await?;
            for id in native_ids {
                close(&server, id).await?;
            }
            Ok(())
        })
    }

    /// Subscribe to the server's signals once per connection.
    fn ensure_follower(&self) -> Result<(), NotificationError> {
        let mut follower = self
            .follower
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if follower
            .as_ref()
            .is_some_and(|(connection, _)| !connection.is_closed())
        {
            return Ok(());
        }
        let (hub, tracked) = (Arc::clone(&self.hub), Arc::clone(&self.tracked));
        *follower = Some(call(async move {
            let connection = session_bus::connection().await?;
            let signals = Signals::subscribe(&connection).await?;
            let task = session_bus::spawn(
                &connection,
                signals.follow(hub, tracked),
                "nana notifications",
            );
            Ok((connection, task))
        })?);
        Ok(())
    }

    fn send(
        &self,
        logical_id: &str,
        request: NotificationRequest,
    ) -> Result<NotificationOutcome, NotificationError> {
        self.ensure_follower()?;
        let replaces_id = self
            .tracked
            .lock()
            .ok()
            .and_then(|map| map.by_logical.get(logical_id).copied())
            .unwrap_or(0);

        let image_data = request
            .image_png
            .as_deref()
            .map(decode_png_freedesktop_image_data)
            .transpose()?;

        let native_id = call(async move {
            let proxy = server().await?;

            let app_name = request
                .app_name
                .or_else(|| super::application().map(|application| application.name.clone()))
                .unwrap_or_else(|| "NanaUI".to_owned());
            let app_icon = String::new();
            let mut actions: Vec<String> = Vec::with_capacity(request.actions.len() * 2 + 2);
            actions.push("default".into());
            actions.push("Open".into());
            for act in &request.actions {
                actions.push(act.id.clone());
                actions.push(act.label.clone());
            }

            let mut hints: HashMap<String, OwnedValue> = HashMap::new();
            if request.silent {
                hints.insert("suppress-sound".into(), OwnedValue::from(true));
            }
            if let Some(tag) = request.tag.as_deref() {
                hints.insert("x-kde-origin-name".into(), OwnedValue::from(Str::from(tag)));
            }
            if let Some((w, h, stride, has_alpha, bps, ch, data)) = image_data {
                let structure = Structure::from((w, h, stride, has_alpha, bps, ch, data));
                if let Ok(val) = Value::Structure(structure).try_to_owned() {
                    hints.insert("image-data".into(), val);
                }
            }

            // The body is plain text; a server that reads markup would drop or
            // misread a `<`.
            let capabilities: Vec<String> = proxy
                .call_method("GetCapabilities", &())
                .await?
                .body()
                .deserialize()?;
            let body = if capabilities.iter().any(|c| c == "body-markup") {
                super::escape_xml(&request.body)
            } else {
                request.body
            };

            let expire_timeout = timeout_to_freedesktop_ms(request.timeout);
            let reply = proxy
                .call_method(
                    "Notify",
                    &(
                        app_name,
                        replaces_id,
                        app_icon,
                        request.title,
                        body,
                        actions,
                        hints,
                        expire_timeout,
                    ),
                )
                .await?;
            reply.body().deserialize::<u32>()
        })?;

        let replaced = self
            .tracked
            .lock()
            .map(|mut map| map.record(logical_id, native_id))
            .unwrap_or(replaces_id != 0);

        Ok(NotificationOutcome {
            id: logical_id.to_owned(),
            replaced,
            backend: NotificationBackendKind::FreedesktopNotifications,
        })
    }
}

/// One bounded exchange with the notification server.
fn call<T>(work: impl Future<Output = zbus::Result<T>>) -> Result<T, NotificationError> {
    match session_bus::block(work) {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) if session_bus::is_absent(&error) => Err(NotificationError::Unavailable(
            format!("org.freedesktop.Notifications is unavailable: {error}"),
        )),
        Some(Err(error)) => Err(NotificationError::Platform(error.to_string())),
        None => Err(NotificationError::Unavailable(
            "org.freedesktop.Notifications did not answer in time".into(),
        )),
    }
}

async fn server() -> zbus::Result<zbus::Proxy<'static>> {
    let connection = session_bus::connection().await?;
    session_bus::proxy(&connection, NOTIF_SERVICE, NOTIF_PATH, NOTIF_IFACE).await
}

async fn close(server: &zbus::Proxy<'_>, id: u32) -> zbus::Result<()> {
    server
        .call_method("CloseNotification", &(id,))
        .await
        .map(|_| ())
}

fn probe_capabilities() -> Result<Vec<String>, String> {
    call(async {
        server()
            .await?
            .call_method("GetCapabilities", &())
            .await?
            .body()
            .deserialize::<Vec<String>>()
    })
    .map_err(|error| error.to_string())
}

/// What the server reports, subscribed before anything is shown.
struct Signals {
    actions: zbus::proxy::SignalStream<'static>,
    closed: zbus::proxy::SignalStream<'static>,
    owners: std::pin::Pin<Box<dyn Stream<Item = OwnerChange> + Send>>,
}

impl Signals {
    async fn subscribe(connection: &zbus::Connection) -> zbus::Result<Self> {
        let server = session_bus::proxy(connection, NOTIF_SERVICE, NOTIF_PATH, NOTIF_IFACE).await?;
        Ok(Self {
            actions: server.receive_signal("ActionInvoked").await?,
            closed: server.receive_signal("NotificationClosed").await?,
            owners: Box::pin(session_bus::owner_changes(connection, NOTIF_SERVICE).await?),
        })
    }

    async fn follow(mut self, hub: Arc<EventHub>, tracked: Arc<Mutex<TrackedIds>>) {
        enum Event {
            Action(Option<zbus::Message>),
            Closed(Option<zbus::Message>),
            Owner(Option<OwnerChange>),
        }
        // Servers may broadcast these for every application's notifications;
        // an id this host did not show is not its event.
        let tracked = || {
            tracked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        loop {
            let event = future::or(
                async { Event::Action(self.actions.next().await) },
                future::or(async { Event::Closed(self.closed.next().await) }, async {
                    Event::Owner(self.owners.next().await)
                }),
            )
            .await;
            match event {
                Event::Action(Some(message)) => {
                    let Ok((native, key)) = message.body().deserialize::<(u32, String)>() else {
                        continue;
                    };
                    let Some(id) = tracked().by_native.get(&native).cloned() else {
                        continue;
                    };
                    hub.push(NotificationEvent::Activated {
                        id,
                        action_id: (key != "default" && !key.is_empty()).then_some(key),
                    });
                }
                Event::Closed(Some(message)) => {
                    let Ok((native, reason)) = message.body().deserialize::<(u32, u32)>() else {
                        continue;
                    };
                    let Some(id) = tracked().remove_by_native(native) else {
                        continue;
                    };
                    let reason = match reason {
                        1 => NotificationDismissReason::Expired,
                        2 => NotificationDismissReason::User,
                        3 => NotificationDismissReason::Closed,
                        _ => NotificationDismissReason::Unknown,
                    };
                    hub.push(NotificationEvent::Dismissed { id, reason });
                }
                Event::Owner(Some(change)) => {
                    if change.lost {
                        // The server took its notifications and their numbers
                        // with it; the next one counts from the start.
                        for id in tracked().take_all() {
                            hub.push(NotificationEvent::Dismissed {
                                id,
                                reason: NotificationDismissReason::Unknown,
                            });
                        }
                    }
                }
                Event::Action(None) | Event::Closed(None) | Event::Owner(None) => return,
            }
        }
    }
}
