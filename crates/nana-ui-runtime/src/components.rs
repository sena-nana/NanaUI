use nana_ui_core::sort::CompactSort as _;
use std::{
    collections::BTreeSet,
    ops::{Deref, DerefMut},
    sync::{Arc, LazyLock},
};

use nana_ui_core::{
    ControlSize, DominantBaselineSpec, FontFeatureSetting, FontKerningSpec, FontVariationSetting,
    HyphensSpec, Icon, LayoutStyle, LineBreakSpec, LineHeightSpec, PopoverAlignment,
    PopoverPlacement, SemanticColorRole, UI_BASE_TEXT_SIZE, WordBreakSpec,
};

/// The **default theme's** status-tone mapping.
///
/// Component constructors have no installed theme to ask, so they read the
/// default recipe. Paths that do have one — extraction, geometry — go through
/// `world.theme().recipes().status()` instead, which is what lets a theme move
/// the mapping. Same relationship as [`nana_ui_core::space`] to the installed
/// spacing tokens.
pub(crate) fn status_tone_role(tone: nana_ui_core::StatusTone) -> SemanticColorRole {
    nana_ui_core::StatusRecipe::DEFAULT.role(tone)
}

use crate::{NodeKind, StableNodeId};

/// Which side of a byte offset a caret belongs to — see [`TextSelection`].
///
/// The Runtime contract speaks `nana-text`'s affinity rather than a parallel
/// enum of its own: a probe hands it straight to the engine's caret geometry,
/// and a host without an engine only ever produces the default.
pub use nana_text::Affinity as TextAffinity;

static DEFAULT_LAYOUT_STYLE: LazyLock<Arc<LayoutStyle>> =
    LazyLock::new(|| Arc::new(LayoutStyle::default()));

pub(crate) fn layout_style_is_default(style: &Arc<LayoutStyle>) -> bool {
    Arc::ptr_eq(style, &DEFAULT_LAYOUT_STYLE)
}

/// Effective retained-document presence for a node.
///
/// Parked nodes keep their stable identity and application-owned view state,
/// but are excluded from layout, rendering, input, focus and accessibility
/// until the same subtree is inserted again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MountState {
    #[default]
    Mounted,
    Parked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SemanticPaint {
    pub foreground_mix: Option<nana_ui_core::SemanticColorMix>,
    pub background_mix: Option<nana_ui_core::SemanticColorMix>,
    pub border_mix: Option<nana_ui_core::SemanticColorMix>,
    pub foreground: Option<SemanticColorRole>,
    /// The quieter companion of [`Self::foreground`]: a row's detail line, a
    /// field's placeholder, a hint under a label, a slider's unit.
    ///
    /// `None` means `Muted`, which is what every component painted before this
    /// slot existed. It exists because a state that replaces `foreground` has
    /// to be able to replace this too: a focused row fills with
    /// `focus_surface`, its label follows to `focus_text`, and a detail line
    /// pinned to `Muted` stays resolved against the surface the row *used* to
    /// have — 1.09:1 in light mode. Naming the pair is the same argument
    /// [`Self::FOCUS_SURFACE`] already makes for the label.
    pub foreground_secondary: Option<SemanticColorRole>,
    pub background: Option<SemanticColorRole>,
    pub border: Option<SemanticColorRole>,
}

impl SemanticPaint {
    pub fn overlay(self, overlay: Self) -> Self {
        Self {
            foreground_mix: overlay.foreground_mix.or_else(|| {
                overlay
                    .foreground
                    .is_none()
                    .then_some(self.foreground_mix)
                    .flatten()
            }),
            background_mix: overlay.background_mix.or_else(|| {
                overlay
                    .background
                    .is_none()
                    .then_some(self.background_mix)
                    .flatten()
            }),
            border_mix: overlay.border_mix.or_else(|| {
                overlay
                    .border
                    .is_none()
                    .then_some(self.border_mix)
                    .flatten()
            }),
            foreground: overlay.foreground.or(self.foreground),
            foreground_secondary: overlay.foreground_secondary.or(self.foreground_secondary),
            background: overlay.background.or(self.background),
            border: overlay.border.or(self.border),
        }
    }

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// What a keyboard-focused control paints when it has no border width to
    /// colour.
    ///
    /// Background *and* foreground: the fill is nearly solid in light mode, so
    /// the resting label would not survive it. Naming the pair once is what
    /// keeps eight components from each inventing a focus look — which is how
    /// three of them ended up with `border: Accent` on a zero-width border and
    /// painted nothing at all.
    /// Secondary text follows the label rather than staying `Muted`: the fill
    /// is the same for both, and a quieter grey resolved against the *resting*
    /// surface disappears into it. Focus is transient, so the one step of
    /// colour hierarchy the detail line loses here costs less than the
    /// contrast it gains — size and position still separate the two.
    pub const FOCUS_SURFACE: Self = Self {
        foreground_mix: None,
        background_mix: None,
        border_mix: None,
        foreground: Some(SemanticColorRole::FocusText),
        foreground_secondary: Some(SemanticColorRole::FocusText),
        background: Some(SemanticColorRole::FocusSurface),
        border: None,
    };

    /// What a keyboard-focused control paints when it already reserves a
    /// border width. Colour only — growing a border would move its content.
    pub const FOCUS_BORDER: Self = Self {
        foreground_mix: None,
        background_mix: None,
        border_mix: None,
        foreground: None,
        foreground_secondary: None,
        background: None,
        border: Some(SemanticColorRole::FocusBorder),
    };

    /// What a focused field or bordered input paints: a firmer neutral
    /// `BorderStrong` border over its resting `Background` deepened a step
    /// toward the text.
    ///
    /// A field the caret is in is where the next key goes, clicked into or
    /// tabbed into alike ([`crate::UiWorld::focus_visible`]), so its surface
    /// and neutral edge both say so without drawing a highlight accent ring.
    pub const FOCUS_FIELD: Self = Self {
        foreground_mix: None,
        background_mix: Some(nana_ui_core::SemanticColorMix::new(
            SemanticColorRole::Background,
            SemanticColorRole::Text,
            0.95,
        )),
        border_mix: None,
        foreground: None,
        foreground_secondary: None,
        background: None,
        border: Some(SemanticColorRole::BorderStrong),
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InteractionStyle {
    /// Base paint before selected, hovered, pressed, focused and disabled states.
    pub base: SemanticPaint,
    pub selected: SemanticPaint,
    pub selected_hovered: SemanticPaint,
    pub selected_pressed: SemanticPaint,
    pub hovered: SemanticPaint,
    pub pressed: SemanticPaint,
    pub focused: SemanticPaint,
    pub disabled: SemanticPaint,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TooltipVisual {
    pub label: Arc<str>,
    pub config: nana_ui_core::TooltipConfig,
    pub open: bool,
}

/// 诊断标记的严重级别（编辑器下划线颜色随之变化）。
///
/// Error / Warning 画 squiggle；Information / Hint 只走行尾文案，不画
/// 红/黄下划线。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

impl TextDiagnosticSeverity {
    pub fn rank(self) -> u8 {
        match self {
            Self::Error => 3,
            Self::Warning => 2,
            Self::Information => 1,
            Self::Hint => 0,
        }
    }

    pub fn draws_underline(self) -> bool {
        matches!(self, Self::Error | Self::Warning)
    }
}

/// 编辑器诊断 span。`offset`/`length` 为字节偏移，宿主负责在文本变化后
/// 更新或清除；越界部分在几何计算时被钳制。`message` 供行尾文案与悬停
/// 浮窗使用；空串不画行尾、不产生悬停命中。
#[derive(Debug, Clone, PartialEq)]
pub struct TextDiagnosticSpan {
    pub offset: usize,
    pub length: usize,
    pub severity: TextDiagnosticSeverity,
    pub message: String,
}

impl TextDiagnosticSpan {
    pub fn new(offset: usize, length: usize, severity: TextDiagnosticSeverity) -> Self {
        Self {
            offset,
            length,
            severity,
            message: String::new(),
        }
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Converts 0-based LSP `(line, utf16_col)` coordinates into a clamped byte
    /// offset within `text`.
    pub fn utf16_position_to_byte_offset(text: &str, line: u32, utf16_col: u32) -> usize {
        let mut cur_line = 0u32;
        let mut line_start = 0usize;
        for (idx, ch) in text.char_indices() {
            if cur_line == line {
                break;
            }
            if ch == '\n' {
                cur_line += 1;
                line_start = idx + 1;
            }
        }
        if cur_line < line {
            return text.len();
        }
        let rest = &text[line_start..];
        let line_end = rest.find('\n').map_or(text.len(), |rel| line_start + rel);
        let slice = &text[line_start..line_end];
        let mut utf16_acc = 0u32;
        for (rel, ch) in slice.char_indices() {
            if utf16_acc >= utf16_col {
                return line_start + rel;
            }
            utf16_acc = utf16_acc.saturating_add(ch.len_utf16() as u32);
        }
        line_end
    }

    /// Constructs a [`TextDiagnosticSpan`] from 0-based LSP UTF-16 line/column
    /// coordinates.
    pub fn at_utf16_position(
        text: &str,
        start_line: u32,
        start_utf16_col: u32,
        end_line: u32,
        end_utf16_col: u32,
        severity: TextDiagnosticSeverity,
        message: impl Into<String>,
    ) -> Self {
        let start = Self::utf16_position_to_byte_offset(text, start_line, start_utf16_col);
        let end = Self::utf16_position_to_byte_offset(text, end_line, end_utf16_col);
        let length = end.saturating_sub(start).max(1);
        Self::new(start, length, severity).with_message(message)
    }
}

/// git gutter 标记种类：新增行（绿）、修改行（黄）、删除行（红）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextGitMarkKind {
    Added,
    Modified,
    Deleted,
}

/// git gutter 标记。`line` 为 1 基逻辑行号，由宿主在 git 状态变化后喂入
/// （文本变化后同样由宿主负责更新或清除）；行号 0、超过文档逻辑行数或
/// 所在行被折叠隐藏时静默跳过。渲染为 gutter 最左侧 2px 竖条，v1 对
/// Deleted 也按给定行渲染（不画在前行下缘/行间）——锚定行号由宿主负责。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextGitMark {
    pub line: u32,
    pub kind: TextGitMarkKind,
}

impl TextGitMark {
    pub fn new(line: u32, kind: TextGitMarkKind) -> Self {
        Self { line, kind }
    }
}

/// git gutter 标记条带（文本空间）：所在显示行的 2px 竖条素材，`y` 为
/// 该显示行的行顶（软换行取逻辑行行首），颜色由世界按种类解析。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextGitGutterMark {
    pub y: f32,
    pub height: f32,
    pub kind: TextGitMarkKind,
}

/// [`TextInputGeometry`] 的 git gutter 几何：按种类
/// 分组的 2px 竖条（节点空间）与已解析颜色。空种类不产生绘制批次。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextGitGutterGeometry {
    pub added: Vec<LayoutBox>,
    pub modified: Vec<LayoutBox>,
    pub deleted: Vec<LayoutBox>,
    pub added_color: [f32; 4],
    pub modified_color: [f32; 4],
    pub deleted_color: [f32; 4],
}

/// 编辑器查找匹配 span。`offset`/`length` 为字节偏移，`current` 标记"当前
/// 匹配"（渲染强调样式）。与诊断 span 相同，宿主负责在文本变化后更新或
/// 清除；越界部分在几何计算时被钳制。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatchSpan {
    pub offset: usize,
    pub length: usize,
    pub current: bool,
}

impl TextMatchSpan {
    pub fn new(offset: usize, length: usize) -> Self {
        Self {
            offset,
            length,
            current: false,
        }
    }

    /// 标记为"当前匹配"。
    pub fn current(mut self) -> Self {
        self.current = true;
        self
    }
}

/// 编辑器颜色装饰 span（VSCode color decorator 的渲染侧）：宿主给出
/// 字节区间与 RGBA 颜色，编辑器在该 span 末行行内画一个小色块方块。
/// 纯装饰：不参与布局测量与指针命中；`offset`/`length` 同诊断 span，
/// 由宿主在文本变化后更新或清除，越界部分在几何计算时被钳制。
#[derive(Debug, Clone, PartialEq)]
pub struct TextColorSwatchSpan {
    pub offset: usize,
    pub length: usize,
    /// 线性空间 RGBA（0-1）；半透明颜色由绘制层按常规 alpha 合成到背景。
    pub color: [f32; 4],
}

impl TextColorSwatchSpan {
    pub fn new(offset: usize, length: usize, color: [f32; 4]) -> Self {
        Self {
            offset,
            length,
            color,
        }
    }
}

/// Atomic inline range in a text editor: caret, delete, insert, and pointer
/// hits treat `[start, end)` as one unit. Hosts feed these after each value
/// change; invalid or overlapping ranges are ignored at use time.
///
/// `label` / `icon` / `token` are presentation: the committed value still
/// holds the host token text, but painters draw a chip instead of that text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextAtomSpan {
    pub start: usize,
    pub end: usize,
    pub label: Arc<str>,
    pub icon: nana_ui_core::Icon,
    pub token: Arc<str>,
}

impl TextAtomSpan {
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            label: Arc::from(""),
            icon: nana_ui_core::Icon::File,
            token: Arc::from(""),
        }
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = label.into();
        self
    }

    pub fn icon(mut self, icon: nana_ui_core::Icon) -> Self {
        self.icon = icon;
        self
    }

    pub fn token(mut self, token: impl Into<Arc<str>>) -> Self {
        self.token = token.into();
        self
    }

    pub fn range(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }
}

/// Chip drawn over an atomic range: body covers the token glyphs, close is a
/// hit target. Coordinates are node space once placed on
/// [`TextInputGeometry`].
#[derive(Debug, Clone, PartialEq)]
pub struct TextAtomChip {
    pub bounds: LayoutBox,
    pub close: LayoutBox,
    pub icon: nana_ui_core::Icon,
    pub icon_bounds: LayoutBox,
    pub label: ComponentTextRegion,
    pub token: Arc<str>,
    pub start: usize,
    pub end: usize,
    pub background: [f32; 4],
    pub border: [f32; 4],
}

/// Close control on an atomic chip was activated. The editor also deletes the
/// atom range through the normal text history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextAtomClosed {
    pub token: Arc<str>,
    pub start: usize,
    pub end: usize,
}

/// 代码折叠区间。字节偏移覆盖整个块（含首尾花括号），`start < end`。
///
/// 宿主在每次文本变化后重新喂 [`crate::TextArea::code_folds`]；哪些区间
/// 处于折叠态由组件内部（Runtime 侧按节点维护）管理，宿主不感知折叠
/// 状态的存储。折叠是纯视图状态：不改变 committed value。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextCodeFold {
    pub start: usize,
    pub end: usize,
}

impl TextCodeFold {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// 是否可折叠：区间内至少有一个换行（单行区间没有可隐藏的行）。
    pub fn collapsible_in(self, value: &str) -> bool {
        self.start < self.end
            && self.end <= value.len()
            && value[self.start.min(value.len())..self.end].contains('\n')
    }

    /// 折叠后第一个被隐藏的字节：`start` 所在行的行尾换行符位置
    /// （区间无换行时等于 `end`，即无可隐藏内容）。
    pub fn hidden_start_in(self, value: &str) -> usize {
        value[self.start.min(value.len())..]
            .find('\n')
            .map_or(self.end, |index| self.start + index)
            .min(self.end.max(self.start))
    }
}

/// 行内提示（inlay）的一条喂入条目。`offset` 是值空间锚点（实参首
/// 字节），`label` 是插入显示的装饰文本（如 `t:`）；纯插入型显示
/// span——参与布局测量与软换行，但不进缓冲区：光标/选区/查找/撤销的
/// offset 语义由显示视图映射自动免疫（插入区间内部无光标边界，点击
/// 穿透吸附最近的缓冲字符）。世界校验：锚点必须是当前值的 char
/// boundary 且不越界、文本非空且不含 `'\n'`（行数换算按 `\n` 计数），
/// 按 `(offset, label)` 排序去重，非法条目钳除。IME 组合期与折叠隐藏
/// 区间内的条目不显示（组合期整体退场，同 swatch 先例）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInlay {
    pub offset: usize,
    pub label: String,
}

impl TextInlay {
    pub fn new(offset: usize, label: impl Into<String>) -> Self {
        Self {
            offset,
            label: label.into(),
        }
    }
}

/// 宿主触发的代码片段。`body` 中的 `$N`（N 为十进制数字）是占位标记：
/// 插入时从文本中移除，`$1..$N` 按序号成为 Tab 跳位，`$0` 是插入后的
/// 初始光标位置（缺省为插入文本末尾）。其余字符原样插入，`$` 后不跟
/// 数字时保持字面量。不支持 `${N:default}` 与占位镜显。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSnippet {
    pub label: String,
    pub body: String,
}

impl TextSnippet {
    pub fn new(label: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            body: body.into(),
        }
    }
}

/// 活跃的 snippet 会话（每个编辑器节点至多一个）。`stops` 是 `$1..$N`
/// 在 committed value 中的光标偏移，`index` 指向当前跳位。文本被外部
/// 编辑时跳位按最小变更区间重映射，失效即结束会话。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextSnippetSession {
    pub exit_on_last: bool,
    pub placeholders: Vec<crate::SnippetPlaceholder>,
    pub stops: Vec<usize>,
    /// Selection ends for placeholder defaults; empty means all stops are carets.
    pub selection_ends: Vec<usize>,
    pub index: usize,
}

/// 文本空间内的查找匹配高亮条带（按折行拆分后可能一条 span 对应多条）。
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatchMark {
    pub rect: LayoutBox,
    pub current: bool,
}

/// 折叠摘要标记（文本空间）：折叠起始行尾的 ` …N` 文本框，可点击
/// 切换该折叠。矩形由 shape 管线用真实字形度量计算。
#[derive(Debug, Clone, PartialEq)]
pub struct TextFoldMark {
    pub rect: LayoutBox,
    pub fold: TextCodeFold,
}

/// gutter 折叠箭头（节点空间）：可点击切换的命中框，`collapsed` 决定
/// 画收起（右箭头）还是展开（下箭头）形态。颜色由世界按低对比令牌解析。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextFoldGutter {
    pub bounds: LayoutBox,
    pub fold: TextCodeFold,
    pub collapsed: bool,
    pub color: [f32; 4],
}

/// 折叠摘要标记命中框（节点空间），落在折叠起始行行尾。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextFoldMarker {
    pub bounds: LayoutBox,
    pub fold: TextCodeFold,
}

/// [`TextInputGeometry`] 的折叠几何集合。空集合即
/// 默认值，零额外成本。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextFoldGeometry {
    pub gutters: Vec<TextFoldGutter>,
    pub markers: Vec<TextFoldMarker>,
}

/// A multiline editor's scroll along the page's x axis, which the Scene draws
/// as a translation so the painter snaps it to whole device pixels (#223).
/// The geometry's boxes still include it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextInputScroll {
    /// The page-x displacement the scroll adds: `-scrollLeft` for horizontal
    /// text.
    pub offset_x: f32,
    /// The value's box's x without the scroll, exactly: glyphs are keyed on
    /// its sub-pixel phase, and `text.bounds.x - offset_x` can be an ulp off.
    pub text_x: f32,
}

/// 节点空间内的查找匹配高亮条带，颜色由世界按当前/普通匹配解析。
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatchMarker {
    pub rect: LayoutBox,
    pub color: [f32; 4],
    pub current: bool,
}

/// 一条补全候选。`label` 是接受后插入的主体；`kind_label` 是右侧类型
/// 标注（如 `fn` / `struct` / `关键字`，宿主决定文案）；`detail` 是签名等
/// 次要说明，可为空；`doc` 是候选的简短文档行（弹层内 label 行下方的
/// 次要色单行，超宽省略号截断），可为空。
///
/// 过滤完全由宿主负责：宿主按当前词前缀过滤后喂入
/// [`crate::TextArea::completions`]，组件只负责展示、键盘导航与接受，
/// 不做任何候选匹配。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextCompletion {
    pub label: String,
    pub kind_label: String,
    pub detail: String,
    pub doc: String,
    /// Atomic host-provided edit, anchored to the source and caret which produced it.
    /// Absent for ordinary word-prefix completions.
    pub edit: Option<TextCompletionEdit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextCompletionEdit {
    pub snippet: Option<String>,
    pub variables: std::collections::BTreeMap<String, String>,
    pub source: std::sync::Arc<str>,
    pub caret: usize,
    pub range: std::ops::Range<usize>,
    pub text: String,
    /// Additional replacements use offsets in `source`, not the edited result.
    pub additional: Vec<(std::ops::Range<usize>, String)>,
    /// Tab stops relative to `text`, in navigation order; first is selected on acceptance.
    pub stops: Vec<std::ops::Range<usize>>,
}

impl TextCompletion {
    pub fn new(label: impl Into<String>, kind_label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            kind_label: kind_label.into(),
            detail: String::new(),
            doc: String::new(),
            edit: None,
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn edit(mut self, edit: TextCompletionEdit) -> Self {
        self.edit = Some(edit);
        self
    }

    /// 设置文档行（label 行下方的次要色单行说明）。
    pub fn doc(mut self, doc: impl Into<String>) -> Self {
        self.doc = doc.into();
        self
    }
}

/// A completion candidate from [`crate::TextArea::completions`] was accepted
/// via Enter, Tab, or clicking a popup row. Emitted on the focused
/// [`crate::TextArea`] after the edit commits, even when the editor text did
/// not change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextCompletionAccepted {
    pub index: usize,
    pub item: TextCompletion,
}

/// 锚定某个偏移的 hover 文档浮窗内容。纯展示：触发与生命周期完全由
/// 宿主决定（文本编辑时宿主负责撤掉，组件不自动隐藏）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHover {
    pub offset: usize,
    pub title: String,
    pub body: String,
}

impl TextHover {
    pub fn new(offset: usize, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            offset,
            title: title.into(),
            body: body.into(),
        }
    }
}

/// 补全弹层可见行数上限（同时是键盘导航的滚动窗口大小）。
pub const TEXT_COMPLETION_VISIBLE_ROWS: usize = 8;

/// 补全弹层面板的水平内边距与内容宽度上限（"宽度自适应最长行"的
/// 上限；超出后先压缩 detail 区域，label/kind 保持完整）。
pub const TEXT_COMPLETION_PANEL_PAD: f32 = nana_ui_core::space::MD;
pub const TEXT_COMPLETION_MAX_CONTENT_WIDTH: f32 = 344.0;

/// 补全会话的只读快照（宿主查询入口；会话不存在时无值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextCompletionSnapshot {
    /// 当前候选总数。
    pub count: usize,
    /// 键盘选中的候选下标。
    pub selected: usize,
    /// 第一条可见候选的绝对下标。
    pub scroll: usize,
    /// Esc 关闭标记：弹层是否处于关闭态。
    pub dismissed: bool,
}

/// shape 管线按候选列表缓存的行宽度量。`items` 是指针相等短路键：
/// 列表未变时整个度量直接复用，零测量、零分配。
#[derive(Debug, Clone, PartialEq)]
pub struct TextCompletionPopupMetrics {
    pub items: Arc<[TextCompletion]>,
    /// 最宽 label（未裁剪）。
    pub label_width: f32,
    /// 最宽 detail（未裁剪）。
    pub detail_width: f32,
    /// 最宽 kind 标注（未裁剪）。
    pub kind_width: f32,
}

/// hover 浮窗正文的最大可见行数；超出部分滚轮滚动查看。
pub const TEXT_HOVER_MAX_BODY_ROWS: usize = 10;

/// 补全弹层的一行几何（节点空间）。`bounds` 是整行（选中高亮底），
/// 文本框带内容与颜色，由场景绘制（不换行，超宽省略号截断）。
#[derive(Debug, Clone, PartialEq)]
pub struct TextCompletionRow {
    pub bounds: LayoutBox,
    pub label: ComponentTextRegion,
    /// 次要说明；`detail` 为空的候选没有。
    pub detail: Option<ComponentTextRegion>,
    /// 右对齐类型标注；所有候选的 kind 都为空时整列省略。
    pub kind: Option<ComponentTextRegion>,
    /// 文档行：label 行下方的次要色单行（`doc` 为空的候选没有；有文档
    /// 行的候选整行占两行高）。
    pub doc: Option<ComponentTextRegion>,
}

/// [`TextInputGeometry`] 的补全弹层几何。仅聚焦多行
/// 编辑器且候选会话非空时存在；绘制在编辑器所有覆盖层（折叠、诊断、
/// 行号）之上，点击命中与键盘交互由框架命令处理。
#[derive(Debug, Clone, PartialEq)]
pub struct TextCompletionPopup {
    pub panel: LayoutBox,
    /// 当前选中项的绝对候选下标。
    pub selected: usize,
    /// 第一条可见候选的绝对下标（滚动位置）。
    pub first_row: usize,
    pub rows: Vec<TextCompletionRow>,
    pub background: [f32; 4],
    pub border: [f32; 4],
    pub selected_background: [f32; 4],
    pub label_color: [f32; 4],
    pub detail_color: [f32; 4],
    pub kind_color: [f32; 4],
}

/// [`TextInputGeometry`] 的 hover 文档浮窗几何。宿主
/// 喂入 [`crate::TextArea::hover`] 时存在，纯展示；滚轮滚动由框架处理。
#[derive(Debug, Clone, PartialEq)]
pub struct TextHoverPopup {
    pub panel: LayoutBox,
    pub title: ComponentTextRegion,
    /// 可见正文行（按逻辑行滚动切片）。多行、超长裁剪，滚轮消费。
    pub body_rows: Vec<ComponentTextRegion>,
    pub background: [f32; 4],
    pub border: [f32; 4],
    pub title_color: [f32; 4],
    pub body_color: [f32; 4],
}

/// 宿主喂入的签名帮助。活动参数下标越界时由几何层钳到末参。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSignatureHelp {
    pub title: String,
    pub fn_doc: String,
    pub params: Vec<(String, String)>,
    pub active_index: usize,
}

