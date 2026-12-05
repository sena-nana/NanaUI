# DynamicForm

`DynamicForm` 用稳定的字段描述（`DynamicFormField`）组装设置页、扩展配置和请求表单。每个字段的 `id` 是应用拥有的稳定键（非空且不含 `/`）：同一个键更新时保留底层控件、输入焦点和编辑撤销历史；增删邻近字段不会重建未变字段。

控件表里没有 `<DynamicForm>` 模板标签，两种写法都用 `widget(DynamicForm::new(...))` 挂载。表单有两种呈现方式：默认的设置页式，和专业工具属性面板那种密集的[检查器式](#呈现方式)。字段、`id` 和事件在两种方式下相同。如果每一行的控件要由应用自己提供，或者需要可拖拽的公共标签列宽和混合值，请用 [PropertyGrid](https://github.com/sena-nana/NanaUI/blob/main/docs/components/property-grid.md)。

## 基本用法

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormEvent, DynamicFormField, DynamicFormOption};

widget(DynamicForm::new([
    DynamicFormField::section("general", "常规"),
    DynamicFormField::field("name", "项目名称", "NanaApp")
        .binding_identity("project-name")
        .hint("显示在标题栏"),
    DynamicFormField::toggle("enabled", "启用同步", true),
    DynamicFormField::choice(
        "mode",
        "运行模式",
        "safe",
        [
            DynamicFormOption::new("safe", "安全"),
            DynamicFormOption::new("fast", "快速"),
        ],
    ),
    DynamicFormField::action("reset", "恢复默认").danger(true),
]))
.on(|event: &DynamicFormEvent| {
    // 按字段 id 更新应用状态与校验结果
})
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormEvent, DynamicFormField, DynamicFormOption};

widget(DynamicForm::new([
    DynamicFormField::section("general", "常规"),
    DynamicFormField::field("name", "项目名称", "NanaApp")
        .binding_identity("project-name")
        .hint("显示在标题栏"),
    DynamicFormField::toggle("enabled", "启用同步", true),
    DynamicFormField::choice(
        "mode",
        "运行模式",
        "safe",
        [
            DynamicFormOption::new("safe", "安全"),
            DynamicFormOption::new("fast", "快速"),
        ],
    ),
    DynamicFormField::action("reset", "恢复默认").danger(true),
]))
.on(|event: &DynamicFormEvent| {
    // 按字段 id 更新应用状态与校验结果
})
```

:::

手工通过 `create_component` 创建时，需调用 `cx.assemble_dynamic_form(form)?`；在声明式视图中由框架自动组装。

## 字段类型与编辑历史

`DynamicFormField` 提供十种行描述：

| 构造器 | 生成的控件 | 可选修饰方法 |
| --- | --- | --- |
| `DynamicFormField::section(id, label)` | `SettingsCard` 分组卡片（后续字段归入该组，直到下一个 `section`）；可折叠时是带标题带的 `SettingsCollapsibleCard` | `.collapsible(bool)`、`.expanded(bool)`、`.summary(text)`、`.description(text)`、`.description_open(bool)`，见[可折叠分组](#可折叠分组) |
| `DynamicFormField::toggle(id, label, checked)` | `Switch`；检查器式下是 `SettingsRow` + `Checkbox` | `.disabled(bool)` |
| `DynamicFormField::choice(id, label, selected, options)` | `SettingsRow` + 单选 `Dropdown`；检查器式下是 `Select` | `.disabled(bool)`、`.hint(text)`、`.stacked(bool)`；选项用 `DynamicFormOption::new(value, label).disabled(bool)` |
| `DynamicFormField::field(id, label, value)` | `SettingsRow` + `TextInput`（或 `.multiline(true)` 时为 `TextArea`） | `.multiline(bool)`、`.secure(bool)`、`.disabled(bool)`、`.hint(text)`、`.stacked(bool)`、`.binding_identity(id)`、`.commit_on_submit(bool)` |
| `DynamicFormField::number(id, label, value)` | `SettingsRow` + `ScrubField`（拖动或键入） | `.range(min, max)`、`.step(f64)`、`.precision(u8)`、`.unit(text)`、`.continuous(bool)`、`.disabled(bool)`、`.hint(text)`、`.stacked(bool)` |
| `DynamicFormField::color(id, label, rgba)` | `SettingsRow` + `ColorField` | `.disabled(bool)`、`.hint(text)`、`.stacked(bool)` |
| `DynamicFormField::readout(id, label, value)` | `SettingsRow` + 只读 `Text`，读屏读作「标签：值」 | `.hint(text)`、`.stacked(bool)` |
| `DynamicFormField::text(id, value)` | 静态 `Text` | — |
| `DynamicFormField::error(id, value)` | 危险态 `ValidationMessage` | — |
| `DynamicFormField::action(id, label)` | `Button`（默认 `Subtle`，`.danger(true)` 时为 `Danger`） | `.enabled(bool)`、`.danger(bool)` |

**编辑身份（`binding_identity`）**：当同一个字段 `id` 切换到另一个业务对象（例如列表选中了另一条记录）时，给 `.binding_identity(...)` 传入新对象的唯一标识，表单会自动清空该输入框的撤销/重做历史，同时保留节点与焦点。

**堆叠（`stacked`）**：`.stacked(true)` 让控件排在标签下面并占满整行，不随行宽变化。适合放不进一行的长文本或宽控件。

**数值字段**默认是没有上下界的整数。`.precision(n)` 设小数位数，值按这个位数取整；`.continuous(true)` 只按位数显示，不取整。`.step(x)` 是方向键的步长，也是拖动一个像素的变化量。

## 预览与提交

数值和颜色字段的事件带一个阶段（`DynamicFormPhase`）：

- `Preview`：拖动还在进行。应用可以用它实时预览，但这还不是用户的最终答案。
- `Commit`：拖动松手、方向键步进、键入后回车。一次修改只有一个 `Commit`。

文本字段默认每次按键发一个 `Input`。加上 `.commit_on_submit(true)` 后改成只在提交时发 `Submit`：按回车，或者带着没提交的内容离开输入框。这时按 Esc 会把内容还原成描述里的值，不发事件。

```rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormEvent, DynamicFormField, DynamicFormPhase};

