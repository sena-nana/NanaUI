//! Retained terminal grid. Hosts supply parsed cells and own the PTY.

use std::sync::Arc;

use nana_ui_core::{
    LengthSpec, LineHeightSpec, OverflowSpec, PositionSpec, SemanticColorRole, TextDecorationLine,
    ThemeAppearance,
};
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FrameworkError, InteractionState, LayoutBox, MutationQueue, NodeKind, NodeStyle, StableNodeId,
    Text, UiWorld,
};

/// Theme-aware 16-color ANSI + xterm-256 terminal color palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalPalette {
    pub ansi16: [[f32; 4]; 16],
}

impl TerminalPalette {
    /// Returns the built-in ANSI 16 palette tuned for `appearance`.
    pub const fn for_appearance(appearance: ThemeAppearance) -> Self {
        match appearance {
            ThemeAppearance::Light => Self {
                ansi16: [
                    [0.10, 0.11, 0.14, 1.0],
                    [0.76, 0.16, 0.14, 1.0],
                    [0.08, 0.46, 0.22, 1.0],
                    [0.56, 0.36, 0.02, 1.0],
                    [0.05, 0.39, 0.78, 1.0],
                    [0.54, 0.19, 0.68, 1.0],
                    [0.04, 0.44, 0.54, 1.0],
                    [0.32, 0.35, 0.41, 1.0],
                    [0.38, 0.42, 0.48, 1.0],
                    [0.69, 0.12, 0.12, 1.0],
                    [0.06, 0.40, 0.18, 1.0],
                    [0.48, 0.30, 0.00, 1.0],
                    [0.03, 0.31, 0.67, 1.0],
                    [0.44, 0.15, 0.58, 1.0],
                    [0.02, 0.36, 0.46, 1.0],
                    [0.12, 0.14, 0.18, 1.0],
                ],
            },
            ThemeAppearance::Dark | ThemeAppearance::Custom => Self {
                ansi16: [
                    [0.15, 0.16, 0.19, 1.0],
                    [0.88, 0.35, 0.35, 1.0],
                    [0.34, 0.78, 0.48, 1.0],
                    [0.89, 0.72, 0.30, 1.0],
                    [0.35, 0.62, 0.94, 1.0],
                    [0.76, 0.46, 0.88, 1.0],
                    [0.30, 0.78, 0.82, 1.0],
                    [0.84, 0.86, 0.90, 1.0],
                    [0.46, 0.49, 0.54, 1.0],
                    [0.96, 0.48, 0.48, 1.0],
                    [0.48, 0.88, 0.59, 1.0],
                    [0.96, 0.84, 0.44, 1.0],
                    [0.52, 0.75, 0.98, 1.0],
                    [0.87, 0.62, 0.96, 1.0],
                    [0.48, 0.89, 0.92, 1.0],
                    [0.97, 0.98, 0.99, 1.0],
                ],
            },
        }
    }

    /// Resolves a base ANSI color index (`0..=7`) with optional `bright` flag.
    pub const fn basic(&self, index: u8, bright: bool) -> [f32; 4] {
        let idx = (index & 0x07) as usize + if bright { 8 } else { 0 };
        self.ansi16[idx]
    }

    /// Resolves an xterm-256 indexed color (`0..=255`).
    pub fn indexed(&self, code: u8) -> [f32; 4] {
        match code {
            0..=15 => self.ansi16[usize::from(code)],
            16..=231 => {
                let v = code - 16;
                let r = v / 36;
                let g = (v % 36) / 6;
                let b = v % 6;
                let scale = |c: u8| {
                    if c == 0 {
                        0.0
                    } else {
                        (55.0 + f32::from(c) * 40.0) / 255.0
                    }
                };
                [scale(r), scale(g), scale(b), 1.0]
            }
            232..=255 => {
                let gray = (8.0 + f32::from(code - 232) * 10.0) / 255.0;
                [gray, gray, gray, 1.0]
            }
        }
    }

