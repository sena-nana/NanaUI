use crate::{ColorField, MediaTransportBar, RangeField};
use nana_ui_runtime::{
    AppContext, DocumentId, Dropdown, HeadlessInput, LayoutViewport, LengthSpec, MutationQueue,
    OVERLAY_IDLE, OverlayVisibilityChanged, PaintTransform, SearchDropdown, Select, Stack,
};
use std::time::{Duration, Instant};

struct AutoHideStage {
    cx: nana_ui_runtime::AppContext,
    input: nana_ui_runtime::HeadlessInput,
    document: nana_ui_runtime::DocumentId,
    bar: nana_ui_runtime::Entity<crate::MediaTransportBar>,
}

impl AutoHideStage {
    fn new(playing: bool) -> Self {
        let document = DocumentId::new(1).unwrap();
        let mut cx = crate::tests::context();
        let window = cx
            .create_component(
                document,
                Stack::column(0.0).hittable().with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(960.0));
                    layout.height = Some(LengthSpec::Px(600.0));
                }),
            )
            .unwrap();
        let stage = cx
            .create_detached_component(
                document,
                Stack::column(0.0).hittable().with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(640.0));
                    layout.height = Some(LengthSpec::Px(360.0));
                }),
            )
            .unwrap();
        cx.append_child(window, stage).unwrap();
        let mut transport = MediaTransportBar::new().auto_hide(true);
        transport.playing = playing;
        transport.duration = 120.0;
        let bar = cx.create_detached_component(document, transport).unwrap();
        cx.append_child(stage, bar).unwrap();
        MediaTransportBar::assemble(&mut cx, bar).unwrap();
        cx.layout_document(document, LayoutViewport::new(960.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(document);
        let frame = cx.world().layout_box(stage.stable_id()).unwrap();
        assert!(frame.contains(100.0, 100.0));
        assert!(!frame.contains(800.0, 500.0));
        let input = HeadlessInput::bind(&mut cx, document);
        Self {
            cx,
            input,
            document,
            bar,
        }
    }

    fn shown(&self) -> bool {
        self.cx
            .read(self.bar, crate::MediaTransportBar::shown)
            .unwrap()
    }

    fn pointer(&mut self, phase: nana_ui_input::PointerPhase, x: f32, y: f32) {
        self.input.advance(Duration::from_millis(10));
        self.input.pointer(&mut self.cx, phase, x, y).unwrap();
    }

    fn key(&mut self, key: &'static str) {
        self.input.advance(Duration::from_millis(10));
        self.input
            .press(
                &mut self.cx,
                nana_ui_input::KeyInput::named(
                    key,
                    key,
                    nana_ui_input::KeyState::Pressed,
                    Default::default(),
                ),
                None,
                None,
            )
            .unwrap();
    }
}

#[test]
fn auto_hide_uses_the_stage_boundary_while_playing_and_paused() {
    use nana_ui_input::PointerPhase::Move;

    for playing in [false, true] {
        let mut stage = AutoHideStage::new(playing);
        stage.pointer(Move, 100.0, 100.0);
        assert!(stage.shown());
        stage.pointer(Move, 800.0, 500.0);
        assert!(
            !stage.shown(),
            "leaving the picture hides without leaving the window"
        );
        assert_eq!(stage.cx.next_animation_deadline(), None);
        stage
            .cx
            .update_component(stage.bar, |bar, _| bar.position = 15.0)
            .unwrap();
        assert!(
            !stage.shown(),
            "playback refresh must not reveal a concealed bar"
        );
        stage.pointer(Move, 100.0, 100.0);
        assert!(
            stage.shown(),
            "the picture stays hittable after its bar hides"
        );
        if playing {
            let deadline = stage.input.now() + OVERLAY_IDLE;
            stage.cx.advance_animations(deadline);
            assert!(!stage.shown(), "the existing idle timeout still applies");
            stage.input.set_now(deadline + Duration::from_millis(10));
            stage.pointer(Move, 100.0, 100.0);
            assert!(
                stage.shown(),
                "motion in the picture reveals an idle-hidden bar"
            );
        } else {
            assert_eq!(stage.cx.next_animation_deadline(), None);
        }
    }
}

