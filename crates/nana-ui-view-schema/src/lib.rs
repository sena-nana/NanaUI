//! The one description of the built-in controls the declarative view layer
//! knows by name: their template tag, the element function a template calls
//! and its arguments, their bindable fields, `v-model` and events.
//!
//! `nana-ui-runtime` expands it into typed setters, `model` and event
//! methods; `nana-ui-view-codegen` (behind `view!` and the `.vue` compiler)
//! into the tags and attributes it accepts, so a misspelled attribute is a
//! template error at its line, and a control added here gains both at once.
//!
//! [`for_each_control!`] calls back a macro with the table (`for_each_runtime_core_control!`,
//! `for_each_widget_control!`, and `for_each_shell_control!` expose the three crate subsets separately):
//!
//! ```text
//! Tag => element_function(argument: kind, …) [children, extended] for RustType {
//!     field: FieldType = write,
//!     …
//! }
//! [on { on_event_name: EventType, … }]        // handlers take no argument
//! [with { on_event_name: EventType, … }]      // handlers take `&EventType`
//! [model field: FieldType => EventType |event| value_from_event]
//! ;
//! ```
//!
//! `write` says how a value lands in the component:
//!
//! - `set`: the field of that name;
//! - `name`: the field of that name, which is also the control's accessible
//!   name and its only one: a template that leaves it out is warned;
//! - `text_state`: the edited text, replaced only when it differs, so an
//!   edit echoed back keeps the caret;
//! - `assign`: a number field's value through `assign`; a new value puts the
//!   caret after it, as a field built at that value has it. While the user
//!   holds an uncommitted draft the draft stays and only the committed number
//!   moves, so cancelling the draft shows the application's latest value;
//! - `clamp`: a range's value, held inside its range (a value the data does
//!   not have yet, or a non-finite one, lands on the minimum);
//! - `minimum` / `maximum`: one end of a range or a range span. The value is
//!   held between the ends again from what was last written, so the ends and
//!   the value land on the same field in whatever order they arrive;
//! - `span_low` / `span_high`: one thumb of a range span, held inside its
//!   range and pushing the other thumb along instead of crossing it, so the
//!   order two bindings land in does not change the pair;
//! - `span`: both thumbs of a range span as `(low, high)`, in order whichever
//!   way they arrive;
//! - `curve`: a curve's heights, each held inside `0 ..= 1` on its step
//!   grid; their number is the number of points;
//! - `builder`: through the component's builder method of the same name,
//!   which keeps what it derives (a colour's hue, saturation and value);
//! - `tab`: the chosen tab, which also takes the strip's focus;
//! - `check`: a menu row's on/off mark, `true` ticked; it takes the place of
//!   the row's `mark`;
//! - `resource`: an image's host texture slot, ready while it names one.
//!
//! An argument's kind is `text` (a string: the attribute, or the element's
//! one text child), `f32` / `f64` (a number attribute, literals typed) or
//! `expr` (any Rust expression, such as an icon). A `text` argument is also
//! the field of the same name.
//!
//! [`for_each_word_type!`] is the list of field types a script writes as words,
//! [`for_each_data_type!`] of those it writes otherwise, and
//! [`for_each_event_type!`] of the events it hears.

mod data;
mod words;

pub use data::camel;

#[doc(hidden)]
#[macro_export]
macro_rules! __dispatch_table {
    (only, $callback:path, $next:path, $($items:tt)*) => {
        $callback! { $($items)* }
    };
    (chain, $callback:path, $next:path, $($items:tt)*) => {
        $next! { @append $callback, $($items)* }
    };
}

