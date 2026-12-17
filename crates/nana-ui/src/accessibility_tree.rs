//! Public AccessKit projection for hosts that own their platform adapter
//! wiring (e.g. Android via `accesskit_android`): converts Runtime's
//! backend-neutral accessibility nodes into AccessKit `TreeUpdate`s with the
//! same projector desktop hosts use. macOS/Windows/Unix hosts should prefer
//! the bundled `hosted` adapters.

pub use nana_ui_accesskit::AccessTreeProjector;
