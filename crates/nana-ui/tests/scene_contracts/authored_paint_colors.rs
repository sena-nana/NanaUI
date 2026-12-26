//! A colour written in an authoring space (`oklch()`, linear scRGB) reaches
//! the scene in that space on every slot that paints the node's own colour,
//! and on no slot whose colour the component chose itself.
//!
//! The gallery holds no wide-gamut colour, so no pixel baseline sees this:
//! a producer that resolves the node's colour to sRGB on the way keeps every
//! snapshot and loses the gamut, and moves text from the float path to the
//! 8-bit one.

use std::sync::{Arc, Mutex};

use nana_text::font::{FaceDescriptor, FallbackPolicy, FontSystem, GenericFamily, font_blob};
use nana_text::{NativeTextEngine, SharedTextEngine};
use nana_ui::RuntimeDocument;
use nana_ui::icons::Icons;
use nana_ui_core::{
    ColorOverrides, LengthSpec, PaintColor, SemanticColor, SemanticColorRole, StatusTone,
    ValidationIntent,
};
use nana_ui_runtime::{
    ActionMenuItem, Button, Card, Checkbox, ComponentView, DocumentId, EmptyState, FormField,
    IconGlyph, LabeledValue, LayoutViewport, LevelMeter, ListItem, MutationQueue,
    NanaTextEngineShaper, PathText, Progress, SegmentedOption, Select, SelectOption, Skeleton,
    Spinner, StableNodeId, Stack, StatusBadge, Switch, TextInput, ValidationMessage,
};
use nana_ui_scene::ScenePrimitiveKind;
use nana_ui_widgets::RangeField;

