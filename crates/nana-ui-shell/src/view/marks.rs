//! Settings-group declarative marks (`group_block`, `expansion_body`, `settings_group`).
//!
//! Built on the shared runtime marks (`GroupRow`, `CONTENT_INSET`,
//! `RaisedSurfacePainter`) from `nana_ui_runtime::view`.

use nana_ui_core::{
    LengthSpec, RadiusTier, SemanticColorRole, SpacingRole, SpacingStep, TextWeight, TypeRole,
};
use nana_ui_runtime::__framework::view::style::{ContainerStyle, container_styles};
use nana_ui_runtime::view::{
    AnyView, CONTENT_INSET, GroupRow, IntoView, RaisedSurfacePainter, ViewBuilder, widget,
};
use nana_ui_runtime::{Divider, Stack, Text};

use crate::{HintPlacement, SettingsGroup};

/// The inset hairline between two rows of a group. The group shows it only
/// between two shown rows.
fn group_divider() -> AnyView {
    // Inset like the rows' copy: the card's content line, by the same step.
    widget(Divider::horizontal().inset_step(CONTENT_INSET)).into_any()
}

/// A group's block with no heading of its own: a subtle, borderless plate
/// whose inset is the content line its rows stand on, holding one
/// [`crate::SettingsGroup`] so the rows' group edges and dividers follow
/// what is shown. Rows that draw their own dividers (`SettingsRow::divided`)
/// go in as they are; nothing in the block adds a second inset.
///
/// The plate of [`SettingsGroupView::inset`], for a consumer that builds
/// its own heading or puts the block under one.
pub fn group_block(children: impl IntoView) -> GroupBlock {
    GroupBlock {
        children: children.into_any(),
        quiet: false,
        gap: None,
        hint_placement: None,
    }
}

/// A [`group_block`] being set up; a view.
pub struct GroupBlock {
    children: AnyView,
    quiet: bool,
    gap: Option<SpacingStep>,
    hint_placement: Option<HintPlacement>,
}

impl GroupBlock {
    /// No plate and no inset: the members stand on the surrounding content
    /// line (a task card's key–value summary under its heading).
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Space between the block's members. None by default: rows carry
    /// their own air, and their dividers must stay continuous.
    pub fn gap(mut self, step: impl Into<SpacingStep>) -> Self {
        self.gap = Some(step.into());
        self
    }

    /// Where the hints of the rows in the block go; see
    /// [`crate::SettingsGroup::hint_placement`](field@crate::SettingsGroup::hint_placement).
    pub fn hint_placement(mut self, placement: HintPlacement) -> Self {
        self.hint_placement = Some(placement);
        self
    }
}

impl IntoView for GroupBlock {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let GroupBlock {
            children,
            quiet,
            gap,
            hint_placement,
        } = self;
        let mut plate = Stack::column(0.0).width(LengthSpec::Fill);
        if !quiet {
            plate = plate
                .surface(SemanticColorRole::Subtle)
                .radius(RadiusTier::Md)
                .padding_step(SpacingStep::Xl, SpacingStep::Xs);
        }
        let mut group = SettingsGroup::new();
        if let Some(gap) = gap {
            group = group.gap(nana_ui_core::SpacingTokens::DEFAULT.resolve(gap));
        }
        group.hint_placement = hint_placement;
        widget(plate)
            .children(widget(group).children(children))
            .build(vb)
    }
}

/// What a row opens in place, one level in: a recessed plate (the window's
/// own background, no rim: air rather than another frame sets it apart)
/// under the row, its content standing `lead` in from the row's start so it
/// lines up with the open row's title. Its rows are one
/// [`crate::SettingsGroup`]. The bottom is a step tighter than the top: the
/// next row brings its own air.
pub fn expansion_body(lead: f32, children: impl IntoView) -> AnyView {
    let pad = nana_ui_core::space::MD;
    widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .radius(RadiusTier::Sm)
            .with_layout(|layout| {
                layout.padding_left = Some(LengthSpec::Px(pad));
                layout.padding_right = Some(LengthSpec::Px(pad));
                layout.padding_top = Some(LengthSpec::Px(pad));
                layout.padding_bottom = Some(LengthSpec::Px(nana_ui_core::space::SM));
                layout.margin_left = Some(LengthSpec::Px((lead - pad).max(0.0)));
                layout.margin_bottom = Some(LengthSpec::Px(nana_ui_core::space::SM));
            }),
    )
    .children(widget(SettingsGroup::new()).children(children))
    .into_any()
}

