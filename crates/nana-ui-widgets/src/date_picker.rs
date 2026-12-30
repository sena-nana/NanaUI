//! Month grid the user picks a day from.
//!
//! Assembled from existing controls — a header row of icon buttons and a text
//! label, then a grid of day buttons — rather than a painted calendar, so it
//! inherits control sizing, focus, hover and accessibility unchanged. Place it
//! wherever you want it: inline in a form, or inside a `Popover` the
//! application owns.
//!
//! It reports the day the user chose. Formatting the month heading, storing the
//! value and deciding what a date means stay the application's; supply the
//! heading through [`DatePicker::month_label`].

use std::sync::Arc;

use nana_ui_core::{
    AlignSpec, ButtonKind, CivilDate, ControlSize, FlexDirection, LengthSpec, MonthGrid,
    SemanticColorRole, WeekStart, space,
};
use nana_ui_runtime::Icons;

use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, Entity, FrameworkError,
    InteractionState, MutationQueue, NodeKind, NodeStyle, StableNodeId, Stack, UiWorld,
};
use nana_ui_runtime::{Activate, Button, IconButton, Text};

/// The user picked a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateChanged {
    pub date: CivilDate,
}

/// The visible month changed, so the application can refresh the heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateCursorMoved {
    pub year: i32,
    pub month: u8,
}

/// Child nodes [`DatePicker::assemble`] owns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DatePickerSlots {
    pub previous: Option<StableNodeId>,
    pub heading: Option<StableNodeId>,
    pub next: Option<StableNodeId>,
    pub header: Option<StableNodeId>,
    pub grid: Option<StableNodeId>,
    pub days: Vec<StableNodeId>,
}

/// Calendar month grid (`nana.date-picker`).
#[derive(Debug, Clone, PartialEq)]
pub struct DatePicker {
    /// Selected day, if any.
    pub value: Option<CivilDate>,
    /// Month on screen. Paging moves this without changing `value`.
    pub cursor: CivilDate,
    pub week_start: WeekStart,
    /// Inclusive selectable range. Days outside it render disabled.
    pub minimum: Option<CivilDate>,
    pub maximum: Option<CivilDate>,
    pub disabled: bool,
    pub size: ControlSize,
    /// Heading text. The application formats it, because month names are
    /// locale- and calendar-specific and the framework ships no locale data.
    pub month_label: Arc<str>,
    pub style: NodeStyle,
    pub(crate) slots: DatePickerSlots,
}

impl DatePicker {
    /// Grid showing the month `cursor` falls in.
    pub fn new(cursor: CivilDate) -> Self {
        Self {
            value: None,
            cursor,
            week_start: WeekStart::default(),
            minimum: None,
            maximum: None,
            disabled: false,
            size: ControlSize::Small,
            month_label: Arc::from(""),
            style: grid_style(),
            slots: DatePickerSlots::default(),
        }
    }

    /// Grid showing the selected day's month.
    pub fn selected(value: CivilDate) -> Self {
        Self {
            value: Some(value),
            ..Self::new(value)
        }
    }

    pub fn value(mut self, value: Option<CivilDate>) -> Self {
        self.value = value;
        self
    }

    pub fn week_start(mut self, week_start: WeekStart) -> Self {
        self.week_start = week_start;
        self
    }

    pub fn range(mut self, minimum: Option<CivilDate>, maximum: Option<CivilDate>) -> Self {
        self.minimum = minimum;
        self.maximum = maximum;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    /// Heading for the visible month, e.g. `2026 年 9 月`.
    pub fn month_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.month_label = label.into();
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn slots(&self) -> &DatePickerSlots {
        &self.slots
    }

    /// Whether `date` is inside the selectable range.
    pub fn selectable(&self, date: CivilDate) -> bool {
        !self.disabled
            && self.minimum.is_none_or(|minimum| date >= minimum)
            && self.maximum.is_none_or(|maximum| date <= maximum)
    }

    /// The month on screen.
    pub fn grid(&self) -> MonthGrid {
        MonthGrid::new(self.cursor.year(), self.cursor.month(), self.week_start)
            .expect("cursor is a valid date, so its month has a grid")
    }

    /// Pages the visible month, leaving the selection alone.
    pub fn shift_month(&mut self, months: i32) {
        self.cursor = self.cursor.shift_months(months);
    }
}

/// As wide as two digits need, with no padding beside them.
fn day_button(size: ControlSize) -> Button {
    let mut button = Button::new("").kind(ButtonKind::Text).size(size);
    button.style.set_control_padding_x(None);
    let layout = Arc::make_mut(&mut button.style.layout);
    layout.width = Some(LengthSpec::Px(28.0));
    layout.padding_left = Some(LengthSpec::Px(0.0));
    layout.padding_right = Some(LengthSpec::Px(0.0));
    button
}

fn grid_style() -> NodeStyle {
    let mut style = NodeStyle::default();
    let layout = Arc::make_mut(&mut style.layout);
    layout.direction = Some(FlexDirection::Column);
    layout.gap = Some(LengthSpec::Px(space::XS));
    layout.width = Some(LengthSpec::Shrink);
    style
}

impl ComponentView for DatePicker {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DATE_PICKER.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            assembler: Some(DatePicker::assemble),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "date-picker".into(),
        }
    }

    fn reconcile(&mut self, mut next: Self) {
        // Child identities are runtime-owned; the visible month is the user's
        // paging unless the application moved the selection.
        next.slots = self.slots.clone();
        if self.value == next.value {
            next.cursor = self.cursor;
        }
        *self = next;
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Table,
                label: Some(Arc::clone(&self.month_label)),
                disabled: self.disabled,
                ..AccessibilityState::default()
            },
        );
    }
}

