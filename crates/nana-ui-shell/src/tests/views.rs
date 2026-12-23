#[cfg(feature = "components")]
use crate::view::settings_row;
use crate::view::*;
use crate::{
    AppShell, DesktopShell, PaneChrome, PaneChromeAction, PaneChromeActionKind, PaneSection,
    RegionId, SettingsModel, SettingsPage, SettingsState, SettingsTab, SidebarSection, SplitAxis,
    SplitPane, SplitPaneModel, Workspace, WorkspaceModel, WorkspaceMutation,
};
use nana_ui_core::CivilDate;
use nana_ui_runtime::icons::Icons;
use nana_ui_runtime::view::*;
use nana_ui_runtime::view::{
    IntoView, button, column, entity_ref, row, signal, text, when, widget, with_refs,
};
#[cfg(feature = "components")]
use nana_ui_runtime::view::{
    action_menu, action_menu_item, dynamic, each, list_item, segmented, segmented_option,
};
use nana_ui_runtime::{
    AppContext, Button, ConfirmDialog, DocumentId, Entity, LayoutViewport, LengthSpec, RadiusTier,
    StableNodeId, Stack, Text,
};
use nana_ui_widgets::DatePicker;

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

fn shell_view() -> impl IntoView {
    widget(crate::DesktopShell::new().title("T"))
        .title_leading(text("L"))
        .title_trailing(row().gap(6.0).children((text("A"), text("B"))))
        .navigation(text("nav"))
        .primary(text("page"))
}

#[test]
fn slots_build_the_shell_the_builder_and_its_assembler_build() {
    let (mut cx, document, _) = setup();
    let built = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let leading = ui.detached(Text::new("L"));
        let trailing = ui.detached(Stack::row(6.0));
        ui.nest(trailing, |ui| {
            ui.child("a", Text::new("A"));
            ui.child("b", Text::new("B"));
        });
        let navigation = ui.detached(Text::new("nav"));
        let primary = ui.detached(Text::new("page"));
        ui.child(
            "shell",
            crate::DesktopShell::new()
                .title("T")
                .title_leading(leading.stable_id())
                .title_trailing(trailing.stable_id())
                .navigation(navigation.stable_id())
                .primary(primary.stable_id()),
        )
    })
    .unwrap();
    DesktopShell::assemble(&mut cx, built).unwrap();

    let view = cx.mount_view_root(document, shell_view).unwrap();
    assert_eq!(shape(&cx, view.roots()[0]), shape(&cx, built.stable_id()));
    assert!(shape(&cx, built.stable_id()).contains("\"nav\""));
}

#[test]
fn a_binding_that_changes_the_shell_assembles_it_again() {
    let model = |size: f32| {
        let mut model = WorkspaceModel::new();
        model.update(
            WorkspaceMutation::SetRegionSize(RegionId::Resources, size),
            std::time::Duration::ZERO,
        );
        model
    };
    let (mut cx, document, _) = setup();
    let size = std::cell::Cell::new(None);
    let view = cx
        .mount_view_root(document, || {
            let width = signal(240.0f32);
            size.set(Some(width));
            widget(crate::DesktopShell::new())
                .bind(move |shell| shell.model = model(width.get()))
                .navigation(text("nav"))
        })
        .unwrap();
    let shell = Entity::<crate::DesktopShell>::from_stable_id(view.roots()[0]);
    let workspace_model = |cx: &AppContext| {
        let workspace = cx.read(shell, |shell| shell.workspace).unwrap().unwrap();
        cx.read(Entity::<crate::Workspace>::from_stable_id(workspace), |w| {
            w.model.clone()
        })
        .unwrap()
    };
    assert_eq!(workspace_model(&cx), model(240.0));

    size.get().unwrap().set(320.0);
    cx.flush_reactive().unwrap();
    assert_ne!(model(240.0), model(320.0));
    assert_eq!(workspace_model(&cx), model(320.0));
}

