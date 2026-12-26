//! `cargo run -p ts-script`. With `--features dev` and `NANA_UI_DEV=<dir>`
//! it runs the files `npm run dev` writes there and follows their changes.

use nana_ui::runtime::{AppContext, DocumentId, FrameworkError, MountedView};
use nana_ui_script::{Level, Script};
use ts_script::window::{self, Page};

struct Scripted {
    _script: Script,
    _view: MountedView,
}

impl Page for Scripted {
    const NAME: &'static str = "ts-script";

    fn open(cx: &mut AppContext, document: DocumentId) -> Result<Self, FrameworkError> {
        let script = ts_script::builder()
            .on_message(|level, message| {
                if level != Level::Debug {
                    println!("[{level:?}] {message}");
                }
            })
            .start()
            .unwrap_or_else(|error| panic!("{error}"));
        #[cfg(feature = "dev")]
        if let Some(dir) = std::env::var_os("NANA_UI_DEV") {
            let loaded =
                nana_ui_script::Bundle::read(&dir).and_then(|bundle| script.reload(bundle));
            if let Err(error) = loaded {
                println!("[Error] {error}");
            }
            nana_ui_script::watch(&script, dir, |kept| println!("[Info] reloaded: {kept:?}"));
        }
        let view = cx.mount_view_root(document, || script.view())?;
        Ok(Self {
            _script: script,
            _view: view,
        })
    }
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    window::run::<Scripted>()
}