/// A settings group: `title` (when there is one) above a raised card whose
/// rows are separated by inset hairlines. A hidden row takes its hairline
/// with it, whichever row it is. `.class`, `.css` and `.visible` style the
/// group (the column holding the title and the card).
pub fn settings_group(title: Option<String>, rows: Vec<GroupRow>) -> SettingsGroupView {
    SettingsGroupView {
        title,
        rows,
        container: ContainerStyle::default(),
        inset: false,
        divided: true,
        footer: None,
        hint_placement: None,
    }
}

/// A [`settings_group`] being set up; a view.
pub struct SettingsGroupView {
    title: Option<String>,
    rows: Vec<GroupRow>,
    container: ContainerStyle,
    inset: bool,
    divided: bool,
    footer: Option<AnyView>,
    hint_placement: Option<HintPlacement>,
}

container_styles!([] SettingsGroupView);

impl SettingsGroupView {
    fn container_style_mut(&mut self) -> &mut ContainerStyle {
        &mut self.container
    }

    /// A subtle, borderless block instead of the raised card (a
    /// [`group_block`]): the title stands on the rows' text line and
    /// [`SpacingRole::Attach`] above the block. The block's inset is the
    /// content line, so its rows go in with
    /// [`group_row`](nana_ui_runtime::view::group_row), not
    /// [`group_row_on_line`](nana_ui_runtime::view::group_row_on_line),
    /// and its hairlines span the block's content.
    pub fn inset(mut self) -> Self {
        self.inset = true;
        self
    }

    /// The group's own actions under its card or block: the buttons that
    /// carry its task on, as close to it as the title is, so they read as
    /// this group's and not the next one's.
    pub fn footer(mut self, footer: impl IntoView) -> Self {
        self.footer = Some(footer.into_any());
        self
    }

    /// Where the hints of the group's rows go: [`crate::HintPlacement::Help`]
    /// for an inspector or a form, whose rows stay one line tall; see
    /// [`crate::SettingsGroup::hint_placement`](field@crate::SettingsGroup::hint_placement).
    pub fn hint_placement(mut self, placement: HintPlacement) -> Self {
        self.hint_placement = Some(placement);
        self
    }

    /// Whether to insert inset hairlines between rows (default `true`).
    pub fn divided(mut self, divided: bool) -> Self {
        self.divided = divided;
        self
    }
}

impl IntoView for SettingsGroupView {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let SettingsGroupView {
            title,
            rows,
            container,
            inset,
            divided,
            footer,
            hint_placement,
        } = self;
        let mut members: Vec<AnyView> = Vec::new();
        for (i, GroupRow { view, visible }) in rows.into_iter().enumerate() {
            if divided && i > 0 {
                members.push(if inset {
                    widget(Divider::horizontal()).into_any()
                } else {
                    group_divider()
                });
            }
            let row = widget(Stack::column(0.0)).children(view);
            members.push(match visible {
                Some(visible) => row.visible(visible).into_any(),
                None => row.into_any(),
            });
        }
        let mut group = Stack::column(0.0).width(LengthSpec::Fill);
        if title.is_some() || footer.is_some() {
            group = group.gap_step(if inset {
                SpacingRole::Attach.step()
            } else {
                SpacingStep::Md
            });
        }
        // The title stands on the rows' text: the block's inset when inset,
        // a little in from the raised card's edge otherwise.
        let title_inset = if inset {
            nana_ui_core::space::XL
        } else {
            nana_ui_core::space::XS
        };
        let card = if inset {
            let mut block = group_block(members);
            block.hint_placement = hint_placement;
            block.into_any()
        } else {
            let mut group = SettingsGroup::new();
            group.hint_placement = hint_placement;
            let mut frame = Stack::column(0.0)
                .width(LengthSpec::Fill)
                .radius(RadiusTier::Lg)
                .painter(RaisedSurfacePainter(RadiusTier::Lg));
            if !divided {
                frame = frame.padding_xy(0.0, nana_ui_core::space::XS);
            }
            widget(frame)
                .children(widget(group).children(members))
                .into_any()
        };
        container
            .apply(widget(group))
            .children((
                title.map(|title| {
                    widget(Stack::row(0.0).with_layout(|l| {
                        l.padding_left = Some(LengthSpec::Px(title_inset));
                    }))
                    .children(widget(
                        Text::new(title)
                            .role(TypeRole::Meta)
                            .weight(TextWeight::Semibold)
                            .color(SemanticColorRole::Muted),
                    ))
                }),
                card,
                footer,
            ))
            .build(vb)
    }
}