#[test]
fn a_child_slot_comes_before_the_children_and_names_itself_to_its_parent() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            widget(crate::SidebarFrame::new())
                .child_slot(text("footer"), crate::SidebarFrame::footer)
                .children(text("body"))
        })
        .unwrap();
    let frame = view.roots()[0];
    let kids = children(&cx, frame);
    assert_eq!(kids.len(), 2);
    assert_eq!(cx.world().text(kids[0]), Some("footer"));
    assert_eq!(cx.world().text(kids[1]), Some("body"));
    let footer = cx
        .read(Entity::<crate::SidebarFrame>::from_stable_id(frame), |f| {
            f.footer
        })
        .unwrap();
    assert_eq!(footer, Some(kids[0]));
    assert_eq!(children(&cx, parent), vec![frame]);
}

#[test]
fn a_slot_must_have_one_root() {
    let (mut cx, document, _) = setup();
    let before = cx.world().len();
    let error = cx
        .mount_view_root(document, || {
            widget(crate::DesktopShell::new()).primary((text("a"), text("b")))
        })
        .err();
    assert_eq!(error, Some(nana_ui_runtime::FrameworkError::InvalidInput));
    assert_eq!(cx.world().len(), before);
}

#[test]
fn a_composite_in_a_slot_assembles_before_the_composite_that_takes_it() {
    let (mut cx, document, _) = setup();
    let model = SettingsModel::new("appearance", [SettingsTab::new("appearance", "外观")]).unwrap();
    let state = SettingsState::new(&model);
    let (_, page) = cx
        .mount_view_root(document, || {
            let page = entity_ref::<SettingsPage>();
            let shell = widget(crate::DesktopShell::new())
                .navigation(text("导航"))
                .primary(
                    widget(SettingsPage::new(model, state))
                        .entity_ref(page)
                        .content(text("页面")),
                );
            with_refs(shell, page)
        })
        .unwrap();
    // The shell rounds the content of its primary region. Were the page
    // assembled after the shell, its projection would take that back.
    assert_eq!(
        cx.world()
            .node_style(page.stable_id())
            .and_then(|style| style.radius_tier()),
        Some(RadiusTier::Lg)
    );
}

#[test]
fn unmounting_a_shell_view_removes_its_slots_and_chrome() {
    let (mut cx, document, _) = setup();
    let before = cx.world().len();
    let view = cx.mount_view_root(document, shell_view).unwrap();
    assert!(cx.world().len() > before + 5);
    view.unmount(&mut cx).unwrap();
    assert_eq!(cx.world().len(), before);
}

/// A section built by hand with all its chrome, rows in its body.
fn hand_built_section(cx: &mut AppContext, document: DocumentId) -> StableNodeId {
    let mut spec = SidebarSection::new("资源").count(2).collapsible(true);
    let disclosure = cx
        .create_detached_component(document, spec.disclosure_mark())
        .unwrap();
    let title = cx
        .create_detached_component(document, spec.title_label())
        .unwrap();
    let count = cx
        .create_detached_component(document, spec.count_label())
        .unwrap();
    let header = cx
        .create_detached_component(document, spec.header_item())
        .unwrap();
    cx.append_child(header, disclosure).unwrap();
    cx.append_child(header, title).unwrap();
    cx.append_child(header, count).unwrap();
    let body = cx
        .create_detached_component(document, SidebarSection::body_port())
        .unwrap();
    for row in ["行一", "行二"] {
        let row = cx
            .create_detached_component(document, Text::new(row))
            .unwrap();
        cx.append_child(body, row).unwrap();
    }
    spec = spec
        .disclosure(disclosure.stable_id())
        .title_slot(title.stable_id())
        .count_slot(count.stable_id())
        .header(header.stable_id())
        .body(body.stable_id());
    let section = cx.create_component(document, spec).unwrap();
    cx.append_child(section, header).unwrap();
    cx.append_child(section, body).unwrap();
    section.stable_id()
}

#[test]
fn a_view_section_builds_the_chrome_a_hand_built_one_has() {
    let (mut cx, document, _) = setup();
    let built = hand_built_section(&mut cx, document);
    let view = cx
        .mount_view_root(document, || {
            widget(
                crate::SidebarSection::new("资源")
                    .count(2)
                    .collapsible(true),
            )
            .children((text("行一"), text("行二")))
        })
        .unwrap();
    assert_eq!(shape(&cx, view.roots()[0]), shape(&cx, built));
}

