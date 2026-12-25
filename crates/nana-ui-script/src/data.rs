//! JS values as the types control fields hold, and control events as JS
//! values. Every struct is taken apart whole and every enum matched, so what
//! the framework adds to one asks for its JS form here.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::{
    DialogClosePolicy, DialogSize, Icon, PaintColor, SelectionGesture, SelectionModifiers,
    SelectionState, SemanticColorRole, TooltipConfig, TreeNode,
};
use nana_ui_runtime::__framework::FieldText;
use nana_ui_runtime::{
    GpuViewPalette, InputModifiers, LengthSpec, MediaTimeMapping, MenuItemMark, ModalInitialFocus,
    OverlayChanged, OverlayClosing, SelectOption, TabsEvent, ThumbnailPick, ThumbnailPoint,
};
use nana_ui_widgets::{
    BreadcrumbItem, BreadcrumbTone, MediaTransportEvent, MediaTransportIcons, RangeMarker,
    RangeSpanThumb, RangeTick, SizePreset, TreeSelectionRequested, format_hex,
};

use crate::css::Css;
use crate::value::Value;

/// A Rust type read from a JS value: attributes that are not plain text, and
/// the properties of Rust components. Implement it for a type of your own to
/// take it as an object:
///
/// ```ignore
/// impl FromScript for Point {
///     fn from_script(value: &Value) -> Option<Self> {
///         let field = |name| f64::from_script(value.get(name));
///         Some(Self { x: field("x")?, y: field("y")? })
///     }
/// }
/// ```
///
/// `None` says that the value is none of the type's.
#[diagnostic::on_unimplemented(
    message = "a script cannot give a `{Self}`",
    label = "implement `nana_ui_script::bind::FromScript` for it"
)]
pub trait FromScript: Sized {
    fn from_script(value: &Value) -> Option<Self>;

    /// A list of them, where an item may mean something by its place.
    #[doc(hidden)]
    fn list_from_script(items: &[Value]) -> Option<Vec<Self>> {
        items.iter().map(Self::from_script).collect()
    }
}

// ---- Plain values ----

impl FromScript for Value {
    fn from_script(value: &Value) -> Option<Self> {
        Some(value.clone())
    }
}

impl FromScript for bool {
    fn from_script(value: &Value) -> Option<Self> {
        convert(value)
    }
}

macro_rules! plain {
    ($($ty:ty),*) => {$(
        impl FromScript for $ty {
            fn from_script(value: &Value) -> Option<Self> {
                (*value != Value::Null).then(|| convert(value)).flatten()
            }
        }
    )*};
}

plain!(String, Arc<str>, f32, f64, nana_ui_runtime::TextureSlotName);

macro_rules! integers {
    ($($ty:ty),*) => {$(
        impl FromScript for $ty {
            fn from_script(value: &Value) -> Option<Self> {
                let number = f64::from_script(value)?;
                let whole = number as $ty;
                (whole as f64 == number).then_some(whole)
            }
        }
    )*};
}

integers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl<T: FromScript> FromScript for Option<T> {
    /// `undefined` and `null` are `None`.
    fn from_script(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            value => T::from_script(value).map(Some),
        }
    }
}

impl<T: FromScript> FromScript for Vec<T> {
    fn from_script(value: &Value) -> Option<Self> {
        match value {
            Value::List(items) => T::list_from_script(items),
            _ => None,
        }
    }
}

impl<T: FromScript> FromScript for Arc<[T]> {
    fn from_script(value: &Value) -> Option<Self> {
        Vec::from_script(value).map(Into::into)
    }
}

fn cast<A: 'static, B: 'static>(value: A) -> Option<B> {
    let mut value = Some(value);
    let value: &mut dyn Any = &mut value;
    value.downcast_mut::<Option<B>>()?.take()
}

