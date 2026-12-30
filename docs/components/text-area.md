# TextArea

`text_area()` 创建多行输入。模板里的标签是 `<TextArea>`。它没有构造参数，初始文本走 `value`。

## 工作逻辑

控件把输入翻译成稳定的值或动作事件；是否接受、保存和回写绑定值由应用决定。

```mermaid
flowchart LR
  App["应用状态"] -->|"value / model / enabled"| Widget["TextArea"]
  Input["指针 / 键盘 / IME"] -->|"命中后输入"| Widget
  Widget -->|"类型化事件"| Handler["应用处理器"]
  Handler -->|"写回状态"| App
  Widget -->|"节点与绘制"| Frame["UiWorld → 布局 / 命中 / UiScene"]
```

## 基本用法

字段是 `value: String`、`label: Option<Arc<str>>`、`placeholder: Arc<str>`、`disabled: bool`、`read_only: bool`。`model` 绑定 `value`，把 `event.value` 转成 `String` 写回。

:::api

```rust view
use nana_ui::runtime::view;

view! {
    <TextArea label="备注" placeholder="可选" v-model={notes} />
}
```

```rust rust
use nana_ui::runtime::view::text_area;

text_area().label("备注").placeholder("可选").model(notes)
```

:::

`v-model={notes}` 展开成 `.model(notes)`。`notes` 是 `Signal<String>`。`value` 按文本状态写：写回去的字符串和当前一样时，不替换文本，光标和选区留在原地。

## 输入

`.on_input(|event: &TextChanged| …)` 自己听输入。模板里是 `on:TextChanged={|event: &TextChanged| …}`。事件里还有选区。

`@input={save}` 在 `save` 是函数时原样传入，参数必须是 `&TextChanged`。其它表达式展开成 `move |_| { … }`，事件被忽略。

和 `TextInput` 不同，多行没有 `on_submit`。回车是换行，不是提交。

## 只读

`read_only` 保留焦点、光标、选区、查找和复制，拒绝修改、替换、剪切和粘贴。运行时改成只读会结束还没提交的输入法组合，并拒绝这次之前开始的文本拖放。程序仍可以写入新的权威文本。`disabled` 不参与这些交互。显示只读文档用 `read_only`，不要用禁用样式代替。

## 行号和撤销

行号、诊断、minimap、git gutter 在组件 `TextArea` 上：`line_numbers`、`diagnostics`、`minimap`、`git_gutter`。它们不在 `<TextArea>` 的字段表里。buffer revision、LSP 和 git 状态仍由应用喂。

可选 feature `syntax-highlighting` 在同一块上启用名为 `"highlight"` 的 presenter，方法是 `highlight(language)`，不另造一套编辑器。

编辑器的文本走 `commit_editor_edit`。键入、删除、粘贴都从那里进撤销。不要自己写 `state.value`，那样不会进撤销。文档 revision、冲突和持久化仍归应用。

## 查找和替换

在组件 `TextArea` 上设 `find`，编辑器自己标出每一处匹配，把选中的那一处画成当前匹配，文本和选区变化后自动更新。它向自己发 `TextMatchesFound { count, current }`：匹配总数，以及选中的是第几处（从 0 起，选区不是匹配时为 `None`）。

```rust
use nana_ui::runtime::{CodeEditor, TextFind, TextFindScope, TextMatchesFound, TextSearchOptions};

// 绑定里
area.find = Some(TextFind { query: query.into(), options: TextSearchOptions::default() });

// 查找条的事件里：after 是挂载时存下的 cx.after_flush()，editor 是编辑器的节点 ID
after.run(move |cx| {
    let options = TextSearchOptions::default();
    let _ = CodeEditor::find_next(cx, editor, &query, options, TextFindScope::Document);
    let _ = CodeEditor::replace_match(cx, editor, &query, options, &replacement, false);
});
```

`CodeEditor::find_next`、`find_previous`、`replace_match`、`replace_all_matches` 作用于给定的编辑器，不要求它有焦点，替换照常进撤销，替换后光标在新文本后面，接着找下一处会越过它。选区不是匹配时从选区开头找起，所以边输入边查找会停在同一处。设了 `find` 的编辑器没有焦点时也会把选中的匹配滚进视野。搜索由应用自己做时（例如正则），改用 `match_spans` 喂标记。

## 代码编辑与嵌入

`.bare(true)` 去掉输入框自己的底色、边框、圆角、聚焦洗色和默认内边距，供直接嵌进自定义卡片。`.code_editor(true)` 打开括号配对、Enter 自动缩进、Tab / Shift+Tab 缩进与反缩进，以及 Ctrl/Cmd+/ 行注释切换；默认配置是 `CodeEditing::wgsl()`。需要别的语言时写 `.code_editing(Some(CodeEditing::new("//", "    ")))`，或用 `CodeEditing::for_extension("rs")` 按扩展名取预设；传 `None` 关闭。代码编辑行为只作用于提交后的纯文本，语法着色仍由 `"highlight"` presenter 负责，软折行保持原样。

## 拖拽调整高度

组件 `TextArea` 上的 `resize_vertical(true)` 在右下角放一个手柄（悬停显示 `NsResize` 光标），拖动只改高度，不发文本事件，并在声明式视图 `reconcile` 重投影时保留用户拖出的高度（关闭 `resize_vertical` 时清除）。设了 `min_height` / `max_height` 时手柄照常显示，拖拽高度夹在上下限之内，指针回到范围内边缘立刻跟随。`content-box` 盒模型需要一个显式像素高度（`height(px)`）作为起点。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `value` | `String` | 初始文本。`model` 绑定它，把 `event.value` 转成 `String` 写回。写回去的字符串和当前一样时，不替换文本，光标和选区留在原地 |
| `label` | `Option<Arc<str>>` | 字段 |
| `placeholder` | `Arc<str>` | 字段 |
| `disabled` | `bool` | 不参与只读那一套交互。显示只读文档不要用禁用样式代替 |
| `read_only` | `bool` | 保留焦点、光标、选区、查找和复制，拒绝修改、替换、剪切和粘贴 |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `on_input`，模板 `on:TextChanged` 或 `@input` | `&TextChanged` | 类型是 `TextChanged`。事件里还有选区。`save` 是函数时原样传入，参数必须是 `&TextChanged`。其它表达式展开成 `move |_| { … }`，事件被忽略。没有 `on_submit` |

## 插槽

没有插槽。

## 参见

[总览](/components/) · [控件](/reference/components)
