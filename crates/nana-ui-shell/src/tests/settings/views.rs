use crate::view::*;
use crate::view::{expansion_body, settings_group, settings_row};
use crate::{
    AboutMetadata, AboutSection, AppearanceSection, AppearanceSettings, CollapsibleHeaderChrome,
    DisclosurePlacement, SettingsCollapsibleCard, SettingsModel, SettingsPage, SettingsSidebar,
    SettingsState, SettingsTab,
};
use nana_ui_runtime::view::*;
use nana_ui_runtime::view::{
    IntoView, button, column, each, footer_bar, group_row, group_row_on_line, signal, switch, text,
    text_input, when, widget,
};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, LayoutViewport, LengthSpec, SemanticColorRole, StableNodeId,
    Stack, Text, ThemeAppearance,
};

fn setup() -> (AppContext, DocumentId, StableNodeId) {
    let mut cx = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    (cx, document, parent.stable_id())
}

fn node<C: nana_ui_runtime::ComponentView>(
    cx: &AppContext,
    root: StableNodeId,
    path: &str,
) -> Entity<C> {
    let id = cx
        .resolve_assembly_path(root, path)
        .unwrap_or_else(|| panic!("no node at {path}"));
    Entity::from_stable_id(id)
}

fn children(cx: &AppContext, id: StableNodeId) -> Vec<StableNodeId> {
    cx.world().node(id).unwrap().children.to_vec()
}

/// Kind, text and children of `id`, recursively: what two ways of building
/// the same tree must agree on.
fn shape(cx: &AppContext, id: StableNodeId) -> String {
    let node = cx.world().node(id).unwrap();
    let children: Vec<_> = node.children.iter().map(|&c| shape(cx, c)).collect();
    format!(
        "{:?}{:?}[{}]",
        node.kind,
        cx.world().text(id).unwrap_or(""),
        children.join(",")
    )
}

#[test]
fn settings_composites_assemble_in_a_view_as_by_hand() {
    let (mut cx, document, _) = setup();
    let model = SettingsModel::new("appearance", [SettingsTab::new("appearance", "外观")]).unwrap();
    let state = SettingsState::new(&model);
    let metadata = AboutMetadata::new("产品", "1.0.0");

    let appearance = cx
        .create_component(
            document,
            AppearanceSection::new(ThemeAppearance::Dark, AppearanceSettings::default()),
        )
        .unwrap();
    AppearanceSection::assemble(&mut cx, appearance).unwrap();
    let about = cx
        .create_component(document, AboutSection::new(metadata.clone()))
        .unwrap();
    AboutSection::assemble(&mut cx, about).unwrap();
    let sidebar = cx
        .create_component(document, SettingsSidebar::new(model.clone(), state.clone()))
        .unwrap();
    SettingsSidebar::assemble(&mut cx, sidebar).unwrap();
    let card = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let summary = ui.detached(Text::new("摘要"));
        let details = ui.detached(Text::new("详情"));
        ui.child(
            "card",
            SettingsCollapsibleCard::new(true)
                .summary(summary.stable_id())
                .details(details.stable_id()),
        )
    })
    .unwrap();
    SettingsCollapsibleCard::assemble(&mut cx, card).unwrap();
    let page = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let content = ui.detached(Text::new("页面"));
        ui.child(
            "page",
            SettingsPage::new(model.clone(), state.clone()).content(content.stable_id()),
        )
    })
    .unwrap();
    SettingsPage::assemble(&mut cx, page).unwrap();

    let views = cx
        .mount_view_root(document, || {
            (
                widget(AppearanceSection::new(
                    ThemeAppearance::Dark,
                    AppearanceSettings::default(),
                )),
                widget(AboutSection::new(metadata.clone())),
                widget(SettingsSidebar::new(model.clone(), state.clone())),
                widget(SettingsCollapsibleCard::new(true))
                    .summary(text("摘要"))
                    .details(text("详情")),
                widget(SettingsPage::new(model.clone(), state.clone())).content(text("页面")),
            )
        })
        .unwrap();
    for (view, hand) in views.roots().iter().zip([
        appearance.stable_id(),
        about.stable_id(),
        sidebar.stable_id(),
        card.stable_id(),
        page.stable_id(),
    ]) {
        assert_eq!(shape(&cx, *view), shape(&cx, hand));
        assert!(!children(&cx, *view).is_empty(), "{}", shape(&cx, *view));
    }
}

