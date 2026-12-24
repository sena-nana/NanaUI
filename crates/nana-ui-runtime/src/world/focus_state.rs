//! Who holds focus, by which input, and how it shows.

use super::*;

impl UiWorld {
    pub fn focused(&self, document: DocumentId) -> Option<StableNodeId> {
        self.input.focused.get(&document).copied()
    }

    /// Documents that have a focused node.
    pub(crate) fn focused_documents(&self) -> impl Iterator<Item = DocumentId> + '_ {
        self.input.focused.keys().copied()
    }

    /// Record which kind of device the event being routed came from.
    ///
    /// Hosts call this from their one input entry point. The modality is read
    /// again each time focus is written, so a click makes exactly the focus it
    /// causes invisible — not every focus after it, and never a text field's
    /// (see [`Self::focus_visible`]).
    pub fn note_input_modality(&mut self, document: DocumentId, modality: InputModality) {
        self.input.last_modality.insert(document, modality);
        match modality {
            InputModality::Pointer => self.input.pointer_modality.insert(document),
            InputModality::Keyboard | InputModality::Gamepad | InputModality::Programmatic => {
                self.input.pointer_modality.remove(&document)
            }
        };
    }

    /// Most recent input modality recorded for `document`.
    pub fn input_modality(&self, document: DocumentId) -> InputModality {
        self.input
            .last_modality
            .get(&document)
            .copied()
            .unwrap_or(InputModality::Programmatic)
    }

    /// Effective focus policy for `id` (explicit override if any, else derived
    /// from `InteractionState::focusable`, and always `None` when disabled).
    pub fn focus_policy(&self, id: StableNodeId) -> crate::FocusPolicy {
        if !self.contains(id) {
            return crate::FocusPolicy::None;
        }
        let base = match self.input.focus_policies.get(&id).copied() {
            Some(policy) => policy,
            None => {
                if self.record(id).interaction.focusable {
                    crate::FocusPolicy::Strong
                } else {
                    crate::FocusPolicy::None
                }
            }
        };
        if base == crate::FocusPolicy::None || self.is_disabled_in_chain(id) {
            crate::FocusPolicy::None
        } else {
            base
        }
    }

    pub fn explicit_focus_policy(&self, id: StableNodeId) -> Option<crate::FocusPolicy> {
        self.input.focus_policies.get(&id).copied()
    }

    pub fn focus_neighbors(&self, id: StableNodeId) -> crate::FocusNeighbors {
        self.input
            .focus_neighbors
            .get(&id)
            .copied()
            .unwrap_or_default()
    }

    pub fn directional_focus_scope(
        &self,
        id: StableNodeId,
    ) -> Option<crate::DirectionalFocusScope> {
        self.input.directional_scopes.get(&id).copied()
    }

    pub(crate) fn has_directional_focus_scopes(&self) -> bool {
        !self.input.directional_scopes.is_empty()
    }

    pub fn is_disabled_in_chain(&self, mut id: StableNodeId) -> bool {
        loop {
            let Some(record) = self.nodes.get(id) else {
                return false;
            };
            if self.nodes.accessibility(id).disabled {
                return true;
            }
            let Some(parent) = record.hierarchy.parent else {
                return false;
            };
            id = parent;
        }
    }

    pub fn focus_counters(&self) -> crate::FocusCounters {
        self.input.focus_counters
    }

    pub(crate) fn record_focus_navigation_query(&mut self, candidates_considered: u64) {
        self.input.focus_counters.navigation_queries += 1;
        self.input.focus_counters.navigation_candidates_considered += candidates_considered;
        nana_diagnostics::metric!(nana_diagnostics::framework::runtime::FOCUS_NAVIGATION_QUERIES);
        if candidates_considered > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::FOCUS_NAVIGATION_CANDIDATES,
                candidates_considered
            );
        }
    }

    pub(crate) fn is_focus_trap_root_active(&self, root: StableNodeId) -> bool {
        let Some(record) = self.nodes.get(root) else {
            return false;
        };
        if !self.is_mounted(root)
            || !self.nodes.accessibility(root).modal
            || self.surface_closed(root)
            || !self.is_overlay_reachable(root)
        {
            return false;
        }
        record.hierarchy.parent.is_some_and(|host| {
            self.overlay_host(host)
                .is_some_and(|state| state.active == Some(root))
        })
    }

    pub(crate) fn sync_focus_trap(&mut self, root: StableNodeId) {
        let active = self.is_focus_trap_root_active(root);
        let was_active = self.input.active_focus_traps.contains(&root);
        if active == was_active {
            return;
        }
        if active {
            self.input.active_focus_traps.insert(root);
            self.input.focus_counters.trap_enters += 1;
            nana_diagnostics::metric!(nana_diagnostics::framework::runtime::FOCUS_TRAP_ENTERS);
        } else {
            self.input.active_focus_traps.remove(&root);
            self.input.focus_counters.trap_exits += 1;
            nana_diagnostics::metric!(nana_diagnostics::framework::runtime::FOCUS_TRAP_EXITS);
        }
        let count = self.input.active_focus_traps.len() as u64;
        self.input.focus_counters.traps_active = count;
        nana_diagnostics::metric!(
            nana_diagnostics::framework::runtime::FOCUS_TRAPS_ACTIVE,
            count
        );
    }

    pub(crate) fn sync_active_focus_traps(&mut self) {
        if self.input.active_focus_traps.is_empty() {
            return;
        }
        let roots: Vec<StableNodeId> = self.input.active_focus_traps.iter().copied().collect();
        for root in roots {
            self.sync_focus_trap(root);
        }
    }

    /// The focused node, when focus should also be *shown*.
    ///
    /// Same answer as [`Self::focused`] except right after a pointer press put
    /// it on a control that takes no typing: a clicked button is focused and
    /// does not say so. A text field that takes typing always says so, as the
    /// web's `:focus-visible` holds for any element that takes keyboard input:
    /// the next key goes there, however the caret got in. Paint asks this one;
    /// hit-testing, IME and the accessibility tree keep asking
    /// [`Self::focused`], because focus is still focus — only its indicator is
    /// conditional.
    pub fn focus_visible(&self, document: DocumentId) -> Option<StableNodeId> {
        let focused = self.focused(document)?;
        if self.input.focus_from_pointer.contains(&document) && !self.takes_typing(focused) {
            return None;
        }
        Some(focused)
    }

    /// A text field the user can type into now: an editor that is neither
    /// disabled nor read-only.
    pub(super) fn takes_typing(&self, id: StableNodeId) -> bool {
        self.nodes.text_input(id).is_some() && self.nodes.accessibility(id).editable
    }

    pub fn focused_text_input(
        &self,
        document: DocumentId,
    ) -> Option<(StableNodeId, crate::TextInputView<'_>)> {
        let id = self.focused(document)?;
        Some((id, self.text_input(id)?))
    }
}