widget(DynamicForm::new([
    DynamicFormField::field("title", "标题", "未命名").commit_on_submit(true),
    DynamicFormField::number("opacity", "不透明度", 0.8)
        .range(0.0, 1.0)
        .step(0.01)
        .precision(2),
    DynamicFormField::color("tint", "颜色", [0.2, 0.5, 1.0, 1.0]),
    DynamicFormField::readout("size", "大小", "1920 × 1080"),
]))
.on(|event: &DynamicFormEvent| match event {
    DynamicFormEvent::Number { field, value, phase } => {
        // Preview：只更新画面；Commit：写入状态并记一步撤销
    }
    DynamicFormEvent::Submit { field, value } => {
        // 用户确认了这段文本
    }
    _ => {}
})
```

**正在改的值归控件。** 用户正在拖动或键入的数值、选取面板开着的颜色、`commit_on_submit` 字段里还没提交的文本，不会被这期间传入的描述覆盖。应用因此不必回写每一个 `Preview`，也不必回写每次按键。

**改完以后以描述为准。** 发出 `Commit` 或 `Submit` 之后，表单会用描述里的值重新对齐控件。应用接受了修改，就把新值写进描述；没接受，控件回到原来的值。颜色字段的选取面板开着的时候例外：面板关闭后的下一次更新才对齐。

## 呈现方式

`.presentation(...)` 选择整个表单的呈现方式（`DynamicFormPresentation`）。切换它不改变字段 `id` 和事件，应用的事件处理不用跟着改。

| | `Settings`（默认） | `Inspector` |
| --- | --- | --- |
| 行 | 标签在左，提示在标签下面，控件靠右；行宽不到 900 px 时控件排到标签下面 | 标签占固定一列，控件从列边缘一直到行尾；行高是一个小号控件的高度，行距更紧 |
| 标签列 | 无 | 整个表单共用，`.label_column(px)` 设置宽度，默认 96 |
| 控件尺寸 | 各控件的默认尺寸 | 小号（`ControlSize::Small`） |
| 开关字段 | `Switch`，自带标签 | `Checkbox`，由行的标签命名 |
| 单选字段 | `Dropdown` | `Select` |
| 提示（`hint`） | 显示在标签下面 | 收在标签后面的帮助按钮里，行高不变 |

```rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormField, DynamicFormPresentation};

widget(
    DynamicForm::new([
        DynamicFormField::section("transform", "变换").collapsible(true),
        DynamicFormField::number("x", "X", 12.5).precision(1).unit("px"),
        DynamicFormField::number("y", "Y", -40.0).precision(1).unit("px"),
        DynamicFormField::toggle("visible", "可见", true),
        DynamicFormField::field("name", "名称", "圆角矩形").stacked(true),
    ])
    .presentation(DynamicFormPresentation::Inspector)
    .label_column(112.0),
)
```

检查器式的行和 [PropertyGrid](https://github.com/sena-nana/NanaUI/blob/main/docs/components/property-grid.md) 的行最小高度相同（一个小号控件），标签列默认一样宽。两者的分工：`DynamicForm` 按字段描述自己创建控件并转发事件；`PropertyGrid` 只管行和标签，控件由应用作为子节点提供，另外支持拖拽标签列宽和混合值。

## 可折叠分组

`.collapsible(true)` 让分组可以折叠：标题变成一条可以按的标题带，按下去收起或展开分组里的行。折叠起来的分组里的字段不参与 Tab 焦点遍历，控件和没提交的输入都保留。

展开状态有两种管法：

- **表单自己记**：只写 `.collapsible(true)`。分组一开始是展开的，用户折叠后一直保持，描述更新不影响它。
- **应用说了算**：写 `.expanded(bool)`。用户按标题带时表单只发 `SectionToggled`，分组保持描述里的状态，直到应用把新值写回描述。需要把折叠状态存进偏好设置时用这种。

可折叠分组还可以带两段文字：

- `.summary(text)`：分组折叠时显示在标题带里的摘要，比如「3 项」。展开时不显示。
- `.description(text)`：分组的说明。标题带里会多一个帮助按钮，按它在分组的行上方显示或收起这段文字，默认收起。显示状态同样可以交给应用：写 `.description_open(bool)`，按钮只发 `DescriptionToggled`。

摘要和说明都在标题带里，所以只对可折叠分组有效。

```rust
use nana_ui::runtime::{DynamicFormEvent, DynamicFormField};

