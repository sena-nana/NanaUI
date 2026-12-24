//! Ambient reactive context identifying the nearest enclosing
//! [`crate::ScrollView`] container.
//!
//! [`crate::view::EachVirtual::within_nearest_scroll`] reads this context (and
//! falls back to walking the retained ancestor chain for any enclosing
//! [`crate::ScrollView`]), so virtualized lists do not need callers to thread a
//! [`NodeRef`] manually through intermediate components.

use super::node::{IntoView, NodeRef, ViewBuilder, widget};
use super::reactive::{provide, use_context};
use crate::ScrollView;

/// Reactive context naming the nearest enclosing [`ScrollView`].
#[derive(Clone, Copy, Debug)]
pub struct NearestScrollContext {
    scroll: NodeRef,
}

impl NearestScrollContext {
    pub fn new(scroll: NodeRef) -> Self {
        Self { scroll }
    }

    pub fn node_ref(self) -> NodeRef {
        self.scroll
    }
}

/// Provide `scroll` as the nearest enclosing scroll container for descendants
/// built within the current reactive scope.
pub fn provide_scroll_context(scroll: NodeRef) {
    provide(NearestScrollContext::new(scroll));
}

/// Read the nearest enclosing [`NearestScrollContext`], if an ancestor
/// provided one.
pub fn nearest_scroll_context() -> Option<NearestScrollContext> {
    use_context::<NearestScrollContext>()
}

/// Declarative [`ScrollView`] wrapper that automatically publishes its
/// [`NodeRef`] via [`provide_scroll_context`] so descendant
/// [`crate::view::EachVirtual::within_nearest_scroll`] lists attach without
/// manual ref threading.
pub struct ScrollContextScope<V> {
    scroll: ScrollView,
    node_ref: NodeRef,
    children: V,
}

/// Wrap `children` in `scroll` and publish its [`NodeRef`] as the ambient
/// [`NearestScrollContext`].
pub fn scroll_context<V: IntoView>(scroll: ScrollView, children: V) -> ScrollContextScope<V> {
    ScrollContextScope {
        scroll,
        node_ref: super::node::node_ref(),
        children,
    }
}

impl<V> ScrollContextScope<V> {
    /// Also bind the scroll container's [`NodeRef`] to a caller-owned handle.
    pub fn node_ref(mut self, node_ref: NodeRef) -> Self {
        self.node_ref = node_ref;
        self
    }
}

impl<V: IntoView> IntoView for ScrollContextScope<V> {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        provide_scroll_context(self.node_ref);
        widget(self.scroll)
            .node_ref(self.node_ref)
            .children(self.children)
            .build(vb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{IntoView, widget};
    use crate::{AppContext, DocumentId, ScrollAxes, Stack};

    #[test]
    fn scroll_context_publishes_and_clears_ambient_node_ref() {
        struct Probe(std::sync::Arc<std::sync::Mutex<Option<NodeRef>>>);
        impl IntoView for Probe {
            fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
                *self.0.lock().unwrap() = nearest_scroll_context().map(|c| c.node_ref());
                widget(crate::Text::new("probe")).build(vb);
            }
        }

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
        let observed_inner = std::sync::Arc::clone(&observed);
        let outer_ref = crate::view::node::node_ref();
        let outer_expected = outer_ref;

        cx.mount_view_root(document, move || {
            let observed_inner = std::sync::Arc::clone(&observed_inner);
            scroll_context(
                ScrollView::new(ScrollAxes::Vertical),
                widget(Stack::column(0.0)).children(Probe(observed_inner)),
            )
            .node_ref(outer_ref)
            .into_any()
        })
        .unwrap();

        assert_eq!(*observed.lock().unwrap(), Some(outer_expected));
        assert!(nearest_scroll_context().is_none());
    }
}
