use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Instant;

use nana_ui_platform::{
    CompositionInput, SharedClipboardHost, TextInputContext, UnsupportedClipboard, shared_clipboard,
};
use nana_ui_runtime::view::{entity_ref, widget, with_refs};
use nana_ui_runtime::{Activate, Button, Entity, StableNodeId, TextChanged, TextInput};

use super::*;
use crate::viewport::SafeArea;

#[derive(Default)]
struct Recorded {
    text_input: Vec<bool>,
}

struct TestPlatform(Arc<Mutex<Recorded>>);

impl MobilePlatform for TestPlatform {
    fn set_text_input(&mut self, state: Option<&TextInputContext>) {
        self.0.lock().unwrap().text_input.push(state.is_some());
    }

    fn clipboard(&self) -> SharedClipboardHost {
        shared_clipboard(UnsupportedClipboard)
    }
}

struct Fixture {
    runtime: MobileRuntime,
    presses: Arc<Mutex<u32>>,
    typed: Arc<Mutex<String>>,
    recorded: Arc<Mutex<Recorded>>,
    button: Entity<Button>,
    field: Entity<TextInput>,
}

const SAFE: SafeArea = SafeArea {
    top: 177.0,
    right: 0.0,
    bottom: 102.0,
    left: 0.0,
};

/// The host font system is one per process. A face ingested there is new
/// text metrics for every document, so a test that ingests one holds this
/// for writing, and a test that asserts a document stays settled holds it
/// for reading: otherwise a face arriving from a test alongside re-lays the
/// settled document's text and it rightly presents again.
static HOST_FONTS: RwLock<()> = RwLock::new(());

fn settled_fonts() -> RwLockReadGuard<'static, ()> {
    HOST_FONTS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn changing_fonts() -> RwLockWriteGuard<'static, ()> {
    HOST_FONTS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn fixture() -> Fixture {
    let presses = Arc::new(Mutex::new(0));
    let typed = Arc::new(Mutex::new(String::new()));
    let recorded = Arc::new(Mutex::new(Recorded::default()));
    let viewport = MobileViewport::new((1179, 2556), 3.0, SAFE);
    let mut runtime = MobileRuntime::new(
        viewport,
        MobileAppearance::default(),
        Box::new(TestPlatform(recorded.clone())),
    )
    .expect("mobile runtime");
    let (_, (button, field)) = {
        let (presses, typed) = (presses.clone(), typed.clone());
        runtime
            .mount(move || {
                let (button, field) = (entity_ref(), entity_ref());
                with_refs(
                    widget(List::new()).key("page").children((
                        widget(Button::new("Tap"))
                            .key("button")
                            .entity_ref(button)
                            .on(move |_: &Activate| {
                                *presses.lock().unwrap() += 1;
                            }),
                        widget(TextInput::new(""))
                            .key("field")
                            .entity_ref(field)
                            .on_cx(move |field: &mut TextInput, event: &TextChanged, _| {
                                field.state.replace_value(event.value.clone());
                                *typed.lock().unwrap() = event.value.to_string();
                            }),
                    )),
                    (button, field),
                )
            })
            .expect("mount")
    };
    Fixture {
        runtime,
        presses,
        typed,
        recorded,
        button,
        field,
    }
}

impl Fixture {
    /// The centre of `id`'s box in physical px.
    fn centre(&self, id: StableNodeId) -> (f32, f32) {
        let layout = self
            .runtime
            .document()
            .context()
            .world()
            .layout_box(id)
            .expect("layout");
        let scale = self.runtime.viewport().scale;
        (
            (layout.x + layout.width * 0.5) * scale,
            (layout.y + layout.height * 0.5) * scale,
        )
    }

    fn tap(&mut self, (x, y): (f32, f32)) {
        assert!(self.runtime.push_touch(TouchPhase::Down, x, y, 7).unwrap());
        assert!(self.runtime.push_touch(TouchPhase::Up, x, y, 7).unwrap());
    }

    /// Present whatever is due, as one display-link tick does.
    fn settle(&mut self) {
        while self.runtime.frame_demand() == FrameDemand::Now {
            self.runtime.prepare_frame(Instant::now()).unwrap();
        }
    }
}