/// `value` as a field's type. The common types are taken as they are; the
/// rest read the text a template would hold.
pub(crate) fn convert<T: FieldText + 'static>(value: &Value) -> Option<T> {
    // A flag follows JS truthiness (`:disabled="list.length"`), but bare
    // `disabled` is on and the word `false` is off.
    let flag = match value {
        Value::Text(text) => &**text != "false",
        value => value.truthy(),
    };
    if let Some(flag) = cast(flag) {
        return Some(flag);
    }
    match value {
        // `undefined` and `null` are what empty text means.
        Value::Null => T::parse("").ok(),
        Value::Bool(value) => T::parse(&value.to_string()).ok(),
        Value::Number(value) => cast(*value)
            .or_else(|| cast(*value as f32))
            .or_else(|| T::parse(&value.to_string()).ok()),
        Value::Text(text) => cast(Arc::clone(text)).or_else(|| T::parse(text).ok()),
        Value::List(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items.iter() {
                parts.push(convert::<String>(item)?);
            }
            T::parse(&parts.join(",")).ok()
        }
        Value::Object(_) | Value::Bytes(_) => None,
    }
}

impl FromScript for LengthSpec {
    /// Logical pixels, or a percentage such as `"50%"`.
    fn from_script(value: &Value) -> Option<Self> {
        let percent = value
            .as_str()
            .and_then(|text| text.trim().strip_suffix('%'));
        match percent {
            Some(percent) => percent.trim().parse().ok().map(Self::Percent),
            None => f32::from_script(value).map(Self::Px),
        }
    }
}

impl FromScript for [f32; 4] {
    /// A CSS colour with its parts in `0..=1`: that is what the framework
    /// means by these four numbers.
    fn from_script(value: &Value) -> Option<Self> {
        match Css::read(value) {
            Css::Color(PaintColor::Srgb { rgba }) => Some(rgba),
            _ => None,
        }
    }
}

impl FromScript for [f64; 2] {
    /// `[width, height]`.
    fn from_script(value: &Value) -> Option<Self> {
        match value.items() {
            [a, b] => Some([f64::from_script(a)?, f64::from_script(b)?]),
            _ => None,
        }
    }
}

impl FromScript for SemanticColorRole {
    /// A role of the palette: `accent`, `border-soft`.
    fn from_script(value: &Value) -> Option<Self> {
        Self::from_token_name(value.as_str()?)
    }
}

thread_local! {
    /// What [`ScriptBuilder::icon`](crate::ScriptBuilder::icon) named.
    static ICONS: RefCell<HashMap<String, Icon>> = RefCell::default();
}

pub(crate) fn name_icon(name: &str, icon: Icon) {
    ICONS.with(|icons| icons.borrow_mut().insert(name.to_owned(), icon));
}

impl FromScript for Icon {
    /// A name of the application's, then of the framework's.
    fn from_script(value: &Value) -> Option<Self> {
        let name = value.as_str()?;
        let named = ICONS.with(|icons| icons.borrow().get(name).copied());
        named.or_else(|| Self::parse_name(name))
    }
}

// ---- Words ----

macro_rules! words {
    ($($krate:ident::$ty:ident { $($variant:ident),* })*) => {$(
        impl FromScript for $krate::$ty {
            fn from_script(value: &Value) -> Option<Self> {
                const ALL: &[(&str, $krate::$ty)] =
                    &[$((stringify!($variant), $krate::$ty::$variant)),*];
                const _: fn($krate::$ty) = |value| match value {
                    $($krate::$ty::$variant)|* => {}
                };
                let word = value.as_str()?;
                let same = |name: &str| {
                    let word = word.bytes().filter(|byte| *byte != b'-');
                    word.map(|byte| byte.to_ascii_lowercase())
                        .eq(name.bytes().map(|byte| byte.to_ascii_lowercase()))
                };
                ALL.iter().find(|(name, _)| same(name)).map(|(_, value)| *value)
            }
        }
    )*};
}

nana_ui_view_schema::for_each_word_type!(words);