#[test]
fn auto_hide_uses_the_transformed_stage_position_for_routed_pointers() {
    use nana_ui_input::PointerPhase::Move;

    let mut stage = AutoHideStage::new(true);
    let picture_id = stage.cx.world().parent_id(stage.bar.stable_id()).unwrap();
    let picture = stage
        .cx
        .view_entity::<nana_ui_runtime::Stack>(picture_id)
        .unwrap();
    stage
        .cx
        .update_component(picture, |picture, _| {
            *picture = picture.clone().with_layout(|layout| {
                layout.transforms.transform = Some(PaintTransform {
                    e: 200.0,
                    f: 100.0,
                    ..PaintTransform::default()
                });
            });
        })
        .unwrap();
    stage
        .cx
        .layout_document(
            stage.document,
            nana_ui_runtime::LayoutViewport::new(960.0, 600.0),
        )
        .unwrap();
    stage.cx.rebuild_hit_test(stage.document);

    let raw_frame = stage.cx.world().layout_box(picture_id).unwrap();
    assert!(raw_frame.contains(100.0, 200.0));
    assert!(!raw_frame.contains(700.0, 200.0));
    stage.pointer(Move, 100.0, 200.0);
    assert!(
        !stage.shown(),
        "the old layout position is outside the translated picture"
    );
    stage.pointer(Move, 700.0, 200.0);
    assert!(
        stage.shown(),
        "the actual picture reveals its bar beyond the raw layout box"
    );
    stage.pointer(Move, 900.0, 200.0);
    assert!(
        !stage.shown(),
        "crossing the translated right edge conceals the bar"
    );
}

#[test]
fn auto_hide_retains_an_outside_pointer_when_a_menu_closes() {
    use nana_ui_input::PointerPhase::Move;

    let mut stage = AutoHideStage::new(true);
    stage.pointer(Move, 100.0, 100.0);
    let settings = stage
        .cx
        .read(stage.bar, |bar| bar.settings())
        .unwrap()
        .unwrap();
    assert!(stage.cx.toggle_action_menu(settings).unwrap());
    stage.pointer(Move, 800.0, 500.0);
    assert!(
        stage.shown(),
        "the open menu protects the controls outside the picture"
    );
    assert_eq!(
        MediaTransportBar::overlay_wakeup(&stage.cx, stage.bar).unwrap(),
        None
    );
    assert!(stage.cx.dismiss_popovers_on_escape().unwrap());
    assert!(
        !stage.shown(),
        "menu close must not restart visibility outside the picture"
    );
    assert_eq!(
        MediaTransportBar::overlay_wakeup(&stage.cx, stage.bar).unwrap(),
        None
    );
    stage.pointer(Move, 100.0, 100.0);
    assert!(stage.shown());
}

#[test]
fn auto_hide_uses_actual_drag_coordinates_and_hides_on_outside_release() {
    use nana_ui_input::PointerPhase::{Cancel, Down, Move, Up};

    for end in [Up, Cancel] {
        let mut stage = AutoHideStage::new(true);
        let seek = stage.cx.read(stage.bar, |bar| bar.seek()).unwrap().unwrap();
        let track = RangeField::geometry(stage.cx.world(), seek.stable_id())
            .expect("seek range geometry expected")
            .track;
        let (x, y) = (track.x + track.width / 2.0, track.y + track.height / 2.0);
        stage.pointer(Down, x, y);
        assert!(
            stage
                .cx
                .overlay_locks(stage.document, stage.bar.stable_id())
                .dragging
        );
        stage.pointer(Move, 800.0, 500.0);
        assert!(
            stage.shown(),
            "pointer capture protects the active seek drag"
        );
        stage.pointer(end, 800.0, 500.0);
        assert!(
            !stage
                .cx
                .overlay_locks(stage.document, stage.bar.stable_id())
                .dragging
        );
        assert!(
            !stage.shown(),
            "ending outside hides even though the captured target was inside"
        );
        stage.pointer(Move, 100.0, 100.0);
        assert!(stage.shown());
    }
}

