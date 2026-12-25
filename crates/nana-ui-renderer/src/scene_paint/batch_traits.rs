//! What a batch's commands are, as far as routing and partial repaint care.
//!
//! Every fact here follows from the display list alone, so it is derived
//! once, when the list is built, and travels with it. A frame that reuses
//! the batch reads the answers; nothing walks the commands again to ask.

use super::DrawCommand;
use super::PhysicalRect;
use super::dest::{GroupSlot, blend_clears_outside, slot_reads_backdrop};
use super::encode::{GroupExtent, draw_extents_into};

/// What a command is to these traits; every other draw is `Other`.
#[derive(Clone, Copy)]
enum Role {
    PushGroup,
    PopGroup,
    Text,
    HostTexture,
    Custom,
    PathMask,
    Backdrop(u32),
    Other,
}

impl Role {
    fn of(command: &DrawCommand) -> Self {
        match command {
            DrawCommand::PushGroup { .. } => Self::PushGroup,
            DrawCommand::PopGroup => Self::PopGroup,
            DrawCommand::Text { .. } => Self::Text,
            DrawCommand::HostTexture(_) => Self::HostTexture,
            DrawCommand::Custom { .. } => Self::Custom,
            DrawCommand::PathMask { .. } => Self::PathMask,
            DrawCommand::Backdrop { index } => Self::Backdrop(*index),
            _ => Self::Other,
        }
    }
}

#[derive(Default)]
pub(super) struct BatchTraits {
    /// A host texture or custom GPU node draws pixels the scene does not
    /// describe, which can change while the scene stands still.
    pub(super) has_external_pixels: bool,
    /// A `Backdrop` command at any depth.
    pub(super) has_backdrop: bool,
    /// A group whose blend reads what is behind it.
    pub(super) has_reading_blend: bool,
    /// Requests of the `Backdrop` commands outside every group, in list
    /// order: the ones damage spreads through.
    pub(super) top_level_backdrops: Vec<u32>,
    /// Where the `HostTexture` commands are, in list order, so that what a
    /// frame asks of each slot costs the host textures and not the list.
    pub(super) host_texture_commands: Vec<usize>,
    /// What each command can change of what it draws onto.
    pub(super) draw_extents: Vec<GroupExtent>,
    scissored_repaint: bool,
    text_free_prefix: Option<usize>,
}

impl BatchTraits {
    /// Derive every trait of `commands` and `group_slots` in one pass,
    /// replacing what was here.
    /// `painted` is what the batched commands paint, in their order.
    pub(super) fn derive(
        &mut self,
        commands: &[DrawCommand],
        painted: &[PhysicalRect],
        group_slots: &[GroupSlot],
    ) {
        draw_extents_into(commands, painted, &mut self.draw_extents);
        self.derive_roles(commands.iter().map(Role::of), group_slots);
    }

    fn derive_roles(&mut self, roles: impl Iterator<Item = Role>, group_slots: &[GroupSlot]) {
        self.has_external_pixels = false;
        self.has_backdrop = false;
        self.has_reading_blend = group_slots.iter().any(slot_reads_backdrop);
        self.top_level_backdrops.clear();
        self.host_texture_commands.clear();
        self.scissored_repaint = !group_slots
            .iter()
            .any(|slot| slot_reads_backdrop(slot) || blend_clears_outside(slot.mix_blend));
        self.text_free_prefix = None;

        let mut depth = 0usize;
        // Start of the top-level command the walk is in or inside.
        let mut top = 0usize;
        let mut prefix_open = true;
        for (index, role) in roles.enumerate() {
            if depth == 0 {
                top = index;
            }
            match role {
                Role::PushGroup => depth = depth.saturating_add(1),
                Role::PopGroup => depth = depth.saturating_sub(1),
                Role::Text => {
                    if prefix_open {
                        prefix_open = false;
                        self.text_free_prefix = (top > 0).then_some(top);
                    }
                }
                Role::HostTexture => {
                    self.has_external_pixels = true;
                    self.host_texture_commands.push(index);
                    prefix_open = false;
                    if depth > 0 {
                        self.scissored_repaint = false;
                    }
                }
                Role::Custom => {
                    self.has_external_pixels = true;
                    prefix_open = false;
                    self.scissored_repaint = false;
                }
                Role::PathMask => self.scissored_repaint = false,
                Role::Backdrop(index) => {
                    self.has_backdrop = true;
                    if depth > 0 {
                        self.scissored_repaint = false;
                    } else {
                        self.top_level_backdrops.push(index);
                    }
                }
                Role::Other => {}
            }
        }
    }