impl FromScript for DialogSize {
    /// A preset's name, or a width: logical pixels, a CSS length, or
    /// `min(560px, 92vw)`.
    fn from_script(value: &Value) -> Option<Self> {
        const _: fn(DialogSize) = |size| match size {
            DialogSize::Compact
            | DialogSize::Default
            | DialogSize::Medium
            | DialogSize::Wide
            | DialogSize::Workspace
            | DialogSize::Width(_)
            | DialogSize::Capped { .. } => {}
        };
        let text = match value {
            Value::Number(width) => return Some(Self::Width(LengthSpec::Px(*width as f32))),
            value => value.as_str()?,
        };
        Some(match text {
            "compact" => Self::Compact,
            "default" => Self::Default,
            "medium" => Self::Medium,
            "wide" => Self::Wide,
            "workspace" => Self::Workspace,
            _ => match text
                .strip_prefix("min(")
                .and_then(|of| of.strip_suffix(')'))
            {
                Some(of) => {
                    let (px, share) = of.split_once(',')?;
                    Self::capped(in_unit(px, "px")?, in_unit(share, "vw")?)
                }
                None => match Css::read(value) {
                    Css::Length { spec, .. } => Self::Width(spec),
                    _ => return None,
                },
            },
        })
    }
}

/// The number before `unit`.
fn in_unit(text: &str, unit: &str) -> Option<f32> {
    text.trim().strip_suffix(unit)?.parse().ok()
}

impl FromScript for ModalInitialFocus {
    /// `"surface"` or `"first-action"`.
    fn from_script(value: &Value) -> Option<Self> {
        const _: fn(ModalInitialFocus) = |focus| match focus {
            ModalInitialFocus::Surface | ModalInitialFocus::FirstAction => {}
            // A node, which a script has no name for.
            ModalInitialFocus::Target(_) => {}
        };
        match value.as_str()? {
            "surface" => Some(Self::Surface),
            "first-action" => Some(Self::FirstAction),
            _ => None,
        }
    }
}

impl FromScript for MenuItemMark {
    /// `"command"`, `{ check: on }` or `{ radio: on }`.
    fn from_script(value: &Value) -> Option<Self> {
        const _: fn(MenuItemMark) = |mark| match mark {
            MenuItemMark::Command | MenuItemMark::Check(_) | MenuItemMark::Radio(_) => {}
        };
        match value {
            Value::Text(word) => (&**word == "command").then_some(Self::Command),
            Value::Object(fields) => match &**fields {
                [(kind, on)] if &**kind == "check" => Some(Self::Check(on.truthy())),
                [(kind, on)] if &**kind == "radio" => Some(Self::Radio(on.truthy())),
                _ => None,
            },
            _ => None,
        }
    }
}

// ---- Objects ----

/// Whether `js` is `rust` in camel case: `delayMs` for `delay_ms`.
fn is_camel(js: &str, rust: &str) -> bool {
    let mut js = js.bytes();
    let mut upper = false;
    for byte in rust.bytes() {
        if byte == b'_' {
            upper = true;
            continue;
        }
        let wanted = if upper {
            byte.to_ascii_uppercase()
        } else {
            byte
        };
        upper = false;
        if js.next() != Some(wanted) {
            return false;
        }
    }
    js.next().is_none()
}

/// The field `name` of an object, `otherwise` when it has none.
fn field<T: FromScript>(object: &Value, name: &str, otherwise: T) -> Option<T> {
    let Value::Object(fields) = object else {
        return None;
    };
    match fields.iter().find(|(key, _)| is_camel(key, name)) {
        None | Some((_, Value::Null)) => Some(otherwise),
        Some((_, value)) => T::from_script(value),
    }
}

/// Structs a script gives the fields of that it changes: the others keep
/// their defaults.
macro_rules! settings {
    ($($ty:ident { $($field:ident),* })*) => {$(
        impl FromScript for $ty {
            fn from_script(value: &Value) -> Option<Self> {
                let Self { $($field),* } = Self::default();
                Some(Self { $($field: field(value, stringify!($field), $field)?),* })
            }
        }
    )*};
}

settings! {
    DialogClosePolicy { close_on_escape, close_on_outside, close_disabled }
    GpuViewPalette { background, accent }
    MediaTransportIcons { play, pause, volume, volume_muted, fullscreen, fullscreen_exit, settings }
    TooltipConfig { placement, delay_ms, gap, viewport_padding, max_width, overlay_mount }
}

