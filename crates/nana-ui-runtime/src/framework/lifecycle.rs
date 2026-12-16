//! AppContext lifecycle operations.

use super::*;
use crate::{NodeStyle, Stack, Text};

#[derive(Clone)]
pub(crate) struct MenuScrollSlot {
    pub scroll_port: StableNodeId,
    pub was_open: bool,
    pub last_body_children: Vec<StableNodeId>,
}

fn popover_has_trigger(popover: &crate::Popover) -> bool {
    !popover.trigger.is_empty()
        || popover.trigger_icon.is_some()
        || popover.trigger_trailing_icon.is_some()
        || popover.trigger_content.is_some()
}

fn hover_card_has_trigger(card: &crate::HoverCard) -> bool {
    !card.trigger.is_empty() || card.trigger_icon.is_some() || card.trigger_image.is_some()
}

impl AppContext {
    pub(crate) fn assemble_triggered_menu_scroll<C: Send + 'static>(
        &mut self,
        entity: Entity<C>,
    ) -> Result<bool, FrameworkError> {
        let menu_id = entity.id;
        let (open, has_trigger, trigger_content) =
            if let Some(menu) = self.view_entity::<crate::ActionMenu>(menu_id) {
                self.read(menu, |m| {
                    (
                        m.popover.open,
                        popover_has_trigger(&m.popover),
                        m.popover.trigger_content,
                    )
                })?
            } else if let Some(popover) = self.view_entity::<crate::Popover>(menu_id) {
                self.read(popover, |p| {
                    (p.open, popover_has_trigger(p), p.trigger_content)
                })?
            } else if let Some(card) = self.view_entity::<crate::HoverCard>(menu_id) {
                self.read(card, |h| (h.open, hover_card_has_trigger(h), None))?
            } else {
                return Ok(false);
            };
        self.assemble_menu_scroll_container(menu_id, open, has_trigger, false, trigger_content)
    }

    pub(crate) fn assemble_anchored_menu_scroll(
        &mut self,
        entity: Entity<crate::AnchoredActionMenu>,
    ) -> Result<bool, FrameworkError> {
        let menu_id = entity.id;
        let open = self.read(entity, |m| m.open)?;
        self.assemble_menu_scroll_container(menu_id, open, true, true, None)
    }

    pub(crate) fn assemble_menu_scroll_container(
        &mut self,
        menu_id: StableNodeId,
        open: bool,
        supports_scroll: bool,
        fill_parent: bool,
        leading_slot: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let Some(document) = self.world.node(menu_id).map(|node| node.document) else {
            return Ok(false);
        };
        let existing = self.assembled_slot::<MenuScrollSlot>(menu_id).cloned();
        let existing_port = existing.as_ref().and_then(|slot| {
            (self.world.contains(slot.scroll_port)
                && self
                    .view_entity::<crate::ScrollView>(slot.scroll_port)
                    .is_some())
            .then_some(slot)
        });
        let menu_children = self
            .world
            .node(menu_id)
            .map(|node| node.children.to_vec())
            .unwrap_or_default();
        if existing_port.is_none() {
            let live_leading = leading_slot.filter(|&id| self.world.contains(id));
            let has_body_children = menu_children
                .iter()
                .any(|&child| Some(child) != live_leading);
            if !(open && supports_scroll && has_body_children) {
                if open && supports_scroll {
                    self.watch_child_structure(menu_id, None);
                }
                return Ok(false);
            }
        }
        let (scroll_port, existed, prev_open, prev_children) = match existing_port {
            Some(slot) => (
                slot.scroll_port,
                true,
                slot.was_open,
                slot.last_body_children.clone(),
            ),
            None => {
                let mut scroll =
                    crate::ScrollView::new(crate::ScrollAxes::Vertical).clear_scrollbar_lane();
                scroll.scrollbars = Some(nana_ui_core::ScrollbarVisibility::Always);
                let mut layout = nana_ui_core::LayoutStyle {
                    direction: Some(nana_ui_core::FlexDirection::Column),
                    ..nana_ui_core::LayoutStyle::default()
                };
                if fill_parent {
                    layout.width = Some(nana_ui_core::LengthSpec::Fill);
                    layout.min_width = Some(nana_ui_core::LengthSpec::Px(0.0));
                    layout.min_height = Some(nana_ui_core::LengthSpec::Px(0.0));
                    layout.flex_grow = Some(1.0);
                    layout.flex_shrink = Some(1.0);
                    layout.allow_shrink = true;
                }
                scroll.style = NodeStyle {
                    layout: Arc::new(layout),
                    ..NodeStyle::default()
                };
                let created = self.create_component(document, scroll)?;
                (created.id, false, open, Vec::new())
            }
        };

        let live_leading = leading_slot.filter(|&id| {
            id != scroll_port
                && self.world.contains(id)
                && (menu_children.contains(&id)
                    || self
                        .world
                        .node(scroll_port)
                        .is_some_and(|node| node.children.contains(&id)))
        });
        let port_children = self
            .world
            .node(scroll_port)
            .map(|node| node.children.to_vec())
            .unwrap_or_default();
        let has_stray = menu_children
            .iter()
            .any(|&child| child != scroll_port && Some(child) != live_leading);
        let leading_in_port = live_leading.is_some_and(|lead| port_children.contains(&lead));
        let next_port_children = if has_stray || leading_in_port {
            let mut next = Vec::with_capacity(port_children.len() + menu_children.len());
            for &child in &port_children {
                if child != scroll_port && Some(child) != live_leading {
                    next.push(child);
                }
            }
            for &child in &menu_children {
                if child != scroll_port && Some(child) != live_leading {
                    next.push(child);
                }
            }
            next
        } else {
            port_children.clone()
        };

        let mut changed = !existed;
        if next_port_children != port_children {
            self.reconcile_children(scroll_port, &next_port_children)?;
            changed = true;
        }

        let mut desired_menu_children = Vec::with_capacity(2);
        if let Some(lead) = live_leading {
            desired_menu_children.push(lead);
        }
        desired_menu_children.push(scroll_port);
        if desired_menu_children != menu_children {
            self.reconcile_children(menu_id, &desired_menu_children)?;
            changed = true;
        }

        self.retarget_fragments(menu_id, scroll_port);
        self.watch_child_structure(menu_id, Some(scroll_port));

        let keep_open_pending = self.lifecycle.pending_keep_open_menu_scroll_reset == Some(menu_id);
        let children_changed = !prev_children.is_empty() && next_port_children != prev_children;
        let replaced_all = !prev_children.is_empty()
            && !next_port_children.is_empty()
            && prev_children
                .iter()
                .all(|old| !next_port_children.contains(old));
        let should_reset_scroll = !open
            || open != prev_open
            || (open && children_changed && (keep_open_pending || replaced_all));
        if should_reset_scroll {
            if keep_open_pending {
                self.lifecycle.pending_keep_open_menu_scroll_reset = None;
            }
            self.reset_menu_scroll_port(scroll_port)?;
        }

        self.set_assembled_slot(
            menu_id,
            MenuScrollSlot {
                scroll_port,
                was_open: open,
                last_body_children: next_port_children,
            },
        );
        Ok(changed)
    }

    pub(crate) fn menu_scroll_port(&self, menu_id: StableNodeId) -> Option<StableNodeId> {
        self.assembled_slot::<MenuScrollSlot>(menu_id)
            .map(|slot| slot.scroll_port)
            .filter(|&id| self.world.contains(id))
    }

    pub(crate) fn reset_menu_scroll_port(
        &mut self,
        scroll_port: StableNodeId,
    ) -> Result<(), FrameworkError> {
        self.component_lifecycle.wheel_scrolls.remove(&scroll_port);
        self.stop_touch_fling(scroll_port);
        if self
            .world
            .scroll_offset(scroll_port)
            .is_some_and(|offset| offset != crate::ScrollOffset::default())
        {
            self.scroll_to(
                Entity::<crate::ScrollView>::from_stable_id(scroll_port),
                crate::ScrollOffset::default(),
            )?;
        }
        Ok(())
    }
    /// Atomically attach and order a ListItem's typed slots. Every named slot
    /// must be unique and live in the row's document; arbitrary body children
    /// added via `.children(..)` stay in order between the leading and trailing
    /// slots.
    ///
    /// The content slot is the row's child. A side slot is too, unless the
    /// row puts its slots on its first line ([`crate::TrailingAlign`]): it
    /// then sits in a band the row owns, a child of the row between the row
    /// and the slot. The row keeps that in step with its alignment.
    pub fn set_list_item_slots(
        &mut self,
        item: Entity<ListItem>,
        slots: ListItemSlots,
    ) -> Result<bool, FrameworkError> {
        let will_need_copy = self.read(item, |row| {
            slots.content.is_none()
                && (row.after_label.is_some()
                    || (row.content_has_atoms()
                        && (slots.leading.is_some() || slots.trailing.is_some())))
        })?;
        if will_need_copy && self.world.inline_record(item.id).is_some() {
            let mut clear = MutationQueue::new();
            clear.set_text(item.id, crate::TextContent { value: "".into() });
            self.commit_mutations(clear)?;
        }
        let mut changed = self.sync_list_item_children(item, slots)?;
        if will_need_copy
            || self
                .assembled_slot::<crate::view_components::ListItemAssembled>(item.id)
                .is_some()
        {
            changed |= self.assemble_list_item(item)?;
        }
        Ok(changed)
    }

    pub(crate) fn assemble_list_item(
        &mut self,
        item: Entity<ListItem>,
    ) -> Result<bool, FrameworkError> {
        let mut changed = self.assemble_list_item_copy(item)?;
        let slots = self.read(item, |row| row.slots)?;
        changed |= self.sync_list_item_children(item, slots)?;
        if changed || self.read(item, |row| row.trailing_tools)? {
            self.reproject_component(item)?;
        }
        Ok(changed)
    }

    fn assemble_list_item_copy(&mut self, item: Entity<ListItem>) -> Result<bool, FrameworkError> {
        let document = self
            .world
            .node(item.id)
            .ok_or(FrameworkError::MissingView(item.id))?
            .document;
        let (after_label, content, inline_content, label, note, detail, needs_copy) =
            self.read(item, |row| {
                (
                    row.after_label,
                    row.slots.content,
                    row.content.clone(),
                    row.label.clone(),
                    row.note.clone(),
                    row.detail.clone(),
                    row.needs_assembled_copy(),
                )
            })?;
        let existing_assembled = self
            .assembled_slot::<crate::view_components::ListItemAssembled>(item.id)
            .cloned()
            .unwrap_or_default();
        let (copy_slot, label_line_slot, label_slot, note_slot, detail_slot) = (
            existing_assembled.copy_slot,
            existing_assembled.label_line_slot,
            existing_assembled.label_slot,
            existing_assembled.note_slot,
            existing_assembled.detail_slot,
        );
        let live = |cx: &Self, id: Option<StableNodeId>| id.filter(|id| cx.world.contains(*id));
        let mark = if content.is_none() {
            live(self, after_label)
        } else {
            None
        };
        let should_assemble =
            needs_copy && content.is_none() && (mark.is_some() || inline_content.is_some());
        if !should_assemble {
            let mut cleared = false;
            if let Some(line) = live(self, label_line_slot) {
                self.reconcile_children(line, &[])?;
            }
            if let Some(label_id) = live(self, label_slot) {
                self.reconcile_children(label_id, &[])?;
            }
            if let Some(copy) = live(self, copy_slot) {
                self.reconcile_children(copy, &[])?;
                self.remove_view(
                    Entity::<crate::view_components::ListItemCopy>::from_stable_id(copy),
                )?;
                cleared = true;
            }
            if let Some(line) = live(self, label_line_slot) {
                self.remove_view(Entity::<Stack>::from_stable_id(line))?;
            }
            for slot in [label_slot, note_slot, detail_slot] {
                if let Some(id) = live(self, slot) {
                    self.remove_view(Entity::<Text>::from_stable_id(id))?;
                }
            }
            if copy_slot.is_some()
                || label_line_slot.is_some()
                || label_slot.is_some()
                || note_slot.is_some()
                || detail_slot.is_some()
            {
                let mut assembled = existing_assembled;
                assembled.copy_slot = None;
                assembled.label_line_slot = None;
                assembled.label_slot = None;
                assembled.note_slot = None;
                assembled.detail_slot = None;
                if assembled.is_empty() {
                    self.take_assembled_slot::<crate::view_components::ListItemAssembled>(item.id);
                } else {
                    self.set_assembled_slot(item.id, assembled);
                }
                cleared = true;
            }
            return Ok(cleared);
        }

        let label_text_style = |hidden: bool| {
            let mut style = NodeStyle::default();
            style.text_vertical_alignment = crate::TextVerticalAlignment::Center;
            let layout = Arc::make_mut(&mut style.layout);
            layout.flex_shrink = Some(1.0);
            layout.allow_shrink = true;
            layout.min_width = Some(LengthSpec::Px(0.0));
            layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
            layout.text_overflow_ellipsis = true;
            layout.hidden = hidden;
            style
        };
        let secondary_style = |hidden: bool, is_detail: bool| {
            let mut style = NodeStyle {
                foreground: Some(nana_ui_core::SemanticColorRole::Muted),
                type_role: Some(nana_ui_core::TypeRole::Meta),
                type_weight: Some(nana_ui_core::TextWeight::Regular),
                text_vertical_alignment: crate::TextVerticalAlignment::Center,
                ..NodeStyle::default()
            };
            let layout = Arc::make_mut(&mut style.layout);
            // Match `list_text_parts`: `detail` fills whatever room `line`
            // leaves (down to `min_secondary_width` = `SpacingStep::Xxxl`) so
            // `line` never loses even a sub-pixel of width to `detail`
            // overflow and never false-triggers `text-overflow: ellipsis`.
            layout.allow_shrink = true;
            layout.text_overflow_ellipsis = true;
            layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
            layout.hidden = hidden;
            if is_detail {
                layout.flex_grow = Some(1.0);
                layout.flex_shrink = Some(0.0);
                layout.min_width = Some(LengthSpec::Px(nana_ui_core::space::XXXL));
                layout.theme.min_width =
                    Some(crate::theme_intent::space(nana_ui_core::SpacingStep::Xxxl));
                layout.text_align = nana_ui_core::TextAlignSpec::End;
            } else {
                layout.flex_shrink = Some(1024.0);
                layout.min_width = Some(LengthSpec::Px(0.0));
                layout.logical_edges.margin.inline_start =
                    Some(LengthSpec::Px(nana_ui_core::space::XXS));
                layout.resolve_logical_box_edges();
            }
            style
        };

        let mut changed = false;
        let label_atoms: Vec<StableNodeId> = inline_content
            .as_deref()
            .map(|inline| inline.atoms().iter().map(|atom| atom.node).collect())
            .unwrap_or_default();
        let label_id = match live(self, label_slot) {
            Some(id) => {
                self.update_component(Entity::<Text>::from_stable_id(id), |text, _| {
                    let style = label_text_style(label.is_empty());
                    if text.value != label || text.content != inline_content || text.style != style
                    {
                        text.value = label.clone();
                        text.content = inline_content.clone();
                        text.style = style;
                    }
                })?;
                id
            }
            None => {
                changed = true;
                let mut component = Text::new(label.clone())
                    .decorative()
                    .style(label_text_style(label.is_empty()));
                component.content = inline_content.clone();
                self.create_detached_component(document, component)?
                    .stable_id()
            }
        };
        changed |= self.reconcile_children(label_id, &label_atoms)?;
        let note_id = match (live(self, note_slot), !note.is_empty()) {
            (Some(id), _) => {
                self.update_component(Entity::<Text>::from_stable_id(id), |text, _| {
                    let style = secondary_style(note.is_empty(), false);
                    if text.value != note || text.style != style {
                        text.value = note.clone();
                        text.style = style;
                    }
                })?;
                Some(id)
            }
            (None, true) => {
                changed = true;
                Some(
                    self.create_detached_component(
                        document,
                        Text::new(note.clone())
                            .decorative()
                            .style(secondary_style(false, false)),
                    )?
                    .stable_id(),
                )
            }
            (None, false) => None,
        };
        let detail_id = match (live(self, detail_slot), !detail.is_empty()) {
            (Some(id), _) => {
                self.update_component(Entity::<Text>::from_stable_id(id), |text, _| {
                    let style = secondary_style(detail.is_empty(), true);
                    if text.value != detail || text.style != style {
                        text.value = detail.clone();
                        text.style = style;
                    }
                })?;
                Some(id)
            }
            (None, true) => {
                changed = true;
                Some(
                    self.create_detached_component(
                        document,
                        Text::new(detail.clone())
                            .decorative()
                            .style(secondary_style(false, true)),
                    )?
                    .stable_id(),
                )
            }
            (None, false) => None,
        };
        let line_id = match live(self, label_line_slot) {
            Some(id) => id,
            None => {
                changed = true;
                let line = Stack::row(0.0)
                    .shrink(1.0)
                    .align(nana_ui_core::AlignSpec::Center)
                    .with_layout(|layout| {
                        layout.allow_shrink = true;
                        layout.min_width = Some(LengthSpec::Px(0.0));
                        layout.gap = Some(LengthSpec::Px(nana_ui_core::space::XS));
                        layout.theme.gap =
                            Some(crate::theme_intent::space(nana_ui_core::SpacingStep::Xs));
                    });
                self.create_detached_component(document, line)?.stable_id()
            }
        };
        let copy_id = match live(self, copy_slot) {
            Some(id) => id,
            None => {
                changed = true;
                self.create_detached_component(document, crate::view_components::ListItemCopy)?
                    .stable_id()
            }
        };
        let line_children: Vec<_> = std::iter::once(label_id)
            .chain(mark)
            .chain(note_id)
            .collect();
        changed |= self.reconcile_children(line_id, &line_children)?;
        let copy_children: Vec<_> = std::iter::once(line_id).chain(detail_id).collect();
        changed |= self.reconcile_children(copy_id, &copy_children)?;
        if copy_slot != Some(copy_id)
            || label_line_slot != Some(line_id)
            || label_slot != Some(label_id)
            || note_slot != note_id
            || detail_slot != detail_id
        {
            let mut assembled = existing_assembled;
            assembled.copy_slot = Some(copy_id);
            assembled.label_line_slot = Some(line_id);
            assembled.label_slot = Some(label_id);
            assembled.note_slot = note_id;
            assembled.detail_slot = detail_id;
            self.set_assembled_slot(item.id, assembled);
            changed = true;
        }
        Ok(changed)
    }

    fn sync_list_item_children(
        &mut self,
        item: Entity<ListItem>,
        slots: ListItemSlots,
    ) -> Result<bool, FrameworkError> {
        let banded = self.read(item, ListItem::bands_slots)?;
        let existing_assembled = self
            .assembled_slot::<crate::view_components::ListItemAssembled>(item.id)
            .cloned()
            .unwrap_or_default();
        let copy_slot = existing_assembled.copy_slot;
        let trailing_auto_margin = existing_assembled.trailing_auto_margin;
        let ordered = [slots.leading, slots.content, slots.trailing]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let unique = ordered.iter().copied().collect::<HashSet<_>>();
        if unique.len() != ordered.len() {
            return Err(FrameworkError::InvalidListItemSlots {
                item: item.id,
                slot: None,
            });
        }
        let item_node = self
            .world
            .node(item.id)
            .ok_or(FrameworkError::MissingView(item.id))?;
        let invalid = |slot| FrameworkError::InvalidListItemSlots {
            item: item.id,
            slot: Some(slot),
        };
        let inline_atoms: Vec<StableNodeId> = if copy_slot.is_none() && slots.content.is_none() {
            self.read(item, |row| {
                row.content
                    .as_deref()
                    .map(|content| {
                        content
                            .atoms()
                            .iter()
                            .map(|atom| atom.node)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })?
            .into_iter()
            .filter(|id| self.world.contains(*id))
            .collect()
        } else {
            Vec::new()
        };
        let mut bands = Vec::new();
        let mut extra_body = Vec::new();
        let mut tooltip_anchors = Vec::new();
        for &child in &item_node.children {
            if unique.contains(&child) || Some(child) == copy_slot || inline_atoms.contains(&child)
            {
                continue;
            }
            if crate::view_components::is_list_item_band(&self.world, child) {
                bands.push(child);
                continue;
            }
            if self.world.element_tag(child) == Some(TOOLTIP_ANCHOR_TAG) {
                tooltip_anchors.push(child);
                continue;
            }
            extra_body.push(child);
        }
        for &slot in &ordered {
            let Some(node) = self.world.node(slot) else {
                return Err(invalid(slot));
            };
            if node.document != item_node.document
                || node
                    .parent
                    .is_some_and(|parent| parent != item.id && !bands.contains(&parent))
            {
                return Err(invalid(slot));
            }
        }
        // Each side slot keeps the band it is in, or gets a new one.
        let mut created = Vec::new();
        let mut side = |slot: Option<StableNodeId>| {
            slot.map(|slot| {
                if !banded {
                    return (slot, None);
                }
                let band = crate::view_components::list_item_band(&self.world, item.id, slot)
                    .unwrap_or_else(|| {
                        let band = self.allocate_id();
                        created.push(band);
                        band
                    });
                (slot, Some(band))
            })
        };
        let leading = side(slots.leading);
        let trailing = side(slots.trailing);
        let middle = slots.content.or(copy_slot);
        let has_body = middle.is_some() || !extra_body.is_empty();
        let mut children = Vec::new();
        if let Some((slot, band)) = leading {
            children.push(band.unwrap_or(slot));
        }
        if let Some(middle) = middle {
            children.push(middle);
        }
        children.extend(inline_atoms);
        children.extend(extra_body.iter().copied());
        if let Some((slot, band)) = trailing {
            children.push(band.unwrap_or(slot));
        }
        children.extend(tooltip_anchors);
        let held = [leading, trailing]
            .into_iter()
            .flatten()
            .filter_map(|(slot, band)| band.map(|band| (band, slot)))
            .collect::<Vec<_>>();
        let dropped = bands
            .iter()
            .copied()
            .filter(|band| !children.contains(band))
            .collect::<Vec<_>>();
        let auto_margin_target = if has_body && !banded {
            slots.trailing.filter(|&trailing| {
                self.world.node_style(trailing).is_none_or(|style| {
                    style.layout.logical_edges.margin.inline_start.is_none()
                        && style.layout.margin_left.is_none()
                })
            })
        } else {
            None
        };
        let changed = item_node.children != children
            || held
                .iter()
                .any(|&(band, slot)| self.world.child_ids(band) != [slot])
            || self.read(item, |row| row.slots != slots)?
            || (auto_margin_target.is_some() && trailing_auto_margin != auto_margin_target);
        if !changed {
            return Ok(false);
        }
        // The bands' looks follow the row; a new band's go in with it.
        let mut looks = MutationQueue::new();
        self.read(item, |row| {
            for &(band, slot) in &held {
                row.project_band(
                    band,
                    Some(slot) == slots.trailing,
                    has_body,
                    &self.world,
                    &mut looks,
                );
            }
        })?;
        let item_id = item.id;
        let document = item_node.document;
        if auto_margin_target.is_some() {
            let mut assembled = existing_assembled;
            assembled.trailing_auto_margin = auto_margin_target;
            self.set_assembled_slot(item_id, assembled);
        }
        self.update_component(item, |row, cx| {
            row.slots = slots;
            let mutations = cx.mutations();
            for &band in &created {
                mutations.create(
                    band,
                    document,
                    NodeKind::Element {
                        tag: crate::view_components::LIST_ITEM_BAND_TAG.into(),
                    },
                );
            }
            mutations.append(looks);
            for &(band, slot) in &held {
                mutations.insert(band, slot, None);
            }
            for &child in &children {
                mutations.insert(item_id, child, None);
            }
            for &band in &dropped {
                mutations.despawn_subtree(band);
            }
        })?;
        Ok(true)
    }

    /// Place the slots a view wrote into a modal surface
    /// (`TypeBehavior::slot_assembler`).
    pub(crate) fn assemble_modal_slots<C: ModalSurface>(
        &mut self,
        modal: Entity<C>,
    ) -> Result<bool, FrameworkError> {
        let slots = self.read(modal, |modal| modal.slots().clone())?;
        self.set_modal_slots(modal, slots)
    }

    /// Atomically validate and attach an EmptyState's application-owned action.
    /// Intrinsic icon and message content remain fields of EmptyState.
    pub fn set_empty_state_action(
        &mut self,
        empty: Entity<EmptyState>,
        action: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let current = self.read(empty, |empty| empty.action)?;
        let owned_current = self.validate_feedback_action(empty.id, current, action)?;
        let ordered = action.into_iter().collect::<Vec<_>>();
        let changed = current != action
            || self
                .world
                .node(empty.id)
                .is_some_and(|node| node.children != ordered);
        if !changed {
            return Ok(false);
        }
        let parent = empty.id;
        self.update_component(empty, |empty, cx| {
            empty.action = action;
            if let Some(current) = owned_current
                && Some(current) != action
            {
                cx.mutations().park_subtree(current);
            }
            if let Some(action) = action {
                cx.mutations().insert(parent, action, None);
            }
        })?;
        Ok(true)
    }

    /// Atomically validate and attach a FormField's application-owned control.
    pub fn set_form_field_control(
        &mut self,
        field: Entity<FormField>,
        control: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let current = self.read(field, |field| field.control)?;
        let owned_current = self.validate_feedback_action(field.id, current, control)?;
        let ordered = control.into_iter().collect::<Vec<_>>();
        let changed = current != control
            || self
                .world
                .node(field.id)
                .is_some_and(|node| node.children != ordered);
        if !changed {
            return Ok(false);
        }
        let parent = field.id;
        self.update_component(field, |field, cx| {
            field.control = control;
            if let Some(current) = owned_current
                && Some(current) != control
            {
                cx.mutations().park_subtree(current);
            }
            if let Some(control) = control {
                cx.mutations().insert(parent, control, None);
            }
        })?;
        Ok(true)
    }

    /// Atomically replaces a modal's application-owned direct children.
    /// Removed children remain alive and parked so their view state and handlers
    /// can be remounted by identity.
    pub fn set_modal_slots<C: ModalSurface>(
        &mut self,
        modal: Entity<C>,
        slots: ModalSlots,
    ) -> Result<bool, FrameworkError> {
        let current = self.read(modal, |modal| modal.slots().clone())?;
        let current_order = current.ordered();
        let ordered = slots.ordered();
        let unique = ordered.iter().copied().collect::<HashSet<_>>();
        if unique.len() != ordered.len() {
            return Err(FrameworkError::InvalidModalSlots {
                parent: modal.id,
                slot: None,
            });
        }
        let parent_node = self
            .world
            .node(modal.id)
            .ok_or(FrameworkError::MissingView(modal.id))?;
        // The view field is public API, but never trusted as ownership proof.
        // A builder-declared first mount is the only field/tree mismatch allowed.
        if parent_node.children != current_order
            && !(parent_node.children.is_empty() && current_order == ordered)
        {
            return Err(FrameworkError::InvalidModalSlots {
                parent: modal.id,
                slot: parent_node
                    .children
                    .first()
                    .copied()
                    .or(current_order.first().copied()),
            });
        }
        for slot in &ordered {
            let Some(node) = self.world.node(*slot) else {
                return Err(FrameworkError::InvalidModalSlots {
                    parent: modal.id,
                    slot: Some(*slot),
                });
            };
            if *slot == modal.id
                || node.document != parent_node.document
                || node.parent.is_some_and(|owner| owner != modal.id)
                || (node.parent.is_none()
                    && self.world.mount_state(*slot) != Some(crate::MountState::Parked))
            {
                return Err(FrameworkError::InvalidModalSlots {
                    parent: modal.id,
                    slot: Some(*slot),
                });
            }
        }
        if current == slots && parent_node.children == ordered {
            return Ok(false);
        }
        let removed = parent_node
            .children
            .iter()
            .copied()
            .filter(|child| !unique.contains(child))
            .collect::<Vec<_>>();
        let parent = modal.id;
        self.update_component(modal, |modal, cx| {
            *modal.slots_mut() = slots;
            for child in removed {
                cx.mutations().park_subtree(child);
            }
            for child in ordered {
                cx.mutations().insert(parent, child, None);
            }
        })?;
        Ok(true)
    }

    /// Builds the cancel and confirm actions of a [`ConfirmDialog`] and places
    /// its slots, so the common case needs no slot plumbing.
    ///
    /// Slots given to the dialog before (a view's `.body`, `.footer`,
    /// `.close_action`, `.cancel`, `.secondary`, `.confirm`, or the matching
    /// builder methods)
    /// are placed as they are; a missing cancel or confirm action is made from
    /// [`crate::ConfirmDialog::cancel_label`] / `confirm_label`. Idempotent:
    /// afterwards it refreshes the label and disabled state of the buttons it
    /// made, never of ones it was given. Returns whether it placed the slots.
    /// A dialog populated with [`Self::set_confirm_slots`] keeps those slots.
    pub fn assemble_confirm_dialog(
        &mut self,
        dialog: Entity<crate::ConfirmDialog>,
    ) -> Result<bool, FrameworkError> {
        let document = self
            .world
            .node(dialog.id)
            .ok_or(FrameworkError::MissingView(dialog.id))?
            .document;
        let strings = self.world.framework_strings().clone();
        let (confirm_label, cancel_label, danger, busy, existing, requested) =
            self.read(dialog, |dialog| {
                (
                    dialog
                        .confirm_label
                        .clone()
                        .unwrap_or_else(|| Arc::clone(&strings.dialog_confirm)),
                    dialog
                        .cancel_label
                        .clone()
                        .unwrap_or_else(|| Arc::clone(&strings.dialog_cancel)),
                    dialog.danger,
                    dialog.busy,
                    dialog.confirm_slots().cloned(),
                    dialog.requested_slots().clone(),
                )
            })?;

        if let Some(slots) = existing
            .filter(|slots| self.world.contains(slots.cancel) && self.world.contains(slots.confirm))
        {
            let made = [
                (requested.cancel.is_none(), slots.cancel, &cancel_label),
                (requested.confirm.is_none(), slots.confirm, &confirm_label),
            ];
            for (made, button, label) in made {
                if made {
                    self.update_component(
                        Entity::<crate::Button>::from_stable_id(button),
                        |button, _| {
                            button.label = label.to_string();
                            button.disabled = busy;
                        },
                    )?;
                }
            }
            return Ok(false);
        }

        let cancel = match requested.cancel {
            Some(cancel) => cancel,
            None => self
                .create_detached_component(
                    document,
                    crate::Button::new(cancel_label.as_ref())
                        .kind(nana_ui_core::ButtonKind::Ghost)
                        .disabled(busy),
                )?
                .stable_id(),
        };
        let confirm = match requested.confirm {
            Some(confirm) => confirm,
            None => self
                .create_detached_component(
                    document,
                    crate::Button::new(confirm_label.as_ref())
                        .kind(if danger {
                            nana_ui_core::ButtonKind::Danger
                        } else {
                            nana_ui_core::ButtonKind::Primary
                        })
                        .disabled(busy),
                )?
                .stable_id(),
        };
        self.set_confirm_slots(
            dialog,
            crate::ConfirmSlots {
                title_icon: requested.title_icon,
                body: requested.body,
                footer: requested.footer,
                close_action: requested.close_action,
                cancel,
                secondary: requested.secondary,
                confirm,
            },
        )?;
        Ok(true)
    }

    pub fn set_confirm_slots(
        &mut self,
        confirm: Entity<crate::ConfirmDialog>,
        slots: crate::ConfirmSlots,
    ) -> Result<bool, FrameworkError> {
        let modal_slots = slots.modal_slots();
        let current = self.read(confirm, |confirm| confirm.slots().clone())?;
        let ordered = modal_slots.ordered();
        let unique = ordered.iter().copied().collect::<HashSet<_>>();
        let parent_node = self
            .world
            .node(confirm.id)
            .ok_or(FrameworkError::MissingView(confirm.id))?;
        if unique.len() != ordered.len()
            || (parent_node.children != current.ordered()
                && !(parent_node.children.is_empty() && current.ordered() == ordered))
        {
            return Err(FrameworkError::InvalidModalSlots {
                parent: confirm.id,
                slot: None,
            });
        }
        for slot in &ordered {
            let node = self
                .world
                .node(*slot)
                .ok_or(FrameworkError::InvalidModalSlots {
                    parent: confirm.id,
                    slot: Some(*slot),
                })?;
            if node.document != parent_node.document
                || node.parent.is_some_and(|owner| owner != confirm.id)
                || (node.parent.is_none()
                    && self.world.mount_state(*slot) != Some(crate::MountState::Parked))
            {
                return Err(FrameworkError::InvalidModalSlots {
                    parent: confirm.id,
                    slot: Some(*slot),
                });
            }
        }
        let typed_changed =
            self.read(confirm, |confirm| confirm.confirm_slots() != Some(&slots))?;
        if current == modal_slots && parent_node.children == ordered && !typed_changed {
            return Ok(false);
        }
        let removed = parent_node
            .children
            .iter()
            .copied()
            .filter(|child| !unique.contains(child))
            .collect::<Vec<_>>();
        let parent = confirm.id;
        self.update_component(confirm, |confirm, cx| {
            *confirm.slots_mut() = modal_slots;
            confirm.set_confirm_slots_state(slots);
            for child in removed {
                cx.mutations().park_subtree(child);
            }
            for child in ordered {
                cx.mutations().insert(parent, child, None);
            }
        })?;
        Ok(true)
    }

    pub fn set_confirm_state(
        &mut self,
        confirm: Entity<crate::ConfirmDialog>,
        busy: bool,
        danger: bool,
    ) -> Result<bool, FrameworkError> {
        if self.read(confirm, |confirm| {
            confirm.busy == busy && confirm.danger == danger
        })? {
            return Ok(false);
        }
        let node = self
            .world
            .node(confirm.id)
            .ok_or(FrameworkError::MissingView(confirm.id))?;
        let document = node.document;
        let action_roots = self.read(confirm, |confirm| {
            confirm
                .slots()
                .close_action
                .into_iter()
                .chain(confirm.slots().actions.iter().copied())
                .collect::<HashSet<_>>()
        })?;
        let release_focus = busy
            && self.world.focused(document).is_some_and(|id| {
                action_roots
                    .iter()
                    .any(|root| self.overlay_descendant(*root, id))
            });
        let root = confirm.id;
        self.update_component(confirm, |confirm, cx| {
            confirm.busy = busy;
            confirm.danger = danger;
            if release_focus {
                cx.mutations().request_focus(document, Some(root));
            }
        })?;
        Ok(true)
    }

    /// Atomically validate and attach a LabeledValue's optional action child.
    /// The child retains its own activation handler; the summary never becomes
    /// an implicit action target.
    pub fn set_labeled_value_action(
        &mut self,
        summary: Entity<LabeledValue>,
        action: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let current = self.read(summary, |summary| summary.action)?;
        let owned_current = self.validate_feedback_action(summary.id, current, action)?;
        let changed = current != action || owned_current != action;
        if !changed {
            return Ok(false);
        }
        let parent = summary.id;
        self.update_component(summary, |summary, cx| {
            summary.action = action;
            if let Some(current) = owned_current
                && Some(current) != action
            {
                cx.mutations().park_subtree(current);
            }
            if let Some(action) = action {
                cx.mutations().insert(parent, action, None);
            }
        })?;
        Ok(true)
    }

    pub(super) fn validate_feedback_action(
        &self,
        parent: StableNodeId,
        current: Option<StableNodeId>,
        action: Option<StableNodeId>,
    ) -> Result<Option<StableNodeId>, FrameworkError> {
        let parent_node = self
            .world
            .node(parent)
            .ok_or(FrameworkError::MissingView(parent))?;
        // A full-value tooltip is framework chrome, not an application action slot.
        let tooltip = self
            .component_lifecycle
            .tooltips
            .get(&parent)
            .map(|tip| tip.overlay);
        let mut children = parent_node
            .children
            .iter()
            .copied()
            .filter(|id| Some(*id) != tooltip);
        let owned_current = children.next();
        if let Some(extra) = children.next() {
            return Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(extra),
            });
        }
        match (current, owned_current) {
            (None, None) => {}
            (Some(declared), Some(owned)) if declared == owned => {}
            // A builder may declare one detached action before its first
            // explicit mount. Only the same requested identity may complete
            // that declaration; it is never treated as an owned child to park.
            (Some(declared), None) if action == Some(declared) => {}
            (declared, owned) => {
                return Err(FrameworkError::InvalidFeedbackSlots {
                    parent,
                    slot: declared.or(owned),
                });
            }
        }
        if let Some(owned) = owned_current {
            let node = self
                .world
                .node(owned)
                .ok_or(FrameworkError::InvalidFeedbackSlots {
                    parent,
                    slot: Some(owned),
                })?;
            if node.document != parent_node.document || node.parent != Some(parent) {
                return Err(FrameworkError::InvalidFeedbackSlots {
                    parent,
                    slot: Some(owned),
                });
            }
        }
        if let Some(slot) = action {
            let Some(node) = self.world.node(slot) else {
                return Err(FrameworkError::InvalidFeedbackSlots {
                    parent,
                    slot: Some(slot),
                });
            };
            if slot == parent
                || Some(slot) == tooltip
                || node.document != parent_node.document
                || node.parent.is_some_and(|owner| owner != parent)
            {
                return Err(FrameworkError::InvalidFeedbackSlots {
                    parent,
                    slot: Some(slot),
                });
            }
        }
        Ok(owned_current)
    }

    /// Build the boxes a [`crate::PaneTree`] needs, and put the host's content
    /// inside them.
    ///
    /// The tree owns these nodes, which is the whole point: a number written
    /// onto a node the host also owns is overwritten by that node's own
    /// projection in the same pass, and that is why the split ratio never did
    /// anything. Keyed by the tree's own split / pane ids so a reshape reuses
    /// the boxes it still wants and despawns the rest.
    fn sync_pane_tree(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        let root = self.read(Entity::<crate::PaneTree>::from_stable_id(id), |tree| {
            tree.root.clone()
        })?;
        let document = self
            .world
            .node(id)
            .ok_or(FrameworkError::MissingView(id))?
            .document;
        let plan = root.slot_plan();

        let mut owned = self
            .component_lifecycle
            .pane_tree_slots
            .remove(&id)
            .unwrap_or_default();
        let mut slots: HashMap<Arc<str>, StableNodeId> = HashMap::new();
        let mut mutations = MutationQueue::new();
        let mut created: Vec<(StableNodeId, crate::PaneSlot)> = Vec::new();

        for entry in &plan {
            let slot = match owned.remove(&entry.key) {
                Some(existing) if self.world.node(existing).is_some() => existing,
                _ => {
                    let slot = self.allocate_id();
                    let view = crate::PaneSlot::new(entry.style.clone());
                    mutations.create(slot, document, view.node_kind());
                    created.push((slot, view));
                    slot
                }
            };
            slots.insert(Arc::clone(&entry.key), slot);
        }
        // Whatever the new shape no longer names. Content the host owns is
        // re-parented below before this runs, so despawning a box never takes
        // a host node with it.
        let stale = owned.into_values().collect::<Vec<_>>();

        // Only what differs. This runs on every reprojection of every pane
        // tree, and an unconditional `insert` per box would dirty an idle
        // frame — `idle_project_does_not_dirty` is what says so.
        for entry in &plan {
            let slot = slots[&entry.key];
            let parent = match &entry.parent {
                Some(parent) => slots[parent],
                None => id,
            };
            if self.world.parent_id(slot) != Some(parent) {
                mutations.insert(parent, slot, None);
            }
            // In the same commit as the box itself, so a tree is laid out
            // correctly on the frame it appears rather than one frame later.
            // The view below carries the same value, so its own projection
            // agrees and changes nothing.
            if self.world.node_style(slot) != Some(&entry.style) {
                mutations.set_style(slot, entry.style.clone());
            }
            if let Some(content) = entry.content.filter(|c| self.world.node(*c).is_some())
                && self.world.parent_id(content) != Some(slot)
            {
                mutations.insert(slot, content, None);
            }
        }
        for slot in stale {
            mutations.despawn_subtree(slot);
        }
        if mutations.is_empty() {
            self.component_lifecycle.pane_tree_slots.insert(id, slots);
            return Ok(());
        }
        self.world.commit(mutations)?;
        for (slot, view) in created {
            self.install_view(slot, view);
        }
        for entry in &plan {
            let slot = slots[&entry.key];
            let style = entry.style.clone();
            if self.read(Entity::<crate::PaneSlot>::from_stable_id(slot), |pane| {
                pane.style == style
            })? {
                continue;
            }
            self.update_component(
                Entity::<crate::PaneSlot>::from_stable_id(slot),
                |pane, _| {
                    pane.style = style;
                },
            )?;
        }
        self.component_lifecycle.pane_tree_slots.insert(id, slots);
        Ok(())
    }

    pub(super) fn sync_component_lifecycle(
        &mut self,
        id: StableNodeId,
    ) -> Result<(), FrameworkError> {
        if let Some(sync) = self.behavior(id).and_then(|b| b.lifecycle) {
            sync(self, id)?;
        }
        self.sync_hover_card_focus(id);
        if self
            .world
            .widget_visual_ref(id)
            .is_some_and(|visual| crate::MenuSurfaceVisual::triggered_overlay_of(visual).is_some())
        {
            self.put_away_trigger_tooltips()?;
        }
        let tooltip = self.tooltip_configuration(id);
        match (tooltip, self.component_lifecycle.tooltips.get(&id).copied()) {
            (Some(configured), None) => {
                let document = self
                    .world
                    .node(id)
                    .ok_or(FrameworkError::MissingView(id))?
                    .document;
                let overlay = self.allocate_id();
                let tooltip =
                    Tooltip::with_config(Arc::clone(&configured.label), configured.config);
                let mut mutations = MutationQueue::new();
                // A host shows only its active child: a row hangs the
                // tooltip under an anchor of its own, so its slots stay.
                let host = if self
                    .store
                    .views
                    .get(&id)
                    .is_some_and(|view| view.is::<ListItem>())
                {
                    let anchor = self.allocate_id();
                    mutations.create(
                        anchor,
                        document,
                        crate::NodeKind::Element {
                            tag: TOOLTIP_ANCHOR_TAG.into(),
                        },
                    );
                    mutations.set_style(anchor, tooltip_anchor_style());
                    mutations.insert(id, anchor, None);
                    anchor
                } else {
                    id
                };
                mutations.create(overlay, document, tooltip.node_kind());
                tooltip.project(overlay, &self.world, &mut mutations);
                mutations.insert(host, overlay, None);
                mutations.set_overlay_host(host, crate::OverlayHostState::default());
                self.world.commit(mutations)?;
                self.install_view(overlay, tooltip);
                self.component_lifecycle.insert_tooltip(
                    id,
                    TooltipLifecycle {
                        host,
                        overlay,
                        show_at: None,
                        open: false,
                        pinned: false,
                    },
                );
            }
            (Some(configured), Some(existing)) => {
                self.update_component(
                    Entity::<Tooltip>::from_stable_id(existing.overlay),
                    |tooltip, _| {
                        if tooltip.label != configured.label || tooltip.config != configured.config
                        {
                            *tooltip = Tooltip::with_config(
                                Arc::clone(&configured.label),
                                configured.config,
                            );
                        }
                    },
                )?;
            }
            (None, Some(existing)) => {
                let mut mutations = MutationQueue::new();
                if existing.host == id {
                    mutations.set_overlay_host(id, crate::OverlayHostState::default());
                    mutations.despawn_subtree(existing.overlay);
                } else {
                    mutations.despawn_subtree(existing.host);
                }
                self.world.commit(mutations)?;
                self.store.views.remove(&existing.overlay);
                self.component_lifecycle.remove_tooltip(id);
            }
            (None, None) => {}
        }

        let has_timeout = self
            .store
            .views
            .get(&id)
            .and_then(|view| view.downcast_ref::<crate::Toast>())
            .is_some_and(|toast| toast.timeout.is_some());
        if has_timeout {
            self.start_toast_timer(id)?;
        } else if self.component_lifecycle.toast_timers.remove(&id).is_some() {
            self.stop_toast_timer(id)?;
        }

        let desired_loading = self
            .behavior(id)
            .and_then(|behavior| behavior.loading)
            .and_then(|loading| loading(self, id));
        match desired_loading {
            Some(kind) => {
                self.component_lifecycle.loading.insert(id, kind);
                if self.world.is_mounted(id)
                    && let Some(spec) = crate::loading_animation(id, self.component_lifecycle.now)
                    && !self.world.animation_is_active(spec.id)
                {
                    let mut mutations = MutationQueue::new();
                    mutations.start_animation(spec);
                    self.world.commit(mutations)?;
                }
            }
            None => {
                self.component_lifecycle.loading.remove(&id);
                if let Some(spec) = crate::loading_animation(id, Duration::ZERO)
                    && self.world.animation_is_active(spec.id)
                {
                    let mut mutations = MutationQueue::new();
                    mutations.stop_animation(spec.id);
                    self.world.commit(mutations)?;
                }
            }
        }

        Ok(())
    }

    /// Bring `entity`'s retained view in line with what its owner already
    /// wrote onto the node, without projecting it: a composite styles a part
    /// that has a projection of its own (a sidebar section its body list).
    pub(crate) fn amend_view<V: View>(&mut self, entity: Entity<V>, amend: impl FnOnce(&mut V)) {
        if let Some(view) = self
            .store
            .views
            .get_mut(&entity.id)
            .and_then(|view| view.downcast_mut::<V>())
        {
            amend(view);
        }
    }

    pub(super) fn retained_subtree(&self, root: StableNodeId) -> Vec<StableNodeId> {
        let mut subtree = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(node) = self.world.node(id) else {
                continue;
            };
            stack.extend(node.children.iter().rev().copied());
            subtree.push(id);
        }
        subtree
    }

    /// Drops the interaction state a parked component must not keep. Returns
    /// whether that changed the component's view in place, which leaves its
    /// projection for the caller to refresh.
    pub(super) fn suspend_component_lifecycle(&mut self, id: StableNodeId) -> bool {
        let mut changed = false;
        // A parked toast restarts its full timeout when it is shown again.
        if self.component_lifecycle.toast_timers.remove(&id).is_some() {
            let _ = self.stop_toast_timer(id);
        }
        #[cfg(feature = "rich-text")]
        self.component_lifecycle
            .rich_text_presses
            .retain(|_, target| *target != id);
        self.component_lifecycle
            .text_area_resizes
            .retain(|_, target| *target != id);
        // What the view itself holds of an interaction is its type's to drop.
        if let Some(park) = self.behavior(id).and_then(|behavior| behavior.park) {
            changed |= park(self, id);
        }
        if let Some(tooltip) = self.component_lifecycle.tooltips.get_mut(&id) {
            tooltip.show_at = None;
            tooltip.open = false;
            tooltip.pinned = false;
        }
        changed
    }

    /// Arms a mounted toast's dismiss timer, once per mount.
    fn start_toast_timer(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        let timeout = self
            .store
            .views
            .get(&id)
            .and_then(|view| view.downcast_ref::<crate::Toast>())
            .and_then(|toast| toast.timeout);
        let Some(timeout) = timeout else {
            return Ok(());
        };
        if !self.world.is_mounted(id) || self.component_lifecycle.toast_timers.contains_key(&id) {
            return Ok(());
        }
        self.arm_toast_timer(id, timeout)
    }

    /// Wake the next frame for `target`'s attention flash, which runs from
    /// that frame: the clock here may be from long before, when nothing has
    /// moved for a while. See [`Self::advance_settings_row_flash`].
    pub(crate) fn arm_attention(&mut self, target: StableNodeId) -> Result<(), FrameworkError> {
        let Some(spec) = crate::animation::component_timer(
            crate::component_animation_kinds::ATTENTION,
            target,
            self.component_lifecycle.now,
            Duration::ZERO,
        ) else {
            return Ok(());
        };
        let mut mutations = MutationQueue::new();
        mutations.start_animation(spec);
        self.world.commit(mutations)?;
        Ok(())
    }

    /// Wake the next frame and count `remaining` from it.
    fn arm_toast_timer(
        &mut self,
        id: StableNodeId,
        remaining: Duration,
    ) -> Result<(), FrameworkError> {
        if let Some(spec) =
            crate::toast_timeout_animation(id, self.component_lifecycle.now, Duration::ZERO)
        {
            let mut mutations = MutationQueue::new();
            mutations.start_animation(spec);
            self.world.commit(mutations)?;
            self.component_lifecycle
                .toast_timers
                .insert(id, super::ToastTimer::Arming { remaining });
        }
        Ok(())
    }

    /// A toast timeline finished at `now`: an armed timer starts counting,
    /// a counting one has run out. Returns whether the toast expired.
    pub(crate) fn advance_toast_timer(
        &mut self,
        id: StableNodeId,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        match self.component_lifecycle.toast_timers.get(&id).copied() {
            Some(super::ToastTimer::Arming { remaining }) => {
                if let Some(spec) = crate::toast_timeout_animation(id, now, remaining) {
                    let mut mutations = MutationQueue::new();
                    mutations.start_animation(spec);
                    self.world.commit(mutations)?;
                    self.component_lifecycle.toast_timers.insert(
                        id,
                        super::ToastTimer::Counting {
                            started: now,
                            remaining,
                        },
                    );
                }
                Ok(false)
            }
            Some(super::ToastTimer::Counting { .. }) => {
                self.component_lifecycle
                    .toast_timers
                    .insert(id, super::ToastTimer::Expired);
                Ok(true)
            }
            Some(super::ToastTimer::Paused { .. } | super::ToastTimer::Expired) | None => Ok(false),
        }
    }

    /// Hold a toast's dismiss timer, keeping the time it has left. Nothing to
    /// hold for a toast without a running timer.
    pub(crate) fn pause_toast_timer(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        let remaining = match self.component_lifecycle.toast_timers.get(&id).copied() {
            Some(super::ToastTimer::Arming { remaining }) => remaining,
            Some(super::ToastTimer::Counting { started, remaining }) => {
                remaining.saturating_sub(self.component_lifecycle.now.saturating_sub(started))
            }
            Some(super::ToastTimer::Paused { .. } | super::ToastTimer::Expired) | None => {
                return Ok(());
            }
        };
        self.stop_toast_timer(id)?;
        self.component_lifecycle
            .toast_timers
            .insert(id, super::ToastTimer::Paused { remaining });
        Ok(())
    }

    /// Let a held dismiss timer count on with the time it had left, from the
    /// next frame. Nothing for one that is not held, or a toast off screen.
    pub(crate) fn resume_toast_timer(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        let Some(super::ToastTimer::Paused { remaining }) =
            self.component_lifecycle.toast_timers.get(&id).copied()
        else {
            return Ok(());
        };
        if !self.world.is_mounted(id) {
            return Ok(());
        }
        self.arm_toast_timer(id, remaining)
    }

    /// Run or hold `id`'s dismiss timer as the toast's place says: a toast in
    /// a stack counts while the stack shows it and nothing holds the stack
    /// (a pointer over any of its toasts, focus inside it); an assembled
    /// toast elsewhere holds it while a pointer is over it or focus is
    /// inside it.
    pub(crate) fn sync_toast_timer(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        if self.toast_timer_runs(id) {
            self.resume_toast_timer(id)
        } else {
            self.pause_toast_timer(id)
        }
    }

    fn toast_timer_runs(&self, id: StableNodeId) -> bool {
        if let Some((stack, slot)) = self.toast_stack_place(id) {
            return slot == crate::toast_stack::Slot::Shown
                && !(self.pointer_within(stack) || self.focus_inside(stack));
        }
        !(self.pointer_within(id) || self.focus_inside(id))
    }

    /// Whether a pointer of `root`'s document is over it or a node inside it.
    pub(crate) fn pointer_within(&self, root: StableNodeId) -> bool {
        let Some(document) = self.world.document_of(root) else {
            return false;
        };
        self.world
            .pointer_hover_targets(document)
            .any(|target| self.world.is_descendant_or_self(target, root))
    }

    /// Whether `root`'s document has focus on it or inside it.
    pub(crate) fn focus_inside(&self, root: StableNodeId) -> bool {
        let Some(document) = self.world.document_of(root) else {
            return false;
        };
        self.world
            .focused(document)
            .is_some_and(|focused| self.world.is_descendant_or_self(focused, root))
    }

    fn stop_toast_timer(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        if let Some(spec) = crate::toast_timeout_animation(id, Duration::ZERO, Duration::ZERO)
            && self.world.animation_is_active(spec.id)
        {
            let mut mutations = MutationQueue::new();
            mutations.stop_animation(spec.id);
            self.world.commit(mutations)?;
        }
        Ok(())
    }

    pub(super) fn resume_component_lifecycle(
        &mut self,
        id: StableNodeId,
    ) -> Result<(), FrameworkError> {
        self.start_toast_timer(id)?;
        if self.world.is_mounted(id)
            && self.component_lifecycle.loading.contains_key(&id)
            && let Some(spec) = crate::loading_animation(id, self.component_lifecycle.now)
            && !self.world.animation_is_active(spec.id)
        {
            let mut mutations = MutationQueue::new();
            mutations.start_animation(spec);
            self.world.commit(mutations)?;
        }
        // A modal surface declared open opens once it is in the tree, as
        // when a block built detached is first inserted.
        if self.world.is_mounted(id)
            && let Some(sync_modal) = self
                .behavior(id)
                .and_then(|b| b.overlay)
                .and_then(|o| o.sync_modal_open)
        {
            sync_modal(self, id)?;
        }
        // Parking cancels a component's own timeline; remounting restarts it.
        // Projections only start timelines and surface motion for mounted
        // nodes, and a remount may never project again on its own.
        if self.world.is_mounted(id) {
            if self
                .store
                .views
                .get(&id)
                .is_some_and(|view| super::reprojects_on_mount(view.as_ref().type_id()))
            {
                self.reproject_view(id, super::Projection::Always)?;
            }
            let mut mutations = MutationQueue::new();
            if self
                .store
                .views
                .get(&id)
                .is_some_and(|view| view.is::<crate::Skeleton>())
                && let Some(spec) = {
                    let theme = self.world.node_theme(id);
                    crate::Skeleton::pulse_animation(
                        id,
                        self.component_lifecycle.now,
                        theme.duration(nana_ui_core::MotionRole::SkeletonPulse) / 2,
                        theme.motion().easing(nana_ui_core::EasingRole::Expand),
                    )
                }
                && !self.world.animation_is_active(spec.id)
            {
                mutations.start_animation_with_playback(spec, crate::Skeleton::PULSE_PLAYBACK);
            }
            if self
                .store
                .views
                .get(&id)
                .is_some_and(|view| view.is::<crate::Spinner>())
                && let Some(spec) = {
                    let theme = self.world.node_theme(id);
                    crate::Spinner::spin_animation(
                        id,
                        self.component_lifecycle.now,
                        theme.duration(nana_ui_core::MotionRole::SpinnerRotation),
                        theme.motion().easing(nana_ui_core::EasingRole::Linear),
                    )
                }
                && !self.world.animation_is_active(spec.id)
            {
                mutations.start_animation_with_playback(spec, crate::Spinner::SPIN_PLAYBACK);
            }
            if !mutations.is_empty() {
                self.world.commit(mutations)?;
            }
        }
        Ok(())
    }

    fn tooltip_configuration(&self, id: StableNodeId) -> Option<crate::IconButtonTooltip> {
        if let Some(tooltip) = self.behavior(id).and_then(|behavior| behavior.tooltip) {
            return tooltip(self, id);
        }
        let value = if let Some(path) = self.world.widget_visual_as::<crate::PathTextVisual>(id) {
            Arc::clone(&path.value)
        } else {
            let lv = self
                .world
                .widget_visual_as::<crate::LabeledValueVisual>(id)?;
            if !lv.value_is_path {
                return None;
            }
            Arc::clone(&lv.value)
        };
        (!value.is_empty()).then_some(crate::IconButtonTooltip {
            label: value,
            config: TooltipConfig {
                delay_ms: 350,
                ..TooltipConfig::default()
            },
        })
    }

    /// An icon button keeps whether its tooltip is showing: it stands in
    /// for the label the button lacks.
    pub(crate) fn note_icon_button_tooltip(
        &mut self,
        target: StableNodeId,
        open: bool,
    ) -> Result<(), FrameworkError> {
        self.update_component(Entity::<IconButton>::from_stable_id(target), |button, _| {
            button.tooltip_open = open;
        })
    }

    fn set_tooltip_visible(
        &mut self,
        target: StableNodeId,
        overlay: Option<StableNodeId>,
    ) -> Result<(), FrameworkError> {
        if let Some(note_tooltip) = self
            .behavior(target)
            .and_then(|b| b.overlay)
            .and_then(|o| o.note_tooltip)
        {
            note_tooltip(self, target, overlay.is_some())?;
        }
        let host = self
            .component_lifecycle
            .tooltips
            .get(&target)
            .map_or(target, |lifecycle| lifecycle.host);
        let mut mutations = MutationQueue::new();
        mutations.set_overlay_host(
            host,
            crate::OverlayHostState {
                active: overlay,
                restore_focus: None,
            },
        );
        self.world.commit(mutations)?;
        Ok(())
    }

    pub(super) fn enter_tooltip(
        &mut self,
        target: StableNodeId,
        now: Duration,
    ) -> Result<(), FrameworkError> {
        let Some(configured) = self.tooltip_configuration(target) else {
            return Ok(());
        };
        if self.triggers_open_surface(target) {
            return Ok(());
        }
        let Some(lifecycle) = self.component_lifecycle.tooltips.get_mut(&target) else {
            return Ok(());
        };
        lifecycle.show_at = now.checked_add(Duration::from_millis(configured.config.delay_ms));
        if lifecycle.show_at == Some(now) {
            self.open_tooltip(target)?;
        }
        Ok(())
    }

    pub(super) fn leave_tooltip(&mut self, target: StableNodeId) -> Result<(), FrameworkError> {
        let Some(lifecycle) = self.component_lifecycle.tooltips.get_mut(&target) else {
            return Ok(());
        };
        lifecycle.show_at = None;
        if !lifecycle.open || lifecycle.pinned {
            return Ok(());
        }
        lifecycle.open = false;
        self.set_tooltip_visible(target, None)?;
        Ok(())
    }

    /// The hovered nodes whose tooltip shows or waits out its delay.
    pub(super) fn hovered_tooltips(&self) -> Vec<StableNodeId> {
        self.world
            .hovered_nodes()
            .filter(|target| {
                self.component_lifecycle
                    .tooltips
                    .get(target)
                    .is_some_and(|tooltip| tooltip.open || tooltip.show_at.is_some())
            })
            .collect()
    }

    /// A commit takes the hover from a node it makes inert, disables or
    /// covers, with no pointer event to say the pointer left. Put away the
    /// tooltips of `targets` ([`Self::hovered_tooltips`] before the commit)
    /// no pointer is over any more: left open, one would show again with its
    /// target, and no pointer would be there to leave it.
    pub(super) fn leave_tooltips_that_lost_their_hover(
        &mut self,
        targets: &[StableNodeId],
    ) -> Result<(), FrameworkError> {
        for &target in targets {
            if !self.world.hovered_nodes().any(|hovered| hovered == target) {
                self.leave_tooltip(target)?;
            }
        }
        Ok(())
    }

    /// Whether `target` is the trigger of a surface that is showing: the
    /// node a popover, an action menu or a hover card hangs from, or anything
    /// inside the content the application drew as that trigger. Its tooltip
    /// names the surface that is already open, and would hang over it. A
    /// surface on its way out (still drawn while it fades) is no longer open.
    pub(crate) fn triggers_open_surface(&self, target: StableNodeId) -> bool {
        let mut inside = None;
        let mut current = Some(target);
        while let Some(id) = current {
            if let Some(overlay) = self
                .world
                .widget_visual_ref(id)
                .and_then(crate::MenuSurfaceVisual::triggered_overlay_of)
                && !self.world.surface_closed(id)
                && (inside.is_none() || inside == overlay.trigger_content)
            {
                return true;
            }
            inside = Some(id);
            current = self.world.parent_id(id);
        }
        false
    }

    /// Put away the tooltips of a trigger whose surface just opened: one that
    /// shows, and one still waiting out its delay. A pinned one stays.
    fn put_away_trigger_tooltips(&mut self) -> Result<(), FrameworkError> {
        let targets = self
            .component_lifecycle
            .tooltips
            .iter()
            .filter(|(_, tooltip)| (tooltip.open || tooltip.show_at.is_some()) && !tooltip.pinned)
            .map(|(&target, _)| target)
            .collect::<Vec<_>>();
        for target in targets {
            if self.triggers_open_surface(target) {
                self.leave_tooltip(target)?;
            }
        }
        Ok(())
    }

    /// Whether `target`'s tooltip is pinned open ([`Self::pin_tooltip`]).
    pub(crate) fn tooltip_pinned(&self, target: StableNodeId) -> bool {
        self.component_lifecycle
            .tooltips
            .get(&target)
            .is_some_and(|lifecycle| lifecycle.pinned)
    }

    /// Pin `target`'s tooltip open, or let it go. Pinned, it shows at once
    /// (or stays, when a hover already shows it) and leaving the target no
    /// longer hides it; it sits by the target, not the pointer. Unpinned, it
    /// hides, the pointer where it may: the press that unpins it is the
    /// user saying they are done with it. Escape, a blocking overlay
    /// opening, a press elsewhere, scrolling the target's container or the
    /// target being parked unpin it too. Returns whether that changed
    /// anything.
    pub(crate) fn pin_tooltip(
        &mut self,
        target: StableNodeId,
        pinned: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(lifecycle) = self.component_lifecycle.tooltips.get_mut(&target) else {
            return Ok(false);
        };
        if lifecycle.pinned == pinned {
            return Ok(false);
        }
        lifecycle.pinned = pinned;
        lifecycle.show_at = None;
        let (open, overlay) = (lifecycle.open, lifecycle.overlay);
        if pinned {
            if open {
                self.position_tooltip(target, overlay)?;
            } else {
                self.open_tooltip(target)?;
            }
        } else if open {
            if let Some(lifecycle) = self.component_lifecycle.tooltips.get_mut(&target) {
                lifecycle.open = false;
            }
            self.set_tooltip_visible(target, None)?;
        }
        Ok(true)
    }

    /// Let go of the pinned tooltips a press at `landed` is not for: a press
    /// anywhere but on a pinned tooltip's target (or the tip itself) is the
    /// user moving on, as with any light-dismissed surface. The press on the
    /// target is left to the target, which toggles the tip itself.
    pub(super) fn release_pinned_tooltips_outside(
        &mut self,
        landed: Option<StableNodeId>,
    ) -> Result<(), FrameworkError> {
        let targets = self
            .component_lifecycle
            .tooltips
            .iter()
            .filter(|&(&target, tooltip)| {
                tooltip.pinned
                    && !landed.is_some_and(|landed| {
                        self.world.is_descendant_or_self(landed, target)
                            || self.world.is_descendant_or_self(landed, tooltip.overlay)
                    })
            })
            .map(|(&target, _)| target)
            .collect::<Vec<_>>();
        for target in targets {
            self.pin_tooltip(target, false)?;
        }
        Ok(())
    }

    /// Let go of the pinned tooltips whose target sits in `scroller`, which
    /// the user just scrolled: the tip was for where the target was.
    pub(super) fn release_pinned_tooltips_within(
        &mut self,
        scroller: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let targets = self
            .component_lifecycle
            .tooltips
            .iter()
            .filter(|&(&target, tooltip)| {
                tooltip.pinned && self.world.is_descendant_or_self(target, scroller)
            })
            .map(|(&target, _)| target)
            .collect::<Vec<_>>();
        for target in targets {
            self.pin_tooltip(target, false)?;
        }
        Ok(())
    }

    pub(super) fn open_tooltip(&mut self, target: StableNodeId) -> Result<bool, FrameworkError> {
        let Some(lifecycle) = self.component_lifecycle.tooltips.get(&target).copied() else {
            return Ok(false);
        };
        if let Some(lifecycle) = self.component_lifecycle.tooltips.get_mut(&target) {
            lifecycle.show_at = None;
        }
        if lifecycle.open || !self.world.is_overlay_reachable(target) {
            return Ok(false);
        }
        // A pinned tooltip was asked for by a press; the surface its target
        // opened does not take that back.
        if !lifecycle.pinned && self.triggers_open_surface(target) {
            return Ok(false);
        }
        self.position_tooltip(target, lifecycle.overlay)?;
        if let Some(lifecycle) = self.component_lifecycle.tooltips.get_mut(&target) {
            lifecycle.open = true;
        }
        self.set_tooltip_visible(target, Some(lifecycle.overlay))?;
        Ok(true)
    }

    /// Whether a pointer press should leave the current editor and its selection
    /// untouched. Activation still proceeds through the normal input pipeline.
    pub fn preserves_hover_card_editor_focus(&self, target: StableNodeId) -> bool {
        let Some(root) = self.enclosing_hover_card(target) else {
            return false;
        };
        let Some(document) = self.world.document_of(root) else {
            return false;
        };
        self.component_lifecycle
            .hover_cards
            .get(&root)
            .is_some_and(|state| state.preserve_editor_focus)
            // Editor identity still holds while IME owns the edit commands.
            // Do not use focused_text_editor, which intentionally excludes IME.
            && self
                .focused_plain_editor_node(document)
                .is_some_and(|editor| !self.overlay_descendant(root, editor))
    }

    fn sync_hover_card_focus(&mut self, id: StableNodeId) {
        let Some(card) = self
            .store
            .views
            .get(&id)
            .and_then(|view| view.downcast_ref::<crate::HoverCard>())
        else {
            return;
        };
        let open = card.open;
        let preserve = card.preserve_editor_focus;
        let focused = self
            .world
            .document_of(id)
            .and_then(|doc| self.world.focused(doc))
            .filter(|focus| !self.overlay_descendant(id, *focus));
        let lifecycle = self.component_lifecycle.hover_cards.entry(id).or_default();
        if open && !lifecycle.open && preserve {
            lifecycle.restore_focus = focused;
        }
        if !open {
            lifecycle.restore_focus = None;
            if lifecycle.open {
                lifecycle.show_at = None;
                lifecycle.close_at = None;
            }
        }
        lifecycle.open = open;
        lifecycle.preserve_editor_focus = preserve;
    }

    pub(super) fn remember_hover_card_entry(
        &mut self,
        document: DocumentId,
        previous: StableNodeId,
        focus: StableNodeId,
    ) {
        let Some(root) = self.enclosing_hover_card(focus) else {
            return;
        };
        if self.world.document_of(previous) != Some(document)
            || self.overlay_descendant(root, previous)
        {
            return;
        }
        if let Some(state) = self.component_lifecycle.hover_cards.get_mut(&root)
            && state.open
            && state.preserve_editor_focus
        {
            state.restore_focus = Some(previous);
        }
    }

    /// Snapshot the owner before mutations can detach it or its focused child.
    /// A hidden refresh action is the same focus loss as dismissing its card.
    pub(super) fn hover_card_focus_before_commit(
        &self,
        mutations: &MutationQueue,
        previous_focus: &HashMap<DocumentId, StableNodeId>,
    ) -> Vec<(DocumentId, StableNodeId, StableNodeId, Option<StableNodeId>)> {
        previous_focus
            .iter()
            .filter_map(|(&document, &focused)| {
                let root = self.enclosing_hover_card(focused)?;
                let state = self.component_lifecycle.hover_cards.get(&root)?;
                if !state.open || !state.preserve_editor_focus {
                    return None;
                }
                let explicit_focus = mutations.as_slice().iter().any(|mutation| match mutation {
                    crate::UiMutation::RequestFocus {
                        document: requested,
                        ..
                    } => *requested == document,
                    crate::UiMutation::RestoreFocusWithin { root } => {
                        self.world.document_of(*root) == Some(document)
                    }
                    _ => false,
                });
                (!explicit_focus).then_some((document, root, focused, state.restore_focus))
            })
            .collect()
    }

    pub(super) fn hover_card_focus_reachable(
        &self,
        root: StableNodeId,
        focused: StableNodeId,
    ) -> bool {
        self.world
            .widget_visual_as::<crate::MenuSurfaceVisual>(root)
            .is_some_and(|v| v.open)
            && self.world.is_overlay_reachable(focused)
            && self
                .world
                .interaction(focused)
                .is_some_and(|interaction| interaction.focusable)
    }

    /// Pointer entered a hover-tracked surface subtree (`HoverCard` or
    /// hover-intent `Popover`): dismiss any other open hover-opened surface and
    /// schedule the delayed open.
    pub(super) fn enter_hover_card(
        &mut self,
        target: StableNodeId,
        now: Duration,
    ) -> Result<(), FrameworkError> {
        let (delay, suppressed, already_open) = if let Ok(delay) = self
            .read(Entity::<crate::HoverCard>::from_stable_id(target), |card| {
                (card.open_delay_ms, false, card.open)
            }) {
            delay
        } else if let Ok(info) = self.read(
            Entity::<crate::Popover>::from_stable_id(target),
            |popover| {
                (
                    popover.hover_open_delay,
                    popover.hover_suppressed,
                    popover.open,
                )
            },
        ) {
            let Some(delay) = info.0 else {
                return Ok(());
            };
            (
                delay.as_millis().min(u128::from(u64::MAX)) as u64,
                info.1,
                info.2,
            )
        } else {
            return Ok(());
        };
        let others = self
            .component_lifecycle
            .hover_cards
            .iter()
            .filter(|(id, lifecycle)| lifecycle.open && lifecycle.hover_opened && **id != target)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in others {
            if let Some(close) = self
                .behavior(id)
                .and_then(|b| b.overlay)
                .and_then(|o| o.close_hover_card)
            {
                close(self, id)?;
            }
        }
        let lifecycle = self
            .component_lifecycle
            .hover_cards
            .entry(target)
            .or_default();
        lifecycle.close_at = None;
        if already_open || suppressed {
            lifecycle.show_at = None;
            return Ok(());
        }
        if delay == 0 {
            lifecycle.show_at = None;
            if let Some(open) = self
                .behavior(target)
                .and_then(|b| b.overlay)
                .and_then(|o| o.open_hover_card)
            {
                open(self, target)?;
            }
            return Ok(());
        }
        lifecycle.show_at = now.checked_add(Duration::from_millis(delay));
        Ok(())
    }

    /// Pointer left a hover-tracked surface subtree: cancel a pending open and
    /// start the grace close for a hover-opened surface.
    pub(super) fn leave_hover_card(
        &mut self,
        target: StableNodeId,
        now: Duration,
    ) -> Result<(), FrameworkError> {
        let (close_delay, is_popover) = if let Ok(delay) = self
            .read(Entity::<crate::HoverCard>::from_stable_id(target), |card| {
                card.close_delay_ms
            }) {
            (delay, false)
        } else if let Ok(delay) = self.read(
            Entity::<crate::Popover>::from_stable_id(target),
            |popover| {
                popover
                    .hover_close_delay
                    .as_millis()
                    .min(u128::from(u64::MAX)) as u64
            },
        ) {
            (delay, true)
        } else {
            return Ok(());
        };
        let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) else {
            return Ok(());
        };
        lifecycle.show_at = None;
        if !lifecycle.open || (is_popover && !lifecycle.hover_opened) {
            return Ok(());
        }
        lifecycle.close_at = now.checked_add(Duration::from_millis(close_delay));
        Ok(())
    }

    pub(crate) fn open_hover_card(&mut self, target: StableNodeId) -> Result<bool, FrameworkError> {
        if self
            .component_lifecycle
            .hover_cards
            .get(&target)
            .is_none_or(|lifecycle| lifecycle.open)
        {
            return Ok(false);
        }
        self.update_component(
            Entity::<crate::HoverCard>::from_stable_id(target),
            |card, _| {
                card.open = true;
            },
        )?;
        if let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) {
            lifecycle.open = true;
            lifecycle.hover_opened = true;
            lifecycle.show_at = None;
        }
        Ok(true)
    }

    pub(crate) fn close_hover_card(
        &mut self,
        target: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        if !self
            .component_lifecycle
            .hover_cards
            .get(&target)
            .is_some_and(|lifecycle| lifecycle.open)
        {
            return Ok(false);
        }
        self.update_component(
            Entity::<crate::HoverCard>::from_stable_id(target),
            |card, _| {
                card.open = false;
            },
        )?;
        if let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) {
            lifecycle.open = false;
            lifecycle.hover_opened = false;
            lifecycle.show_at = None;
            lifecycle.close_at = None;
        }
        Ok(true)
    }

    pub(crate) fn open_hover_popover(
        &mut self,
        target: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        let entity = Entity::<crate::Popover>::from_stable_id(target);
        let Ok((enabled, suppressed, open)) = self.read(entity, |popover| {
            (
                popover.hover_open_delay.is_some(),
                popover.hover_suppressed,
                popover.open,
            )
        }) else {
            return Ok(false);
        };
        if !enabled || suppressed || open {
            if let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) {
                lifecycle.show_at = None;
            }
            return Ok(false);
        }
        self.update_component(entity, |popover, cx| {
            popover.open = true;
            cx.emit(crate::PopoverToggled { open: true });
        })?;
        let lifecycle = self
            .component_lifecycle
            .hover_cards
            .entry(target)
            .or_default();
        lifecycle.open = true;
        lifecycle.hover_opened = true;
        lifecycle.show_at = None;
        lifecycle.close_at = None;
        Ok(true)
    }

    pub(crate) fn close_hover_popover(
        &mut self,
        target: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        if !self
            .component_lifecycle
            .hover_cards
            .get(&target)
            .is_some_and(|lifecycle| lifecycle.open && lifecycle.hover_opened)
        {
            if let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) {
                lifecycle.close_at = None;
            }
            return Ok(false);
        }
        let entity = Entity::<crate::Popover>::from_stable_id(target);
        if !self.read(entity, |popover| popover.open).unwrap_or(false) {
            if let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) {
                lifecycle.open = false;
                lifecycle.hover_opened = false;
                lifecycle.close_at = None;
            }
            return Ok(false);
        }
        self.update_component(entity, |popover, cx| {
            popover.open = false;
            cx.emit(crate::PopoverToggled { open: false });
            cx.emit(crate::PopoverClosed);
        })?;
        if let Some(lifecycle) = self.component_lifecycle.hover_cards.get_mut(&target) {
            lifecycle.open = false;
            lifecycle.hover_opened = false;
            lifecycle.show_at = None;
            lifecycle.close_at = None;
        }
        Ok(true)
    }

    /// Drop lifecycle entries whose component is gone.
    pub(crate) fn sweep_hover_cards(&mut self) {
        self.component_lifecycle.hover_cards.retain(|target, _| {
            self.store.views.contains_key(target) || self.world.is_elided_stack(*target)
        });
    }

    pub(super) fn position_open_tooltips(
        &mut self,
        document: DocumentId,
    ) -> Result<(), FrameworkError> {
        let targets = self
            .component_lifecycle
            .tooltips
            .iter()
            .filter_map(|(&target, tooltip)| {
                (tooltip.open
                    && self
                        .world
                        .node(target)
                        .is_some_and(|node| node.document == document))
                .then_some((target, tooltip.overlay))
            })
            .collect::<Vec<_>>();
        for (target, overlay) in targets {
            self.position_tooltip(target, overlay)?;
        }
        #[cfg(feature = "charts")]
        self.position_chart_tooltips(document)?;
        Ok(())
    }

    pub(super) fn pointer_location_on(&self, target: StableNodeId) -> Option<(f32, f32)> {
        let document = self.world.document_of(target)?;
        self.component_lifecycle.pointer_positions.iter().find_map(
            |(&(owner, pointer_id), &position)| {
                (owner == document && self.world.pointer_hover(owner, pointer_id) == Some(target))
                    .then_some(position)
            },
        )
    }

    pub(super) fn reposition_follow_cursor_tooltip(
        &mut self,
        target: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let Some(lifecycle) = self.component_lifecycle.tooltips.get(&target).copied() else {
            return Ok(());
        };
        if !lifecycle.open {
            return Ok(());
        }
        let follows = self
            .read(
                Entity::<Tooltip>::from_stable_id(lifecycle.overlay),
                |tooltip| tooltip.config.placement == TooltipPlacement::FollowCursor,
            )
            .unwrap_or(false);
        if follows {
            self.position_tooltip(target, lifecycle.overlay)?;
        }
        Ok(())
    }

    pub(super) fn position_tooltip(
        &mut self,
        target: StableNodeId,
        overlay: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let anchor = self
            .world
            .viewport_layout_box(target)
            .ok_or(FrameworkError::MissingView(target))?;
        let document = self
            .world
            .node(target)
            .ok_or(FrameworkError::MissingView(target))?
            .document;
        let Some(viewport) = self.world.document_viewport(document) else {
            return Ok(());
        };
        let metrics = self.world.text_metrics(overlay).unwrap_or_default();
        let (config, mut style) = self
            .read(Entity::<Tooltip>::from_stable_id(overlay), |tooltip| {
                (tooltip.config, tooltip.style.clone())
            })?;
        let padding_x = TooltipConfig::PADDING_X;
        let padding_y = TooltipConfig::PADDING_Y;
        let desired_width = (metrics.width + padding_x * 2.0 + 2.0)
            .min((viewport.width - config.viewport_padding.max(0.0) * 2.0).max(0.0))
            .min(config.max_width)
            .max(0.0);
        let height = (metrics.height + padding_y * 2.0 + 2.0).max(0.0);
        let padding = config.viewport_padding.max(0.0);
        // A pinned tooltip holds still by its target as the pointer moves on.
        let cursor = (!self.tooltip_pinned(target))
            .then(|| self.pointer_location_on(target))
            .flatten()
            .unwrap_or((
                anchor.x + anchor.width / 2.0,
                anchor.y + anchor.height / 2.0,
            ));
        // The shared anchored placement, in the viewport less its padding. A
        // tip that follows the pointer hangs from the pointer as a point; one
        // beside its target narrows to the side it takes, as a list does.
        use crate::popover::AnchorOverflow;
        use nana_ui_core::{PopoverAlignment, PopoverPlacement};
        let (anchor, side, alignment, overflow) = match config.placement {
            TooltipPlacement::FollowCursor => (
                crate::LayoutBox::point(cursor.0, cursor.1),
                PopoverPlacement::Top,
                PopoverAlignment::Start,
                AnchorOverflow::Shift,
            ),
            TooltipPlacement::Top => (
                anchor,
                PopoverPlacement::Top,
                PopoverAlignment::Center,
                AnchorOverflow::Shift,
            ),
            TooltipPlacement::Bottom => (
                anchor,
                PopoverPlacement::Bottom,
                PopoverAlignment::Center,
                AnchorOverflow::Shift,
            ),
            TooltipPlacement::Left => (
                anchor,
                PopoverPlacement::Left,
                PopoverAlignment::Center,
                AnchorOverflow::Cap,
            ),
            TooltipPlacement::Right => (
                anchor,
                PopoverPlacement::Right,
                PopoverAlignment::Center,
                AnchorOverflow::Cap,
            ),
        };
        let surface = crate::popover::resolve_anchored_surface(
            anchor,
            desired_width,
            height,
            crate::LayoutBox {
                x: padding,
                y: padding,
                width: (viewport.width - padding * 2.0).max(0.0),
                height: (viewport.height - padding * 2.0).max(0.0),
            },
            side,
            alignment,
            config.gap,
            overflow,
        );
        let (mut x, y, width) = (surface.x, surface.y, surface.width);
        let max_x = (viewport.width - padding - width).max(padding);
        // A viewport too short to hold the tip above or below the pointer
        // (a toolbar-high window) clamps it onto the pointer. Stand it beside
        // the pointer instead, on the side with room.
        if config.placement == TooltipPlacement::FollowCursor
            && (x..=x + width).contains(&cursor.0)
            && (y..=y + height).contains(&cursor.1)
        {
            let before = cursor.0 - config.gap - width;
            let after = cursor.0 + config.gap;
            if before >= padding {
                x = before;
            } else if after <= max_x {
                x = after;
            }
        }
        let layout = Arc::make_mut(&mut style.layout);
        layout.offset_left = Some(LengthSpec::Px(x));
        layout.offset_top = Some(LengthSpec::Px(y));
        layout.width = Some(LengthSpec::Px(width));
        self.update_component(Entity::<Tooltip>::from_stable_id(overlay), |tooltip, _| {
            tooltip.style = style;
        })?;
        Ok(())
    }
}