#[test]
fn a_settled_document_asks_for_no_frames() {
    let _fonts = settled_fonts();
    let mut fixture = fixture();
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Now);
    assert!(fixture.runtime.prepare_frame(Instant::now()).unwrap());
    fixture.settle();
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Idle);
    assert!(!fixture.runtime.prepare_frame(Instant::now()).unwrap());
}

#[test]
fn the_root_pads_the_application_into_the_safe_area() {
    let fixture = fixture();
    let layout = fixture
        .runtime
        .document()
        .context()
        .world()
        .layout_box(fixture.button.stable_id())
        .expect("button layout");
    assert!(layout.y >= SAFE.top / 3.0, "{layout:?}");
}

#[test]
fn rotating_moves_the_padding_to_the_sides() {
    let mut fixture = fixture();
    fixture.settle();
    let landscape = SafeArea {
        top: 0.0,
        right: 177.0,
        bottom: 63.0,
        left: 177.0,
    };
    fixture
        .runtime
        .set_viewport(MobileViewport::new((2556, 1179), 3.0, landscape))
        .unwrap();
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Now);
    fixture.settle();
    let layout = fixture
        .runtime
        .document()
        .context()
        .world()
        .layout_box(fixture.button.stable_id())
        .expect("button layout");
    assert!(layout.x >= 59.0, "{layout:?}");
}

#[test]
fn a_tap_activates_and_the_frame_after_it_settles() {
    let mut fixture = fixture();
    fixture.settle();
    let centre = fixture.centre(fixture.button.stable_id());
    fixture.tap(centre);
    assert_eq!(*fixture.presses.lock().unwrap(), 1);
    fixture.settle();
    assert_ne!(fixture.runtime.frame_demand(), FrameDemand::Now);
}

#[test]
fn concurrent_multi_touch_pointers_route_distinct_ids() {
    let mut fixture = fixture();
    let doc = fixture.runtime.document().document();
    let scale = fixture.runtime.viewport().scale;
    let (x, y) = fixture.centre(fixture.button.stable_id());
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Down, x, y, 1)
            .unwrap()
    );
    // Duplicate down for the same active pointer id is ignored.
    assert!(
        !fixture
            .runtime
            .push_touch(TouchPhase::Down, x, y, 1)
            .unwrap()
    );
    // A second concurrent finger enters and moves alongside pointer 1.
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Down, x + 21.0, y + 12.0, 2)
            .unwrap()
    );
    {
        let ctx = fixture.runtime.document().context();
        assert_eq!(ctx.pointer_position(doc, 1), Some((x / scale, y / scale)));
        assert_eq!(
            ctx.pointer_position(doc, 2),
            Some(((x + 21.0) / scale, (y + 12.0) / scale))
        );
        assert!(ctx.world().pointer_press(doc, 1).is_some());
        assert!(ctx.world().pointer_press(doc, 2).is_none());
    }
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Move, x + 24.0, y + 15.0, 2)
            .unwrap()
    );
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Move, x + 3.0, y + 3.0, 1)
            .unwrap()
    );
    {
        let ctx = fixture.runtime.document().context();
        assert_eq!(
            ctx.pointer_position(doc, 1),
            Some(((x + 3.0) / scale, (y + 3.0) / scale))
        );
        assert_eq!(
            ctx.pointer_position(doc, 2),
            Some(((x + 24.0) / scale, (y + 15.0) / scale))
        );
    }
    // Lifting pointer 2 ends only pointer 2; unknown pointer 99 is ignored.
    assert!(
        !fixture
            .runtime
            .push_touch(TouchPhase::Up, x, y, 99)
            .unwrap()
    );
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Up, x + 24.0, y + 15.0, 2)
            .unwrap()
    );
    assert_eq!(*fixture.presses.lock().unwrap(), 0);
    assert!(fixture.runtime.push_touch(TouchPhase::Up, x, y, 1).unwrap());
    assert_eq!(*fixture.presses.lock().unwrap(), 1);
}