impl TextSignatureHelp {
    pub fn new(
        title: impl Into<String>,
        fn_doc: impl Into<String>,
        params: Vec<(String, String)>,
        active_index: usize,
    ) -> Self {
        Self {
            title: title.into(),
            fn_doc: fn_doc.into(),
            params,
            active_index,
        }
    }
}

/// 签名帮助浮窗几何：签名行拆成前缀 / 活动参数 / 后缀，slot 140+。
#[derive(Debug, Clone, PartialEq)]
pub struct TextSignaturePopup {
    pub panel: LayoutBox,
    pub prefix: ComponentTextRegion,
    pub active: Option<ComponentTextRegion>,
    pub suffix: ComponentTextRegion,
    pub doc: Option<ComponentTextRegion>,
    pub background: [f32; 4],
    pub border: [f32; 4],
    pub active_background: [f32; 4],
}

/// Visual configuration for text-editing fields (`TextField`, `NumberInput`, `TextArea`).
#[derive(Debug, Clone, PartialEq)]
pub struct TextInputVisual {
    pub placeholder: Arc<str>,
    pub size: ControlSize,
    pub secure: bool,
    pub invalid: bool,
    /// Numeric spinner affordance at the trailing edge. `NumberInput` is a
    /// text input that also steps, so it reuses this visual instead of
    /// growing a second editable contract.
    pub steppers: bool,
    /// Optional display-only Unicode scalar limit, excluding IME preedit.
    pub character_counter: Option<usize>,
    /// 代码编辑器扩展：编译诊断 span 标记（含可选 message）。偏移由宿主
    /// 维护——文本变化后由宿主更新或清除，渲染层仅做越界钳制，不做偏移
    /// 迁移。Error/Warning 画 squiggle；有 message 时画行尾文案并可悬停。
    pub diagnostics: Arc<[TextDiagnosticSpan]>,
    /// 查找匹配高亮 span（普通匹配与当前匹配，见 [`TextMatchSpan`]）。
    /// 偏移同样由宿主维护。
    pub matches: Arc<[TextMatchSpan]>,
    /// 颜色装饰 span（行内色块，见 [`TextColorSwatchSpan`]）。偏移同样
    /// 由宿主维护；纯装饰不参与布局与命中，仅多行态派生几何。
    pub color_swatches: Arc<[TextColorSwatchSpan]>,
    /// Atomic inline chips (see [`TextAtomSpan`]). Hosts feed these with
    /// the committed token range plus display label/icon. Painters cover
    /// the token glyphs with a chip; close hits delete the range.
    pub atoms: Arc<[TextAtomSpan]>,
    /// 行号栏。行号绘制在节点左内边距区域，宿主需预留足够的 padding。
    pub line_numbers: bool,
    /// 缩进参考线。`Some(indent_unit)` 时在每个逻辑行的前导空白处按
    /// 缩进单位宽度画竖线（仅多行态生效）。
    pub indent_guides: Option<Arc<str>>,
    /// 代码折叠区间（见 [`TextCodeFold`]）。宿主在文本变化后重新喂；
    /// 哪些区间处于折叠态由组件内部维护，渲染按折叠后的视图展示。
    pub folds: Arc<[TextCodeFold]>,
    /// git gutter 标记（见 [`TextGitMark`]）。宿主在 git 状态与文本
    /// 变化后重新喂；行号无效或被折叠隐藏的标记在几何派生时静默跳过。
    pub git_marks: Arc<[TextGitMark]>,
    /// 多行编辑器的内部派生渲染选项（出现高亮、相对行号、空白字符
    /// 显示、wrap guide 列参考线）。全部默认关闭；开启的特征由世界侧
    /// 从输入状态派生几何，不给宿主增加喂入负担。
    pub editor_options: TextEditorRenderOptions,
}

impl TextInputVisual {
    /// A code editor (line-number gutter or code editing) draws editor
    /// chrome around the caret; prose fields such as chat composers do not.
    pub(crate) fn is_code_editor(&self) -> bool {
        self.line_numbers || self.indent_guides.is_some()
    }
}

/// How a menu row participates in selection.
///
/// AccessKit already maps a checkbox to Toggle and a radio button to
/// SelectionItem. A command stays a plain menu item: keyboard highlight is
/// focus, not a selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuItemMark {
    #[default]
    Command,
    /// Independent on/off. Projects as a checkbox.
    Check(bool),
    /// One choice in a group. The `true` row is the current selection and
    /// projects as a radio button.
    Radio(bool),
}

impl MenuItemMark {
    pub const fn role(self) -> AccessibilityRole {
        match self {
            Self::Command => AccessibilityRole::MenuItem,
            Self::Check(_) => AccessibilityRole::Checkbox,
            Self::Radio(_) => AccessibilityRole::Radio,
        }
    }

    /// `None` for a command. Checkbox and radio rows always publish a toggled
    /// state, including the off / not-current rows.
    pub const fn checked(self) -> Option<bool> {
        match self {
            Self::Command => None,
            Self::Check(on) | Self::Radio(on) => Some(on),
        }
    }

    /// Draw the check glyph only for the on / current row.
    pub const fn shows_mark(self) -> bool {
        matches!(self, Self::Check(true) | Self::Radio(true))
    }

    /// Keep a lane for the glyph on every row of a checkable or radio menu,
    /// so turning one row on does not shift the others.
    pub const fn reserves_lane(self) -> bool {
        !matches!(self, Self::Command)
    }

    /// Selection applies to the current radio. Commands and checkboxes do not
    /// claim `aria-selected`.
    pub const fn selected(self) -> Option<bool> {
        match self {
            Self::Radio(true) => Some(true),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectOptionData {
    pub label: Arc<str>,
    /// Fill-colour spans over [`Self::label`], whose text it repeats. Rows
    /// are data, not retained paragraphs: layout budgets `label`, and spans
    /// that shape, decorate or embed children do not apply here.
    pub content: Option<Arc<crate::InlineContent>>,
    pub hint: Option<Arc<str>>,
    pub disabled: bool,
    pub checked: bool,
    pub icon: Option<Icon>,
    /// A round host-texture picture in front of the label, in the icon's
    /// place (it wins over [`Self::icon`]). An empty or unregistered slot
    /// shows the placeholder circle, so the label stays where it would be.
    pub image: Option<crate::TextureSlotName>,
    /// Spoken name when [`Self::label`] is ambiguous. `None` keeps the label.
    pub accessible_name: Option<Arc<str>>,
    pub mark: MenuItemMark,
    /// The row's identity across changes to the list, such as a search that
    /// filters it. A keyed row keeps its accessibility node while rows before
    /// it come and go; an unkeyed row is known by its position.
    pub key: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuSurfaceKind {
    Popover,
    ActionMenu,
    ContextMenu,
    HoverCard,
}

/// Anchor for an in-flow trigger's overlay panel. The trigger node stays in
/// the host layout; items are placed at this origin as a viewport-fixed column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriggeredMenuOverlay {
    pub placement: PopoverPlacement,
    pub alignment: PopoverAlignment,
    pub width: f32,
    pub padding: f32,
    pub gap: f32,
    /// Minimum margin between the hanging surface and the viewport edges when anchored.
    pub viewport_inset: f32,
    /// The child that draws the trigger ([`crate::Popover::trigger_content`]):
    /// it stays in flow inside the trigger, shown while the surface is
    /// closed, and is not one of the items the surface places.
    pub trigger_content: Option<StableNodeId>,
    /// An icon trigger's glyph size ([`crate::Popover::trigger_icon_size`]);
    /// `None` keeps the standard trigger glyph.
    pub trigger_icon_size: Option<f32>,
    /// A labelled tool trigger ([`crate::Popover::trigger_tool`]): the gap
    /// between its glyph and its label. `None` for a glyph or a label alone.
    pub trigger_label_gap: Option<f32>,
    /// Visual mounting scope of the hanging popup surface and its items
    /// while the trigger stays in-flow.
    pub overlay_mount: nana_ui_core::OverlayMount,
    /// When true, the hit-test tree includes an invisible bridge strip spanning
    /// the gap between the trigger and the open hanging surface so hover-opened
    /// menus survive pointer traversal across the gap.
    pub hover_bridge: bool,
    /// Omit the outer popup card fill, border, and shadow so children can float
    /// directly over the canvas (e.g. standalone pill-capsule lists).
    pub bare_surface: bool,
}

/// An authored paint value a slot may carry to the scene. A theme reference
/// is not one: style resolution replaces those with the colour of the
/// node's scope, and one that reached a slot unresolved would be painted in
/// the default theme, so the slot falls back to the resolved colour.
pub(crate) fn authored_paint(
    paint: Option<nana_ui_core::PaintColor>,
) -> Option<nana_ui_core::PaintColor> {
    paint.filter(|paint| !paint.is_theme_dynamic())
}

/// `resolved` as a paint value: `authored` while `resolved` is still its
/// sRGB projection, else `resolved` itself.
fn in_authored_space(
    resolved: Option<[f32; 4]>,
    authored: Option<nana_ui_core::PaintColor>,
) -> Option<nana_ui_core::PaintColor> {
    let resolved = resolved?;
    Some(
        authored_paint(authored)
            .filter(|paint| paint.to_srgb() == resolved)
            .unwrap_or_else(|| resolved.into()),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComponentTextRegion {
    pub bounds: LayoutBox,
    pub content: TextValue,
    /// `None` is the node's text colour.
    pub color: Option<nana_ui_core::PaintColor>,
    pub font_size: f32,
    pub font_weight: Option<u16>,
}

/// A range's caution zone (`RangeField::caution_from`): the stretch of the
/// track from `from` to its end, in the theme's warning colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeCaution {
    /// Where it begins along the track, `0.0..1.0`.
    pub from: f32,
    /// The colour of the rail, the fill and the markers inside the zone.
    pub color: [f32; 4],
    /// The value is inside the zone on an enabled range: the thumb takes
    /// the colour in place of the accent.
    pub thumb: bool,
}

/// A range's value thumb (`RangeField::value_thumb`): a capsule as wide as
/// its widest value, at the current value, with the value written in it.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeValueThumb {
    /// The capsule's box. Its ends stay inside the track's lane: the
    /// range's `track` is the span its centre travels.
    pub capsule: LayoutBox,
    /// The value, centred in the capsule in the accent's text colour.
    pub text: ComponentTextRegion,
    /// The clear space the rail leaves on each side of the capsule.
    pub gap: f32,
    /// The value is being typed: the capsule is not drawn.
    pub editing: bool,
}

/// A trailing count label and the editor viewport it reserves. Derived from
/// committed text, independently of selection, scroll, and IME preedit.
#[derive(Debug, Clone, PartialEq)]
pub struct TextInputCharacterCounter {
    pub text: ComponentTextRegion,
    pub editor_bounds: LayoutBox,
}

/// A field's unit after its text ([`TextEditorRenderOptions::suffix`]) and
/// the editor viewport it leaves. Derived once, so the chrome, the text box
/// a pointer hits and the Scene clip agree on where the text stops.
#[derive(Debug, Clone, PartialEq)]
pub struct TextInputSuffix {
    pub text: ComponentTextRegion,
    pub editor_bounds: LayoutBox,
}

/// Button chrome drawn behind a component's own trigger, so a menu can look
/// pressable without the caller supplying a separate button node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComponentTriggerSurface {
    pub bounds: LayoutBox,
    pub background: Option<[f32; 4]>,
    pub border: Option<[f32; 4]>,
}

/// Resolved spinner chrome at the trailing edge of a numeric field.
///
/// Both halves stay drawn while the field is enabled; `increment_enabled` /
/// `decrement_enabled` only report whether the value can still move, so the
/// control does not resize as it reaches a bound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberSteppers {
    pub increment: LayoutBox,
    pub decrement: LayoutBox,
    pub increment_color: [f32; 4],
    pub decrement_color: [f32; 4],
    pub increment_enabled: bool,
    pub decrement_enabled: bool,
    pub glyph_size: f32,
}

impl NumberSteppers {
    /// Signed step count for a point, or `None` when it misses both halves.
    pub fn step_at(&self, x: f32, y: f32) -> Option<i32> {
        if contains(self.increment, x, y) {
            return self.increment_enabled.then_some(1);
        }
        if contains(self.decrement, x, y) {
            return self.decrement_enabled.then_some(-1);
        }
        None
    }

    /// Whether a point is on either half, enabled or not: a press there
    /// belongs to the spinner even when the value cannot move that way.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        contains(self.increment, x, y) || contains(self.decrement, x, y)
    }
}

fn contains(bounds: LayoutBox, x: f32, y: f32) -> bool {
    x >= bounds.x && x < bounds.x + bounds.width && y >= bounds.y && y < bounds.y + bounds.height
}

/// One axis of resolved scrollbar chrome.
///
/// `lane` is the band the bar is hovered and grabbed in; `track` is the
/// capsule painted behind the thumb, as long as the lane and as thick as the
/// active thumb; `thumb` is the draggable handle. All three share the lane's
/// centre line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollbarBar {
    pub lane: LayoutBox,
    pub track: LayoutBox,
    pub thumb: LayoutBox,
    /// `None` paints no track.
    pub track_background: Option<[f32; 4]>,
    pub thumb_background: [f32; 4],
    /// Hairline border width for [`Self::track_border`] / [`Self::thumb_border`].
    pub border_width: f32,
    /// Optional stroke around the track when painted.
    pub track_border: Option<[f32; 4]>,
    /// Optional stroke around the thumb.
    pub thumb_border: Option<[f32; 4]>,
    pub track_radius: f32,
    pub thumb_radius: f32,
    /// Smallest and largest content offsets this axis can reach.
    pub min_offset: f32,
    pub max_offset: f32,
}

impl ScrollbarBar {
    /// Position along the scrolling axis for a viewport point.
    pub fn axis_position(&self, axis: nana_ui_core::ScrollbarAxis, x: f32, y: f32) -> f32 {
        match axis {
            nana_ui_core::ScrollbarAxis::Horizontal => x,
            nana_ui_core::ScrollbarAxis::Vertical => y,
        }
    }

    /// Re-derive the axis track so drag maths stay in one place.
    pub fn track_geometry(
        &self,
        axis: nana_ui_core::ScrollbarAxis,
    ) -> nana_ui_core::ScrollbarTrack {
        match axis {
            nana_ui_core::ScrollbarAxis::Horizontal => nana_ui_core::ScrollbarTrack {
                origin: self.track.x,
                length: self.track.width,
                thumb_origin: self.thumb.x,
                thumb_length: self.thumb.width,
                min_offset: self.min_offset,
                max_offset: self.max_offset,
            },
            nana_ui_core::ScrollbarAxis::Vertical => nana_ui_core::ScrollbarTrack {
                origin: self.track.y,
                length: self.track.height,
                thumb_origin: self.thumb.y,
                thumb_length: self.thumb.height,
                min_offset: self.min_offset,
                max_offset: self.max_offset,
            },
        }
    }

    /// Whether a point is on the lane: the bar's hover and press target.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.lane.x
            && x < self.lane.x + self.lane.width
            && y >= self.lane.y
            && y < self.lane.y + self.lane.height
    }
}

/// Active horizontal and vertical scrollbar bars derived for a scroll container.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollbarBars {
    pub horizontal: Option<ScrollbarBar>,
    pub vertical: Option<ScrollbarBar>,
}

/// Where a scroll view's bars are heading: how present, and how grown on
/// each axis (`[horizontal, vertical]`), each `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScrollbarTargets {
    pub presence: f32,
    pub expand: [f32; 2],
}

impl ScrollbarTargets {
    /// Where bars of `visibility` head when the view asks to show them
    /// (`shown`) with a pointer on the `hot` lane or a thumb `dragging`.
    pub(crate) fn new(
        visibility: nana_ui_core::ScrollbarVisibility,
        shown: bool,
        hot: Option<nana_ui_core::ScrollbarAxis>,
        dragging: Option<nana_ui_core::ScrollbarAxis>,
    ) -> Self {
        use nana_ui_core::{ScrollbarAxis, ScrollbarVisibility};
        let presence = match visibility {
            ScrollbarVisibility::AutoHide => f32::from(u8::from(shown)),
            ScrollbarVisibility::Always => 1.0,
            ScrollbarVisibility::Hidden => 0.0,
        };
        let grown = |axis: ScrollbarAxis| {
            let engaged = hot == Some(axis) || dragging == Some(axis);
            f32::from(u8::from(
                engaged && visibility != ScrollbarVisibility::Hidden,
            ))
        };
        Self {
            presence,
            expand: [
                grown(ScrollbarAxis::Horizontal),
                grown(ScrollbarAxis::Vertical),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComponentElevation {
    pub color: nana_ui_core::PaintColor,
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_radius: f32,
    pub spread_radius: f32,
    /// CSS `box-shadow: inset`. Outset drop shadows keep this `false`.
    pub inset: bool,
}

impl ComponentElevation {
    /// One elevation step of a theme, as the scene consumes it.
    pub fn from_shadow(shadow: nana_ui_core::ShadowToken) -> Self {
        Self {
            color: nana_ui_core::PaintColor::srgb(shadow.color.as_rgba_array()),
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
            blur_radius: shadow.blur_radius,
            spread_radius: shadow.spread_radius,
            inset: shadow.inset,
        }
    }

    /// The **default theme's** lifted-surface shadow for `theme_mode`.
    ///
    /// Lilia `--shadow-surface`: `0 10px 30px -24px` (dark) / `0 10px 26px
    /// -24px` (light). The two used to be a `match theme_mode` written here,
    /// which made this function the authority on how high a menu floats. It is
    /// now [`ElevationRole::Surface`](nana_ui_core::ElevationRole) on the
    /// theme; callers holding a world should ask it via
    /// `world.theme().shadow(..)` so an installed theme can move the ramp.
    pub fn surface_shadow(theme_mode: nana_ui_core::ThemeAppearance) -> Self {
        Self::from_shadow(
            nana_ui_core::EffectTokens::for_appearance(theme_mode)
                .shadow(nana_ui_core::ElevationRole::Surface),
        )
    }

    pub fn from_box_shadow(shadow: nana_ui_core::BoxShadowSpec) -> Self {
        Self {
            color: shadow.color,
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
            blur_radius: shadow.blur_radius,
            spread_radius: shadow.spread_radius,
            inset: shadow.inset,
        }
    }
}

/// A thumb drawn as a ring that reads on whatever colour is under it: a
/// light ring between two thin dark edges, open in the middle so the colour
/// it marks shows through. The colours are the theme's media pair
/// ([`nana_ui_core::EffectTokens::media_foreground`] for the ring,
/// [`nana_ui_core::EffectTokens::media_scrim`] for the edges), light and dark
/// in every mode, because what the ring sits on is content, not the theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastRing {
    pub ring: [f32; 4],
    pub edge: [f32; 4],
}

impl ContrastRing {
    /// The ring a theme's effect tokens draw.
    pub fn from_effects(effects: nana_ui_core::EffectTokens) -> Self {
        Self {
            ring: effects.media_foreground.as_rgba_array(),
            edge: effects.media_scrim.as_rgba_array(),
        }
    }
}

/// Derived layout & paint geometry for a [`TextInputVisual`] field.
#[derive(Debug, Clone, PartialEq)]
pub struct TextInputGeometry {
    pub resize_grip: Option<LayoutBox>,
    pub character_counter: Option<TextInputCharacterCounter>,
    pub suffix: Option<TextInputSuffix>,
    pub text: ComponentTextRegion,
    pub multiline: bool,
    /// `None` for a single-line field, whose scroll only follows its caret.
    pub scroll: Option<TextInputScroll>,
    pub selection: Vec<LayoutBox>,
    pub caret: Option<LayoutBox>,
    /// 附加多光标（收起态）的 caret 矩形；主光标仍在 `caret`。
    pub additional_carets: Vec<LayoutBox>,
    /// 附加光标颜色（主光标 `caret_color` 的半透明变体，保持同形）。
    pub additional_caret_color: [f32; 4],
    pub preedit: Vec<LayoutBox>,
    /// 诊断下划线条带（节点空间矩形 + 已解析的颜色）。
    pub diagnostic_markers: Vec<(LayoutBox, [f32; 4])>,
    /// 行尾诊断文案（节点空间文字区域 + 已解析颜色）。
    pub diagnostic_labels: Vec<ComponentTextRegion>,
    /// 查找匹配高亮条带（节点空间矩形 + 已解析的颜色；`current` 为当前
    /// 匹配，绘制层级在普通匹配之上）。
    pub match_markers: Vec<TextMatchMarker>,
    /// 颜色装饰 swatch（节点空间矩形 + 宿主给定的颜色；单一批次绘制）。
    pub swatch_markers: Vec<(LayoutBox, [f32; 4])>,
    /// swatch 细描边的统一颜色（与空白字符 `whitespace_color` 同为
    /// 世界按令牌解析的共享色）。
    pub swatch_border_color: [f32; 4],
    /// Inline atom chips covering token glyphs (icon + label + close).
    pub atom_chips: Vec<TextAtomChip>,
    /// 光标所在行的低对比背景条。仅聚焦且选区收起时存在，占用选区层
    /// （选区与当前行条互斥）。
    pub caret_line: Option<(LayoutBox, [f32; 4])>,
    /// 光标相邻括号与其配对端的描边框（节点空间矩形 + 已解析的颜色）。
    pub bracket_markers: Vec<(LayoutBox, [f32; 4])>,
    /// 出现高亮填充条带（节点空间矩形 + 已解析的颜色；聚焦时存在，
    /// 弱于查找匹配的淡底色）。
    pub occurrence_markers: Vec<(LayoutBox, [f32; 4])>,
    /// 拖拽移动选中文本的落点指示线（节点空间细竖线 + 已解析的
    /// 颜色）。仅在选区拖拽态存在；纯视觉指示，无命中框。
    pub drop_indicator: Option<(LayoutBox, [f32; 4])>,
    /// 空白字符标记（节点空间字符单元矩形 + 种类；颜色统一由
    /// `whitespace_color` 给出，几何层按视口裁剪）。
    pub whitespace_marks: Vec<(LayoutBox, TextWhitespaceKind)>,
    pub whitespace_color: [f32; 4],
    /// wrap guide 全高竖线（节点空间矩形 + 已解析的颜色）。
    pub wrap_guides: Vec<(LayoutBox, [f32; 4])>,
    /// 缩进参考线竖线（节点空间矩形 + 已解析的颜色）。
    pub indent_guides: Vec<(LayoutBox, [f32; 4])>,
    /// 行号标签（节点空间 y，行号从 1 起）。
    pub line_labels: Vec<LineLabel>,
    /// 折叠几何：gutter 箭头（可点击切换）与折叠摘要标记命中框。
    pub folds: TextFoldGeometry,
    /// git gutter 竖条（按种类分组，节点空间矩形 + 已解析的颜色）。
    pub git_marks: TextGitGutterGeometry,
    /// 行号文本颜色与字号。
    pub line_labels_color: [f32; 4],
    pub line_labels_font_size: f32,
    /// 补全弹层（聚焦多行编辑器 + 非空候选会话时存在）。绘制在
    /// 全部编辑器覆盖层之上（slot 90+）。
    pub completion_popup: Option<TextCompletionPopup>,
    /// hover 文档浮窗（宿主喂入时存在，纯展示；slot 120+）。
    pub hover_popup: Option<TextHoverPopup>,
    /// 签名帮助浮窗（宿主喂入时存在，锚定 caret；slot 140+）。
    pub signature_popup: Option<TextSignaturePopup>,
    /// minimap 竖条（开启选项的多行编辑器存在；slot 70/71/72）。
    pub minimap: Option<TextMinimapGeometry>,
    /// sticky scroll 钉住行（开启选项且滚动视口落在宿主喂入的折叠区间
    /// 内部时存在；slot 80-82）。
    pub sticky_line: Option<TextStickyLineGeometry>,
    pub background: Option<nana_ui_core::PaintColor>,
    pub border: Option<nana_ui_core::PaintColor>,
    pub border_width: f32,
    pub focus_ring: Option<nana_ui_core::PaintColor>,
    pub selection_color: nana_ui_core::PaintColor,
    /// Resolved sRGB: the caret is drawn from the projection.
    pub caret_color: [f32; 4],
    pub preedit_color: [f32; 4],
    pub steppers: Option<NumberSteppers>,
}

/// An open Select, Dropdown or SearchDropdown menu.
///
/// Its rows keep their places in `options`, one per option the menu lists,
/// at `bounds` already moved by `scroll`. Only the part of a row inside
/// `viewport` is drawn and takes the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectMenuGeometry {
    pub surface: LayoutBox,
    /// The surface inside its border: where the rows scroll, cut and hit, as
    /// CSS clips a scroll container's content at its padding box.
    pub viewport: LayoutBox,
    pub border_width: f32,
    /// How far the rows are scrolled up, `0..=max_scroll` px.
    pub scroll: f32,
    /// How far the rows can scroll; `0` when the surface holds them all.
    pub max_scroll: f32,
    /// The bar beside rows that overflow, unless the theme hides scrollbars.
    /// The rows end where its lane starts.
    pub scrollbar: Option<ScrollbarBar>,
    pub elevation: ComponentElevation,
    pub background: [f32; 4],
    pub border: [f32; 4],
    pub options: Vec<SelectOptionGeometry>,
}

impl SelectMenuGeometry {
    /// Returns the retained row at its logical option index. Rows keep their
    /// option order even while their bounds move with scrolling or menu fit.
    pub fn option(&self, index: usize) -> Option<&SelectOptionGeometry> {
        self.options.get(index)
    }
}

/// How an open Select, Dropdown or SearchDropdown menu is scrolled and how
/// its scrollbar is held.
///
/// Interaction state, like the highlight: it starts over each time the menu
/// opens, and an application refresh that leaves the value and the options
/// alone keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SelectMenuScroll {
    /// How far the rows are scrolled up, px. `None` until the wheel, the
    /// scrollbar or the keyboard moves them, or the pointer moves the
    /// highlight and keeps them where they are drawn. Until then the menu
    /// shows its highlighted option, the chosen one as it opens, in the
    /// middle where the list allows. The menu clamps it to what its rows can
    /// scroll.
    pub offset: Option<f32>,
    /// The pointer is on the scrollbar's lane.
    pub hot: bool,
    /// The thumb is being dragged.
    pub drag: Option<SelectMenuDrag>,
}

/// The interaction state of a field that opens a list of options: whether the
/// list is open, which option the keyboard is on, and how the list is
/// scrolled.
///
/// `Select`, `Dropdown` and `SearchDropdown` each hold one. It is the user's,
/// not the application's: opening starts it over, closing clears it, and a
/// props refresh that leaves the value and the options alone carries it
/// across ([`ListboxState::carry`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ListboxState {
    pub opened: bool,
    /// The option the keyboard highlight is on, an index into the field's
    /// options.
    pub highlighted: Option<usize>,
    /// How the open list is scrolled. See [`SelectMenuScroll`].
    pub scroll: SelectMenuScroll,
}

