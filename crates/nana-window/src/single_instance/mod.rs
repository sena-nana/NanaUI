//! One running instance per data directory.
//!
//! The instance is whoever holds the lock on a file in the directory it
//! protects. The system releases it with the process, so a crash leaves
//! nothing to clean up. A later start finds the lock taken, hands its command
//! line to the holder and exits: over a Unix socket whose path the holder
//! writes into the lock file, or, on Windows, as `WM_COPYDATA` to a
//! message-only window. Both are served by a thread of their own, so a busy
//! event loop still answers.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub use nana_ui_platform::LaunchRequest;

#[cfg(all(unix, not(target_os = "android"), not(target_env = "ohos")))]
#[path = "unix.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(
    target_os = "windows",
    all(unix, not(target_os = "android"), not(target_env = "ohos"))
)))]
mod platform {
    use super::*;

    pub(super) const SUPPORTED: bool = false;

    pub(super) struct Listener;

    impl Listener {
        pub(super) fn start(_: &Path, _: &mut File, _: LaunchInbox) -> Result<Self, String> {
            Err("no way to reach a running instance here".into())
        }
    }

    pub(super) fn encode(_: &LaunchRequest) -> Vec<u8> {
        Vec::new()
    }

    pub(super) fn forward(_: &Path, _: &[u8], _: Instant) -> Handover {
        Handover::NotTaken
    }
}

const LOCK_FILE: &str = ".instance.lock";
/// How long a start waits for an instance that holds the lock but does not
/// answer: one still starting, or one writing its last state on the way out.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(25);
/// Longer than any command line a system accepts in practice.
const MAX_REQUEST: usize = 4 * 1024 * 1024;

/// Why it could not be decided which instance this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SingleInstanceError {
    /// The platform runs one instance itself, or has no way to reach it.
    Unsupported,
    /// Another instance is running and does not answer, for example in
    /// another login session.
    Unresponsive,
    /// The system refused; its own description.
    System(String),
}