#[test]
fn primary_finger_releasing_first_keeps_secondary_non_primary() {
    let mut fixture = fixture();
    let doc = fixture.runtime.document().document();
    let scale = fixture.runtime.viewport().scale;
    let (x, y) = fixture.centre(fixture.button.stable_id());

    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Down, x, y, 10)
            .unwrap()
    );
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Down, x, y, 20)
            .unwrap()
    );
    {
        let ctx = fixture.runtime.document().context();
        assert_eq!(ctx.pointer_position(doc, 1), Some((x / scale, y / scale)));
        assert_eq!(ctx.pointer_position(doc, 2), Some((x / scale, y / scale)));
        assert!(ctx.world().pointer_press(doc, 1).is_some());
        assert!(ctx.world().pointer_press(doc, 2).is_none());
    }

    // Lifting primary finger 10 activates once and clears primary capture;
    // remaining finger 20 must stay non-primary across subsequent Move and Up.
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Up, x, y, 10)
            .unwrap()
    );
    assert_eq!(*fixture.presses.lock().unwrap(), 1);

    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Move, x + 3.0, y + 3.0, 20)
            .unwrap()
    );
    {
        let ctx = fixture.runtime.document().context();
        assert_eq!(
            ctx.pointer_position(doc, 2),
            Some(((x + 3.0) / scale, (y + 3.0) / scale))
        );
        assert!(ctx.world().pointer_press(doc, 2).is_none());
    }
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Up, x + 3.0, y + 3.0, 20)
            .unwrap()
    );
    assert_eq!(*fixture.presses.lock().unwrap(), 1);

    // Once all contacts end, the next touch starts cleanly as primary again.
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Down, x, y, 30)
            .unwrap()
    );
    assert!(
        fixture
            .runtime
            .push_touch(TouchPhase::Up, x, y, 30)
            .unwrap()
    );
    assert_eq!(*fixture.presses.lock().unwrap(), 2);
}

#[test]
fn focusing_the_field_raises_the_native_text_input() {
    let mut fixture = fixture();
    let centre = fixture.centre(fixture.field.stable_id());
    fixture.tap(centre);
    assert!(fixture.runtime.text_input().is_some());
    assert_eq!(
        fixture.recorded.lock().unwrap().text_input.last(),
        Some(&true)
    );
}

#[test]
fn composition_from_the_proxy_commits_into_the_field() {
    let mut fixture = fixture();
    let centre = fixture.centre(fixture.field.stable_id());
    fixture.tap(centre);
    fixture
        .runtime
        .push_composition(CompositionInput::Update {
            text: "ni".into(),
            selection: None,
        })
        .unwrap();
    let marked = fixture.runtime.text_input().expect("editor");
    assert_eq!(marked.text, "ni");
    assert_eq!(marked.marked, Some((0, 2)));
    fixture
        .runtime
        .push_composition(CompositionInput::Commit("你".into()))
        .unwrap();
    assert_eq!(*fixture.typed.lock().unwrap(), "你");
    let committed = fixture.runtime.text_input().expect("editor");
    assert_eq!(committed.marked, None);
    assert_eq!(committed.selection, (3, 3));
}

#[test]
fn tapping_away_commits_the_preedit_and_hides_the_keyboard() {
    let mut fixture = fixture();
    let field = fixture.centre(fixture.field.stable_id());
    fixture.tap(field);
    fixture
        .runtime
        .push_composition(CompositionInput::Update {
            text: "ni".into(),
            selection: None,
        })
        .unwrap();
    let button = fixture.centre(fixture.button.stable_id());
    fixture.tap(button);
    assert_eq!(*fixture.typed.lock().unwrap(), "ni");
    assert!(fixture.runtime.text_input().is_none());
    assert_eq!(
        fixture.recorded.lock().unwrap().text_input.last(),
        Some(&false)
    );
}

#[test]
fn an_appearance_change_presents_once() {
    let _fonts = settled_fonts();
    let mut fixture = fixture();
    fixture.settle();
    fixture.runtime.set_appearance(MobileAppearance {
        dark: true,
        text_scale: 1.0,
        reduced_motion: false,
    });
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Now);
    assert!(fixture.runtime.prepare_frame(Instant::now()).unwrap());
    fixture.settle();
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Idle);
}