#[test]
fn auto_hide_preserves_keyboard_focus_and_keyboard_reveal() {
    use nana_ui_input::PointerPhase::{Down, Move};

    let mut stage = AutoHideStage::new(true);
    stage.key("Tab");
    assert!(
        stage
            .cx
            .world()
            .focus_visible(stage.document)
            .is_some_and(|focused| stage.cx.is_descendant(focused, stage.bar.stable_id()))
    );
    stage.pointer(Move, 800.0, 500.0);
    assert!(
        stage.shown(),
        "keyboard focus protects the controls while the pointer is away"
    );
    stage.pointer(Down, 800.0, 500.0);
    assert_eq!(stage.cx.world().focused(stage.document), None);
    assert!(
        !stage.shown(),
        "the controls hide once focus no longer protects them"
    );
    stage.key("KeyA");
    assert!(
        stage.shown(),
        "keyboard activity still reveals controls while the pointer is away"
    );
    let deadline = stage.input.now() + OVERLAY_IDLE;
    assert_eq!(stage.cx.next_animation_deadline(), Some(deadline));
    stage.cx.advance_animations(deadline);
    assert!(!stage.shown(), "keyboard reveal retains the idle timeout");
}

#[test]
fn an_auto_hidden_bar_follows_routed_input_and_the_runtime_clock() {
    use nana_ui_input::{InputPayload, PointerId, PointerPhase};
    use std::sync::{Arc, Mutex};

    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let window = cx
        .create_component(
            document,
            Stack::column(0.0).hittable().with_layout(|layout| {
                layout.width = Some(LengthSpec::Px(640.0));
                layout.height = Some(LengthSpec::Px(360.0));
            }),
        )
        .unwrap();
    let bar = cx
        .create_detached_component(document, MediaTransportBar::new().auto_hide(true))
        .unwrap();
    cx.append_child(window, bar).unwrap();
    MediaTransportBar::assemble(&mut cx, bar).unwrap();
    cx.layout_document(document, LayoutViewport::new(640.0, 360.0))
        .unwrap();
    cx.rebuild_hit_test(document);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let out = Arc::clone(&seen);
    cx.on(bar, move |_, event: &OverlayVisibilityChanged, _| {
        out.lock().unwrap().push(event.visible);
    })
    .unwrap();
    let shown = |cx: &AppContext| cx.read(bar, MediaTransportBar::shown).unwrap();
    let mut input = HeadlessInput::bind(&mut cx, document);

    assert_eq!(cx.next_animation_deadline(), None, "paused chrome stays");
    cx.update_component(bar, |bar, _| bar.playing = true)
        .unwrap();
    assert_eq!(cx.next_animation_deadline(), Some(OVERLAY_IDLE));
    cx.advance_animations(OVERLAY_IDLE);
    assert!(!shown(&cx), "idle while playing");

    input.set_now(Duration::from_secs(10));
    input
        .pointer(&mut cx, PointerPhase::Move, 100.0, 100.0)
        .unwrap();
    assert!(shown(&cx), "the pointer over the picture reveals it");
    assert_eq!(cx.next_animation_deadline(), Some(Duration::from_secs(13)));

    let seek = cx.read(bar, |bar| bar.seek()).unwrap().unwrap();
    let mut capture = MutationQueue::new();
    capture.capture_pointer(1, seek.stable_id());
    cx.commit_mutations(capture).unwrap();
    cx.advance_animations(Duration::from_secs(20));
    assert!(shown(&cx), "a seek drag holds it");
    let mut release = MutationQueue::new();
    release.release_pointer(1, seek.stable_id());
    cx.commit_mutations(release).unwrap();

    input.set_now(Duration::from_secs(21));
    input
        .route(
            &mut cx,
            InputPayload::PointerLeave {
                pointer_id: PointerId(1),
            },
        )
        .unwrap();
    assert!(!shown(&cx), "leaving the window hides it at once");
    cx.update_component(bar, |bar, _| bar.playing = false)
        .unwrap();
    assert!(!shown(&cx), "pausing does not bring it back while away");

    input.set_now(Duration::from_secs(22));
    input
        .pointer(&mut cx, PointerPhase::Move, 100.0, 100.0)
        .unwrap();
    assert!(shown(&cx));
    cx.advance_animations(Duration::from_secs(60));
    assert!(shown(&cx), "paused chrome stays while the pointer is in");

    cx.update_component(bar, |bar, _| bar.playing = true)
        .unwrap();
    cx.advance_animations(Duration::from_secs(70));
    assert!(!shown(&cx));
    input.set_now(Duration::from_secs(80));
    input
        .press(
            &mut cx,
            nana_ui_input::KeyInput::named(
                "KeyA",
                "a",
                nana_ui_input::KeyState::Pressed,
                Default::default(),
            ),
            None,
            None,
        )
        .unwrap();
    assert!(shown(&cx), "a key press reveals it");
    assert_eq!(
        cx.next_animation_deadline(),
        Some(Duration::from_secs(83)),
        "idle counts from the key press"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        vec![false, true, false, true, false, true]
    );
}

