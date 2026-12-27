//! The system ends a process that takes no part in its quit without returning
//! to `main`; the diagnostics session is closed all the same. Runs in a child
//! process of its own, on its main thread, without a window or an event loop.

fn main() {
    #[cfg(target_os = "macos")]
    macos::main();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use nana_diagnostics::{DiagnosticsConfig, DiagnosticsPaths, SessionMetadata};
    use nana_window::QuitRequests;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    const DIR: &str = "NANA_SYSTEM_QUIT_DIR";
    const WATCHED: &str = "NANA_SYSTEM_QUIT_WATCHED";

    pub fn main() {
        if let Some(dir) = std::env::var_os(DIR) {
            quit(Path::new(&dir), std::env::var_os(WATCHED).is_some());
        }
        for watched in [false, true] {
            static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
            let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("nana-system-quit-{}-{seq}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap());
            child.env(DIR, &dir);
            if watched {
                child.env(WATCHED, "1");
            }
            assert!(child.status().unwrap().success());
            let left = std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "running"));
            assert_eq!(left, !watched, "the run marker, watched: {watched}");
            let _ = std::fs::remove_dir_all(&dir);
        }
        println!("a system quit closes the diagnostics session ... ok");
    }

    fn quit(dir: &Path, watched: bool) -> ! {
        let _session = nana_diagnostics::install(
            DiagnosticsConfig::default(),
            SessionMetadata::new("system-quit", "System quit", "0"),
            DiagnosticsPaths::new(dir, dir),
        )
        .unwrap();
        let _requests = watched.then(|| QuitRequests::observe(Arc::new(|| {})).unwrap());
        let mtm = MainThreadMarker::new().unwrap();
        NSApplication::sharedApplication(mtm).terminate(None);
        unreachable!("the system ended the process");
    }
}