    /// Converts 8-bit sRGB channels to normalized `[r, g, b, 1.0]`.
    pub fn rgb(r: u8, g: u8, b: u8) -> [f32; 4] {
        [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            1.0,
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalCell {
    pub text: Arc<str>,
    /// Zero is the continuation of a wide cell; otherwise one or two columns.
    pub width: u8,
    pub foreground: Option<[f32; 4]>,
    pub background: Option<[f32; 4]>,
    pub bold: bool,
    pub underline: bool,
    pub dim: bool,
    pub italic: bool,
    pub inverse: bool,
}

impl Default for TerminalCell {
    fn default() -> Self {
        Self {
            text: Arc::from(" "),
            width: 1,
            foreground: None,
            background: None,
            bold: false,
            underline: false,
            dim: false,
            italic: false,
            inverse: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerminalPosition {
    pub row: u16,
    pub column: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalCursorShape {
    Block,
    Bar,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalCursor {
    pub position: TerminalPosition,
    pub shape: TerminalCursorShape,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalScreen {
    pub columns: u16,
    pub rows: u16,
    pub cells: Arc<[TerminalCell]>,
    pub cursor: Option<TerminalCursor>,
    pub application_cursor: bool,
    pub bracketed_paste: bool,
}

pub const MAX_TERMINAL_CELLS: usize = 2_000_000;

impl TerminalScreen {
    pub fn blank(columns: u16, rows: u16) -> Self {
        Self {
            columns,
            rows,
            cells: if usize::from(columns) * usize::from(rows) <= MAX_TERMINAL_CELLS {
                vec![TerminalCell::default(); usize::from(columns) * usize::from(rows)].into()
            } else {
                Arc::from([])
            },
            cursor: None,
            application_cursor: false,
            bracketed_paste: false,
        }
    }

    fn valid(&self) -> bool {
        self.columns > 0
            && self.rows > 0
            && self.cells.len() <= MAX_TERMINAL_CELLS
            && self.cells.len() == usize::from(self.columns) * usize::from(self.rows)
            && self
                .cells
                .iter()
                .all(|cell| cell.width <= 2 && cell.text.len() <= 256)
    }

    fn index(&self, position: TerminalPosition) -> usize {
        usize::from(position.row.min(self.rows.saturating_sub(1))) * usize::from(self.columns)
            + usize::from(position.column.min(self.columns.saturating_sub(1)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSelection {
    pub anchor: TerminalPosition,
    pub focus: TerminalPosition,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TerminalEvent {
    Input(Vec<u8>),
    Resize { columns: u16, rows: u16 },
    SelectionChanged(Option<TerminalSelection>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalView {
    pub screen: TerminalScreen,
    pub selection: Option<TerminalSelection>,
    pub cell_width: f32,
    pub cell_height: f32,
    pub font_size: f32,
    pub font_family: String,
    pub disabled: bool,
    pub read_only: bool,
    pub style: NodeStyle,
    preedit: String,
    dragging: Option<u64>,
    viewport: Option<(u16, u16)>,
}

impl TerminalView {
    pub const CELL_WIDTH: f32 = nana_ui_core::space::MD;
    pub const CELL_HEIGHT: f32 = nana_ui_core::TypographyTokens::DEFAULT.line_tall;
    pub const FONT_SIZE: f32 = nana_ui_core::TypographyTokens::DEFAULT.section;

    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn new(screen: TerminalScreen) -> Self {
        let mut style = NodeStyle::default().surface(SemanticColorRole::Surface);
        let layout = Arc::make_mut(&mut style.layout);
        layout.position = PositionSpec::Relative;
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.flex_grow = Some(1.0);
        layout.flex_shrink = Some(1.0);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        Self {
            screen,
            selection: None,
            cell_width: Self::CELL_WIDTH,
            cell_height: Self::CELL_HEIGHT,
            font_size: Self::FONT_SIZE,
            font_family: "Cascadia Mono".to_owned(),
            disabled: false,
            read_only: false,
            style,
            preedit: String::new(),
            dragging: None,
            viewport: None,
        }
    }

    pub fn selected_text(&self) -> String {
        if !self.screen.valid() {
            return String::new();
        }
        let Some(selection) = self.selection else {
            return String::new();
        };
        let (start, end) = self.selection_indices(selection);
        let mut output = String::new();
        for index in start..=end {
            if index > start && index % usize::from(self.screen.columns) == 0 {
                while output.ends_with(' ') {
                    output.pop();
                }
                output.push('\n');
            }
            if let Some(cell) = self.screen.cells.get(index).filter(|cell| cell.width > 0) {
                output.push_str(&cell.text);
            }
        }
        output
    }

    fn selection_indices(&self, selection: TerminalSelection) -> (usize, usize) {
        let mut a = self.screen.index(selection.anchor);
        let mut b = self.screen.index(selection.focus);
        if self.screen.cells.get(a).is_some_and(|cell| cell.width == 0) {
            a = a.saturating_sub(1);
        }
        if self.screen.cells.get(b).is_some_and(|cell| cell.width == 0) {
            b = b.saturating_sub(1);
        }
        (a.min(b), a.max(b))
    }

    fn position_at(&self, bounds: LayoutBox, x: f32, y: f32) -> TerminalPosition {
        TerminalPosition {
            row: (((y - bounds.y).max(0.0) / self.cell_height.max(1.0)) as u16)
                .min(self.screen.rows.saturating_sub(1)),
            column: (((x - bounds.x).max(0.0) / self.cell_width.max(1.0)) as u16)
                .min(self.screen.columns.saturating_sub(1)),
        }
    }
}

static TERMINAL_PRE_CAPTURE: nana_ui_runtime::__framework::PreCapturePointerHook =
    nana_ui_runtime::__framework::PreCapturePointerHook {
        rank: 0,
        skip_activation_click: false,
        handle: |cx, doc, target, ptr, phase, x, y, _, _| {
            TerminalView::pointer(cx, doc, target, ptr, phase, x, y)
        },
    };

static TERMINAL_INPUT_SURFACE: nana_ui_runtime::__framework::CustomInputSurfaceOps =
    nana_ui_runtime::__framework::CustomInputSurfaceOps {
        rank: 1,
        text_input_key: Some(|cx, document| {
            if !TerminalView::accepts_input(cx, document) {
                return None;
            }
            let terminal = TerminalView::focused_node(cx, document);
            let caret = terminal.and_then(|node| {
                let caret = TerminalView::caret_bounds(cx, document)?;
                Some(
                    nana_ui_runtime::__framework::world_project_input_bounds(
                        cx.world(),
                        node,
                        caret,
                    )
                    .unwrap_or(caret),
                )
            });
            Some(nana_ui_runtime::__framework::CustomTextInputKey {
                kind_tag: 1,
                blinks_caret: false,
                node: cx.world().focused(document),
                bounds: caret,
                revision: 0,
            })
        }),
        text_input_context: Some(|cx, document| {
            if !TerminalView::accepts_input(cx, document) {
                return None;
            }
            let terminal = TerminalView::focused_node(cx, document);
            let cursor_area = terminal.and_then(|node| {
                let caret = TerminalView::caret_bounds(cx, document)?;
                Some(nana_ui_runtime::__framework::logical_rect(
                    nana_ui_runtime::__framework::world_project_input_bounds(
                        cx.world(),
                        node,
                        caret,
                    )
                    .unwrap_or(caret),
                ))
            });
            Some(nana_ui_input::TextInputContext {
                owner: cx.world().focused(document).map_or(0, StableNodeId::get),
                purpose: nana_ui_input::TextInputPurpose::Terminal,
                cursor_area,
                surrounding: None,
            })
        }),
        pointer_move: None,
        pre_press_text: None,
        pre_press_canonical_key: None,
        press_keystroke: Some(|cx, document, key, text, modifiers, services| {
            if TerminalView::focused_node(cx, document).is_none() {
                return Ok(None);
            }
            let clipboard_chord = modifiers.control && modifiers.shift || modifiers.meta;
            let handled = if clipboard_chord && key.eq_ignore_ascii_case("c") {
                let copied =
                    TerminalView::focused_selected_text(cx, document).filter(|t| !t.is_empty());
                copied.is_some_and(|text| services.write_clipboard(&text).is_ok())
            } else if clipboard_chord && key.eq_ignore_ascii_case("v") {
                match services.read_clipboard() {
                    Ok(Some(text)) if !text.is_empty() => TerminalView::paste(cx, document, &text)?,
                    _ => false,
                }
            } else {
                TerminalView::key(
                    cx,
                    document,
                    key,
                    text,
                    modifiers.control,
                    modifiers.alt,
                    modifiers.shift,
                )?
            };
            Ok(Some(nana_ui_input::InputDisposition {
                handled,
                prevent_default: true,
                claimed: false,
            }))
        }),
        edit_action: None,
        composition: Some(|cx, document, composition| {
            if TerminalView::focused_node(cx, document).is_none() {
                return Ok(None);
            }
            match composition {
                nana_ui_input::CompositionInput::Start => {
                    TerminalView::set_preedit(cx, document, "")?;
                }
                nana_ui_input::CompositionInput::Update { text, .. } => {
                    TerminalView::set_preedit(cx, document, text)?;
                }
                nana_ui_input::CompositionInput::Commit(text) => {
                    TerminalView::set_preedit(cx, document, "")?;
                    TerminalView::input(cx, document, text.as_bytes().to_vec())?;
                }
                nana_ui_input::CompositionInput::Disabled
                | nana_ui_input::CompositionInput::End => {
                    TerminalView::set_preedit(cx, document, "")?;
                }
                nana_ui_input::CompositionInput::Enabled
                | nana_ui_input::CompositionInput::DeleteSurrounding { .. } => {}
            }
            Ok(Some(nana_ui_input::InputDisposition {
                handled: true,
                prevent_default: true,
                claimed: false,
            }))
        }),
    };

fn terminal_lifecycle(
    cx: &mut AppContext,
    entity: Entity<TerminalView>,
) -> Result<(), FrameworkError> {
    TerminalView::refresh(cx, entity)?;
    if let Some(bounds) =
        nana_ui_runtime::__framework::world_component_layout_box(cx.world(), entity.stable_id())
    {
        TerminalView::resize_view(cx, entity, bounds.width, bounds.height)?;
    }
    Ok(())
}

impl ComponentView for TerminalView {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::TERMINAL.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            capabilities: Some(|caps| {
                caps.add_pre_capture_pointer(&TERMINAL_PRE_CAPTURE);
                caps.add_input_surface(&TERMINAL_INPUT_SURFACE);
            }),
            lifecycle: Some(terminal_lifecycle),
            post_layout: Some(|cx, id| {
                if let Some(bounds) =
                    nana_ui_runtime::__framework::world_component_layout_box(cx.world(), id)
                {
                    TerminalView::resize_node(cx, id, bounds.width, bounds.height)
                } else {
                    Ok(false)
                }
            }),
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
            tag: "terminal".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: !self.disabled,
                focusable: !self.disabled,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::from("Terminal")),
                disabled: self.disabled,
                ..Default::default()
            },
        );
    }
}

#[derive(Clone, PartialEq)]
struct TerminalRow(NodeStyle);
impl ComponentView for TerminalRow {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "terminal-row".into(),
        }
    }
    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.0,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState::default(),
        );
    }
}

/// Short-lived controller bound to one [`TerminalView`] entity.
pub struct TerminalViewBind<'a> {
    cx: &'a mut AppContext,
    entity: Entity<TerminalView>,
}

impl TerminalViewBind<'_> {
    pub fn sync_screen(&mut self, screen: TerminalScreen) -> Result<(), FrameworkError> {
        TerminalView::sync_screen(self.cx, self.entity, screen)
    }

    pub fn refresh(&mut self) -> Result<(), FrameworkError> {
        TerminalView::refresh(self.cx, self.entity)
    }

    pub fn resize(&mut self, width: f32, height: f32) -> Result<bool, FrameworkError> {
        TerminalView::resize_view(self.cx, self.entity, width, height)
    }
}

impl TerminalView {
    /// Binds a short-lived controller to `entity` inside `cx`.
    pub fn bind<'a>(cx: &'a mut AppContext, entity: Entity<TerminalView>) -> TerminalViewBind<'a> {
        TerminalViewBind { cx, entity }
    }

    pub fn sync_screen(
        cx: &mut AppContext,
        entity: Entity<TerminalView>,
        screen: TerminalScreen,
    ) -> Result<(), FrameworkError> {
        if !screen.valid() {
            return Err(FrameworkError::InvalidInput);
        }
        cx.update_component(entity, |view, _| {
            view.screen = screen;
        })?;
        Ok(())
    }

    pub fn refresh(
        cx: &mut AppContext,
        entity: Entity<TerminalView>,
    ) -> Result<(), FrameworkError> {
        let view = cx.read(entity, Clone::clone)?;
        if !view.screen.valid()
            || !view.cell_width.is_finite()
            || !view.cell_height.is_finite()
            || view.cell_width <= 0.0
            || view.cell_height <= 0.0
        {
            return Err(FrameworkError::InvalidInput);
        }
        let selection = view
            .selection
            .map(|selection| view.selection_indices(selection));
        cx.mount(entity, |ui| {
            for (row, cells) in view
                .screen
                .cells
                .chunks(usize::from(view.screen.columns))
                .enumerate()
            {
                let mut style = NodeStyle::default();
                let layout = Arc::make_mut(&mut style.layout);
                layout.position = PositionSpec::Absolute;
                layout.offset_left = Some(LengthSpec::Px(0.0));
                layout.offset_top = Some(LengthSpec::Px(row as f32 * view.cell_height));
                layout.width = Some(LengthSpec::Px(
                    f32::from(view.screen.columns) * view.cell_width,
                ));
                layout.height = Some(LengthSpec::Px(view.cell_height));
                ui.with_child(format!("row-{row}"), TerminalRow(style), |ui| {
                    for (column, cell) in cells.iter().enumerate() {
                        let index = row * usize::from(view.screen.columns) + column;
                        if cell.width == 0 {
                            continue;
                        }
                        let mut style = NodeStyle::default();
                        let selected = selection.is_some_and(|(a, b)| {
                            index <= b && index + usize::from(cell.width) > a
                        });
                        style.set_foreground(Some(if cell.inverse {
                            SemanticColorRole::Surface
                        } else if cell.dim {
                            SemanticColorRole::Muted
                        } else {
                            SemanticColorRole::Text
                        }));
                        if cell.inverse {
                            style.set_background(Some(SemanticColorRole::Text));
                        }
                        if selected {
                            style.set_background(Some(SemanticColorRole::Selected));
                        }
                        let layout = Arc::make_mut(&mut style.layout);
                        layout.position = PositionSpec::Absolute;
                        layout.offset_left = Some(LengthSpec::Px(
                            (index % usize::from(view.screen.columns)) as f32 * view.cell_width,
                        ));
                        layout.offset_top = Some(LengthSpec::Px(0.0));
                        layout.width =
                            Some(LengthSpec::Px(view.cell_width * f32::from(cell.width)));
                        layout.height = Some(LengthSpec::Px(view.cell_height));
                        layout.font_size = Some(view.font_size);
                        {
                            let text_ext = &mut *layout.text_ext;
                            text_ext.font_family = Some(view.font_family.clone());
                            text_ext.text_decoration = Some(TextDecorationLine {
                                underline: cell.underline,
                                line_through: false,
                                overline: false,
                            });
                        }
                        layout.line_height = Some(LineHeightSpec::Absolute(view.cell_height));
                        layout.font_weight = Some(if cell.bold { 700 } else { 400 });
                        layout.font_italic = Some(cell.italic);
                        let (foreground, background) = if cell.inverse {
                            (cell.background, cell.foreground)
                        } else {
                            (cell.foreground, cell.background)
                        };
                        layout.paint_colors.color = foreground.map(|mut color| {
                            if cell.dim {
                                color[3] *= 0.5;
                            }
                            nana_ui_core::PaintColor::srgb(color)
                        });
                        if !selected {
                            layout.paint_colors.background =
                                background.map(nana_ui_core::PaintColor::srgb);
                        }
                        layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
                        layout.overflow_x = OverflowSpec::Hidden;
                        layout.overflow_y = OverflowSpec::Hidden;
                        ui.child(
                            format!("cell-{index}"),
                            Text::new(cell.text.to_string()).style(style),
                        )?;
                    }
                    Ok(())
                })?;
            }
            let cursor = view.screen.cursor.unwrap_or(TerminalCursor {
                position: TerminalPosition::default(),
                shape: TerminalCursorShape::Block,
                visible: false,
            });
            if (cursor.visible || !view.preedit.is_empty())
                && cursor.position.row < view.screen.rows
                && cursor.position.column < view.screen.columns
            {
                let mut style =
                    NodeStyle::default().border(SemanticColorRole::Text, nana_ui_core::HAIRLINE);
                let layout = Arc::make_mut(&mut style.layout);
                layout.position = PositionSpec::Absolute;
                layout.offset_left = Some(LengthSpec::Px(
                    f32::from(cursor.position.column) * view.cell_width,
                ));
                layout.offset_top = Some(LengthSpec::Px(
                    f32::from(cursor.position.row) * view.cell_height
                        + if cursor.shape == TerminalCursorShape::Underline {
                            view.cell_height - nana_ui_core::space::XXS
                        } else {
                            0.0
                        },
                ));
                layout.width = Some(LengthSpec::Px(
                    if cursor.shape == TerminalCursorShape::Bar {
                        nana_ui_core::space::XXS
                    } else {
                        view.cell_width
                    },
                ));
                layout.height = Some(LengthSpec::Px(
                    if cursor.shape == TerminalCursorShape::Underline {
                        nana_ui_core::space::XXS
                    } else {
                        view.cell_height
                    },
                ));
                if cursor.visible {
                    ui.child("cursor", Text::new("").style(style))?;
                }
                if !view.preedit.is_empty() {
                    let mut style = NodeStyle::default().surface(SemanticColorRole::Surface);
                    let layout = Arc::make_mut(&mut style.layout);
                    layout.position = PositionSpec::Absolute;
                    layout.offset_left = Some(LengthSpec::Px(
                        f32::from(cursor.position.column) * view.cell_width,
                    ));
                    layout.offset_top = Some(LengthSpec::Px(
                        f32::from(cursor.position.row) * view.cell_height,
                    ));
                    layout.font_size = Some(view.font_size);
                    {
                        let text_ext = &mut *layout.text_ext;
                        text_ext.font_family = Some(view.font_family.clone());
                        text_ext.text_decoration = Some(TextDecorationLine {
                            underline: true,
                            line_through: false,
                            overline: false,
                        });
                    }
                    ui.child("preedit", Text::new(view.preedit.clone()).style(style))?;
                }
            }
            Ok(())
        })
    }

    pub fn resize_view(
        cx: &mut AppContext,
        entity: Entity<TerminalView>,
        width: f32,
        height: f32,
    ) -> Result<bool, FrameworkError> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Ok(false);
        }
        let (columns, rows, previous) = cx.read(entity, |view| {
            (
                (width / view.cell_width.max(1.0)).floor().max(1.0) as u16,
                (height / view.cell_height.max(1.0)).floor().max(1.0) as u16,
                view.viewport,
            )
        })?;
        if previous == Some((columns, rows)) {
            return Ok(false);
        }
        let mut changed = false;
        cx.update_component(entity, |view, vcx| {
            let columns = (width / view.cell_width.max(1.0)).floor().max(1.0) as u16;
            let rows = (height / view.cell_height.max(1.0)).floor().max(1.0) as u16;
            if view.viewport != Some((columns, rows)) {
                view.viewport = Some((columns, rows));
                vcx.emit(TerminalEvent::Resize { columns, rows });
                changed = true;
            }
        })?;
        Ok(changed)
    }

    /// [`Self::resize_view`] for the frame loop, which reaches it
    /// through the routed calls and does not name the type.
    pub(crate) fn resize_node(
        cx: &mut AppContext,
        id: StableNodeId,
        width: f32,
        height: f32,
    ) -> Result<bool, FrameworkError> {
        Self::resize_view(cx, Entity::from_stable_id(id), width, height)
    }

    /// [`Self::focused`] for the input router, which does not name
    /// the type.
    pub(crate) fn focused_node(cx: &AppContext, document: DocumentId) -> Option<StableNodeId> {
        Self::focused(cx, document).map(|entity| entity.stable_id())
    }

    pub fn focused(cx: &AppContext, document: DocumentId) -> Option<Entity<TerminalView>> {
        let id = cx.world().focused(document)?;
        let entity = Entity::from_stable_id(id);
        cx.read(entity, |view: &TerminalView| !view.disabled)
            .ok()
            .filter(|value| *value)
            .map(|_| entity)
    }

    pub fn accepts_input(cx: &AppContext, document: DocumentId) -> bool {
        Self::focused(cx, document)
            .is_some_and(|entity| cx.read(entity, |view| !view.read_only).unwrap_or(false))
    }

    pub fn caret_bounds(cx: &AppContext, document: DocumentId) -> Option<LayoutBox> {
        let entity = Self::focused(cx, document)?;
        let bounds = nana_ui_runtime::__framework::world_component_layout_box(
            cx.world(),
            entity.stable_id(),
        )?;
        cx.read(entity, |view| {
            let position = view
                .screen
                .cursor
                .map(|cursor| cursor.position)
                .unwrap_or_default();
            LayoutBox {
                x: bounds.x + f32::from(position.column) * view.cell_width,
                y: bounds.y + f32::from(position.row) * view.cell_height,
                width: view.cell_width,
                height: view.cell_height,
            }
        })
        .ok()
    }

    pub fn set_preedit(
        cx: &mut AppContext,
        document: DocumentId,
        text: &str,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        cx.update_component(entity, |view, _| {
            view.preedit = if view.read_only {
                String::new()
            } else {
                text.to_owned()
            }
        })?;
        Ok(true)
    }

    pub fn focused_selected_text(cx: &AppContext, document: DocumentId) -> Option<String> {
        cx.read(Self::focused(cx, document)?, TerminalView::selected_text)
            .ok()
    }

    pub fn input(
        cx: &mut AppContext,
        document: DocumentId,
        bytes: Vec<u8>,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        if cx.read(entity, |view| view.read_only)? {
            return Ok(true);
        }
        if !bytes.is_empty() {
            cx.update_component(entity, |view, vcx| {
                view.selection = None;
                view.preedit.clear();
                vcx.emit(TerminalEvent::Input(bytes));
            })?;
        }
        Ok(true)
    }

    pub fn paste(
        cx: &mut AppContext,
        document: DocumentId,
        text: &str,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        let bracketed = cx.read(entity, |view| view.screen.bracketed_paste)?;
        Self::input(
            cx,
            document,
            if bracketed {
                format!("\x1b[200~{}\x1b[201~", without_paste_marks(text)).into_bytes()
            } else {
                text.as_bytes().to_vec()
            },
        )
    }

    pub fn key(
        cx: &mut AppContext,
        document: DocumentId,
        key: &str,
        text: Option<&str>,
        control: bool,
        alt: bool,
        shift: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        if cx.read(entity, |view| !view.preedit.is_empty())? {
            return Ok(true);
        }
        let application_cursor = cx.read(entity, |view| view.screen.application_cursor)?;
        let bytes = terminal_key_bytes(key, text, control, alt, shift, application_cursor);
        // A printable key without its text sends nothing: the text arrives as
        // its own event, and the key must not count as handled or that text
        // would be dropped with it.
        if bytes.is_empty() {
            return Ok(false);
        }
        Self::input(cx, document, bytes)
    }

    /// `phase`: 0 press, 1 drag, 2 release, 3 cancel; host owns pointer capture.
    pub fn pointer(
        cx: &mut AppContext,
        document: DocumentId,
        target: Option<StableNodeId>,
        pointer: u64,
        phase: u8,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let entity = if phase == 0 {
            target.and_then(|id| {
                let entity = Entity::from_stable_id(id);
                cx.read(entity, |view: &TerminalView| !view.disabled)
                    .ok()
                    .filter(|enabled| *enabled)
                    .map(|_| entity)
            })
        } else {
            Self::focused(cx, document).filter(|entity| {
                cx.read(*entity, |view| view.dragging == Some(pointer))
                    .unwrap_or(false)
            })
        };
        let Some(entity) = entity else {
            return Ok(false);
        };
        let Some(bounds) = nana_ui_runtime::__framework::world_component_layout_box(
            cx.world(),
            entity.stable_id(),
        ) else {
            return Ok(false);
        };
        if phase == 0 {
            cx.focus_node_in_place(document, entity.stable_id())?;
            cx.press_pointer(document, pointer, entity.stable_id())?;
        }
        if phase >= 2 {
            cx.release_pointer(document, pointer);
        }
        cx.update_component(entity, |view, vcx| {
            let position = view.position_at(bounds, x, y);
            match phase {
                0 => {
                    view.dragging = Some(pointer);
                    view.selection = Some(TerminalSelection {
                        anchor: position,
                        focus: position,
                    });
                }
                1 | 2 => {
                    if let Some(selection) = &mut view.selection {
                        selection.focus = position;
                    }
                    if phase == 2 {
                        view.dragging = None;
                    }
                }
                _ => {
                    view.dragging = None;
                    view.selection = None;
                }
            }
            vcx.emit(TerminalEvent::SelectionChanged(view.selection));
        })?;
        Ok(true)
    }
}

/// `text` without the marks that open and close a bracketed paste, so that
/// only the terminal's own are sent. Checking what is kept so far also finds a
/// mark that the removal of another one puts together.
fn without_paste_marks(text: &str) -> String {
    const MARKS: [&str; 4] = ["\x1b[200~", "\x1b[201~", "\u{9b}200~", "\u{9b}201~"];
    let mut kept = String::with_capacity(text.len());
    for part in text.split_inclusive('~') {
        kept.push_str(part);
        if let Some(mark) = MARKS.iter().find(|mark| kept.ends_with(**mark)) {
            kept.truncate(kept.len() - mark.len());
        }
    }
    kept
}

/// Author-declared dimensions capped at [`MAX_TERMINAL_CELLS`].
///
/// `TerminalScreen::blank` answers an oversized grid with *no* cells, which
/// fails `valid()`, which would reject an oversized `<terminal columns="1500" rows="1500">`. Rows give way first: a terminal is read top to bottom,
/// so the visible window keeps its width.
#[cfg(test)]
fn clamped_grid(columns: u16, rows: u16) -> (u16, u16) {
    let columns = columns.max(1);
    let rows = rows.max(1);
    if usize::from(columns) * usize::from(rows) <= MAX_TERMINAL_CELLS {
        return (columns, rows);
    }
    let rows = u16::try_from(MAX_TERMINAL_CELLS / usize::from(columns))
        .unwrap_or(u16::MAX)
        .max(1);
    (columns, rows)
}

fn terminal_key_bytes(
    key: &str,
    text: Option<&str>,
    control: bool,
    alt: bool,
    shift: bool,
    application_cursor: bool,
) -> Vec<u8> {
    let arrow = match key {
        "ArrowUp" => Some("A"),
        "ArrowDown" => Some("B"),
        "ArrowRight" => Some("C"),
        "ArrowLeft" => Some("D"),
        "Home" => Some("H"),
        "End" => Some("F"),
        _ => None,
    };
    let function = match key {
        "F1" => Some(11),
        "F2" => Some(12),
        "F3" => Some(13),
        "F4" => Some(14),
        "F5" => Some(15),
        "F6" => Some(17),
        "F7" => Some(18),
        "F8" => Some(19),
        "F9" => Some(20),
        "F10" => Some(21),
        "F11" => Some(23),
        "F12" => Some(24),
        _ => None,
    };
    let mut bytes = if let Some(code) = function {
        let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
        if modifier > 1 {
            format!("\x1b[{code};{modifier}~").into_bytes()
        } else if code <= 14 {
            vec![0x1b, b'O', b'P' + (code - 11)]
        } else {
            format!("\x1b[{code}~").into_bytes()
        }
    } else if control && key == "Space" {
        vec![0]
    } else if let Some(arrow) = arrow {
        let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
        if modifier > 1 {
            format!("\x1b[1;{modifier}{arrow}").into_bytes()
        } else {
            format!("\x1b{}{arrow}", if application_cursor { "O" } else { "[" }).into_bytes()
        }
    } else if control
        && key.len() == 1
        && (key.as_bytes()[0].is_ascii_alphabetic() || b"@[\\]^_ ".contains(&key.as_bytes()[0]))
    {
        vec![key.as_bytes()[0].to_ascii_uppercase() & 0x1f]
    } else {
        match key {
            "Enter" => b"\r".to_vec(),
            "Backspace" => vec![0x7f],
            "Tab" if shift => b"\x1b[Z".to_vec(),
            "Tab" => b"\t".to_vec(),
            "Escape" => vec![0x1b],
            "Delete" => b"\x1b[3~".to_vec(),
            "Insert" => b"\x1b[2~".to_vec(),
            "PageUp" => b"\x1b[5~".to_vec(),
            "PageDown" => b"\x1b[6~".to_vec(),
            _ => text.unwrap_or_default().as_bytes().to_vec(),
        }
    };
    if alt && arrow.is_none() && function.is_none() && !bytes.is_empty() {
        bytes.insert(0, 0x1b);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An author can write any number; `TerminalScreen::blank` answers an
    /// oversized grid with no cells at all, and the binding then fails instead
    /// of rendering.
    #[test]
    fn an_oversized_grid_is_clamped_rather_than_rejected() {
        let (columns, rows) = clamped_grid(1500, 1500);
        assert_eq!(columns, 1500, "the visible width is kept");
        assert!(
            usize::from(columns) * usize::from(rows) <= MAX_TERMINAL_CELLS,
            "{columns}x{rows} still exceeds the cap"
        );
        let screen = TerminalScreen::blank(columns, rows);
        assert!(!screen.cells.is_empty(), "a clamped screen has cells");

        // A grid inside the cap is untouched.
        assert_eq!(clamped_grid(80, 24), (80, 24));
        // And zero is not a terminal.
        assert_eq!(clamped_grid(0, 0), (1, 1));
    }

    use std::sync::Mutex;

    #[test]
    fn layout_emits_size_and_rebinding_republishes_it() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let terminal = context
            .create_component(document, TerminalView::new(TerminalScreen::blank(3, 2)))
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = events.clone();
        context
            .on(terminal, move |_, event: &TerminalEvent, _| {
                observed.lock().unwrap().push(event.clone())
            })
            .unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(80.0, 36.0))
            .unwrap();
        assert_eq!(
            events.lock().unwrap().as_slice(),
            &[TerminalEvent::Resize {
                columns: 10,
                rows: 2
            }]
        );
        let rows = context.world().node(terminal.stable_id()).unwrap().children;
        let second_cell = context.world().node(rows[1]).unwrap().children[1];
        assert_eq!(
            context.world().canonical_layout_box(second_cell),
            Some(LayoutBox {
                x: 8.0,
                y: 18.0,
                width: 8.0,
                height: 18.0
            })
        );
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(81.0, 36.0))
            .unwrap();
        assert_eq!(events.lock().unwrap().len(), 1);
        context
            .update_component(terminal, |view, _| {
                *view = TerminalView::new(TerminalScreen::blank(3, 2))
            })
            .unwrap();
        assert_eq!(events.lock().unwrap().len(), 2);
        let oversized = TerminalScreen::blank(u16::MAX, u16::MAX);
        assert!(oversized.cells.is_empty());
        assert!(TerminalView::sync_screen(&mut context, terminal, oversized).is_err());
        assert_eq!(
            context.read(terminal, |view| view.screen.columns).unwrap(),
            3
        );
    }

