//! IDE/LSP code-editor overlay models, protocol, and attachment state.
//!
//! Extracted from core `components`, `store`, and `mutation` contracts behind
//! [`TextEditorOverlay`] / [`EditorExtensionSlot`] and [`CodeEditorOverlayCmd`]
//! so plain `TextInput` remains free of IDE/LSP state unless attached.

use std::collections::BTreeMap;
use std::sync::Arc;

use nana_ui_core::sort::CompactSort as _;

use crate::components::{ComponentTextRegion, LayoutBox};
use crate::mutation::BatchCapabilities;
use crate::schedule::DirtyMask;
use crate::store::NodeStore;
use crate::world::{StableNodeId, UiWorld};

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

/// [`crate::TextInputGeometry`] 的 git gutter 几何：按种类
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
/// [`crate::TextInputGeometry`].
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

/// [`crate::TextInputGeometry`] 的折叠几何集合。空集合即
/// 默认值，零额外成本。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextFoldGeometry {
    pub gutters: Vec<TextFoldGutter>,
    pub markers: Vec<TextFoldMarker>,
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
    pub variables: BTreeMap<String, String>,
    pub source: Arc<str>,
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

/// [`crate::TextInputGeometry`] 的补全弹层几何。仅聚焦多行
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

/// [`crate::TextInputGeometry`] 的 hover 文档浮窗几何。宿主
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

/// [`crate::TextInputPresentation::bracket_color_spans`] 中未配对括号的深度哨兵：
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

/// [`crate::TextInputPresentation`] 的浮层度量集合。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextOverlayMetrics {
    /// 补全弹层行宽度量；候选会话不存在时为 `None`。
    pub completion: Option<TextCompletionPopupMetrics>,
    /// hover 锚点（文本空间 `(x, y)`，`offset` 所在行的字形位置）。
    pub hover_anchor: Option<(f32, f32)>,
}

/// 代码折叠视图状态（仅喂过折叠区间的编辑器节点持有条目）。
#[derive(Clone, Debug, Default)]
pub(crate) struct TextFoldViewState {
    /// 宿主上一次喂入的折叠区间（用于重喂时的漂移匹配）。
    pub offered: Arc<[TextCodeFold]>,
    /// 当前折叠态的区间（`offered` 的子集，按 `start` 排序）。
    pub collapsed: Vec<TextCodeFold>,
}

/// 补全弹层会话状态（仅候选会话活跃的编辑器节点持有条目）。
#[derive(Clone, Debug)]
pub(crate) struct TextCompletionViewState {
    pub items: Arc<[TextCompletion]>,
    pub selected: usize,
    /// 第一条可见候选的绝对下标。
    pub scroll: usize,
    /// Esc 关闭标记：会话数据保留（宿主重喂相同列表不复活弹层），
    /// 换新列表或宿主撤空重喂后清除。
    pub dismissed: bool,
}

/// hover 文档浮窗状态（仅宿主喂入 hover 的编辑器节点持有条目）。
#[derive(Clone, Debug)]
pub(crate) struct TextHoverViewState {
    pub doc: TextHover,
    /// 正文滚过的逻辑行数。
    pub scroll: usize,
    /// 由诊断 span 指针命中写入。离开 span 时框架撤掉；宿主喂入的
    /// 符号 hover 把此位置为 false。
    pub diagnostic: bool,
}

/// Typed extension trait for optional IDE/LSP overlay state attached to a `TextInput` node.
pub trait TextEditorOverlay: std::any::Any + Send + Sync {
    fn is_empty(&self) -> bool;
    fn has_active_popup(&self) -> bool;
    fn has_diagnostic_hover(&self) -> bool;
}

/// Typed attachment slot stored on [`NodeStore`] only for editors carrying IDE/LSP overlays.
#[derive(Clone, Debug, Default)]
pub struct EditorExtensionSlot<T: TextEditorOverlay = CodeEditorOverlayState> {
    pub state: T,
}