impl FromScript for SelectOption {
    /// `{ value, label?, hint?, image?, disabled? }`, or a string.
    fn from_script(item: &Value) -> Option<Self> {
        if let Some(text) = item.as_str() {
            return Some(Self::new(text, text));
        }
        let value: Arc<str> = convert(item.get("value"))?;
        Some(Self {
            label: field(item, "label", Arc::clone(&value))?,
            hint: field(item, "hint", None)?,
            image: field(item, "image", None)?,
            disabled: field(item, "disabled", false)?,
            // Spans over the label, which no attribute writes.
            content: None,
            value,
        })
    }
}

impl FromScript for TreeNode<Arc<str>> {
    /// `{ id, label?, icon?, disabled?, expanded?, children? }`. A node with
    /// `children` opens and closes, also while they are empty.
    fn from_script(node: &Value) -> Option<Self> {
        let id = Arc::<str>::from_script(node.get("id"))?;
        let children: Option<Vec<Self>> = field(node, "children", None)?;
        Some(Self {
            label: field(node, "label", id.to_string())?,
            icon: field(node, "icon", None)?,
            branch: children.is_some(),
            expanded: field(node, "expanded", false)?,
            disabled: field(node, "disabled", false)?,
            // States of toggle columns, which no attribute adds to a tree.
            toggles: Vec::new(),
            hidden_toggles: 0,
            children: children.unwrap_or_default(),
            id,
        })
    }
}

impl FromScript for Arc<SelectionState<Arc<str>>> {
    /// A key or nothing where one item is selected at a time, a list of keys
    /// where any number is. The last of a list is where the keyboard is.
    fn from_script(value: &Value) -> Option<Self> {
        let Value::List(keys) = value else {
            let mut one = SelectionState::single();
            if let Some(key) = Option::<Arc<str>>::from_script(value)? {
                one.select_only(key);
            }
            return Some(one.into());
        };
        let keys = Vec::<Arc<str>>::from_script(&Value::List(Arc::clone(keys)))?;
        let mut many = SelectionState::multiple();
        if let Some(last) = keys.last() {
            many.select_only(Arc::clone(last));
        }
        many.set_selection(keys);
        Some(many.into())
    }
}

/// `{ label, tone?, interactive? }` or a string, with the tone of its place.
fn breadcrumb(item: &Value, tone: BreadcrumbTone) -> Option<BreadcrumbItem> {
    if let Value::Text(label) = item {
        return Some(BreadcrumbItem::new(Arc::clone(label)).tone(tone));
    }
    Some(BreadcrumbItem {
        label: Arc::from_script(item.get("label"))?,
        tone: field(item, "tone", tone)?,
        interactive: field(item, "interactive", false)?,
    })
}

impl FromScript for BreadcrumbItem {
    fn from_script(item: &Value) -> Option<Self> {
        breadcrumb(item, BreadcrumbTone::Current)
    }

    /// The last of a path is where it stands.
    fn list_from_script(items: &[Value]) -> Option<Vec<Self>> {
        let Some((last, parents)) = items.split_last() else {
            return Some(Vec::new());
        };
        let parents = parents.iter();
        let parents = parents.map(|item| breadcrumb(item, BreadcrumbTone::Parent));
        parents.chain([Self::from_script(last)]).collect()
    }
}

impl FromScript for SizePreset {
    /// `{ value: [width, height], label?, disabled? }`, or `[width, height]`.
    fn from_script(preset: &Value) -> Option<Self> {
        let (value, label, disabled) = match preset {
            Value::List(_) => (<[f64; 2]>::from_script(preset)?, None, false),
            preset => (
                <[f64; 2]>::from_script(preset.get("value"))?,
                field(preset, "label", None)?,
                field(preset, "disabled", false)?,
            ),
        };
        let label = label.unwrap_or_else(|| format!("{} × {}", value[0], value[1]).into());
        Some(Self {
            label,
            value,
            disabled,
        })
    }
}

