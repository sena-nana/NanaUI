# nana-path

[English](README.md) · 简体中文

纯 `std` 文件系统路径规范化、词法归一化与展示格式化辅助库。

- `canonicalize_path`：对磁盘上已存在的路径做规范化，并在 Windows 下剥离 `\\?\` 超长逐字前缀（`\\?\UNC\...` 还原为 `\\server\share`）。
- `normalize_path`：不访问磁盘且不解析 `.` / `..` 段，仅在普通 Win32 拼写等价时剥离 Windows `\\?\` 与 `\\?\UNC\` 逐字前缀（保留超长路径、特殊设备名与非 Unicode 路径）。
- `display_path`：将路径格式化为适合界面或日志展示的字符串，不带 Windows 逐字前缀。

本 crate 不引入任何外部依赖，供底层业务 crate 直接复用，同时继续通过 `nana_ui_platform::path` 与 `nana_ui::path` 对外重导出。

## 测试

```bash
cargo test -p nana-path
```