impl ListboxState {
    /// Open with the highlight on `highlighted`, scrolled to show it.
    pub fn open(&mut self, highlighted: Option<usize>) {
        *self = Self {
            opened: true,
            highlighted,
            scroll: SelectMenuScroll::default(),
        };
    }

    /// Close and forget the highlight and the scroll. Whether it was open.
    pub fn close(&mut self) -> bool {
        let was_open = self.opened;
        *self = Self::default();
        was_open
    }

    /// Open with `highlighted` when `opened`, closed otherwise.
    pub fn set_opened(&mut self, opened: bool, highlighted: impl FnOnce() -> Option<usize>) {
        if opened {
            self.open(highlighted());
        } else {
            self.close();
        }
    }

    /// Move the highlight `delta` options on among the `len` that
    /// `selectable` admits, wrapping at the ends. Whether it moved; a closed
    /// list has no highlight to move.
    pub fn step(&mut self, len: usize, delta: i32, selectable: impl Fn(usize) -> bool) -> bool {
        if !self.opened {
            return false;
        }
        let next = crate::wrap_step::wrap_step(
            len,
            self.highlighted,
            crate::wrap_step::WrapStep::By(delta),
            selectable,
        );
        if next.is_none() || next == self.highlighted {
            return false;
        }
        self.highlighted = next;
        true
    }

    /// Take over the interaction `previous` was in the middle of.
    pub fn carry(&mut self, previous: &Self) {
        *self = *previous;
    }
}

/// The box, in a select field's own layout coordinates, its open menu can be
/// seen in: the window, cut by every clip above the field, through the
/// scroll offsets between them. The menu opens down or up into it and is
/// capped to it; a menu wider than its field (see
/// [`crate::Select::fit_options`]) stays between `left` and `right`.
///
/// It is taken when the field projects, and again after every layout pass
/// of its document that moves it (a resized window, a field or clip that
/// moved), so the menu flips and caps against the window it is in now. A page
/// scrolled under an open menu, which runs no layout, carries the menu with
/// its field until the menu next changes. Either way what is drawn and what
/// the pointer hits stay one geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectMenuRoom {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

/// A drag of an open menu's scrollbar thumb.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectMenuDrag {
    /// Where the thumb was taken, px below its top.
    pub grab: f32,
    /// The offset the press started from; a cancelled drag goes back to it.
    pub from: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectOptionGeometry {
    pub bounds: LayoutBox,
    pub label: ComponentTextRegion,
    /// Canonical rich label content; row chrome stays independent of its paint.
    pub rich_content: Option<Arc<crate::InlineContent>>,
    /// The option's hint at the row's end, quieter than the label. A select
    /// menu's row scrolled out of sight has none: nothing draws it.
    pub hint: Option<ComponentTextRegion>,
    pub selected: bool,
    pub checked: bool,
    pub disabled: bool,
    pub background: Option<[f32; 4]>,
    pub icon: Option<(Icon, LayoutBox, [f32; 4])>,
    pub image: Option<ComponentImage>,
}

/// A round host-texture picture in a row's leading lane: a menu row's or a
/// select field's avatar. Scene paints `placeholder` as the circle and the
/// slot over it (cover fit, the same `nana.host-texture` resource an
/// [`crate::Avatar`] of that slot paints), so an empty slot, or one the host
/// has not registered, still shows the circle and holds the label in place.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentImage {
    pub bounds: LayoutBox,
    /// The registry slot; empty paints only the placeholder.
    pub resource: crate::TextureSlotName,
    pub placeholder: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextHorizontalAlignment {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextVerticalAlignment {
    #[default]
    Top,
    Center,
    Bottom,
}

impl InteractionStyle {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

nana_ui_core::shared::shared_default!(InteractionStyle);

fn role_from_paint_slot(slot: Option<nana_ui_core::PaintColor>) -> Option<SemanticColorRole> {
    match slot {
        Some(nana_ui_core::PaintColor::ThemeRole { role }) => Some(role),
        _ => None,
    }
}

fn token_expr(token: nana_ui_core::ThemeToken) -> Option<nana_ui_core::ThemeExpr> {
    Some(nana_ui_core::ThemeExpr::token(token))
}

#[derive(Debug, Clone)]
pub struct NodeStyle {
    pub layout: Arc<LayoutStyle>,
    pub interaction: nana_ui_core::shared::Shared<InteractionStyle>,
    pub text_horizontal_alignment: TextHorizontalAlignment,
    pub text_vertical_alignment: TextVerticalAlignment,
    /// 节点自绘（Issue #217）。挂上后由 painter 决定这个节点自己的外观，
    /// 子节点照常绘制；见 [`crate::Painter`]。
    pub painter: Option<crate::NodePainter>,
    /// Sparse typed theme patch scoping this node and its descendants
    /// (`ThemeScope`, Issue #104), including subtree colour overrides (`colors`).
    pub theme_patch: Option<Arc<nana_ui_core::ThemePatch>>,
}

impl NodeStyle {
    /// Paint a bordered field's edge in each state from the theme's
    /// [`FieldChrome`](nana_ui_core::FieldChrome): the resting, hovered and
    /// focused edge (all the invalid edge on an invalid field), the focused
    /// fill and the disabled paint. Text inputs and select triggers are the
    /// same box and both come through here; what a control adds (an open
    /// edge, a placeholder colour) it writes afterwards.
    pub(crate) fn apply_field_states(&mut self, field: &nana_ui_core::FieldChrome, invalid: bool) {
        let edge = |role| Some(if invalid { field.invalid_border } else { role });
        self.set_border(edge(field.border));
        self.interaction.hovered.border = edge(field.hover_border);
        self.interaction.focused.border = edge(field.focus_border);
        self.interaction.focused.background_mix = Some(field.focus_background_mix);
        self.interaction.disabled = SemanticPaint {
            foreground: Some(field.disabled_foreground),
            background: Some(field.disabled_background),
            border: Some(field.disabled_border),
            ..SemanticPaint::default()
        };
    }

    /// Paint the frame of a field whose focus belongs to the parts inside
    /// it: the frame cannot be focused or disabled itself, so it wears those
    /// states of the [`FieldChrome`](nana_ui_core::FieldChrome) as its
    /// resting paint.
    pub(crate) fn apply_field_frame(
        &mut self,
        field: &nana_ui_core::FieldChrome,
        disabled: bool,
        focus_within: bool,
        invalid: bool,
    ) {
        if disabled {
            self.set_background(Some(field.disabled_background));
            self.set_border(Some(field.disabled_border));
            self.interaction.base.background_mix = None;
        } else if focus_within {
            self.set_border(Some(field.focus_border));
            self.interaction.base.background_mix = Some(field.focus_background_mix);
        }
        if invalid {
            self.set_border(Some(field.invalid_border));
        }
    }
}

impl Default for NodeStyle {
    fn default() -> Self {
        Self::visible()
    }
}

/// Field by field, with the layout compared by pointer first: a projection
/// usually hands back the very `Arc` the world holds, and `Arc`'s own
/// equality only takes that shortcut for `Eq` contents, which a layout of
/// floats is not.
impl PartialEq for NodeStyle {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            layout,
            interaction,
            text_horizontal_alignment,
            text_vertical_alignment,
            painter,
            theme_patch,
        } = self;
        text_horizontal_alignment == &other.text_horizontal_alignment
            && text_vertical_alignment == &other.text_vertical_alignment
            && interaction == &other.interaction
            && painter == &other.painter
            && theme_patch == &other.theme_patch
            && (Arc::ptr_eq(layout, &other.layout) || **layout == *other.layout)
    }
}

impl NodeStyle {
    /// Authored style that does not override any inherited computed field.
    ///
    /// Radius tiers and the other design-intent fields land in
    /// `resolved_layout`, not in [`ComputedStyle`], so they stay out of this
    /// check. A node that passes it resolves to its parent's computed style.
    pub(crate) fn computed_style_is_inherited(&self) -> bool {
        (layout_style_is_default(&self.layout) || !self.layout.overrides_computed_style())
            && self.interaction.is_shared_default()
            && self.theme_patch.is_none()
    }

    /// Resolve a theme elevation shadow (`ElevationRole::Surface` / `Overlay`) on
    /// this node's quad without a custom box-shadow painter.
    pub fn elevation(mut self, role: nana_ui_core::ElevationRole) -> Self {
        self.set_elevation(Some(role));
        self
    }

    /// Remove any theme elevation role on this node.
    pub fn clear_elevation(mut self) -> Self {
        self.set_elevation(None);
        self
    }

    /// Set or clear the theme elevation role stored on `self.layout.paint.elevation`.
    pub fn set_elevation(&mut self, role: Option<nana_ui_core::ElevationRole>) {
        if self.layout.paint.elevation != role {
            Arc::make_mut(&mut self.layout).paint.elevation = role;
        }
    }

    /// The theme elevation role requested on this style, if any.
    pub fn elevation_role(&self) -> Option<nana_ui_core::ElevationRole> {
        self.layout.paint.elevation
    }

    /// This style with what `over` sets written over it, the way an
    /// application's style overlays a component's recipe: each design step
    /// and colour `over` names replaces this one's, each interaction state's
    /// paint is overlaid ([`SemanticPaint::overlay`]), and each layout field
    /// `over` sets (one that differs from the default layout) replaces this
    /// one's, a nested struct field by field. Anything `over` leaves unset
    /// stays as it was, the hover and press washes included.
    ///
    /// A step yields to a number `over` writes for what it decides: a
    /// corner radius (`layout.border_radius`, `layout.paint.border_radii`)
    /// drops this style's theme radius / shape expressions, a `layout.height`
    /// drops its control height expression, and a literal CSS declaration
    /// clears its matching theme expression.
    pub(crate) fn overlaid(self, over: &NodeStyle) -> NodeStyle {
        let layout = &over.layout;
        let interaction = if self.interaction.is_shared_default() {
            over.interaction.clone()
        } else if over.interaction.is_shared_default() {
            self.interaction.clone()
        } else {
            InteractionStyle {
                base: self.interaction.base.overlay(over.interaction.base),
                selected: self.interaction.selected.overlay(over.interaction.selected),
                selected_hovered: self
                    .interaction
                    .selected_hovered
                    .overlay(over.interaction.selected_hovered),
                selected_pressed: self
                    .interaction
                    .selected_pressed
                    .overlay(over.interaction.selected_pressed),
                hovered: self.interaction.hovered.overlay(over.interaction.hovered),
                pressed: self.interaction.pressed.overlay(over.interaction.pressed),
                focused: self.interaction.focused.overlay(over.interaction.focused),
                disabled: self.interaction.disabled.overlay(over.interaction.disabled),
            }
            .into()
        };
        let unset = NodeStyle::default();
        NodeStyle {
            layout: if layout_style_is_default(layout) {
                self.layout
            } else {
                let mut merged = self.layout.overlaid(layout);
                merged.theme.clear_over_numbers(layout);
                if layout.height.is_some()
                    && layout.theme.min_height.is_none()
                    && merged
                        .theme
                        .min_height
                        .as_ref()
                        .and_then(|e| e.single_token())
                        .is_some_and(|t| matches!(t, nana_ui_core::ThemeToken::Control(_)))
                {
                    merged.theme.min_height = None;
                }
                Arc::new(merged)
            },
            interaction,
            text_horizontal_alignment: if over.text_horizontal_alignment
                == unset.text_horizontal_alignment
            {
                self.text_horizontal_alignment
            } else {
                over.text_horizontal_alignment
            },
            text_vertical_alignment: if over.text_vertical_alignment
                == unset.text_vertical_alignment
            {
                self.text_vertical_alignment
            } else {
                over.text_vertical_alignment
            },
            painter: over.painter.clone().or(self.painter),
            theme_patch: match (&over.theme_patch, &self.theme_patch) {
                (Some(over_patch), Some(base_patch)) => Some(Arc::new(over_patch.over(base_patch))),
                (Some(over_patch), None) => Some(Arc::clone(over_patch)),
                (None, base) => base.clone(),
            },
        }
    }

    pub fn visible() -> Self {
        Self {
            layout: Arc::clone(&DEFAULT_LAYOUT_STYLE),
            interaction: Default::default(),
            text_horizontal_alignment: TextHorizontalAlignment::Start,
            text_vertical_alignment: TextVerticalAlignment::Top,
            painter: None,
            theme_patch: None,
        }
    }

    /// The layout to edit in place, copied first if another style shares it
    /// (`Arc::make_mut`), so the shared default is never written through.
    pub fn layout_mut(&mut self) -> &mut LayoutStyle {
        Arc::make_mut(&mut self.layout)
    }

    /// 挂上节点自绘。见 [`crate::Painter`]。
    pub fn painter(mut self, painter: impl Into<crate::NodePainter>) -> Self {
        self.painter = Some(painter.into());
        self
    }

    /// Attach a subtree theme patch (`ThemeScope`, Issue #104).
    ///
    /// Passing an empty patch leaves the inherited theme unchanged.
    pub fn theme_patch(mut self, patch: nana_ui_core::ThemePatch) -> Self {
        self.theme_patch = (!patch.is_empty()).then(|| Arc::new(patch));
        self
    }

    /// Subtree color overrides stored in `self.theme_patch`, if any.
    pub fn theme_colors(&self) -> Option<&nana_ui_core::ColorOverrides> {
        self.theme_patch.as_ref().and_then(|p| p.colors.as_ref())
    }

    /// Replace or clear subtree color overrides inside `self.theme_patch`.
    pub fn set_theme_colors(&mut self, overrides: Option<nana_ui_core::ColorOverrides>) {
        match overrides.filter(|o| !o.is_empty()) {
            Some(colors) => {
                let mut next = self
                    .theme_patch
                    .as_deref()
                    .cloned()
                    .unwrap_or_else(nana_ui_core::ThemePatch::new);
                next.colors = Some(colors);
                self.theme_patch = Some(Arc::new(next));
            }
            None => {
                if let Some(prev) = &self.theme_patch
                    && prev.colors.is_some()
                {
                    let mut next = (**prev).clone();
                    next.colors = None;
                    self.theme_patch = (!next.is_empty()).then(|| Arc::new(next));
                }
            }
        }
    }

    /// Merge `overrides` on top of any existing `self.theme_patch` colors.
    pub fn merge_theme_colors(&mut self, overrides: nana_ui_core::ColorOverrides) {
        if overrides.is_empty() {
            return;
        }
        let next = self
            .theme_patch
            .as_deref()
            .cloned()
            .unwrap_or_else(nana_ui_core::ThemePatch::new)
            .with_colors(overrides);
        self.theme_patch = (!next.is_empty()).then(|| Arc::new(next));
    }

    /// Bind a layout field to an expression resolved against the installed theme.
    pub fn theme(
        mut self,
        property: nana_ui_core::ThemeProperty,
        expression: impl Into<nana_ui_core::ThemeExpr>,
    ) -> Self {
        Arc::make_mut(&mut self.layout)
            .theme
            .set(property, Some(expression.into()));
        self
    }

    pub fn foreground_role(&self) -> Option<SemanticColorRole> {
        role_from_paint_slot(self.layout.paint_colors.color)
    }

    pub fn set_foreground(&mut self, role: Option<SemanticColorRole>) {
        let color = role.map(nana_ui_core::PaintColor::theme_role);
        if self.layout.paint_colors.color != color {
            Arc::make_mut(&mut self.layout).paint_colors.color = color;
        }
    }

    pub fn background_role(&self) -> Option<SemanticColorRole> {
        role_from_paint_slot(self.layout.paint_colors.background)
    }

    pub fn set_background(&mut self, role: Option<SemanticColorRole>) {
        let color = role.map(nana_ui_core::PaintColor::theme_role);
        if self.layout.paint_colors.background != color {
            Arc::make_mut(&mut self.layout).paint_colors.background = color;
        }
    }

    pub fn border_role(&self) -> Option<SemanticColorRole> {
        role_from_paint_slot(self.layout.paint_colors.border)
    }

    pub fn set_border(&mut self, role: Option<SemanticColorRole>) {
        let color = role.map(nana_ui_core::PaintColor::theme_role);
        if self.layout.paint_colors.border != color {
            Arc::make_mut(&mut self.layout).paint_colors.border = color;
        }
    }

    pub fn ring_role(&self) -> Option<SemanticColorRole> {
        role_from_paint_slot(self.layout.paint_colors.outline)
    }

    pub fn set_ring(&mut self, role: Option<SemanticColorRole>) {
        let color = role.map(nana_ui_core::PaintColor::theme_role);
        if self.layout.paint_colors.outline != color {
            Arc::make_mut(&mut self.layout).paint_colors.outline = color;
        }
    }