/// Call `$callback!` with the core runtime control table (`nana-ui-runtime`, including `Tabs` and `StatusDot`).
#[macro_export]
macro_rules! for_each_runtime_core_control {
    ($callback:path) => {
        $crate::for_each_runtime_core_control! { @mode only, $callback, $crate::for_each_runtime_core_control }
    };
    (@chain $callback:path, $next:path) => {
        $crate::for_each_runtime_core_control! { @mode chain, $callback, $next }
    };
    (@mode $mode:ident, $callback:path, $next:path) => {
        $crate::__dispatch_table! { $mode, $callback, $next,
            Text => text(value: text) for Text {
                content: InlineContent = inline,
                value: String = set,
                decorative: bool = set,
            };
            Button => button(label: text) for Button {
                content: InlineContent = inline,
                label: String = set,
                accessible_name: String = set,
                icon: Option<Icon> = set,
                disabled: bool = set,
                loading: bool = set,
                kind: ButtonKind = set,
                has_popup: bool = set,
            }
            on { on_activate: Activate };
            Checkbox => checkbox(label: text) for Checkbox {
                label: String = set,
                accessible_name: Option<Arc<str>> = set,
                checked: bool = set,
                indeterminate: bool = set,
                disabled: bool = set,
            }
            with { on_change: ToggleChanged }
            model checked: bool => ToggleChanged |event| event.checked;
            Switch => switch(label: text) for Switch {
                label: String = set,
                accessible_name: Option<Arc<str>> = set,
                accessible_description: Option<Arc<str>> = set,
                checked: bool = set,
                disabled: bool = set,
                loading: bool = set,
            }
            with { on_change: ToggleChanged }
            model checked: bool => ToggleChanged |event| event.checked;
            TextInput => text_input() for TextInput {
                value: String = text_state,
                character_counter: Option<usize> = set,
                label: Option<Arc<str>> = name,
                accessible_description: Option<Arc<str>> = set,
                placeholder: Arc<str> = set,
                disabled: bool = set,
                read_only: bool = set,
                secure: bool = set,
                invalid: bool = set,
                blur_on_submit: bool = set,
                focus_and_select_on_mount: bool = set,
            }
            with { on_input: TextChanged, on_submit: TextSubmitted }
            model value: String => TextChanged |event| event.value.to_string();
            TextArea => text_area() for TextArea {
                value: String = text_state,
                label: Option<Arc<str>> = name,
                accessible_description: Option<Arc<str>> = set,
                placeholder: Arc<str> = set,
                disabled: bool = set,
                read_only: bool = set,
                character_counter: Option<usize> = set,
                submit_on_enter: bool = set,
            }
            with { on_input: TextChanged, on_submit: TextSubmitted }
            model value: String => TextChanged |event| event.value.to_string();
            Select => select() for Select {
                value: Option<Arc<str>> = set,
                options: Vec<SelectOption> = set,
                label: Option<Arc<str>> = set,
                accessible_description: Option<Arc<str>> = set,
                placeholder: Option<Arc<str>> = set,
                disabled: bool = set,
                loading: bool = set,
                fit_options: bool = set,
            }
            with { on_change: SelectChanged, on_toggle: SelectToggled }
            model value: Option<Arc<str>> => SelectChanged |event| Some(event.value.clone());
            ListItem => list_item(label: text) for ListItem {
                inline_content: InlineContent = inline,
                label: String = set,
                accessible_name: String = set,
                note: String = set,
                detail: String = set,
                tooltip: Option<Arc<str>> = tooltip_text,
                selected: bool = set,
                disabled: bool = set,
                read_only: bool = set,
                role: ListItemRole = set,
                has_popup: bool = set,
                keep_tools: bool = set,
            }
            on { on_activate: Activate };
            Progress => progress(max: f64) for Progress {
                value: f64 = set,
                label: Option<Arc<str>> = name,
                indeterminate: bool = set,
                thickness: Option<f32> = set,
                track: Option<SemanticColorRole> = set,
                fill: Option<SemanticColorRole> = set,
                value_motion: Option<MotionRole> = set,
            };
            Spinner => spinner() for Spinner {
                label: Arc<str> = set,
            };
            Divider => divider() for Divider {};
            Thumbnail => thumbnail() for Thumbnail {
                resource: TextureSlotName = resource,
                fit: ContentFit = set,
                aspect: f32 = set,
                label: Arc<str> = set,
                decorative: bool = set,
                pickable: bool = set,
                intrinsic_size: Option<(u32, u32)> = set,
            }
            with { on_pick: ThumbnailPick };
            Avatar => avatar(size: f32) for Avatar {
                resource: TextureSlotName = set,
                size: f32 = set,
                label: Arc<str> = set,
            };
            Texture => texture() for GpuTextureView {
                resource: TextureSlotName = set,
                opacity: f32 = set,
                corner_radius: f32 = set,
            };
            Icon => icon(icon: expr) for IconGlyph {
                icon: Icon = set,
                size: f32 = builder,
                decorative: bool = set,
            };
            IconButton => icon_button(icon: expr, label: text) for IconButton {
                icon: Icon = set,
                label: Arc<str> = set,
                tooltip: Option<Arc<str>> = tooltip_text,
                compact: bool = set,
                selected: bool = set,
                disabled: bool = set,
                has_popup: bool = set,
            }
            on { on_activate: Activate };
            StatusBadge => status_badge(label: text) for StatusBadge {
                label: Arc<str> = set,
                tone: StatusTone = set,
                compact: bool = set,
            };
            StatusDot => status_dot() for StatusDot {
                tone: StatusTone = set,
                size: Option<f32> = set,
                label: Option<Arc<str>> = set,
            };
            EmptyState => empty_state(title: text) for EmptyState {
                title: Arc<str> = set,
                message: Option<Arc<str>> = set,
                icon: Option<Icon> = set,
                compact: bool = set,
            };
            PathText => path_text(value: text) for PathText {
                value: Arc<str> = set,
            };
            LabeledValue => labeled_value(label: text) for LabeledValue {
                value_is_path: bool = set,
                label: Arc<str> = set,
                value: Arc<str> = set,
                compact: bool = set,
            };
            Tabs => tabs() for Tabs {
                selected: Arc<str> = tab,
                label: Option<Arc<str>> = set,
            }
            with { on_change: TabsEvent };
            ActionMenuItem => action_menu_item(label: text) for ActionMenuItem {
                content: InlineContent = inline,
                label: Arc<str> = set,
                accessible_name: Arc<str> = set,
                hint: Option<Arc<str>> = set,
                mark: MenuItemMark = set,
                checked: bool = check,
                keep_open: bool = set,
                leading_image: Option<TextureSlotName> = set,
                disabled: bool = set,
                danger: bool = set,
                active: bool = set,
            }
            on { on_activate: Activate };
            Card => card() [children, extended] for Card {
                title: Option<Arc<str>> = set,
                accessible_name: Option<Arc<str>> = set,
                accessible_role: Option<AccessibilityRole> = set,
                kind: CardKind = set,
                loading: bool = set,
            };
            ScrollView => scroll_view() [children, extended] for ScrollView {
                axes: ScrollAxes = set,
                label: Option<Arc<str>> = set,
                scrollbars: Option<ScrollbarVisibility> = set,
                follow_end: bool = set,
                wheel_cross_axis: bool = set,
            }
            with { on_scroll: ScrollChanged };
            ValidationMessage => validation_message(message: text) [extended] for ValidationMessage {
                message: Arc<str> = set,
                intent: ValidationIntent = set,
                compact: bool = set,
            };
            Skeleton => skeleton(width: expr, height: f32) [extended] for Skeleton {};
            Tooltip => tooltip(label: text) [extended] for Tooltip {
                label: Arc<str> = set,
                config: TooltipConfig = set,
            };
            List => list() [children, extended] for List {
                label: Option<Arc<str>> = set,
                multiselectable: bool = set,
            }
            with { on_select: ListSelectionRequested };
            Toolbar => toolbar() [children, extended] for Toolbar {
                label: Option<Arc<str>> = set,
                chrome: bool = set,
            };
            ToolGroup => tool_group() [children, extended] for ToolGroup {
                label: Option<Arc<str>> = set,
                orientation: SelectionOrientation = set,
                mode: ToolGroupMode = set,
            };
            InteractiveCard => interactive_card() [children, extended] for InteractiveCard {
                selected: bool = set,
                disabled: bool = set,
            }
            on { on_activate: Activate };
            FormField => form_field(label: text) [children, extended] for FormField {
                label: Arc<str> = set,
                hint: Option<Arc<str>> = set,
                error: Option<Arc<str>> = set,
                size: ControlSize = set,
            };
            StatusBar => status_bar() [children, extended] for StatusBar {
                label: Option<Arc<str>> = set,
                chrome: bool = set,
            };
            GpuView => gpu_view(slot_id: u64) [extended] for GpuView {
                mode: GpuViewMode = set,
                generation: u64 = set,
                version: u64 = set,
                palette: GpuViewPalette = set,
                seed: f32 = set,
            };
            Dialog => dialog(title: text) [children, extended] for Dialog {
                title: Arc<str> = set,
                description: Option<Arc<str>> = set,
                size: DialogSize = set,
                danger: bool = set,
                close_policy: DialogClosePolicy = set,
                initial_focus: ModalInitialFocus = set,
                surface_painter: Option<NodePainter> = set,
            }
            on { on_close: DialogCloseRequested }
            with { on_toggle: DialogToggled };
            Drawer => drawer(title: text) [children, extended] for Drawer {
                title: Arc<str> = set,
                description: Option<Arc<str>> = set,
                side: DrawerSide = set,
            };
            LevelMeter => level_meter() [extended] for LevelMeter {
                value: f32 = set,
                tone: StatusTone = set,
            };
            OverlayHost => overlay_host() [children, extended] for OverlayHost {}
            with { on_overlay_change: OverlayChanged, on_overlay_closing: OverlayClosing };
        }
    };
}