fn engine() -> SharedTextEngine {
    let mut policy = FallbackPolicy::empty();
    policy.set_generic(GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = FontSystem::with_policy(policy);
    fonts
        .register_bytes(
            font_blob(nana_ui_core::fonts::UI_FONT_REGULAR),
            &FaceDescriptor::default(),
        )
        .expect("the bundled UI face registers");
    Arc::new(Mutex::new(NativeTextEngine::new(fonts)))
}

fn viewport() -> LayoutViewport {
    LayoutViewport::new(400.0, 300.0)
}

/// The three colours an author gives a node.
#[derive(Clone, Copy)]
struct Authored {
    color: PaintColor,
    background: PaintColor,
    border: PaintColor,
}

/// Plain sRGB: the control every other set is read against.
const SRGB: Authored = Authored {
    color: PaintColor::srgb([0.11, 0.62, 0.33, 1.0]),
    background: PaintColor::srgb([0.71, 0.13, 0.27, 1.0]),
    border: PaintColor::srgb([0.19, 0.23, 0.83, 1.0]),
};

/// Authoring spaces, every colour inside the sRGB gamut.
const IN_GAMUT: Authored = Authored {
    color: PaintColor::Oklch {
        l: 0.65,
        c: 0.08,
        h: Some(150.0),
        alpha: 1.0,
    },
    background: PaintColor::LinearScRgb {
        channels: [0.25, 0.05, 0.4],
        alpha: 1.0,
    },
    border: PaintColor::Oklch {
        l: 0.5,
        c: 0.06,
        h: Some(30.0),
        alpha: 0.9,
    },
};

/// Authoring spaces, every colour outside it: wide gamut and HDR.
const OUT_OF_GAMUT: Authored = Authored {
    color: PaintColor::LinearScRgb {
        channels: [2.5, 1.2, -0.2],
        alpha: 1.0,
    },
    background: PaintColor::Oklch {
        l: 0.7,
        c: 0.35,
        h: Some(150.0),
        alpha: 1.0,
    },
    border: PaintColor::LinearScRgb {
        channels: [-0.3, 0.2, 1.8],
        alpha: 0.8,
    },
};

/// What a slot's colour is, said against what the author wrote.
trait Provenance {
    fn provenance(&self, authored: Authored) -> String;
}

impl Provenance for PaintColor {
    fn provenance(&self, authored: Authored) -> String {
        if *self == authored.color {
            "color".into()
        } else if *self == authored.background {
            "background".into()
        } else if *self == authored.border {
            "border".into()
        } else if matches!(self, PaintColor::Srgb { .. }) {
            "srgb".into()
        } else {
            format!("{self:?}")
        }
    }
}

impl Provenance for [f32; 4] {
    fn provenance(&self, authored: Authored) -> String {
        PaintColor::srgb(*self).provenance(authored)
    }
}

impl<T: Provenance> Provenance for Option<T> {
    fn provenance(&self, authored: Authored) -> String {
        self.as_ref()
            .map_or_else(|| "-".into(), |color| color.provenance(authored))
    }
}

impl<T: Provenance> Provenance for &T {
    fn provenance(&self, authored: Authored) -> String {
        (*self).provenance(authored)
    }
}

/// One line per primitive of `target`: its slot, its kind and where each of
/// its colours comes from.
fn provenance(runtime: &RuntimeDocument, target: StableNodeId, authored: Authored) -> Vec<String> {
    let mut lines = runtime
        .scene()
        .primitives()
        .filter(|primitive| primitive.node == target)
        .filter_map(|primitive| {
            let said = match &primitive.kind {
                ScenePrimitiveKind::Quad {
                    background,
                    border_color,
                    ..
                } => format!(
                    "quad fill={} border={}",
                    background.provenance(authored),
                    border_color.provenance(authored)
                ),
                ScenePrimitiveKind::QuadBatch {
                    background,
                    border_color,
                    ..
                } => format!(
                    "quads fill={} border={}",
                    background.provenance(authored),
                    border_color.provenance(authored)
                ),
                ScenePrimitiveKind::QuadColorBatch { border_color, .. } => {
                    format!("color-quads border={}", border_color.provenance(authored))
                }
                ScenePrimitiveKind::Text { color, .. } => {
                    format!("text {}", color.provenance(authored))
                }
                ScenePrimitiveKind::Icon { color, .. } => {
                    format!("icon {}", color.provenance(authored))
                }
                ScenePrimitiveKind::IconBatch { color, .. } => {
                    format!("icons {}", color.provenance(authored))
                }
                ScenePrimitiveKind::Spinner { color, .. } => {
                    format!("spinner {}", color.provenance(authored))
                }
                ScenePrimitiveKind::Stroke { color, .. } => {
                    format!("stroke {}", color.provenance(authored))
                }
                _ => return None,
            };
            Some((primitive.id.slot, format!("{} {said}", primitive.id.slot)))
        })
        .collect::<Vec<_>>();
    lines.sort();
    lines.into_iter().map(|(_, line)| line).collect()
}

/// `component` alone in a column, its node given `authored`'s colours over
/// whatever style it projected, laid out and extracted. `focus` moves the
/// keyboard focus onto it first.
fn painted<C: ComponentView>(
    component: C,
    authored: Authored,
    focus: bool,
    one_hue: Option<SemanticColor>,
) -> (RuntimeDocument, StableNodeId) {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let root = runtime
        .context_mut()
        .create_component(document, Stack::column(0.0))
        .unwrap();
    let entity = runtime
        .context_mut()
        .create_component(document, component)
        .unwrap();
    runtime.context_mut().append_child(root, entity).unwrap();
    let id = entity.stable_id();
    let mut shaper = NanaTextEngineShaper::new(engine());
    runtime.flush(viewport(), &mut shaper).unwrap();

    let mut style = runtime.context().world().node_style(id).unwrap().clone();
    {
        let colors = &mut style.layout_mut().paint_colors;
        colors.color = Some(authored.color);
        colors.background = Some(authored.background);
        colors.border = Some(authored.border);
    }
    if let Some(hue) = one_hue {
        let mut overrides = ColorOverrides::new();
        for role in ROLES {
            overrides.set(role, hue);
        }
        style.set_theme_colors(Some(overrides));
    }
    let mut queue = MutationQueue::new();
    queue.set_style(id, style);
    runtime.context_mut().commit_mutations(queue).unwrap();
    if focus {
        assert!(runtime.context_mut().focus_node(document, id).unwrap());
        assert_eq!(
            runtime.context().world().focus_visible(document),
            Some(id),
            "the focus is one the control shows"
        );
    }
    for _ in 0..3 {
        runtime.flush(viewport(), &mut shaper).unwrap();
    }
    (runtime, id)
}

fn slots<C: ComponentView>(component: C, authored: Authored, focus: bool) -> Vec<String> {
    let (runtime, id) = painted(component, authored, focus, None);
    provenance(&runtime, id, authored)
}

/// Every role a component picks a colour by.
const ROLES: [SemanticColorRole; 28] = [
    SemanticColorRole::Background,
    SemanticColorRole::Surface,
    SemanticColorRole::Subtle,
    SemanticColorRole::Raised,
    SemanticColorRole::Hover,
    SemanticColorRole::Active,
    SemanticColorRole::Selected,
    SemanticColorRole::Border,
    SemanticColorRole::BorderSoft,
    SemanticColorRole::BorderStrong,
    SemanticColorRole::Text,
    SemanticColorRole::Muted,
    SemanticColorRole::Faint,
    SemanticColorRole::Accent,
    SemanticColorRole::AccentStrong,
    SemanticColorRole::AccentSoft,
    SemanticColorRole::AccentSoftHover,
    SemanticColorRole::AccentOnSoft,
    SemanticColorRole::AccentText,
    SemanticColorRole::FocusSurface,
    SemanticColorRole::FocusBorder,
    SemanticColorRole::FocusText,
    SemanticColorRole::Highlight,
    SemanticColorRole::HighlightText,
    SemanticColorRole::Success,
    SemanticColorRole::Warning,
    SemanticColorRole::Danger,
    SemanticColorRole::OnMedia,
];

/// The slots of `component` in a theme of one hue, its text written in a
/// linear scRGB colour that projects onto exactly that hue: what the
/// component chose and what the author wrote are then the same sRGB value.
fn slots_in_one_hue<C: ComponentView>(component: C, focus: bool) -> Vec<String> {
    let twin = PaintColor::LinearScRgb {
        channels: [0.5, 0.3, 0.7],
        alpha: 1.0,
    };
    let [r, g, b, a] = twin.to_srgb();
    let authored = Authored {
        color: twin,
        ..SRGB
    };
    let (runtime, id) = painted(
        component,
        authored,
        focus,
        Some(SemanticColor::rgba(r, g, b, a)),
    );
    provenance(&runtime, id, authored)
}

/// `component` paints `expected` under the sRGB control, and under both
/// authoring-space sets says the same: a slot that carries the node's colour
/// carries it whatever space it was written in, and a slot whose colour the
/// component chose stays plain sRGB.
fn assert_slots<C: ComponentView + Clone>(component: C, focus: bool, expected: &[&str]) {
    assert_slots_in_space(component, focus, expected, expected);
}

/// As [`assert_slots`], for a component with a slot that does not keep the
/// authoring space: `in_space` is what the two wide sets paint.
fn assert_slots_in_space<C: ComponentView + Clone>(
    component: C,
    focus: bool,
    expected: &[&str],
    in_space: &[&str],
) {
    assert_eq!(slots(component.clone(), SRGB, focus), expected, "sRGB");
    assert_eq!(
        slots(component.clone(), IN_GAMUT, focus),
        in_space,
        "authoring spaces, inside the sRGB gamut"
    );
    assert_eq!(
        slots(component, OUT_OF_GAMUT, focus),
        in_space,
        "authoring spaces, outside the sRGB gamut"
    );
}

#[test]
fn a_button_keeps_its_label_glyph_spinner_and_surface_in_the_authored_space() {
    assert_slots(
        Button::new("Save"),
        false,
        &["0 quad fill=background border=border", "2 text color"],
    );
    assert_slots(
        Button::new("Save").icon(Icons::Add).loading(true),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 spinner color",
        ],
    );
    assert_slots(
        IconGlyph::new(Icons::Add),
        false,
        &["0 quad fill=background border=border", "3 icon color"],
    );
    assert_slots(
        SegmentedOption::new("One").icon(Icons::Add),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 icon color",
        ],
    );
}

