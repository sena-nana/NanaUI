# DynamicForm

`DynamicForm` 用稳定的字段描述（`DynamicFormField`）组装设置页、扩展配置和请求表单。每个字段的 `id` 是应用拥有的稳定键（非空且不含 `/`）：同一个键更新时保留底层控件、输入焦点和编辑撤销历史；增删邻近字段不会重建未变字段。

控件表里没有 `<DynamicForm>` 模板标签，两种写法都用 `widget(DynamicForm::new(...))` 挂载。要做专业工具检查器那种密集的两列属性面板（可拖拽公共标签列宽、支持混合值），请用 [PropertyGrid](https://github.com/sena-nana/NanaUI/blob/main/docs/components/property-grid.md)。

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
| `DynamicFormField::section(id, label)` | `SettingsCard` 分组卡片（后续字段归入该组，直到下一个 `section`） | — |
| `DynamicFormField::toggle(id, label, checked)` | `Switch` | `.disabled(bool)` |
| `DynamicFormField::choice(id, label, selected, options)` | `SettingsRow` + 单选 `Dropdown` | `.disabled(bool)`、`.hint(text)`；选项用 `DynamicFormOption::new(value, label).disabled(bool)` |
| `DynamicFormField::field(id, label, value)` | `SettingsRow` + `TextInput`（或 `.multiline(true)` 时为 `TextArea`） | `.multiline(bool)`、`.secure(bool)`、`.disabled(bool)`、`.hint(text)`、`.binding_identity(id)`、`.commit_on_submit(bool)` |
| `DynamicFormField::number(id, label, value)` | `SettingsRow` + `ScrubField`（拖动或键入） | `.range(min, max)`、`.step(f64)`、`.precision(u8)`、`.unit(text)`、`.continuous(bool)`、`.disabled(bool)`、`.hint(text)` |
| `DynamicFormField::color(id, label, rgba)` | `SettingsRow` + `ColorField` | `.disabled(bool)`、`.hint(text)` |
| `DynamicFormField::readout(id, label, value)` | `SettingsRow` + 只读 `Text`，读屏读作「标签：值」 | `.hint(text)` |
| `DynamicFormField::text(id, value)` | 静态 `Text` | — |
| `DynamicFormField::error(id, value)` | 危险态 `ValidationMessage` | — |
| `DynamicFormField::action(id, label)` | `Button`（默认 `Subtle`，`.danger(true)` 时为 `Danger`） | `.enabled(bool)`、`.danger(bool)` |

**编辑身份（`binding_identity`）**：当同一个字段 `id` 切换到另一个业务对象（例如列表选中了另一条记录）时，给 `.binding_identity(...)` 传入新对象的唯一标识，表单会自动清空该输入框的撤销/重做历史，同时保留节点与焦点。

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

## 属性

| 属性 / 方法 | 类型 | 说明 |
| --- | --- | --- |
| `DynamicForm::new(fields)` | `impl IntoIterator<Item = DynamicFormField>` | 用字段描述列表创建表单 |
| `.fields(fields)` | `impl IntoIterator<Item = DynamicFormField>` | 替换字段描述列表 |
| `.label(text)` | `impl Into<Arc<str>>` | 表单的无障碍名称（角色为 `Form`） |
| `.style(style)` | `NodeStyle` | 根节点样式 |
| `field_nodes()` | `&[(Arc<str>, StableNodeId)]` | 组装后按描述顺序返回每个字段（及分组卡片）的根节点 ID |
| `control_node(field)` | `Option<StableNodeId>` | 这个字段的控件节点，比如用来把焦点移过去。分组、说明文字和错误文字没有控件 |

## 事件

`DynamicFormEvent` 只汇报字段键（`field: Arc<str>`）与新值，不替应用修改业务状态：

| 事件变体 | 载荷 | 说明 |
| --- | --- | --- |
| `DynamicFormEvent::Activate` | `{ field }` | 点击了 `Action` 按钮 |
| `DynamicFormEvent::Toggle` | `{ field, checked }` | 切换了 `Toggle` 开关 |
| `DynamicFormEvent::Select` | `{ field, value }` | 在 `Choice` 下拉框中选中了一项 |
| `DynamicFormEvent::Input` | `{ field, value }` | 在单行或多行 `Field` 中输入了文本。`commit_on_submit` 的字段不发 |
| `DynamicFormEvent::Submit` | `{ field, value }` | `commit_on_submit` 的 `Field` 提交了文本：按了回车，或带着没提交的内容失去焦点 |
| `DynamicFormEvent::Number` | `{ field, value, phase }` | `Number` 字段的值，`phase` 是 `Preview` 或 `Commit` |
| `DynamicFormEvent::Color` | `{ field, value, phase }` | `Color` 字段的 RGBA（`0..=1`），`phase` 同上 |

`DynamicFormField` 和 `DynamicFormEvent` 带浮点值，实现 `PartialEq`，不实现 `Eq`。

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 分组卡片、设置行与内部控件均按字段描述自动创建并按键保留 |

## 参见

[PropertyGrid](https://github.com/sena-nana/NanaUI/blob/main/docs/components/property-grid.md) · [ScrubField](https://github.com/sena-nana/NanaUI/blob/main/docs/components/scrub-field.md) · [ColorField](https://github.com/sena-nana/NanaUI/blob/main/docs/components/color-field.md) · [FormField](https://github.com/sena-nana/NanaUI/blob/main/docs/components/form-field.md) · [SettingsRow](https://github.com/sena-nana/NanaUI/blob/main/docs/components/settings-row.md) · [InteractionRequestCard](https://github.com/sena-nana/NanaUI/blob/main/docs/components/interaction-request-card.md) · [总览](https://github.com/sena-nana/NanaUI/blob/main/docs/components/index.md)