#[test]
fn a_section_keeps_its_chrome_and_takes_rows_that_come_later() {
    let (mut cx, document, _) = setup();
    let state = std::cell::Cell::new(None);
    let view = cx
        .mount_view_root(document, || {
            let count = signal(1usize);
            let rows = signal(vec![1u32]);
            state.set(Some((count, rows)));
            widget(crate::SidebarSection::new("资源").count(1))
                .bind(move |section| section.count = Some(count.get()))
                .tools(text("工具"))
                .children(rows.each(|r| *r, |r| text(format!("行 {r}"))))
        })
        .unwrap();
    let section = Entity::<crate::SidebarSection>::from_stable_id(view.roots()[0]);
    let (header, body) = cx
        .read(section, |s| (s.header.unwrap(), s.body.unwrap()))
        .unwrap();
    assert_eq!(children(&cx, section.stable_id()), vec![header, body]);
    let header_texts: Vec<_> = children(&cx, header)
        .into_iter()
        .map(|id| cx.world().text(id).unwrap_or("").to_owned())
        .collect();
    assert_eq!(header_texts, ["资源", "1", "工具"]);
    let nodes = cx.world().len();

    let (count, rows) = state.get().unwrap();
    let first = children(&cx, body);
    assert_eq!(first.len(), 1, "the section body holds the row directly");
    assert_eq!(cx.world().text(first[0]), Some("行 1"));

    count.set(2);
    rows.update(|list| list.push(2));
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, section.stable_id()), vec![header, body]);
    let count_label = children(&cx, header)[1];
    assert_eq!(cx.world().text(count_label), Some("2"));
    let after = children(&cx, body);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0], first[0], "the first row kept its node");
    assert_eq!(
        cx.world().text(after[1]),
        Some("行 2"),
        "the new row is the one that was pushed"
    );
    assert_eq!(cx.world().len(), nodes + 1, "one new row, no new chrome");
}

#[test]
fn a_frame_takes_its_top_body_and_footer_in_order() {
    let (mut cx, document, _) = setup();
    let view = cx
        .mount_view_root(document, || {
            widget(crate::SidebarFrame::new())
                .top(text("顶部"))
                .body(text("内容"))
                .footer(text("底部"))
        })
        .unwrap();
    let frame = Entity::<crate::SidebarFrame>::from_stable_id(view.roots()[0]);
    let (top, body, footer) = cx
        .read(frame, |f| {
            (f.top.unwrap(), f.body.unwrap(), f.footer.unwrap())
        })
        .unwrap();
    assert_eq!(children(&cx, frame.stable_id()), vec![top, body, footer]);
    assert!(
        cx.read(
            Entity::<nana_ui_runtime::ScrollView>::from_stable_id(body),
            |_| ()
        )
        .is_ok(),
        "the body is the frame's scrollport"
    );
    assert_eq!(cx.world().text(children(&cx, body)[0]), Some("内容"));
}

#[test]
fn app_shell_and_workspace_slots_build_what_their_assemblers_build() {
    let (mut cx, document, _) = setup();
    let shell = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let body = ui.detached(Text::new("正文"));
        let overlay = ui.detached(Stack::column(0.0));
        ui.child(
            "shell",
            AppShell::new()
                .body(body.stable_id())
                .overlay(overlay.stable_id()),
        )
    })
    .unwrap();
    AppShell::assemble(&mut cx, shell).unwrap();
    let workspace = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let primary = ui.detached(Text::new("主区"));
        let resources = ui.detached(Text::new("资源"));
        ui.child(
            "workspace",
            Workspace::new()
                .slot(RegionId::Primary, primary.stable_id())
                .slot(RegionId::Resources, resources.stable_id()),
        )
    })
    .unwrap();
    Workspace::assemble(&mut cx, workspace).unwrap();

    let views = cx
        .mount_view_root(document, || {
            (
                widget(AppShell::new())
                    .body(text("正文"))
                    .overlay(widget(Stack::column(0.0))),
                widget(Workspace::new())
                    .region(RegionId::Primary, text("主区"))
                    .region(RegionId::Resources, text("资源")),
            )
        })
        .unwrap();
    assert_eq!(shape(&cx, views.roots()[0]), shape(&cx, shell.stable_id()));
    assert_eq!(
        shape(&cx, views.roots()[1]),
        shape(&cx, workspace.stable_id())
    );
}

