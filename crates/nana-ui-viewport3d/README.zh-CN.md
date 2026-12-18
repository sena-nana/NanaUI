# nana-ui-viewport3d

[English](README.md) · 简体中文

NanaUI 的可选轻量 3D 预览视口。

`nana-ui-viewport3d` 复用 NanaUI 共享的 `GpuContext`，通过 `OrbitCamera` 将 `Scene3d` 渲染到 4x MSAA + `Depth32Float` 的离屏目标（预乘线性 scRGB），并发布到 `TextureSlot`，让 `GpuTextureView` 节点可以和普通界面控件一起参与布局、裁剪与绘制顺序。

- 内置几何体（`cube`、`sphere`、`cylinder`、`plane`、`ground_grid`）、`Material3d` 材质与 `LightRig` 光照
- `gltf`（`load_glb_bytes` / `load_glb_file`），默认开启
- 射线拾取（`OrbitCamera`、`Ray`、`Hit3d`）

本 crate 的默认 feature 集合是 `["gltf"]`。`hosted` 会为自带的 `model-viewer` 示例启用 NanaUI 桌面宿主、内置字体和 `view-macro`；只需要几何与渲染核心时关闭默认特性。

## 测试

```bash
cargo test -p nana-ui-viewport3d
cargo test -p nana-ui-viewport3d --no-default-features
cargo run -p nana-ui-viewport3d --example model-viewer --features hosted
```