/// The indicator box is the node's own fill and border; the mark inside it
/// is the recipe's foreground. The row itself paints neither colour, or it
/// would hide the box in a row of the same fill.
#[test]
fn a_checkbox_keeps_its_indicator_box_and_label_and_chooses_its_mark() {
    assert_slots(
        Checkbox::new("Agree", true),
        false,
        &[
            "0 quad fill=- border=-",
            "2 text color",
            "3 quad fill=background border=border",
            "4 text srgb",
        ],
    );
    assert_slots(
        Checkbox::new("Agree", false).indeterminate(true),
        false,
        &[
            "0 quad fill=- border=-",
            "2 text color",
            "3 quad fill=background border=border",
            "4 quad fill=srgb border=-",
        ],
    );
}

/// The label is the node's text colour; the hint, the track, the thumb and
/// the spinner are the palette's. The ring a focused switch draws is the
/// node's border colour.
#[test]
fn a_switch_keeps_its_label_and_focus_ring_and_chooses_its_track() {
    assert_slots(
        Switch::new("Wi-Fi", true).hint("On").loading(true),
        false,
        &[
            "0 quad fill=background border=-",
            "2 text color",
            "3 text srgb",
            "4 quad fill=srgb border=srgb",
            "5 quad fill=srgb border=-",
            "6 spinner srgb",
        ],
    );
    assert_slots(
        Switch::new("Wi-Fi", false),
        true,
        &[
            "0 quad fill=background border=-",
            "2 text color",
            "4 quad fill=srgb border=srgb",
            "5 quad fill=srgb border=-",
            "7 quad fill=- border=border",
        ],
    );
}

