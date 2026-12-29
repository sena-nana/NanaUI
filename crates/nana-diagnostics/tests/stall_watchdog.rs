//! A callback that does not return is reported from the watchdog thread,
//! and its end is recorded once it does.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use nana_diagnostics::nlog::{self, Entry};
use nana_diagnostics::stall::{self, Callback};
use nana_diagnostics::{DiagnosticsConfig, DiagnosticsPaths, PersistMode, SessionMetadata};

/// Spins as a loop on the event-loop thread would, until the watchdog has
/// reported it. How long that takes is the watchdog thread's to say: its
/// sleeps run several times over on a loaded virtual machine, and a callback
/// that returns on a clock of its own returns before the report there.
///
/// It spins on plain arithmetic, which calls nothing even unoptimized. A
/// sample inside a callee without a frame record (Linux x86_64) loses its
/// caller, and the caller is the name the report has to hold.
#[inline(never)]
fn stall_watchdog_stuck_callback(cap: Instant, reported: &dyn Fn() -> bool) {
    let mut look = Instant::now() + LOOK;
    let mut mixed = 1u64;
    loop {
        let now = Instant::now();
        if now >= cap {
            return;
        }
        if now >= look {
            if reported() {
                return;
            }
            look = now + LOOK;
        }
        let mut round = 0;
        while round < 100_000 {
            mixed ^= mixed << 13;
            mixed ^= mixed >> 7;
            mixed ^= mixed << 17;
            round += 1;
        }
        std::hint::black_box(mixed);
    }
}

/// How often the stuck callback looks for the report; it spins in between.
const LOOK: Duration = Duration::from_millis(20);

/// The report's snapshot is the last thing a first report writes.
fn stall_snapshots(crash: &std::path::Path) -> usize {
    std::fs::read_dir(crash).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().to_string_lossy().ends_with("-stall.nlog"))
            .count()
    })
}

#[test]
fn a_stuck_callback_is_reported_with_its_stack_and_its_recovery() {
    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
    let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("nana-diag-stall-{}-{seq}", std::process::id()));
    let guard = nana_diagnostics::install(
        DiagnosticsConfig {
            persist: PersistMode::Essential,
            ..DiagnosticsConfig::default()
        },
        SessionMetadata::new("dev.nana.stall", "Stall", "1"),
        DiagnosticsPaths::new(dir.join("logs"), dir.join("crash")),
    )
    .unwrap();

    stall::watch_current_thread_with_timings_for_test(
        Duration::from_millis(80),
        Duration::from_millis(15),
        Duration::from_millis(20),
    );
    {
        let _busy = stall::busy(Callback::WindowEvent);
        let _delivering = stall::activity(&"Resized");
        drop(stall::activity(&"SetTitle"));
        let crash = dir.join("crash");
        stall_watchdog_stuck_callback(Instant::now() + Duration::from_secs(10), &|| {
            stall_snapshots(&crash) > 0
        });
    }
    // The next watchdog poll notices the return; a slow one is still well
    // inside this.
    std::thread::sleep(Duration::from_millis(400));
    drop(guard);

    let logs: Vec<_> = std::fs::read_dir(dir.join("logs"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "nlog"))
        .collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    let file = nlog::read_file(&logs[0]).unwrap();
    let message = file
        .entries
        .iter()
        .find_map(|entry| match entry {
            Entry::Fault { key, message, .. }
                if file.event_name(*key) == Some("diagnostics.main_thread_stalled") =>
            {
                message.clone()
            }
            _ => None,
        })
        .expect("stall fault");
    assert!(
        message.contains("inside window_event (Resized) for"),
        "{message}"
    );
    let sampled = cfg!(all(
        any(
            windows,
            target_os = "macos",
            target_os = "ios",
            target_os = "linux",
            target_os = "android"
        ),
        any(target_arch = "x86_64", target_arch = "aarch64")
    ));
    if sampled {
        assert!(message.contains("% of one core"), "{message}");
        assert!(message.contains("sample 1:"), "{message}");
        assert!(
            message.contains("stall_watchdog_stuck_callback"),
            "{message}"
        );
    } else {
        // Elsewhere the thread's CPU time and stack are not read.
        assert!(message.contains("no stack sample"), "{message}");
    }
    let recovered = file.entries.iter().any(|entry| {
        matches!(entry, Entry::Event { key, .. }
            if file.event_name(*key) == Some("diagnostics.main_thread_recovered"))
    });
    assert!(recovered, "no recovery event");
    assert_eq!(stall_snapshots(&dir.join("crash")), 1);
    let _ = std::fs::remove_dir_all(dir);
}