    pub fn type_role_step(&self) -> Option<nana_ui_core::TypeRole> {
        match self
            .layout
            .theme
            .font_size
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Type(role)) => Some(role),
            _ => None,
        }
    }

    pub fn set_type_role(&mut self, role: Option<nana_ui_core::TypeRole>) {
        let expr = role.and_then(|r| token_expr(nana_ui_core::ThemeToken::Type(r)));
        if self.layout.theme.font_size != expr {
            Arc::make_mut(&mut self.layout).theme.font_size = expr;
        }
    }

    /// Name the type step instead of spending it.
    pub fn type_role(mut self, role: nana_ui_core::TypeRole) -> Self {
        self.set_type_role(Some(role));
        self
    }

    pub fn type_weight_step(&self) -> Option<nana_ui_core::TextWeight> {
        match self
            .layout
            .theme
            .font_weight
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Weight(w)) => Some(w),
            _ => None,
        }
    }

    pub fn set_type_weight(&mut self, weight: Option<nana_ui_core::TextWeight>) {
        let expr = weight.and_then(|w| token_expr(nana_ui_core::ThemeToken::Weight(w)));
        if self.layout.theme.font_weight != expr {
            Arc::make_mut(&mut self.layout).theme.font_weight = expr;
        }
    }

    /// Name the weight step.
    pub fn type_weight(mut self, weight: nana_ui_core::TextWeight) -> Self {
        self.set_type_weight(Some(weight));
        self
    }

    pub fn gap_step_value(&self) -> Option<nana_ui_core::SpacingStep> {
        match self
            .layout
            .theme
            .gap
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Space(step)) => Some(step),
            _ => None,
        }
    }

    pub fn set_gap_step(&mut self, step: Option<nana_ui_core::SpacingStep>) {
        let expr = step.and_then(|s| token_expr(nana_ui_core::ThemeToken::Space(s)));
        if self.layout.theme.gap != expr {
            Arc::make_mut(&mut self.layout).theme.gap = expr;
        }
    }

    /// Name the gap step between children, or the [`nana_ui_core::SpacingRole`]
    /// that stands for it.
    pub fn gap_step(mut self, step: impl Into<nana_ui_core::SpacingStep>) -> Self {
        self.set_gap_step(Some(step.into()));
        self
    }

    pub fn padding_step_value(&self) -> Option<[nana_ui_core::SpacingStep; 2]> {
        let x = match self
            .layout
            .theme
            .padding_left
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Space(step)) => step,
            _ => return None,
        };
        let y = match self
            .layout
            .theme
            .padding_top
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Space(step)) => step,
            _ => return None,
        };
        Some([x, y])
    }

    pub fn set_padding_step(&mut self, steps: Option<[nana_ui_core::SpacingStep; 2]>) {
        let layout = Arc::make_mut(&mut self.layout);
        match steps {
            Some([x, y]) => {
                let x_expr = token_expr(nana_ui_core::ThemeToken::Space(x));
                let y_expr = token_expr(nana_ui_core::ThemeToken::Space(y));
                layout.padding = None;
                layout.theme.padding = None;
                layout.theme.padding_left = x_expr.clone();
                layout.theme.padding_right = x_expr;
                layout.theme.padding_top = y_expr.clone();
                layout.theme.padding_bottom = y_expr;
            }
            None => {
                layout.theme.padding_left = None;
                layout.theme.padding_right = None;
                layout.theme.padding_top = None;
                layout.theme.padding_bottom = None;
            }
        }
    }

    /// Name the inset steps, horizontal then vertical.
    pub fn padding_step(
        mut self,
        x: nana_ui_core::SpacingStep,
        y: nana_ui_core::SpacingStep,
    ) -> Self {
        self.set_padding_step(Some([x, y]));
        self
    }

    pub fn radius_tier(&self) -> Option<nana_ui_core::RadiusTier> {
        match self
            .layout
            .theme
            .border_radius
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Radius(tier)) => Some(tier),
            _ => None,
        }
    }

    pub fn set_radius(&mut self, tier: Option<nana_ui_core::RadiusTier>) {
        match tier {
            Some(tier) => {
                let expr = token_expr(nana_ui_core::ThemeToken::Radius(tier));
                if self.layout.theme.border_radius != expr {
                    Arc::make_mut(&mut self.layout).theme.border_radius = expr;
                }
            }
            None => {
                if self.radius_tier().is_some() {
                    Arc::make_mut(&mut self.layout).theme.border_radius = None;
                }
            }
        }
    }

    /// Name the radius step instead of spending it.
    pub fn radius(mut self, tier: nana_ui_core::RadiusTier) -> Self {
        self.set_radius(Some(tier));
        self
    }

    pub fn shape_role(&self) -> Option<nana_ui_core::ShapeRole> {
        match self
            .layout
            .theme
            .border_radius
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Shape(role)) => Some(role),
            _ => None,
        }
    }

    pub fn set_shape(&mut self, role: Option<nana_ui_core::ShapeRole>) {
        match role {
            Some(role) => {
                let expr = token_expr(nana_ui_core::ThemeToken::Shape(role));
                if self.layout.theme.border_radius != expr {
                    Arc::make_mut(&mut self.layout).theme.border_radius = expr;
                }
            }
            None => {
                if self.shape_role().is_some() {
                    Arc::make_mut(&mut self.layout).theme.border_radius = None;
                }
            }
        }
    }

    /// Name the component whose corner this is, so the installed theme's
    /// [`nana_ui_core::ShapeRecipe`] picks the step.
    pub fn shape(mut self, role: nana_ui_core::ShapeRole) -> Self {
        self.set_shape(Some(role));
        self
    }

    /// Drop every corner intent — radius, corner radii and shape — so the box
    /// is square unless its layout writes a literal radius.
    pub fn clear_corners(&mut self) {
        let theme = &self.layout.theme;
        if theme.has_radius() {
            let layout = Arc::make_mut(&mut self.layout);
            layout.theme.border_radius = None;
            layout.theme.border_top_left_radius = None;
            layout.theme.border_top_right_radius = None;
            layout.theme.border_bottom_right_radius = None;
            layout.theme.border_bottom_left_radius = None;
        }
    }

    pub fn corner_radii_tiers(&self) -> Option<[Option<nana_ui_core::RadiusTier>; 4]> {
        fn corner(
            expr: Option<&nana_ui_core::ThemeExpr>,
        ) -> Option<Option<nana_ui_core::RadiusTier>> {
            let expr = expr?;
            match expr.single_token() {
                Some(nana_ui_core::ThemeToken::Radius(tier)) => Some(Some(tier)),
                None if expr.terms.is_empty() && expr.constant == 0.0 => Some(None),
                _ => None,
            }
        }
        let t = &self.layout.theme;
        Some([
            corner(t.border_top_left_radius.as_ref())?,
            corner(t.border_top_right_radius.as_ref())?,
            corner(t.border_bottom_right_radius.as_ref())?,
            corner(t.border_bottom_left_radius.as_ref())?,
        ])
    }

    pub fn set_corner_radii(&mut self, tiers: Option<[Option<nana_ui_core::RadiusTier>; 4]>) {
        let layout = Arc::make_mut(&mut self.layout);
        match tiers {
            Some([tl, tr, br, bl]) => {
                let encode = |tier: Option<nana_ui_core::RadiusTier>| match tier {
                    Some(t) => token_expr(nana_ui_core::ThemeToken::Radius(t)),
                    None => Some(nana_ui_core::ThemeExpr::px(0.0)),
                };
                layout.theme.border_top_left_radius = encode(tl);
                layout.theme.border_top_right_radius = encode(tr);
                layout.theme.border_bottom_right_radius = encode(br);
                layout.theme.border_bottom_left_radius = encode(bl);
            }
            None => {
                layout.theme.border_top_left_radius = None;
                layout.theme.border_top_right_radius = None;
                layout.theme.border_bottom_right_radius = None;
                layout.theme.border_bottom_left_radius = None;
            }
        }
    }

    /// Name a radius step per corner.
    pub fn corner_radii(mut self, tiers: [Option<nana_ui_core::RadiusTier>; 4]) -> Self {
        self.set_corner_radii(Some(tiers));
        self
    }

    pub fn control_height_step(&self) -> Option<nana_ui_core::ControlHeight> {
        if let Some(nana_ui_core::ThemeToken::Control(size)) = self
            .layout
            .theme
            .height
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            return Some(nana_ui_core::ControlHeight::Exact(size));
        }
        if let Some(nana_ui_core::ThemeToken::Control(size)) = self
            .layout
            .theme
            .min_height
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            return Some(nana_ui_core::ControlHeight::Min(size));
        }
        None
    }

    pub fn set_control_height(&mut self, height: Option<nana_ui_core::ControlHeight>) {
        let layout = Arc::make_mut(&mut self.layout);
        if matches!(
            layout
                .theme
                .height
                .as_ref()
                .and_then(nana_ui_core::ThemeExpr::single_token),
            Some(nana_ui_core::ThemeToken::Control(_))
        ) {
            layout.theme.height = None;
        }
        if matches!(
            layout
                .theme
                .min_height
                .as_ref()
                .and_then(nana_ui_core::ThemeExpr::single_token),
            Some(nana_ui_core::ThemeToken::Control(_))
        ) {
            layout.theme.min_height = None;
        }
        match height {
            Some(nana_ui_core::ControlHeight::Exact(size)) => {
                layout.theme.height = token_expr(nana_ui_core::ThemeToken::Control(size));
            }
            Some(nana_ui_core::ControlHeight::Min(size)) => {
                layout.theme.min_height = token_expr(nana_ui_core::ThemeToken::Control(size));
            }
            None => {}
        }
    }

    /// Name the control-height step.
    pub fn control_height(mut self, height: nana_ui_core::ControlHeight) -> Self {
        self.set_control_height(Some(height));
        self
    }

    pub fn control_padding_x_step(&self) -> Option<nana_ui_core::ControlPadding> {
        match self
            .layout
            .theme
            .padding_left
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::ControlPadding(p)) => Some(p),
            _ => None,
        }
    }

    pub fn set_control_padding_x(&mut self, padding: Option<nana_ui_core::ControlPadding>) {
        match padding {
            Some(p) => {
                let expr = token_expr(nana_ui_core::ThemeToken::ControlPadding(p));
                let layout = Arc::make_mut(&mut self.layout);
                layout.theme.padding_left = expr.clone();
                layout.theme.padding_right = expr;
            }
            None => {
                let layout = &self.layout;
                let clear_l = matches!(
                    layout
                        .theme
                        .padding_left
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::ControlPadding(_))
                );
                let clear_r = matches!(
                    layout
                        .theme
                        .padding_right
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::ControlPadding(_))
                );
                if clear_l || clear_r {
                    let layout = Arc::make_mut(&mut self.layout);
                    if clear_l {
                        layout.theme.padding_left = None;
                    }
                    if clear_r {
                        layout.theme.padding_right = None;
                    }
                }
            }
        }
    }

    /// Name the horizontal-inset step.
    pub fn control_padding_x(mut self, padding: nana_ui_core::ControlPadding) -> Self {
        self.set_control_padding_x(Some(padding));
        self
    }

    pub fn control_padding_y_step(&self) -> Option<nana_ui_core::ControlPadding> {
        match self
            .layout
            .theme
            .padding_top
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::ControlPadding(p)) => Some(p),
            _ => None,
        }
    }

    pub fn set_control_padding_y(&mut self, padding: Option<nana_ui_core::ControlPadding>) {
        match padding {
            Some(p) => {
                let expr = token_expr(nana_ui_core::ThemeToken::ControlPadding(p));
                let layout = Arc::make_mut(&mut self.layout);
                layout.theme.padding_top = expr.clone();
                layout.theme.padding_bottom = expr;
            }
            None => {
                let layout = &self.layout;
                let clear_t = matches!(
                    layout
                        .theme
                        .padding_top
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::ControlPadding(_))
                );
                let clear_b = matches!(
                    layout
                        .theme
                        .padding_bottom
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::ControlPadding(_))
                );
                if clear_t || clear_b {
                    let layout = Arc::make_mut(&mut self.layout);
                    if clear_t {
                        layout.theme.padding_top = None;
                    }
                    if clear_b {
                        layout.theme.padding_bottom = None;
                    }
                }
            }
        }
    }

    /// Name the vertical-inset step.
    pub fn control_padding_y(mut self, padding: nana_ui_core::ControlPadding) -> Self {
        self.set_control_padding_y(Some(padding));
        self
    }

    pub fn surface_padding_step(&self) -> Option<nana_ui_core::SurfacePadding> {
        match self
            .layout
            .theme
            .padding_left
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::SurfacePaddingX(p)) => Some(p),
            _ => None,
        }
    }

    pub fn set_surface_padding(&mut self, padding: Option<nana_ui_core::SurfacePadding>) {
        match padding {
            Some(p) => {
                let x = token_expr(nana_ui_core::ThemeToken::SurfacePaddingX(p));
                let y = match p {
                    nana_ui_core::SurfacePadding::Panel => {
                        token_expr(nana_ui_core::ThemeToken::SurfacePaddingY(p))
                    }
                    nana_ui_core::SurfacePadding::PanelX => None,
                };
                let layout = Arc::make_mut(&mut self.layout);
                layout.theme.padding_left = x.clone();
                layout.theme.padding_right = x;
                if y.is_some()
                    || matches!(
                        layout
                            .theme
                            .padding_top
                            .as_ref()
                            .and_then(nana_ui_core::ThemeExpr::single_token),
                        Some(nana_ui_core::ThemeToken::SurfacePaddingY(_))
                    )
                {
                    layout.theme.padding_top = y.clone();
                    layout.theme.padding_bottom = y;
                }
            }
            None => {
                let layout = &self.layout;
                let has_x = matches!(
                    layout
                        .theme
                        .padding_left
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::SurfacePaddingX(_))
                );
                let has_y = matches!(
                    layout
                        .theme
                        .padding_top
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::SurfacePaddingY(_))
                );
                if has_x || has_y {
                    let layout = Arc::make_mut(&mut self.layout);
                    if has_x {
                        layout.theme.padding_left = None;
                        layout.theme.padding_right = None;
                    }
                    if has_y {
                        layout.theme.padding_top = None;
                        layout.theme.padding_bottom = None;
                    }
                }
            }
        }
    }

    /// Name the panel inset.
    pub fn surface_padding(mut self, padding: nana_ui_core::SurfacePadding) -> Self {
        self.set_surface_padding(Some(padding));
        self
    }

    pub fn square_size(&self) -> Option<nana_ui_core::SquareSize> {
        match self
            .layout
            .theme
            .min_width
            .as_ref()
            .and_then(nana_ui_core::ThemeExpr::single_token)
        {
            Some(nana_ui_core::ThemeToken::Square(size)) => Some(size),
            _ => None,
        }
    }

    pub fn set_square(&mut self, size: Option<nana_ui_core::SquareSize>) {
        match size {
            Some(s) => {
                let expr = token_expr(nana_ui_core::ThemeToken::Square(s));
                let layout = Arc::make_mut(&mut self.layout);
                layout.theme.min_width = expr.clone();
                layout.theme.min_height = expr;
            }
            None => {
                let clear_w = matches!(
                    self.layout
                        .theme
                        .min_width
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::Square(_))
                );
                let clear_h = matches!(
                    self.layout
                        .theme
                        .min_height
                        .as_ref()
                        .and_then(nana_ui_core::ThemeExpr::single_token),
                    Some(nana_ui_core::ThemeToken::Square(_))
                );
                if clear_w || clear_h {
                    let layout = Arc::make_mut(&mut self.layout);
                    if clear_w {
                        layout.theme.min_width = None;
                    }
                    if clear_h {
                        layout.theme.min_height = None;
                    }
                }
            }
        }
    }

    /// Name the square min box.
    pub fn square(mut self, size: nana_ui_core::SquareSize) -> Self {
        self.set_square(Some(size));
        self
    }

    /// Resolve a background mix from the current theme, before interaction overrides.
    pub fn surface_mix(mut self, mix: nana_ui_core::SemanticColorMix) -> Self {
        self.interaction.base.background = None;
        self.interaction.base.background_mix = Some(mix);
        self
    }

    /// A border in a theme-relative mix, colour and width together. Like
    /// [`Self::border`] it takes layout space.
    pub fn border_mix(mut self, mix: nana_ui_core::SemanticColorMix, width: f32) -> Self {
        self.interaction.base.border = None;
        self.interaction.base.border_mix = Some(mix);
        Arc::make_mut(&mut self.layout).border_width = Some(width.max(0.0));
        self
    }

    /// Set semantic foreground color role (builder).
    pub fn foreground(mut self, role: SemanticColorRole) -> Self {
        self.set_foreground(Some(role));
        self
    }

    pub fn with_foreground(mut self, role: Option<SemanticColorRole>) -> Self {
        self.set_foreground(role);
        self
    }

    pub fn with_background(mut self, role: Option<SemanticColorRole>) -> Self {
        self.set_background(role);
        self
    }

    pub fn with_border_role(mut self, role: Option<SemanticColorRole>) -> Self {
        self.set_border(role);
        self
    }

    pub fn with_ring_role(mut self, role: Option<SemanticColorRole>) -> Self {
        self.set_ring(role);
        self
    }

    pub fn with_radius(mut self, tier: Option<nana_ui_core::RadiusTier>) -> Self {
        self.set_radius(tier);
        self
    }

    pub fn with_shape(mut self, role: Option<nana_ui_core::ShapeRole>) -> Self {
        self.set_shape(role);
        self
    }

    pub fn with_corner_radii(
        mut self,
        tiers: Option<[Option<nana_ui_core::RadiusTier>; 4]>,
    ) -> Self {
        self.set_corner_radii(tiers);
        self
    }

    pub fn with_control_height(mut self, height: Option<nana_ui_core::ControlHeight>) -> Self {
        self.set_control_height(height);
        self
    }

    pub fn with_control_padding_x(mut self, padding: Option<nana_ui_core::ControlPadding>) -> Self {
        self.set_control_padding_x(padding);
        self
    }

    pub fn with_control_padding_y(mut self, padding: Option<nana_ui_core::ControlPadding>) -> Self {
        self.set_control_padding_y(padding);
        self
    }

    pub fn with_surface_padding(mut self, padding: Option<nana_ui_core::SurfacePadding>) -> Self {
        self.set_surface_padding(padding);
        self
    }

    pub fn with_square(mut self, size: Option<nana_ui_core::SquareSize>) -> Self {
        self.set_square(size);
        self
    }

    pub fn with_type_role(mut self, role: Option<nana_ui_core::TypeRole>) -> Self {
        self.set_type_role(role);
        self
    }

    pub fn with_type_weight(mut self, weight: Option<nana_ui_core::TextWeight>) -> Self {
        self.set_type_weight(weight);
        self
    }

    pub fn with_gap_step(mut self, step: Option<nana_ui_core::SpacingStep>) -> Self {
        self.set_gap_step(step);
        self
    }

    pub fn with_padding_step(mut self, steps: Option<[nana_ui_core::SpacingStep; 2]>) -> Self {
        self.set_padding_step(steps);
        self
    }

    /// 设置语义背景色角色。
    pub fn surface(mut self, role: SemanticColorRole) -> Self {
        self.set_background(Some(role));
        self.interaction.base.background = None;
        self.interaction.base.background_mix = None;
        self
    }

    /// Set an explicit non-semantic sRGB `[r, g, b, a]` background fill,
    /// routed through `layout.paint_colors.background` (`PaintColor::Srgb`) so
    /// theme switches leave it untouched and `Arc<LayoutStyle>` sharing stays intact.
    pub fn surface_rgba(mut self, rgba: [f32; 4]) -> Self {
        self.set_surface_rgba(Some(rgba));
        self
    }

    /// Set or clear an explicit sRGB background fill on `layout.paint_colors.background`.
    pub fn set_surface_rgba(&mut self, rgba: Option<[f32; 4]>) {
        let color = rgba.map(nana_ui_core::PaintColor::srgb);
        if self.layout.paint_colors.background != color {
            Arc::make_mut(&mut self.layout).paint_colors.background = color;
        }
    }

    /// Set an explicit non-semantic sRGB `[r, g, b, a]` foreground/text color,
    /// routed through `layout.paint_colors.color` (`PaintColor::Srgb`).
    pub fn foreground_rgba(mut self, rgba: [f32; 4]) -> Self {
        self.set_foreground_rgba(Some(rgba));
        self
    }

    /// Set or clear an explicit sRGB foreground color on `layout.paint_colors.color`.
    pub fn set_foreground_rgba(&mut self, rgba: Option<[f32; 4]>) {
        let color = rgba.map(nana_ui_core::PaintColor::srgb);
        if self.layout.paint_colors.color != color {
            Arc::make_mut(&mut self.layout).paint_colors.color = color;
        }
    }

    /// Set an explicit non-semantic sRGB `[r, g, b, a]` border color and width,
    /// routed through `layout.paint_colors.border` (`PaintColor::Srgb`).
    pub fn border_rgba(mut self, rgba: [f32; 4], width: f32) -> Self {
        let color = Some(nana_ui_core::PaintColor::srgb(rgba));
        let width = Some(width.max(0.0));
        if self.layout.paint_colors.border != color || self.layout.border_width != width {
            let layout = Arc::make_mut(&mut self.layout);
            layout.paint_colors.border = color;
            layout.border_width = width;
        }
        self
    }

    /// Set or clear an explicit sRGB border color on `layout.paint_colors.border`.
    pub fn set_border_rgba(&mut self, rgba: Option<[f32; 4]>) {
        let color = rgba.map(nana_ui_core::PaintColor::srgb);
        if self.layout.paint_colors.border != color {
            Arc::make_mut(&mut self.layout).paint_colors.border = color;
        }
    }

    /// Set an explicit non-semantic sRGB `[r, g, b, a]` outline/ring color and width,
    /// routed through `layout.paint_colors.outline` (`PaintColor::Srgb`).
    pub fn ring_rgba(mut self, rgba: [f32; 4], width: f32) -> Self {
        let width = width.max(0.0);
        let color = (width > 0.0).then(|| nana_ui_core::PaintColor::srgb(rgba));
        let outline = nana_ui_core::OutlineSpec {
            width,
            style: if width > 0.0 {
                nana_ui_core::OutlineStyle::Solid
            } else {
                nana_ui_core::OutlineStyle::None
            },
        };
        if self.layout.paint_colors.outline != color || self.layout.paint.outline != outline {
            let layout = Arc::make_mut(&mut self.layout);
            layout.paint_colors.outline = color;
            layout.paint.outline = outline;
        }
        self
    }

    /// Set or clear an explicit sRGB outline/ring color on `layout.paint_colors.outline`.
    pub fn set_ring_rgba(&mut self, rgba: Option<[f32; 4]>) {
        let color = rgba.map(nana_ui_core::PaintColor::srgb);
        if self.layout.paint_colors.outline != color {
            Arc::make_mut(&mut self.layout).paint_colors.outline = color;
        }
    }

    /// A border, colour and width together: the CSS `border`. It takes
    /// layout space (the content box shrinks by it, an auto size grows by
    /// it), so a state that changes its width moves the content. For a
    /// state stroke that moves nothing, change only the colour, or use
    /// [`Self::ring`].
    pub fn border(mut self, role: SemanticColorRole, width: f32) -> Self {
        self.set_border(Some(role));
        self.interaction.base.border = None;
        self.interaction.base.border_mix = None;
        let layout = Arc::make_mut(&mut self.layout);
        layout.border_width = Some(width.max(0.0));
        self
    }

    /// A ring, colour and width together: a stroke painted outside the
    /// border box, following its corners — the CSS `outline`. It takes no
    /// layout space, so a selected or focused state can add or widen it
    /// without moving anything. A width of `0` removes it.
    pub fn ring(mut self, role: SemanticColorRole, width: f32) -> Self {
        let width = width.max(0.0);
        self.set_ring((width > 0.0).then_some(role));
        Arc::make_mut(&mut self.layout).paint.outline = nana_ui_core::OutlineSpec {
            width,
            style: if width > 0.0 {
                nana_ui_core::OutlineStyle::Solid
            } else {
                nana_ui_core::OutlineStyle::None
            },
        };
        self
    }

    /// 设置圆角半径（物理 px）——一次性的显式覆盖，**不**跟随主题。
    ///
    /// 想跟随主题请用 [`Self::radius`] 说出档位。
    pub fn radius_px(mut self, radius: f32) -> Self {
        Arc::make_mut(&mut self.layout).border_radius = Some(radius.max(0.0));
        self
    }
}

/// Cold inherited text/selection/scope attributes stored behind [`nana_ui_core::shared::Shared`]
/// so nodes leaving them default pay zero inline bytes and zero heap allocations.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InheritedStyleExt {
    /// Author `::selection` background after inheritance. `None` uses theme accent.
    pub selection_background: Option<[f32; 4]>,
    /// Author `::selection` foreground after inheritance. `None` keeps text color.
    pub selection_color: Option<[f32; 4]>,
    pub font_features: Vec<FontFeatureSetting>,
    pub font_variations: Vec<FontVariationSetting>,
    /// CSS `text-spacing-trim`, `text-autospace`, `text-justify`,
    /// `text-wrap-style` and whether `text-align` is `justify`, after
    /// inherit; unset ones stay `None` (Issue #211). Read through
    /// [`InheritedStyle::used_text_typography`].
    pub text_typography: nana_ui_core::TextTypography,
    /// CSS `text-emphasis-style`, `-position` and `-color` after inherit.
    pub text_emphasis: nana_ui_core::TextEmphasis,
    /// The language text under this node is shaped in: the node's own
    /// (`lang`), else its parent's, else the application's default, else the
    /// text engine's fallback. `None` when none of them names one.
    pub language: Option<nana_text::font::LanguageTag>,
    /// Effective [`nana_ui_core::ThemeScopeId`] inherited by this node and its
    /// descendants (`ThemeScopeId::ROOT` when no ancestor has a `theme_patch`).
    pub theme_scope: nana_ui_core::ThemeScopeId,
}

nana_ui_core::shared::shared_default!(InheritedStyleExt);

/// Inherited portion of a node's resolved computed style, shared via `Arc`
/// across subtrees (including through painted containers whose own background,
/// border, or ring differs from their children).
#[derive(Debug, Clone, PartialEq)]
pub struct InheritedStyle {
    pub foreground: SemanticColorRole,
    pub color: Option<[f32; 4]>,
    pub opacity: f32,
    /// CSS `visibility` after inheritance (`visible` / `hidden`).
    pub visibility: nana_ui_core::VisibilitySpec,
    /// Self and every ancestor generate a layout box (`hidden` /
    /// `display: none` or an inactive overlay/menu branch anywhere up the chain
    /// makes this `false`). Unlike CSS
    /// `visibility`, a descendant cannot override it back to `true`.
    pub box_visible: bool,
    pub visible: bool,
    /// CSS `pointer-events` after inheritance (`auto` / `none`). `none` on
    /// every [`Self::inert`] node, whatever it specifies.
    pub pointer_events: nana_ui_core::PointerEventsSpec,
    /// This node or an ancestor is [`nana_ui_core::LayoutStyle::inert`]: it
    /// paints and animates but takes no pointer, focus or accessibility
    /// action. A descendant cannot turn it back off.
    pub inert: bool,
    /// CSS `cursor` after inheritance: the value declared by this node or its
    /// nearest ancestor that declares one, `None` when none does (the initial
    /// `default`, which editable controls replace with their own cursor).
    /// Shared so the custom-cursor payload stays out of this struct; keyword
    /// cursors come from [`shared_cursor`]'s interned set and never allocate.
    pub cursor: Option<Arc<nana_ui_core::CursorSpec>>,
    /// CSS `user-select` after inheritance (initial `auto`).
    pub user_select: nana_ui_core::UserSelectSpec,
    /// The size text is set at: [`Self::font_size_base`] times
    /// [`Self::text_scale`].
    pub font_size: f32,
    pub font_weight: Option<u16>,
    pub italic: bool,
    pub font_family: Option<Arc<str>>,
    /// The line height text is set at. An absolute one is
    /// [`Self::line_height_base`]'s times [`Self::text_scale`]; a relative
    /// one follows [`Self::font_size`].
    pub line_height: Option<LineHeightSpec>,
    pub letter_spacing: f32,
    pub font_kerning: FontKerningSpec,
    pub word_break: WordBreakSpec,
    pub line_break: LineBreakSpec,
    pub hyphens: HyphensSpec,
    /// CSS `direction` after inherit (initial LTR).
    pub direction: nana_ui_core::DirSpec,
    /// CSS `writing-mode` after inherit (initial `horizontal-tb`).
    pub writing_mode: nana_ui_core::WritingModeSpec,
    /// CSS `text-orientation` after inherit (initial `mixed`).
    pub text_orientation: nana_ui_core::TextOrientationSpec,
    /// CSS `dominant-baseline` after inherit (initial `auto`).
    pub dominant_baseline: DominantBaselineSpec,
    /// The typography scale text under this node is set at: the node's own
    /// ([`crate::MutationQueue::set_text_scale`]), else its parent's, else
    /// its window's, else the application's. 1 unless one of them sets one.
    pub text_scale: f32,
    /// The font size before [`Self::text_scale`]: the node's own, else its
    /// parent's. Children inherit this one, so a scope scales its text once.
    pub font_size_base: f32,
    /// The line height before [`Self::text_scale`]; children inherit it.
    pub line_height_base: Option<LineHeightSpec>,
    pub ext: nana_ui_core::shared::Shared<InheritedStyleExt>,
}

impl InheritedStyle {
    /// The cursor this node shows: the inherited declaration, else `default`.
    pub fn used_cursor(&self) -> &nana_ui_core::CursorSpec {
        static DEFAULT: nana_ui_core::CursorSpec = nana_ui_core::CursorSpec::Default;
        self.cursor.as_deref().unwrap_or(&DEFAULT)
    }

    /// Whether this node or an ancestor declares a `cursor` (distinguishes an
    /// explicit `default` from the initial value used by editable controls).
    pub fn cursor_specified(&self) -> bool {
        self.cursor.is_some()
    }
}

/// `spec` behind an `Arc`: keyword cursors share one interned `Arc` each, a
/// custom cursor gets its own.
pub(crate) fn shared_cursor(spec: &nana_ui_core::CursorSpec) -> Arc<nana_ui_core::CursorSpec> {
    use nana_ui_core::{CursorSpec, SystemCursor as S};
    const KEYWORDS: [S; 18] = [
        S::Default,
        S::Pointer,
        S::Text,
        S::Move,
        S::Grab,
        S::Grabbing,
        S::NotAllowed,
        S::Crosshair,
        S::EwResize,
        S::NsResize,
        S::NeswResize,
        S::NwseResize,
        S::Help,
        S::Wait,
        S::Progress,
        S::ZoomIn,
        S::ZoomOut,
        S::None,
    ];
    static INTERNED: LazyLock<[Arc<CursorSpec>; 18]> =
        LazyLock::new(|| KEYWORDS.map(|cursor| Arc::new(CursorSpec::from(cursor))));
    match spec.as_system() {
        Some(system) => INTERNED
            .iter()
            .find(|interned| interned.as_system() == Some(system))
            .cloned()
            .unwrap_or_else(|| Arc::new(spec.clone())),
        None => Arc::new(spec.clone()),
    }
}

static INTERNED_DEFAULT_INHERITED: LazyLock<Arc<InheritedStyle>> =
    LazyLock::new(|| Arc::new(InheritedStyle::default()));

pub(crate) fn interned_default_inherited_style() -> Arc<InheritedStyle> {
    Arc::clone(&INTERNED_DEFAULT_INHERITED)
}

impl Default for InheritedStyle {
    fn default() -> Self {
        Self {
            foreground: SemanticColorRole::Text,
            color: None,
            opacity: 1.0,
            visibility: nana_ui_core::VisibilitySpec::Visible,
            box_visible: true,
            visible: true,
            pointer_events: nana_ui_core::PointerEventsSpec::Auto,
            inert: false,
            cursor: None,
            user_select: nana_ui_core::UserSelectSpec::Auto,
            font_size: UI_BASE_TEXT_SIZE,
            font_weight: None,
            italic: false,
            font_family: None,
            line_height: None,
            letter_spacing: 0.0,
            font_kerning: FontKerningSpec::Auto,
            word_break: WordBreakSpec::Normal,
            line_break: LineBreakSpec::Auto,
            hyphens: HyphensSpec::Manual,
            direction: nana_ui_core::DirSpec::Ltr,
            writing_mode: nana_ui_core::WritingModeSpec::HorizontalTb,
            text_orientation: nana_ui_core::TextOrientationSpec::Mixed,
            dominant_baseline: DominantBaselineSpec::Auto,
            text_scale: 1.0,
            font_size_base: UI_BASE_TEXT_SIZE,
            line_height_base: None,
            ext: Default::default(),
        }
    }
}

impl Deref for InheritedStyle {
    type Target = InheritedStyleExt;

    fn deref(&self) -> &Self::Target {
        &self.ext
    }
}

impl DerefMut for InheritedStyle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.ext
    }
}

impl InheritedStyle {
    /// The writing mode and direction this node lays out in, after
    /// inheritance. See [`nana_ui_core::WritingContext`].
    pub fn writing_context(&self) -> nana_ui_core::WritingContext {
        nana_ui_core::WritingContext::used(self.writing_mode, self.direction, self.text_orientation)
    }

    /// The typography text under this node is laid out with: Chinese and
    /// Japanese close their punctuation up at fixed amounts unless
    /// `text-spacing-trim` says otherwise; every other language, and every
    /// other property, starts off.
    pub fn used_text_typography(&self) -> nana_ui_core::UsedTextTypography {
        let cjk =
            self.ext.language.as_ref().is_some_and(|language| {
                language.matches_prefix("zh") || language.matches_prefix("ja")
            });
        self.ext.text_typography.used(cjk)
    }
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub inherited: Arc<InheritedStyle>,
    pub paint_colors: nana_ui_core::shared::Shared<nana_ui_core::PaintColorSlots>,
    pub background: Option<[f32; 4]>,
    pub border_color: Option<[f32; 4]>,
    /// [`NodeStyle::ring`] resolved against the installed palette.
    pub ring_color: Option<[f32; 4]>,
}

impl ComputedStyle {
    /// Construct a `ComputedStyle` from the default by mutating fields in a closure.
    pub fn with(configure: impl FnOnce(&mut Self)) -> Self {
        let mut style = Self::default();
        configure(&mut style);
        style
    }

    /// The writing mode and direction this node lays out in, after
    /// inheritance. See [`nana_ui_core::WritingContext`].
    pub fn writing_context(&self) -> nana_ui_core::WritingContext {
        self.inherited.writing_context()
    }

    /// The typography text under this node is laid out with: Chinese and
    /// Japanese close their punctuation up at fixed amounts unless
    /// `text-spacing-trim` says otherwise; every other language, and every
    /// other property, starts off.
    pub fn used_text_typography(&self) -> nana_ui_core::UsedTextTypography {
        self.inherited.used_text_typography()
    }