    /// True when the commands can be soundly scissored to a sub-rectangle of
    /// a target that clears, without reading outside it or leaving stale
    /// pixels: no custom node or path mask, no host texture or backdrop
    /// inside a group, and no group that reads its backdrop or clears what
    /// is outside it. A target that loads instead of clearing never can.
    pub(super) fn supports_partial_damage(&self, viewport_clear: bool) -> bool {
        viewport_clear && self.scissored_repaint
    }

    /// Where per-glyph presentation, which moves text alone, starts changing
    /// a frame's pixels: its first text draw, or the group that holds it. A
    /// GPU node before it draws pixels the scene does not describe, so a
    /// frame with one there keeps no prefix. So does a frame that loads the
    /// dest rather than clearing it, as its prefix then depends on what was
    /// there.
    pub(super) fn prefix_split(&self, clears: bool) -> Option<usize> {
        if clears { self.text_free_prefix } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::Role::{Backdrop, Custom, HostTexture, Other, PathMask, PopGroup, PushGroup, Text};
    use super::*;
    use crate::scene_paint::clip::FragmentClip;

    fn traits(roles: &[Role], blends: &[u32]) -> BatchTraits {
        let slots: Vec<GroupSlot> = blends
            .iter()
            .map(|&blend| GroupSlot::dest(1.0, [1.0; 3], 0.0, 0.0, blend, FragmentClip::PASS))
            .collect();
        let mut traits = BatchTraits::default();
        traits.derive_roles(roles.iter().copied(), &slots);
        traits
    }

    #[test]
    fn the_prefix_ends_at_the_first_text_or_the_group_that_holds_it() {
        assert_eq!(
            traits(&[Other, Other, Text], &[]).prefix_split(true),
            Some(2)
        );
        assert_eq!(
            traits(&[Other, PushGroup, Other, Text, PopGroup], &[0]).prefix_split(true),
            Some(1)
        );
        // Nothing before the text to keep.
        assert_eq!(traits(&[Text, Other], &[]).prefix_split(true), None);
        assert_eq!(
            traits(&[PushGroup, Text, PopGroup], &[0]).prefix_split(true),
            None
        );
        assert_eq!(traits(&[Other, Other], &[]).prefix_split(true), None);
        // A dest that loads keeps no prefix.
        assert_eq!(traits(&[Other, Text], &[]).prefix_split(false), None);
    }

    #[test]
    fn external_pixels_before_the_text_leave_no_prefix() {
        assert_eq!(
            traits(&[Other, HostTexture, Text], &[]).prefix_split(true),
            None
        );
        assert_eq!(traits(&[Other, Custom, Text], &[]).prefix_split(true), None);
        // After the text they are past the split.
        assert_eq!(
            traits(&[Other, Text, HostTexture, Custom], &[]).prefix_split(true),
            Some(1)
        );
    }

    #[test]
    fn external_pixels_and_backdrops_are_found_at_any_depth() {
        let plain = traits(&[Other, Text, PushGroup, Other, PopGroup], &[0]);
        assert!(!plain.has_external_pixels && !plain.has_backdrop && !plain.has_reading_blend);
        assert!(plain.top_level_backdrops.is_empty());

        assert!(plain.host_texture_commands.is_empty());

        assert!(traits(&[HostTexture], &[]).has_external_pixels);
        let hosts = traits(
            &[HostTexture, Other, PushGroup, HostTexture, PopGroup, Custom],
            &[0],
        );
        assert_eq!(hosts.host_texture_commands, [0, 3]);
        assert!(traits(&[PushGroup, Custom, PopGroup], &[0]).has_external_pixels);

        let backdrops = traits(
            &[Backdrop(4), PushGroup, Backdrop(5), PopGroup, Backdrop(6)],
            &[0],
        );
        assert!(backdrops.has_backdrop);
        assert_eq!(backdrops.top_level_backdrops, [4, 6]);
        let grouped = traits(&[PushGroup, Backdrop(5), PopGroup], &[0]);
        assert!(grouped.has_backdrop && grouped.top_level_backdrops.is_empty());
    }

    #[test]
    fn only_a_list_that_reads_nothing_outside_a_scissor_repaints_under_one() {
        let ok =
            |roles: &[Role], blends: &[u32]| traits(roles, blends).supports_partial_damage(true);
        assert!(ok(&[Other, Text, PushGroup, Other, PopGroup], &[0]));
        assert!(ok(&[HostTexture, Backdrop(0)], &[]));
        assert!(!ok(&[Other, PathMask], &[]));
        assert!(!ok(&[Other, Custom], &[]));
        assert!(!ok(&[PushGroup, HostTexture, PopGroup], &[0]));
        assert!(!ok(&[PushGroup, Backdrop(0), PopGroup], &[0]));
        // Back outside the group they are fine again.
        assert!(ok(
            &[PushGroup, Other, PopGroup, HostTexture, Backdrop(0)],
            &[0]
        ));
        // A target that loads never can.
        assert!(!traits(&[Other], &[]).supports_partial_damage(false));
    }

    #[test]
    fn a_group_that_reads_its_backdrop_is_never_scissored() {
        let ordinary = traits(&[PushGroup, Other, PopGroup], &[0, 2]);
        assert!(!ordinary.has_reading_blend && ordinary.supports_partial_damage(true));
        // Whichever slot it is, and whether or not its group is in the list.
        for blends in [&[3][..], &[0, 16], &[26, 0]] {
            let reading = traits(&[PushGroup, Other, PopGroup], blends);
            assert!(reading.has_reading_blend && !reading.supports_partial_damage(true));
        }
    }

    #[test]
    fn commands_are_read_for_what_they_are() {
        let full = crate::PhysicalRect {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        };
        let quads = || DrawCommand::Quads {
            range: 0..1,
            scissor: full,
        };
        let mask = DrawCommand::PathMask {
            range: crate::scene_paint::mesh::PathRange {
                first_index: 0,
                index_count: 3,
                instance: 0,
                pattern: None,
            },
            scissor: full,
            mode: nana_ui_scene::LayerMaskMode::Erase,
        };
        let slots = [GroupSlot::dest(
            1.0,
            [1.0; 3],
            0.0,
            0.0,
            0,
            FragmentClip::PASS,
        )];
        let group = |inner: DrawCommand| {
            [
                quads(),
                DrawCommand::Backdrop { index: 4 },
                DrawCommand::PushGroup { layer: 0, slot: 0 },
                inner,
                DrawCommand::PopGroup,
                DrawCommand::Backdrop { index: 6 },
            ]
        };
        let mut traits = BatchTraits::default();
        traits.derive(&group(quads()), &[], &slots);
        assert!(traits.has_backdrop && traits.supports_partial_damage(true));
        assert_eq!(traits.top_level_backdrops, [4, 6]);

        traits.derive(&group(DrawCommand::Backdrop { index: 5 }), &[], &slots);
        assert_eq!(traits.top_level_backdrops, [4, 6]);
        assert!(!traits.supports_partial_damage(true));

        traits.derive(&group(mask), &[], &slots);
        assert!(!traits.supports_partial_damage(true));
    }

    #[test]
    fn deriving_again_replaces_what_was_there() {
        let mut traits = traits(&[Other, Custom, HostTexture, Backdrop(1), PathMask], &[3]);
        traits.derive_roles([Other, Text].into_iter(), &[]);
        assert!(!traits.has_external_pixels && !traits.has_backdrop && !traits.has_reading_blend);
        assert!(traits.top_level_backdrops.is_empty() && traits.host_texture_commands.is_empty());
        assert!(traits.supports_partial_damage(true));
        assert_eq!(traits.prefix_split(true), Some(1));
    }
}
