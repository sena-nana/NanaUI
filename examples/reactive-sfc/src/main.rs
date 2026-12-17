//! `cargo run -p reactive-sfc`

use std::collections::HashMap;

use nana_ui::runtime::{FrameworkError, MountedView};
use nana_ui::{
    ApplicationIdentity, ApplicationState, ApplicationWindow, DiagnosticsConfig, NanaApplication,
    RuntimeApplication, RuntimeProgramContext, RuntimeProgramUpdate, WindowDescriptor,
};
use nana_ui_platform::WindowId;
use reactive_sfc::views;

#[derive(Default)]
struct Sfc {
    views: HashMap<WindowId, MountedView>,
}

impl ApplicationState for Sfc {
    type Message = ();
    type Error = FrameworkError;

    fn initialize(_: &RuntimeProgramContext<Self::Message>) -> Result<Self, Self::Error> {
        Ok(Self::default())
    }

    fn window_closed(&mut self, id: WindowId) {
        self.views.remove(&id);
    }

    fn build(
        &mut self,
        window: &mut ApplicationWindow,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(), Self::Error> {
        let document = window.document.document();
        let doc_cx = window.document.context_mut();
        nana_ui::runtime::register_builtins(doc_cx);
        let view = doc_cx.mount_view_root(document, views::app)?;
        self.views.insert(context.window_id(), view);
        Ok(())
    }

    fn update(
        &mut self,
        (): (),
        _: &mut HashMap<WindowId, ApplicationWindow>,
        _: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    let identity = ApplicationIdentity::new(
        "dev.nanaui.reactive-sfc",
        "NanaUI Reactive SFC",
        env!("CARGO_PKG_VERSION"),
    );
    NanaApplication::builder(identity)
        .diagnostics(DiagnosticsConfig::default())
        .run::<RuntimeApplication<Sfc>>(
            WindowDescriptor::new("NanaUI .vue views").initial_size(480.0, 420.0),
        )
}