impl FromScript for RangeTick {
    /// `{ value, shape?, filled?, tone?, color? }`, or a number.
    fn from_script(tick: &Value) -> Option<Self> {
        if let Value::Number(value) = tick {
            return Some(Self::new(*value));
        }
        let Self {
            value,
            shape,
            filled,
            tone,
            color,
        } = Self::new(f64::from_script(tick.get("value"))?);
        Some(Self {
            value,
            shape: field(tick, "shape", shape)?,
            filled: field(tick, "filled", filled)?,
            tone: field(tick, "tone", tone)?,
            color: field(tick, "color", color)?,
        })
    }
}

impl FromScript for RangeMarker {
    /// `{ value, label? }`, or a number.
    fn from_script(marker: &Value) -> Option<Self> {
        if let Value::Number(value) = marker {
            return Some(Self::new(*value, ""));
        }
        Some(Self {
            value: f64::from_script(marker.get("value"))?,
            label: field(marker, "label", "".into())?,
        })
    }
}

impl FromScript for MediaTimeMapping {
    /// Seconds: `{ inPoint?, origin?, rate?, outPoint? }`, or a number to
    /// hold the resource at.
    fn from_script(value: &Value) -> Option<Self> {
        if let Value::Number(held) = value {
            return Some(Self::held(*held));
        }
        let Self {
            origin,
            in_point,
            rate,
            out_point,
        } = Self::new(Duration::ZERO, 0.0);
        let origin = field(value, "origin", origin.as_secs_f64())?;
        Some(Self {
            origin: Duration::try_from_secs_f64(origin).ok()?,
            in_point: field(value, "in_point", in_point)?,
            rate: field(value, "rate", rate)?,
            out_point: field(value, "out_point", out_point)?,
        })
    }
}

// ---- Events into values ----

/// An event as the object a handler gets.
pub trait Payload: 'static {
    fn payload(&self) -> Value;
}

/// `without` names the fields that mean nothing to a script.
macro_rules! payloads {
    ($($krate:ident::$event:ident {
        $($field:ident $(=> |$value:ident| $as:expr)?),* $(; without $($skipped:ident),*)?
    })*) => {$(
        impl Payload for $krate::$event {
            fn payload(&self) -> Value {
                let Self { $($field,)* $($($skipped: _,)*)? } = self;
                Value::object([$((
                    stringify!($field),
                    payloads!(@field $field $(, $value, $as)?),
                )),*])
            }
        }
    )*};
    (@field $field:ident) => { Value::from($field.clone()) };
    (@field $field:ident, $value:ident, $as:expr) => {{
        let $value = $field;
        Value::from($as)
    }};
}

payloads! {
    nana_ui_runtime::DialogToggled { open }
    nana_ui_runtime::NumberChanged { value }
    nana_ui_runtime::NumberSubmitted { value }
    nana_ui_runtime::RangeChanged { value }
    nana_ui_runtime::RangeInput { value }
    nana_ui_runtime::ScrollChanged {
        offset => |offset| Value::object([("x", offset.x.into()), ("y", offset.y.into())])
    }
    nana_ui_runtime::SelectChanged { value }
    nana_ui_runtime::SelectToggled { open }
    nana_ui_runtime::TextChanged { value => |value| value.to_string(); without selection }
    nana_ui_runtime::TextSubmitted { value }
    nana_ui_runtime::ToggleChanged { checked }
    nana_ui_shell::PanelResized { width }
    nana_ui_widgets::BreadcrumbEvent { index }
    // As `FromScript` reads it, and as the control's own text shows it.
    nana_ui_widgets::ColorChanged { value => |value| format_hex(*value) }
    nana_ui_widgets::ColorSubmitted { value => |value| format_hex(*value) }
    nana_ui_widgets::CurveChanged { point, values }
    nana_ui_widgets::CurveInput { point, values }
    nana_ui_widgets::RangeSpanChanged { low, high }
    nana_ui_widgets::RangeSpanEntered {
        thumb => |thumb| match thumb {
            RangeSpanThumb::Low => "low",
            RangeSpanThumb::High => "high",
        },
        value
    }
    nana_ui_widgets::RangeSpanInput { low, high }
    nana_ui_widgets::SizeFieldChanged { value }
    nana_ui_widgets::SizeFieldSubmitted { value }
}