/// Retained IDE/LSP overlay state for a code-editor node, stored out-of-line in
/// [`NodeStore::attachments`] via [`EditorExtensionSlot`].
#[derive(Clone, Debug, Default)]
pub struct CodeEditorOverlayState {
    pub(crate) fold_view: Option<TextFoldViewState>,
    pub(crate) inlays: Option<Arc<[TextInlay]>>,
    pub(crate) snippet: Option<TextSnippetSession>,
    pub(crate) completion: Option<TextCompletionViewState>,
    pub(crate) hover: Option<TextHoverViewState>,
    pub(crate) signature: Option<TextSignatureHelp>,
}

impl TextEditorOverlay for CodeEditorOverlayState {
    fn is_empty(&self) -> bool {
        self.fold_view.is_none()
            && self.inlays.is_none()
            && self.snippet.is_none()
            && self.completion.is_none()
            && self.hover.is_none()
            && self.signature.is_none()
    }

    fn has_active_popup(&self) -> bool {
        self.completion.as_ref().is_some_and(|c| !c.dismissed)
            || self.hover.is_some()
            || self.signature.is_some()
    }

    fn has_diagnostic_hover(&self) -> bool {
        self.hover.as_ref().is_some_and(|h| h.diagnostic)
    }
}

/// Typed IDE/LSP overlay mutation command carried inside [`crate::UiMutation::UpdateTextEditorOverlay`].
#[derive(Debug, Clone, PartialEq)]
pub enum CodeEditorOverlayCmd {
    /// Replace the collapsed code-fold set of one editor (view state; committed value untouched).
    SetFoldCollapsed { folds: Arc<[TextCodeFold]> },
    /// Feed or clear (`[]`) inline inlay hints.
    SetInlays { inlays: Arc<[TextInlay]> },
    /// Start, replace, or end (`None`) the snippet session of one editor.
    SetSnippet {
        session: Option<Box<TextSnippetSession>>,
    },
    /// Feed completion candidates; empty list closes popup.
    SetCompletions { items: Arc<[TextCompletion]> },
    /// Update completion popup keyboard selection and scroll offset.
    SetCompletionView { selected: usize, scroll: usize },
    /// Dismiss the completion popup on Escape without discarding the item list.
    SetCompletionDismissed,
    /// Reopen a dismissed completion popup.
    SetCompletionReopened,
    /// Feed or clear (`None`) symbol hover documentation popup.
    SetHover { hover: Option<Box<TextHover>> },
    /// Feed or clear (`None`) diagnostic hover documentation popup.
    SetDiagnosticHover { hover: Option<Box<TextHover>> },
    /// Scroll the hover popup body by logical lines.
    SetHoverScroll { scroll: usize },
    /// Feed or clear (`None`) signature help popup.
    SetSignature {
        help: Option<Box<TextSignatureHelp>>,
    },
}

impl NodeStore {
    fn editor_overlay(&self, id: StableNodeId) -> Option<&CodeEditorOverlayState> {
        self.attachment::<EditorExtensionSlot>(id)
            .map(|slot| &slot.state)
    }

    fn set_editor_overlay_field(
        &mut self,
        id: StableNodeId,
        update: impl FnOnce(&mut CodeEditorOverlayState),
    ) {
        if let Some(slot) = self.attachment_mut::<EditorExtensionSlot>(id) {
            update(&mut slot.state);
            if slot.state.is_empty() {
                self.set_attachment::<EditorExtensionSlot>(id, None);
            }
            return;
        }
        let mut slot = EditorExtensionSlot::<CodeEditorOverlayState>::default();
        update(&mut slot.state);
        if !slot.state.is_empty() {
            self.set_attachment(id, Some(slot));
        }
    }

    pub(crate) fn text_fold_view(&self, id: StableNodeId) -> Option<&TextFoldViewState> {
        self.editor_overlay(id)?.fold_view.as_ref()
    }

    pub(crate) fn set_text_fold_view(
        &mut self,
        id: StableNodeId,
        value: Option<TextFoldViewState>,
    ) {
        self.set_editor_overlay_field(id, |overlay| overlay.fold_view = value);
    }

    pub fn text_inlays(&self, id: StableNodeId) -> Option<&Arc<[TextInlay]>> {
        self.editor_overlay(id)?.inlays.as_ref()
    }

