//! `cargo run -p ts-script --bin ts-script-twin`: the same page in Rust.

use nana_ui::runtime::{AppContext, DocumentId, FrameworkError, MountedView};
use ts_script::window::{self, Page};

struct Twin(#[expect(dead_code, reason = "kept mounted")] MountedView);

impl Page for Twin {
    const NAME: &'static str = "ts-script-twin";

    fn open(cx: &mut AppContext, document: DocumentId) -> Result<Self, FrameworkError> {
        cx.mount_view_root(document, ts_script::twin::page)
            .map(Self)
    }
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    window::run::<Twin>()
}