// 折叠状态存在应用里
DynamicFormField::section("export", "导出")
    .expanded(prefs.export_expanded)
    .summary("PNG，2×")
    .description("导出选中图层时使用的格式和倍率。");

// 事件处理里
// DynamicFormEvent::SectionToggled { section, expanded } => prefs.set_expanded(section, *expanded),
```

## 属性

| 属性 / 方法 | 类型 | 说明 |
| --- | --- | --- |
| `DynamicForm::new(fields)` | `impl IntoIterator<Item = DynamicFormField>` | 用字段描述列表创建表单 |
| `.fields(fields)` | `impl IntoIterator<Item = DynamicFormField>` | 替换字段描述列表 |
| `.label(text)` | `impl Into<Arc<str>>` | 表单的无障碍名称（角色为 `Form`） |
| `.presentation(presentation)` | `DynamicFormPresentation` | 呈现方式：`Settings`（默认）或 `Inspector` |
| `.label_column(width)` | `f32` | 检查器式的标签列宽（逻辑像素），默认 96。不是正数的值会被忽略 |
| `.style(style)` | `NodeStyle` | 根节点样式 |
| `field_nodes()` | `&[(Arc<str>, StableNodeId)]` | 组装后按描述顺序返回每个字段（及分组卡片）的根节点 ID |
| `control_node(field)` | `Option<StableNodeId>` | 这个字段的控件节点，比如用来把焦点移过去。控件种类随呈现方式变（开关字段是 `Switch` 或 `Checkbox`，单选字段是 `Dropdown` 或 `Select`）。分组、说明文字和错误文字没有控件 |

## 事件

`DynamicFormEvent` 只汇报字段键（`field: Arc<str>`）与新值，不替应用修改业务状态：

| 事件变体 | 载荷 | 说明 |
| --- | --- | --- |
| `DynamicFormEvent::Activate` | `{ field }` | 点击了 `Action` 按钮 |
| `DynamicFormEvent::Toggle` | `{ field, checked }` | 切换了 `Toggle` 字段（开关或复选框） |
| `DynamicFormEvent::Select` | `{ field, value }` | 在 `Choice` 字段中选中了一项 |
| `DynamicFormEvent::Input` | `{ field, value }` | 在单行或多行 `Field` 中输入了文本。`commit_on_submit` 的字段不发 |
| `DynamicFormEvent::Submit` | `{ field, value }` | `commit_on_submit` 的 `Field` 提交了文本：按了回车，或带着没提交的内容失去焦点 |
| `DynamicFormEvent::Number` | `{ field, value, phase }` | `Number` 字段的值，`phase` 是 `Preview` 或 `Commit` |
| `DynamicFormEvent::Color` | `{ field, value, phase }` | `Color` 字段的 RGBA（`0..=1`），`phase` 同上 |
| `DynamicFormEvent::SectionToggled` | `{ section, expanded }` | 用户按了可折叠分组的标题带。`expanded` 是按下后应有的状态 |
| `DynamicFormEvent::DescriptionToggled` | `{ section, open }` | 用户按了分组的帮助按钮。`open` 是按下后说明应有的状态 |

`DynamicFormField` 和 `DynamicFormEvent` 带浮点值，实现 `PartialEq`，不实现 `Eq`。

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 分组卡片、设置行与内部控件均按字段描述自动创建并按键保留 |

## 参见

[PropertyGrid](https://github.com/sena-nana/NanaUI/blob/main/docs/components/property-grid.md) · [ScrubField](https://github.com/sena-nana/NanaUI/blob/main/docs/components/scrub-field.md) · [ColorField](https://github.com/sena-nana/NanaUI/blob/main/docs/components/color-field.md) · [FormField](https://github.com/sena-nana/NanaUI/blob/main/docs/components/form-field.md) · [SettingsRow](https://github.com/sena-nana/NanaUI/blob/main/docs/components/settings-row.md) · [InteractionRequestCard](https://github.com/sena-nana/NanaUI/blob/main/docs/components/interaction-request-card.md) · [总览](https://github.com/sena-nana/NanaUI/blob/main/docs/components/index.md)