    pub fn set_text_inlays(&mut self, id: StableNodeId, value: Option<Arc<[TextInlay]>>) {
        self.set_editor_overlay_field(id, |overlay| overlay.inlays = value);
    }

    pub fn text_snippet_session(&self, id: StableNodeId) -> Option<&TextSnippetSession> {
        self.editor_overlay(id)?.snippet.as_ref()
    }

    pub fn set_text_snippet_session(
        &mut self,
        id: StableNodeId,
        value: Option<TextSnippetSession>,
    ) {
        self.set_editor_overlay_field(id, |overlay| overlay.snippet = value);
    }

    pub(crate) fn text_completion_view(
        &self,
        id: StableNodeId,
    ) -> Option<&TextCompletionViewState> {
        self.editor_overlay(id)?.completion.as_ref()
    }

    pub(crate) fn text_completion_view_mut(
        &mut self,
        id: StableNodeId,
    ) -> Option<&mut TextCompletionViewState> {
        self.attachment_mut::<EditorExtensionSlot>(id)
            .and_then(|slot| slot.state.completion.as_mut())
    }

    pub(crate) fn set_text_completion_view(
        &mut self,
        id: StableNodeId,
        value: Option<TextCompletionViewState>,
    ) {
        self.set_editor_overlay_field(id, |overlay| overlay.completion = value);
    }

    pub(crate) fn text_hover_view(&self, id: StableNodeId) -> Option<&TextHoverViewState> {
        self.editor_overlay(id)?.hover.as_ref()
    }

    pub(crate) fn text_hover_view_mut(
        &mut self,
        id: StableNodeId,
    ) -> Option<&mut TextHoverViewState> {
        self.attachment_mut::<EditorExtensionSlot>(id)
            .and_then(|slot| slot.state.hover.as_mut())
    }

    pub(crate) fn set_text_hover_view(
        &mut self,
        id: StableNodeId,
        value: Option<TextHoverViewState>,
    ) {
        self.set_editor_overlay_field(id, |overlay| overlay.hover = value);
    }

    pub fn text_signature(&self, id: StableNodeId) -> Option<&TextSignatureHelp> {
        self.editor_overlay(id)?.signature.as_ref()
    }

    pub fn set_text_signature(&mut self, id: StableNodeId, value: Option<TextSignatureHelp>) {
        self.set_editor_overlay_field(id, |overlay| overlay.signature = value);
    }

    pub(crate) fn text_overlay_nodes(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.attachments_of::<EditorExtensionSlot>()
            .filter_map(|(id, slot)| slot.state.has_active_popup().then_some(id))
    }

    /// 持有 hover 浮窗状态的节点（稀疏表直接迭代，命中测试路由用）。
    pub fn text_hover_ids(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.attachments_of::<EditorExtensionSlot>()
            .filter_map(|(id, slot)| slot.state.hover.as_ref().map(|_| id))
    }

    pub(crate) fn diagnostic_hover_ids(&self) -> Vec<StableNodeId> {
        self.attachments_of::<EditorExtensionSlot>()
            .filter_map(|(id, slot)| slot.state.has_diagnostic_hover().then_some(id))
            .collect()
    }
}

