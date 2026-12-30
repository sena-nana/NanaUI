//! One running instance per data directory.
//!
//! The instance is whoever holds the lock on a file in the directory it
//! protects. The system releases it with the process, so a crash leaves
//! nothing to clean up. A later start finds the lock taken, hands its command
//! line to the holder and exits: over a Unix socket whose path the holder
//! writes into the lock file, or, on Windows, as `WM_COPYDATA` to a
//! message-only window. Both are served by a thread of their own, which says
//! the request is taken once the application has it; a request nobody took
//! before the exit is refused, and its process becomes the instance.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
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

    pub(super) fn forward(_: &Path, _: &[u8]) -> Handover {
        Handover::NotTaken
    }
}

const LOCK_FILE: &str = ".instance.lock";
/// How long a start waits for an instance that holds the lock but takes no
/// requests: one about to listen, or one writing its last state on the way
/// out.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a start then waits for the request it handed over to be taken,
/// which takes the instance the rest of its own start. An instance that ends
/// meanwhile is noticed at once.
#[cfg_attr(
    not(any(
        target_os = "windows",
        all(unix, not(target_os = "android"), not(target_env = "ohos"))
    )),
    allow(dead_code)
)]
const ANSWER: Duration = Duration::from_secs(60);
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
    /// Blocks while the running instance starts or exits: up to ten seconds
    /// for one that takes no requests, up to a minute for one that has the
    /// request but is still starting. Call it before opening anything under `directory`.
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
        let mut deadline = Instant::now() + patience;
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
            let sent = Instant::now();
            match platform::forward(&directory, &message) {
                Handover::Taken => return Ok(InstanceClaim::Forwarded),
                Handover::Unanswered => return Err(SingleInstanceError::Unresponsive),
                Handover::NotTaken => {}
            }
            // One that ends after it was asked still has its last state to write.
            deadline += sent.elapsed();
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
    /// The one its process waits to see taken.
    request: Option<LaunchRequest>,
    wake: Option<Wake>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    inbox: Mutex<Inbox>,
    settled: Condvar,
}

/// Requests handed over by later starts, one after the other. Clones share
/// one inbox.
#[derive(Clone, Default)]
pub struct LaunchInbox(Arc<Shared>);

impl LaunchInbox {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.0.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `wake` runs on another thread for each request that arrives, and at
    /// once when one already waits.
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let wake: Wake = Arc::new(wake);
        let waiting = {
            let mut inbox = self.lock();
            inbox.wake = Some(Arc::clone(&wake));
            inbox.request.is_some()
        };
        if waiting {
            wake();
        }
    }

    /// The request that waits. Its process ends with this, so take it only to
    /// act on it.
    pub fn take(&self) -> Option<LaunchRequest> {
        let request = self.lock().request.take();
        self.0.settled.notify_all();
        request
    }

    /// Accept no more, nor the one that waits: this instance is exiting. The
    /// later start then waits for it to finish and becomes the instance
    /// itself, rather than leaving its request with a process that will never
    /// act on it.
    pub fn close(&self) {
        let mut inbox = self.lock();
        inbox.closed = true;
        inbox.wake = None;
        drop(inbox);
        self.0.settled.notify_all();
    }

    /// Waits until the request is taken or the inbox closed. Whether it was
    /// taken.
    fn push(&self, request: LaunchRequest) -> bool {
        let wake = {
            let mut inbox = self.lock();
            if inbox.closed {
                return false;
            }
            inbox.request = Some(request);
            inbox.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
        let mut inbox = self
            .0
            .settled
            .wait_while(self.lock(), |inbox| {
                inbox.request.is_some() && !inbox.closed
            })
            .unwrap_or_else(PoisonError::into_inner);
        inbox.request.take().is_none()
    }

    /// Whether both are the same inbox.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for LaunchInbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchInbox")
            .field("waiting", &self.lock().request.is_some())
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
    use std::thread::JoinHandle;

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

    /// Starts with `request(argument)` on a thread of its own.
    fn start(directory: &Directory, argument: &'static str) -> JoinHandle<Started> {
        let path = directory.0.clone();
        std::thread::spawn(move || {
            match SingleInstance::claim_within(&path, &request(argument), LONG) {
                Ok(InstanceClaim::Primary(_)) => Started::Primary,
                Ok(InstanceClaim::Forwarded) => Started::Forwarded,
                Err(error) => panic!("{error}"),
            }
        })
    }

    #[derive(Debug, PartialEq)]
    enum Started {
        Primary,
        Forwarded,
    }

    /// Says when a request waits in `instance`.
    fn arrivals(instance: &SingleInstance) -> mpsc::Receiver<()> {
        let (woken, wakes) = mpsc::channel();
        instance.inbox().set_wake(move || {
            let _ = woken.send(());
        });
        wakes
    }

    #[test]
    fn a_later_start_hands_its_command_line_to_the_running_instance() {
        let directory = Directory::new();
        let instance = primary(&directory);
        // One that arrives before the host listens wakes it when it does.
        let early = start(&directory, "early");
        std::thread::sleep(SHORT);
        assert!(!early.is_finished(), "nobody has it yet");
        let wakes = arrivals(&instance);
        wakes.recv_timeout(LONG).expect("woken for the early start");
        assert_eq!(instance.inbox().take(), Some(request("early")));
        assert_eq!(early.join().unwrap(), Started::Forwarded);

        let second = start(&directory, "second");
        wakes.recv_timeout(LONG).expect("woken again");
        assert_eq!(instance.inbox().take(), Some(request("second")));
        assert_eq!(second.join().unwrap(), Started::Forwarded);
        assert_eq!(instance.inbox().take(), None);
    }

    /// The instance leaves with a request it never took: the start that sent
    /// it carries it out.
    #[test]
    fn a_request_nobody_took_before_the_exit_is_not_lost() {
        let directory = Directory::new();
        let instance = primary(&directory);
        let wakes = arrivals(&instance);
        let next = start(&directory, "next");
        wakes.recv_timeout(LONG).expect("it arrived");
        drop(instance);
        assert_eq!(next.join().unwrap(), Started::Primary);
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
        let next = start(&directory, "next");
        std::thread::sleep(SHORT);
        drop(instance);
        assert_eq!(next.join().unwrap(), Started::Primary);
    }

    #[test]
    fn instances_of_different_directories_run_side_by_side() {
        let (first, second) = (Directory::new(), Directory::new());
        let _first = primary(&first);
        let _second = primary(&second);
    }
}
