//! Futures that wait. One thread, started by the first wait, sleeps until
//! the earliest one is due and wakes it.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

/// By due time, then by number, so two waits never share a key.
type Waits = BTreeMap<(Instant, u64), Waker>;

#[derive(Default)]
struct Clock {
    /// The last number given out, and who waits.
    waits: Mutex<(u64, Waits)>,
    changed: Condvar,
}

fn clock() -> &'static Clock {
    static CLOCK: OnceLock<&'static Clock> = OnceLock::new();
    CLOCK.get_or_init(|| {
        let clock: &'static Clock = Box::leak(Box::default());
        std::thread::spawn(move || run(clock));
        clock
    })
}

fn run(clock: &Clock) {
    let mut waits = clock.waits.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let now = Instant::now();
        while let Some(first) = waits.1.first_entry() {
            if first.key().0 > now {
                break;
            }
            first.remove().wake();
        }
        let due = waits.1.first_key_value().map(|((due, _), _)| *due);
        waits = match due {
            Some(due) => {
                clock
                    .changed
                    .wait_timeout(waits, due.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => clock
                .changed
                .wait(waits)
                .unwrap_or_else(PoisonError::into_inner),
        };
    }
}

pub(crate) struct Sleep {
    due: Instant,
    key: Option<(Instant, u64)>,
}

pub(crate) fn sleep(wait: Duration) -> Sleep {
    // `setTimeout` takes any number; a year is as good as never.
    let wait = wait.min(Duration::from_secs(365 * 24 * 3600));
    Sleep {
        due: Instant::now() + wait,
        key: None,
    }
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if Instant::now() >= self.due {
            return Poll::Ready(());
        }
        let clock = clock();
        let mut waits = clock.waits.lock().unwrap_or_else(PoisonError::into_inner);
        waits.0 += 1;
        let key = self.key.unwrap_or((self.due, waits.0));
        self.key = Some(key);
        waits.1.insert(key, cx.waker().clone());
        clock.changed.notify_one();
        Poll::Pending
    }
}

impl Drop for Sleep {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            let mut waits = clock().waits.lock().unwrap_or_else(PoisonError::into_inner);
            waits.1.remove(&key);
        }
    }
}