/// A settings group puts an inset divider between rows, and a hidden row
/// takes its divider with it, the first row too; keycaps and a chord name
/// their roles.
#[test]
fn a_settings_group_divides_its_rows_and_hides_a_hidden_rows_divider() {
    let (mut cx, _, parent) = setup();
    let shown = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let first = signal(true);
            let second = signal(true);
            shown.set(Some((first, second)));
            settings_group(
                Some("Group".into()),
                vec![
                    group_row(text("first")).visible(first),
                    group_row(text("second")).visible(second),
                    group_row(chord("Ctrl+B")),
                ],
            )
        })
        .unwrap();
    let (first, second) = shown.get().unwrap();
    let root = view.roots()[0];
    let [title, card] = children(&cx, root)[..] else {
        panic!("title and card");
    };
    assert_eq!(children(&cx, title).len(), 1);
    let painter = cx.world().node_style(card).unwrap().painter.clone();
    assert!(painter.is_some(), "the card is a raised surface");
    let [group] = children(&cx, card)[..] else {
        panic!("one group in the card");
    };
    let members = children(&cx, group);
    assert_eq!(members.len(), 5, "three rows with a divider between each");
    let hidden = |cx: &AppContext, id| cx.world().node_style(id).unwrap().layout.hidden;
    let dividers = |cx: &AppContext| [hidden(cx, members[1]), hidden(cx, members[3])];
    assert_eq!(dividers(&cx), [false, false]);

    second.set(false);
    cx.flush_reactive().unwrap();
    assert!(hidden(&cx, members[2]));
    assert_eq!(dividers(&cx), [true, false], "one divider between two rows");

    first.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(dividers(&cx), [true, true], "no divider above the only row");

    second.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        dividers(&cx),
        [true, false],
        "none above the first shown row"
    );

    let chord = children(&cx, members[4])[0];
    assert_eq!(children(&cx, chord).len(), 3, "two keys and the joiner");
}

/// A settings group marks its first and last shown row, whichever rows are
/// shown, reading through a keyed list and a conditional block to their
/// rows; other content takes a place without being marked.
#[test]
fn a_settings_group_marks_its_shown_edges() {
    let (mut cx, document, parent) = setup();
    let state = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let lead = signal(true);
        let items = signal(vec![1u32, 2]);
        let tail = signal(true);
        state.set(Some((lead, items, tail)));
        widget(crate::SettingsGroup::new()).children((
            // Its label moves with its visibility, so the row is written
            // (and out of reach) when the group looks.
            settings_row(move || std::sync::Arc::<str>::from(if lead.get() { "lead" } else { "" }))
                .visible(lead),
            each(
                items,
                |item| *item,
                |item| settings_row(format!("item {item}")),
            ),
            text("note"),
            when(tail, || settings_row("tail")),
        ))
    })
    .unwrap();
    let (lead, items, tail) = state.get().unwrap();
    // Shown rows in document order: label, first, last.
    let edges = |cx: &AppContext| -> Vec<(String, bool, bool)> {
        cx.world()
            .document_order(document)
            .into_iter()
            .filter(|id| cx.world().node_style(*id).is_some_and(|s| !s.layout.hidden))
            .filter_map(|id| {
                cx.read(Entity::<crate::SettingsRow>::from_stable_id(id), |row| {
                    (row.label.to_string(), row.first_in_group, row.last_in_group)
                })
                .ok()
            })
            .collect()
    };
    let row = |label: &str, first, last| (label.to_owned(), first, last);
    assert_eq!(
        edges(&cx),
        [
            row("lead", true, false),
            row("item 1", false, false),
            row("item 2", false, false),
            row("tail", false, true),
        ]
    );

    lead.set(false);
    tail.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(
        edges(&cx),
        [row("item 1", true, false), row("item 2", false, false)],
        "the note after the list is the last shown member"
    );

    items.set(vec![2]);
    tail.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        edges(&cx),
        [row("item 2", true, false), row("tail", false, true)]
    );

    lead.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        edges(&cx),
        [
            row("lead", true, false),
            row("item 2", false, false),
            row("tail", false, true),
        ]
    );
}

/// What node `id` shows.
fn shown(cx: &AppContext, id: StableNodeId) -> String {
    cx.world().text(id).unwrap_or_default().to_owned()
}