#[test]
fn a_text_field_keeps_its_text_and_root_surface_and_chooses_its_placeholder() {
    let field = &["0 quad fill=background border=border", "2 text color"];
    assert_slots(TextInput::new("Nana"), false, field);
    assert_slots(
        TextInput::new("").placeholder("Name"),
        false,
        &["0 quad fill=background border=border", "2 text srgb"],
    );
    // The caret is drawn in the resolved text colour: the one slot here that
    // follows the node's colour and not its space.
    assert_slots_in_space(
        TextInput::new("Nana"),
        true,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "4 quad fill=color border=-",
        ],
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "4 quad fill=srgb border=-",
        ],
    );
}

#[test]
fn a_range_keeps_the_node_colours_on_its_rail_fill_thumb_and_value() {
    assert_slots(
        RangeField::new(3.0, 0.0, 10.0, 1.0),
        false,
        &[
            "0 quad fill=background border=border",
            "3 quad fill=border border=-",
            "4 quad fill=background border=-",
            "5 quad fill=background border=border",
            // RANGE_VALUE_TEXT_SLOT
            "1048579 text color",
        ],
    );
    assert_slots(
        Progress::new(3.0, 10.0).label("Loading").cancellable(true),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 quad fill=background border=-",
            "4 quad fill=srgb border=-",
            "5 text color",
        ],
    );
    assert_slots(
        LevelMeter::new(0.5),
        false,
        &[
            "0 quad fill=background border=border",
            "3 quad fill=background border=-",
            "4 quad fill=srgb border=-",
        ],
    );
}

#[test]
fn rows_and_fields_keep_their_own_text_and_choose_their_secondary_text() {
    assert_slots(
        Select::new(Some("a")).options([
            SelectOption::new("a", "Alpha"),
            SelectOption::new("b", "Beta"),
        ]),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 quad fill=srgb border=-",
            "4 quad fill=srgb border=-",
            "5 quad fill=srgb border=-",
            "6 quad fill=srgb border=-",
        ],
    );
    assert_slots(
        PathText::new("/usr/local/bin/nana"),
        false,
        &["0 quad fill=background border=border", "2 text color"],
    );
    assert_slots(
        ListItem::new("Row").note("note").detail("detail"),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 text srgb",
            "4 text srgb",
        ],
    );
    assert_slots(
        ActionMenuItem::new("Copy")
            .hint("C")
            .leading(Icons::Add)
            .check(true),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 icon srgb",
            "4 text srgb",
            "7 text srgb",
        ],
    );
    assert_slots(
        Card::new().label("Title").loading(true),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 spinner srgb",
        ],
    );
    assert_slots(
        Spinner::new("Loading"),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text color",
            "3 spinner srgb",
        ],
    );
    assert_slots(
        Skeleton::new(LengthSpec::Px(80.0), 12.0),
        false,
        &["0 quad fill=background border=border"],
    );
}

/// Components whose text and marks are all the theme's: nothing but the
/// root surface follows the node.
#[test]
fn feedback_components_choose_every_colour_but_their_root_surface() {
    assert_slots(
        FormField::new("Name"),
        false,
        &["0 quad fill=background border=border", "2 text srgb"],
    );
    assert_slots(
        EmptyState::new("Nothing").icon(Icons::Add),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text srgb",
            "3 icon srgb",
        ],
    );
    assert_slots(
        LabeledValue::new("Name", "Value").hint("hint"),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text srgb",
            "3 text srgb",
            "4 text srgb",
        ],
    );
    assert_slots(
        ValidationMessage::new("Bad", ValidationIntent::Danger),
        false,
        &[
            "0 quad fill=background border=border",
            "2 text srgb",
            "3 quad fill=- border=srgb",
        ],
    );
    // A badge's surface is its tone's, not the node's.
    assert_slots(
        StatusBadge::new("Live", StatusTone::Success),
        false,
        &[
            "0 quad fill=srgb border=-",
            "2 text srgb",
            "3 quad fill=srgb border=-",
        ],
    );
}

