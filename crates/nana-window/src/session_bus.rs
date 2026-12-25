//! The process's session-bus connection, shared by every Linux desktop service.
//!
//! Desktop services tie state to the connection that called them: a
//! notification server addresses its signals to the sender and may withdraw
//! what a departed sender showed, and a tray item lives as long as its bus
//! name. So the tray, notifications, portal settings, the portal dialogs and
//! the file manager call all use the one [`connection`] and never open their
//! own.
//!
//! A service is on the bus or it is not, and that changes while the
//! application runs. [`owner_changes`] reports it, so a service that starts
//! late or restarts is picked up again. Do not ask whether a name has an owner
//! before calling an activatable service (the portal, notifications): the call
//! starts it, and the question answers "no".
//!
//! zbus drives the connection and every task given to [`spawn`] on its own
//! thread. [`block`] is for the calling (host) thread only.

use std::ffi::OsString;
use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use futures_lite::future;
use futures_lite::stream::{Stream, StreamExt};

/// The longest the host's thread waits for a desktop service.
pub(crate) const CALL_LIMIT: Duration = Duration::from_millis(500);

/// The connection and the bus address it was opened for.
static SHARED: Mutex<Option<(Option<OsString>, zbus::Connection)>> = Mutex::new(None);

/// The shared connection, opened on first use and again if the bus went away.
pub(crate) async fn connection() -> zbus::Result<zbus::Connection> {
    let address = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
    if let Some(connection) = current(&address) {
        return Ok(connection);
    }
    let opened = zbus::Connection::session().await?;
    // Two first callers may race here; both then use the one stored first.
    if let Some(connection) = current(&address) {
        return Ok(connection);
    }
    *SHARED.lock().unwrap_or_else(PoisonError::into_inner) = Some((address, opened.clone()));
    Ok(opened)
}

fn current(address: &Option<OsString>) -> Option<zbus::Connection> {
    SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|(opened_for, connection)| opened_for == address && !connection.is_closed())
        .map(|(_, connection)| connection.clone())
}

/// Run `work` on the calling thread for at most [`CALL_LIMIT`]; `None` when it
/// took longer. Never call it from a [`spawn`]ed task.
pub(crate) fn block<T>(work: impl Future<Output = T>) -> Option<T> {
    future::block_on(future::or(async { Some(work.await) }, async {
        async_io::Timer::after(CALL_LIMIT).await;
        None
    }))
}

/// Run `work` alongside the connection until it ends or the task is dropped.
pub(crate) fn spawn(
    connection: &zbus::Connection,
    work: impl Future<Output = ()> + Send + 'static,
    name: &str,
) -> zbus::Task<()> {
    connection.executor().spawn(work, name)
}

/// A bus name changed hands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OwnerChange {
    /// An owner left: what it held for us is gone.
    pub(crate) lost: bool,
    /// The name has an owner now.
    pub(crate) present: bool,
}

/// The changes of ownership of the well-known `name`, from now on.
pub(crate) async fn owner_changes(
    connection: &zbus::Connection,
    name: &'static str,
) -> zbus::Result<impl Stream<Item = OwnerChange> + Send + Unpin + 'static> {
    let changes = zbus::fdo::DBusProxy::new(connection)
        .await?
        .receive_name_owner_changed_with_args(&[(0, name)])
        .await?;
    Ok(Box::pin(changes.filter_map(|signal| {
        let args = signal.args().ok()?;
        Some(OwnerChange {
            lost: args.old_owner().is_some(),
            present: args.new_owner().is_some(),
        })
    })))
}

/// A proxy that keeps no property cache, so making one calls nothing.
pub(crate) async fn proxy(
    connection: &zbus::Connection,
    service: &'static str,
    path: &'static str,
    interface: &'static str,
) -> zbus::Result<zbus::Proxy<'static>> {
    zbus::proxy::Builder::new(connection)
        .destination(service)?
        .path(path)?
        .interface(interface)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

/// Whether `error` says the called service is not there and cannot be started,
/// as opposed to a service that refused.
pub(crate) fn is_absent(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::MethodError(name, _, _) => {
            name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
                || name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner"
                || name
                    .as_str()
                    .starts_with("org.freedesktop.DBus.Error.Spawn.")
        }
        zbus::Error::FDO(error) => matches!(
            **error,
            zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)
        ),
        zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) => true,
        _ => false,
    }
}