/// A row the flush shows is out of date in the views until the flush has
/// installed it; the group marks it after that, not before, so the flush
/// does not project the row back hidden.
#[test]
fn a_settings_group_marks_a_row_its_flush_shows() {
    let mut cx = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let group = cx
        .create_component(document, crate::SettingsGroup::new())
        .unwrap()
        .stable_id();
    let state = std::cell::Cell::new(None);
    cx.mount_view(group, || {
        let remote = signal(false);
        state.set(Some(remote));
        (settings_row("a"), settings_row("b").visible(remote))
    })
    .unwrap();
    let remote = state.get().unwrap();
    // Hidden, first, last, for each row.
    let rows = |cx: &AppContext| -> Vec<(bool, bool, bool)> {
        children(cx, group)
            .into_iter()
            .map(|id| {
                let row = Entity::<crate::SettingsRow>::from_stable_id(id);
                let view = cx
                    .read(row, |row| (row.first_in_group, row.last_in_group))
                    .unwrap();
                let hidden = cx.world().node_style(id).unwrap().layout.hidden;
                (hidden, view.0, view.1)
            })
            .collect()
    };
    assert_eq!(rows(&cx), [(false, true, true), (true, false, false)]);
    remote.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(rows(&cx), [(false, true, false), (false, false, true)]);
    remote.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(rows(&cx), [(false, true, true), (true, false, true)]);
}

fn fixed(width: Option<f32>, height: f32) -> Stack {
    Stack::column(0.0).with_layout(|l| {
        l.width = Some(width.map_or(LengthSpec::Fill, LengthSpec::Px));
        l.height = Some(LengthSpec::Px(height));
        l.flex_shrink = Some(0.0);
    })
}

/// A group's hairlines and its rows' content share one content line under a
/// theme whose spacing differs from the default metrics, whether the theme is
/// installed before the group mounts or switched in after.
#[test]
fn a_groups_hairlines_follow_its_rows_under_a_custom_spacing_theme() {
    fn group() -> impl IntoView {
        settings_group(
            None,
            vec![
                group_row_on_line(widget(fixed(None, 20.0))),
                group_row_on_line(widget(fixed(None, 20.0))),
            ],
        )
    }
    // (row content x, hairline x, hairline right), from the card's edges.
    fn offsets(cx: &mut AppContext, document: DocumentId, root: StableNodeId) -> [f32; 3] {
        let work = cx.take_system_work();
        cx.resolve_styles(&work.style).unwrap();
        cx.layout_document(document, LayoutViewport::new(400.0, 600.0))
            .unwrap();
        let rect = |id| cx.world().layout_box(id).unwrap();
        let card = *children(cx, root).last().unwrap();
        let members = children(cx, children(cx, card)[0]);
        let leaf = children(cx, children(cx, members[0])[0])[0];
        let (card, divider) = (rect(card), rect(members[1]));
        [
            rect(leaf).x - card.x,
            divider.x - card.x,
            card.x + card.width - (divider.x + divider.width),
        ]
    }
    let mut definition = nana_ui_core::ThemeDefinition::NANA_DARK.clone();
    definition.tokens.spacing.xxxl = 28.0;

    let (mut cx, document, parent) = setup();
    let root = cx.mount_view(parent, group).unwrap().roots()[0];
    assert_eq!(offsets(&mut cx, document, root), [16.0; 3]);
    cx.set_theme_definition(&definition).unwrap();
    assert_eq!(
        offsets(&mut cx, document, root),
        [28.0; 3],
        "switched in after mounting"
    );

    let (mut cold, document, parent) = setup();
    cold.set_theme_definition(&definition).unwrap();
    let root = cold.mount_view(parent, group).unwrap().roots()[0];
    assert_eq!(
        offsets(&mut cold, document, root),
        [28.0; 3],
        "installed before mounting"
    );
}