/// A colour the component chose stays the component's when the author's
/// text colour happens to project onto the same sRGB value.
#[test]
fn a_component_colour_is_not_taken_for_the_authored_one_it_equals_in_srgb() {
    macro_rules! one_hue {
        ($component:expr, $focus:expr, $expected:expr) => {
            let expected: &[&str] = &$expected;
            assert_eq!(
                slots_in_one_hue($component, $focus),
                expected,
                "{}",
                stringify!($component)
            );
        };
    }
    one_hue!(
        Button::new("Save").icon(Icons::Add).loading(true),
        false,
        [
            "0 quad fill=background border=border",
            "2 text color",
            "3 spinner color",
        ]
    );
    one_hue!(
        Checkbox::new("Agree", true),
        false,
        [
            "0 quad fill=- border=-",
            "2 text color",
            "3 quad fill=background border=border",
            "4 text srgb",
        ]
    );
    one_hue!(
        Checkbox::new("Agree", false).indeterminate(true),
        false,
        [
            "0 quad fill=- border=-",
            "2 text color",
            "3 quad fill=background border=border",
            "4 quad fill=srgb border=-",
        ]
    );
    one_hue!(
        Switch::new("Wi-Fi", true).hint("On").loading(true),
        false,
        [
            "0 quad fill=background border=-",
            "2 text color",
            "3 text srgb",
            "4 quad fill=srgb border=srgb",
            "5 quad fill=srgb border=-",
            "6 spinner srgb",
        ]
    );
    one_hue!(
        TextInput::new("").placeholder("Name"),
        false,
        ["0 quad fill=background border=border", "2 text srgb"]
    );
    one_hue!(
        Progress::new(3.0, 10.0).label("Loading").cancellable(true),
        false,
        [
            "0 quad fill=background border=border",
            "2 text color",
            "3 quad fill=background border=-",
            "4 quad fill=srgb border=-",
            "5 text color",
        ]
    );
    one_hue!(
        LevelMeter::new(0.5),
        false,
        [
            "0 quad fill=background border=border",
            "3 quad fill=background border=-",
            "4 quad fill=srgb border=-",
        ]
    );
    one_hue!(
        ListItem::new("Row").note("note").detail("detail"),
        false,
        [
            "0 quad fill=background border=border",
            "2 text color",
            "3 text srgb",
            "4 text srgb",
        ]
    );
    one_hue!(
        ActionMenuItem::new("Copy")
            .hint("C")
            .leading(Icons::Add)
            .check(true),
        false,
        [
            "0 quad fill=background border=border",
            "2 text color",
            "3 icon srgb",
            "4 text srgb",
            "7 text srgb",
        ]
    );
    one_hue!(
        Card::new().label("Title").loading(true),
        false,
        [
            "0 quad fill=background border=border",
            "2 text color",
            "3 spinner srgb",
        ]
    );
    one_hue!(
        Spinner::new("Loading"),
        false,
        [
            "0 quad fill=background border=border",
            "2 text color",
            "3 spinner srgb",
        ]
    );
    one_hue!(
        FormField::new("Name"),
        false,
        ["0 quad fill=background border=border", "2 text srgb"]
    );
    one_hue!(
        EmptyState::new("Nothing").icon(Icons::Add),
        false,
        [
            "0 quad fill=background border=border",
            "2 text srgb",
            "3 icon srgb",
        ]
    );
    one_hue!(
        LabeledValue::new("Name", "Value").hint("hint"),
        false,
        [
            "0 quad fill=background border=border",
            "2 text srgb",
            "3 text srgb",
            "4 text srgb",
        ]
    );
    one_hue!(
        ValidationMessage::new("Bad", ValidationIntent::Danger),
        false,
        [
            "0 quad fill=background border=border",
            "2 text srgb",
            "3 quad fill=- border=srgb",
        ]
    );
    one_hue!(
        StatusBadge::new("Live", StatusTone::Success),
        false,
        [
            "0 quad fill=srgb border=-",
            "2 text srgb",
            "3 quad fill=srgb border=-",
        ]
    );
}