/// Call `$callback!` with the widget control table (`nana-ui-widgets`).
#[macro_export]
macro_rules! for_each_widget_control {
    ($callback:path) => {
        $crate::for_each_widget_control! { @emit $callback, }
    };
    (@append $callback:path, $($prefix:tt)*) => {
        $crate::for_each_widget_control! { @chain_shell $callback, $($prefix)* }
    };
    (@emit $callback:path, $($prefix:tt)*) => {
        $callback! {
            $($prefix)*
            Slider => slider(min: f64, max: f64, step: f64) for RangeField {
                value: f64 = clamp,
                minimum: f64 = minimum,
                maximum: f64 = maximum,
                indicator: Option<f64> = set,
                ticks: Arc<[RangeTick]> = set,
                label: Option<Arc<str>> = name,
                show_label: bool = set,
                accessible_name: Option<Arc<str>> = set,
                accessible_description: Option<Arc<str>> = set,
                unit: Option<Arc<str>> = set,
                default_value: Option<f64> = set,
                value_thumb: bool = set,
                show_bounds: bool = set,
                disabled: bool = set,
            }
            with { on_input: RangeInput, on_change: RangeChanged }
            model value: f64 => RangeInput |event| event.value;
            RangeSpan => range_span(min: f64, max: f64, step: f64) for RangeSpanField {
                low: f64 = span_low,
                high: f64 = span_high,
                span: (f64, f64) = span,
                minimum: f64 = minimum,
                maximum: f64 = maximum,
                indicator: Option<f64> = set,
                label: Option<Arc<str>> = set,
                low_label: Option<Arc<str>> = set,
                high_label: Option<Arc<str>> = set,
                orientation: RangeSpanOrientation = set,
                disabled: bool = set,
                value_thumbs: bool = set,
            }
            with { on_input: RangeSpanInput, on_change: RangeSpanChanged, on_enter: RangeSpanEntered }
            model span: (f64, f64) => RangeSpanInput |event| (event.low, event.high);
            Curve => curve(step: f64) for CurveField {
                values: Vec<f64> = curve,
                ends: Option<(f64, f64)> = set,
                label: Option<Arc<str>> = set,
                point_labels: Vec<Arc<str>> = set,
                disabled: bool = set,
            }
            with { on_input: CurveInput, on_change: CurveChanged }
            model values: Vec<f64> => CurveInput |event| event.values.clone();
            NumberInput => number_input() for NumberInput {
                value: f64 = assign,
                label: Option<Arc<str>> = name,
                placeholder: Arc<str> = set,
                unit: Option<Arc<str>> = set,
                disabled: bool = set,
                read_only: bool = set,
                invalid: bool = set,
                steppers: bool = set,
            }
            with { on_change: NumberChanged, on_submit: NumberSubmitted }
            model value: f64 => NumberChanged |event| event.value;
            Chip => chip(label: text) for Chip {
                content: InlineContent = inline,
                label: Arc<str> = set,
                accessible_name: Option<Arc<str>> = set,
                selected: bool = set,
                disabled: bool = set,
            }
            on { on_activate: Activate };
            TreeView => tree_view() for TreeView {
                nodes: Vec<TreeNode<Arc<str>>> = set,
                selection: TreeSelection = set,
                label: Option<Arc<str>> = set,
            }
            with { on_select: TreeSelectionRequested };
            SizeField => size_field() for SizeField {
                value: [f64; 2] = builder,
                presets: Vec<SizePreset> = set,
                label: Option<Arc<str>> = set,
                width_label: Option<Arc<str>> = set,
                height_label: Option<Arc<str>> = set,
                presets_label: Option<Arc<str>> = set,
                disabled: bool = set,
                invalid: bool = set,
            }
            with { on_change: SizeFieldChanged, on_submit: SizeFieldSubmitted };
            ColorField => color_field() for ColorField {
                value: [f32; 4] = color_value,
                label: Option<Arc<str>> = set,
                disabled: bool = set,
                eyedropper: bool = set,
                inline: bool = set,
            }
            with { on_change: ColorChanged, on_submit: ColorSubmitted };
            Breadcrumb => breadcrumb() [extended] for Breadcrumb {
                items: Vec<BreadcrumbItem> = set,
            }
            with { on_select: BreadcrumbEvent };
            Video => video() [extended] for Video {
                resource: TextureSlotName = set,
                opacity: f32 = set,
                corner_radius: f32 = set,
                fit: ContentFit = set,
                pointer_events: bool = set,
                autoplay: bool = set,
                loop_: bool = set,
                muted: bool = set,
                media_time: Option<MediaTimeMapping> = set,
            };
            MediaTransportBar => media_transport_bar() [extended] for MediaTransportBar {
                playing: bool = set,
                live: bool = set,
                fullscreen: bool = set,
                muted: bool = set,
                disabled: bool = set,
                seekable: bool = set,
                position: f64 = set,
                duration: f64 = set,
                markers: Arc<[RangeMarker]> = set,
                volume: f64 = set,
                density: MediaTransportDensity = set,
                placement: MediaTransportPlacement = set,
                show_play: Option<bool> = set,
                show_settings: Option<bool> = set,
                show_fullscreen: Option<bool> = set,
                auto_hide: bool = set,
                icons: MediaTransportIcons = set,
                play_label: Option<Arc<str>> = set,
                pause_label: Option<Arc<str>> = set,
                volume_label: Option<Arc<str>> = set,
                mute_label: Option<Arc<str>> = set,
                unmute_label: Option<Arc<str>> = set,
                settings_label: Option<Arc<str>> = set,
                fullscreen_label: Option<Arc<str>> = set,
                fullscreen_exit_label: Option<Arc<str>> = set,
            }
            with { on_action: MediaTransportEvent };
        }
    };
    (@chain_shell $callback:path, $($prefix:tt)*) => {
        $crate::for_each_shell_control! {
            @append $callback,
            $($prefix)*
            Slider => slider(min: f64, max: f64, step: f64) for RangeField {
                value: f64 = clamp,
                minimum: f64 = minimum,
                maximum: f64 = maximum,
                indicator: Option<f64> = set,
                ticks: Arc<[RangeTick]> = set,
                label: Option<Arc<str>> = name,
                show_label: bool = set,
                accessible_name: Option<Arc<str>> = set,
                accessible_description: Option<Arc<str>> = set,
                unit: Option<Arc<str>> = set,
                default_value: Option<f64> = set,
                value_thumb: bool = set,
                show_bounds: bool = set,
                disabled: bool = set,
            }
            with { on_input: RangeInput, on_change: RangeChanged }
            model value: f64 => RangeInput |event| event.value;
            RangeSpan => range_span(min: f64, max: f64, step: f64) for RangeSpanField {
                low: f64 = span_low,
                high: f64 = span_high,
                span: (f64, f64) = span,
                minimum: f64 = minimum,
                maximum: f64 = maximum,
                indicator: Option<f64> = set,
                label: Option<Arc<str>> = set,
                low_label: Option<Arc<str>> = set,
                high_label: Option<Arc<str>> = set,
                orientation: RangeSpanOrientation = set,
                disabled: bool = set,
                value_thumbs: bool = set,
            }
            with { on_input: RangeSpanInput, on_change: RangeSpanChanged, on_enter: RangeSpanEntered }
            model span: (f64, f64) => RangeSpanInput |event| (event.low, event.high);
            Curve => curve(step: f64) for CurveField {
                values: Vec<f64> = curve,
                ends: Option<(f64, f64)> = set,
                label: Option<Arc<str>> = set,
                point_labels: Vec<Arc<str>> = set,
                disabled: bool = set,
            }
            with { on_input: CurveInput, on_change: CurveChanged }
            model values: Vec<f64> => CurveInput |event| event.values.clone();
            NumberInput => number_input() for NumberInput {
                value: f64 = assign,
                label: Option<Arc<str>> = name,
                placeholder: Arc<str> = set,
                unit: Option<Arc<str>> = set,
                disabled: bool = set,
                read_only: bool = set,
                invalid: bool = set,
                steppers: bool = set,
            }
            with { on_change: NumberChanged, on_submit: NumberSubmitted }
            model value: f64 => NumberChanged |event| event.value;
            Chip => chip(label: text) for Chip {
                content: InlineContent = inline,
                label: Arc<str> = set,
                accessible_name: Option<Arc<str>> = set,
                selected: bool = set,
                disabled: bool = set,
            }
            on { on_activate: Activate };
            TreeView => tree_view() for TreeView {
                nodes: Vec<TreeNode<Arc<str>>> = set,
                selection: TreeSelection = set,
                label: Option<Arc<str>> = set,
            }
            with { on_select: TreeSelectionRequested };
            SizeField => size_field() for SizeField {
                value: [f64; 2] = builder,
                presets: Vec<SizePreset> = set,
                label: Option<Arc<str>> = set,
                width_label: Option<Arc<str>> = set,
                height_label: Option<Arc<str>> = set,
                presets_label: Option<Arc<str>> = set,
                disabled: bool = set,
                invalid: bool = set,
            }
            with { on_change: SizeFieldChanged, on_submit: SizeFieldSubmitted };
            ColorField => color_field() for ColorField {
                value: [f32; 4] = color_value,
                label: Option<Arc<str>> = set,
                disabled: bool = set,
                eyedropper: bool = set,
                inline: bool = set,
            }
            with { on_change: ColorChanged, on_submit: ColorSubmitted };
            Breadcrumb => breadcrumb() [extended] for Breadcrumb {
                items: Vec<BreadcrumbItem> = set,
            }
            with { on_select: BreadcrumbEvent };
            Video => video() [extended] for Video {
                resource: TextureSlotName = set,
                opacity: f32 = set,
                corner_radius: f32 = set,
                fit: ContentFit = set,
                pointer_events: bool = set,
                autoplay: bool = set,
                loop_: bool = set,
                muted: bool = set,
                media_time: Option<MediaTimeMapping> = set,
            };
            MediaTransportBar => media_transport_bar() [extended] for MediaTransportBar {
                playing: bool = set,
                live: bool = set,
                fullscreen: bool = set,
                muted: bool = set,
                disabled: bool = set,
                seekable: bool = set,
                position: f64 = set,
                duration: f64 = set,
                markers: Arc<[RangeMarker]> = set,
                volume: f64 = set,
                density: MediaTransportDensity = set,
                placement: MediaTransportPlacement = set,
                show_play: Option<bool> = set,
                show_settings: Option<bool> = set,
                show_fullscreen: Option<bool> = set,
                auto_hide: bool = set,
                icons: MediaTransportIcons = set,
                play_label: Option<Arc<str>> = set,
                pause_label: Option<Arc<str>> = set,
                volume_label: Option<Arc<str>> = set,
                mute_label: Option<Arc<str>> = set,
                unmute_label: Option<Arc<str>> = set,
                settings_label: Option<Arc<str>> = set,
                fullscreen_label: Option<Arc<str>> = set,
                fullscreen_exit_label: Option<Arc<str>> = set,
            }
            with { on_action: MediaTransportEvent };
        }
    };
}

