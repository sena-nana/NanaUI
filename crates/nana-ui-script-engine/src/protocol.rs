//! What JS and Rust agree on by number, as `js/protocol.js` of
//! `nana-ui-script` has it too. A test there compares the two.

macro_rules! numbers {
    ($($(#[$doc:meta])* $name:ident = $value:literal;)*) => {
        $($(#[$doc])* pub const $name: u32 = $value;)*

        /// All of them, by name.
        pub const ALL: &[(&str, u32)] = &[$((stringify!($name), $value)),*];
    };
}

numbers! {
    /// Of what `js/compile.mjs` writes: a build of another format is refused.
    FORMAT = 1;

    /// A slot of an open block has another value.
    COMMIT = 0;
    /// Call a capability.
    CALL = 1;
    TIMER = 2;
    /// A console line.
    LOG = 3;
    FETCH = 4;
    /// Nobody waits for that answer any more.
    CANCEL = 5;
    /// Run a command on the control with a template ref.
    COMMAND = 6;
    /// Say when all this is applied.
    TICK = 7;

    /// A slot that picks what shows holds `1 + site` (0 for none) plus this
    /// times the drops.
    BRANCHES = 4096;
}

/// Whether a build of `format` (its `manifest.json` has it) can run here.
pub fn check_format(format: Option<f64>) -> Result<(), String> {
    if format == Some(f64::from(FORMAT)) {
        return Ok(());
    }
    let found = format.map_or("no format".into(), |format| format!("format {format}"));
    Err(format!(
        "the script build has {found} and this version of nana-ui-script reads format {FORMAT}: \
         run `nana-script` again, with the compile.mjs of the same version"
    ))
}