#[test]
fn controls_take_the_touch_density() {
    let fixture = fixture();
    let layout = fixture
        .runtime
        .document()
        .context()
        .world()
        .layout_box(fixture.button.stable_id())
        .expect("button layout");
    assert!(layout.height >= 44.0, "{layout:?}");
}

#[test]
fn the_native_selection_reaches_the_editor() {
    let mut fixture = fixture();
    let centre = fixture.centre(fixture.field.stable_id());
    fixture.tap(centre);
    fixture
        .runtime
        .push_composition(CompositionInput::Commit("hello".into()))
        .unwrap();
    fixture.runtime.set_text_selection(1, 4).unwrap();
    assert_eq!(
        fixture.runtime.text_input().expect("editor").selection,
        (1, 4)
    );
}

#[test]
fn caret_rects_and_point_hits_invert_each_other() {
    let mut fixture = fixture();
    let centre = fixture.centre(fixture.field.stable_id());
    fixture.tap(centre);
    fixture
        .runtime
        .push_composition(CompositionInput::Commit("hello world".into()))
        .unwrap();
    fixture.settle();
    let start = fixture.runtime.text_caret_rect(0).expect("caret at 0");
    let middle = fixture.runtime.text_caret_rect(5).expect("caret at 5");
    assert!(middle.x > start.x, "{start:?} {middle:?}");
    assert!(middle.height > 0.0);
    let hit = fixture
        .runtime
        .text_offset_at(middle.x, middle.y + middle.height * 0.5);
    assert_eq!(hit, Some(5));
}

#[test]
fn a_passthrough_root_paints_no_background_and_reports_the_theme_one() {
    let mut fixture = fixture();
    let root = fixture.runtime.root;
    let background = |runtime: &MobileRuntime| {
        runtime
            .document()
            .context()
            .read(root, |root| root.style.background_role())
            .unwrap()
    };
    assert_eq!(
        background(&fixture.runtime),
        Some(SemanticColorRole::Background)
    );

    fixture.runtime.set_background_passthrough(true).unwrap();
    assert_eq!(background(&fixture.runtime), None);
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Now);

    let light = fixture.runtime.background_rgba().unwrap();
    fixture.runtime.set_appearance(MobileAppearance {
        dark: true,
        ..MobileAppearance::default()
    });
    let dark = fixture.runtime.background_rgba().unwrap();
    assert_eq!(light[3], 1.0);
    assert!(dark[0] < light[0], "dark {dark:?} light {light:?}");
}

#[test]
fn an_installed_theme_replaces_the_built_in_one() {
    use nana_ui_core::{SemanticColor, TOUCH_METRICS};
    let mut fixture = fixture();
    let root = fixture.runtime.root;
    let with_surface = |definition: ThemeDefinition, surface| {
        let mut palette = definition.tokens.palette;
        palette.surface = surface;
        definition.with_metrics(TOUCH_METRICS).with_palette(palette)
    };
    let light = with_surface(ThemeDefinition::NANA_LIGHT, SemanticColor::rgb8(10, 20, 30));
    let dark = with_surface(ThemeDefinition::NANA_DARK, SemanticColor::rgb8(40, 50, 60));
    fixture
        .runtime
        .set_theme(MobileTheme {
            light,
            dark,
            page: SemanticColorRole::Surface,
        })
        .unwrap();
    let background = |runtime: &MobileRuntime| {
        runtime
            .document()
            .context()
            .read(root, |root| root.style.background_role())
            .unwrap()
    };
    // The page paints the role the theme names, in that theme's colour.
    assert_eq!(
        background(&fixture.runtime),
        Some(SemanticColorRole::Surface)
    );
    let rgba = fixture.runtime.background_rgba().unwrap();
    assert_eq!(rgba, SemanticColor::rgb8(10, 20, 30).as_rgba_array());
    fixture.runtime.set_appearance(MobileAppearance {
        dark: true,
        ..MobileAppearance::default()
    });
    let rgba = fixture.runtime.background_rgba().unwrap();
    assert_eq!(rgba, SemanticColor::rgb8(40, 50, 60).as_rgba_array());

    // Passthrough still wins over the page's role.
    fixture.runtime.set_background_passthrough(true).unwrap();
    assert_eq!(background(&fixture.runtime), None);
}