    #[test]
    fn grid_reuses_cells_and_removes_stale_nodes_on_resize() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let terminal = context
            .create_component(document, TerminalView::new(TerminalScreen::blank(3, 2)))
            .unwrap();
        let initial = context
            .world()
            .node(terminal.stable_id())
            .unwrap()
            .children
            .clone();
        assert_eq!(initial.len(), 2);
        let mut screen = TerminalScreen::blank(3, 2);
        Arc::make_mut(&mut screen.cells)[0].text = Arc::from("a");
        TerminalView::sync_screen(&mut context, terminal, screen).unwrap();
        assert_eq!(
            context.world().node(terminal.stable_id()).unwrap().children,
            initial
        );
        TerminalView::sync_screen(&mut context, terminal, TerminalScreen::blank(2, 1)).unwrap();
        assert_eq!(
            context
                .world()
                .node(terminal.stable_id())
                .unwrap()
                .children
                .len(),
            1
        );
        assert!(
            initial[1..]
                .iter()
                .all(|id| context.world().node(*id).is_none())
        );
    }

    #[test]
    fn wide_continuation_selection_copies_the_whole_grapheme() {
        let mut screen = TerminalScreen::blank(3, 2);
        let cells = Arc::make_mut(&mut screen.cells);
        cells[0].text = Arc::from("你");
        cells[0].width = 2;
        cells[1].text = Arc::from("");
        cells[1].width = 0;
        cells[3].text = Arc::from("e\u{301}");
        let mut view = TerminalView::new(screen);
        view.selection = Some(TerminalSelection {
            anchor: TerminalPosition { row: 0, column: 1 },
            focus: TerminalPosition { row: 1, column: 0 },
        });
        assert_eq!(view.selected_text(), "你\ne\u{301}");
    }

    #[test]
    fn terminal_input_is_scoped_and_resize_is_coalesced() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let first = context
            .create_component(document, TerminalView::new(TerminalScreen::blank(3, 2)))
            .unwrap();
        let mut screen = TerminalScreen::blank(3, 2);
        screen.bracketed_paste = true;
        let second = context
            .create_component(document, TerminalView::new(screen))
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = events.clone();
        context
            .on(second, move |_, event: &TerminalEvent, _| {
                observed.lock().unwrap().push(event.clone())
            })
            .unwrap();
        context.focus_node(document, second.stable_id()).unwrap();
        TerminalView::key(&mut context, document, "c", None, true, false, false).unwrap();
        TerminalView::paste(&mut context, document, "中文").unwrap();
        assert!(TerminalView::resize_view(&mut context, second, 80.0, 36.0).unwrap());
        assert!(!TerminalView::resize_view(&mut context, second, 81.0, 36.0).unwrap());
        assert_eq!(
            events.lock().unwrap().as_slice(),
            &[
                TerminalEvent::Input(vec![3]),
                TerminalEvent::Input("\x1b[200~中文\x1b[201~".as_bytes().to_vec()),
                TerminalEvent::Resize {
                    columns: 10,
                    rows: 2
                }
            ]
        );
        assert!(
            context
                .read(first, |view| view.selection.is_none())
                .unwrap()
        );
        context
            .update_component(second, |view, _| {
                view.read_only = true;
                view.selection = Some(TerminalSelection {
                    anchor: TerminalPosition::default(),
                    focus: TerminalPosition::default(),
                });
            })
            .unwrap();
        TerminalView::input(&mut context, document, vec![b'a']).unwrap();
        assert_eq!(events.lock().unwrap().len(), 3);
        assert_eq!(
            TerminalView::focused_selected_text(&context, document).as_deref(),
            Some(" ")
        );
        assert!(!TerminalView::accepts_input(&context, document));
        assert_eq!(
            terminal_key_bytes("ArrowUp", None, false, false, false, true),
            b"\x1bOA"
        );
        assert_eq!(
            terminal_key_bytes("ArrowLeft", None, true, false, false, false),
            b"\x1b[1;5D"
        );
    }

    #[test]
    fn terminal_palette_resolves_light_dark_ansi_256_and_rgb() {
        let light = TerminalPalette::for_appearance(ThemeAppearance::Light);
        let dark = TerminalPalette::for_appearance(ThemeAppearance::Dark);
        assert_ne!(light.basic(4, false), dark.basic(4, false));
        assert_eq!(dark.indexed(9), dark.basic(1, true));
        assert_eq!(dark.indexed(16), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(dark.indexed(231), [1.0, 1.0, 1.0, 1.0]);
        let gray = dark.indexed(232);
        assert!((gray[0] - gray[1]).abs() < f32::EPSILON && gray[0] > 0.0);
        assert_eq!(TerminalPalette::rgb(255, 0, 128)[0], 1.0);
        assert_eq!(TerminalPalette::rgb(255, 0, 128)[1], 0.0);
    }
}