    /// The background a slot paints: what the author wrote, in the space
    /// they wrote it, else the resolved [`Self::background`].
    ///
    /// `background` and `paint_colors.background` are two records of one
    /// slot. These accessors are where a painter reads them as one value:
    /// a slot carries a [`nana_ui_core::PaintColor`] and nothing downstream
    /// compares the two again.
    pub fn background_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.background).or(self.background.map(Into::into))
    }

    /// The text colour a slot paints: what the author wrote (or the node
    /// inherited), in the space it was written, else the resolved
    /// [`Self::color`]. `None` leaves the colour to the component's recipe.
    pub fn text_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.color).or(self.color.map(Into::into))
    }

    /// The selection fill a slot paints: what the author wrote (or the node
    /// inherited), in the space it was written, else the resolved
    /// [`Self::selection_background`].
    pub fn selection_background_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.selection_background)
            .or(self.selection_background.map(Into::into))
    }

    /// The border colour a slot paints: what the author wrote, in the space
    /// they wrote it, else the resolved [`Self::border_color`].
    pub fn border_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.border).or(self.border_color.map(Into::into))
    }

    /// The resolved [`Self::color`] in the space the author wrote it. A
    /// state laid over the resolved colour (a busy action's muting, a
    /// transition's sample) is not what the author wrote, and is painted as
    /// resolved.
    pub fn color_in_authored_space(&self) -> Option<nana_ui_core::PaintColor> {
        in_authored_space(self.color, self.paint_colors.color)
    }

    /// The resolved [`Self::background`] in the space the author wrote it;
    /// see [`Self::color_in_authored_space`].
    pub fn background_in_authored_space(&self) -> Option<nana_ui_core::PaintColor> {
        in_authored_space(self.background, self.paint_colors.background)
    }

    /// The resolved [`Self::border_color`] in the space the author wrote
    /// it; see [`Self::color_in_authored_space`].
    pub fn border_color_in_authored_space(&self) -> Option<nana_ui_core::PaintColor> {
        in_authored_space(self.border_color, self.paint_colors.border)
    }

    pub(crate) fn has_local_paint(&self) -> bool {
        self.background.is_some()
            || self.border_color.is_some()
            || self.ring_color.is_some()
            || (!self.paint_colors.is_shared_default() && {
                let slots = &self.paint_colors;
                slots.background.is_some()
                    || slots.border.is_some()
                    || slots.border_top.is_some()
                    || slots.border_right.is_some()
                    || slots.border_bottom.is_some()
                    || slots.border_left.is_some()
                    || slots.outline.is_some()
            })
    }

    pub(crate) fn without_local_paint(&self) -> Self {
        let paint_colors = if self.paint_colors.is_shared_default() {
            Default::default()
        } else {
            let src = &*self.paint_colors;
            nana_ui_core::PaintColorSlots {
                color: src.color,
                selection_background: src.selection_background,
                selection_color: src.selection_color,
                ..Default::default()
            }
            .into()
        };
        Self {
            inherited: Arc::clone(&self.inherited),
            paint_colors,
            background: None,
            border_color: None,
            ring_color: None,
        }
    }
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            inherited: interned_default_inherited_style(),
            paint_colors: Default::default(),
            background: None,
            border_color: None,
            ring_color: None,
        }
    }
}

impl PartialEq for ComputedStyle {
    fn eq(&self, other: &Self) -> bool {
        self.background == other.background
            && self.border_color == other.border_color
            && self.ring_color == other.ring_color
            && self.paint_colors == other.paint_colors
            && (Arc::ptr_eq(&self.inherited, &other.inherited)
                || *self.inherited == *other.inherited)
    }
}

impl Deref for ComputedStyle {
    type Target = InheritedStyle;

    fn deref(&self) -> &Self::Target {
        &self.inherited
    }
}

impl DerefMut for ComputedStyle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.inherited)
    }
}

/// Text a node shows or a shaper measures.
///
/// The value is a [`TextValue`]: cloning it is a reference count, and one
/// taken from an editor's session carries the stamp that names its bytes, so
/// a host that retained geometry for it recognises it without comparing
/// (Issue #182).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextContent {
    pub value: TextValue,
}

/// Shared, cheaply cloned text; see [`nana_text::SharedText`].
pub type TextValue = nana_text::SharedText;

impl TextContent {
    pub fn new(value: impl Into<TextValue>) -> Self {
        Self {
            value: value.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    /// First-line ascent in CSS px (line box top to alphabetic baseline).
    /// `None` = layout falls back to [`nana_ui_core::TEXT_APPROX_ASCENT_EM`].
    pub ascent: Option<f32>,
}

/// The ascent and descent of a style's own face, in CSS px at the style's font
/// size: what the strut of an ordinary block's line boxes starts from (CSS 2.1
/// §10.8.1). See [`TextShaper::strut_metrics`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FontStrut {
    pub ascent: f32,
    pub descent: f32,
}

/// Shaped intrinsic text owned by an EmptyState rather than application child
/// nodes. Runtime layout and every renderer consume the same measured runs.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct EmptyStateTextPresentation {
    pub title: TextMetrics,
    pub message: Option<TextMetrics>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct ModalTextPresentation {
    pub title: TextMetrics,
    pub description: Option<TextMetrics>,
    pub body: Option<TextMetrics>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextShapeConstraints {
    pub max_width: Option<f32>,
    pub max_height: Option<f32>,
    pub wrap: bool,
    pub ellipsis: bool,
    pub max_lines: Option<u16>,
    pub shaping: TextShaping,
    pub preserve_lines: bool,
    pub wrap_break: nana_ui_core::TextWrapBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextShaping {
    #[default]
    Auto,
    Advanced,
}

/// A pointer hit resolved onto a caret: the UTF-8 boundary, plus which side of
/// it the point fell on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextHit {
    pub offset: usize,
    pub affinity: TextAffinity,
}

impl TextHit {
    /// A hit whose backend cannot tell the two sides of an offset apart.
    pub const fn downstream(offset: usize) -> Self {
        Self {
            offset,
            affinity: TextAffinity::Downstream,
        }
    }
}

pub trait TextShaper {
    /// Run related probes against one immutable text snapshot. Backends may keep
    /// its validated layout resident for the callback; individual probe results
    /// and probes of other text must retain their normal semantics.
    fn with_text_probes<R>(
        &mut self,
        _text: &TextContent,
        _style: &ComputedStyle,
        _constraints: TextShapeConstraints,
        consume: impl FnOnce(&mut dyn TextShaper) -> R,
    ) -> R
    where
        Self: Sized,
    {
        consume(self)
    }

    fn shape(
        &mut self,
        id: StableNodeId,
        text: &TextContent,
        style: &ComputedStyle,
        constraints: TextShapeConstraints,
    ) -> TextMetrics;

    /// Whether this node's [`Self::shape`] is answered from a layout the host
    /// already holds for it.
    ///
    /// A content-addressed cache in front of such a node is pure overhead: it
    /// would copy and hash the whole text to find a measurement that is one
    /// read away, on every frame that touches the node -- and an editor's text
    /// is the longest text in the document. Hosts that retain nothing keep
    /// `false` and stay cached.
    fn retains_measurement(&self, _id: StableNodeId) -> bool {
        false
    }

    /// The ascent and descent of `style`'s own face at its font size, which
    /// the line boxes of an ordinary block start from (its strut). A native
    /// paragraph's lines start from the same face's metrics.
    ///
    /// `None` keeps the approximation, [`nana_ui_core::TEXT_APPROX_ASCENT_EM`]
    /// of the em above the baseline and the rest below. Like every metric,
    /// the answer is current for one [`Self::font_generation`].
    fn strut_metrics(&mut self, _style: &ComputedStyle) -> Option<FontStrut> {
        None
    }

    /// The x-height (lowercase `'x'` height) of `style`'s own face in CSS px,
    /// used by `vertical-align: middle`. `None` falls back to `0.5em`.
    fn strut_x_height(&mut self, _style: &ComputedStyle) -> Option<f32> {
        None
    }

    /// Generation of the font set [`Self::shape`] measures against. A change
    /// makes every metric measured under the old one stale, so text resolved
    /// before it is resolved again. A host whose fonts never change keeps 0.
    fn font_generation(&self) -> u64 {
        0
    }

    /// The `nana-text` engine plain text nodes resolve through, for a host
    /// that draws the retained [`nana_text::TextLayout`]s they then hold.
    /// `None` keeps plain text on [`Self::shape`]. Measuring with one engine
    /// and drawing with another would put two measurement authorities on one
    /// node, so a host returns an engine only if its renderer draws layouts.
    fn text_engine(&self) -> Option<nana_text::SharedTextEngine> {
        None
    }

    /// Text work the host did inside [`Self::shape`] since the last call, for
    /// hosts whose shaper reports it (a `nana-text` engine's cache and layout
    /// counts). The pass counts the nodes themselves.
    fn take_text_work(&mut self) -> nana_text::TextWorkCounters {
        nana_text::TextWorkCounters::default()
    }

    /// Return the exact horizontal position of a UTF-8 boundary in one
    /// unwrapped line. Backends should override this with their paragraph
    /// engine; the prefix-shaped default keeps lightweight test shapers valid.
    fn horizontal_offset(
        &mut self,
        id: StableNodeId,
        text: &TextContent,
        byte_offset: usize,
        style: &ComputedStyle,
    ) -> f32 {
        if byte_offset > text.value.len() || !text.value.is_char_boundary(byte_offset) {
            return 0.0;
        }
        self.shape(
            id,
            &TextContent {
                value: text.value[..byte_offset].to_owned().into(),
            },
            style,
            TextShapeConstraints {
                shaping: TextShaping::Advanced,
                ..TextShapeConstraints::default()
            },
        )
        .width
    }

    /// Return the visual origin of a UTF-8 boundary in multiline text.
    ///
    /// The backend-neutral fallback handles explicit line breaks and delegates
    /// each line's horizontal shaping to [`Self::horizontal_offset`]. Backends
    /// with paragraph-level wrapping information may override this method.
    fn text_position(
        &mut self,
        id: StableNodeId,
        text: &TextContent,
        byte_offset: usize,
        style: &ComputedStyle,
        _constraints: TextShapeConstraints,
    ) -> (f32, f32, f32) {
        if byte_offset > text.value.len()
            || !text.value.is_char_boundary(byte_offset)
            || !is_grapheme_boundary(&text.value, byte_offset)
        {
            return (0.0, 0.0, 0.0);
        }
        let (line, line_start, line_end) = explicit_line_at(&text.value, byte_offset);
        let line_height = resolved_text_line_height(style);
        let line_text = TextContent {
            value: text.value[line_start..line_end].to_owned().into(),
        };
        (
            self.horizontal_offset(id, &line_text, byte_offset - line_start, style),
            line as f32 * line_height,
            line_height,
        )
    }

    /// Where a caret with this affinity draws, as [`Self::text_position`]
    /// reports a boundary's origin.
    ///
    /// The default ignores affinity: a backend that does not wrap, or cannot
    /// tell the two sides of a wrap apart, draws one position per offset.
    /// Backends with paragraph geometry override this and answer the side the
    /// caret is on.
    fn text_caret_position(
        &mut self,
        id: StableNodeId,
        text: &TextContent,
        byte_offset: usize,
        _affinity: TextAffinity,
        style: &ComputedStyle,
        constraints: TextShapeConstraints,
    ) -> (f32, f32, f32) {
        self.text_position(id, text, byte_offset, style, constraints)
    }

    /// The caret nearest a paragraph-local point, for backends that can answer
    /// it from their layout directly. `None` makes callers search with
    /// [`Self::text_position`] probes instead.
    ///
    /// The hit carries affinity because the point decides it: at a soft wrap
    /// with no hung whitespace the line's end and the next line's start are
    /// one offset, and only the side that was clicked says which.
    fn text_hit_at_point(
        &mut self,
        _id: StableNodeId,
        _text: &TextContent,
        _x: f32,
        _y: f32,
        _style: &ComputedStyle,
        _constraints: TextShapeConstraints,
    ) -> Option<TextHit> {
        None
    }

    /// The caret one position visually left or right of this one, for a
    /// backend that can answer it from its layout.
    ///
    /// Visual order is what an arrow key follows: in `abc ابج` a right arrow
    /// walks the Arabic word from its logical end towards its start, because
    /// that is left to right on screen. It also crosses a soft wrap onto the
    /// neighbouring line, and the two sides of a wrap are one offset with two
    /// affinities, so the answer carries the affinity.
    ///
    /// `None` makes the caller step by grapheme in logical order -- which is
    /// all a backend without wrapping or direction information could mean by
    /// "left" anyway.
    fn text_caret_visual_step(
        &mut self,
        _id: StableNodeId,
        _text: &TextContent,
        _offset: usize,
        _affinity: TextAffinity,
        _rightwards: bool,
        _style: &ComputedStyle,
        _constraints: TextShapeConstraints,
    ) -> Option<TextHit> {
        None
    }

    /// Return highlight rectangles in paragraph-local coordinates.
    ///
    /// The default preserves the backend-neutral explicit-newline behavior.
    /// Paragraph backends should override this to split ranges at their real
    /// visual wrapping boundaries.
    fn text_highlights(
        &mut self,
        id: StableNodeId,
        text: &TextContent,
        selection: (usize, usize),
        style: &ComputedStyle,
        constraints: TextShapeConstraints,
    ) -> Vec<LayoutBox> {
        let (start, end) = selection;
        if start >= end
            || end > text.value.len()
            || !text.value.is_char_boundary(start)
            || !text.value.is_char_boundary(end)
            || !is_grapheme_boundary(&text.value, start)
            || !is_grapheme_boundary(&text.value, end)
        {
            return Vec::new();
        }
        let mut highlights = Vec::new();
        for (line_start, line_end, next_line_start) in explicit_lines(&text.value) {
            let segment_start = start.max(line_start).min(line_end);
            let segment_end = end.min(line_end).max(line_start);
            let includes_line_break =
                next_line_start > line_end && start <= line_end && end >= next_line_start;
            if segment_start < segment_end || includes_line_break {
                let (from_x, from_y, line_height) =
                    self.text_position(id, text, segment_start, style, constraints);
                let (to_x, _, _) = self.text_position(id, text, segment_end, style, constraints);
                highlights.push(LayoutBox {
                    x: from_x,
                    y: from_y,
                    width: (to_x - from_x).max(if includes_line_break { 1.0 } else { 0.0 }),
                    height: line_height,
                });
            }
            if line_end == text.value.len() || line_end >= end {
                break;
            }
        }
        highlights
    }
}

/// Finite-metrics shaper for CPU hosts (framework `text-table`, layout-stop).
/// Wrap height stays against the last content box.
#[derive(Debug, Default, Clone, Copy)]
pub struct MeasureTextShaper;

impl TextShaper for MeasureTextShaper {
    fn shape(
        &mut self,
        _id: StableNodeId,
        text: &TextContent,
        style: &ComputedStyle,
        constraints: TextShapeConstraints,
    ) -> TextMetrics {
        measure_em_text(text, style, constraints)
    }
}

pub(crate) fn measure_em_text(
    text: &TextContent,
    style: &ComputedStyle,
    constraints: TextShapeConstraints,
) -> TextMetrics {
    let em = style.font_size.max(1.0);
    let _ = style.writing_mode;
    if constraints.preserve_lines {
        let line_height = resolved_text_line_height(style).max(em);
        let mut max_w = 0.0f32;
        let mut lines = 0usize;
        let wrap_width = constraints.max_width.filter(|w| *w > 0.0);
        for line in text.value.split('\n') {
            let w = line.chars().count() as f32 * em;
            if constraints.wrap {
                let max = wrap_width.unwrap_or(w).max(em);
                let wrapped = ((w / max).ceil() as usize).max(1);
                lines += wrapped;
                max_w = max_w.max(w.min(max));
            } else {
                lines += 1;
                max_w = max_w.max(w);
            }
        }
        return TextMetrics {
            width: max_w,
            height: line_height * lines.max(1) as f32,
            ascent: Some(em * nana_ui_core::TEXT_APPROX_ASCENT_EM),
        };
    }
    em_metrics(text.value.chars().count() as f32 * em, em, constraints)
}

fn em_metrics(intrinsic: f32, em: f32, constraints: TextShapeConstraints) -> TextMetrics {
    let width = constraints.max_width.unwrap_or(intrinsic).min(intrinsic);
    let height = if constraints.wrap && width + f32::EPSILON < intrinsic {
        em * (intrinsic / width.max(em)).ceil()
    } else {
        em
    };
    TextMetrics {
        width,
        height,
        ascent: Some(em * nana_ui_core::TEXT_APPROX_ASCENT_EM),
    }
}

fn explicit_lines(value: &str) -> Vec<(usize, usize, usize)> {
    use unicode_segmentation::UnicodeSegmentation;

    let mut lines = Vec::new();
    let mut start = 0;
    for (index, grapheme) in value.grapheme_indices(true) {
        if matches!(grapheme, "\n" | "\r" | "\r\n" | "\n\r") {
            lines.push((start, index, index + grapheme.len()));
            start = index + grapheme.len();
        }
    }
    lines.push((start, value.len(), value.len()));
    lines
}

fn explicit_line_at(value: &str, offset: usize) -> (usize, usize, usize) {
    let lines = explicit_lines(value);
    let last_line = lines.len().saturating_sub(1);
    lines
        .into_iter()
        .enumerate()
        .find_map(|(line, (start, end, next))| {
            (offset <= end || offset < next).then_some((line, start, end))
        })
        .unwrap_or((last_line, value.len(), value.len()))
}

pub(crate) fn resolved_text_line_height(style: &ComputedStyle) -> f32 {
    match style.line_height {
        Some(LineHeightSpec::Absolute(value)) => value.max(0.0),
        Some(LineHeightSpec::Relative(value)) => style.font_size * value.max(0.0),
        None => style.font_size * 1.2,
    }
}

/// 诊断标记的可视矩形（文本空间坐标，随行折叠切分）。
#[derive(Debug, Clone, PartialEq)]
pub struct TextDiagnosticMark {
    pub rect: LayoutBox,
    pub severity: TextDiagnosticSeverity,
}

/// 行尾诊断文案（文本空间，overlay，不进缓冲区、不参与光标/换行）。
#[derive(Debug, Clone, PartialEq)]
pub struct TextDiagnosticLabel {
    pub rect: LayoutBox,
    pub text: String,
    pub severity: TextDiagnosticSeverity,
}

/// 诊断悬停命中框（文本空间，整行高的 span 像素 + 行尾文案）。
#[derive(Debug, Clone, PartialEq)]
pub struct TextDiagnosticHit {
    pub rect: LayoutBox,
    pub offset: usize,
    pub message: String,
}

/// 颜色装饰 swatch（文本空间）：锚定在 span 末显示行的行内覆盖方块，
/// 尺寸随行高缩放、垂直居中；颜色按宿主给定的 RGBA 直传。
#[derive(Debug, Clone, PartialEq)]
pub struct TextSwatchMark {
    pub rect: LayoutBox,
    pub color: [f32; 4],
}

/// 多行编辑器的内部派生渲染选项（[`TextInputVisual`] 携带，
/// 世界侧派生几何）。除括号配对着色默认开启外全部默认关闭；关闭项派生
/// 路径零分配短路。
#[derive(Debug, Clone, PartialEq)]
pub struct TextEditorRenderOptions {
    /// A unit drawn after a single-line field's text, before its steppers
    /// ("ms", "%"): muted, at the text's size, outside the text's box, so
    /// it is neither selected, edited nor scrolled with the text. `None`
    /// (and an empty one) draws nothing.
    pub suffix: Option<Arc<str>>,
    pub resize_vertical: bool,
    /// A real action occupies the trailing side of the multiline footer.
    pub footer_action: bool,
    /// Auto-growing controls may begin with their count/action on the same row.
    pub adaptive_footer: bool,
    /// Count/action occupy a bottom row, leaving the editor its full width.
    pub expanded_footer: bool,
    /// 光标处单词/选中文本的出现高亮（内部派生，聚焦时绘制）。
    pub occurrence_highlight: bool,
    /// 相对行号：光标行显示绝对行号，其余行显示与光标所在显示行的距离
    /// （Zed 惯例，见 zed-industries/zed#62311）。仅在行号栏开启时生效。
    pub relative_line_numbers: bool,
    /// 空白字符显示：空格画中点、Tab 画箭头（行首缩进与行尾空白一并可见）。
    pub show_whitespace: bool,
    /// wrap guide 列参考线：在每个字符列位置画全高竖线。列宽按 `'0'`
    /// 字形宽度估算（等宽字体假设）；文档最宽行不足该列时不画。
    pub wrap_guides: Arc<[usize]>,
    /// 代码编辑器 minimap：内容区右缘 64px 覆盖竖条，每逻辑行一条 2px
    /// 行条（宽度 ∝ 行非空白长度），并画当前视口指示器；点击/拖动导航
    /// 视口。仅多行编辑器生效。默认 `false`。
    pub minimap: bool,
    /// sticky scroll：滚动视口顶部落在宿主喂入的折叠区间内部时，在内容
    /// 区顶部钉住显示该区间头行（取首视觉行，软换行只钉第一行）；嵌套
    /// 区间钉最内层。区间头自然滚回视口时钉住行消失。折叠只影响折叠
    /// 语义，不改变钉住派生。仅多行编辑器生效。默认 `false`。
    pub sticky_scroll: bool,
    /// 括号配对着色：配对成功的 `()[]{}` 按嵌套深度循环取主题色阶
    /// （蓝/绿/黄/红/中性灰），未配对括号用淡化前景。渲染为字形变色，
    /// 不改布局。仅多行编辑器生效。默认 `true`。
    pub bracket_pair_colors: bool,
}

impl Default for TextEditorRenderOptions {
    fn default() -> Self {
        Self {
            suffix: None,
            resize_vertical: false,
            footer_action: false,
            adaptive_footer: false,
            expanded_footer: false,
            occurrence_highlight: false,
            relative_line_numbers: false,
            show_whitespace: false,
            wrap_guides: Arc::from([]),
            minimap: false,
            sticky_scroll: false,
            bracket_pair_colors: true,
        }
    }
}

/// [`TextInputPresentation::bracket_color_spans`] 中未配对括号的深度哨兵：
/// 渲染层据此使用淡化前景色而非深度色阶。
pub const TEXT_BRACKET_UNMATCHED_DEPTH: usize = usize::MAX;

/// 代码编辑器 sticky scroll 的钉住行几何（节点空间）。纯装饰只读渲染：
/// 不产生命中框，不参与文本编辑。
#[derive(Debug, Clone, PartialEq)]
pub struct TextStickyLineGeometry {
    /// 钉住行背景条（内容区顶部一整行高，接近不透明的编辑器底色，
    /// 覆盖滚动内容之上）。
    pub panel: LayoutBox,
    /// 背景条底缘的 1px 分割线。
    pub divider: LayoutBox,
    /// 钉住行的头行文本（区间头行首个视觉行的全文，超宽由内容区裁剪）。
    pub text: ComponentTextRegion,
    pub background: [f32; 4],
    pub divider_color: [f32; 4],
}

/// minimap 行条的每行纵向节距（2px 一行，条与条相接）。
pub(crate) const TEXT_MINIMAP_BAR_PITCH: f32 = nana_ui_core::space::XXS;
/// minimap 竖条宽度（内容区右缘覆盖条）。
pub(crate) const TEXT_MINIMAP_STRIP_WIDTH: f32 = 64.0;

/// 代码编辑器 minimap 竖条几何（节点空间）。绘制与指针导航共用同一
/// 投影：条内行换算按 `stride` 采样步长与逻辑行数推导。
#[derive(Debug, Clone, PartialEq)]
pub struct TextMinimapGeometry {
    /// 竖条背景（内容区右缘 64px 覆盖条，全内容区高）。
    pub panel: LayoutBox,
    /// 竖条与内容区之间的 1px 分隔线（与行条同色）。
    pub separator: LayoutBox,
    /// 行条（按采样步长抽稀；空白行不产生条）。
    pub bars: Vec<LayoutBox>,
    /// 视口指示器（跟随滚动换算；文档在视口内放得下时 `None`）。
    pub indicator: Option<LayoutBox>,
    pub panel_color: [f32; 4],
    pub bar_color: [f32; 4],
    pub indicator_color: [f32; 4],
    /// 采样步长（行数超出条高容纳量时 >1，步长取整）。
    pub stride: usize,
    /// 逻辑行数（含折叠隐藏行：折叠只影响主视图）。
    pub line_count: usize,
}

impl TextMinimapGeometry {
    /// 条内纵向节距（采样后每逻辑行占用的条高）。
    pub(crate) fn bar_pitch(&self) -> f32 {
        TEXT_MINIMAP_BAR_PITCH / self.stride.max(1) as f32
    }

    /// 条内 y 坐标 → 逻辑行（0 起，钳到文档范围）。不在条内时 `None`。
    pub(crate) fn line_at(&self, y: f32) -> Option<usize> {
        if self.line_count == 0 || y < self.panel.y || y > self.panel.y + self.panel.height {
            return None;
        }
        let offset = (y - self.panel.y).max(0.0);
        let line = (offset / self.bar_pitch()).floor() as usize;
        Some(line.min(self.line_count - 1))
    }
}

/// [`TextWhitespaceMark`] 的种类：空格与 Tab。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextWhitespaceKind {
    Space,
    Tab,
}

/// 空白字符显示标记（文本空间字符单元矩形，随滚动平移）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextWhitespaceMark {
    pub rect: LayoutBox,
    pub kind: TextWhitespaceKind,
}

/// 行号标签（文本空间 y 坐标，逻辑行序号从 1 起）。
#[derive(Debug, Clone, PartialEq)]
pub struct LineLabel {
    pub y: f32,
    pub height: f32,
    pub number: u32,
}