/// An AppShell's overlay region takes the pointer only while it holds
/// content, and follows it when a structural block placed as the region
/// swaps its branch, kept alive or not: closed, the body gets the pointer
/// back.
#[test]
fn an_app_shells_overlay_region_follows_the_branch_a_block_swaps_in() {
    let (mut cx, document, _) = setup();
    let open = std::cell::Cell::new(None);
    let (_view, shells) = cx
        .mount_view_root(document, || {
            let shown = signal(false);
            open.set(Some(shown));
            let shells = (entity_ref::<AppShell>(), entity_ref::<AppShell>());
            with_refs(
                (
                    widget(AppShell::new())
                        .entity_ref(shells.0)
                        .body(text("正文"))
                        .overlay(when(shown, || text("浮层"))),
                    widget(AppShell::new())
                        .entity_ref(shells.1)
                        .body(text("正文"))
                        .overlay(when(shown, || text("浮层")).keep_alive()),
                ),
                shells,
            )
        })
        .unwrap();
    let open = open.get().unwrap();
    let takes_pointer = |cx: &AppContext, shell: Entity<crate::AppShell>| {
        let region = cx.read(shell, |shell| shell.overlay).unwrap().unwrap();
        cx.world().interaction(region).unwrap().pointer_events
    };
    for shell in [shells.0, shells.1] {
        assert!(
            !takes_pointer(&cx, shell),
            "empty, it lets the pointer through"
        );
    }
    open.set(true);
    cx.flush_reactive().unwrap();
    for shell in [shells.0, shells.1] {
        assert!(takes_pointer(&cx, shell), "the branch is content");
    }
    open.set(false);
    cx.flush_reactive().unwrap();
    for shell in [shells.0, shells.1] {
        assert!(
            !takes_pointer(&cx, shell),
            "swapped out, the body gets it back"
        );
    }
}

/// A hidden child is not content: the region lets the pointer through
/// while its only child is hidden, and takes it when the child shows.
#[test]
fn a_hidden_child_is_not_content_of_an_app_shells_overlay_region() {
    let (mut cx, document, _) = setup();
    let shown = std::cell::Cell::new(None);
    let (_view, shell) = cx
        .mount_view_root(document, || {
            let visible = signal(false);
            shown.set(Some(visible));
            let shell = entity_ref::<AppShell>();
            with_refs(
                widget(AppShell::new())
                    .entity_ref(shell)
                    .body(text("正文"))
                    .overlay(column().children((text("浮层").visible(visible),))),
                shell,
            )
        })
        .unwrap();
    let shown = shown.get().unwrap();
    let region = cx.read(shell, |shell| shell.overlay).unwrap().unwrap();
    let takes_pointer = |cx: &AppContext| cx.world().interaction(region).unwrap().pointer_events;
    assert!(!takes_pointer(&cx));
    shown.set(true);
    cx.flush_reactive().unwrap();
    assert!(takes_pointer(&cx), "shown, it is content");
    shown.set(false);
    cx.flush_reactive().unwrap();
    assert!(!takes_pointer(&cx), "hidden again, it is not");
}

#[test]
fn panes_and_leaf_composites_assemble_in_a_view_as_by_hand() {
    let (mut cx, document, _) = setup();
    let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 100.0, 400.0);
    let date = CivilDate::new(2026, 9, 29).unwrap();

    let split = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let first = ui.detached(Text::new("左"));
        let second = ui.detached(Text::new("右"));
        ui.child(
            "split",
            SplitPane::from_model(&model, first.stable_id(), second.stable_id()),
        )
    })
    .unwrap();
    SplitPane::assemble(&mut cx, split).unwrap();
    let section = nana_ui_runtime::__framework::cx_build(&mut cx, document, |ui| {
        let header = ui.detached(Text::new("标题"));
        let body = ui.detached(Text::new("内容"));
        ui.child(
            "section",
            PaneSection::new()
                .header(header.stable_id())
                .body(body.stable_id()),
        )
    })
    .unwrap();
    PaneSection::assemble(&mut cx, section).unwrap();
    let dialog = cx
        .create_component(document, ConfirmDialog::new("删除？", "不能撤销"))
        .unwrap();
    cx.assemble_confirm_dialog(dialog).unwrap();
    let picker = cx
        .create_component(document, DatePicker::new(date))
        .unwrap();
    DatePicker::assemble(&mut cx, picker).unwrap();

    let views = cx
        .mount_view_root(document, || {
            (
                widget(SplitPane::new(&model))
                    .first(text("左"))
                    .second(text("右")),
                widget(PaneSection::new())
                    .header(text("标题"))
                    .body(text("内容")),
                widget(ConfirmDialog::new("删除？", "不能撤销")),
                widget(DatePicker::new(date)),
            )
        })
        .unwrap();
    let roots = views.roots();
    for (view, hand) in roots.iter().zip([
        split.stable_id(),
        section.stable_id(),
        dialog.stable_id(),
        picker.stable_id(),
    ]) {
        assert_eq!(shape(&cx, *view), shape(&cx, hand));
        assert!(!children(&cx, *view).is_empty(), "{}", shape(&cx, *view));
    }
}

