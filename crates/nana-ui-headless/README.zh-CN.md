# nana-ui-headless

[English](README.md) · 简体中文

NanaUI 的无宿主保留式 UI 文档、文本塑形桥接、程序驱动循环与窗口/任务服务 crate，不依赖 `wgpu`、`winit` 或 `nana-window`。

- 通过 `RuntimeDocument`、`RuntimeFrameUpdate`、`ProgramDriver`、`HeadlessRuntime`、`HeadlessProgram`、`HeadlessProgramContext` 与 `HostDocumentAccess` 驱动 `UiWorld` 完成布局、输入、焦点、动效与 `UiScene` 提取。
- 通过 `NanaTextShaper` 与 `text_engine` 接入 `nana-text`（仅测量与塑形，不引入 CPU 光栅化）。
- 提供面向宿主的服务与句柄模型：`TaskPool`、`RuntimeAnimationClock`、`WindowService`、`WindowHandle`、`WindowDescriptor`、`WindowRegistry` 与 `StartupHandle`。

## 特性

`default = []`

- `icu`：启用 `nana-ui-runtime` 的区域格式化支持。
- `bundled-fonts`：启用可复现的内嵌测试字体（`use_hermetic_fonts`）。
- `layout-verify`：暴露供测试使用的额外布局校验辅助接口。
- `benchmark`：暴露基准测试计时辅助接口。

## 测试

```bash
cargo test -p nana-ui-headless
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [Output 呈现边界](../../docs/reference/output.md)
- [应用 API 参考](../../docs/reference/application-api.md)
