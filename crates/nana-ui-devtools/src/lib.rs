//! Development-only diagnostics for NanaUI's hosted rendering stack. The crate
//! deliberately does not provide product-facing UI.
//!
//! Optional `offscreen` / `runtime-agent` features add snapshot CPU readback and
//! a headless Agent session. Those paths are tooling-only and must not be wired
//! into product Surface present.
//!
//! The tiers nest: `offscreen` is paint plus readback; `runtime-agent` adds the
//! JSON protocol, the `agent::AgentSession` trait, the Rust Runtime session
//! and the `nana-runtime-agent` binary; `headless-host` drives a whole
//! `RuntimeProgram` offscreen. `inspect-overlay` stands apart: runtime only,
//! it turns a live document into draw data for a development host's
//! inspection overlay (`inspect::InspectOverlay`), which the host paints.

#[cfg(feature = "runtime-agent")]
pub mod agent;
#[cfg(feature = "capture")]
pub mod capture;
#[cfg(feature = "headless-host")]
pub mod headless;
#[cfg(feature = "inspect-overlay")]
pub mod inspect;
#[cfg(feature = "offscreen")]
pub mod offscreen;

/// Registers built-in component descriptors and runtime capability hooks for
/// the component crates enabled by `nana-ui-devtools`'s features into `cx`.
#[cfg(any(feature = "components", feature = "runtime-agent"))]
#[allow(dead_code)]
pub(crate) fn register_document_capabilities(cx: &mut nana_ui_runtime::AppContext) {
    #[cfg(feature = "components")]
    {
        // `nana_ui_shell::register_builtins` also calls `nana_ui_widgets::register_builtins`.
        nana_ui_shell::register_builtins(cx);
    }
    #[cfg(all(feature = "runtime-agent", not(feature = "components")))]
    {
        nana_ui_widgets::register_builtins(cx);
    }
}