/// Shaped editing presentation. The committed value remains in
/// [`TextInputState`]; this derived component only carries renderer geometry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextInputPresentation {
    /// Full shaped text extent, including visual soft-wrapped rows.
    pub content_size: TextMetrics,
    /// Unwrapped display-text width and hard-break flag, measured by the host
    /// shaper only for adaptive composers. Excludes placeholder text; includes IME.
    pub compact_measure: Option<(f32, bool)>,
    pub display_value: TextValue,
    pub placeholder: bool,
    pub selection: Option<(f32, f32)>,
    /// 选区条带（文本空间）：主选区与附加光标选区的视觉行矩形合并在同一
    /// 向量里（多光标选区集互不重叠，条带天然不重叠）。
    pub selection_lines: Vec<LayoutBox>,
    pub caret_x: f32,
    pub caret_y: f32,
    pub line_height: f32,
    pub preedit: Option<(f32, f32)>,
    pub preedit_lines: Vec<LayoutBox>,
    /// 附加光标（收起的 additional selection）的文本空间位置；主光标仍在
    /// `caret_x`/`caret_y`。仅多行态计算。
    pub additional_carets: Vec<(f32, f32)>,
    /// 诊断下划线条带（文本空间），仅多行态计算。
    pub diagnostic_marks: Vec<TextDiagnosticMark>,
    /// 行尾诊断文案（文本空间 overlay），仅多行态计算。
    pub diagnostic_labels: Vec<TextDiagnosticLabel>,
    /// 诊断悬停命中框（文本空间），仅多行态计算。
    pub diagnostic_hits: Vec<TextDiagnosticHit>,
    /// 查找匹配高亮条带（文本空间），仅多行态计算。
    pub match_marks: Vec<TextMatchMark>,
    /// 颜色装饰 swatch（文本空间，仅多行态计算；每个 span 取末显示行一个
    /// 覆盖方块）。宿主未喂 span 时为空向量，零分配短路。
    pub swatch_marks: Vec<TextSwatchMark>,
    /// Inline atom chips in text space. Hosts feed [`TextAtomSpan`]; empty
    /// when none are present.
    pub atom_chips: Vec<TextAtomChip>,
    /// 光标相邻括号与其配对端的描边框（文本空间，仅聚焦多行态计算）。
    pub bracket_marks: Vec<LayoutBox>,
    /// 括号配对着色 span：`(start, end, depth)`（字节区间 + 嵌套深度，
    /// 渲染层按深度循环取色）。未配对括号的 depth 为
    /// [`TEXT_BRACKET_UNMATCHED_DEPTH`]（淡化前景）。仅多行且开启
    /// `bracket_pair_colors` 的非占位/非组合态计算，随文本版本 memo。
    pub bracket_color_spans: Arc<[(usize, usize, usize)]>,
    /// 出现高亮条带（文本空间）。主光标的词/单行选中文本在文档内的其他
    /// 出现；仅开启选项且聚焦的多行态计算（不聚焦零成本跳过）。
    pub occurrence_marks: Vec<LayoutBox>,
    /// 空白字符显示标记（文本空间字符单元，仅开启选项的多行态计算）。
    pub whitespace_marks: Vec<TextWhitespaceMark>,
    /// wrap guide 列的文本空间 x 位置（仅多行态计算；文档宽度不足的列
    /// 不出现）。
    pub wrap_guides: Vec<f32>,
    /// 缩进参考线竖线（文本空间，仅多行代码编辑态计算）。
    pub indent_guides: Vec<LayoutBox>,
    /// 各逻辑行的 y 起点（启用行号栏时计算）。
    pub line_tops: Vec<f32>,
    /// 与 `line_tops` 对齐的原始逻辑行号（折叠隐藏行后显示行索引不再
    /// 等于行号；为空时行号 = 索引 + 1）。
    pub line_numbers: Vec<u32>,
    /// 折叠摘要标记（文本空间，存在折叠态区间时计算）。
    pub fold_marks: Vec<TextFoldMark>,
    /// git gutter 标记条带（文本空间，仅多行态计算；宿主未喂标记时为空
    /// 向量，零分配短路）。
    pub git_marks: Vec<TextGitGutterMark>,
    /// 锚定浮层度量（补全弹层行宽缓存 + hover 锚点）。列表指针相等时
    /// 行宽度量整段复用；无浮层时全部为 `None`（零分配）。
    pub overlay_metrics: TextOverlayMetrics,
    /// minimap 行条长度表：每个逻辑行的非空白字符数（原始文档逻辑行，
    /// 含折叠隐藏行；折叠只影响主视图）。仅开启选项的多行态收集，
    /// 关闭时为空向量（零分配短路）。
    pub minimap_line_lengths: Vec<u32>,
}