impl DatePicker {
    /// Builds (or refreshes) the header and day buttons of a [`DatePicker`].
    ///
    /// Runs by itself after each write that changes the picker. Day buttons
    /// are reused across months: they show, and report when pressed, the days
    /// of the month on screen. Returns whether it created the children.
    pub fn assemble(
        cx: &mut AppContext,
        picker: Entity<DatePicker>,
    ) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(picker.stable_id())
            .ok_or(FrameworkError::MissingView(picker.stable_id()))?
            .document;
        let snapshot = cx.read(picker, Clone::clone)?;
        let grid = snapshot.grid();
        let created = snapshot.slots.days.is_empty();

        let mut slots = snapshot.slots.clone();
        if created {
            let header = cx.create_detached_component(
                document,
                Stack::fill_row(space::XS).align(AlignSpec::Center),
            )?;
            let previous = cx.create_detached_component(
                document,
                IconButton::new(
                    Icons::ArrowLeft,
                    Arc::clone(&cx.world().framework_strings().date_picker_previous_month),
                )
                .kind(ButtonKind::Text)
                .size(snapshot.size),
            )?;
            let heading = cx.create_detached_component(document, Text::new(""))?;
            let next = cx.create_detached_component(
                document,
                IconButton::new(
                    Icons::ArrowRight,
                    Arc::clone(&cx.world().framework_strings().date_picker_next_month),
                )
                .kind(ButtonKind::Text)
                .size(snapshot.size),
            )?;
            cx.append_child(header, previous)?;
            cx.append_child(header, heading)?;
            cx.append_child(header, next)?;
            cx.append_child(picker, header)?;

            cx.observe(previous, picker, |picker, _: &Activate, cx| {
                if picker.disabled {
                    return;
                }
                picker.shift_month(-1);
                cx.reassemble();
                cx.emit(DateCursorMoved {
                    year: picker.cursor.year(),
                    month: picker.cursor.month(),
                });
            })?;
            cx.observe(next, picker, |picker, _: &Activate, cx| {
                if picker.disabled {
                    return;
                }
                picker.shift_month(1);
                cx.reassemble();
                cx.emit(DateCursorMoved {
                    year: picker.cursor.year(),
                    month: picker.cursor.month(),
                });
            })?;

            let body = cx.create_detached_component(document, Stack::column(space::XXS))?;
            cx.append_child(picker, body)?;
            let mut days = Vec::with_capacity(42);
            for week in &grid.weeks {
                let row = cx.create_detached_component(document, Stack::row(space::XXS))?;
                cx.append_child(body, row)?;
                for _ in week {
                    let index = days.len();
                    let day = cx.create_detached_component(document, day_button(snapshot.size))?;
                    cx.append_child(row, day)?;
                    cx.observe(day, picker, move |picker, _: &Activate, cx| {
                        let Some(date) = picker.grid().cells().nth(index).map(|cell| cell.date)
                        else {
                            return;
                        };
                        if !picker.selectable(date) {
                            return;
                        }
                        picker.value = Some(date);
                        picker.cursor = date;
                        cx.reassemble();
                        cx.emit(DateChanged { date });
                    })?;
                    days.push(day.stable_id());
                }
            }
            slots = DatePickerSlots {
                previous: Some(previous.stable_id()),
                heading: Some(heading.stable_id()),
                next: Some(next.stable_id()),
                header: Some(header.stable_id()),
                grid: Some(body.stable_id()),
                days,
            };
            cx.update_component(picker, |picker, _| picker.slots = slots.clone())?;
        }

        if let Some(heading) = slots.heading {
            let label = snapshot.month_label.to_string();
            cx.update_component(Entity::<Text>::from_stable_id(heading), |text, _| {
                text.value = label
            })?;
        }

