mod app_menu_bar;
#[cfg(feature = "area-layout")]
mod area_layout;
mod control_height;
#[cfg(feature = "dock")]
mod dock;
mod settings;
mod sidebar_rows;
mod themed;
mod views;
mod workspace;

/// A context wired the way a host wires one before it mounts anything.
pub(crate) fn context() -> nana_ui_runtime::AppContext {
    let mut cx = nana_ui_runtime::AppContext::new();
    crate::register_builtins(&mut cx);
    cx
}
