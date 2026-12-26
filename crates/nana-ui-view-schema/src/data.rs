/// The name a Rust field has in JS: `delay_ms` → `delayMs`.
pub fn camel(name: &str) -> String {
    let mut parts = name.split('_');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts.filter(|part| !part.is_empty()) {
        out.push_str(&part[..1].to_uppercase());
        out.push_str(&part[1..]);
    }
    out
}

/// Call `$callback!` with the field types a script writes as objects, and with
/// those whose JS form is their own:
///
/// ```text
/// objects {
///     crate_name::Struct { field: Type, … ; without field, … }
///     crate_name::Struct("short form" | required: Type, …) { field: Type, … }
/// }
/// by_hand {
///     crate_name::Type = "its form" "in TypeScript"
/// }
/// ```
///
/// A script may leave out what is in the braces. A struct without required
/// fields starts from its `Default`; one with them has a `Start` in
/// `nana-ui-script`'s `data.rs`, which also reads the short form. A type done
/// by hand has its `FromScript` there.
///
/// The script layer expands this into the conversions, and its build into the
/// declarations of `controls.d.ts`. An entry names every field of its struct:
/// one the framework adds ("missing field `x` in initializer of `Struct`")
/// goes into the braces, or after `without` when no script is to give it.
#[macro_export]
macro_rules! for_each_data_type {
    ($callback:path) => {
        $callback! {
            objects {
                nana_ui_core::DialogClosePolicy {
                    close_on_escape: bool, close_on_outside: bool, close_disabled: bool
                }
                nana_ui_core::TooltipConfig {
                    placement: nana_ui_core::TooltipPlacement, delay_ms: u64, gap: f32,
                    viewport_padding: f32, max_width: f32,
                    overlay_mount: nana_ui_core::OverlayMount
                }
                // Toggles are the columns of a tree that has them, which no
                // attribute adds; a node with `children` is a branch.
                nana_ui_core::TreeNode<Arc<str>>(id: Arc<str>) {
                    label: String, icon: Option<nana_ui_core::Icon>, disabled: bool,
                    expanded: bool, children: Vec<nana_ui_core::TreeNode<Arc<str>>>;
                    without branch, toggles, hidden_toggles
                }
                nana_ui_runtime::GpuViewPalette { background: [f32; 4], accent: [f32; 4] }
                // `content` is spans over the label, which no attribute writes.
                nana_ui_runtime::SelectOption("string" | value: Arc<str>) {
                    label: Arc<str>, hint: Option<Arc<str>>,
                    image: Option<nana_ui_runtime::TextureSlotName>, disabled: bool;
                    without content
                }
                nana_ui_widgets::MediaTransportIcons {
                    play: nana_ui_core::Icon, pause: nana_ui_core::Icon,
                    volume: nana_ui_core::Icon, volume_muted: nana_ui_core::Icon,
                    fullscreen: nana_ui_core::Icon, fullscreen_exit: nana_ui_core::Icon,
                    settings: nana_ui_core::Icon
                }
                nana_ui_widgets::RangeMarker("number" | value: f64) { label: Arc<str> }
                nana_ui_widgets::RangeTick("number" | value: f64) {
                    shape: nana_ui_widgets::RangeTickShape, filled: bool,
                    tone: Option<nana_ui_core::SemanticColorRole>, color: Option<[f32; 4]>
                }
                nana_ui_widgets::SizePreset("Size" | value: [f64; 2]) {
                    label: Arc<str>, disabled: bool
                }
            }
            by_hand {
                nana_ui_core::DialogSize =
                    r#""compact" | "default" | "medium" | "wide" | "workspace" | number | "#
                    r#"`${number}${"px" | "%" | "em" | "rem" | "vw" | "vh"}` | "#
                    "`min(${number}px, ${number}vw)`"
                nana_ui_core::Icon = "string"
                nana_ui_runtime::MediaTimeMapping =
                    "number | { origin?: number; inPoint?: number; rate?: number; "
                    "outPoint?: number | null }"
                nana_ui_runtime::MenuItemMark = r#""command" | { check: boolean } | { radio: boolean }"#
                nana_ui_runtime::ModalInitialFocus = r#""surface" | "first-action""#
                nana_ui_widgets::BreadcrumbItem = "string | { label: string; tone?: BreadcrumbTone; interactive?: boolean }"
                nana_ui_widgets::TreeSelection = "string | string[] | null"
            }
        }
    };
}