/// [`TextInputPresentation`] 的浮层度量集合。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextOverlayMetrics {
    /// 补全弹层行宽度量；候选会话不存在时为 `None`。
    pub completion: Option<TextCompletionPopupMetrics>,
    /// hover 锚点（文本空间 `(x, y)`，`offset` 所在行的字形位置）。
    pub hover_anchor: Option<(f32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutInput {
    pub id: StableNodeId,
    pub parent: Option<StableNodeId>,
    pub children: Arc<Vec<StableNodeId>>,
    pub style: Arc<LayoutStyle>,
    /// The writing mode and direction this node lays out in, after
    /// inheritance.
    pub writing: nana_ui_core::WritingContext,
    /// Its containing block's (its parent's): the frame its own percentage
    /// margins and paddings resolve in.
    pub containing_writing: nana_ui_core::WritingContext,
    pub text_metrics: Option<TextMetrics>,
    pub modal: Option<ModalLayoutInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModalLayoutInput {
    pub kind: crate::ModalSurfaceKind,
    pub slots: crate::ModalSlots,
    pub title: TextMetrics,
    pub description: Option<TextMetrics>,
    pub body_text: Option<TextMetrics>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollOffset {
    pub x: f32,
    pub y: f32,
}

/// Derived scrollport and content extents in logical pixels. Absence means
/// the layout backend has not measured this scroll container yet.
///
/// A [`ScrollOffset`] is physical: the content is drawn translated by
/// `-offset`, and `0` shows the scrollport's own box. An axis whose start edge
/// is the right or the bottom (`direction: rtl`, `vertical-rl`'s block axis,
/// `*-reverse` flex) overflows toward the left or the top, so its offsets run
/// negative, from `origin_x` / `origin_y` up to `0` — CSSOM's negative
/// `scrollLeft` / `scrollTop`. Every other axis has an origin of `0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollMetrics {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub content_width: f32,
    pub content_height: f32,
    /// Smallest reachable offset on each axis; never positive.
    pub origin_x: f32,
    pub origin_y: f32,
}

/// Exclusive overlay state attached to an overlay host. `active` must be a
/// direct child of the host; `restore_focus` remains in the same document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OverlayHostState {
    pub active: Option<StableNodeId>,
    pub restore_focus: Option<StableNodeId>,
}

impl ScrollMetrics {
    /// The scrolling area (CSSOM View) of a scrollport `viewport` whose
    /// descendant boxes span `content` (`[left, top, right, bottom]`, in the
    /// same space; an empty span has `left > right`). Each axis is the
    /// scrollport stretched to the content overflowing past its end edge and
    /// nothing past its start edge — the left / top, or the right / bottom
    /// where `far_start` says the axis starts there. Content on the start
    /// side is unreachable, as in CSS.
    pub fn scrolling_area(viewport: LayoutBox, content: [f32; 4], far_start: [bool; 2]) -> Self {
        let axis = |start: f32, length: f32, low: f32, high: f32, far: bool| {
            if far {
                let extent = length.max(start + length - low);
                (extent, length - extent)
            } else {
                (length.max(high - start).max(0.0), 0.0)
            }
        };
        let (content_width, origin_x) = axis(
            viewport.x,
            viewport.width,
            content[0],
            content[2],
            far_start[0],
        );
        let (content_height, origin_y) = axis(
            viewport.y,
            viewport.height,
            content[1],
            content[3],
            far_start[1],
        );
        Self {
            viewport_width: viewport.width,
            viewport_height: viewport.height,
            content_width,
            content_height,
            origin_x,
            origin_y,
        }
    }

    /// The scroll origin: the offset showing each axis's start edge after
    /// the content overflowing past it. `0` unless the axis starts at the
    /// right / bottom.
    pub fn min_offset(self) -> ScrollOffset {
        ScrollOffset {
            x: self.origin_x,
            y: self.origin_y,
        }
    }

    pub fn max_offset(self) -> ScrollOffset {
        ScrollOffset {
            x: self.origin_x + (self.content_width - self.viewport_width).max(0.0),
            y: self.origin_y + (self.content_height - self.viewport_height).max(0.0),
        }
    }

    pub fn clamp(self, offset: ScrollOffset) -> ScrollOffset {
        let (min, max) = (self.min_offset(), self.max_offset());
        ScrollOffset {
            x: offset.x.clamp(min.x, max.x),
            y: offset.y.clamp(min.y, max.y),
        }
    }
}

impl LayoutBox {
    /// An empty box at `(x, y)`: a point to anchor to.
    pub(crate) fn point(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            ..Self::default()
        }
    }

    /// The x of the right edge.
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    /// The y of the bottom edge.
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    /// The smallest box that covers both.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }

    /// The overlap of both, `None` where they do not share an area.
    pub fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let width = self.right().min(other.right()) - x;
        let height = self.bottom().min(other.bottom()) - y;
        (width > 0.0 && height > 0.0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// Every edge moved `amount` inward (outward when negative); a side
    /// that would cross its opposite collapses to zero at the box's middle.
    #[must_use]
    pub fn inset(self, amount: f32) -> Self {
        let width = (self.width - 2.0 * amount).max(0.0);
        let height = (self.height - 2.0 * amount).max(0.0);
        Self {
            x: self.x + (self.width - width) * 0.5,
            y: self.y + (self.height - height) * 0.5,
            width,
            height,
        }
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && x >= self.x
            && y >= self.y
            && x < self.x + self.width
            && y < self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionState {
    pub pointer_events: bool,
    pub focusable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessibilityRole {
    Document,
    Text,
    Button,
    TextInput,
    Checkbox,
    Switch,
    Slider,
    ComboBox,
    ProgressIndicator,
    List,
    ListItem,
    /// The options an open combobox offers (`role="listbox"`): the menu of a
    /// Select, Dropdown or SearchDropdown, a child of its field.
    ListBox,
    /// One option of a [`Self::ListBox`] (`role="option"`), carrying whether
    /// it is chosen and where it sits in the list.
    ListBoxOption,
    /// A hierarchical list whose rows expand and collapse: a `TreeView`.
    Tree,
    /// One row of a [`Self::Tree`], carrying its level and, for a branch,
    /// whether it is expanded.
    TreeItem,
    Table,
    Row,
    Cell,
    ColumnHeader,
    TabList,
    Tab,
    RadioGroup,
    Radio,
    Separator,
    Dialog,
    AlertDialog,
    Menu,
    MenuItem,
    Tooltip,
    Status,
    Toolbar,
    Image,
    Main,
    Navigation,
    Banner,
    ContentInfo,
    Complementary,
    Region,
    Group,
    Search,
    Form,
    #[default]
    Generic,
}

/// How assistive technology announces what changes inside a live region:
/// `aria-live`. The composite that owns the region sets it with
/// [`crate::MutationQueue::set_live`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccessibilityLive {
    /// Changes are not announced.
    Off,
    /// Changes are announced when the user is idle.
    Polite,
    /// Changes are announced at once, interrupting what is being read.
    Assertive,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AccessibilityState {
    pub role: AccessibilityRole,
    pub label: Option<Arc<str>>,
    pub value: Option<Arc<str>>,
    pub description: Option<Arc<str>>,
    /// A control type the application names itself, spoken in place of the
    /// platform's own localized one. Leave it unset for a standard role: the
    /// platform says "switch" in the user's language.
    pub role_description: Option<Arc<str>>,
    /// Remove this node and its descendants from the projected accessibility
    /// tree while keeping them painted and laid out. This is the runtime
    /// equivalent of `aria-hidden="true"` for decorative subtrees.
    pub hidden: bool,
    pub disabled: bool,
    /// The node only shows something: no action (click, focus) is offered
    /// for it even where its role usually takes one, and it is not
    /// disabled either — a read-only list row, not an unavailable one.
    pub display_only: bool,
    pub checked: Option<bool>,
    /// Tri-state checkbox in its mixed state. Wins over `checked`.
    pub mixed: bool,
    /// Layout direction of a composite such as a radio group or tab list.
    pub orientation: Option<crate::SelectionOrientation>,
    pub selected: Option<bool>,
    /// More than one of its items can be selected at once
    /// (`aria-multiselectable`): a table, list or grid driven by a
    /// [`nana_ui_core::SelectionState`] in multiple mode.
    pub multiselectable: bool,
    /// This control opens a menu (`aria-haspopup="menu"`): a menu button,
    /// the entry a dock stacks its items above. Assistive technology hears
    /// that it opens one, and ArrowUp / ArrowDown on it, when the control
    /// itself does not take them, raise [`crate::SecondaryPress`] with
    /// `keyboard` set, as the `ContextMenu` key does.
    pub has_popup: bool,
    /// Whether what this control discloses is open (`aria-expanded`): set
    /// only on a control that shows and hides something in place, such as
    /// a settings row's help button. `None` where nothing expands.
    pub expanded: Option<bool>,
    pub multiline: bool,
    pub editable: bool,
    pub modal: bool,
    pub busy: bool,
    pub invalid: bool,
    pub numeric_minimum: Option<f64>,
    pub numeric_maximum: Option<f64>,
    pub numeric_step: Option<f64>,
    pub numeric_value: Option<f64>,
    /// Where this item sits in its set, from 1 (`aria-posinset`).
    pub position_in_set: Option<u32>,
    /// How many items its set has (`aria-setsize`).
    pub set_size: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityNode {
    pub id: StableNodeId,
    pub parent: Option<StableNodeId>,
    pub children: Vec<StableNodeId>,
    pub role: AccessibilityRole,
    pub label: Option<Arc<str>>,
    pub value: Option<TextValue>,
    pub description: Option<Arc<str>>,
    pub role_description: Option<Arc<str>>,
    pub disabled: bool,
    /// See [`AccessibilityState::display_only`].
    pub display_only: bool,
    /// The node sits in an inert subtree ([`nana_ui_core::LayoutStyle::inert`]):
    /// it keeps its place and semantics in the tree but offers no action,
    /// and [`crate::AppContext::apply_accessibility_action`] refuses one.
    pub inert: bool,
    pub checked: Option<bool>,
    pub mixed: bool,
    pub orientation: Option<crate::SelectionOrientation>,
    pub selected: Option<bool>,
    /// Depth in a hierarchy, starting at 1 for a top-level tree row
    /// (`aria-level`). `None` where levels do not apply.
    pub level: Option<u32>,
    /// Whether a disclosure is open (`aria-expanded`): set only on nodes that
    /// can expand, such as a branch row of a tree or a combobox.
    pub expanded: Option<bool>,
    /// The descendant the keyboard is on while the focus stays on this node
    /// (`aria-activedescendant`): the highlighted option of an open combobox.
    pub active_descendant: Option<StableNodeId>,
    /// Where this item sits in its set, from 1 (`aria-posinset`). `None`
    /// where the set is the node's siblings as they are.
    pub position_in_set: Option<u32>,
    /// How many items its set has (`aria-setsize`), on the items and on the
    /// container that holds them.
    pub set_size: Option<u32>,
    /// More than one of its options can be chosen (`aria-multiselectable`).
    pub multiselectable: bool,
    /// Opens a menu; see [`AccessibilityState::has_popup`].
    pub has_popup: bool,
    pub multiline: bool,
    pub editable: bool,
    pub selection: Option<TextSelection>,
    pub modal: bool,
    pub busy: bool,
    pub invalid: bool,
    /// How changes inside this node are announced, as the composite that
    /// owns it set it ([`crate::MutationQueue::set_live`]); `None` leaves
    /// it to the platform's default for the role.
    pub live: Option<AccessibilityLive>,
    pub numeric_minimum: Option<f64>,
    pub numeric_maximum: Option<f64>,
    pub numeric_step: Option<f64>,
    pub numeric_value: Option<f64>,
    /// Current and reachable range for a horizontally scrollable container.
    /// This is omitted when the node cannot move on that axis.
    pub scroll_x: Option<AccessibilityScrollAxis>,
    /// Current and reachable range for a vertically scrollable container.
    /// This is omitted when the node cannot move on that axis.
    pub scroll_y: Option<AccessibilityScrollAxis>,
    pub focused: bool,
    /// The node's box relative to its parent's space: `(x, y)` is where the
    /// node's own space starts in its parent's ([`Self::parent`]'s; the
    /// viewport for a root, or a parent without bounds), and `(width,
    /// height)` is its box there, from that origin: `(0, 0, width, height)`
    /// in its own space. With [`Self::transform`] unset a node's space is
    /// its parent's moved by `(x, y)`; with it set, that move follows the
    /// transform ([`Self::to_parent`]). A platform tree takes
    /// [`Self::to_parent`] as the node's transform and `(0, 0, width,
    /// height)` as its local bounds, as AccessKit does, so a node whose box
    /// moved with its parent is not handed out again.
    ///
    /// Where a node stands in the viewport is the product of
    /// [`Self::to_parent`] down the parent chain
    /// ([`AccessibilityPlacements`]); [`crate::UiWorld::project_accessibility_in_viewport`]
    /// gives the box around it directly.
    pub bounds: LayoutBox,
    /// The scale, turn, skew or flip from this node's space into its
    /// parent's, applied before the move by `bounds`' `(x, y)`: node space to
    /// parent space is `translate(x, y) · transform`. Set where the node's
    /// own `transform` does more than move its box -- a positive scale
    /// (`diag(a, d)`, no move), a rotation, a skew or a flip -- and on a node
    /// placed from the viewport (the page's root, a `fixed` or `sticky` box,
    /// an absolute box escaping its clip) that a 2D chain turns or scales,
    /// or that stands in such a node's space: its `bounds` size is then its
    /// own layout box, and its children's bounds are offsets in it, so they
    /// keep them when the node moves, turns or scales. `None` on every node
    /// whose space is its parent's moved -- a chain of translations and
    /// scrolls -- and on nodes inside a 3D context, whose `bounds` are the
    /// box around their projected corners, as in the viewport.
    pub transform: Option<nana_ui_core::PaintTransform>,
    /// How far the node scrolls what it holds, in its own space: its
    /// children's bounds are offsets in its space moved by `-scroll`
    /// ([`Self::children_to_parent`]), so a scroll changes this node alone
    /// and not the boxes it carries. Its scroll offset, scaled into its space
    /// where its box stands upright there; `[0, 0]` on a node that does not
    /// scroll, on one whose children are placed from their viewport boxes
    /// (inside a 3D context, a modal frame or a motion overlay: their bounds
    /// then hold the scroll), and in viewport projections. A platform tree
    /// takes [`Self::children_to_parent`] as the node's transform and its
    /// own box moved by `scroll` as its bounds, as AccessKit does.
    pub scroll: [f32; 2],
    /// What the node's clip chain leaves of the viewport, in viewport
    /// coordinates: the overflow containers whose clip reaches it (#201),
    /// each where it sits after the scroll above it. `None` when no
    /// container clips it. `bounds` is the whole box; the part of it inside
    /// this is the part painted and hit. An absolute box whose containing
    /// block lies outside a scroller is not clipped by it, nor is a `fixed`
    /// box by anything. It stays in the viewport, where a box moving under
    /// a still scroller does not change it.
    pub clip: Option<LayoutBox>,
    /// The writing mode and direction its text reads in (#59): which way an
    /// assistive technology walks a text run.
    pub writing: nana_ui_core::WritingContext,
}

impl AccessibilityNode {
    /// The map from this node's space into its parent's: the move by
    /// `bounds`' `(x, y)` after [`Self::transform`], in the `matrix(a, b, c,
    /// d, e, f)` convention (`x' = a·x + c·y + e`).
    pub fn to_parent(&self) -> nana_ui_core::PaintTransform {
        let mut placed = self.transform.unwrap_or_default();
        placed.e += self.bounds.x;
        placed.f += self.bounds.y;
        placed
    }

    /// The map from the space this node's children's bounds are offsets in
    /// into its parent's: [`Self::to_parent`] after the move by `-scroll`.
    pub fn children_to_parent(&self) -> nana_ui_core::PaintTransform {
        let placed = self.to_parent();
        if self.scroll == [0.0, 0.0] {
            return placed;
        }
        placed.then(nana_ui_core::PaintTransform {
            e: -self.scroll[0],
            f: -self.scroll[1],
            ..nana_ui_core::PaintTransform::IDENTITY
        })
    }

    /// The node's box in its own space: `bounds`' size at the origin.
    pub fn local_bounds(&self) -> LayoutBox {
        LayoutBox {
            x: 0.0,
            y: 0.0,
            ..self.bounds
        }
    }
}

/// Where every node of a relative accessibility projection
/// ([`crate::UiWorld::project_accessibility`], its deltas applied) stands in
/// the viewport: [`AccessibilityNode::to_parent`] multiplied down each
/// node's parent chain, each parent's after its scroll
/// ([`AccessibilityNode::children_to_parent`]). A node whose parent is not among the nodes is
/// placed from the viewport, as a root is.
///
/// For automation, hit queries and tests that hold the relative tree; a
/// world at hand gives the boxes directly with
/// [`crate::UiWorld::project_accessibility_in_viewport`].
#[derive(Debug, Clone, Default)]
pub struct AccessibilityPlacements {
    /// Each node's map to the viewport, its own box, and the map its
    /// children's space takes to the viewport.
    to_viewport: std::collections::HashMap<
        StableNodeId,
        (
            nana_ui_core::PaintTransform,
            LayoutBox,
            nana_ui_core::PaintTransform,
        ),
    >,
}

impl AccessibilityPlacements {
    /// Place `nodes`, in any order.
    pub fn new<'a>(nodes: impl IntoIterator<Item = &'a AccessibilityNode>) -> Self {
        let nodes: std::collections::HashMap<StableNodeId, &AccessibilityNode> =
            nodes.into_iter().map(|node| (node.id, node)).collect();
        let mut to_viewport = std::collections::HashMap::with_capacity(nodes.len());
        let mut chain = Vec::new();
        for &start in nodes.keys() {
            let mut at = Some(start);
            // Up to the first node already placed, or one with no parent here.
            while let Some(id) = at {
                if to_viewport.contains_key(&id) || chain.contains(&id) {
                    break;
                }
                chain.push(id);
                at = nodes[&id]
                    .parent
                    .filter(|parent| nodes.contains_key(parent));
            }
            while let Some(id) = chain.pop() {
                let node = nodes[&id];
                let above = node
                    .parent
                    .and_then(|parent| to_viewport.get(&parent))
                    .map_or(
                        nana_ui_core::PaintTransform::IDENTITY,
                        |(_, _, children)| *children,
                    );
                let placed = above.then(node.to_parent());
                let children = above.then(node.children_to_parent());
                to_viewport.insert(id, (placed, node.local_bounds(), children));
            }
        }
        Self { to_viewport }
    }

    /// The map from `id`'s space to the viewport.
    pub fn transform(&self, id: StableNodeId) -> Option<nana_ui_core::PaintTransform> {
        self.to_viewport.get(&id).map(|(placed, ..)| *placed)
    }

    /// `id`'s box corners in the viewport: top left, top right, bottom
    /// right, bottom left of its own box.
    pub fn corners(&self, id: StableNodeId) -> Option<[[f32; 2]; 4]> {
        let (placed, local, _) = self.to_viewport.get(&id)?;
        let point = |x: f32, y: f32| {
            [
                placed.a * x + placed.c * y + placed.e,
                placed.b * x + placed.d * y + placed.f,
            ]
        };
        let (right, bottom) = (local.width, local.height);
        Some([
            point(0.0, 0.0),
            point(right, 0.0),
            point(right, bottom),
            point(0.0, bottom),
        ])
    }

    /// The box around `id`'s corners in the viewport: where
    /// [`crate::UiWorld::project_accessibility_in_viewport`] puts it, up to
    /// rounding.
    pub fn viewport_bounds(&self, id: StableNodeId) -> Option<LayoutBox> {
        let corners = self.corners(id)?;
        let (mut left, mut top) = (f32::INFINITY, f32::INFINITY);
        let (mut right, mut bottom) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for [x, y] in corners {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        Some(LayoutBox {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// Whether the viewport point `(x, y)` is inside `id`'s box, as a
    /// platform hit test through the node's transforms finds it.
    pub fn contains(&self, id: StableNodeId, x: f32, y: f32) -> bool {
        let Some((placed, local, _)) = self.to_viewport.get(&id) else {
            return false;
        };
        let det = placed.a * placed.d - placed.b * placed.c;
        if det == 0.0 || !det.is_finite() {
            return false;
        }
        let (dx, dy) = (x - placed.e, y - placed.f);
        let lx = (placed.d * dx - placed.c * dy) / det;
        let ly = (placed.a * dy - placed.b * dx) / det;
        lx >= 0.0 && ly >= 0.0 && lx <= local.width && ly <= local.height
    }
}

/// The logical scroll position and range exposed to assistive technology.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccessibilityScrollAxis {
    pub value: f64,
    pub minimum: f64,
    pub maximum: f64,
}

/// Stable IDs for menu rows that are painted by a menu surface rather than
/// retained as separate view nodes. The top bit is reserved for these virtual
/// descendants; the remaining bits carry the owning menu ID and row index.
///
/// Keeping the identity derived from the menu and visible row index means a
/// screen reader can retain focus while a context menu is reprojected, while
/// still allowing filtering and nested levels to replace the row set.
/// The first slot of a keyed menu row; positional slots stay below it.
const KEYED_MENU_SLOT: u16 = 0x8000;

/// The accessibility slot of each row of a menu, in row order. A positional
/// row's slot is its index plus one; a keyed row's comes from its key, so it
/// stays put when rows before it are filtered out. Keys that collide take the
/// next free keyed slot in row order. 0 marks a row that has no slot.
pub fn menu_row_slots(rows: &[SelectOptionData]) -> Vec<u16> {
    let mut taken = std::collections::HashSet::new();
    rows.iter()
        .enumerate()
        .map(|(index, row)| match row.key {
            Some(key) => {
                if taken.len() >= usize::from(KEYED_MENU_SLOT) {
                    return 0;
                }
                let folded = key ^ (key >> 15) ^ (key >> 30) ^ (key >> 45) ^ (key >> 60);
                let mut slot = KEYED_MENU_SLOT | (folded as u16 & 0x7fff);
                while !taken.insert(slot) {
                    slot = KEYED_MENU_SLOT | (slot.wrapping_add(1) & 0x7fff);
                }
                slot
            }
            None => u16::try_from(index + 1)
                .ok()
                .filter(|slot| *slot < KEYED_MENU_SLOT)
                .unwrap_or(0),
        })
        .collect()
}

/// The row of `rows` that holds accessibility `slot` now.
pub fn menu_row_index(rows: &[SelectOptionData], slot: u16) -> Option<usize> {
    if slot == 0 {
        return None;
    }
    menu_row_slots(rows)
        .iter()
        .position(|candidate| *candidate == slot)
}

/// Bit 63 marks a virtual descendant; bit 62 tells a tree's from a menu's.
const VIRTUAL_NODE: u64 = 0x8000_0000_0000_0000;
const VIRTUAL_TREE_ITEM: u64 = 0x4000_0000_0000_0000;
/// Bits 54–61 hold the part of a row a virtual descendant is: 0 for the row
/// itself, one plus the column for a tree row's toggle in that column (#353),
/// and 1 under a menu owner for a select field's list box.
const VIRTUAL_PART_SHIFT: u32 = 54;
const VIRTUAL_PART_MAX: u64 = 0xff;
/// The largest owner id a virtual descendant can encode, in bits 16–53.
const VIRTUAL_OWNER_MAX: u64 = 0x3f_ffff_ffff;

fn virtual_descendant_id(
    kind: u64,
    part: u64,
    owner: StableNodeId,
    slot: u16,
) -> Option<StableNodeId> {
    let owner = owner.get();
    if slot == 0 || owner > VIRTUAL_OWNER_MAX || part > VIRTUAL_PART_MAX {
        return None;
    }
    StableNodeId::new(
        VIRTUAL_NODE | kind | (part << VIRTUAL_PART_SHIFT) | (owner << 16) | u64::from(slot),
    )
}

/// The kind bit, part, owner and slot of a virtual descendant.
fn decode_virtual_descendant(id: StableNodeId) -> Option<(u64, u64, StableNodeId, u16)> {
    let raw = id.get();
    if raw & VIRTUAL_NODE == 0 {
        return None;
    }
    let slot = (raw & u64::from(u16::MAX)) as u16;
    if slot == 0 {
        return None;
    }
    let owner = StableNodeId::new((raw >> 16) & VIRTUAL_OWNER_MAX)?;
    let part = (raw >> VIRTUAL_PART_SHIFT) & VIRTUAL_PART_MAX;
    Some((raw & VIRTUAL_TREE_ITEM, part, owner, slot))
}

/// The virtual accessibility node of the row in `slot` of `menu`'s rows (see
/// [`menu_row_slots`]).
pub fn virtual_menu_item_id(menu: StableNodeId, slot: u16) -> Option<StableNodeId> {
    virtual_descendant_id(0, 0, menu, slot)
}

/// The virtual accessibility node of the list box an open Select, Dropdown
/// or SearchDropdown `field` shows: a child of the field, the parent of its
/// options, which are [`virtual_menu_item_id`]s of the field.
pub fn virtual_listbox_id(field: StableNodeId) -> Option<StableNodeId> {
    virtual_descendant_id(0, 1, field, 1)
}

/// The menu and row slot a virtual menu row node stands for.
pub fn decode_virtual_menu_item(id: StableNodeId) -> Option<(StableNodeId, u16)> {
    match decode_virtual_descendant(id)? {
        (0, 0, menu, slot) => Some((menu, slot)),
        _ => None,
    }
}

/// The virtual accessibility node of a visible `TreeView` row. `slot` is the
/// row's position among the visible rows plus one, so only the first
/// `u16::MAX` rows have one.
pub fn virtual_tree_item_id(tree: StableNodeId, slot: u16) -> Option<StableNodeId> {
    virtual_descendant_id(VIRTUAL_TREE_ITEM, 0, tree, slot)
}

/// The tree and row slot a virtual tree row node stands for.
pub fn decode_virtual_tree_item(id: StableNodeId) -> Option<(StableNodeId, u16)> {
    match decode_virtual_descendant(id)? {
        (VIRTUAL_TREE_ITEM, 0, tree, slot) => Some((tree, slot)),
        _ => None,
    }
}

/// The virtual accessibility node of the toggle in `column` of a visible
/// `TreeView` row (see [`virtual_tree_item_id`] for `slot`), a child of the
/// row's node. Only the first 255 columns have one.
pub fn virtual_tree_toggle_id(
    tree: StableNodeId,
    slot: u16,
    column: usize,
) -> Option<StableNodeId> {
    let part = u64::try_from(column).ok()?.checked_add(1)?;
    virtual_descendant_id(VIRTUAL_TREE_ITEM, part, tree, slot)
}

/// The tree, row slot and column a virtual tree toggle node stands for.
pub fn decode_virtual_tree_toggle(id: StableNodeId) -> Option<(StableNodeId, u16, usize)> {
    match decode_virtual_descendant(id)? {
        (VIRTUAL_TREE_ITEM, part @ 1.., tree, slot) => Some((tree, slot, (part - 1) as usize)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityDelta {
    pub generation: u64,
    pub updated: Vec<AccessibilityNode>,
    pub removed: Vec<StableNodeId>,
}

/// One platform-facing accessibility transaction.
///
/// Retained hosts normally emit [`Self::Delta`]. [`Self::Full`] is the bounded
/// fallback when a consumer has not drained changes quickly enough.
#[derive(Debug, Clone, PartialEq)]
pub enum AccessibilityUpdate {
    Full {
        /// `None` is reserved for snapshot-only hosts without retained revisions.
        generation: Option<u64>,
        nodes: Vec<AccessibilityNode>,
    },
    Delta(AccessibilityDelta),
}

/// Backend-neutral action requested by a platform accessibility service.
#[derive(Debug, Clone, PartialEq)]
pub enum AccessibilityAction {
    Click,
    /// Activate one painted row in a menu surface. The row is a virtual
    /// accessibility node, so route it back to the retained ContextMenu.
    ActivateMenuItem {
        menu: StableNodeId,
        /// The row's slot, as [`decode_virtual_menu_item`] reads it.
        slot: u16,
    },
    Focus,
    /// Increase a numeric control by one exposed step.
    Increment,
    /// Decrease a numeric control by one exposed step.
    Decrement,
    /// Open an expandable control such as a combobox.
    Expand,
    /// Close an expandable control such as a combobox.
    Collapse,
    /// Move the target scroll container in the requested direction, by a
    /// line or a viewport. The runtime clamps the result to its published
    /// range.
    Scroll(AccessibilityScrollDirection, AccessibilityScrollUnit),
    /// Scroll the target container to this offset (a screen reader's "set
    /// scroll percent"), clamped to its published range.
    SetScrollOffset(ScrollOffset),
    SetValue(String),
    SetSelection(TextSelection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessibilityScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// How far one assistive scroll step goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessibilityScrollUnit {
    /// One line, as a wheel notch scrolls (UIA's small increment).
    Item,
    /// One viewport (UIA's large increment, VoiceOver's page scroll).
    #[default]
    Page,
}

impl AccessibilityScrollDirection {
    /// The offset change of one step in this direction over a viewport of
    /// this size. A line never steps past a whole viewport.
    pub fn delta(
        self,
        unit: AccessibilityScrollUnit,
        viewport_width: f32,
        viewport_height: f32,
    ) -> ScrollOffset {
        let step = |viewport: f32| match unit {
            // A line is what a wheel notch scrolls.
            AccessibilityScrollUnit::Item => {
                crate::framework::LINE_SCROLL_EXTENT.min(viewport.max(0.0))
            }
            AccessibilityScrollUnit::Page => viewport,
        };
        match self {
            Self::Up => ScrollOffset {
                x: 0.0,
                y: -step(viewport_height),
            },
            Self::Down => ScrollOffset {
                x: 0.0,
                y: step(viewport_height),
            },
            Self::Left => ScrollOffset {
                x: -step(viewport_width),
                y: 0.0,
            },
            Self::Right => ScrollOffset {
                x: step(viewport_width),
                y: 0.0,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityActionRequest {
    pub target: StableNodeId,
    pub action: AccessibilityAction,
}

/// Stable capture/target/bubble route derived from the retained hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRoute {
    /// Ancestors from the document root down to the target's parent.
    pub capture: Vec<StableNodeId>,
    pub target: StableNodeId,
    /// Ancestors from the target's parent back to the document root.
    pub bubble: Vec<StableNodeId>,
}

/// Subscribed DOM event names. Capture/bubble paths stay on [`EventRoute`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventListeners {
    events: BTreeSet<String>,
}

impl EventListeners {
    pub fn contains(&self, event: &str) -> bool {
        self.events.contains(event)
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.events.iter().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub(crate) fn set(&mut self, event: String, enabled: bool) {
        if enabled {
            self.events.insert(event);
        } else {
            self.events.remove(&event);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerCaptureChange {
    pub pointer_id: u64,
    pub target: StableNodeId,
    pub captured: bool,
}

impl Default for InteractionState {
    fn default() -> Self {
        Self {
            pointer_events: true,
            focusable: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImeComposition {
    pub text: String,
    pub selection: Option<(usize, usize)>,
}

impl ImeComposition {
    pub fn view(&self) -> ImeView<'_> {
        ImeView {
            text: &self.text,
            selection: self.selection,
        }
    }
}

impl PartialEq<ImeView<'_>> for ImeComposition {
    fn eq(&self, other: &ImeView<'_>) -> bool {
        other == self
    }
}

/// An editor's IME state as the world holds it: the preedit text and the
/// IME's own cursor or selection inside it, in bytes of that text.
///
/// Derived from the editor's [`nana_text::EditSession`]; an IME that is
/// attached with nothing composed reads as an empty `text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImeView<'a> {
    pub text: &'a str,
    pub selection: Option<(usize, usize)>,
}

impl ImeView<'_> {
    pub fn to_composition(&self) -> ImeComposition {
        ImeComposition {
            text: self.text.to_owned(),
            selection: self.selection,
        }
    }
}

impl PartialEq<ImeComposition> for ImeView<'_> {
    fn eq(&self, other: &ImeComposition) -> bool {
        self.text == other.text && self.selection == other.selection
    }
}

/// An editor's committed text and selections as the world holds them: a
/// read-only view of its [`nana_text::EditSession`], the one storage of that
/// text (Issue #182). Nothing is copied to read it; [`Self::to_state`] makes
/// an owned [`TextInputState`] for code that wants to edit a copy.
#[derive(Debug, Clone, Copy)]
pub struct TextInputView<'a> {
    pub value: &'a str,
    pub selection: TextSelection,
    /// The cursors besides `selection`, in document order.
    pub additional_selections: &'a [TextSelection],
    session: &'a nana_text::EditSession,
}

impl<'a> TextInputView<'a> {
    pub fn of(session: &'a nana_text::EditSession) -> Self {
        Self {
            value: session.as_str(),
            selection: session.selection(),
            additional_selections: session.additional_selections(),
            session,
        }
    }

    pub fn session(&self) -> &'a nana_text::EditSession {
        self.session
    }

    /// The committed text as an O(1) shared copy that names its bytes.
    pub fn value_shared(&self) -> TextValue {
        self.session.snapshot()
    }

    pub fn has_additional_selections(&self) -> bool {
        !self.additional_selections.is_empty()
    }

    /// Every selection in document order, the primary among them.
    pub fn selections(&self) -> std::borrow::Cow<'a, [TextSelection]> {
        self.session.selections()
    }

    pub fn to_state(&self) -> TextInputState {
        TextInputState {
            value: self.session.snapshot(),
            selection: self.selection,
            additional_selections: self.additional_selections.to_vec(),
        }
    }
}

impl PartialEq for TextInputView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.selection == other.selection
            && self.additional_selections == other.additional_selections
            && (self.value_shared().same_identity(&other.value_shared())
                || self.value == other.value)
    }
}

impl PartialEq<TextInputState> for TextInputView<'_> {
    fn eq(&self, other: &TextInputState) -> bool {
        self.selection == other.selection
            && self.additional_selections == other.additional_selections.as_slice()
            // By identity first: a state holding the session's own buffer
            // compares without reading it.
            && self.value_shared() == other.value
    }
}

impl PartialEq<TextInputView<'_>> for TextInputState {
    fn eq(&self, other: &TextInputView<'_>) -> bool {
        other == self
    }
}

/// A caret (`anchor == focus`) or a selection, in committed-value bytes.
///
/// `affinity` belongs to `focus` — the caret end. One byte offset can be two
/// positions on screen: the end of the line before a soft wrap
/// ([`TextAffinity::Upstream`]) and the start of the line after it
/// ([`TextAffinity::Downstream`]), and either side of a BiDi boundary. Only a
/// pointer hit and visual motion know which one the user meant, so they carry
/// it here; everything that derives a selection from bytes alone
/// (`TextSelection::new`, `TextSelection::caret`, every edit) leaves the
/// default, and text that does not wrap draws both the same. Equality counts
/// the affinity: the same offset on the other side is another place on screen.
///
/// The editor session's own selection type (Issue #182): the value a Runtime
/// editor reports is the one its [`nana_text::EditSession`] holds.
pub type TextSelection = nana_text::EditSelection;

/// Scans the logical line around `offset`, not the whole value.
fn is_grapheme_boundary(value: &str, offset: usize) -> bool {
    nana_text::editable::navigation::is_grapheme_boundary(value, offset)
}

/// `selection` with both ends snapped back onto grapheme boundaries of
/// `value`, the way the editor session snaps what it is handed: a focus the
/// snap moved loses its affinity.
fn snapped_selection(value: &str, selection: TextSelection) -> TextSelection {
    if selection.is_valid_for(value) {
        return selection;
    }
    let snap =
        |offset: usize| nana_text::editable::navigation::snap_to_grapheme(value, offset, false);
    let focus = snap(selection.focus);
    TextSelection {
        anchor: snap(selection.anchor),
        focus,
        affinity: if focus == selection.focus {
            selection.affinity
        } else {
            TextAffinity::Downstream
        },
    }
}

/// Committed editable text and its selection, as components hold it and the
/// world is handed it. The world's editor session is where the text lives
/// (Issue #182) and `value` shares its buffer. IME preedit is not here: it
/// lives in the session only ([`crate::UiWorld::ime`]), so cancelling a
/// composition never touches committed text.
///
/// Beyond the primary [`TextSelection`], a multiline editor can hold
/// `additional_selections` (Zed-style multiple cursors). The invariant set:
/// spans are valid for `value`, sorted by offset, and pairwise disjoint (the
/// full collection is the merge of `selection` and `additional_selections`;
/// [`TextInputState::selections`] reports it). Keep the collection normalized
/// after every edit with [`TextInputState::normalize_selections`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextInputState {
    /// Shared with whatever else holds this text — the world's editor
    /// session among them (Issue #182): cloning a state copies no text, and
    /// the first edit of a shared value is the only copy it makes.
    pub value: TextValue,
    pub selection: TextSelection,
    /// Extra cursors/selections, kept empty for the single-cursor fast path.
    pub additional_selections: Vec<TextSelection>,
}

impl TextInputState {
    pub fn new(value: impl Into<TextValue>) -> Self {
        let value = value.into();
        let selection = TextSelection::caret(value.len());
        Self {
            value,
            selection,
            additional_selections: Vec::new(),
        }
    }

    /// A session holding this state: what the world stores for an editor.
    /// Shares the value's buffer.
    pub fn to_session(&self) -> nana_text::EditSession {
        nana_text::EditSession::with_selections(
            self.value.clone(),
            self.selection,
            self.additional_selections.iter().copied(),
        )
    }

    /// Whether more than one cursor/selection is active. Hot paths check this
    /// first so single-cursor editing and painting stay allocation-free.
    pub fn has_additional_selections(&self) -> bool {
        !self.additional_selections.is_empty()
    }

    /// The complete selection set: [`TextInputState::selection`] plus
    /// [`TextInputState::additional_selections`], sorted by span start with
    /// overlapping/touching spans fused. With one cursor this borrows a
    /// one-element slice instead of allocating.
    pub fn selections(&self) -> std::borrow::Cow<'_, [TextSelection]> {
        if self.additional_selections.is_empty() {
            std::borrow::Cow::Borrowed(std::slice::from_ref(&self.selection))
        } else {
            let (primary, additional) = nana_text::editable::normalize_selections(
                self.selection,
                self.additional_selections.iter().copied(),
            );
            let mut all = Vec::with_capacity(additional.len() + 1);
            all.push(primary);
            all.extend(additional);
            all.compact_sort_by_key(|selection| {
                let range = selection.ordered();
                (range.start, range.end)
            });
            std::borrow::Cow::Owned(all)
        }
    }

    /// Restore the multi-selection invariants — the same ones the editor
    /// session keeps, by the same rule ([`nana_text::editable::normalize_selections`]):
    /// ends off a grapheme boundary snap back onto one, overlapping/touching
    /// spans fuse, and a span that fuses with the primary becomes the primary
    /// (the primary cursor's identity never moves onto another span).
    pub fn normalize_selections(&mut self) {
        self.selection = snapped_selection(&self.value, self.selection);
        if self.additional_selections.is_empty() {
            return;
        }
        let value = &self.value;
        let additional: Vec<TextSelection> = self
            .additional_selections
            .drain(..)
            .map(|selection| snapped_selection(value, selection))
            .collect();
        let (primary, additional) =
            nana_text::editable::normalize_selections(self.selection, additional);
        self.selection = primary;
        self.additional_selections = additional;
    }

    /// Add candidate selections, fusing overlaps/touching spans and dropping
    /// candidates that already exist in the set. Reports whether the set grew.
    pub fn add_selections(&mut self, candidates: &[TextSelection]) -> bool {
        if candidates.is_empty() {
            return false;
        }
        let existing = self.selections();
        let mut added = Vec::with_capacity(candidates.len());
        for &candidate in candidates {
            let candidate = snapped_selection(&self.value, candidate);
            if existing.contains(&candidate) || added.contains(&candidate) {
                continue;
            }
            added.push(candidate);
        }
        if added.is_empty() {
            return false;
        }
        drop(existing);
        let (primary, additional) = nana_text::editable::normalize_selections(
            self.selection,
            self.additional_selections.iter().copied().chain(added),
        );
        self.selection = primary;
        self.additional_selections = additional;
        true
    }

    /// Drop every cursor except the primary selection.
    pub fn collapse_selections(&mut self) {
        self.additional_selections.clear();
    }

    /// Remap `additional_selections` across one committed edit that replaced
    /// `removed` bytes at `start` with `inserted` bytes, then restore the
    /// invariants. Single-cursor states stay untouched.
    fn remap_selections_after_edit(&mut self, start: usize, removed: usize, inserted: usize) {
        if self.additional_selections.is_empty() {
            return;
        }
        let end = start + removed;
        let delta = inserted as isize - removed as isize;
        for selection in &mut self.additional_selections {
            let map = |offset: usize| -> usize {
                if offset <= start {
                    offset
                } else if offset >= end {
                    ((offset as isize + delta).max(start as isize)) as usize
                } else {
                    // Inside the replaced span: collapse onto the edit point.
                    start + inserted
                }
            };
            let focus = map(selection.focus);
            // 偏移被编辑挪动过，它当初解析在软换行哪一侧就不再作数。
            if focus != selection.focus {
                selection.affinity = TextAffinity::Downstream;
            }
            selection.anchor = map(selection.anchor);
            selection.focus = focus;
        }
    }

    /// Replace the text of every selection with `text` (one cursor replaces
    /// its own selection; multiple cursors each receive an insertion) and
    /// park every cursor at the end of its inserted text.
    pub fn replace_selection(&mut self, text: &str) -> bool {
        if !self.selection.is_valid_for(&self.value) {
            return false;
        }
        if !self.has_additional_selections() {
            let range = self.selection.ordered();
            let caret = range.start + text.len();
            self.value.replace_range(range.clone(), text);
            self.selection = TextSelection::caret(caret);
            return true;
        }
        // Multi-cursor: one insertion per selection against the pre-edit
        // value, spliced in a single pass.
        let selections = self.selections();
        let primary_index = selections
            .iter()
            .position(|selection| *selection == self.selection)
            .unwrap_or(0);
        let edits: Vec<(TextSelection, Option<crate::text_editing::CursorEdit>)> = selections
            .iter()
            .map(|&selection| {
                let edit = if selection.is_valid_for(&self.value) {
                    let range = selection.ordered();
                    let caret = range.start + text.len();
                    Some(crate::text_editing::CursorEdit::Span(
                        crate::text_editing::TextReplacement {
                            range,
                            insert: text.to_owned(),
                            caret,
                        },
                    ))
                } else {
                    None
                };
                (selection, edit)
            })
            .collect();
        let Some((next_value, next_selections)) =
            crate::text_editing::apply_cursor_edits(&self.value, &edits)
        else {
            return false;
        };
        self.value = next_value.into();
        self.selection = next_selections
            .get(primary_index)
            .copied()
            .unwrap_or_else(|| TextSelection::caret(self.value.len()));
        self.additional_selections = next_selections
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != primary_index)
            .map(|(_, selection)| *selection)
            .collect();
        self.normalize_selections();
        true
    }

    /// Replace only the primary selection's text (IME commit path); every
    /// other cursor survives the edit through offset remapping. This is the
    /// documented multi-cursor IME restriction: composition commits to the
    /// primary cursor alone.
    pub fn replace_primary_selection(&mut self, text: &str) -> bool {
        if !self.selection.is_valid_for(&self.value) {
            return false;
        }
        let range = self.selection.ordered();
        let caret = range.start + text.len();
        self.value.replace_range(range.clone(), text);
        self.selection = TextSelection::caret(caret);
        self.remap_selections_after_edit(range.start, range.len(), text.len());
        self.normalize_selections();
        true
    }

    /// Delete UTF-8 bytes before and after the current selection, and the
    /// selection with them.
    ///
    /// IME preedit is stored separately and is not touched. Returns false when
    /// the selection is invalid, the span is empty, the range would overflow,
    /// or either end is not a character boundary.
    pub fn delete_surrounding(&mut self, before_bytes: usize, after_bytes: usize) -> bool {
        self.delete_ime_surrounding(before_bytes, after_bytes, false)
    }

    /// [`Self::delete_surrounding`] as an IME asks for it. While `composing`,
    /// the selection is the text the preedit stands in for: it is kept, and
    /// only the bytes around it go, so cancelling the composition still finds
    /// it. The rule is `nana-text`'s ([`nana_text::editable::ime`]).
    pub fn delete_ime_surrounding(
        &mut self,
        before_bytes: usize,
        after_bytes: usize,
        composing: bool,
    ) -> bool {
        if !self.selection.is_valid_for(&self.value) {
            return false;
        }
        let anchor = self.selection.ordered();
        let Some(deletion) = nana_text::editable::ime::surrounding_deletion(
            &self.value,
            anchor.clone(),
            before_bytes,
            after_bytes,
            composing,
        ) else {
            return false;
        };
        // The later range first, so the earlier one's offsets still hold.
        for range in [deletion.after.clone(), deletion.before.clone()] {
            if range.is_empty() {
                continue;
            }
            self.value.replace_range(range.clone(), "");
            self.remap_selections_after_edit(range.start, range.len(), 0);
        }
        self.selection = if composing {
            TextSelection::new(
                deletion.map_offset(anchor.start),
                deletion.map_offset(anchor.end),
            )
        } else {
            TextSelection::caret(deletion.before.start)
        };
        self.normalize_selections();
        true
    }

    /// Replace a controlled value while keeping a valid selection when
    /// possible. If the old offsets no longer land on UTF-8 boundaries, move
    /// the caret to the new end. A wholesale value replacement also drops any
    /// additional cursors: their offsets have no meaning in foreign text.
    pub fn replace_value(&mut self, value: impl Into<TextValue>) {
        self.value = value.into();
        if !self.selection.is_valid_for(&self.value) {
            self.selection = TextSelection::caret(self.value.len());
        }
        self.additional_selections.clear();
    }

    /// Accept a complete value snapshot from a native editor.
    ///
    /// Native controlled editors commonly report the resulting value without
    /// exposing their internal selection. Infer the caret from the minimal
    /// changed span so retained text, accessibility, and application events
    /// commit one value without forcing every edit to the end.
    pub fn synchronize_editor_value(&mut self, value: impl Into<String>) {
        let value = value.into();
        if self.value == value {
            return;
        }
        let prefix = self
            .value
            .chars()
            .zip(value.chars())
            .take_while(|(current, next)| current == next)
            .map(|(character, _)| character.len_utf8())
            .sum::<usize>();
        let suffix = self.value[prefix..]
            .chars()
            .rev()
            .zip(value[prefix..].chars().rev())
            .take_while(|(current, next)| current == next)
            .map(|(_, character)| character.len_utf8())
            .sum::<usize>();
        let caret = value.len() - suffix;
        self.value = value.into();
        self.selection = TextSelection::caret(caret);
        // Native editor snapshots carry a single selection; drop the rest.
        self.additional_selections.clear();
    }
}

/// Backend-neutral custom render content attached to one retained UI node.
///
/// First-class layout/Scene citizen: the same clip, z-index, hit-test, and
/// document order as Quad/Text. `renderer` selects an installed renderer
/// extension and `resource` is an opaque application-owned lookup key. Neither
/// field exposes a GPU backend object, so the same extraction can be consumed
/// by WGPU or a future RHI.
///
/// [`Self::fit`] is presentation-only. Host-texture sampling uses it to choose
/// a destination rect; other renderers ignore Fill.
///
/// [`Self::params`] carries per-node presentation values whose meaning is
/// defined by `renderer` alone. Runtime never interprets them, so a renderer
/// can reach its own painter without Runtime learning a shading model.
/// [`Self::dedicated_pass`] asks the painter to open a pass for this node
/// instead of joining the current one.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomRenderNode {
    pub renderer: Arc<str>,
    pub resource: Arc<str>,
    pub revision: u64,
    pub fit: nana_ui_core::ContentFit,
    pub params: Option<Arc<[f32]>>,
    pub dedicated_pass: bool,
    /// 在纹理下方绘制 alpha 棋盘底（host texture 渲染器契约）。
    pub checkerboard: bool,
    /// 纹理缩放系数，1.0 为适配原始大小（host texture 渲染器契约）。
    pub zoom: f32,
    /// 采样方式（host texture 渲染器契约）：默认单层双线性，宿主按
    /// `painted_extent` 准备尺寸；[`nana_ui_core::ImageSampling::Mipmap`]
    /// 对宿主提供的 mip 链做三线性采样。
    pub sampling: nana_ui_core::ImageSampling,
    /// Type-erased payload for inline custom GPU renderers (for example charts),
    /// keeping `nana-ui-scene` decoupled from component model crates.
    pub payload: Option<crate::CustomGpuPayload>,
    /// Animation deadline for an inline GPU payload's active transition or hover.
    pub transition_until: Option<std::time::Duration>,
    /// Node-local ink bounds extending beyond `LayoutBox` when specified.
    pub ink_bounds: Option<nana_ui_core::LogicalRect>,
    /// The texture already holds what the node's subtree would draw (a
    /// vector rasterized whole), so nothing below the node paints.
    pub covers_subtree: bool,
}

impl CustomRenderNode {
    pub fn new(
        renderer: impl Into<Arc<str>>,
        resource: impl Into<Arc<str>>,
        revision: u64,
    ) -> Self {
        Self {
            renderer: renderer.into(),
            resource: resource.into(),
            revision,
            fit: nana_ui_core::ContentFit::Fill,
            params: None,
            dedicated_pass: false,
            checkerboard: false,
            zoom: 1.0,
            sampling: nana_ui_core::ImageSampling::Resample,
            payload: None,
            transition_until: None,
            ink_bounds: None,
            covers_subtree: false,
        }
    }

    /// Whether `renderer` draws this node. Renderer names are an open
    /// namespace (an extension registers its own); this is the one place a
    /// name is compared.
    pub fn renders(&self, renderer: &str) -> bool {
        self.renderer.as_ref() == renderer
    }

    /// Whether the node samples a host texture ([`crate::HOST_TEXTURE_RENDERER`]).
    pub fn is_host_texture(&self) -> bool {
        self.renders(crate::HOST_TEXTURE_RENDERER)
    }

    /// Declare that the texture holds the whole subtree
    /// ([`Self::covers_subtree`]).
    pub const fn with_covers_subtree(mut self, covers_subtree: bool) -> Self {
        self.covers_subtree = covers_subtree;
        self
    }

    pub const fn with_fit(mut self, fit: nana_ui_core::ContentFit) -> Self {
        self.fit = fit;
        self
    }

    /// 选择采样方式，见 [`nana_ui_core::ImageSampling`]。
    pub const fn with_sampling(mut self, sampling: nana_ui_core::ImageSampling) -> Self {
        self.sampling = sampling;
        self
    }

    /// 在纹理下方绘制 alpha 棋盘底。
    pub const fn with_checkerboard(mut self, checkerboard: bool) -> Self {
        self.checkerboard = checkerboard;
        self
    }

    /// 设置纹理缩放系数（非有限值忽略，保持原值语义为 1.0 由调用方保证）。
    pub const fn with_zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    /// Attaches renderer-defined presentation values. Non-finite entries become
    /// zero so a painter never uploads NaN into a uniform.
    pub fn with_params(mut self, params: impl IntoIterator<Item = f32>) -> Self {
        self.params = Some(
            params
                .into_iter()
                .map(|value| if value.is_finite() { value } else { 0.0 })
                .collect(),
        );
        self
    }

    /// Requests a dedicated render pass for this node.
    pub const fn with_dedicated_pass(mut self, dedicated_pass: bool) -> Self {
        self.dedicated_pass = dedicated_pass;
        self
    }

    /// Attaches an opaque component payload for inline GPU rendering.
    pub fn with_payload(mut self, payload: crate::CustomGpuPayload) -> Self {
        self.payload = Some(payload);
        self
    }

    /// Records the animation deadline when an inline GPU payload is in motion.
    pub const fn with_transition_until(
        mut self,
        transition_until: Option<std::time::Duration>,
    ) -> Self {
        self.transition_until = transition_until;
        self
    }

    /// Sets node-local ink bounds for culling and dirty-region accounting.
    pub const fn with_ink_bounds(mut self, ink_bounds: Option<nana_ui_core::LogicalRect>) -> Self {
        self.ink_bounds = ink_bounds;
        self
    }

    /// Renderer-defined parameter at `index`, or `None` when absent.
    pub fn param(&self, index: usize) -> Option<f32> {
        self.params
            .as_ref()
            .and_then(|params| params.get(index))
            .copied()
    }
}

/// One document-level text selection. Not a second TextInput.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentTextSelection {
    pub node: StableNodeId,
    pub start: usize,
    pub end: usize,
    pub lines: Vec<LayoutBox>,
}

impl DocumentTextSelection {
    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    pub fn ordered(&self) -> (usize, usize) {
        if self.start <= self.end {
            (self.start, self.end)
        } else {
            (self.end, self.start)
        }
    }
}

/// What a [`crate::RichTextEditor`] draws over its text, in byte offsets of
/// the text the node shows (the document with any IME preedit spliced in).
/// The scene turns them into rectangles from the very layout the text is
/// drawn from, so the caret never lags a frame behind the glyphs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichEditorMarks {
    /// Selected bytes; empty for a caret alone.
    pub selection: std::ops::Range<usize>,
    /// The caret's byte, when one is drawn (focused and editable).
    pub caret: Option<usize>,
    /// Draw editor-only objects (marker chips).
    pub show_editor_objects: bool,
}

/// Where a node or floating overlay surface mounts visually in the scene tree.
///
/// Logical ownership, events, focus, and theme tokens always remain with the
/// declared [`ExtractedNode::parent`]; only visual inheritance and paint/hit
/// stacking follow the resolved visual parent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VisualParent {
    /// Document root overlay scope (`OverlayMount::NearestModal` outside any modal).
    #[default]
    Root,
    /// Top-layer overlay scope (`OverlayMount::TopLayer`), escaping and stacking above all modals.
    TopLayer,
    /// Scoped to an enclosing `ModalFrame` (`OverlayMount::NearestModal` inside a modal):
    /// inherits the modal's visual groups/opacity, skips everything inside the modal body,
    /// and stacks above the modal's body/footer while staying below higher or later modals.
    Modal(StableNodeId),
    /// Normal visual child of `Node(id)` (`OverlayMount::Inline` or ordinary tree hierarchy).
    Node(StableNodeId),
    /// Child of `id`'s floating overlay surface (`VisualNode::Overlay(id)`).
    Overlay(StableNodeId),
}

/// Compact per-node layout facts exported at the extract boundary instead
/// of retaining/cloning a full `Arc<LayoutResult>` per extracted node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedLayout {
    pub generation: u64,
    pub clip_parent: Option<StableNodeId>,
    pub scroll_metrics: Option<crate::ScrollMetrics>,
    pub atomic_inline: bool,
    pub sticky_boxes: crate::StickyBoxes,
}

