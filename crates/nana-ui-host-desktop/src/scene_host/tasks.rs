//! Program task workers delegating to `nana-ui-headless::tasks`.

use std::sync::Arc;
use std::sync::mpsc::Sender;

use super::schedule;

pub(crate) use nana_ui_headless::tasks::{TaskPool, spawn_detached_task_workers};

pub(super) fn spawn_task_workers<Message: Send + 'static>(
    message_tx: Sender<Message>,
    wake: Arc<schedule::HostWorkWake>,
) -> TaskPool<Message> {
    nana_ui_headless::tasks::spawn_task_workers(message_tx, move || wake.wake())
}