/// Call `$callback!` with the events a handler of a script gets something
/// from: `null` where an `Option` is `None`, and the other forms by hand.
///
/// ```text
/// objects {
///     crate_name::Event { field: Type, field: Type => |field| expression, … ; without field, … }
/// }
/// by_hand {
///     crate_name::Event = "its form" "in TypeScript"
/// }
/// ```
///
/// The expression is what the script gets where the field is no value of its
/// own. One done by hand has its `Payload` in `nana-ui-script`'s `data.rs`.
/// Entries name every field, as in [`for_each_data_type!`].
#[macro_export]
macro_rules! for_each_event_type {
    ($callback:path) => {
        $callback! {
            objects {
                nana_ui_runtime::DialogToggled { open: bool }
                nana_ui_runtime::NumberChanged { value: f64 }
                nana_ui_runtime::NumberSubmitted { value: f64 }
                nana_ui_runtime::RangeChanged { value: f64 }
                nana_ui_runtime::RangeInput { value: f64 }
                nana_ui_runtime::SelectChanged { value: Arc<str> }
                nana_ui_runtime::SelectToggled { open: bool }
                nana_ui_runtime::TextChanged {
                    value: nana_ui_runtime::TextValue => |value| value.to_string();
                    without selection
                }
                nana_ui_runtime::TextSubmitted { value: String }
                nana_ui_runtime::ToggleChanged { checked: bool }
                nana_ui_shell::PanelResized { width: f32 }
                nana_ui_widgets::BreadcrumbEvent { index: usize }
                // As an attribute takes it, and as the control's own text shows it.
                nana_ui_widgets::ColorChanged {
                    value: [f32; 4] => |value| nana_ui_widgets::format_hex(*value)
                }
                nana_ui_widgets::ColorSubmitted {
                    value: [f32; 4] => |value| nana_ui_widgets::format_hex(*value)
                }
                nana_ui_widgets::CurveChanged { point: Option<usize>, values: Vec<f64> }
                nana_ui_widgets::CurveInput { point: Option<usize>, values: Vec<f64> }
                nana_ui_widgets::RangeSpanChanged { low: f64, high: f64 }
                nana_ui_widgets::RangeSpanInput { low: f64, high: f64 }
                nana_ui_widgets::SizeFieldChanged { value: [f64; 2] }
                nana_ui_widgets::SizeFieldSubmitted { value: [f64; 2] }
            }
            by_hand {
                nana_ui_runtime::OverlayChanged = "{ open: boolean }"
                nana_ui_runtime::OverlayClosing = "null"
                nana_ui_runtime::ScrollChanged = "{ offset: { x: number; y: number } }"
                nana_ui_runtime::TabsEvent = r#"{ type: "select" | "reorder" | "close" | "transfer"; value: string }"#
                nana_ui_runtime::ThumbnailPick =
                    r#"{ type: "leave" } | { type: "hover"; x: number; y: number } | "#
                    r#"{ type: "press"; x: number; y: number; altKey: boolean; ctrlKey: boolean; "#
                    "metaKey: boolean; shiftKey: boolean }"
                nana_ui_widgets::MediaTransportEvent =
                    r#"{ type: "play-pause" | "seek-started" | "seek-ended" | "fullscreen" | "#
                    r#""menu-opened" | "menu-closed" } | { type: "seek"; position: number } | "#
                    r#"{ type: "volume"; volume: number } | { type: "mute"; muted: boolean }"#
                nana_ui_widgets::RangeSpanEntered = r#"{ thumb: "low" | "high"; value: number }"#
                nana_ui_widgets::TreeSelectionRequested =
                    r#"{ type: "press" | "move" | "toggle" | "select-all"; id: string; "#
                    "toggle: boolean; extend: boolean }"
            }
        }
    };
}
