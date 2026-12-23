//! Start it a second time with arguments: they show up in the first one's
//! window, which comes to the front, and the second process ends.

use std::collections::HashMap;

use nana_ui::runtime::view::{entity_ref, text, widget, with_refs};
use nana_ui::runtime::{Entity, FrameworkError, List, Text};
use nana_ui::{
    ApplicationIdentity, ApplicationState, ApplicationWindow, LaunchRequest, NanaApplication,
    RuntimeApplication, RuntimeProgramContext, RuntimeProgramUpdate, WindowDescriptor,
};
use nana_ui_platform::WindowId;

#[derive(Default)]
struct Launches {
    label: Option<Entity<Text>>,
}

fn describe(request: &LaunchRequest) -> String {
    let arguments: Vec<_> = request
        .arguments
        .iter()
        .map(|argument| argument.to_string_lossy())
        .collect();
    format!("参数：{}", arguments.join(" "))
}

impl ApplicationState for Launches {
    type Message = ();
    type Error = FrameworkError;

    fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, Self::Error> {
        Ok(Self::default())
    }

    fn build(
        &mut self,
        window: &mut ApplicationWindow,
        _: &RuntimeProgramContext<()>,
    ) -> Result<(), Self::Error> {
        let document = window.document.document();
        let (_, label) = window
            .document
            .context_mut()
            .mount_view_root(document, || {
                let label = entity_ref::<Text>();
                let first = describe(&LaunchRequest::current());
                let list = widget(List::new()).children((text(first).entity_ref(label),));
                with_refs(list, label)
            })?;
        self.label = Some(label);
        Ok(())
    }

    fn launch_requested(
        &mut self,
        request: &LaunchRequest,
        windows: &mut HashMap<WindowId, ApplicationWindow>,
        _: &RuntimeProgramContext<()>,
    ) -> RuntimeProgramUpdate {
        if let Some(window) = windows.get_mut(&WindowId::PRIMARY)
            && let Some(label) = self.label
        {
            window
                .document
                .context_mut()
                .update_component(label, |text, _| text.value = describe(request))
                .expect("the label belongs to this window");
        }
        RuntimeProgramUpdate::present(WindowId::PRIMARY)
            .merge(RuntimeProgramUpdate::redraw(WindowId::PRIMARY))
    }
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    let identity = ApplicationIdentity::new(
        "dev.nanaui.single-instance",
        "NanaUI Single Instance",
        env!("CARGO_PKG_VERSION"),
    );
    NanaApplication::builder(identity)
        .single_instance()
        .run::<RuntimeApplication<Launches>>(
            WindowDescriptor::new("NanaUI Single Instance").initial_size(480.0, 320.0),
        )
}
