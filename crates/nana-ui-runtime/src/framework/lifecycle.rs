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
        let (open, has_trigger, trigger_content, menu_name) =
            if let Some(menu) = self.view_entity::<crate::ActionMenu>(menu_id) {
                self.read(menu, |m| {
                    (
                        m.popover.open,
                        popover_has_trigger(&m.popover),
                        m.popover.trigger_content,
                        m.submenu.then(|| m.submenu_name()),
                    )
                })?
            } else if let Some(popover) = self.view_entity::<crate::Popover>(menu_id) {
                self.read(popover, |p| {
                    (p.open, popover_has_trigger(p), p.trigger_content, None)
                })?
            } else if let Some(card) = self.view_entity::<crate::HoverCard>(menu_id) {
                self.read(card, |h| (h.open, hover_card_has_trigger(h), None, None))?
            } else {
                return Ok(false);
            };
        self.assemble_menu_scroll_container(
            menu_id,
            open,
            has_trigger,
            false,
            trigger_content,
            menu_name,
        )
    }

    pub(crate) fn assemble_anchored_menu_scroll(
        &mut self,
        entity: Entity<crate::AnchoredActionMenu>,
    ) -> Result<bool, FrameworkError> {
        let menu_id = entity.id;
        let open = self.read(entity, |m| m.open)?;
        self.assemble_menu_scroll_container(menu_id, open, true, true, None, None)
    }

    /// `menu_name`: the menu is a row of another, and its scroll port is the
    /// menu, by that name, its items are read under.
    pub(crate) fn assemble_menu_scroll_container(
        &mut self,
        menu_id: StableNodeId,
        open: bool,
        supports_scroll: bool,
        fill_parent: bool,
        leading_slot: Option<StableNodeId>,
        menu_name: Option<Arc<str>>,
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

        if let Some(name) = menu_name {
            let port = Entity::<crate::ScrollView>::from_stable_id(scroll_port);
            if self.read(port, |port| port.label.as_ref() != Some(&name))? {
                self.update_component(port, |port, _| {
                    port.role = crate::AccessibilityRole::Menu;
                    port.label = Some(name);
                })?;
            }
        }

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
                text_vertical_alignment: crate::TextVerticalAlignment::Center,
                ..NodeStyle::default()
            }
            .with_foreground(Some(nana_ui_core::SemanticColorRole::Muted))
            .with_type_role(Some(nana_ui_core::TypeRole::Meta))
            .with_type_weight(Some(nana_ui_core::TextWeight::Regular));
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
        let (existing, requested) = self.read(dialog, |dialog| {
            (
                dialog.confirm_slots().cloned(),
                dialog.requested_slots().clone(),
            )
        })?;
        if existing.is_some_and(|slots| {
            self.world.contains(slots.cancel) && self.world.contains(slots.confirm)
        }) {
            self.follow_confirm_dialog(dialog)?;
            return Ok(false);
        }

        let (cancel_label, confirm_label) = self.confirm_labels(dialog)?;
        let danger = self.read(dialog, |dialog| dialog.danger)?;
        let cancel = match requested.cancel {
            Some(cancel) => cancel,
            None => self
                .create_detached_component(
                    document,
                    crate::Button::new(cancel_label.as_ref()).kind(nana_ui_core::ButtonKind::Ghost),
                )?
                .stable_id(),
        };
        let confirm = match requested.confirm {
            Some(confirm) => confirm,
            None => self
                .create_detached_component(
                    document,
                    crate::Button::new(confirm_label.as_ref()).kind(if danger {
                        nana_ui_core::ButtonKind::Danger
                    } else {
                        nana_ui_core::ButtonKind::Primary
                    }),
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
        self.update_component(dialog, |dialog, _| {
            dialog.made_actions = crate::overlay_surfaces::MadeConfirmActions {
                cancel: requested.cancel.is_none(),
                confirm: requested.confirm.is_none(),
                disabled_before: None,
            };
        })?;
        Ok(true)
    }

    /// What the actions a confirm dialog makes say: cancel, then confirm.
    fn confirm_labels(
        &self,
        dialog: Entity<crate::ConfirmDialog>,
    ) -> Result<(Arc<str>, Arc<str>), FrameworkError> {
        let strings = self.world.framework_strings();
        self.read(dialog, |dialog| {
            (
                Arc::clone(
                    dialog
                        .cancel_label
                        .as_ref()
                        .unwrap_or(&strings.dialog_cancel),
                ),
                Arc::clone(
                    dialog
                        .confirm_label
                        .as_ref()
                        .unwrap_or(&strings.dialog_confirm),
                ),
            )
        })
    }

    /// Has an assembled confirm dialog's actions follow a write to it: the
    /// ones it made take its labels and are disabled while it is busy, and the
    /// focus leaves any action for the dialog as it becomes so.
    pub(crate) fn follow_confirm_dialog(
        &mut self,
        dialog: Entity<crate::ConfirmDialog>,
    ) -> Result<bool, FrameworkError> {
        let (busy, made, slots) = self.read(dialog, |dialog| {
            (
                dialog.busy,
                dialog.made_actions,
                dialog.confirm_slots().cloned(),
            )
        })?;
        let Some(slots) = slots else {
            return Ok(false);
        };
        if busy
            && let Some(document) = self.world.document_of(dialog.id)
            && self.world.focused(document).is_some_and(|focused| {
                self.read(dialog, |dialog| {
                    let slots = dialog.slots();
                    slots
                        .close_action
                        .iter()
                        .chain(slots.actions.iter())
                        .any(|action| self.overlay_descendant(*action, focused))
                })
                .unwrap_or(false)
            })
        {
            let mut mutations = MutationQueue::new();
            mutations.request_focus(document, Some(dialog.id));
            self.commit_mutations(mutations)?;
        }
        let (cancel_label, confirm_label) = self.confirm_labels(dialog)?;
        // Written as the dialog turns busy and back, not in between: what the
        // application disabled itself stays so.
        let turned = busy != made.disabled_before.is_some();
        let (cancel_was, confirm_was) = made.disabled_before.unwrap_or_default();
        let mut was = [cancel_was, confirm_was];
        for (index, (made, button, label)) in [
            (made.cancel, slots.cancel, cancel_label),
            (made.confirm, slots.confirm, confirm_label),
        ]
        .into_iter()
        .enumerate()
        {
            if made && self.world.contains(button) {
                self.update_component(
                    Entity::<crate::Button>::from_stable_id(button),
                    |button, _| {
                        if *button.label != *label {
                            button.label = label.to_string();
                        }
                        if turned && busy {
                            was[index] = std::mem::replace(&mut button.disabled, true);
                        } else if turned {
                            button.disabled = was[index];
                        }
                    },
                )?;
            }
        }
        if turned && (made.cancel || made.confirm) {
            self.update_component(dialog, |dialog, _| {
                dialog.made_actions.disabled_before = busy.then_some((was[0], was[1]));
            })?;
        }
        Ok(false)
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
            // A button put in place of one the dialog made is the
            // application's own.
            if let Some(shown) = confirm.confirm_slots() {
                let kept = (shown.cancel == slots.cancel, shown.confirm == slots.confirm);
                confirm.made_actions.cancel &= kept.0;
                confirm.made_actions.confirm &= kept.1;
            }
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
        self.update_component(confirm, |confirm, _| {
            confirm.busy = busy;
            confirm.danger = danger;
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
            .tooltips()
            .and_then(|table| table.tooltips.get(&parent))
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

    /// Hang a closed tooltip under `id`.
    fn mount_tooltip(
        &mut self,
        id: StableNodeId,
        configured: crate::IconButtonTooltip,
        cut: bool,
    ) -> Result<(), FrameworkError> {
        let document = self
            .world
            .node(id)
            .ok_or(FrameworkError::MissingView(id))?
            .document;
        let overlay = self.allocate_id();
        let tooltip = Tooltip::with_config(configured.label, configured.config);
        let mut mutations = MutationQueue::new();
        // A host shows only its active child: a row hangs the tooltip under
        // an anchor of its own, so its slots stay. So does any target the
        // application gave no tooltip: it may hold children of its own.
        let host = if cut
            || self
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
            mutations.set_interaction(
                anchor,
                crate::InteractionState {
                    pointer_events: false,
                    focusable: false,
                },
            );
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
                cut,
            },
        );
        Ok(())
    }

    fn unmount_tooltip(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        let Some(existing) = self.component_lifecycle.remove_tooltip(id) else {
            return Ok(());
        };
        let mut mutations = MutationQueue::new();
        if existing.host == id {
            mutations.set_overlay_host(id, crate::OverlayHostState::default());
            mutations.despawn_subtree(existing.overlay);
        } else {
            mutations.despawn_subtree(existing.host);
        }
        self.world.commit(mutations)?;
        self.store.views.remove(&existing.overlay);
        Ok(())
    }

    /// What `id`'s tooltip says while it shows: `configured`, then what the
    /// node tells of its own accord ([`crate::UiWorld::tip_text`]) and it
    /// does not already say, a line each. `None` with neither.
    fn with_own_tip(
        &self,
        id: StableNodeId,
        configured: Option<crate::IconButtonTooltip>,
    ) -> Option<crate::IconButtonTooltip> {
        let own = self.world.tip_text(id);
        if own.is_empty() {
            return configured;
        }
        let mut told = configured
            .as_ref()
            .map_or_else(String::new, |tooltip| tooltip.label.to_string());
        for text in own {
            if told.contains(&*text) {
                continue;
            }
            if !told.is_empty() {
                told.push('\n');
            }
            told.push_str(&text);
        }
        (!told.is_empty()).then(|| crate::IconButtonTooltip {
            label: told.into(),
            config: configured.map_or_else(unasked_tooltip_config, |tooltip| tooltip.config),
        })
    }

    /// Whether `id`'s tooltip shows for what `id` tells of its own accord.
    pub(super) fn shows_own_tip(&self, id: StableNodeId) -> bool {
        self.component_lifecycle
            .tooltips()
            .and_then(|table| table.tooltips.get(&id))
            .is_some_and(|tooltip| tooltip.open && tooltip.cut)
    }

    /// Text can fit, change or be cut short while its tooltip shows, and a
    /// control become usable: say what is so now.
    pub(super) fn refresh_cut_tooltips(&mut self) -> Result<(), FrameworkError> {
        let open = self
            .component_lifecycle
            .tooltips()
            .map_or_else(Vec::new, |table| {
                table
                    .tooltips
                    .iter()
                    .filter(|(target, tooltip)| {
                        tooltip.open && (tooltip.cut || self.world.tells_tip(**target))
                    })
                    .map(|(&target, tooltip)| (target, tooltip.overlay))
                    .collect()
            });
        for (target, overlay) in open {
            match self.with_own_tip(target, self.tooltip_configuration(target)) {
                Some(told) => self.say_in_tooltip(overlay, told)?,
                None => self.leave_tooltip(target)?,
            }
        }
        Ok(())
    }

    fn say_in_tooltip(
        &mut self,
        overlay: StableNodeId,
        told: crate::IconButtonTooltip,
    ) -> Result<(), FrameworkError> {
        let entity = Entity::<Tooltip>::from_stable_id(overlay);
        if self.read(entity, |tooltip| tooltip.label == told.label)? {
            return Ok(());
        }
        self.update_component(entity, |tooltip, _| {
            *tooltip = Tooltip::with_config(told.label, told.config);
        })
    }

    /// Point `pointer`'s tooltip at what lies under `at` and takes no
    /// pointer: a disabled row that cut its text or says why it is disabled.
    /// Only tooltips follow this; the hover stays with what [`Self::set_pointer_hover_at`] was given.
    pub(super) fn sync_tip_hover(
        &mut self,
        document: DocumentId,
        pointer: u64,
        at: Option<(f32, f32)>,
        now: Duration,
    ) -> Result<(), FrameworkError> {
        let tip = at.and_then(|(x, y)| self.world.tip_test(document, x, y));
        let key = (document, pointer);
        let previous = self
            .component_lifecycle
            .tooltips()
            .and_then(|table| table.tip_hover.get(&key))
            .copied();
        if tip == previous {
            return tip.map_or(Ok(()), |tip| self.reposition_follow_cursor_tooltip(tip));
        }
        // With nothing cut, what the pointer hovers underneath goes on.
        let hovered = self.world.pointer_hover(document, pointer);
        let table = self.component_lifecycle.tooltips_mut();
        match tip {
            Some(tip) => table.tip_hover.insert(key, tip),
            None => table.tip_hover.remove(&key),
        };
        if let Some(previous) = previous.filter(|previous| hovered != Some(*previous)) {
            self.leave_tooltip(previous)?;
        }
        let told = tip.filter(|tip| !self.world.tip_text(*tip).is_empty());
        match (told, hovered) {
            (Some(tip), hovered) => {
                if let Some(hovered) = hovered {
                    self.leave_tooltip(hovered)?;
                }
                self.enter_tooltip(tip, now)
            }
            // Back from over the tip onto what it lay on.
            (None, Some(hovered)) if previous.is_some() && previous != Some(hovered) => {
                self.enter_tooltip(hovered, now)
            }
            _ => Ok(()),
        }
    }

    /// Show the cut text of the node the keyboard focus shows on, and put it
    /// away when the focus moves on. A tooltip with no cut text to add stays
    /// the pointer's.
    pub(super) fn sync_focus_tip(&mut self, document: DocumentId) -> Result<(), FrameworkError> {
        let focused = self
            .world
            .focus_visible(document)
            .filter(|id| self.world.tells_cut_text(*id));
        let previous = self
            .component_lifecycle
            .tooltips()
            .and_then(|table| table.focus_tips.get(&document))
            .copied();
        if focused == previous {
            return Ok(());
        }
        if let Some(previous) = previous
            && !self.tip_under_pointer(previous)
        {
            self.leave_tooltip(previous)?;
        }
        let table = self.component_lifecycle.tooltips_mut();
        let Some(focused) = focused else {
            table.focus_tips.remove(&document);
            return Ok(());
        };
        table.focus_tips.insert(document, focused);
        if self.world.cut_text(focused).is_empty() {
            return Ok(());
        }
        for shown in self.showing_tooltips(document) {
            if shown != focused {
                self.leave_tooltip(shown)?;
            }
        }
        self.enter_tooltip(focused, self.component_lifecycle.now)
    }

    /// Whether a pointer rests on `target`, hovering it or only for its tip.
    fn tip_under_pointer(&self, target: StableNodeId) -> bool {
        self.world.hovered_nodes().any(|hovered| hovered == target)
            || self
                .component_lifecycle
                .tooltips()
                .is_some_and(|table| table.tip_hover.values().any(|tip| *tip == target))
    }

    /// The targets in `document` whose tooltip shows or waits out its delay.
    fn showing_tooltips(&self, document: DocumentId) -> Vec<StableNodeId> {
        let Some(table) = self.component_lifecycle.tooltips() else {
            return Vec::new();
        };
        table
            .tooltips
            .iter()
            .filter(|(_, tooltip)| tooltip.open || tooltip.show_at.is_some())
            .map(|(&target, _)| target)
            .chain(table.cut_waiting.keys().copied())
            .filter(|target| self.world.document_of(*target) == Some(document))
            .collect()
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
            .is_some_and(|visual| visual.triggered_menu_overlay(true).is_some())
        {
            self.put_away_trigger_tooltips()?;
        }
        let tooltip = self.tooltip_configuration(id);
        let existing_tooltip = self
            .component_lifecycle
            .tooltips()
            .and_then(|table| table.tooltips.get(&id))
            .copied();
        match (tooltip, existing_tooltip) {
            (Some(configured), None) => {
                self.mount_tooltip(id, configured, false)?;
            }
            (Some(configured), Some(existing)) => {
                if existing.cut
                    && let Some(lifecycle) = self
                        .component_lifecycle
                        .tooltips_mut()
                        .tooltips
                        .get_mut(&id)
                {
                    lifecycle.cut = false;
                }
                let configured = if existing.open {
                    self.with_own_tip(id, Some(configured.clone()))
                        .unwrap_or(configured)
                } else {
                    configured
                };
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
            // One telling cut text follows the text after the next layout.
            (None, Some(existing)) if existing.cut => {}
            (None, Some(_)) => self.unmount_tooltip(id)?,
            (None, None) => {}
        }

        if let Some(ops) = self.capabilities.get::<hooks::ToastOps>().copied() {
            (ops.sync_node_timer)(self, id)?;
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
        if self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::ToastTimer>>()
            .remove(&id)
            .is_some()
            && let Some(ops) = self.capabilities.get::<hooks::ToastOps>().copied()
        {
            let _ = (ops.stop_timer)(self, id);
        }
        let mut single = HashSet::with_capacity(1);
        single.insert(id);
        if let Some(table) = self.component_lifecycle.side_tables.get_mut(&TypeId::of::<
            super::PointerNodeTable<super::text_area_resize::TextAreaResizeTag>,
        >()) {
            table.forget_nodes(&single);
        }
        // What the view itself holds of an interaction is its type's to drop.
        if let Some(park) = self.behavior(id).and_then(|behavior| behavior.park) {
            changed |= park(self, id);
        }
        if let Some(tooltip) = self
            .component_lifecycle
            .tooltips_mut()
            .tooltips
            .get_mut(&id)
        {
            tooltip.show_at = None;
            tooltip.open = false;
            tooltip.pinned = false;
        }
        changed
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

    pub(super) fn resume_component_lifecycle(
        &mut self,
        id: StableNodeId,
    ) -> Result<(), FrameworkError> {
        if let Some(ops) = self.capabilities.get::<hooks::ToastOps>().copied() {
            (ops.start_timer)(self, id)?;
        }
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
        let value = self
            .world
            .widget_visual_ref(id)
            .and_then(crate::WidgetVisualHandle::auto_tooltip)?;
        Some(crate::IconButtonTooltip {
            label: value,
            config: unasked_tooltip_config(),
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
            .tooltips()
            .and_then(|table| table.tooltips.get(&target))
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
        let Some(configured) = self.with_own_tip(target, self.tooltip_configuration(target)) else {
            return Ok(());
        };
        if self.triggers_open_surface(target) {
            return Ok(());
        }
        // One tooltip at a time: the pointer's takes over from the focus's.
        if let Some(document) = self.world.document_of(target) {
            let focus_tip = self
                .component_lifecycle
                .tooltips()
                .and_then(|table| table.focus_tips.get(&document))
                .copied();
            if let Some(focus_tip) = focus_tip.filter(|tip| *tip != target) {
                self.leave_tooltip(focus_tip)?;
            }
        }
        let show_at = now.checked_add(Duration::from_millis(configured.config.delay_ms));
        if let Some(show_at) = show_at
            && !self
                .component_lifecycle
                .tooltips()
                .is_some_and(|table| table.tooltips.contains_key(&target))
        {
            self.component_lifecycle
                .tooltips_mut()
                .cut_waiting
                .insert(target, show_at);
            return Ok(());
        }
        let Some(lifecycle) = self
            .component_lifecycle
            .tooltips_mut()
            .tooltips
            .get_mut(&target)
        else {
            return Ok(());
        };
        lifecycle.show_at = show_at;
        if lifecycle.show_at == Some(now) {
            self.open_tooltip(target)?;
        }
        Ok(())
    }

    pub(super) fn tooltip_target_for_overlay(
        &self,
        host: StableNodeId,
        overlay: StableNodeId,
    ) -> Option<StableNodeId> {
        self.component_lifecycle
            .tooltips()?
            .tooltips
            .iter()
            .find_map(|(&target, lifecycle)| {
                (lifecycle.host == host || lifecycle.overlay == overlay).then_some(target)
            })
    }

    pub(super) fn leave_tooltip(&mut self, target: StableNodeId) -> Result<(), FrameworkError> {
        let table = self.component_lifecycle.tooltips_mut();
        table.cut_waiting.remove(&target);
        let Some(lifecycle) = table.tooltips.get_mut(&target) else {
            return Ok(());
        };
        lifecycle.show_at = None;
        if lifecycle.cut {
            return self.unmount_tooltip(target);
        }
        if !lifecycle.open || lifecycle.pinned {
            return Ok(());
        }
        lifecycle.open = false;
        self.set_tooltip_visible(target, None)?;
        Ok(())
    }

    /// A finger that rests on a control asks for nothing it cut short: that
    /// is no gesture of its own.
    pub(super) fn drop_waiting_cut_tooltip(&mut self, target: Option<StableNodeId>) {
        if let Some(target) = target
            && self
                .component_lifecycle
                .tooltips()
                .is_some_and(|table| table.cut_waiting.contains_key(&target))
        {
            self.component_lifecycle
                .tooltips_mut()
                .cut_waiting
                .remove(&target);
        }
    }

    /// The hovered nodes whose tooltip shows or waits out its delay.
    pub(super) fn hovered_tooltips(&self) -> Vec<StableNodeId> {
        let Some(table) = self.component_lifecycle.tooltips() else {
            return Vec::new();
        };
        self.world
            .hovered_nodes()
            .filter(|target| {
                table.cut_waiting.contains_key(target)
                    || table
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
                .and_then(|visual| visual.triggered_menu_overlay(true))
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
        let Some(table) = self.component_lifecycle.tooltips() else {
            return Ok(());
        };
        let targets = table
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
            .tooltips()
            .and_then(|table| table.tooltips.get(&target))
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
        let Some(lifecycle) = self
            .component_lifecycle
            .tooltips_mut()
            .tooltips
            .get_mut(&target)
        else {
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
            if let Some(lifecycle) = self
                .component_lifecycle
                .tooltips_mut()
                .tooltips
                .get_mut(&target)
            {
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
        let Some(table) = self.component_lifecycle.tooltips() else {
            return Ok(());
        };
        let targets = table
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
        let Some(table) = self.component_lifecycle.tooltips() else {
            return Ok(());
        };
        let targets = table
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
        if self
            .component_lifecycle
            .tooltips_mut()
            .cut_waiting
            .remove(&target)
            .is_some()
        {
            let Some(told) = self.with_own_tip(target, None) else {
                return Ok(false);
            };
            if !self.world.is_overlay_reachable(target) || self.triggers_open_surface(target) {
                return Ok(false);
            }
            self.mount_tooltip(target, told, true)?;
        }
        let Some(lifecycle) = self
            .component_lifecycle
            .tooltips()
            .and_then(|table| table.tooltips.get(&target))
            .copied()
        else {
            return Ok(false);
        };
        if let Some(lifecycle) = self
            .component_lifecycle
            .tooltips_mut()
            .tooltips
            .get_mut(&target)
        {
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
        if self.world.tells_tip(target)
            && let Some(told) = self.with_own_tip(target, self.tooltip_configuration(target))
        {
            self.say_in_tooltip(lifecycle.overlay, told)?;
        }
        self.position_tooltip(target, lifecycle.overlay)?;
        let table = self.component_lifecycle.tooltips_mut();
        if let Some(lifecycle) = table.tooltips.get_mut(&target) {
            lifecycle.open = true;
            table.opened.insert(target);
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
            .table::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .and_then(|cards| cards.get(&root))
            .is_some_and(|state| state.preserve_editor_focus)
            // Editor identity still holds while IME owns the edit commands.
            // Do not use focused_text_editor, which intentionally excludes IME.
            && self
                .focused_plain_editor_node(document)
                .is_some_and(|editor| !self.overlay_descendant(root, editor))
    }

    pub(crate) fn sync_hover_card_focus(&mut self, id: StableNodeId) {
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
        let lifecycle = self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .entry(id)
            .or_default();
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
        if let Some(state) = self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .get_mut(&root)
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
                let state = self
                    .component_lifecycle
                    .table::<super::NodeSideMap<super::HoverCardLifecycle>>()?
                    .get(&root)?;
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
            .widget_visual_ref(root)
            .is_some_and(|v| v.is(crate::VisualRole::OPEN_SURFACE))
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
                    popover.hover_flick_velocity,
                    popover.open,
                )
            },
        ) {
            let Some(delay) = info.0 else {
                return Ok(());
            };
            let flick_suppressed = info.2.is_some_and(|max_v| {
                self.world
                    .document_of(target)
                    .is_some_and(|doc| self.max_pointer_speed_in_document(doc) > max_v)
            });
            (
                delay.as_millis().min(u128::from(u64::MAX)) as u64,
                info.1 || flick_suppressed,
                info.3,
            )
        } else {
            return Ok(());
        };
        let others = self
            .component_lifecycle
            .table::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .map(|cards| {
                cards
                    .iter()
                    .filter(|(id, lifecycle)| {
                        lifecycle.open && lifecycle.hover_opened && **id != target
                    })
                    .map(|(id, _)| *id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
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
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .entry(target)
            .or_default();
        lifecycle.close_at = None;
        if already_open || suppressed {
            lifecycle.show_at = None;
            return Ok(());
        }
        if delay == 0 {
            lifecycle.show_at = None;
            return self.open_hover_surface(target);
        }
        lifecycle.show_at = now.checked_add(Duration::from_millis(delay));
        Ok(())
    }

    /// Open a hover-tracked surface through its type's behavior: naming a type
    /// here would link its projection into programs that never use it.
    fn open_hover_surface(&mut self, target: StableNodeId) -> Result<(), FrameworkError> {
        if let Some(open) = self
            .behavior(target)
            .and_then(|b| b.overlay)
            .and_then(|o| o.open_hover_card)
        {
            open(self, target)?;
        }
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
        let Some(lifecycle) = self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .get_mut(&target)
        else {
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
            .table::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .and_then(|cards| cards.get(&target))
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
        if let Some(lifecycle) = self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .get_mut(&target)
        {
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
            .table::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .and_then(|cards| cards.get(&target))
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
        if let Some(lifecycle) = self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .get_mut(&target)
        {
            lifecycle.open = false;
            lifecycle.hover_opened = false;
            lifecycle.show_at = None;
            lifecycle.close_at = None;
        }
        Ok(true)
    }

    pub(crate) fn refresh_hover_card_flick_gate(
        &mut self,
        target: StableNodeId,
        now: Duration,
    ) -> Result<(), FrameworkError> {
        let Ok((delay, suppressed, flick_max, open)) = self.read(
            Entity::<crate::Popover>::from_stable_id(target),
            |popover| {
                (
                    popover.hover_open_delay,
                    popover.hover_suppressed,
                    popover.hover_flick_velocity,
                    popover.open,
                )
            },
        ) else {
            return Ok(());
        };
        let Some(delay) = delay else {
            return Ok(());
        };
        if open || suppressed {
            return Ok(());
        }
        let Some(max_v) = flick_max else {
            return Ok(());
        };
        let fast = self
            .world
            .document_of(target)
            .is_some_and(|doc| self.max_pointer_speed_in_document(doc) > max_v);
        let delay_ms = delay.as_millis().min(u128::from(u64::MAX)) as u64;
        if fast {
            if let Some(lifecycle) = self
                .component_lifecycle
                .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
                .get_mut(&target)
            {
                lifecycle.show_at = None;
            }
        } else {
            let needs_arm = self
                .component_lifecycle
                .table::<super::NodeSideMap<super::HoverCardLifecycle>>()
                .and_then(|cards| cards.get(&target))
                .is_none_or(|l| l.show_at.is_none());
            if needs_arm {
                if delay_ms == 0 {
                    self.open_hover_surface(target)?;
                } else {
                    let lifecycle = self
                        .component_lifecycle
                        .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
                        .entry(target)
                        .or_default();
                    lifecycle.show_at = Some(now + Duration::from_millis(delay_ms));
                }
            }
        }
        Ok(())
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
            if let Some(lifecycle) = self
                .component_lifecycle
                .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
                .get_mut(&target)
            {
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
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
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
            .table::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .and_then(|cards| cards.get(&target))
            .is_some_and(|lifecycle| lifecycle.open && lifecycle.hover_opened)
        {
            if let Some(lifecycle) = self
                .component_lifecycle
                .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
                .get_mut(&target)
            {
                lifecycle.close_at = None;
            }
            return Ok(false);
        }
        let entity = Entity::<crate::Popover>::from_stable_id(target);
        if !self.read(entity, |popover| popover.open).unwrap_or(false) {
            if let Some(lifecycle) = self
                .component_lifecycle
                .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
                .get_mut(&target)
            {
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
        if let Some(lifecycle) = self
            .component_lifecycle
            .table_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
            .get_mut(&target)
        {
            lifecycle.open = false;
            lifecycle.hover_opened = false;
            lifecycle.show_at = None;
            lifecycle.close_at = None;
        }
        Ok(true)
    }

    /// Drop lifecycle entries whose component is gone.
    pub(crate) fn sweep_hover_cards(&mut self) {
        let Some(mut cards) = self
            .component_lifecycle
            .side_tables
            .remove(&TypeId::of::<super::NodeSideMap<super::HoverCardLifecycle>>())
        else {
            return;
        };
        if let Some(map) = cards
            .as_any_mut()
            .downcast_mut::<super::NodeSideMap<super::HoverCardLifecycle>>()
        {
            map.retain(|target, _| {
                self.store.views.contains_key(target) || self.world.is_elided_view(*target)
            });
        }
        self.component_lifecycle.side_tables.insert(
            TypeId::of::<super::NodeSideMap<super::HoverCardLifecycle>>(),
            cards,
        );
    }

    pub(super) fn position_open_tooltips(
        &mut self,
        document: DocumentId,
    ) -> Result<(), FrameworkError> {
        if self
            .component_lifecycle
            .tooltips()
            .is_none_or(|table| table.opened.is_empty())
        {
            return Ok(());
        }
        let world = &self.world;
        let TooltipTable {
            tooltips, opened, ..
        } = self.component_lifecycle.tooltips_mut();
        opened.retain(|target| tooltips.get(target).is_some_and(|tooltip| tooltip.open));
        let targets: Vec<_> = opened
            .iter()
            .filter(|target| world.document_of(**target) == Some(document))
            .map(|target| (*target, tooltips[target].overlay))
            .collect();
        for (target, overlay) in targets {
            self.position_tooltip(target, overlay)?;
        }
        Ok(())
    }

    pub(crate) fn pointer_location_on(&self, target: StableNodeId) -> Option<(f32, f32)> {
        let document = self.world.document_of(target)?;
        self.component_lifecycle.pointer_positions.iter().find_map(
            |(&(owner, pointer_id), &position)| {
                let on = self.world.pointer_hover(owner, pointer_id) == Some(target)
                    || self.component_lifecycle.tooltips().is_some_and(|table| {
                        table.tip_hover.get(&(owner, pointer_id)) == Some(&target)
                    });
                (owner == document && on).then_some(position)
            },
        )
    }

    pub(super) fn reposition_follow_cursor_tooltip(
        &mut self,
        target: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let Some(lifecycle) = self
            .component_lifecycle
            .tooltips()
            .and_then(|table| table.tooltips.get(&target))
            .copied()
        else {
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
        let pinned = self.tooltip_pinned(target);
        let pointer = (!pinned)
            .then(|| self.pointer_location_on(target))
            .flatten();
        // One the focus asked for has no pointer to follow: it stands over
        // its target, off the text it repeats.
        let placement = match config.placement {
            TooltipPlacement::FollowCursor if pointer.is_none() && !pinned => TooltipPlacement::Top,
            placement => placement,
        };
        let cursor = pointer.unwrap_or((
            anchor.x + anchor.width / 2.0,
            anchor.y + anchor.height / 2.0,
        ));
        // The shared anchored placement, in the viewport less its padding. A
        // tip that follows the pointer hangs from the pointer as a point; one
        // beside its target narrows to the side it takes, as a list does.
        use crate::popover::AnchorOverflow;
        use nana_ui_core::{PopoverAlignment, PopoverPlacement};
        let (anchor, side, alignment, overflow) = match placement {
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
        if placement == TooltipPlacement::FollowCursor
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

/// How a tooltip the application did not ask for shows.
fn unasked_tooltip_config() -> TooltipConfig {
    TooltipConfig {
        delay_ms: 350,
        ..TooltipConfig::default()
    }
}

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
pub mod lifecycle_hooks {
    use super::*;

    /// A scrollport told to follow its end goes there when told, not only
    /// when its content next grows: a "back to latest" control writes
    /// `follow_end` and the offset follows.
    pub fn scroll_view(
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
}