impl std::fmt::Display for SingleInstanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("single instance is unavailable here"),
            Self::Unresponsive => f.write_str("another instance is running but does not answer"),
            Self::System(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for SingleInstanceError {}

/// How handing a request to the running instance went.
enum Handover {
    Taken,
    /// It did not get there or was refused, and never will be acted on.
    NotTaken,
    /// It was sent, but no answer came in time. The instance may still act on
    /// it, so it is not sent again.
    Unanswered,
}

/// Which instance this process is.
pub enum InstanceClaim {
    /// The only one, for as long as the value is held.
    Primary(SingleInstance),
    /// Another instance runs and has the request. This process should exit.
    Forwarded,
}

/// Holds the directory for this process. Dropping it lets the next start take
/// over, so drop it after the last write to what it protects.
pub struct SingleInstance {
    // Dropped in this order: stop answering, then release the lock.
    inbox: LaunchInbox,
    _listener: platform::Listener,
    _lock: File,
}

impl SingleInstance {
    /// Become the instance that owns `directory` (created if missing), or
    /// hand `request` to the one that does.
    ///
    /// Blocks while the running instance starts or exits, for up to ten
    /// seconds. Call it before opening anything under `directory`.
    pub fn claim(
        directory: &Path,
        request: &LaunchRequest,
    ) -> Result<InstanceClaim, SingleInstanceError> {
        Self::claim_within(directory, request, PATIENCE)
    }

    fn claim_within(
        directory: &Path,
        request: &LaunchRequest,
        patience: Duration,
    ) -> Result<InstanceClaim, SingleInstanceError> {
        if !platform::SUPPORTED {
            return Err(SingleInstanceError::Unsupported);
        }
        let system = |error: std::io::Error| SingleInstanceError::System(error.to_string());
        std::fs::create_dir_all(directory).map_err(system)?;
        // One directory reached by two spellings is one instance.
        let directory = directory.canonicalize().map_err(system)?;
        let message = platform::encode(request);
        let deadline = Instant::now() + patience;
        loop {
            // Opened anew each time: the holder may have been replaced.
            let mut lock = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(directory.join(LOCK_FILE))
                .map_err(system)?;
            match lock.try_lock() {
                Ok(()) => {
                    let inbox = LaunchInbox::default();
                    let listener = platform::Listener::start(&directory, &mut lock, inbox.clone())
                        .map_err(SingleInstanceError::System)?;
                    return Ok(InstanceClaim::Primary(Self {
                        inbox,
                        _listener: listener,
                        _lock: lock,
                    }));
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(system(error)),
            }
            match platform::forward(&directory, &message, deadline) {
                Handover::Taken => return Ok(InstanceClaim::Forwarded),
                Handover::Unanswered => return Err(SingleInstanceError::Unresponsive),
                Handover::NotTaken => {}
            }
            if Instant::now() >= deadline {
                return Err(SingleInstanceError::Unresponsive);
            }
            std::thread::sleep(RETRY);
        }
    }

    /// Where later starts arrive.
    pub fn inbox(&self) -> LaunchInbox {
        self.inbox.clone()
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.inbox.close();
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Inbox {
    requests: Vec<LaunchRequest>,
    wake: Option<Wake>,
    closed: bool,
}

/// Requests handed over by later starts, oldest first. Clones share one queue.
#[derive(Clone, Default)]
pub struct LaunchInbox(Arc<Mutex<Inbox>>);

impl LaunchInbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `wake` runs on another thread for each request that arrives, and at
    /// once when some already have.
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let wake: Wake = Arc::new(wake);
        let waiting = {
            let mut inbox = self.lock();
            inbox.wake = Some(Arc::clone(&wake));
            !inbox.requests.is_empty()
        };
        if waiting {
            wake();
        }
    }

    pub fn take(&self) -> Vec<LaunchRequest> {
        std::mem::take(&mut self.lock().requests)
    }

    /// Accept no more: this instance is exiting. A later start then waits for
    /// it to finish and becomes the instance itself, rather than handing its
    /// request to a process that will never act on it.
    pub fn close(&self) {
        let mut inbox = self.lock();
        inbox.closed = true;
        inbox.wake = None;
    }

    /// Whether the request was taken.
    fn push(&self, request: LaunchRequest) -> bool {
        let wake = {
            let mut inbox = self.lock();
            if inbox.closed {
                return false;
            }
            inbox.requests.push(request);
            inbox.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
        true
    }

    /// Whether both are the same queue.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for LaunchInbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchInbox")
            .field("waiting", &self.lock().requests.len())
            .finish_non_exhaustive()
    }
}

/// A short, stable name for `directory`, for system objects whose names are
/// limited in length and characters (FNV-1a).
fn directory_key(bytes: impl IntoIterator<Item = u8>) -> String {
    let hash = bytes
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("nana-{hash:016x}")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;

    use super::*;

    const SHORT: Duration = Duration::from_millis(200);
    const LONG: Duration = Duration::from_secs(10);

    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            Self(std::env::temp_dir().join(format!(
                "nana-instance-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )))
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn request(argument: &str) -> LaunchRequest {
        LaunchRequest {
            arguments: vec![argument.into(), "".into(), "带 空格".into()],
            working_directory: Some(PathBuf::from("/工作 目录")),
        }
    }

    fn primary(directory: &Directory) -> SingleInstance {
        match SingleInstance::claim_within(&directory.0, &request("first"), LONG) {
            Ok(InstanceClaim::Primary(instance)) => instance,
            Ok(InstanceClaim::Forwarded) => panic!("nothing else runs"),
            Err(error) => panic!("{error}"),
        }
    }

    #[test]
    fn a_later_start_hands_its_command_line_to_the_running_instance() {
        let directory = Directory::new();
        let instance = primary(&directory);
        // One that arrives before the host listens wakes it when it does.
        let forwarded = |argument: &str| {
            matches!(
                SingleInstance::claim_within(&directory.0, &request(argument), LONG),
                Ok(InstanceClaim::Forwarded)
            )
        };
        assert!(forwarded("early"));
        let (woken, wakes) = mpsc::channel();
        instance.inbox().set_wake(move || {
            let _ = woken.send(());
        });
        wakes.recv_timeout(LONG).expect("woken for the early start");
        assert_eq!(instance.inbox().take(), [request("early")]);

        assert!(forwarded("second") && forwarded("third"));
        wakes.recv_timeout(LONG).expect("woken again");
        assert_eq!(
            instance.inbox().take(),
            [request("second"), request("third")]
        );
        assert!(instance.inbox().take().is_empty());
    }

    /// The running instance takes a request and stalls before it can say so:
    /// the start waits for the answer instead of handing it over again.
    #[test]
    fn a_stalled_instance_gets_a_request_once() {
        let directory = Directory::new();
        let instance = primary(&directory);
        let first = AtomicU32::new(0);
        instance.inbox().set_wake(move || {
            if first.fetch_add(1, Ordering::Relaxed) == 0 {
                std::thread::sleep(Duration::from_millis(3_000));
            }
        });
        assert!(matches!(
            SingleInstance::claim_within(&directory.0, &request("once"), LONG),
            Ok(InstanceClaim::Forwarded)
        ));
        assert_eq!(instance.inbox().take(), [request("once")]);
    }

    #[test]
    fn a_start_during_the_exit_waits_and_takes_over() {
        let directory = Directory::new();
        let instance = primary(&directory);
        instance.inbox().close();
        assert_eq!(
            SingleInstance::claim_within(&directory.0, &request("too soon"), SHORT).err(),
            Some(SingleInstanceError::Unresponsive)
        );
        let path = directory.0.clone();
        let next = std::thread::spawn(move || {
            matches!(
                SingleInstance::claim_within(&path, &request("next"), LONG),
                Ok(InstanceClaim::Primary(_))
            )
        });
        std::thread::sleep(SHORT);
        drop(instance);
        assert!(next.join().unwrap());
    }

    #[test]
    fn instances_of_different_directories_run_side_by_side() {
        let (first, second) = (Directory::new(), Directory::new());
        let _first = primary(&first);
        let _second = primary(&second);
    }
}