/// An inset group: the title on the rows' text line and a role's step above
/// the block, the group's own actions as close under it, and the rows on
/// the block's inset without a second one.
#[test]
fn an_inset_settings_group_attaches_its_title_and_footer() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            settings_group(
                Some("甲".into()),
                vec![
                    group_row(widget(fixed(None, 30.0))),
                    group_row(widget(fixed(None, 30.0))),
                ],
            )
            .inset()
            .footer(widget(fixed(Some(60.0), 20.0)))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 400.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let [title, block, footer] = children(&cx, root)[..] else {
        panic!("title, block and footer");
    };
    let text = children(&cx, title)[0];
    let attach = nana_ui_core::space::role(nana_ui_core::SpacingRole::Attach);
    let (title_box, text, block_box, footer) = (rect(title), rect(text), rect(block), rect(footer));
    assert!((text.x - (block_box.x + nana_ui_core::space::XL)).abs() < 0.5);
    assert!((block_box.y - (title_box.y + title_box.height) - attach).abs() < 0.5);
    assert!((footer.y - (block_box.y + block_box.height) - attach).abs() < 0.5);
    let group = children(&cx, block)[0];
    let first = children(&cx, group)[0];
    assert!((rect(first).x - (block_box.x + nana_ui_core::space::XL)).abs() < 0.5);
}

#[test]
fn settings_group_divided_false_omits_dividers_and_pads_card() {
    let (mut cx_div, doc_div, parent_div) = setup();
    let v_div = cx_div
        .mount_view(parent_div, || {
            settings_group(
                None,
                vec![
                    group_row(widget(fixed(None, 28.0))),
                    group_row(widget(fixed(None, 28.0))),
                ],
            )
        })
        .unwrap();
    let root_div = v_div.roots()[0];
    cx_div
        .layout_document(doc_div, LayoutViewport::new(320.0, 200.0))
        .unwrap();
    let card_div = children(&cx_div, root_div)[0];
    let group_div = children(&cx_div, card_div)[0];
    assert_eq!(children(&cx_div, group_div).len(), 3);

    let (mut cx_plain, doc_plain, parent_plain) = setup();
    let v_plain = cx_plain
        .mount_view(parent_plain, || {
            settings_group(
                None,
                vec![
                    group_row(widget(fixed(None, 28.0))),
                    group_row(widget(fixed(None, 28.0))),
                ],
            )
            .divided(false)
        })
        .unwrap();
    let root_plain = v_plain.roots()[0];
    cx_plain
        .layout_document(doc_plain, LayoutViewport::new(320.0, 200.0))
        .unwrap();
    let card_plain = children(&cx_plain, root_plain)[0];
    let group_plain = children(&cx_plain, card_plain)[0];
    assert_eq!(children(&cx_plain, group_plain).len(), 2);
    let card_box = cx_plain.world().layout_box(card_plain).unwrap();
    assert!((card_box.height - (28.0 * 2.0 + 2.0 * nana_ui_core::space::XS)).abs() < 0.5);
}

/// A footer bar: a hairline over its buttons, which stand a button's gap
/// apart; an expansion body stands its content on the lead it is given.
#[test]
fn a_footer_bar_and_an_expansion_body_keep_their_lines() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            column().children((
                widget(footer_bar()).children((
                    widget(fixed(Some(40.0), 20.0)),
                    widget(fixed(Some(40.0), 20.0)),
                )),
                expansion_body(24.0, widget(fixed(None, 20.0))),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 400.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let [bar, body] = children(&cx, root)[..] else {
        panic!("a bar and a body");
    };
    let [one, two] = children(&cx, bar)[..] else {
        panic!("two buttons");
    };
    let (bar_box, one, two) = (rect(bar), rect(one), rect(two));
    let style = cx.world().node_style(bar).unwrap();
    assert_eq!(
        style.layout.border_sides.top_width,
        Some(nana_ui_core::HAIRLINE)
    );
    assert_eq!(
        style.border_role(),
        Some(nana_ui_core::SemanticColorRole::BorderSoft)
    );
    assert!((one.y - (bar_box.y + nana_ui_core::space::XL + nana_ui_core::HAIRLINE)).abs() < 0.5);
    let buttons = nana_ui_core::space::role(nana_ui_core::SpacingRole::Buttons);
    assert!((two.x - (one.x + one.width) - buttons).abs() < 0.5);
    let group = children(&cx, body)[0];
    let content = children(&cx, group)[0];
    assert!((rect(content).x - (rect(root).x + 24.0)).abs() < 0.5);
}

/// A divided row under other content (a value, a list, a notice) rules its
/// top edge as well, so the line between settings rows and other content
/// shows whichever side the rows are on; hiding that content takes the line
/// away again.
#[test]
fn a_settings_group_rules_a_row_under_other_content() {
    let (mut cx, document, parent) = setup();
    let state = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let value = signal(true);
        state.set(Some(value));
        widget(crate::SettingsGroup::new()).children((
            settings_row("a").divided(true),
            text("value").visible(value),
            settings_row("b").divided(true),
            settings_row("c").divided(true),
        ))
    })
    .unwrap();
    let value = state.get().unwrap();
    let rules = |cx: &AppContext| -> Vec<(String, bool, Option<f32>, Option<f32>)> {
        cx.world()
            .document_order(document)
            .into_iter()
            .filter_map(|id| {
                let row = cx
                    .read(Entity::<crate::SettingsRow>::from_stable_id(id), |row| {
                        (row.label.to_string(), row.rule_above)
                    })
                    .ok()?;
                let layout = &cx.world().node_style(id)?.layout;
                Some((
                    row.0,
                    row.1,
                    layout.border_sides.top_width,
                    layout.border_sides.bottom_width,
                ))
            })
            .collect()
    };
    let line = Some(nana_ui_core::HAIRLINE);
    assert_eq!(
        rules(&cx),
        [
            ("a".to_owned(), false, None, line),
            ("b".to_owned(), true, line, line),
            ("c".to_owned(), false, None, None),
        ]
    );

    value.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(
        rules(&cx),
        [
            ("a".to_owned(), false, None, line),
            ("b".to_owned(), false, None, line),
            ("c".to_owned(), false, None, None),
        ],
        "with the value hidden, b is just the next row"
    );
}

