//! A later start of a single-instance application.

use std::ffi::OsString;
use std::path::PathBuf;

/// What another start of the application was given. That process hands it to
/// the running instance and exits instead of opening a second one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchRequest {
    /// The command line without the program name.
    pub arguments: Vec<OsString>,
    /// Where it was started: relative paths in `arguments` are relative to
    /// this, not to the running instance's working directory.
    pub working_directory: Option<PathBuf>,
}

impl LaunchRequest {
    /// How this process was started.
    pub fn current() -> Self {
        Self {
            arguments: std::env::args_os().skip(1).collect(),
            working_directory: std::env::current_dir().ok(),
        }
    }
}