/// Against a live session bus with stand-in services: `dbus-run-session --
/// cargo test -p nana-window --lib -- --ignored live_bus --test-threads=1`.
#[cfg(test)]
mod live_bus {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{OwnedValue, Value};

    use super::*;
    use crate::{
        NotificationDismissReason, NotificationEvent, NotificationHost, NotificationRequest,
        SystemSetting, SystemSettings, Tray, TrayAttention, TraySupport,
    };

    /// A service of its own on the bus, as another process would be.
    fn serve<I: zbus::object_server::Interface>(
        name: &'static str,
        path: &'static str,
        object: I,
    ) -> zbus::Connection {
        future::block_on(async {
            zbus::connection::Builder::session()
                .and_then(|builder| builder.serve_at(path, object))
                .and_then(|builder| builder.name(name))
                .expect("stand-in service")
                .build()
                .await
                .expect("the test needs a session bus")
        })
    }

    fn stop(service: zbus::Connection) {
        future::block_on(service.close()).expect("stop the stand-in service");
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn has_owner(name: String) -> bool {
        future::block_on(async {
            let connection = zbus::Connection::session().await.expect("bus");
            zbus::fdo::DBusProxy::new(&connection)
                .await
                .expect("bus proxy")
                .name_has_owner(name.try_into().expect("bus name"))
                .await
                .expect("answer")
        })
    }

    #[derive(Clone, Default)]
    struct Server {
        senders: Arc<Mutex<Vec<String>>>,
        next: Arc<AtomicU32>,
        /// Reads markup in the body.
        markup: bool,
        bodies: Arc<Mutex<Vec<String>>>,
    }

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        fn get_capabilities(&self) -> Vec<String> {
            let markup = self.markup.then(|| "body-markup".into());
            ["actions".into()].into_iter().chain(markup).collect()
        }

        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _app: String,
            replaces: u32,
            _icon: String,
            _title: String,
            body: String,
            _actions: Vec<String>,
            _hints: HashMap<String, OwnedValue>,
            _expire: i32,
        ) -> u32 {
            let sender = header.sender().expect("sender").to_string();
            self.senders.lock().unwrap().push(sender);
            self.bodies.lock().unwrap().push(body);
            if replaces != 0 {
                return replaces;
            }
            self.next.fetch_add(1, Ordering::Relaxed) + 1
        }

        fn close_notification(&self, _id: u32) {}

