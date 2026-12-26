//! Development: follow the files `nana-script --watch` writes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nana_ui_runtime::view::{Task, spawn_local};
use nana_ui_script_engine as engine;

use crate::clock::sleep;
use crate::script::{Bundle, Level, Reloaded, Script, ScriptError};

impl Bundle {
    /// The files in `dir`, as `js/compile.mjs` wrote them.
    pub fn read(dir: impl AsRef<Path>) -> Result<Self, ScriptError> {
        let dir = dir.as_ref();
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(name))
                .map_err(|error| ScriptError(format!("{}: {error}", dir.join(name).display())))
        };
        let styles = read("manifest.json")?;
        let format = engine::json(&styles).and_then(|manifest| manifest.get("format").as_f64());
        engine::protocol::check_format(format)
            .map_err(|error| ScriptError(format!("{}: {error}", dir.display())))?;
        Ok(Self {
            vendor: read("vendor.js").unwrap_or_default().into(),
            scripts: read("scripts.js")?.into(),
            templates: read("templates.js")?.into(),
            styles: styles.into(),
            scripts_map: read("scripts.js.map").unwrap_or_default().into(),
            templates_map: read("templates.js.map").unwrap_or_default().into(),
        })
    }
}

/// Reload `script` whenever `dir` gets a new build, and tell `reloaded`. Call
/// it outside a view, or the watch ends with that view.
pub fn watch(
    script: &Script,
    dir: impl Into<PathBuf>,
    mut reloaded: impl FnMut(Reloaded) + 'static,
) -> Task {
    let (id, dir) = (script.id(), dir.into());
    let stamp = move |dir: &Path| std::fs::read_to_string(dir.join("stamp")).unwrap_or_default();
    let mut seen = stamp(&dir);
    spawn_local(async move {
        loop {
            sleep(Duration::from_millis(50)).await;
            let Some(inner) = id.get() else { return };
            let now = stamp(&dir);
            if now == seen {
                continue;
            }
            seen = now;
            match Bundle::read(&dir).and_then(|bundle| inner.reload(bundle)) {
                Ok(kept) => reloaded(kept),
                Err(error) => inner.say(Level::Error, &error.to_string()),
            }
        }
    })
}
