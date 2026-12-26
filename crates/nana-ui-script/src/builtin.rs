//! The Rust side of Vue's built-in components, whose other side is in
//! `js/builtin`. They are elements like the control table's, so a release
//! has those its templates use.

use std::sync::Arc;

use nana_ui_runtime::InputModifiers;
use nana_ui_runtime::view::{
    AnyView, IntoView, dynamic, error_boundary, suspend_while, suspense, teleport as teleported,
};

use crate::bind::{Element, sender};
use crate::render::{self, Bound};
use nana_ui_script_engine::Value;

impl Element<'_> {
    fn bound(&self, name: &str) -> Option<Bound> {
        let mut attrs = self.control.attrs.iter();
        let attr = attrs.find(|attr| &*attr.name == name)?;
        self.scope.bound(&attr.value)
    }

    /// Builds the slot `name`, now or later.
    fn part(&self, name: &str) -> impl Fn() -> Vec<AnyView> + Send + 'static {
        let mut slots = self.control.slots.iter();
        let nodes = slots.find(|(slot, _)| &**slot == name);
        let nodes = nodes.map(|(_, nodes)| Arc::clone(nodes));
        let scope = self.scope.clone();
        move || match &nodes {
            Some(nodes) => render::build(&scope, nodes),
            None => Vec::new(),
        }
    }
}

/// `to`: the template ref of an element, or "body".
pub fn teleport(e: &Element<'_>) -> AnyView {
    let (to, script) = (e.bound("to"), e.scope.script);
    let target = move || {
        let to = to.as_ref()?.get();
        let inner = script.get()?;
        if to.as_str() == Some("body") {
            return inner.body.get()?.get();
        }
        let [block, at] = to.get("node").items() else {
            return None;
        };
        let node = inner
            .nodes
            .borrow()
            .get(&(block.index()?, at.index()?))
            .copied();
        node?.get()
    };
    teleported(target, e.children()).into_any()
}

/// `pending`: whether something of the script inside it still loads.
pub fn suspense_of(e: &Element<'_>) -> AnyView {
    let (pending, scope, control) = (e.bound("pending"), e.scope.clone(), Arc::clone(e.control));
    suspense(e.part("fallback"), move || {
        let content = render::build(&scope, &control.children);
        if let Some(pending) = pending {
            suspend_while(move || pending.with(Value::truthy));
        }
        content
    })
    .into_any()
}

/// `errors`: what failed in the script inside it, as text. `@change` tells
/// all that stand, those of Rust components included.
pub fn error_boundary_of(e: &Element<'_>) -> AnyView {
    let (errors, scope, control) = (e.bound("errors"), e.scope.clone(), Arc::clone(e.control));
    let mut events = e.control.events.iter();
    let change = events.find(|(name, _)| &**name == "change");
    let tell = change.map(|(_, handler)| sender(e.scope, *handler));
    let fallback = e.part("fallback");
    error_boundary(
        move |errors| {
            if let Some(tell) = tell {
                let errors = errors.into_iter().map(Value::Text).collect();
                tell(Value::List(errors), InputModifiers::default());
            }
            fallback()
        },
        move || {
            let of_script = errors.map(|errors| {
                dynamic(
                    move || errors.get(),
                    |errors: &Value| {
                        let texts = errors.items().iter().filter_map(Value::as_str);
                        let failed = texts.map(|text| Err::<(), _>(text.to_owned()));
                        failed.collect::<Vec<_>>()
                    },
                )
                .into_any()
            });
            (render::build(&scope, &control.children), of_script)
        },
    )
    .into_any()
}