#[test]
fn an_auto_hidden_bar_takes_pointer_activity_at_its_deadline_and_follows_its_menus() {
    use nana_ui_input::PointerPhase;

    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let window = cx
        .create_component(
            document,
            Stack::column(0.0).hittable().with_layout(|layout| {
                layout.width = Some(LengthSpec::Px(640.0));
                layout.height = Some(LengthSpec::Px(360.0));
            }),
        )
        .unwrap();
    let bar = cx
        .create_detached_component(document, MediaTransportBar::new().auto_hide(true))
        .unwrap();
    cx.append_child(window, bar).unwrap();
    MediaTransportBar::assemble(&mut cx, bar).unwrap();
    cx.layout_document(document, LayoutViewport::new(640.0, 360.0))
        .unwrap();
    cx.rebuild_hit_test(document);
    let shown = |cx: &AppContext| cx.read(bar, MediaTransportBar::shown).unwrap();
    let mut input = HeadlessInput::bind(&mut cx, document);
    cx.update_component(bar, |bar, _| bar.playing = true)
        .unwrap();

    input.set_now(Duration::from_secs(1));
    input
        .pointer(&mut cx, PointerPhase::Move, 100.0, 100.0)
        .unwrap();
    assert_eq!(
        cx.next_animation_deadline(),
        Some(OVERLAY_IDLE),
        "a move over a bar counting down leaves the bar alone"
    );
    cx.advance_animations(OVERLAY_IDLE);
    assert!(shown(&cx), "the deadline takes the move");
    assert_eq!(cx.next_animation_deadline(), Some(Duration::from_secs(4)));

    let settings = cx.read(bar, |bar| bar.settings()).unwrap().unwrap();
    assert!(cx.toggle_action_menu(settings).unwrap());
    assert!(
        MediaTransportBar::overlay_wakeup(&cx, bar)
            .unwrap()
            .is_none(),
        "an open menu holds it"
    );
    cx.advance_animations(Duration::from_secs(10));
    assert!(shown(&cx));
    assert!(cx.dismiss_popovers_on_escape().unwrap());
    cx.advance_animations(Duration::from_secs(12));
    assert!(shown(&cx), "the idle timer restarts when the menu closes");
    cx.advance_animations(Duration::from_secs(13));
    assert!(!shown(&cx));
}

#[test]
fn app_context_hides_the_bar_after_idle_and_holds_for_focus() {
    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let bar = cx
        .create_component(document, MediaTransportBar::new())
        .unwrap();
    MediaTransportBar::assemble(&mut cx, bar).unwrap();
    cx.layout_document(document, LayoutViewport::new(640.0, 360.0))
        .unwrap();
    let now = Instant::now();
    let wakeup = MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now, true).unwrap();
    assert_eq!(wakeup, Some(now + OVERLAY_IDLE));
    assert!(!cx.read(bar, |bar| !bar.shown()).unwrap());

    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now + OVERLAY_IDLE, true).unwrap();
    assert!(cx.read(bar, |bar| !bar.shown()).unwrap());

    let play = cx.read(bar, |bar| bar.play()).unwrap().unwrap();
    assert!(
        MediaTransportBar::reveal_overlay(&mut cx, bar, now + OVERLAY_IDLE)
            .expect("keyboard activity")
    );
    assert!(!cx.read(bar, |bar| !bar.shown()).unwrap());
    assert!(cx.focus_node(document, play.stable_id()).unwrap());
    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now + OVERLAY_IDLE, true).unwrap();
    assert!(!cx.read(bar, |bar| !bar.shown()).unwrap());
    assert!(
        MediaTransportBar::overlay_wakeup(&cx, bar)
            .unwrap()
            .is_none()
    );

    cx.clear_focus(document).unwrap();
    let mut mutations = MutationQueue::new();
    mutations.capture_pointer(1, play.stable_id());
    cx.commit_mutations(mutations).unwrap();
    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now + Duration::from_secs(40), true)
        .unwrap();
    assert!(!cx.read(bar, |bar| !bar.shown()).unwrap());

    let mut mutations = MutationQueue::new();
    mutations.release_pointer(1, play.stable_id());
    cx.commit_mutations(mutations).unwrap();
    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now + Duration::from_secs(40), true)
        .unwrap();
    assert_eq!(
        MediaTransportBar::overlay_wakeup(&cx, bar).unwrap(),
        Some(now + Duration::from_secs(43))
    );

    assert!(
        MediaTransportBar::reveal_overlay(&mut cx, bar, now + Duration::from_secs(41)).unwrap()
    );
    assert!(!cx.read(bar, |bar| !bar.shown()).unwrap());
    assert_eq!(
        MediaTransportBar::overlay_wakeup(&cx, bar).unwrap(),
        Some(now + Duration::from_secs(44)),
        "pointer activity should reset the idle deadline"
    );

    let child = cx
        .create_component(document, nana_ui_runtime::Stack::row(0.0))
        .unwrap();
    cx.append_child(bar, child).unwrap();
    assert!(cx.is_descendant(child.stable_id(), bar.stable_id()));
    assert!(!cx.is_descendant(bar.stable_id(), child.stable_id()));
}