impl crate::MutationQueue {
    pub fn set_text_input_fold_collapsed(&mut self, id: StableNodeId, folds: Arc<[TextCodeFold]>) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetFoldCollapsed { folds }),
            },
        );
    }

    /// 喂入或撤掉（空表）行内提示（见 [`TextInlay`]）。
    pub fn set_text_input_inlays(&mut self, id: StableNodeId, inlays: Arc<[TextInlay]>) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetInlays { inlays }),
            },
        );
    }

    pub fn set_text_input_snippet(
        &mut self,
        id: StableNodeId,
        session: Option<TextSnippetSession>,
    ) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetSnippet {
                    session: session.map(Box::new),
                }),
            },
        );
    }

    pub fn set_text_input_completions(&mut self, id: StableNodeId, items: Arc<[TextCompletion]>) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetCompletions { items }),
            },
        );
    }

    pub fn set_text_input_completion_view(
        &mut self,
        id: StableNodeId,
        selected: usize,
        scroll: usize,
    ) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetCompletionView { selected, scroll }),
            },
        );
    }

    pub fn set_text_input_completion_dismissed(&mut self, id: StableNodeId) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetCompletionDismissed),
            },
        );
    }

    pub fn set_text_input_completion_reopened(&mut self, id: StableNodeId) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetCompletionReopened),
            },
        );
    }

    pub fn set_text_input_hover(&mut self, id: StableNodeId, hover: Option<TextHover>) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetHover {
                    hover: hover.map(Box::new),
                }),
            },
        );
    }

    pub fn set_text_input_diagnostic_hover(&mut self, id: StableNodeId, hover: Option<TextHover>) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetDiagnosticHover {
                    hover: hover.map(Box::new),
                }),
            },
        );
    }

    pub fn set_text_input_hover_scroll(&mut self, id: StableNodeId, scroll: usize) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetHoverScroll { scroll }),
            },
        );
    }

    /// 喂入或撤掉（`None`）签名帮助浮窗。
    pub fn set_text_input_signature(&mut self, id: StableNodeId, help: Option<TextSignatureHelp>) {
        self.record(
            BatchCapabilities::EDITOR,
            crate::UiMutation::UpdateTextEditorOverlay {
                id,
                cmd: Box::new(CodeEditorOverlayCmd::SetSignature {
                    help: help.map(Box::new),
                }),
            },
        );
    }
}

