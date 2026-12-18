# nana-ui-viewport3d

English · [简体中文](README.zh-CN.md)

Optional lightweight 3D preview viewport for NanaUI.

`nana-ui-viewport3d` renders a `Scene3d` from an `OrbitCamera` into an offscreen 4x MSAA + `Depth32Float` target (premultiplied linear scRGB) on NanaUI's shared `GpuContext` and publishes frames to a `TextureSlot` so a `GpuTextureView` node can participate in layout, clipping, and document order alongside ordinary UI controls.

- Primitives (`cube`, `sphere`, `cylinder`, `plane`, `ground_grid`), PBR materials (`Material3d`), and `LightRig`
- `gltf` (`load_glb_bytes` / `load_glb_file`), enabled by default
- Ray-cast picking (`OrbitCamera`, `Ray`, `Hit3d`)

The crate's default feature set is `["gltf"]`. `hosted` enables NanaUI's desktop host, bundled fonts, and `view-macro` for the bundled `model-viewer` example; disable default features when only the geometry and rendering core is needed.

## Tests

```bash
cargo test -p nana-ui-viewport3d
cargo test -p nana-ui-viewport3d --no-default-features
cargo run -p nana-ui-viewport3d --example model-viewer --features hosted
```