/// An event that is one of several, which its `type` tells apart.
fn tagged<const N: usize>(kind: &str, fields: [(&str, Value); N]) -> Value {
    Value::object([("type", kind.into())].into_iter().chain(fields))
}

impl Payload for TabsEvent {
    /// `value` is the tab.
    fn payload(&self) -> Value {
        let (kind, value) = match self {
            Self::Select(value) => ("select", value),
            Self::Reorder { value, .. } => ("reorder", value),
            Self::Close(value) => ("close", value),
            Self::Transfer { value, .. } => ("transfer", value),
        };
        tagged(kind, [("value", Arc::clone(value).into())])
    }
}

impl Payload for TreeSelectionRequested {
    /// `toggle` and `extend` are what Ctrl and Shift mean to a selection.
    fn payload(&self) -> Value {
        let Self { id, gesture } = self;
        let (kind, SelectionModifiers { toggle, extend }) = match gesture {
            SelectionGesture::Press(modifiers) => ("press", *modifiers),
            SelectionGesture::Move(modifiers) => ("move", *modifiers),
            SelectionGesture::Toggle => ("toggle", SelectionModifiers::TOGGLE),
            SelectionGesture::SelectAll => ("select-all", SelectionModifiers::NONE),
        };
        let fields = [
            ("id", Arc::clone(id).into()),
            ("toggle", toggle.into()),
            ("extend", extend.into()),
        ];
        tagged(kind, fields)
    }
}

impl Payload for MediaTransportEvent {
    fn payload(&self) -> Value {
        match *self {
            Self::PlayPause => tagged("play-pause", []),
            Self::Seek(position) => tagged("seek", [("position", position.into())]),
            Self::SeekStarted => tagged("seek-started", []),
            Self::SeekEnded => tagged("seek-ended", []),
            Self::Volume(volume) => tagged("volume", [("volume", volume.into())]),
            Self::Fullscreen => tagged("fullscreen", []),
            Self::Mute(muted) => tagged("mute", [("muted", muted.into())]),
            Self::MenuOpened => tagged("menu-opened", []),
            Self::MenuClosed => tagged("menu-closed", []),
        }
    }
}

impl Payload for ThumbnailPick {
    /// `x` and `y` are shares of the picture; the keys are named as in the
    /// DOM.
    fn payload(&self) -> Value {
        match *self {
            Self::Hover(None) => tagged("leave", []),
            Self::Hover(Some(ThumbnailPoint { x, y })) => {
                tagged("hover", [("x", x.into()), ("y", y.into())])
            }
            Self::Press {
                point: ThumbnailPoint { x, y },
                modifiers:
                    InputModifiers {
                        alt,
                        control,
                        meta,
                        shift,
                    },
            } => tagged(
                "press",
                [
                    ("x", x.into()),
                    ("y", y.into()),
                    ("altKey", alt.into()),
                    ("ctrlKey", control.into()),
                    ("metaKey", meta.into()),
                    ("shiftKey", shift.into()),
                ],
            ),
        }
    }
}

impl Payload for OverlayChanged {
    /// A host shows one overlay at a time: whether it does is what there is
    /// to know without its node.
    fn payload(&self) -> Value {
        let Self { active } = self;
        Value::object([("open", active.is_some().into())])
    }
}

impl Payload for OverlayClosing {
    /// Nothing: the one that was open closes.
    fn payload(&self) -> Value {
        let Self { root: _ } = self;
        Value::Null
    }
}

#[cfg(test)]
mod tests {
    use nana_ui_core::{OverlayMount, TooltipPlacement};
    use nana_ui_runtime::{AccessibilityRole, StableNodeId};
    use nana_ui_widgets::RangeTickShape;

    use super::*;

    fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
        Value::object(fields)
    }

    fn read<T: FromScript>(value: impl Into<Value>) -> Option<T> {
        T::from_script(&value.into())
    }

    #[test]
    fn an_object_changes_the_fields_it_names() {
        let config = object([("placement", "top".into()), ("delayMs", 100.0.into())]);
        let config: TooltipConfig = read(config).unwrap();
        assert_eq!(config.placement, TooltipPlacement::Top);
        assert_eq!(config.delay_ms, 100);
        assert_eq!(config.max_width, TooltipConfig::default().max_width);
        assert_eq!(config.overlay_mount, OverlayMount::NearestModal);
        // A wrong value is refused, not left out.
        assert!(read::<TooltipConfig>(object([("delayMs", "soon".into())])).is_none());
        assert!(read::<TooltipConfig>("top").is_none());
        let policy = object([("closeOnOutside", false.into())]);
        let policy: DialogClosePolicy = read(policy).unwrap();
        assert!(policy.close_on_escape && !policy.close_on_outside && !policy.close_disabled);
        assert!(!is_camel("delay_ms", "delay_ms") && !is_camel("delayM", "delay_ms"));
    }

    #[test]
    fn a_tree_is_nested_objects() {
        let leaf = object([("id", 7.0.into()), ("disabled", true.into())]);
        let root = object([
            ("id", "src".into()),
            ("label", "Source".into()),
            ("icon", "info".into()),
            ("expanded", true.into()),
            ("children", Value::list([leaf])),
        ]);
        let empty = object([("id", "new".into()), ("children", Value::list([]))]);
        let nodes: Vec<TreeNode<Arc<str>>> = read(Value::list([root, empty])).unwrap();
        assert!(nodes[0].branch && nodes[0].expanded && nodes[0].icon.is_some());
        assert_eq!(nodes[0].label, "Source");
        let leaf = &nodes[0].children[0];
        assert_eq!((&*leaf.id, &*leaf.label), ("7", "7"));
        assert!(leaf.disabled && !leaf.branch);
        assert!(nodes[1].branch && nodes[1].children.is_empty());
        let nameless = Value::list([object([("label", "x".into())])]);
        assert!(read::<Vec<TreeNode<Arc<str>>>>(nameless).is_none());
    }

    #[test]
    fn a_selection_is_one_key_or_a_list() {
        type Selection = Arc<SelectionState<Arc<str>>>;
        use nana_ui_core::SelectionMode;
        let one: Selection = read("a").unwrap();
        assert_eq!(one.mode(), SelectionMode::Single);
        assert!(one.is_selected(&"a".into()) && one.current().is_some());
        let none: Selection = read(Value::Null).unwrap();
        assert!(none.is_empty() && none.current().is_none());
        let many: Selection = read(Value::list(["a".into(), "b".into()])).unwrap();
        assert_eq!((many.mode(), many.len()), (SelectionMode::Multiple, 2));
        assert_eq!(many.current().map(|key| &**key), Some("b"));
        let nothing: Selection = read(Value::list([])).unwrap();
        assert_eq!(nothing.mode(), SelectionMode::Multiple);
    }

    #[test]
    fn a_path_stands_at_its_last_part() {
        let link = object([("label", "Docs".into()), ("interactive", true.into())]);
        let path = Value::list(["Home".into(), link, "Page".into()]);
        let path: Vec<BreadcrumbItem> = read(path).unwrap();
        let tones: Vec<_> = path.iter().map(|item| item.tone).collect();
        use BreadcrumbTone::{Current, Parent};
        assert_eq!(tones, [Parent, Parent, Current]);
        let interactive: Vec<_> = path.iter().map(|item| item.interactive).collect();
        assert_eq!(interactive, [false, true, false]);
    }

    #[test]
    fn a_colour_goes_out_as_it_came_in() {
        for text in ["#1a2b3c", "#1a2b3c80"] {
            let value = read::<[f32; 4]>(text).unwrap();
            let changed = nana_ui_widgets::ColorChanged { value }.payload();
            assert_eq!(changed.get("value").as_str(), Some(text));
        }
        assert_eq!(read::<[f32; 4]>("rgb(255 0 0)"), Some([1.0, 0.0, 0.0, 1.0]));
        assert!(read::<[f32; 4]>("reddish").is_none());
    }

    #[test]
    fn short_forms_stand_for_the_plain_case() {
        let size = || Value::from([1920.0, 1080.0]);
        let presets: Vec<SizePreset> = read(Value::list([
            size(),
            object([("value", size()), ("label", "HD".into())]),
        ]))
        .unwrap();
        assert_eq!(&*presets[0].label, "1920 × 1080");
        assert_eq!(
            (&*presets[1].label, presets[1].value),
            ("HD", [1920.0, 1080.0])
        );
        let ticks: Arc<[RangeTick]> = read(Value::list([
            0.5.into(),
            object([
                ("value", 1.0.into()),
                ("shape", "dot".into()),
                ("tone", "accent".into()),
                ("color", "#fff".into()),
            ]),
        ]))
        .unwrap();
        assert_eq!(ticks[0], RangeTick::new(0.5));
        assert_eq!(ticks[1].shape, RangeTickShape::Dot);
        assert_eq!(ticks[1].tone, Some(SemanticColorRole::Accent));
        assert_eq!(ticks[1].color, Some([1.0; 4]));
        let marker: RangeMarker = read(object([("value", 3.0.into())])).unwrap();
        assert_eq!(marker, RangeMarker::new(3.0, ""));
        assert_eq!(
            read::<MediaTimeMapping>(2.5),
            Some(MediaTimeMapping::held(2.5))
        );
        let slow = object([("inPoint", 4.0.into()), ("rate", 0.5.into())]);
        let slow: MediaTimeMapping = read(slow).unwrap();
        assert_eq!(slow.media_time(Duration::from_secs(2)), 5.0);
        assert!(read::<MediaTimeMapping>(object([("origin", (-1.0).into())])).is_none());
    }

    #[test]
    fn marks_words_and_roles() {
        assert_eq!(read("command"), Some(MenuItemMark::Command));
        let mark = read(object([("check", true.into())]));
        assert_eq!(mark, Some(MenuItemMark::Check(true)));
        let mark = read(object([("radio", false.into())]));
        assert_eq!(mark, Some(MenuItemMark::Radio(false)));
        assert_eq!(read("wide"), Some(DialogSize::Wide));
        let width = |spec| Some(DialogSize::Width(spec));
        assert_eq!(read(560.0), width(LengthSpec::Px(560.0)));
        assert_eq!(read("50%"), width(LengthSpec::Percent(50.0)));
        let capped = Some(DialogSize::capped(560.0, 92.0));
        assert_eq!(read("min(560px, 92vw)"), capped);
        assert!(read::<DialogSize>("huge").is_none());
        assert_eq!(read("first-action"), Some(ModalInitialFocus::FirstAction));
        assert_eq!(read("list-item"), Some(AccessibilityRole::ListItem));
        // As ARIA writes it.
        assert_eq!(read("listitem"), Some(AccessibilityRole::ListItem));
        assert!(read::<AccessibilityRole>("widget").is_none());
    }

    #[test]
    fn an_event_that_is_one_of_several_says_which() {
        let all_of = |event: &dyn Payload| event.payload();
        let press = TreeSelectionRequested {
            id: "a".into(),
            gesture: SelectionGesture::Press(SelectionModifiers::EXTEND),
        };
        assert_eq!(
            all_of(&press),
            object([
                ("type", "press".into()),
                ("id", "a".into()),
                ("toggle", false.into()),
                ("extend", true.into()),
            ])
        );
        assert_eq!(
            all_of(&MediaTransportEvent::Seek(1.5)),
            object([("type", "seek".into()), ("position", 1.5.into())])
        );
        let point = ThumbnailPoint { x: 0.25, y: 0.5 };
        let pick = all_of(&ThumbnailPick::Press {
            point,
            modifiers: InputModifiers {
                shift: true,
                ..InputModifiers::default()
            },
        });
        assert_eq!(pick.get("x").as_f64(), Some(0.25));
        assert_eq!(pick.get("shiftKey"), &Value::Bool(true));
        assert_eq!(pick.get("ctrlKey"), &Value::Bool(false));
        assert_eq!(
            all_of(&ThumbnailPick::Hover(None)),
            object([("type", "leave".into())])
        );
        let root = StableNodeId::new(1).unwrap();
        let shown = all_of(&OverlayChanged { active: Some(root) });
        assert_eq!(shown, object([("open", true.into())]));
        assert_eq!(all_of(&OverlayClosing { root }), Value::Null);
    }
}