#[test]
fn a_pane_chrome_lays_out_its_tabs_actions_and_body() {
    let (mut cx, document, _) = setup();
    let split_shown = signal(true);
    let (view, (chrome, tabs, split, close, body)) = cx
        .mount_view_root(document, || {
            let refs = (
                entity_ref::<PaneChrome>(),
                entity_ref::<Text>(),
                entity_ref::<Button>(),
                entity_ref::<Button>(),
                entity_ref::<Text>(),
            );
            let (chrome, tabs, split, close, body) = refs;
            let view = widget(PaneChrome::new())
                .entity_ref(chrome)
                .tabs(text("main.rs").entity_ref(tabs))
                .action(
                    PaneChromeAction::new(PaneChromeActionKind::SplitHorizontal, "分栏"),
                    button("分栏").entity_ref(split),
                )
                .action(
                    PaneChromeAction::new(PaneChromeActionKind::CloseItem, "关闭")
                        .icon(Icons::Close),
                    button("关闭").entity_ref(close),
                )
                .body(text("编辑器").entity_ref(body))
                .bind(move |chrome: &mut PaneChrome| {
                    if !split_shown.get() {
                        chrome
                            .actions
                            .retain(|action| action.kind != PaneChromeActionKind::SplitHorizontal);
                    }
                });
            with_refs(view, refs)
        })
        .unwrap();
    let chrome_id = chrome.stable_id();
    assert_eq!(view.roots(), [chrome_id]);
    let [header, body_id] = children(&cx, chrome_id)[..] else {
        panic!("{}", shape(&cx, chrome_id));
    };
    assert_eq!(body_id, body.stable_id());
    assert_eq!(
        children(&cx, header),
        [tabs.stable_id(), split.stable_id(), close.stable_id()]
    );
    assert_eq!(cx.read(chrome, |c| c.header).unwrap(), Some(header));

    // An action a binding drops leaves the row; its control stays alive.
    split_shown.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, header), [tabs.stable_id(), close.stable_id()]);
    assert!(cx.world().contains(split.stable_id()));
    assert_eq!(children(&cx, chrome_id)[0], header);
}