/// A row's error stands on its notice line, under the row: a Danger notice
/// the row reads as invalid, with the hint staying where it is; once it
/// clears the line hides and the row reads as before.
#[test]
fn a_settings_rows_error_shows_on_its_notice_line() {
    let (mut cx, _document, parent) = setup();
    let state = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let error = signal(None::<std::sync::Arc<str>>);
        state.set(Some(error));
        settings_row("port")
            .hint("The editor listens here")
            .error(move || error.get())
    })
    .unwrap();
    let error = state.get().unwrap();
    let row = cx.world().node(parent).unwrap().children[0];
    let row = Entity::<crate::SettingsRow>::from_stable_id(row);
    let hidden =
        |cx: &AppContext, id: StableNodeId| cx.world().node_style(id).unwrap().layout.hidden;
    let hint = cx.read(row, |row| row.hint_slot.unwrap()).unwrap();
    let slot = nana_ui_runtime::__framework::cx_assembled_slot::<
        crate::settings::SettingsRowAssembled,
    >(&cx, row.stable_id())
    .and_then(|s| s.notice_slot);
    assert_eq!(slot, None, "no error, no notice line");
    assert!(!hidden(&cx, hint));

    error.set(Some("Another app uses this port".into()));
    cx.flush_reactive().unwrap();
    let assembled = nana_ui_runtime::__framework::cx_assembled_slot::<
        crate::settings::SettingsRowAssembled,
    >(&cx, row.stable_id())
    .copied()
    .unwrap();
    let (slot, text, main) = (
        assembled.notice_slot.expect("a notice line"),
        assembled.notice_text_slot.unwrap(),
        assembled.main_slot.unwrap(),
    );
    assert_eq!(
        cx.world().node(slot).unwrap().parent,
        Some(row.stable_id()),
        "under the row, not in its copy"
    );
    assert_eq!(
        cx.world().node(row.stable_id()).unwrap().children,
        [main, slot]
    );
    assert_eq!(cx.world().text(text), Some("Another app uses this port"));
    assert_eq!(
        cx.world().node_style(text).unwrap().foreground_role(),
        Some(nana_ui_core::SemanticColorRole::Danger)
    );
    assert!(!hidden(&cx, hint), "the hint stays");
    assert!(!hidden(&cx, slot));
    let spoken = cx.world().accessibility(row.stable_id()).unwrap();
    assert!(spoken.invalid);
    assert_eq!(spoken.value.as_deref(), Some("Another app uses this port"));

    error.set(None);
    cx.flush_reactive().unwrap();
    assert_eq!(
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::settings::SettingsRowAssembled>(
            &cx,
            row.stable_id()
        )
        .and_then(|s| s.notice_slot),
        Some(slot),
        "kept"
    );
    assert!(hidden(&cx, slot));
    assert!(!hidden(&cx, hint));
    let spoken = cx.world().accessibility(row.stable_id()).unwrap();
    assert!(!spoken.invalid);
    assert_eq!(spoken.value.as_deref(), Some("The editor listens here"));
}

