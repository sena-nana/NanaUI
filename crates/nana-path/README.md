# nana-path

English · [简体中文](README.zh-CN.md)

Pure `std`-only filesystem path canonicalization, lexical normalization, and display-string formatting helpers.

- `canonicalize_path`: canonicalizes an existing path on disk and strips the Windows `\\?\` extended-length verbatim prefix when present (falling back to UNC `\\server\share` normalization).
- `normalize_path`: strips Windows `\\?\` extended-length/UNC verbatim prefixes when ordinary Win32 spelling has the same meaning, without accessing the filesystem or resolving `.`/`..` segments (long paths, special names, and non-Unicode paths are preserved).
- `display_path`: formats a path for display without verbatim Windows extended-length prefixes.

This crate has zero external dependencies so leaf crates and domain layers can reuse NanaUI's path utilities without pulling in UI or platform dependencies. Re-exported as `nana_ui_platform::path` and `nana_ui::path`.

## Tests

```bash
cargo test -p nana-path
```