/// Whether a box with `layout` and its own `z_index` (as
/// [`ExtractedNode::z_index`] carries it) is a paint stacking context: what
/// it holds sorts inside it, and it sorts as one among the boxes of the
/// context around it. Scene paint order and Runtime hit order both ask this,
/// so the pointer goes where the paint is.
///
/// `isolation` and any style `z-index` open one
/// ([`nana_ui_core::LayoutStyle::creates_paint_stacking_context`]), and so
/// does a `z-index` the Runtime gives (an open menu's content, a reorder
/// preview).
pub fn forms_stacking_context(layout: &nana_ui_core::LayoutStyle, z_index: i32) -> bool {
    layout.creates_paint_stacking_context() || z_index != 0
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedNode {
    /// Canonical geometry facts exported at extraction time in the node's own
    /// coordinates (border box at the origin), so a node that only moved keeps
    /// them and scrolling keeps the logical layout generation intact.
    pub extracted_layout: Option<ExtractedLayout>,
    pub id: StableNodeId,
    /// Shared with `UiWorld` so idle extract is an Arc bump, not a `NodeKind` clone.
    pub kind: Arc<NodeKind>,
    pub parent: Option<StableNodeId>,
    /// Visual parent for `VisualNode::Node(self.id)` when it differs from
    /// [`Self::parent`] (e.g., an item inside a triggered menu or a standalone
    /// floating overlay with `OverlayMount`). `None` derives from `parent`.
    pub visual_parent: Option<VisualParent>,
    /// Visual parent for `VisualNode::Overlay(self.id)` (triggered overlay
    /// surfaces and open `Select` menus). `None` mounts at `Root`.
    pub overlay_visual_parent: Option<VisualParent>,
    /// Shared with retained hierarchy. Idle extract does not clone the child list.
    pub children: Arc<Vec<StableNodeId>>,
    /// Where the box stood on the page when this record was extracted. A
    /// renderer that keeps the record of a node only moved since
    /// ([`ExtractedMove`]) places it from [`Self::local_layout`] instead:
    /// everything else the record holds is measured from the box's own
    /// origin, or (a visual that reads the page) extracted again.
    pub layout: LayoutBox,
    /// The box measured from the origin of [`Self::layout_frame`], as
    /// [`crate::UiWorld::local_layout_box`] keeps it: what stays put when a
    /// box above this one moves. The frame's page origin plus this, summed
    /// down from the top one axis at a time, is [`Self::layout`] of a fresh
    /// extraction to the bit.
    pub local_layout: LayoutBox,
    /// What [`Self::local_layout`] is measured from.
    pub layout_frame: crate::LayoutFrame,
    pub scroll_offset: ScrollOffset,
    /// The node's style, its layout the resolved one.
    ///
    /// A renderer that keeps its records
    /// ([`crate::UiWorld::extract_nodes_reusing`]) may read here, of the
    /// fields only layout resolves, exactly these: `position`,
    /// `overflow_x` / `overflow_y`, whether `display` is `Inline`, the
    /// physical padding (`padding` and its four sides), and of a sticky box
    /// its insets (`offset_*`), its margins (`margin` and its four sides)
    /// and its `logical_edges`. A write of any other such field (sizes and
    /// their limits, gaps, alignment, flow, grid, writing, `anchor`, the
    /// insets and margins of a box that is not sticky) does not hand the
    /// node back unless its box changes size, so a kept record holds that
    /// field as it was before the write. Reading one of them off a record
    /// is a stale read until `record_style_read_differs` (`world.rs`) and
    /// the check beside it (`record_style_read`, `world/extraction.rs`)
    /// name it. The cursor and `inert` are not handed back either.
    pub source_style: NodeStyle,
    /// Shared with `UiWorld` resolved style. Copy-on-write when a dirty node mutates.
    pub style: Arc<ComputedStyle>,
    pub text: Option<TextContent>,
    pub text_metrics: Option<TextMetrics>,
    /// The `nana-text` layout `text_metrics` were read from, when a plain text
    /// node resolved through an engine (Issue #95). `None` for text measured by
    /// the host shaper, which a renderer still lays out itself.
    pub text_layout: Option<crate::RetainedTextLayout>,
    /// Whether an authored newline in [`Self::text`] is a line break rather
    /// than a space, as the constraints this node was measured with say.
    ///
    /// Carried rather than re-derived: a renderer that lays this text out
    /// again has to reach the same answer, and `white-space` plus "is this a
    /// multiline editor" is not something the scene can see.
    pub text_preserve_lines: bool,
    /// The node's own `z-index` (0 for `auto`): its level in the stacking
    /// context it sits in, never an ancestor's. See [`forms_stacking_context`].
    pub z_index: i32,
    pub focused: bool,
    /// Whether the node is a text editor: its text is shaped as one and
    /// drawn from the editor presentation, not as plain text.
    pub editable: bool,
    pub text_spans: Vec<ExtractedTextSpan>,
    /// The application's rich text for this node (`SetRichText`), when its
    /// text is still that value's. The scene reads its paint tier; the
    /// shaping tier is already in [`Self::text_layout`].
    pub rich_text: Option<nana_ui_core::RichText>,
    /// What a rich text editor draws over its own text: the selection, the
    /// caret, and whether its editor-only objects show.
    pub rich_editor: Option<RichEditorMarks>,
    /// The node's per-glyph presentation (effects table and reveal).
    pub glyph_presentation: Option<nana_ui_core::GlyphPresentation>,
    /// Radius steps resolved against the installed theme, for the framework
    /// chrome the Scene paints around this node's visual.
    ///
    /// A value the theme decided, carried to the renderer so the renderer
    /// does not go looking for it (`UI_METRICS`).
    pub chrome_radii: nana_ui_core::ChromeRadii,
    pub custom_render: Option<CustomRenderNode>,
    /// File-drop hover overlay resolved from the theme. Scene paints this as a
    /// fill + border on the target box; it is not the node's own background.
    pub drop_hover: Option<DropHoverOverlay>,
    /// Document-level text selection highlights in paragraph-local coordinates.
    pub document_text_selection: Vec<LayoutBox>,
    /// Fill for [`Self::document_text_selection`]: author `::selection` background,
    /// else theme `accent_soft`.
    pub document_text_selection_color: [f32; 4],
    /// Compositor-class overlay bindings and optional advanced layer request.
    /// Logical style stays on [`Self::source_style`]; presentation is not baked in.
    pub compositor: ExtractedCompositor,
    /// What the node's [`crate::Painter`] recorded, resolved against the
    /// installed theme (Issue #217). `None` for every node without a painter,
    /// which keeps the built-in paint path.
    pub custom_paint: Option<Arc<crate::PaintRecording>>,
    /// Node-local paint output projected from [`crate::WidgetVisual`] (open widget visual path).
    pub widget_paint: Option<Arc<crate::WidgetPaintOutput>>,
}

impl ExtractedNode {
    /// Compare every field except [`Self::children`] without cloning `self`.
    pub fn eq_ignoring_children(&self, other: &Self) -> bool {
        let Self {
            extracted_layout,
            id,
            kind,
            parent,
            visual_parent,
            overlay_visual_parent,
            children: _,
            layout,
            local_layout,
            layout_frame,
            scroll_offset,
            source_style,
            style,
            text,
            text_metrics,
            text_layout,
            text_preserve_lines,
            z_index,
            focused,
            editable,
            text_spans,
            rich_text,
            rich_editor,
            glyph_presentation,
            chrome_radii,
            custom_render,
            drop_hover,
            document_text_selection,
            document_text_selection_color,
            compositor,
            custom_paint,
            widget_paint,
        } = self;
        *extracted_layout == other.extracted_layout
            && *id == other.id
            && *kind == other.kind
            && *parent == other.parent
            && *visual_parent == other.visual_parent
            && *overlay_visual_parent == other.overlay_visual_parent
            && *layout == other.layout
            && *local_layout == other.local_layout
            && *layout_frame == other.layout_frame
            && *scroll_offset == other.scroll_offset
            && *source_style == other.source_style
            && *style == other.style
            && *text == other.text
            && *text_metrics == other.text_metrics
            && *text_layout == other.text_layout
            && *text_preserve_lines == other.text_preserve_lines
            && *z_index == other.z_index
            && *focused == other.focused
            && *editable == other.editable
            && *text_spans == other.text_spans
            && *rich_text == other.rich_text
            && *rich_editor == other.rich_editor
            && *glyph_presentation == other.glyph_presentation
            && *chrome_radii == other.chrome_radii
            && *custom_render == other.custom_render
            && *drop_hover == other.drop_hover
            && *document_text_selection == other.document_text_selection
            && *document_text_selection_color == other.document_text_selection_color
            && *compositor == other.compositor
            && *custom_paint == other.custom_paint
            && *widget_paint == other.widget_paint
    }

    /// Compare every field except [`Self::layout`], [`Self::local_layout`],
    /// [`Self::layout_frame`], and [`Self::extracted_layout`] without cloning `self`.
    pub fn eq_ignoring_placement(&self, other: &Self) -> bool {
        let Self {
            extracted_layout: _,
            id,
            kind,
            parent,
            visual_parent,
            overlay_visual_parent,
            children,
            layout: _,
            local_layout: _,
            layout_frame: _,
            scroll_offset,
            source_style,
            style,
            text,
            text_metrics,
            text_layout,
            text_preserve_lines,
            z_index,
            focused,
            editable,
            text_spans,
            rich_text,
            rich_editor,
            glyph_presentation,
            chrome_radii,
            custom_render,
            drop_hover,
            document_text_selection,
            document_text_selection_color,
            compositor,
            custom_paint,
            widget_paint,
        } = self;
        *id == other.id
            && *kind == other.kind
            && *parent == other.parent
            && *visual_parent == other.visual_parent
            && *overlay_visual_parent == other.overlay_visual_parent
            && *children == other.children
            && *scroll_offset == other.scroll_offset
            && *source_style == other.source_style
            && *style == other.style
            && *text == other.text
            && *text_metrics == other.text_metrics
            && *text_layout == other.text_layout
            && *text_preserve_lines == other.text_preserve_lines
            && *z_index == other.z_index
            && *focused == other.focused
            && *editable == other.editable
            && *text_spans == other.text_spans
            && *rich_text == other.rich_text
            && *rich_editor == other.rich_editor
            && *glyph_presentation == other.glyph_presentation
            && *chrome_radii == other.chrome_radii
            && *custom_render == other.custom_render
            && *drop_hover == other.drop_hover
            && *document_text_selection == other.document_text_selection
            && *document_text_selection_color == other.document_text_selection_color
            && *compositor == other.compositor
            && *custom_paint == other.custom_paint
            && *widget_paint == other.widget_paint
    }
}

/// A node layout only moved since the renderer's last extraction: its
/// record is the one the renderer holds, but for where it is measured from
/// (see [`crate::UiWorld::extract_nodes_reusing`]). Only the root of a moved
/// subtree comes as one; what it holds moves with it and is not listed.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedMove {
    pub id: StableNodeId,
    /// Where the box now stands on the page. The renderer's record keeps
    /// the [`ExtractedNode::layout`] it was extracted with: its rectangles
    /// are in that space.
    pub layout: LayoutBox,
    pub local_layout: LayoutBox,
    pub layout_frame: crate::LayoutFrame,
    pub extracted_layout: Option<ExtractedLayout>,
}

/// Scene layer promotion hint produced at extract. Empty for layout/paint tracks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedCompositor {
    /// Winning compositor-class overlay tracks at extract time.
    pub bindings: Vec<nana_ui_core::motion::MotionTrackId>,
    /// Advanced API: request a layer even without an overlay.
    pub request_layer: bool,
}

/// Theme-resolved drop-target hover overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropHoverOverlay {
    pub fill: [f32; 4],
    pub border: [f32; 4],
}

/// Theme-resolved committed-text span ready for Scene paint.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedTextSpan {
    pub start: usize,
    pub end: usize,
    /// The run's colour, in the space it was written in: a syntax or
    /// bracket colour is sRGB, CSS `::selection` may be wider.
    pub color: nana_ui_core::PaintColor,
}

#[cfg(test)]
mod tests {
    use super::{TextAffinity, TextInputState, TextSelection};

    #[test]
    fn layout_box_geometry() {
        use super::LayoutBox;
        let a = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        let b = LayoutBox {
            x: 5.0,
            y: -5.0,
            width: 10.0,
            height: 10.0,
        };
        assert_eq!(
            a.union(b),
            LayoutBox {
                x: 0.0,
                y: -5.0,
                width: 15.0,
                height: 15.0
            }
        );
        assert_eq!(
            a.intersection(b),
            Some(LayoutBox {
                x: 5.0,
                y: 0.0,
                width: 5.0,
                height: 5.0
            })
        );
        let far = LayoutBox { x: 10.0, ..a };
        assert_eq!(a.intersection(far), None);
        assert_eq!(
            a.inset(2.0),
            LayoutBox {
                x: 2.0,
                y: 2.0,
                width: 6.0,
                height: 6.0
            }
        );
        assert_eq!(
            a.inset(8.0),
            LayoutBox {
                x: 5.0,
                y: 5.0,
                width: 0.0,
                height: 0.0
            }
        );
        assert_eq!((a.right(), b.bottom()), (10.0, 5.0));
    }

    #[test]
    fn affinity_is_part_of_where_a_caret_is() {
        // 同一偏移的两侧是屏幕上的两个位置，所以它们不是同一个选区——
        // 否则换一侧不会标脏，caret 不会重画。
        let downstream = TextSelection::caret(3);
        let upstream = downstream.with_affinity(TextAffinity::Upstream);
        assert_eq!(downstream.affinity, TextAffinity::Downstream);
        assert_ne!(downstream, upstream);
        assert_eq!(upstream.ordered(), downstream.ordered());
        assert!(upstream.is_valid_for("abcdef"));
    }

    #[test]
    fn an_edit_that_moves_an_extra_cursor_drops_its_affinity() {
        let mut multi = state(
            "abcdef",
            TextSelection::caret(0),
            vec![
                TextSelection::caret(1).with_affinity(TextAffinity::Upstream),
                TextSelection::caret(5).with_affinity(TextAffinity::Upstream),
            ],
        );
        // 在 3 处插一个字节：1 不动，5 右移——右移的那个当初解析在软换行
        // 哪一侧不再作数。
        multi.remap_selections_after_edit(3, 0, 1);
        assert_eq!(
            multi.additional_selections,
            vec![
                TextSelection::caret(1).with_affinity(TextAffinity::Upstream),
                TextSelection::caret(6),
            ]
        );
    }

    fn state(
        value: &str,
        selection: TextSelection,
        additional_selections: Vec<TextSelection>,
    ) -> TextInputState {
        TextInputState {
            value: value.into(),
            selection,
            additional_selections,
        }
    }

    #[test]
    fn selections_reports_the_sorted_set_and_borrows_a_single_cursor() {
        let single = state("abcd", TextSelection::caret(2), Vec::new());
        assert!(matches!(single.selections(), std::borrow::Cow::Borrowed(_)));
        assert_eq!(single.selections().len(), 1);

        // 附加光标按 offset 排序；主光标保持自身身份（不必排在最前）。
        let multi = state(
            "abcd",
            TextSelection::new(3, 4),
            vec![TextSelection::caret(0)],
        );
        assert_eq!(
            multi.selections().into_owned(),
            vec![TextSelection::caret(0), TextSelection::new(3, 4)]
        );
        assert_eq!(multi.selection, TextSelection::new(3, 4));
    }

    #[test]
    fn normalize_fuses_touching_spans_into_the_primary() {
        let mut multi = state(
            "abcdef",
            TextSelection::new(2, 3),
            vec![
                TextSelection::new(3, 5),
                TextSelection::caret(5),
                TextSelection::caret(0),
            ],
        );
        multi.normalize_selections();
        // 主光标吸收与其相接的 span（身份不转移），其余保持附加集合。
        // caret(5) 与 [2,5) 相接但为空跨度，不延长并集。
        assert_eq!(multi.selection, TextSelection::new(2, 5));
        assert_eq!(multi.additional_selections, vec![TextSelection::caret(0)]);
    }

    #[test]
    fn normalize_clamps_invalid_offsets_onto_boundaries() {
        let value = "ab\u{1F600}cd";
        let mut multi = state(
            value,
            TextSelection::caret(1),
            vec![TextSelection::caret(3)],
        );
        multi.normalize_selections();
        // 偏移 3 落在 emoji 中间，收敛到最近的字符边界 2。
        assert_eq!(multi.additional_selections, vec![TextSelection::caret(2)]);
    }

    #[test]
    fn replace_selection_splices_every_cursor_in_one_pass() {
        let mut multi = state(
            "ab_cd",
            TextSelection::caret(2),
            vec![TextSelection::caret(5)],
        );
        assert!(multi.replace_selection("X"));
        assert_eq!(multi.value, "abX_cdX");
        assert_eq!(multi.selection, TextSelection::caret(3));
        assert_eq!(multi.additional_selections, vec![TextSelection::caret(7)]);

        // 相邻光标会先合并，只插入一次。
        let mut touching = state(
            "abc",
            TextSelection::caret(1),
            vec![TextSelection::caret(1)],
        );
        assert!(touching.replace_selection("X"));
        assert_eq!(touching.value, "aXbc");
        assert!(touching.additional_selections.is_empty());
    }

    #[test]
    fn replace_primary_selection_scopes_ime_commits_and_remaps_others() {
        let mut multi = state(
            "ab_cd",
            TextSelection::caret(2),
            vec![TextSelection::caret(5)],
        );
        assert!(multi.replace_primary_selection("X"));
        assert_eq!(multi.value, "abX_cd");
        assert_eq!(multi.selection, TextSelection::caret(3));
        // 附加光标随编辑平移，仍然有效。
        assert_eq!(multi.additional_selections, vec![TextSelection::caret(6)]);
    }

    #[test]
    fn add_selections_skips_duplicates_and_collapses_back() {
        let mut multi = state("abcdef", TextSelection::caret(0), Vec::new());
        assert!(multi.add_selections(&[
            TextSelection::caret(3),
            TextSelection::caret(3),
            TextSelection::caret(5),
        ]));
        assert_eq!(
            multi.additional_selections,
            vec![TextSelection::caret(3), TextSelection::caret(5)]
        );
        // 已有光标处不再添加。
        assert!(!multi.add_selections(&[TextSelection::caret(5)]));
        multi.collapse_selections();
        assert!(multi.additional_selections.is_empty());
        assert_eq!(multi.selection, TextSelection::caret(0));
    }

    #[test]
    fn wholesale_value_replacements_drop_additional_cursors() {
        let mut multi = state(
            "abcd",
            TextSelection::caret(1),
            vec![TextSelection::caret(3)],
        );
        multi.replace_value("xy");
        assert!(multi.additional_selections.is_empty());

        let mut multi = state(
            "abcd",
            TextSelection::caret(1),
            vec![TextSelection::caret(4)],
        );
        multi.synchronize_editor_value("abcdefg");
        assert!(multi.additional_selections.is_empty());
        // 最小变更区间的末端落在新值的插入点。
        assert_eq!(multi.selection, TextSelection::caret(7));
    }
}