impl UiWorld {
    pub(crate) fn apply_code_editor_overlay(
        &mut self,
        id: StableNodeId,
        cmd: &CodeEditorOverlayCmd,
    ) {
        match cmd {
            CodeEditorOverlayCmd::SetFoldCollapsed { folds } => {
                // 规范化：仅保留仍在宿主喂入区间内、且确实可折叠的条目。
                let offered = self
                    .text_input_visual_ref(id)
                    .map(|v| Arc::clone(&v.folds))
                    .unwrap_or_else(|| Arc::from([]));
                let mut collapsed: Vec<TextCodeFold> = folds
                    .iter()
                    .copied()
                    .filter(|fold| offered.contains(fold))
                    .collect();
                collapsed.compact_sort_by_key(|fold| (fold.start, fold.end));
                collapsed.dedup();
                let changed = self
                    .nodes()
                    .text_fold_view(id)
                    .map(|entry| entry.collapsed.as_slice() != collapsed.as_slice())
                    .unwrap_or(!collapsed.is_empty());
                if collapsed.is_empty() && offered.is_empty() {
                    self.nodes_mut().set_text_fold_view(id, None);
                } else {
                    self.nodes_mut()
                        .set_text_fold_view(id, Some(TextFoldViewState { offered, collapsed }));
                }
                if changed {
                    self.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetInlays { inlays } => {
                let value = self
                    .nodes()
                    .text_input(id)
                    .map(|state| state.value_shared())
                    .unwrap_or_default();
                let normalized = crate::world::normalize_text_inlays(&value, inlays);
                let changed = self
                    .nodes()
                    .text_inlays(id)
                    .map(|fed| fed.as_ref() != normalized.as_slice())
                    .unwrap_or(!normalized.is_empty());
                if changed {
                    if normalized.is_empty() {
                        self.nodes_mut().set_text_inlays(id, None);
                    } else {
                        self.nodes_mut()
                            .set_text_inlays(id, Some(normalized.into()));
                    }
                    self.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetSnippet { session } => {
                if self.nodes().text_snippet_session(id) != session.as_deref() {
                    let previous_choices = self
                        .nodes()
                        .text_snippet_session(id)
                        .and_then(|s| s.choice_items());
                    let next_choices = session.as_deref().and_then(|s| s.choice_items());
                    if let Some(items) = next_choices {
                        self.nodes_mut().set_text_completion_view(
                            id,
                            Some(TextCompletionViewState {
                                items,
                                selected: 0,
                                scroll: 0,
                                dismissed: false,
                            }),
                        );
                    } else if previous_choices.is_some() {
                        self.nodes_mut().set_text_completion_view(id, None);
                    }
                    self.nodes_mut()
                        .set_text_snippet_session(id, session.as_deref().cloned());
                    self.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletions { items } => {
                if items.is_empty() {
                    // 空列表关闭弹层：条目移除，零分配待机。
                    if self.nodes().text_completion_view(id).is_some() {
                        self.nodes_mut().set_text_completion_view(id, None);
                        self.mark(id, DirtyMask::RENDER);
                    }
                    return;
                }
                let next = match self.nodes().text_completion_view(id) {
                    Some(state) if state.items == *items => None,
                    Some(_) | None => Some(TextCompletionViewState {
                        items: Arc::clone(items),
                        selected: 0,
                        scroll: 0,
                        dismissed: false,
                    }),
                };
                if let Some(next) = next {
                    self.nodes_mut().set_text_completion_view(id, Some(next));
                    self.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletionView { selected, scroll } => {
                let changed = self
                    .nodes()
                    .text_completion_view(id)
                    .is_some_and(|state| state.selected != *selected || state.scroll != *scroll);
                if changed {
                    if let Some(state) = self.nodes_mut().text_completion_view_mut(id) {
                        state.selected = *selected;
                        state.scroll = *scroll;
                    }
                    self.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletionDismissed => {
                let changed = self
                    .nodes()
                    .text_completion_view(id)
                    .is_some_and(|state| !state.dismissed);
                if changed {
                    if let Some(state) = self.nodes_mut().text_completion_view_mut(id) {
                        state.dismissed = true;
                    }
                    self.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetCompletionReopened => {
                let changed = self
                    .nodes()
                    .text_completion_view(id)
                    .is_some_and(|state| state.dismissed);
                if changed {
                    if let Some(state) = self.nodes_mut().text_completion_view_mut(id) {
                        state.dismissed = false;
                        state.selected = 0;
                        state.scroll = 0;
                    }
                    self.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetHover { hover } => {
                let changed = match (hover.as_deref(), self.nodes().text_hover_view(id)) {
                    (None, None) => false,
                    (None, Some(_)) => true,
                    (Some(doc), Some(state)) => &state.doc != doc || state.scroll != 0,
                    (Some(_), None) => true,
                };
                if !changed {
                    return;
                }
                match hover.as_deref() {
                    Some(doc) => {
                        self.nodes_mut().set_text_hover_view(
                            id,
                            Some(TextHoverViewState {
                                doc: doc.clone(),
                                scroll: 0,
                                diagnostic: false,
                            }),
                        );
                    }
                    None => self.nodes_mut().set_text_hover_view(id, None),
                }
                self.mark(id, DirtyMask::RENDER);
            }
            CodeEditorOverlayCmd::SetDiagnosticHover { hover } => {
                let current = self.nodes().text_hover_view(id).cloned();
                let changed = match (hover.as_deref(), current.as_ref()) {
                    (None, Some(state)) => state.diagnostic,
                    (None, None) => false,
                    (Some(doc), Some(state)) => !state.diagnostic || &state.doc != doc,
                    (Some(_), None) => true,
                };
                if !changed {
                    return;
                }
                match hover.as_deref() {
                    Some(doc) => {
                        let scroll = current
                            .filter(|state| state.diagnostic && state.doc == *doc)
                            .map(|state| state.scroll)
                            .unwrap_or(0);
                        self.nodes_mut().set_text_hover_view(
                            id,
                            Some(TextHoverViewState {
                                doc: doc.clone(),
                                scroll,
                                diagnostic: true,
                            }),
                        );
                    }
                    None => {
                        if current.is_some_and(|state| state.diagnostic) {
                            self.nodes_mut().set_text_hover_view(id, None);
                        }
                    }
                }
                self.mark(id, DirtyMask::RENDER);
            }
            CodeEditorOverlayCmd::SetHoverScroll { scroll } => {
                let changed = self
                    .nodes()
                    .text_hover_view(id)
                    .is_some_and(|state| state.scroll != *scroll);
                if changed {
                    if let Some(state) = self.nodes_mut().text_hover_view_mut(id) {
                        state.scroll = *scroll;
                    }
                    self.mark(id, DirtyMask::RENDER);
                }
            }
            CodeEditorOverlayCmd::SetSignature { help } => {
                let changed = match (help.as_deref(), self.nodes().text_signature(id)) {
                    (None, None) => false,
                    (None, Some(_)) => true,
                    (Some(next), Some(fed)) => next != fed,
                    (Some(_), None) => true,
                };
                if changed {
                    self.nodes_mut()
                        .set_text_signature(id, help.as_deref().cloned());
                    self.mark(id, DirtyMask::RENDER);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppContext, DocumentId, MutationQueue, NodeKind};

    #[test]
    fn editor_extension_slot_attaches_updates_and_cleans_up_on_despawn() {
        let mut context = AppContext::new();
        let doc = DocumentId::new(924).unwrap();
        let mut queue = MutationQueue::new();
        let root = crate::StableNodeId::new(1).unwrap();
        let standalone = crate::StableNodeId::new(2).unwrap();
        let parent = crate::StableNodeId::new(3).unwrap();
        let nested = crate::StableNodeId::new(4).unwrap();
        queue.create(root, doc, NodeKind::Document);
        queue.create(standalone, doc, NodeKind::Text);
        queue.create(parent, doc, NodeKind::Element { tag: "div".into() });
        queue.create(nested, doc, NodeKind::Text);
        queue.insert(root, standalone, None);
        queue.insert(root, parent, None);
        queue.insert(parent, nested, None);

        let fold = TextCodeFold::new(0, 10);
        let inlay = TextInlay::new(0, "hint:");
        let completion = TextCompletion::new("println!", "macro").detail("println!()");
        let hover = TextHover::new(0, "example", "fn example()");

        queue.set_text_input_fold_collapsed(standalone, Arc::from([fold]));
        queue.set_text_input_inlays(standalone, Arc::from([inlay]));
        queue.set_text_input_completions(standalone, Arc::from([completion]));
        queue.set_text_input_hover(standalone, Some(hover.clone()));
        queue.set_text_input_hover(nested, Some(hover));
        context.commit_mutations(queue).unwrap();

        {
            let nodes = context.world().nodes();
            let slot = nodes
                .attachment::<EditorExtensionSlot<CodeEditorOverlayState>>(standalone)
                .expect("standalone should hold EditorExtensionSlot");
            assert!(slot.state.has_active_popup());
            assert!(!slot.state.is_empty());
            assert_eq!(slot.state.inlays.as_ref().map(|v| v.len()), Some(1));
            assert!(nodes.text_completion_view(standalone).is_some());
            assert!(nodes.text_hover_view(standalone).is_some());
            assert_eq!(nodes.attachments_of::<EditorExtensionSlot>().count(), 2);
        }

        // Clearing overlays on `standalone` prunes/updates the attachment cleanly.
        let mut clear = MutationQueue::new();
        clear.set_text_input_inlays(standalone, Arc::from([]));
        clear.set_text_input_completions(standalone, Arc::from([]));
        clear.set_text_input_hover(standalone, None);
        context.commit_mutations(clear).unwrap();

        {
            let nodes = context.world().nodes();
            assert!(nodes.text_hover_view(standalone).is_none());
            assert!(nodes.text_completion_view(standalone).is_none());
        }

        // Despawning the standalone node and the parent subtree cleans every attachment slot.
        let mut despawn = MutationQueue::new();
        despawn.despawn_subtree(standalone);
        despawn.despawn_subtree(parent);
        context.commit_mutations(despawn).unwrap();

        let nodes = context.world().nodes();
        assert!(
            nodes
                .attachment::<EditorExtensionSlot<CodeEditorOverlayState>>(standalone)
                .is_none()
        );
        assert!(
            nodes
                .attachment::<EditorExtensionSlot<CodeEditorOverlayState>>(nested)
                .is_none()
        );
        assert!(nodes.text_hover_view(nested).is_none());
        assert_eq!(nodes.attachments_of::<EditorExtensionSlot>().count(), 0);
    }
}
