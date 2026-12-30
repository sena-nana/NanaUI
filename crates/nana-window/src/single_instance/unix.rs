//! A Unix socket, its path written into the lock file. The path is read from
//! there rather than derived again, so two processes started with different
//! environments still meet.

use std::ffi::OsString;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{Handover, LOCK_FILE, LaunchInbox, LaunchRequest, MAX_REQUEST, directory_key};

pub(super) const SUPPORTED: bool = true;

/// How long the instance waits for a start that stalls.
const PEER_TIMEOUT: Duration = Duration::from_secs(2);
const TAKEN: u8 = 1;

pub(super) struct Listener {
    path: PathBuf,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub(super) fn start(
        directory: &Path,
        lock: &mut File,
        inbox: LaunchInbox,
    ) -> Result<Self, String> {
        let text = |error: std::io::Error| error.to_string();
        let key = directory_key(directory.as_os_str().as_bytes().iter().copied());
        let path = socket_directory()?.join(format!("{key}.sock"));
        // The lock is held: a socket still here belongs to a dead process.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).map_err(text)?;
        // The sticky bit keeps runtime-directory cleaners away from it.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o1600)).map_err(text)?;
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopping);
        let thread = std::thread::Builder::new()
            .name("nana-single-instance".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    match stream {
                        Ok(stream) => receive(stream, &inbox),
                        // Out of descriptors, say: do not spin on it.
                        Err(_) => std::thread::sleep(Duration::from_millis(100)),
                    }
                }
            })
            .map_err(text)?;
        let listener = Self {
            path,
            stopping,
            thread: Some(thread),
        };
        lock.set_len(0).map_err(text)?;
        lock.rewind().map_err(text)?;
        lock.write_all(listener.path.as_os_str().as_bytes())
            .map_err(text)?;
        Ok(listener)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // `accept` returns only for a connection.
        let woken = UnixStream::connect(&self.path).is_ok();
        let _ = std::fs::remove_file(&self.path);
        if let Some(thread) = self.thread.take()
            && woken
        {
            let _ = thread.join();
        }
    }
}

fn receive(mut stream: UnixStream, inbox: &LaunchInbox) {
    let _ = stream.set_read_timeout(Some(PEER_TIMEOUT));
    let _ = stream.set_write_timeout(Some(PEER_TIMEOUT));
    let mut message = Vec::new();
    let read = (&mut stream)
        .take(MAX_REQUEST as u64 + 1)
        .read_to_end(&mut message);
    if read.is_ok()
        && let Some(request) = decode(&message)
        && inbox.push(request)
    {
        let _ = stream.write_all(&[TAKEN]);
    }
}

/// Hand `message` to the running instance and wait until `deadline` for its
/// answer. An instance that refuses closes the connection without one.
pub(super) fn forward(directory: &Path, message: &[u8], deadline: Instant) -> Handover {
    let Ok(path) = std::fs::read(directory.join(LOCK_FILE)) else {
        return Handover::NotTaken;
    };
    // Zero would mean no timeout, and is refused.
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1));
    let send = || -> std::io::Result<UnixStream> {
        let mut stream = UnixStream::connect(PathBuf::from(OsString::from_vec(path)))?;
        // Nothing but the end of the message may fail once it is written: the
        // instance acts on a whole one also when this end is gone.
        stream.set_read_timeout(Some(remaining))?;
        stream.set_write_timeout(Some(remaining))?;
        stream.write_all(message)?;
        stream.shutdown(std::net::Shutdown::Write)?;
        Ok(stream)
    };
    let Ok(mut stream) = send() else {
        return Handover::NotTaken;
    };
    let mut answer = [0];
    match stream.read_exact(&mut answer) {
        Ok(()) if answer == [TAKEN] => Handover::Taken,
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            Handover::Unanswered
        }
        _ => Handover::NotTaken,
    }
}

/// The length of what follows, which tells a whole message from one cut off,
/// then every string ended by NUL, which no argument or path can hold: the
/// working directory (empty when unknown) and the arguments.
pub(super) fn encode(request: &LaunchRequest) -> Vec<u8> {
    let directory = request.working_directory.as_deref().map(Path::as_os_str);
    let mut message = vec![0; size_of::<u64>()];
    for part in std::iter::once(directory.unwrap_or_default())
        .chain(request.arguments.iter().map(OsString::as_os_str))
    {
        message.extend_from_slice(part.as_bytes());
        message.push(0);
    }
    let length = (message.len() - size_of::<u64>()) as u64;
    message[..size_of::<u64>()].copy_from_slice(&length.to_le_bytes());
    message
}

fn decode(message: &[u8]) -> Option<LaunchRequest> {
    if message.len() > MAX_REQUEST {
        return None;
    }
    let (length, strings) = message.split_first_chunk()?;
    if u64::from_le_bytes(*length) != strings.len() as u64 {
        return None;
    }
    let mut parts = strings
        .strip_suffix(&[0])?
        .split(|byte| *byte == 0)
        .map(|part| OsString::from_vec(part.to_vec()));
    let directory = parts.next()?;
    Some(LaunchRequest {
        working_directory: (!directory.is_empty()).then(|| directory.into()),
        arguments: parts.collect(),
    })
}

/// A directory only this user can enter.
fn socket_directory() -> Result<PathBuf, String> {
    unsafe extern "C" {
        safe fn geteuid() -> u32;
    }
    let user = geteuid();
    let private = |path: &Path| {
        // Not following a link another user may have planted.
        std::fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.is_dir() && metadata.uid() == user && metadata.mode() & 0o077 == 0
        })
    };
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        && runtime.is_absolute()
        && private(&runtime)
    {
        return Ok(runtime);
    }
    let path = std::env::temp_dir().join(format!("nana-{user}"));
    let created = std::fs::DirBuilder::new().mode(0o700).create(&path);
    if private(&path) {
        return Ok(path);
    }
    Err(match created {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => error.to_string(),
        _ => format!("{} is not private to this user", path.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A start that dies while it sends leaves the beginning of its command
    /// line, which must not be carried out.
    #[test]
    fn a_command_line_cut_off_anywhere_is_no_request() {
        let request = LaunchRequest {
            arguments: ["--delete", "/a/b", ""].map(OsString::from).to_vec(),
            working_directory: Some("/work".into()),
        };
        let message = encode(&request);
        assert_eq!(decode(&message), Some(request));
        for end in 0..message.len() {
            assert_eq!(decode(&message[..end]), None, "cut at {end}");
        }
    }
}