#[test]
fn appearance_getter_and_reduced_motion_sync_to_context() {
    let mut fixture = fixture();
    assert_eq!(fixture.runtime.appearance(), MobileAppearance::default());
    assert!(!fixture.runtime.document().context().reduced_motion());

    let next = MobileAppearance {
        dark: true,
        text_scale: 1.25,
        reduced_motion: true,
    };
    fixture.runtime.set_appearance(next);
    assert_eq!(fixture.runtime.appearance(), next);
    assert_eq!(fixture.runtime.frame_demand(), FrameDemand::Now);
    fixture.settle();
    assert!(fixture.runtime.document().context().reduced_motion());

    fixture.runtime.set_appearance(MobileAppearance {
        reduced_motion: false,
        ..next
    });
    fixture.settle();
    assert!(!fixture.runtime.document().context().reduced_motion());
}

#[test]
fn reactive_viewport_and_appearance_signals_update_on_changes() {
    let viewport = MobileViewport::new((1179, 2556), 3.0, SAFE);
    let mut runtime = MobileRuntime::new(
        viewport,
        MobileAppearance::default(),
        Box::new(TestPlatform(Arc::new(Mutex::new(Recorded::default())))),
    )
    .expect("mobile runtime");

    let mut vp_sig = None;
    let mut app_sig = None;
    runtime
        .mount(|| {
            vp_sig = use_mobile_viewport();
            app_sig = use_mobile_appearance();
            widget(List::new()).key("root")
        })
        .expect("mount");
    let vp_sig = vp_sig.expect("viewport signal provided");
    let app_sig = app_sig.expect("appearance signal provided");

    assert_eq!(vp_sig.get_untracked(), viewport);
    assert_eq!(vp_sig, runtime.viewport_signal());
    assert_eq!(app_sig.get_untracked(), MobileAppearance::default());
    assert_eq!(app_sig, runtime.appearance_signal());

    let next_vp = MobileViewport::new((2556, 1179), 3.0, SafeArea::default());
    runtime.set_viewport(next_vp).unwrap();
    assert_eq!(vp_sig.get_untracked(), next_vp);

    let next_app = MobileAppearance {
        dark: true,
        text_scale: 1.1,
        reduced_motion: true,
    };
    runtime.set_appearance(next_app);
    assert_eq!(app_sig.get_untracked(), next_app);
}

#[test]
fn last_touch_at_records_touch_activity_without_consuming() {
    let mut fixture = fixture();
    assert_eq!(fixture.runtime.last_touch_at(), None);

    let t1 = Instant::now();
    // Touch outside any interactive widget still records activity.
    assert!(
        fixture
            .runtime
            .push_touch_at(TouchPhase::Down, 1.0, 1.0, 42, t1)
            .unwrap()
    );
    assert_eq!(fixture.runtime.last_touch_at(), Some(t1));

    let t2 = t1 + std::time::Duration::from_millis(25);
    fixture.runtime.note_touch_activity(t2);
    assert_eq!(fixture.runtime.last_touch_at(), Some(t2));
}

