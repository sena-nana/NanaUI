//! Loads `.vue` files that hold no code (a template and its styles) while the
//! application runs, and renders them as NanaUI controls.
//!
//! A host lists what a template may use in an [`AllowList`], parses the file
//! into a shared [`Template`], and mounts any number of [`Instance`]s of it,
//! each over its own JSON data:
//!
//! ```ignore
//! let mut allow = AllowList::new();
//! allow.data("asset")?;
//! allow.variable("--text", "theme(text)")?;
//! allow.component(
//!     Component::new("AssetImage", |props| {
//!         let slot = props.get("asset").map(|asset| slot_name(asset));
//!         props.style(thumbnail(), |image| image.resource(slot)).into_any()
//!     })
//!     .attr(Attr::json("asset").reads(["id"])),
//! )?;
//! let template = Template::parse(&source, &Limits::default(), &allow)?;
//! let mounted = template.mount(cx, parent, json!({ "asset": { "id": "a1" } }))?;
//! mounted.update(json!({ "asset": { "id": "a2" } }))?;
//! mounted.unmount(cx)?;
//! ```
//!
//! A host that also calls [`AllowList::state`] and [`AllowList::events`] gets
//! templates that do something: `v-model` writes local state of the instance
//! ([`Instance::with_state`]), and `@click="open(asset.id)"` reaches the
//! handler of [`Instance::on_event`] as an [`Event`].
//!
//! Nothing in a file can run code, reach the network or name a control the
//! host did not list. A file outside those rules, or over its [`Limits`], is
//! refused with line and column; no input panics or overflows the stack.
//!
//! This is the one crate that runs `nana-ui-css` in a shipped application.
//! Applications whose views are compiled in (`view!`, `.vue` through
//! `nana-ui-sfc`) do not link it, and CSS text still never reaches
//! `nana-ui-runtime`: a sheet becomes `StyleOp`s here, owned by the
//! [`Template`] and dropped with it.

#![forbid(unsafe_code)]

mod allow;
mod compile;
mod control;
mod diagnostic;
mod env;
mod event;
mod expr;
mod instance;
mod limits;
mod markup;
mod node;
mod paths;
mod props;
mod render;
mod style;
mod template;

#[cfg(test)]
mod tests;

pub use allow::{AllowError, AllowList, Attr, Component};
pub use diagnostic::{Diagnostic, DiagnosticKind};
pub use event::{Emitter, Event, EventContext, Model};
pub use instance::{Instance, InstanceError, MountError, MountedTemplate};
pub use limits::Limits;
pub use paths::DataPath;
pub use props::{Prop, Props};
pub use template::Template;