#[test]
fn a_pane_chrome_leaves_the_children_of_a_header_it_is_given() {
    let (mut cx, document, _) = setup();
    let view = cx
        .mount_view_root(document, || {
            widget(PaneChrome::new())
                .header(row().children((text("甲"), text("乙"))))
                .tabs(text("另建"))
                .body(text("正文"))
        })
        .unwrap();
    let chrome = view.roots()[0];
    let [header, _] = children(&cx, chrome)[..] else {
        panic!("{}", shape(&cx, chrome));
    };
    let texts = children(&cx, header)
        .into_iter()
        .map(|id| cx.world().text(id).unwrap_or("").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(texts, ["甲", "乙"]);
}

/// A title bar is shown and hidden from a view like any styled element (a
/// fullscreen player hides the window's bar).
#[test]
fn a_title_bar_shows_and_hides_from_a_view() {
    let (mut cx, document, parent) = setup();
    let flag = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let shown = signal(true);
            flag.set(Some(shown));
            column().children((
                widget(crate::AppTitleBar::new("Nana").native_controls(false))
                    .visible(shown)
                    .key("bar"),
                widget(Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(40.0))))
                    .key("page"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    let page = cx.resolve_assembly_path(root, "page").unwrap();
    let viewport = LayoutViewport::new(800.0, 400.0);
    cx.layout_document(document, viewport).unwrap();
    let below_bar = cx.world().layout_box(page).unwrap().y;
    assert!(below_bar > 0.0);
    flag.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(cx.world().layout_box(page).unwrap().y, 0.0);
}

/// What node `id` shows.
fn shown(cx: &AppContext, id: StableNodeId) -> String {
    cx.world().text(id).unwrap_or_default().to_owned()
}

#[test]
// `components`: it mounts a dock and the widgets crate's reorder list together.
#[cfg(feature = "components")]
fn ac3_composites_penetrate_boxless_control_flow() {
    let (mut cx, document, parent) = setup();
    let controls = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let show_lead = signal(false);
            let items = signal(vec![1u32, 2]);
            let show_menu_extra = signal(false);
            let show_panel = signal(false);
            let show_li = signal(false);
            let seg_choice = signal(0u32);
            controls.set(Some((
                show_lead,
                items,
                show_menu_extra,
                show_panel,
                show_li,
                seg_choice,
            )));
            let dock_root = crate::DockNode::split(
                crate::DockAxis::Horizontal,
                0.5,
                crate::DockNode::item("fixed", None),
                crate::DockNode::item("dyn", None),
            );
            let reorder =
                nana_ui_widgets::ReorderList::new(Vec::<nana_ui_widgets::ReorderItem>::new())
                    .live_rows(true);
            column().children((
                widget(crate::SettingsGroup::new())
                    .children((
                        when(show_lead, || settings_row("lead")),
                        each(items, |i| *i, |i| settings_row(format!("s{i}"))),
                    ))
                    .key("settings"),
                widget(crate::SidebarSection::new("Section"))
                    .children((
                        text("sb_before"),
                        when(show_lead, move || {
                            each(items, |i| *i, |i| text(format!("sb_{i}")))
                        }),
                        text("sb_after"),
                    ))
                    .key("sidebar"),
                segmented()
                    .children((
                        when(show_lead, || segmented_option("opt0")),
                        each(
                            items,
                            |i| *i,
                            move |i| {
                                segmented_option(format!("opt{i}"))
                                    .selected(move || seg_choice.get() == i)
                            },
                        ),
                        dynamic(seg_choice, |choice| {
                            if *choice == 0 {
                                segmented_option("dyn_a")
                            } else {
                                segmented_option("dyn_b")
                            }
                        }),
                    ))
                    .key("seg"),
                action_menu("Actions")
                    .open(true)
                    .children((
                        action_menu_item("m0"),
                        when(show_menu_extra, || action_menu_item("m_dyn")),
                        each(items, |i| *i, |i| action_menu_item(format!("m_{i}"))),
                    ))
                    .key("menu"),
                list_item("Item")
                    .leading(text("lead_slot"))
                    .trailing(text("trail_slot"))
                    .children((text("li_static"), when(show_li, || text("li_dyn"))))
                    .key("list_item"),
                widget(crate::Dock::new(dock_root))
                    .children((
                        text("fixed content").key("fixed"),
                        when(show_panel, || text("dyn content").key("dyn")),
                    ))
                    .key("dock"),
                {
                    {
                        widget(reorder)
                            .children(each(items, |i| *i, |i| text(format!("rl_{i}"))))
                            .key("reorder")
                            .into_any()
                    }
                },
            ))
        })
        .unwrap();
    let (show_lead, items, show_menu_extra, show_panel, show_li, _seg_choice) =
        controls.get().unwrap();
    let root = view.roots()[0];

    // SettingsGroup edges & zero wrapper children.
    let settings_id = cx.resolve_assembly_path(root, "settings").unwrap();
    let row_edges = |cx: &AppContext| -> Vec<(String, bool, bool)> {
        children(cx, settings_id)
            .into_iter()
            .filter_map(|id| {
                cx.read(Entity::<crate::SettingsRow>::from_stable_id(id), |r| {
                    (r.label.to_string(), r.first_in_group, r.last_in_group)
                })
                .ok()
            })
            .collect()
    };
    assert_eq!(
        row_edges(&cx),
        vec![("s1".into(), true, false), ("s2".into(), false, true)]
    );
    assert_eq!(children(&cx, settings_id).len(), 2);

    // SidebarSection penetrates retargeted fragments into body with anchors intact.
    let sb_id = cx.resolve_assembly_path(root, "sidebar").unwrap();
    let sb_body = cx
        .read(
            Entity::<crate::SidebarSection>::from_stable_id(sb_id),
            |s| s.body.unwrap(),
        )
        .unwrap();
    let texts_in = |cx: &AppContext, parent: StableNodeId| -> Vec<String> {
        children(cx, parent)
            .into_iter()
            .filter_map(|id| cx.world().text(id).map(str::to_owned))
            .collect()
    };
    assert_eq!(texts_in(&cx, sb_body), ["sb_before", "sb_after"]);

    // SegmentedControl sees dynamic options and boxed `.key("grp")` children.
    let seg_id = cx.resolve_assembly_path(root, "seg").unwrap();
    let seg_labels = |cx: &AppContext| -> Vec<String> {
        let ids = cx
            .read(
                Entity::<nana_ui_runtime::SegmentedControl>::from_stable_id(seg_id),
                |s| s.options().to_vec(),
            )
            .unwrap();
        ids.into_iter()
            .map(|id| {
                cx.read(
                    Entity::<nana_ui_runtime::SegmentedOption>::from_stable_id(id),
                    |o| o.label.to_string(),
                )
                .unwrap()
            })
            .collect()
    };
    assert_eq!(seg_labels(&cx), ["opt1", "opt2", "dyn_a"]);

    // An open ActionMenu holds its items in the scroll area it owns.
    let menu_id = cx.resolve_assembly_path(root, "menu").unwrap();
    let menu_items = |cx: &AppContext| {
        let [area] = children(cx, menu_id)[..] else {
            panic!("{}", shape(cx, menu_id));
        };
        children(cx, area)
    };
    assert_eq!(menu_items(&cx).len(), 3);

    // Dock initially has "fixed" bound and "dyn" unbound.
    let dock_id = cx.resolve_assembly_path(root, "dock").unwrap();
    let dock_bound = |cx: &AppContext| -> (bool, bool) {
        cx.read(Entity::<crate::Dock>::from_stable_id(dock_id), |d| {
            let crate::DockNode::Split { first, second, .. } = &d.root else {
                panic!("expected DockNode::Split");
            };
            let fixed_ok = matches!(
                first.as_ref(),
                crate::DockNode::Item {
                    content: Some(_),
                    ..
                }
            );
            let dyn_ok = matches!(
                second.as_ref(),
                crate::DockNode::Item {
                    content: Some(_),
                    ..
                }
            );
            (fixed_ok, dyn_ok)
        })
        .unwrap()
    };
    assert_eq!(dock_bound(&cx), (true, false));

    {
        let reorder_id = cx.resolve_assembly_path(root, "reorder").unwrap();
        assert_eq!(texts_in(&cx, reorder_id), ["rl_1", "rl_2"]);
    }

    // ListItem initial children contain leading + copy + li_static + trailing.
    let li_id = cx.resolve_assembly_path(root, "list_item").unwrap();
    assert_eq!(
        texts_in(&cx, li_id),
        ["lead_slot", "li_static", "trail_slot"]
    );

    // Mutate every composite's fragment simultaneously and re-verify!
    show_lead.set(true);
    items.set(vec![2, 3]);
    show_menu_extra.set(true);
    show_panel.set(true);
    show_li.set(true);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(500.0, 500.0))
        .unwrap();

    assert_eq!(
        row_edges(&cx),
        vec![
            ("lead".into(), true, false),
            ("s2".into(), false, false),
            ("s3".into(), false, true),
        ]
    );
    assert_eq!(
        texts_in(&cx, sb_body),
        ["sb_before", "sb_2", "sb_3", "sb_after"]
    );
    assert_eq!(seg_labels(&cx), ["opt0", "opt2", "opt3", "dyn_a"]);
    assert_eq!(menu_items(&cx).len(), 4);
    assert_eq!(
        texts_in(&cx, li_id),
        ["lead_slot", "li_static", "li_dyn", "trail_slot"]
    );
    assert_eq!(dock_bound(&cx), (true, true));
    {
        let reorder_id = cx.resolve_assembly_path(root, "reorder").unwrap();
        assert_eq!(texts_in(&cx, reorder_id), ["rl_2", "rl_3"]);
    }

    // Turning off Dock's dynamic panel clears its stale node id from DockNode!
    show_panel.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(dock_bound(&cx), (true, false));
}