#[test]
fn mobile_shell_routes_utilities_and_defaults_safely() {
    use crate::{Haptic, Lifecycle, MobileApp, MobileShell, MobileShellBackend};

    let noop = MobileShell::noop();
    noop.wake();
    noop.haptic(Haptic::Light);
    noop.set_keep_screen_awake(true);
    noop.set_system_bars_hidden(true);
    noop.open_app_settings();
    assert!(noop.preferred_languages().is_empty());

    #[derive(Default)]
    struct Log {
        wakes: usize,
        haptics: Vec<Haptic>,
        keep_awake: Vec<bool>,
        bars_hidden: Vec<bool>,
        opened_settings: usize,
    }

    struct MockBackend(Arc<Mutex<Log>>);

    impl MobileShellBackend for MockBackend {
        fn wake(&self) {
            self.0.lock().unwrap().wakes += 1;
        }
        fn haptic(&self, style: Haptic) {
            self.0.lock().unwrap().haptics.push(style);
        }
        fn set_keep_screen_awake(&self, keep_awake: bool) {
            self.0.lock().unwrap().keep_awake.push(keep_awake);
        }
        fn set_system_bars_hidden(&self, hidden: bool) {
            self.0.lock().unwrap().bars_hidden.push(hidden);
        }
        fn open_app_settings(&self) {
            self.0.lock().unwrap().opened_settings += 1;
        }
        fn preferred_languages(&self) -> Vec<String> {
            vec!["zh-Hans".into(), "en-US".into()]
        }
    }

    let log = Arc::new(Mutex::new(Log::default()));
    let shell = MobileShell::new(MockBackend(Arc::clone(&log)));
    shell.wake();
    shell.haptic(Haptic::Success);
    shell.set_keep_screen_awake(true);
    shell.set_system_bars_hidden(true);
    shell.open_app_settings();
    assert_eq!(shell.preferred_languages(), vec!["zh-Hans", "en-US"]);

    let log = log.lock().unwrap();
    assert_eq!(log.wakes, 1);
    assert_eq!(log.haptics, vec![Haptic::Success]);
    assert_eq!(log.keep_awake, vec![true]);
    assert_eq!(log.bars_hidden, vec![true]);
    assert_eq!(log.opened_settings, 1);

    struct MinimalApp;
    impl MobileApp for MinimalApp {
        fn mount(
            &mut self,
            _runtime: &mut MobileRuntime,
            _shell: MobileShell,
        ) -> Result<(), FrameworkError> {
            Ok(())
        }
    }

    let mut fixture = fixture();
    let mut app = MinimalApp;
    assert_eq!(app.demand(), FrameDemand::Idle);
    app.lifecycle(&mut fixture.runtime, Lifecycle::Paused);
    app.on_touch_activity(&mut fixture.runtime, TouchPhase::Down);
}

#[test]
fn flush_updates_media_viewport_and_recomputes_media_rules() {
    use nana_ui_core::{MediaCondition, MediaFeature, MediaQuery, MediaQueryList};
    use nana_ui_runtime::view::{
        Class, Sheet, SheetMediaQuery, SheetRule, StylePatch, media_env_signal,
    };

    static BASE_PATCH: StylePatch = StylePatch::new(|layout| {
        layout.width = Some(LengthSpec::Px(100.0));
        layout.height = Some(LengthSpec::Px(40.0));
    });
    static WIDE_PATCH: StylePatch = StylePatch::new(|layout| {
        layout.width = Some(LengthSpec::Px(480.0));
    });
    static MQ_WIDE: SheetMediaQuery = SheetMediaQuery::new(|| MediaQueryList {
        queries: vec![MediaQuery::from_condition(MediaCondition::feature(
            MediaFeature::min_width(720.0),
        ))],
    });
    static RULES: [SheetRule; 2] = [
        SheetRule {
            classes: &[0],
            pseudo: 0,
            patch: &BASE_PATCH,
            query: None,
        },
        SheetRule {
            classes: &[0],
            pseudo: 0,
            patch: &WIDE_PATCH,
            query: None,
        },
    ];
    static GUARDS: [(usize, &SheetMediaQuery); 1] = [(1, &MQ_WIDE)];
    static SHEET: Sheet = Sheet::new(&RULES, &[]).with_media(&GUARDS);

    let portrait = MobileViewport::new((1179, 2556), 3.0, SafeArea::default());
    let mut runtime = MobileRuntime::new(
        portrait,
        MobileAppearance::default(),
        Box::new(TestPlatform(Arc::new(Mutex::new(Recorded::default())))),
    )
    .expect("mobile runtime");

    let c_card = Class::new(&SHEET, 0);
    let mut env_sig = None;
    let (_, card) = runtime
        .mount(|| {
            let card = entity_ref();
            env_sig = Some(media_env_signal());
            with_refs(
                widget(List::new())
                    .key("media-card")
                    .entity_ref(card)
                    .class(c_card),
                card,
            )
        })
        .expect("mount");
    let card_id = card.stable_id();
    let env_sig = env_sig.expect("media_env_signal");

    // Portrait logical size is 393x852: below 720px breakpoint.
    assert_eq!(env_sig.get_untracked().width, 393.0);
    assert_eq!(env_sig.get_untracked().height, 852.0);
    assert_eq!(
        runtime
            .document()
            .context()
            .world()
            .node_style(card_id)
            .unwrap()
            .layout
            .width,
        Some(LengthSpec::Px(100.0))
    );

    // Rotate to landscape (852x393): flush sets media viewport and activates @media rule.
    let landscape = MobileViewport::new((2556, 1179), 3.0, SafeArea::default());
    runtime.set_viewport(landscape).unwrap();
    runtime.prepare_frame(Instant::now()).unwrap();
    assert_eq!(env_sig.get_untracked().width, 852.0);
    assert_eq!(env_sig.get_untracked().height, 393.0);
    assert_eq!(
        runtime
            .document()
            .context()
            .world()
            .node_style(card_id)
            .unwrap()
            .layout
            .width,
        Some(LengthSpec::Px(480.0))
    );

    // Rotate back to portrait: @media rule deactivates again during flush.
    runtime.set_viewport(portrait).unwrap();
    runtime.prepare_frame(Instant::now()).unwrap();
    assert_eq!(env_sig.get_untracked().width, 393.0);
    assert_eq!(
        runtime
            .document()
            .context()
            .world()
            .node_style(card_id)
            .unwrap()
            .layout
            .width,
        Some(LengthSpec::Px(100.0))
    );
}

