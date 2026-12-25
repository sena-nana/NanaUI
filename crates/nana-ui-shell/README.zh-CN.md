# nana-ui-shell

[English](README.md) · 简体中文

基于 `nana-ui-runtime` 与 `nana-ui-widgets` 构建的应用壳层、工作区、停靠栏、窗口标题栏、设置页与全局检索组件 crate。

- 提供 `AppShell`、`DesktopShell`、`AppTitleBar`、`AppMenuBar`、`Workspace`（`WorkspaceModel`、`WorkspaceLayout`）、`SplitPane`（`SplitPaneModel`）、`PaneChrome`、`PaneSection`、`Panel`、`DockedCallout`、`DynamicForm`、`SettingsPage`、`SettingsRow`、`AppearanceSection`（`SettingsModel`、`AppearanceSettings`）、`SidebarSection` 与 `Spotlight`。
- 按 feature 提供 `AreaLayout`（`area-layout`）与 `Dock` / `DockController`（`dock`）。
- 通过 `SHELL_COMPONENTS` 与 `register_builtins` 注册壳层组件描述符；组件的行为与能力随它的第一个节点安装。

## 特性

`default = []`

- `area-layout`：启用 `AreaLayout`。
- `dock`：启用 `Dock`、`DockController` 及停靠运行时辅助接口。
- `components`：启用 `area-layout`、`dock` 并开启 `nana-ui-widgets/components`。

## 测试

```bash
cargo test -p nana-ui-shell
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [组件契约](../../docs/reference/components.md)
- [nana-ui 伞形入口](../nana-ui/README.zh-CN.md)