/// The tag of the node a [`ListItem`] hangs its tooltip under.
pub(crate) const TOOLTIP_ANCHOR_TAG: &str = "tooltip-anchor";

/// Out of the row's flow and boxless: the tooltip places itself in the
/// viewport.
fn tooltip_anchor_style() -> crate::NodeStyle {
    let mut style = crate::NodeStyle::default();
    let layout = Arc::make_mut(&mut style.layout);
    layout.position = nana_ui_core::PositionSpec::Absolute;
    layout.width = Some(LengthSpec::Px(0.0));
    layout.height = Some(LengthSpec::Px(0.0));
    style
}

/// The per-type upkeep [`crate::ComponentView::lifecycle`] names, as free
/// functions so each type links only its own.
pub(crate) mod lifecycle_hooks {
    use super::*;

    /// A scrollport told to follow its end goes there when told, not only
    /// when its content next grows: a "back to latest" control writes
    /// `follow_end` and the offset follows.
    pub(crate) fn scroll_view(
        context: &mut AppContext,
        entity: Entity<crate::ScrollView>,
    ) -> Result<(), FrameworkError> {
        let (follow, dragging) =
            context.read(entity, |view| (view.follow_end, view.dragging.is_some()))?;
        if !follow || dragging {
            return Ok(());
        }
        let id = entity.stable_id();
        let at_end = match (
            context.world.scroll_offset(id),
            context.world.scroll_metrics(id),
        ) {
            (Some(offset), Some(metrics)) => offset.y >= metrics.max_offset().y - 0.5,
            // Not laid out yet: the first layout places it.
            _ => true,
        };
        if !at_end {
            context.apply_scroll_retention(entity)?;
        }
        Ok(())
    }