/// Call `$callback!` with the shell control table (`nana-ui-shell`).
#[macro_export]
macro_rules! for_each_shell_control {
    ($callback:path) => {
        $crate::for_each_shell_control! { @append $callback, }
    };
    (@append $callback:path, $($prefix:tt)*) => {
        $callback! {
            $($prefix)*
            Panel => panel(label: text) [children, extended] for Panel {
                label: Arc<str> = set,
                kind: CardKind = set,
                edge: PanelEdge = set,
                resize_bounds: Option<(f32, f32)> = set,
                close_on_escape: bool = set,
                focus_on_open: bool = set,
            }
            with { on_resize: PanelResized };
            SettingsCard => settings_card(title: text) [children, extended] for SettingsCard {
                title: Arc<str> = set,
                hint_placement: Option<HintPlacement> = set,
                raised: bool = set,
            };
            SettingsGroup => settings_group() [children, extended] for SettingsGroup {
                hint_placement: Option<HintPlacement> = set,
            };
            SidebarRow => sidebar_row(label: text) [extended] for SidebarRow {
                label: Arc<str> = set,
                depth: u16 = set,
                size: ControlSize = set,
                gap: f32 = set,
                state: SidebarRowState = set,
                tone: SidebarRowTone = set,
                disclosure: Option<bool> = set,
                tools_rest: RowToolsRest = set,
                keep_tools: bool = set,
                tools_presence: RowToolsPresence = set,
            };
            AppTitleBar => app_title_bar(title: text) [extended] for AppTitleBar {
                title: Arc<str> = set,
                drag_enabled: bool = set,
                center_width: f32 = set,
                native_controls: bool = set,
                show_window_controls: bool = set,
                maximized: bool = set,
            };
        }
    };
}

/// Call `$callback!` with the complete control table (runtime core + widgets + shell); see the crate docs.
#[macro_export]
macro_rules! for_each_control {
    ($callback:path) => {
        $crate::for_each_runtime_core_control! { @chain $callback, $crate::for_each_widget_control }
    };
}