#[test]
fn open_action_menu_holds_visibility_without_a_projected_visual() {
    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let bar = cx
        .create_component(document, MediaTransportBar::new())
        .unwrap();
    MediaTransportBar::assemble(&mut cx, bar).unwrap();
    cx.layout_document(document, LayoutViewport::new(640.0, 360.0))
        .unwrap();
    let now = Instant::now();
    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now, true).unwrap();
    let settings = cx.read(bar, |bar| bar.settings()).unwrap().unwrap();
    assert!(cx.toggle_action_menu(settings).unwrap());
    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now + OVERLAY_IDLE, true).unwrap();
    assert!(
        !cx.read(bar, |bar| !bar.shown()).unwrap(),
        "an open ActionMenu must lock the bar from the component open flag"
    );
    assert!(
        MediaTransportBar::overlay_wakeup(&cx, bar)
            .unwrap()
            .is_none()
    );
    assert!(cx.dismiss_popovers_on_escape().unwrap());
    MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now + Duration::from_secs(31), true)
        .unwrap();
    assert_eq!(
        MediaTransportBar::overlay_wakeup(&cx, bar).unwrap(),
        Some(now + Duration::from_secs(34))
    );
}

#[test]
fn open_field_options_lock_the_overlay_like_a_menu() {
    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let root = cx.create_component(document, Stack::column(0.0)).unwrap();
    let select = cx
        .create_detached_component(document, Select::new(None::<&str>))
        .unwrap();
    let dropdown = cx
        .create_detached_component(document, Dropdown::single(None::<&str>))
        .unwrap();
    let search = cx
        .create_detached_component(document, SearchDropdown::new(None::<&str>))
        .unwrap();
    let color = cx
        .create_detached_component(document, ColorField::new([1.0; 4]))
        .unwrap();
    cx.append_child(root, select).unwrap();
    cx.append_child(root, dropdown).unwrap();
    cx.append_child(root, search).unwrap();
    cx.append_child(root, color).unwrap();
    let locked = |cx: &AppContext| cx.overlay_locks(document, root.stable_id()).menu_open;
    assert!(!locked(&cx));
    cx.update_component(select, |view, _| view.menu.opened = true)
        .unwrap();
    assert!(locked(&cx));
    cx.update_component(select, |view, _| view.menu.opened = false)
        .unwrap();
    cx.update_component(dropdown, |view, _| view.menu.opened = true)
        .unwrap();
    assert!(locked(&cx));
    cx.update_component(dropdown, |view, _| view.menu.opened = false)
        .unwrap();
    cx.update_component(search, |view, _| view.menu.opened = true)
        .unwrap();
    assert!(locked(&cx));
    cx.update_component(search, |view, _| view.menu.opened = false)
        .unwrap();
    cx.update_component(color, |view, _| view.opened = true)
        .unwrap();
    assert!(locked(&cx));
    cx.update_component(color, |view, _| view.opened = false)
        .unwrap();
    assert!(!locked(&cx));
}