    #[cfg(feature = "terminal")]
    pub(crate) fn terminal(
        context: &mut AppContext,
        entity: Entity<crate::TerminalView>,
    ) -> Result<(), FrameworkError> {
        context.refresh_terminal_view(entity)?;
        if let Some(bounds) = context.world.component_layout_box(entity.stable_id()) {
            context.resize_terminal_view(entity, bounds.width, bounds.height)?;
        }
        Ok(())
    }

    pub(crate) fn pane_tree(
        context: &mut AppContext,
        entity: Entity<crate::PaneTree>,
    ) -> Result<(), FrameworkError> {
        context.sync_pane_tree(entity.stable_id())
    }

    /// Start or stop the workspace transition animation to match the model.
    pub(crate) fn workspace(
        context: &mut AppContext,
        entity: Entity<Workspace>,
    ) -> Result<(), FrameworkError> {
        let id = entity.stable_id();
        let origin = context
            .store
            .views
            .get(&id)
            .and_then(|view| view.downcast_ref::<Workspace>())
            .and_then(|workspace| workspace.model.transition_origin());
        if let Some(origin) = origin {
            if context.world.is_mounted(id)
                && let Some(spec) = crate::workspace_animation(id, origin)
            {
                let restart = context
                    .world
                    .animation_timing_start(spec.id)
                    .is_none_or(|start| start != origin);
                if restart {
                    let mut mutations = MutationQueue::new();
                    mutations.start_animation(spec);
                    context.world.commit(mutations)?;
                }
            }
        } else if let Some(spec) = crate::workspace_animation(id, Duration::ZERO)
            && context.world.animation_is_active(spec.id)
        {
            let mut mutations = MutationQueue::new();
            mutations.stop_animation(spec.id);
            context.world.commit(mutations)?;
        }
        Ok(())
    }
}
