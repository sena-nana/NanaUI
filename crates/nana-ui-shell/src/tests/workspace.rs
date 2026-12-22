use crate::view::*;
use crate::{
    AppTitleBar, DesktopShell, Panel, RegionId, RegionRole, RegionState, SidebarFrame, Workspace,
    WorkspaceLayout, WorkspaceModel,
};
use nana_ui_core::{LengthSpec, NativeHitTestClass, WindowResizeEdge};
use nana_ui_input::{
    InputPayload, KeyInput, KeyState, LogicalKey, PointerId, PointerPhase, PointerType, WheelInput,
    WheelUnit,
};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, PointerFixture, TestInput};
use nana_ui_runtime::__framework::{COMPONENT_FRAME_INTERVAL, NodeSideMap, cx_side_table};
use nana_ui_runtime::view::{column, entity_ref, widget, with_refs};
use nana_ui_runtime::{
    ActionMenu, ActionMenuItem, Activate, AppContext, Button, Dialog, DocumentId, Entity,
    HeadlessInput, HostSurface, HostSurfaceEvent, InputModifiers, InputRegionBackground,
    LayoutViewport, ModalSlots, OverlayHost, Stack, Text, WindowInteractionRegionBuilder,
    WindowInteractionRegionConfig, host_surface,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn escape_closes_the_action_menu_before_its_panel_and_leaves_background_menus_alone() {
    let mut cx = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();
    let host = cx.create_component(doc, OverlayHost::new()).unwrap();
    let panel = cx
        .create_detached_component(doc, Panel::new("Settings"))
        .unwrap();
    let menu = cx
        .create_detached_component(doc, ActionMenu::new().trigger("More"))
        .unwrap();
    let item = cx
        .create_detached_component(doc, ActionMenuItem::new("Command"))
        .unwrap();
    cx.append_child(host, panel).unwrap();
    cx.append_child(panel, menu).unwrap();
    cx.append_child(menu, item).unwrap();
    cx.activate_overlay(host, panel).unwrap();
    cx.toggle_action_menu(menu).unwrap();
    cx.layout_document(doc, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    let mut input = TestInput::default();
    let escape = Gesture::from(KeyFixture {
        pressed: true,
        key: "Escape".into(),
        code: "Escape".into(),
        text: None,
        repeat: false,
        modifiers: InputModifiers::default(),
    });
    input.dispatch(&mut cx, doc, &escape).unwrap();
    assert!(!cx.read(menu, |menu| menu.popover.open).unwrap());
    assert!(!nana_ui_runtime::__framework::test_state::surface_closed(
        cx.world(),
        panel.stable_id()
    ));
    assert_eq!(
        cx.world().overlay_host(host.stable_id()).unwrap().active,
        Some(panel.stable_id())
    );
    cx.layout_document(doc, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    input.dispatch(&mut cx, doc, &escape).unwrap();
    assert!(nana_ui_runtime::__framework::test_state::surface_closed(
        cx.world(),
        panel.stable_id()
    ));

    // A separate foreground modal takes Escape before a menu behind it.
    cx.activate_overlay(host, panel).unwrap();
    cx.toggle_action_menu(menu).unwrap();
    let modal_host = cx.create_component(doc, OverlayHost::new()).unwrap();
    let dialog = cx
        .create_detached_component(doc, Dialog::new("Confirm"))
        .unwrap();
    cx.append_child(modal_host, dialog).unwrap();
    cx.activate_overlay(modal_host, dialog).unwrap();
    cx.layout_document(doc, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    input.dispatch(&mut cx, doc, &escape).unwrap();
    assert!(cx.read(menu, |menu| menu.popover.open).unwrap());
    assert!(nana_ui_runtime::__framework::test_state::surface_closed(
        cx.world(),
        dialog.stable_id()
    ));
}

#[test]
fn workspace_transitions_schedule_only_while_transitioning() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let layout = crate::WorkspaceLayout::new([
        crate::RegionState::new(crate::RegionId::Resources, crate::RegionRole::Resources)
            .size(240.0)
            .collapsible(true),
        crate::RegionState::new(crate::RegionId::Primary, crate::RegionRole::Primary)
            .fill_priority(1),
    ])
    .expect("workspace layout");
    let workspace = context
        .create_component(
            document,
            Workspace::from_model(&crate::WorkspaceModel::with_layout(layout), []),
        )
        .unwrap();
    context
        .update_component(workspace, |workspace, _| {
            assert!(workspace.model.update(
                crate::WorkspaceMutation::SetRegionCollapsed(crate::RegionId::Resources, true,),
                Duration::ZERO,
            ));
        })
        .unwrap();
    // 过渡登记进帧调度，deadline 立即生效。
    assert_eq!(context.next_animation_deadline(), Some(Duration::ZERO));
    let frame = context.advance_animations(Duration::ZERO);
    assert!(frame.component_updates.contains(&workspace.stable_id()));
    assert_eq!(
        context.next_animation_deadline(),
        Some(COMPONENT_FRAME_INTERVAL)
    );
    // 过渡结束的帧：回收过渡并撤销帧调度。
    let frame = context.advance_animations(crate::WORKSPACE_REGION_TRANSITION_DURATION);
    assert!(frame.component_updates.contains(&workspace.stable_id()));
    assert_eq!(context.next_animation_deadline(), None);
    assert!(
        !context
            .advance_animations(crate::WORKSPACE_REGION_TRANSITION_DURATION)
            .has_updates()
    );
    assert_eq!(
        context
            .read(workspace, |workspace| workspace
                .model
                .region_extent(&crate::RegionId::Resources))
            .unwrap(),
        0.0
    );
}

#[test]
fn despawning_pane_tree_and_parent_subtree_clears_pane_tree_slots() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(920).unwrap();

    // Direct despawn of a PaneTree clears its pane_tree_slots entry.
    let direct_tree = context
        .create_component(
            document,
            crate::PaneTree::new(crate::PaneTreeNode::split(
                "root-split",
                crate::SplitAxis::Horizontal,
                0.5,
                crate::PaneTreeNode::leaf("left"),
                crate::PaneTreeNode::leaf("right"),
            )),
        )
        .unwrap();
    assert!(
        cx_side_table::<NodeSideMap<crate::pane::PaneTreeSlots>>(&context)
            .is_some_and(|slots| slots.contains_key(&direct_tree.stable_id()))
    );
    context.remove_view(direct_tree).unwrap();
    assert!(
        cx_side_table::<NodeSideMap<crate::pane::PaneTreeSlots>>(&context)
            .is_none_or(|slots| slots.is_empty())
    );

    // Despawning a parent subtree containing a PaneTree also clears it.
    let parent = context
        .create_component(document, Stack::column(0.0))
        .unwrap();
    let nested_tree = context
        .create_component(
            document,
            crate::PaneTree::new(crate::PaneTreeNode::leaf("only")),
        )
        .unwrap();
    context.append_child(parent, nested_tree).unwrap();
    assert!(
        cx_side_table::<NodeSideMap<crate::pane::PaneTreeSlots>>(&context)
            .is_some_and(|slots| slots.contains_key(&nested_tree.stable_id()))
    );
    nana_ui_runtime::__framework::cx_despawn_node(&mut context, parent.stable_id()).unwrap();
    assert!(
        cx_side_table::<NodeSideMap<crate::pane::PaneTreeSlots>>(&context)
            .is_none_or(|slots| slots.is_empty())
    );
}

#[test]
fn runtime_sidebar_and_workspace_motion_share_ir_duration() {
    assert_eq!(
        crate::SidebarSectionState::animation_duration(),
        nana_ui_core::motion::SIDEBAR_COLLAPSE
    );
    assert_eq!(
        crate::WORKSPACE_REGION_TRANSITION_DURATION,
        nana_ui_core::motion::SIDEBAR_COLLAPSE
    );
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn key(physical: &'static str, logical: &'static str, state: KeyState) -> KeyInput {
    KeyInput::named(physical, logical, state, InputModifiers::empty())
}

#[test]
fn host_surface_in_desktop_shell_inspector_focuses_scrolls_and_types() {
    let mut cx = crate::tests::context();
    let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&events);

    let layout = WorkspaceLayout::new([
        RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
        RegionState::new(RegionId::Inspector, RegionRole::Inspector).size(320.0),
    ])
    .expect("inspector workspace layout");
    let model = WorkspaceModel::with_layout(layout);
    let (_, surface) = cx
        .mount_view_root(document(), move || {
            let surface_ref = entity_ref::<HostSurface>();
            let shell = widget(DesktopShell::from_model(model.clone()).title("Workspace"))
                .primary(widget(Stack::column(0.0)))
                .inspector(
                    column()
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Fill)
                        .children(
                            host_surface("inspector-preview")
                                .width(LengthSpec::Fill)
                                .height(LengthSpec::Fill)
                                .on_event(move |event| log.lock().unwrap().push(event.clone()))
                                .entity_ref(surface_ref),
                        ),
                );
            with_refs(shell, surface_ref)
        })
        .unwrap();
    cx.flush_reactive().unwrap();
    cx.layout_document(document(), LayoutViewport::new(1200.0, 800.0))
        .unwrap();
    cx.rebuild_hit_test(document());

    let bounds =
        nana_ui_runtime::__framework::world_component_layout_box(cx.world(), surface.stable_id())
            .expect("inspector HostSurface laid out");
    assert!(bounds.width > 0.0 && bounds.height > 0.0);

    let cx_x = bounds.x + bounds.width * 0.5;
    let cx_y = bounds.y + bounds.height * 0.5;
    assert_eq!(
        cx.world().hit_test(document(), cx_x, cx_y),
        Some(surface.stable_id()),
        "bounds={bounds:?}, candidates={:?}, interaction={:?}, mounted={}",
        cx.world().hit_test_candidates(document(), cx_x, cx_y),
        cx.world().interaction(surface.stable_id()),
        cx.world().is_mounted(surface.stable_id()),
    );
    let mut input = HeadlessInput::bind(&mut cx, document());
    input
        .pointer(&mut cx, PointerPhase::Down, cx_x, cx_y)
        .unwrap();
    assert_eq!(cx.world().focused(document()), Some(surface.stable_id()));
    input
        .pointer(&mut cx, PointerPhase::Up, cx_x, cx_y)
        .unwrap();
    input
        .route(
            &mut cx,
            InputPayload::Wheel(WheelInput {
                pointer_id: PointerId(1),
                x: cx_x,
                y: cx_y,
                delta_x: 0.0,
                delta_y: -24.0,
                unit: WheelUnit::Pixels,
                modifiers: InputModifiers::empty(),
            }),
        )
        .unwrap();
    input
        .press(
            &mut cx,
            key("KeyX", "x", KeyState::Pressed),
            Some("x"),
            None,
        )
        .unwrap();

    let recorded = events.lock().unwrap().clone();
    assert!(matches!(
        recorded.as_slice(),
        [
            HostSurfaceEvent::PointerDown { uv: Some([u, v]), .. },
            HostSurfaceEvent::PointerUp { uv: Some(_), .. },
            HostSurfaceEvent::Wheel { delta_y, .. },
            HostSurfaceEvent::KeyDown { key: LogicalKey(k), .. },
            HostSurfaceEvent::TextInput { text },
        ] if (*u - 0.5).abs() < 1e-4
            && (*v - 0.5).abs() < 1e-4
            && (*delta_y + 24.0).abs() < 1e-4
            && k == "x"
            && text == "x"
    ));
}

fn press(
    input: &mut TestInput,
    cx: &mut AppContext,
    doc: DocumentId,
    phase: PointerPhase,
    x: f32,
    y: f32,
) {
    input
        .dispatch_at(
            cx,
            doc,
            &Gesture::from(PointerFixture {
                phase,
                pointer_id: 1,
                pointer_type: PointerType::Mouse,
                x,
                y,
                screen_x: x,
                screen_y: y,
                button: 0,
                buttons: u16::from(phase == PointerPhase::Down),
                pressure: 0.0,
                tangential_pressure: 0.0,
                tilt_x: 0,
                tilt_y: 0,
                twist: 0,
                is_primary: true,
                activation_click: false,
                modifiers: Default::default(),
            }),
            Duration::from_millis(100),
        )
        .unwrap();
}

#[test]
fn a_dialog_button_beside_a_sidebar_handle_takes_the_press() {
    let mut cx = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();
    let navigation = cx
        .create_detached_component(doc, SidebarFrame::new())
        .unwrap();
    let primary = cx
        .create_detached_component(doc, Text::new("primary"))
        .unwrap();
    let dialog = cx
        .create_detached_component(doc, Dialog::new("确认"))
        .unwrap();
    let mut wide = Button::new("好");
    Arc::make_mut(&mut wide.style.layout).width = Some(LengthSpec::Fill);
    let button = cx.create_detached_component(doc, wide).unwrap();
    cx.set_modal_slots(
        dialog,
        ModalSlots {
            body: Some(button.stable_id()),
            ..Default::default()
        },
    )
    .unwrap();
    let shell = cx
        .create_component(
            doc,
            DesktopShell::new()
                .navigation(navigation.stable_id())
                .primary(primary.stable_id()),
        )
        .unwrap();
    cx.update_component(shell, |shell, _| shell.overlays.push(dialog.stable_id()))
        .unwrap();
    DesktopShell::assemble(&mut cx, shell).unwrap();
    let host = Entity::<OverlayHost>::from_stable_id(
        cx.read(shell, |shell| shell.overlay.unwrap()).unwrap(),
    );
    cx.activate_overlay(host, dialog).unwrap();
    let pressed = Arc::new(AtomicUsize::new(0));
    let heard = Arc::clone(&pressed);
    cx.on(button, move |_, _: &Activate, _| {
        heard.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap();
    cx.layout_document(doc, LayoutViewport::new(700.0, 500.0))
        .unwrap();
    cx.advance_animations(Duration::from_secs(5));
    cx.layout_document(doc, LayoutViewport::new(700.0, 500.0))
        .unwrap();
    cx.rebuild_hit_test(doc);

    let workspace = Entity::<Workspace>::from_stable_id(
        cx.read(shell, |shell| shell.workspace.unwrap()).unwrap(),
    );
    let handle =
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::workspace::WorkspaceSlots>(
            &cx,
            workspace.stable_id(),
        )
        .and_then(|slots| slots.handles.get(&RegionId::Resources).copied())
        .expect("the sidebar has a resize handle");
    let handle_box = cx.world().layout_box(handle).unwrap();
    let button_box = cx.world().layout_box(button.stable_id()).unwrap();
    // Just past the handle's edge, on the dialog's button.
    let (x, y) = (
        handle_box.x + handle_box.width + 2.0,
        button_box.y + button_box.height / 2.0,
    );
    assert!(
        button_box.x < x && x < button_box.x + button_box.width,
        "the button {button_box:?} spans the handle {handle_box:?}"
    );
    assert_eq!(cx.world().hit_test(doc, x, y), Some(button.stable_id()));

    let mut input = TestInput::default();
    press(&mut input, &mut cx, doc, PointerPhase::Down, x, y);
    assert_ne!(
        cx.world().pointer_capture(doc, 1),
        Some(handle),
        "the handle under the dialog does not start a resize"
    );
    press(&mut input, &mut cx, doc, PointerPhase::Up, x, y);
    assert_eq!(
        pressed.load(Ordering::SeqCst),
        1,
        "the dialog's button was pressed"
    );
}

/// With no modal open, a press on a region's content just inside a handle's
/// slop starts the resize: the content is inside the handle's container.
#[test]
fn a_press_on_content_beside_a_sidebar_handle_resizes() {
    let mut cx = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();
    let navigation = cx
        .create_detached_component(doc, SidebarFrame::new())
        .unwrap();
    let primary = cx
        .create_detached_component(doc, Text::new("primary"))
        .unwrap();
    let shell = cx
        .create_component(
            doc,
            DesktopShell::new()
                .navigation(navigation.stable_id())
                .primary(primary.stable_id()),
        )
        .unwrap();
    DesktopShell::assemble(&mut cx, shell).unwrap();
    cx.layout_document(doc, LayoutViewport::new(700.0, 500.0))
        .unwrap();
    cx.advance_animations(Duration::from_secs(5));
    cx.layout_document(doc, LayoutViewport::new(700.0, 500.0))
        .unwrap();
    cx.rebuild_hit_test(doc);

    let workspace = Entity::<Workspace>::from_stable_id(
        cx.read(shell, |shell| shell.workspace.unwrap()).unwrap(),
    );
    let handle =
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::workspace::WorkspaceSlots>(
            &cx,
            workspace.stable_id(),
        )
        .and_then(|slots| slots.handles.get(&RegionId::Resources).copied())
        .expect("the sidebar has a resize handle");
    let handle_box = cx.world().layout_box(handle).unwrap();
    let (x, y) = (
        handle_box.x + handle_box.width + 2.0,
        handle_box.y + handle_box.height / 2.0,
    );
    // Content on either side of the handle, as a hit there would report it.
    for content in [primary.stable_id(), navigation.stable_id()] {
        assert_eq!(
            nana_ui_runtime::__framework::cx_reachable_handle_near(&cx, doc, x, y, Some(content)),
            Some(handle),
            "the handle reaches content in its own workspace"
        );
    }
}

fn doc() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn forward_cfg(w: f32, h: f32, resize_thickness: f32) -> WindowInteractionRegionConfig {
    WindowInteractionRegionConfig {
        logical_size: (w, h),
        scale_factor: 1.0,
        background: InputRegionBackground::TransparentForward,
        resize_border_thickness: resize_thickness,
        resize_contour_insets: [0.0; 4],
    }
}

#[test]
fn app_title_bar_projects_drag_background_and_client_controls() {
    let mut cx = crate::tests::context();
    let d = doc();
    let bar: Entity<AppTitleBar> = cx
        .create_component(d, AppTitleBar::new("Title").native_controls(false))
        .unwrap();
    AppTitleBar::assemble(&mut cx, bar).unwrap();
    cx.layout_document(d, LayoutViewport::new(400.0, 200.0))
        .unwrap();
    cx.rebuild_hit_test(d);

    let mut builder = WindowInteractionRegionBuilder::default();
    let snap = builder
        .update(cx.world(), d, forward_cfg(400.0, 200.0, 0.0))
        .unwrap();
    // Title bar empty background on the left -> Drag.
    assert_eq!(snap.classify(100.0, 16.0), NativeHitTestClass::Drag);
    // Title bar window control buttons on the right -> Client.
    assert_eq!(snap.classify(385.0, 16.0), NativeHitTestClass::Client);

    // Disabling drag switches background to Client (explicit controls beat resize;
    // ordinary bar background yields its outermost resize ring).
    cx.update_component(bar, |b, _| b.drag_enabled = false)
        .unwrap();
    cx.layout_document(d, LayoutViewport::new(400.0, 200.0))
        .unwrap();
    cx.rebuild_hit_test(d);
    let snap2 = builder
        .update(cx.world(), d, forward_cfg(400.0, 200.0, 8.0))
        .unwrap();
    assert_eq!(
        snap2.classify(100.0, 2.0),
        NativeHitTestClass::Resize(WindowResizeEdge::North)
    );
    assert_eq!(snap2.classify(100.0, 20.0), NativeHitTestClass::Client);
}
