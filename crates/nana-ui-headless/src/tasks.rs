//! Program task workers behind `HeadlessProgramContext::run_task` / `RuntimeProgramContext::run_task`.
//!
//! A fixed pool of threads drains one bounded queue, spawned lazily on the
//! first submitted task so apps that never run async host tasks carry zero
//! idle worker threads. Each task runs under `catch_unwind`: a task that
//! panics loses only its own message, and its worker goes back to the queue.
//! Without that, every panic retired a worker for good; once the last one was
//! gone the queue's receiver dropped and every later `run_task` failed with
//! `HostStopped`.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Sender, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};

use nana_ui_platform::WindowId;
use nana_ui_runtime::Task;

/// A task and the window whose context queued it.
type WindowTask<Message> = (WindowId, Task<Message>);

pub const TASK_QUEUE_CAPACITY: usize = 256;
pub const TASK_WORKERS: usize = 4;

pub struct TaskPool<Message: Send + 'static>(Arc<TaskPoolInner<Message>>);

struct TaskPoolInner<Message: Send + 'static> {
    workers: usize,
    deliver: Arc<dyn Fn(WindowId, Message) -> bool + Send + Sync>,
    sender: OnceLock<SyncSender<WindowTask<Message>>>,
}

impl<Message: Send + 'static> Clone for TaskPool<Message> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<Message: Send + 'static> TaskPool<Message> {
    fn new(
        workers: usize,
        deliver: impl Fn(WindowId, Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(TaskPoolInner {
            workers,
            deliver: Arc::new(deliver),
            sender: OnceLock::new(),
        }))
    }

    pub fn try_send(
        &self,
        window: WindowId,
        task: Task<Message>,
    ) -> Result<(), TrySendError<WindowTask<Message>>> {
        let sender = self
            .0
            .sender
            .get_or_init(|| spawn_task_pool(self.0.workers, Arc::clone(&self.0.deliver)));
        sender.try_send((window, task))
    }

    #[doc(hidden)]
    pub fn disconnected() -> Self {
        let sender = OnceLock::new();
        let _ = sender.set(sync_channel(1).0);
        Self(Arc::new(TaskPoolInner {
            workers: 0,
            deliver: Arc::new(|_, _| false),
            sender,
        }))
    }

    #[cfg(test)]
    fn is_spawned(&self) -> bool {
        self.0.sender.get().is_some()
    }
}

pub fn spawn_task_workers<Message: Send + 'static>(
    message_tx: Sender<(WindowId, Message)>,
    wake: impl Fn() + Send + Sync + 'static,
) -> TaskPool<Message> {
    TaskPool::new(TASK_WORKERS, move |window, message| {
        if message_tx.send((window, message)).is_err() {
            return false;
        }
        wake();
        true
    })
}

/// Task workers for a host with no event loop to wake: results wait in
/// `message_tx` until the host next drains it.
pub fn spawn_detached_task_workers<Message: Send + 'static>(
    message_tx: Sender<(WindowId, Message)>,
) -> TaskPool<Message> {
    TaskPool::new(TASK_WORKERS, move |window, message| {
        message_tx.send((window, message)).is_ok()
    })
}

/// Start `workers` threads that run queued tasks and hand each result to
/// `deliver` with the window that queued it. A worker stops when the queue
/// closes or `deliver` returns `false` (the host is gone); a panicking task
/// only records `host.task_panicked` and is never delivered.
fn spawn_task_pool<Message: Send + 'static>(
    workers: usize,
    deliver: Arc<dyn Fn(WindowId, Message) -> bool + Send + Sync>,
) -> SyncSender<WindowTask<Message>> {
    let (sender, receiver) = sync_channel::<WindowTask<Message>>(TASK_QUEUE_CAPACITY);
    let receiver = Arc::new(Mutex::new(receiver));
    for _ in 0..workers {
        let receiver = Arc::clone(&receiver);
        let deliver = Arc::clone(&deliver);
        std::thread::spawn(move || {
            loop {
                let (window, task) = {
                    let Ok(receiver) = receiver.lock() else {
                        return;
                    };
                    let Ok(task) = receiver.recv() else {
                        return;
                    };
                    task
                };
                // The future is dropped while unwinding, so nothing it owned
                // is observed again; the worker only reuses the queue.
                match catch_unwind(AssertUnwindSafe(|| pollster::block_on(task.into_future()))) {
                    Ok(message) => {
                        if !deliver(window, message) {
                            return;
                        }
                    }
                    Err(payload) => {
                        let reason = panic_reason(payload.as_ref());
                        nana_diagnostics::fault!(
                            nana_diagnostics::framework::host::TASK_PANICKED;
                            "program task panicked and its message was dropped: {reason}"
                        );
                    }
                }
            }
        });
    }
    sender
}

fn panic_reason(payload: &(dyn Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&str>() {
        return text;
    }
    if let Some(text) = payload.downcast_ref::<String>() {
        return text;
    }
    "non-string panic payload"
}

#[cfg(test)]
mod tests {
    use super::TaskPool;
    use nana_ui_platform::WindowId;
    use nana_ui_runtime::Task;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn lazy_pool_does_not_spawn_until_first_task() {
        let (results, received) = mpsc::channel();
        let tasks = TaskPool::new(2, move |_, value: u32| results.send(value).is_ok());
        assert!(!tasks.is_spawned());
        tasks
            .try_send(WindowId::PRIMARY, Task::ready(42))
            .expect("queue accepts task");
        assert!(tasks.is_spawned());
        assert_eq!(
            received
                .recv_timeout(Duration::from_secs(10))
                .expect("worker delivers task"),
            42
        );
    }

    #[test]
    fn panicking_tasks_do_not_retire_workers() {
        let (results, received) = mpsc::channel();
        let tasks = TaskPool::new(2, move |_, value: u32| results.send(value).is_ok());
        for _ in 0..3 {
            tasks
                .try_send(
                    WindowId::PRIMARY,
                    Task::new(async { panic!("task failed on purpose") }),
                )
                .expect("queue accepts the panicking task");
        }
        tasks
            .try_send(WindowId::PRIMARY, Task::ready(7))
            .expect("queue stays open");
        tasks
            .try_send(WindowId::PRIMARY, Task::ready(8))
            .expect("queue stays open");

        let mut delivered = [
            received
                .recv_timeout(Duration::from_secs(10))
                .expect("a worker is still alive"),
            received
                .recv_timeout(Duration::from_secs(10))
                .expect("a worker is still alive"),
        ];
        delivered.sort_unstable();
        assert_eq!(delivered, [7, 8]);
        assert!(
            received.recv_timeout(Duration::from_millis(100)).is_err(),
            "panicked tasks deliver nothing"
        );
    }
}
