//! Linux `org.freedesktop.portal.Settings` reader and change listener for
//! `org.freedesktop.appearance` (`reduced-motion` and `high-contrast`).
//!
//! One task on the shared session bus follows the portal. It subscribes before
//! it reads, so no change falls between the two, and reads again whenever the
//! portal (re)starts. The first read of a setting waits a bounded time for it;
//! desktops without a portal answer `None`, and a portal that answers later
//! marks the settings changed, which wakes the host.

use std::sync::Once;
use std::sync::atomic::{AtomicU8, Ordering};

use futures_lite::future;
use futures_lite::stream::StreamExt;
use zbus::zvariant::OwnedValue;

use super::SystemSetting;
use crate::session_bus::{self, OwnerChange};

const PORTAL_SERVICE: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const KEY_REDUCED_MOTION: &str = "reduced-motion";
const KEY_HIGH_CONTRAST: &str = "high-contrast";

/// `0` = unknown/unset, `1` = false, `2` = true.
static REDUCED_MOTION_CACHE: AtomicU8 = AtomicU8::new(0);
static HIGH_CONTRAST_CACHE: AtomicU8 = AtomicU8::new(0);

/// Probe the portal and start the listener once.
pub(super) fn observe() {
    ensure_started();
}

pub(super) fn reduced_motion() -> Option<bool> {
    ensure_started();
    decode_cache(REDUCED_MOTION_CACHE.load(Ordering::Acquire))
}

pub(super) fn high_contrast() -> Option<bool> {
    ensure_started();
    decode_cache(HIGH_CONTRAST_CACHE.load(Ordering::Acquire))
}

fn decode_cache(state: u8) -> Option<bool> {
    match state {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

fn encode_cache(val: Option<bool>) -> u8 {
    match val {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}

fn ensure_started() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // Bounded, so the first window sees the real values without a desktop
        // that has no portal holding it up.
        session_bus::block(async {
            let connection = session_bus::connection().await.ok()?;
            let (ready, first_read) = async_channel::bounded(1);
            let followed = connection.clone();
            session_bus::spawn(
                &connection,
                async move {
                    let _ = follow_portal(&followed, ready).await;
                },
                "nana portal settings",
            )
            .detach();
            first_read.recv().await.ok()
        });
    });
}

/// Record a value read or announced; a different one marks its setting.
fn store(key: &str, value: Option<bool>) {
    let (cache, setting) = match key {
        KEY_REDUCED_MOTION => (&REDUCED_MOTION_CACHE, SystemSetting::ReducedMotion),
        KEY_HIGH_CONTRAST => (&HIGH_CONTRAST_CACHE, SystemSetting::HighContrast),
        _ => return,
    };
    let encoded = encode_cache(value);
    if cache.swap(encoded, Ordering::AcqRel) != encoded {
        super::mark_and_wake(setting);
    }
}

async fn read_settings(portal: &zbus::Proxy<'_>) {
    for key in [KEY_REDUCED_MOTION, KEY_HIGH_CONTRAST] {
        store(key, read_one_bool(portal, key).await);
    }
}

async fn read_one_bool(portal: &zbus::Proxy<'_>, key: &str) -> Option<bool> {
    let reply = portal
        .call_method("ReadOne", &(APPEARANCE_NAMESPACE, key))
        .await
        .ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    parse_portal_appearance_bool(&value)
}

async fn follow_portal(
    connection: &zbus::Connection,
    ready: async_channel::Sender<()>,
) -> zbus::Result<()> {
    enum Event {
        Changed(Option<zbus::Message>),
        Owner(Option<OwnerChange>),
    }
    let portal =
        session_bus::proxy(connection, PORTAL_SERVICE, PORTAL_PATH, SETTINGS_IFACE).await?;
    let mut changes = portal.receive_signal("SettingChanged").await?;
    let mut owners = session_bus::owner_changes(connection, PORTAL_SERVICE).await?;
    read_settings(&portal).await;
    let _ = ready.try_send(());
    loop {
        let event = future::or(async { Event::Changed(changes.next().await) }, async {
            Event::Owner(owners.next().await)
        })
        .await;
        match event {
            Event::Changed(Some(message)) => {
                let body = message.body();
                if let Ok((namespace, key, value)) =
                    body.deserialize::<(String, String, OwnedValue)>()
                    && namespace == APPEARANCE_NAMESPACE
                    && let Some(flag) = parse_portal_appearance_bool(&value)
                {
                    store(&key, Some(flag));
                }
            }
            Event::Owner(Some(change)) if change.present => read_settings(&portal).await,
            Event::Owner(Some(_)) => {}
            Event::Changed(None) | Event::Owner(None) => return Ok(()),
        }
    }
}

fn parse_portal_appearance_bool(val: &OwnedValue) -> Option<bool> {
    if let Ok(num) = u32::try_from(val) {
        return Some(num == 1);
    }
    if let Ok(num) = i32::try_from(val) {
        return Some(num == 1);
    }
    if let Ok(flag) = bool::try_from(val) {
        return Some(flag);
    }
    if let zbus::zvariant::Value::Value(inner) = &**val {
        if let Ok(num) = u32::try_from(&**inner) {
            return Some(num == 1);
        }
        if let Ok(flag) = bool::try_from(&**inner) {
            return Some(flag);
        }
    }
    None
}