        #[zbus(signal)]
        async fn action_invoked(
            emitter: &SignalEmitter<'_>,
            id: u32,
            key: &str,
        ) -> zbus::Result<()>;
    }

    const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
    const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";

    #[test]
    #[ignore = "needs a session bus without desktop services"]
    fn live_bus_notifications_keep_their_sender_and_follow_the_server() {
        let host = NotificationHost::new();
        let request = || NotificationRequest::new("Title", "Body").tag("one");
        assert!(!host.support().is_available());
        assert!(host.present(request()).is_err());

        let server = Server::default();
        let service = serve(NOTIFICATIONS, NOTIFICATIONS_PATH, server.clone());
        assert!(host.support().is_available());
        assert!(!host.present(request()).expect("shown").replaced);
        assert!(host.present(request()).expect("replaced").replaced);
        let senders = server.senders.lock().unwrap().clone();
        assert_eq!(senders.len(), 2);
        assert_eq!(senders[0], senders[1]);
        assert!(has_owner(senders[0].clone()), "the sender stays on the bus");

        // 99 is some other application's notification.
        let emitter = SignalEmitter::new(&service, NOTIFICATIONS_PATH).expect("emitter");
        future::block_on(async {
            Server::action_invoked(&emitter, 99, "open").await?;
            Server::action_invoked(&emitter, 1, "open").await
        })
        .expect("signals");
        let mut events = Vec::new();
        wait_until("the action", || {
            events.extend(host.take_events());
            !events.is_empty()
        });
        assert_eq!(
            events,
            [NotificationEvent::Activated {
                id: "one".into(),
                action_id: Some("open".into()),
            }]
        );

        stop(service);
        events.clear();
        wait_until("the server's exit", || {
            events.extend(host.take_events());
            !events.is_empty()
        });
        assert_eq!(
            events,
            [NotificationEvent::Dismissed {
                id: "one".into(),
                reason: NotificationDismissReason::Unknown,
            }]
        );

        for (markup, shown) in [(false, "Vec<T> & more"), (true, "Vec&lt;T&gt; &amp; more")] {
            let server = Server {
                markup,
                ..Server::default()
            };
            let service = serve(NOTIFICATIONS, NOTIFICATIONS_PATH, server.clone());
            let request = NotificationRequest::new("Title", "Vec<T> & more").tag("one");
            assert!(!host.present(request).expect("shown again").replaced);
            assert_eq!(*server.bodies.lock().unwrap(), [shown]);
            stop(service);
        }
    }

    struct Portal {
        reduced_motion: u32,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read_one(&self, _namespace: String, key: String) -> zbus::fdo::Result<OwnedValue> {
            match key.as_str() {
                "reduced-motion" => Ok(OwnedValue::from(self.reduced_motion)),
                _ => Err(zbus::fdo::Error::Failed("no such setting".into())),
            }
        }

        #[zbus(signal)]
        async fn setting_changed(
            emitter: &SignalEmitter<'_>,
            namespace: &str,
            key: &str,
            value: Value<'_>,
        ) -> zbus::Result<()>;
    }

    #[test]
    #[ignore = "needs a session bus without desktop services"]
    fn live_bus_settings_follow_a_portal_that_starts_late() {
        const PATH: &str = "/org/freedesktop/portal/desktop";
        let wakes = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&wakes);
        SystemSettings::observe(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(SystemSettings::reduced_motion(), None);

        let portal = Portal { reduced_motion: 1 };
        let service = serve("org.freedesktop.portal.Desktop", PATH, portal);
        wait_until("the portal's value", || {
            SystemSettings::reduced_motion() == Some(true)
        });
        wait_until("the wake", || wakes.load(Ordering::Relaxed) > 0);
        assert!(SystemSettings::take_changes().contains(SystemSetting::ReducedMotion));

        let emitter = SignalEmitter::new(&service, PATH).expect("emitter");
        future::block_on(Portal::setting_changed(
            &emitter,
            "org.freedesktop.appearance",
            "reduced-motion",
            Value::from(0u32),
        ))
        .expect("signal");
        wait_until("the change", || {
            SystemSettings::reduced_motion() == Some(false)
        });
        stop(service);
    }

    #[derive(Clone, Default)]
    struct Watcher(Arc<Mutex<Vec<String>>>);

    #[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
    impl Watcher {
        fn register_status_notifier_item(&self, service: String) {
            self.0.lock().unwrap().push(service);
        }
    }

    #[test]
    #[ignore = "needs a session bus without desktop services"]
    fn live_bus_tray_registers_again_with_a_restarted_watcher() {
        const NAME: &str = "org.kde.StatusNotifierWatcher";
        const PATH: &str = "/StatusNotifierWatcher";
        let tray = Tray {
            tooltip: "Probe".into(),
            ..Default::default()
        };
        assert_eq!(
            crate::install_tray(&tray, || {}),
            TraySupport::Unavailable,
            "no watcher"
        );

        let first = Watcher::default();
        let service = serve(NAME, PATH, first.clone());
        assert_eq!(
            crate::install_tray(&tray, || {}),
            TraySupport::StatusNotifierItem
        );
        let item = first.0.lock().unwrap().clone();
        assert_eq!(item.len(), 1);
        assert!(crate::set_tray_attention(TrayAttention::NeedsAttention));

        stop(service);
        let second = Watcher::default();
        let service = serve(NAME, PATH, second.clone());
        wait_until("registration with the new watcher", || {
            *second.0.lock().unwrap() == item
        });

        crate::remove_tray();
        assert!(!has_owner(item[0].clone()), "a removed item leaves the bus");
        assert_eq!(crate::installed_tray(), None);
        stop(service);
    }
}