        for id in [slots.previous, slots.next].into_iter().flatten() {
            cx.update_component(Entity::<IconButton>::from_stable_id(id), |button, _| {
                button.disabled = snapshot.disabled;
            })?;
        }

        // Refresh every cell for the month now on screen.
        for (cell, id) in grid.cells().zip(slots.days.iter().copied()) {
            let date = cell.date;
            let selected = snapshot.value == Some(date);
            let selectable = snapshot.selectable(date) && cell.in_month;
            let day = Entity::<Button>::from_stable_id(id);
            cx.update_component(day, |button, _| {
                button.label = date.day().to_string();
                button.disabled = !selectable;
                button.kind = if selected {
                    ButtonKind::Selected
                } else if cell.in_month {
                    ButtonKind::Text
                } else {
                    ButtonKind::Ghost
                };
                button
                    .style
                    .set_foreground((!cell.in_month).then_some(SemanticColorRole::Faint));
            })?;
        }
        Ok(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::{DocumentId, LayoutPartKind, LayoutViewport};
    use std::sync::{Arc as StdArc, Mutex};

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn date(year: i32, month: u8, day: u8) -> CivilDate {
        CivilDate::new(year, month, day).unwrap()
    }

    #[test]
    fn assembling_builds_six_weeks_of_days_and_reuses_them_across_months() {
        let mut cx = AppContext::new();
        let picker = cx
            .create_component(
                document(),
                DatePicker::selected(date(2026, 9, 9)).month_label("2026 年 9 月"),
            )
            .unwrap();

        assert!(DatePicker::assemble(&mut cx, picker).unwrap());
        let days = cx
            .read(picker, |picker| picker.slots().days.clone())
            .unwrap();
        assert_eq!(days.len(), 42, "always six whole weeks");

        // The selected day carries the selected chrome; a trailing day is
        // disabled because it is outside the month.
        let labels = |cx: &AppContext, days: &[StableNodeId]| {
            days.iter()
                .map(|id| {
                    cx.read(Entity::<Button>::from_stable_id(*id), |button| {
                        button.label.clone()
                    })
                    .unwrap()
                })
                .collect::<Vec<_>>()
        };
        let before = labels(&cx, &days);
        assert_eq!(
            before[1], "1",
            "2026-09-01 is the second cell of a Monday grid"
        );

        // Paging refreshes the same buttons rather than rebuilding the grid.
        cx.update_component(picker, |picker, _| picker.shift_month(1))
            .unwrap();
        let after_ids = cx
            .read(picker, |picker| picker.slots().days.clone())
            .unwrap();
        assert_eq!(after_ids, days, "day buttons are reused");
        assert_ne!(labels(&cx, &days), before, "their labels follow the month");
    }

    #[test]
    fn only_selectable_days_report_a_change() {
        let mut cx = AppContext::new();
        let picker = cx
            .create_component(
                document(),
                DatePicker::new(date(2026, 9, 1))
                    .range(Some(date(2026, 9, 10)), Some(date(2026, 9, 20))),
            )
            .unwrap();
        DatePicker::assemble(&mut cx, picker).unwrap();
        let days = cx
            .read(picker, |picker| picker.slots().days.clone())
            .unwrap();

        let seen = StdArc::new(Mutex::new(Vec::new()));
        let out = StdArc::clone(&seen);
        cx.on(picker, move |_picker, event: &DateChanged, _| {
            out.lock().unwrap().push(event.date)
        })
        .unwrap();

        let grid = MonthGrid::new(2026, 9, WeekStart::Monday).unwrap();
        let cell_of = |day: u8| {
            grid.cells()
                .position(|cell| cell.in_month && cell.date.day() == day)
                .expect("day is in the grid")
        };

        // Below the minimum: activation is refused.
        cx.activate_node(days[cell_of(5)]).unwrap();
        assert!(seen.lock().unwrap().is_empty());

        // Inside the range: the picker commits it itself.
        cx.activate_node(days[cell_of(15)]).unwrap();
        assert_eq!(&*seen.lock().unwrap(), &[date(2026, 9, 15)]);
        assert_eq!(
            cx.read(picker, |picker| picker.value).unwrap(),
            Some(date(2026, 9, 15))
        );

        // Above the maximum: refused.
        cx.activate_node(days[cell_of(25)]).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    /// The labels, states and target dates of the days follow the month on
    /// screen, without the application assembling anything.
    #[test]
    fn a_day_pressed_after_paging_is_the_day_on_screen() {
        let mut cx = AppContext::new();
        let picker = cx
            .create_component(document(), DatePicker::selected(date(2026, 9, 9)))
            .unwrap();
        DatePicker::assemble(&mut cx, picker).unwrap();
        let slots = cx.read(picker, |picker| picker.slots().clone()).unwrap();
        let seen = StdArc::new(Mutex::new(Vec::new()));
        let out = StdArc::clone(&seen);
        cx.on(picker, move |_picker, event: &DateChanged, _| {
            out.lock().unwrap().push(event.date)
        })
        .unwrap();
        let day = |cx: &AppContext, index: usize| {
            cx.read(
                Entity::<Button>::from_stable_id(slots.days[index]),
                |button| {
                    (
                        button.label.clone(),
                        button.disabled,
                        button.kind,
                        button.style.foreground_role(),
                    )
                },
            )
            .unwrap()
        };
        let october = MonthGrid::new(2026, 10, WeekStart::Monday).unwrap();
        let cell_of = |wanted: CivilDate| {
            october
                .cells()
                .position(|cell| cell.date == wanted)
                .unwrap()
        };

        cx.activate_node(slots.next.unwrap()).unwrap();
        for (index, cell) in october.cells().enumerate() {
            let (label, disabled, _, foreground) = day(&cx, index);
            assert_eq!(label, cell.date.day().to_string());
            assert_eq!(disabled, !cell.in_month, "{:?}", cell.date);
            assert_eq!(foreground.is_none(), cell.in_month, "{:?}", cell.date);
        }

        let fifteenth = cell_of(date(2026, 10, 15));
        cx.activate_node(slots.days[fifteenth]).unwrap();
        assert_eq!(&*seen.lock().unwrap(), &[date(2026, 10, 15)]);
        assert_eq!(day(&cx, fifteenth).2, ButtonKind::Selected);
    }

    #[test]
    fn what_the_application_writes_shows_at_once() {
        let mut cx = AppContext::new();
        let picker = cx
            .create_component(document(), DatePicker::new(date(2026, 9, 1)))
            .unwrap();
        DatePicker::assemble(&mut cx, picker).unwrap();
        let slots = cx.read(picker, |picker| picker.slots().clone()).unwrap();

        cx.update_component(picker, |picker, _| {
            picker.cursor = date(2026, 10, 1);
            picker.month_label = Arc::from("October 2026");
            picker.disabled = true;
        })
        .unwrap();

        let heading = Entity::<Text>::from_stable_id(slots.heading.unwrap());
        assert_eq!(
            cx.read(heading, |text| text.value.clone()).unwrap(),
            "October 2026"
        );
        let first = Entity::<Button>::from_stable_id(slots.days[3]);
        assert_eq!(
            cx.read(first, |button| (button.label.clone(), button.disabled))
                .unwrap(),
            ("1".into(), true)
        );
        let next = Entity::<IconButton>::from_stable_id(slots.next.unwrap());
        assert!(cx.read(next, |button| button.disabled).unwrap());
    }

    #[test]
    fn a_day_has_room_for_two_digits() {
        let mut cx = AppContext::new();
        let picker = cx
            .create_component(document(), DatePicker::new(date(2026, 9, 1)))
            .unwrap();
        DatePicker::assemble(&mut cx, picker).unwrap();
        let days = cx
            .read(picker, |picker| picker.slots().days.clone())
            .unwrap();
        cx.layout_document(document(), LayoutViewport::new(400.0, 400.0))
            .unwrap();
        let whole = cx.world().layout_box(days[10]).unwrap();
        let content = cx
            .world()
            .content_part_box(days[10], LayoutPartKind::ComponentContent)
            .unwrap();
        assert!(
            content.width >= whole.width - 2.0,
            "all but the edge: {content:?} in {whole:?}"
        );
    }

    #[test]
    fn paging_moves_the_visible_month_without_touching_the_selection() {
        let mut cx = AppContext::new();
        let picker = cx
            .create_component(document(), DatePicker::selected(date(2026, 9, 9)))
            .unwrap();
        DatePicker::assemble(&mut cx, picker).unwrap();
        let previous = cx
            .read(picker, |picker| picker.slots().previous)
            .unwrap()
            .unwrap();

        let moved = StdArc::new(Mutex::new(Vec::new()));
        let out = StdArc::clone(&moved);
        cx.on(picker, move |_picker, event: &DateCursorMoved, _| {
            out.lock().unwrap().push((event.year, event.month))
        })
        .unwrap();

        cx.activate_node(previous).unwrap();
        assert_eq!(&*moved.lock().unwrap(), &[(2026, 8)]);
        assert_eq!(
            cx.read(picker, |picker| picker.value).unwrap(),
            Some(date(2026, 9, 9)),
            "paging is not selecting"
        );
    }
}
