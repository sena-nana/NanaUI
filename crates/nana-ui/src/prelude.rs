//! Convenience prelude for NanaUI applications and desktop hosts.

pub use crate::application_builder::{ApplicationSession, NanaApplication, NanaApplicationBuilder};
pub use crate::icons::{Icon, Icons};
pub use crate::runtime::{
    AppContext, DocumentId, Entity, FrameworkError, PathText, RuntimeDocument, StableNodeId,
    component_descriptors, register_builtins,
};
pub use crate::settings::AppearanceSettingsStoreExt;
pub use crate::theme::{ThemeAppearance, ThemeAppearanceExt, ThemeTokens};
#[cfg(feature = "hosted")]
pub use crate::{
    ApplicationWindow, DesktopProgramContextExt, DesktopWindowHandleExt,
    DesktopWindowPresentationExt, HostedRunError, RuntimeApplication, run_runtime,
    run_runtime_with,
};
#[cfg(feature = "gpu")]
pub use crate::{
    GpuContext, HostTextureRegistry, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate,
    WindowDescriptor,
};
pub use nana_ui_platform::{ApplicationIdentity, WindowEvent, WindowGeometry, WindowId};
