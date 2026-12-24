# nana-ui-accesskit

English · [简体中文](README.zh-CN.md)

Pure AccessKit tree projection for NanaUI's retained `UiWorld`, without `winit`, `nana-window`, or platform AccessKit adapter backends (`accesskit_windows`, `accesskit_macos`, `accesskit_unix`).

- Exposes `AccessibilityProjector`, `AccessTreeProjector`, `FOREST_ROOT_ID`, and re-exports `accesskit`.
- Supports desktop `HostedAccessibility` (`nana-ui-host-desktop`), headless/agent tooling (`nana-ui-devtools`), and mobile runtimes (`MobileRuntime` on Android) from one projection contract.

## Features

No optional Cargo features; `default = []`.

## Tests

```bash
cargo test -p nana-ui-accesskit
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [Android integration](../../docs/en/reference/android.md)
