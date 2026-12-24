# nana-ui-accesskit

[English](README.md) · 简体中文

面向 NanaUI 保留树 `UiWorld` 的纯 AccessKit 树投影 crate，不依赖 `winit`、`nana-window` 或各平台 AccessKit 后端适配器（`accesskit_windows`、`accesskit_macos`、`accesskit_unix`）。

- 导出 `AccessibilityProjector`、`AccessTreeProjector`、`FOREST_ROOT_ID`，并重导出 `accesskit`。
- 统一服务于桌面端 `HostedAccessibility`（`nana-ui-host-desktop`）、无头测试/代理工具（`nana-ui-devtools`）与移动端运行时（Android `MobileRuntime`）。

## 特性

无额外 Cargo feature；`default = []`。

## 测试

```bash
cargo test -p nana-ui-accesskit
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [Android 集成](../../docs/reference/android.md)