/// A reason that appears on a row takes the focus to the row's field, from
/// the button that submitted it: the user lands where the fix goes. A row
/// built with its error, or a document without focus, keeps the focus put.
#[test]
fn a_settings_rows_new_error_takes_the_focus_to_its_field() {
    let (mut cx, document, parent) = setup();
    let state = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let error = signal(None::<std::sync::Arc<str>>);
        state.set(Some(error));
        (
            settings_row("password")
                .error(move || error.get())
                .control(text_input()),
            button("Create"),
            settings_row("already")
                .error(Some(std::sync::Arc::from("Wrong")))
                .control(text_input()),
        )
    })
    .unwrap();
    let error = state.get().unwrap();
    let children = cx.world().node(parent).unwrap().children;
    let (row, submit, already) = (children[0], children[1], children[2]);
    let field = |cx: &AppContext, row: StableNodeId| {
        cx.read(Entity::<crate::SettingsRow>::from_stable_id(row), |row| {
            row.control
        })
        .unwrap()
        .unwrap()
    };
    assert_ne!(
        cx.world().focused(document),
        Some(field(&cx, already)),
        "a row built with its error takes no focus"
    );

    error.set(Some("Type a password".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(cx.world().focused(document), None, "nothing had the focus");
    error.set(None);
    cx.flush_reactive().unwrap();

    cx.focus_node(document, submit).unwrap();
    error.set(Some("Type a password".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(cx.world().focused(document), Some(field(&cx, row)));

    cx.focus_node(document, submit).unwrap();
    error.set(Some("Still empty".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(
        cx.world().focused(document),
        Some(submit),
        "a reason that only changes words stays where it is"
    );
}

#[test]
fn settings_collapsible_card_reactive_chrome_placement_highlight_and_a11y() {
    use std::sync::Arc;

    let (mut cx, document, parent) = setup();
    let expanded = signal(false);
    let highlighted = signal(false);
    let placement = signal(DisclosurePlacement::Leading);
    let name = signal(Some(Arc::<str>::from("Display options")));

    cx.mount_view(parent, move || {
        widget(SettingsCollapsibleCard::new(false))
            .expanded(expanded)
            .header_chrome(CollapsibleHeaderChrome::Band)
            .disclosure_placement(placement)
            .highlighted(highlighted)
            .accessible_name(name)
            .summary(text("Display options"))
            .accessory(button("Add"))
            .details(settings_row("Grid opacity").control(switch("").checked(true)))
    })
    .unwrap();
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();

    let card_id = children(&cx, parent)[0];
    let card = Entity::<SettingsCollapsibleCard>::from_stable_id(card_id);
    let (header, disclosure, body) = cx
        .read(card, |c| {
            (c.header.unwrap(), c.disclosure.unwrap(), c.body.unwrap())
        })
        .unwrap();
    assert_eq!(children(&cx, header)[0], disclosure);
    assert!(cx.world().node_style(body).unwrap().layout.hidden);
    assert_eq!(
        cx.world().accessibility(card_id).unwrap().label.as_deref(),
        Some("Display options")
    );
    assert_eq!(
        cx.world().accessibility(card_id).unwrap().expanded,
        Some(false)
    );

    let before = cx.world().canonical_layout_box(card_id).unwrap();
    highlighted.set(true);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();
    assert_eq!(
        cx.world().node_style(card_id).unwrap().border_role(),
        Some(SemanticColorRole::Accent)
    );
    assert_eq!(cx.world().canonical_layout_box(card_id).unwrap(), before);

    expanded.set(true);
    placement.set(DisclosurePlacement::Trailing);
    name.set(Some(Arc::<str>::from("Display options active")));
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();
    assert_eq!(children(&cx, header).last().copied(), Some(disclosure));
    assert!(!cx.world().node_style(body).unwrap().layout.hidden);
    assert_eq!(
        cx.world().accessibility(card_id).unwrap().label.as_deref(),
        Some("Display options active")
    );
    assert_eq!(
        cx.world().accessibility(card_id).unwrap().expanded,
        Some(true)
    );

    // Keyboard Space activation on focused card toggles expanded.
    cx.focus_node(document, card_id).unwrap();
    assert!(SettingsCollapsibleCard::activate(&mut cx, card).unwrap());
    assert_eq!(
        cx.world().accessibility(card_id).unwrap().expanded,
        Some(false)
    );
}