#[test]
fn flush_drains_and_ingests_pending_font_face_rules() {
    use base64::Engine as _;
    use nana_ui_core::{FontFaceRule, FontFaceSource};
    use nana_ui_runtime::view::{Sheet, SheetRule, StylePatch};

    fn font_data_url() -> String {
        let bytes = include_bytes!("../../../../crates/nana-text/fonts/nana-test-vf.ttf");
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("data:font/ttf;base64,{encoded}")
    }

    static PAD_PATCH: StylePatch = StylePatch::new(|_| {});
    static FONT_RULES: [SheetRule; 1] = [SheetRule {
        classes: &[0],
        pseudo: 0,
        patch: &PAD_PATCH,
        query: None,
    }];
    static FONT_SHEET: Sheet = Sheet::new(&FONT_RULES, &[]).with_font_faces(|| {
        vec![FontFaceRule::new(
            "NanaMobileFlushFace",
            vec![FontFaceSource::url(font_data_url())],
        )]
    });

    let _fonts = changing_fonts();
    let mut fixture = fixture();
    fixture
        .runtime
        .mount(|| widget(List::new()).key("font-host").sheet(&FONT_SHEET))
        .expect("mount");

    assert!(
        fixture
            .runtime
            .context_mut()
            .take_pending_font_faces()
            .is_empty(),
        "mount flush must drain pending @font-face rules"
    );
    let mounted_families = nana_ui_headless::shaped_face_families("NanaMobileFlushFace", "A");
    assert!(
        mounted_families.iter().any(|f| f == "NanaMobileFlushFace"),
        "flush must ingest sheet @font-face rule into host font system; got {mounted_families:?}"
    );

    // Late-registered @font-face rules are also drained and ingested on prepare_frame -> flush.
    let late = FontFaceRule::new(
        "NanaMobileLateFlushFace",
        vec![FontFaceSource::url(font_data_url())],
    );
    assert_eq!(
        fixture.runtime.context_mut().register_font_faces(&[late]),
        1
    );
    fixture.runtime.prepare_frame(Instant::now()).unwrap();
    assert!(
        fixture
            .runtime
            .context_mut()
            .take_pending_font_faces()
            .is_empty(),
        "prepare_frame flush must drain late @font-face rules"
    );
    let late_families = nana_ui_headless::shaped_face_families("NanaMobileLateFlushFace", "A");
    assert!(
        late_families.iter().any(|f| f == "NanaMobileLateFlushFace"),
        "flush must ingest late @font-face rule into host font system; got {late_families:?}"
    );
}
