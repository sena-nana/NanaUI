# nana-ui-shell

English · [简体中文](README.zh-CN.md)

Application shell, workspace, dock, window chrome, settings, and navigation-overlay components built on `nana-ui-runtime` and `nana-ui-widgets`.

- Provides `AppShell`, `DesktopShell`, `AppTitleBar`, `AppMenuBar`, `Workspace` (`WorkspaceModel`, `WorkspaceLayout`), `SplitPane` (`SplitPaneModel`), `PaneChrome`, `PaneSection`, `Panel`, `DockedCallout`, `DynamicForm`, `SettingsPage`, `SettingsRow`, `AppearanceSection` (`SettingsModel`, `AppearanceSettings`), `SidebarSection`, and `Spotlight`.
- Provides `AreaLayout` behind `area-layout` and `Dock` / `DockController` behind `dock`.
- Registers shell component descriptors via `SHELL_COMPONENTS` and `register_builtins`; a component's behavior and capabilities come with its first node.

## Features

`default = []`

- `area-layout`: enables `AreaLayout`.
- `dock`: enables `Dock`, `DockController`, and docking runtime helpers.
- `components`: enables `area-layout`, `dock`, and `nana-ui-widgets/components`.

## Tests

```bash
cargo test -p nana-ui-shell
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [Components](../../docs/en/reference/components.md)
- [Workspace & Shell](../nana-ui/README.md)
