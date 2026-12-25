# 测试与门禁

NanaUI 对测试目标数量、调试符号体积、并发隔离与反卡死规则设有硬性约束，目的在于控制本地与 CI 的链接开销，并防止多测试线程并发争抢宿主 GPU、窗口系统或全局进程状态导致桌面卡死。

门禁检查脚本位于 [check-test-hygiene.py](https://github.com/sena-nana/NanaUI/blob/main/scripts/check-test-hygiene.py)，`cargo-nextest` 超时与串行分组配置位于 [nextest.toml](https://github.com/sena-nana/NanaUI/blob/main/.config/nextest.toml)。

## 构建配置与目标卫生

- **调试符号与依赖优化（`Cargo.toml`）**：
  - `[profile.dev]` 与 `[profile.test]` 统一设置 `debug = "line-tables-only"`，`[profile.dev.package."*"]` 设置 `debug = false`，在保留 panic 行号回溯的同时避免全量 DWARF 链接膨胀。
  - 加解密与压缩叶子包（`chacha20`、`poly1305`、`blake3`、`ruzstd`、`zstd-sys`）在 `profile.dev` 下保留 `opt-level = 3`，确保 `nana-packager` 与打包解包测试不会在未优化路径下严重退化。
- **收敛可测试目标**：
  - 除 `scripts/check-test-hygiene.py` 中 `ALLOWED_TEST_BINS` 与 `ALLOWED_TEST_EXAMPLES` 明确豁免的基准与探针目标外，所有 `[[bin]]` 与 `[[example]]` 都必须设置 `test = false`。
  - 纯示例、夹具与校验工具 crate（如 `examples/component-gallery`、`examples/reactive-sfc`、`examples/runtime-host-fixture`、`examples/realtime-fixture`、`tools/css-parity`、`third_party/wgpu-fork-tests`）在 `[lib]` 上设置 `doctest = false`。
- **集成测试数量上限与域分组**：
  - 每个包最多允许 **4** 个集成 `[[test]]` harness（`MAX_TESTS_PER_PACKAGE = 4`），整个 workspace 最多允许 **30** 个集成 `[[test]]` harness（`MAX_TESTS_WORKSPACE = 30`）。
  - 新增测试用例应并入既有域 harness（如 `nana-ui-runtime`、`nana-ui-widgets`、`nana-ui-shell` 的 `contracts`，`nana-ui` 的 `ui_contracts` / `scene_contracts` / `scene_perf` / `ui_gpu`，`nana-packager` 的 `packager`），不要按单个 issue 新建集成测试二进制。纯单元测试放在各 crate 的 `src/` `#[cfg(test)]` 内。
- **禁止按 issue 编号命名测试文件**：
  - 任何 `tests/` 目录以及 `crates/nana-ui-runtime/src/world/` 下禁止出现 `issue<数字>*.rs` 文件；运行时布局回归按主题组织在 `crates/nana-ui-runtime/src/world/tests/` 下。

## 反卡死、隔离与规模分级

`scripts/check-test-hygiene.py` 会静态扫描 `crates/`、`examples/`、`tools/`、`third_party/` 下的测试代码并强制执行以下规则：

1. **禁止无界 GPU 等待**：测试代码禁止调用 `wgpu::PollType::wait_indefinitely()`，也不得使用未指定 `timeout: Some(...)` 的 `PollType::Wait`（通常限定在 10 秒以内）。
2. **禁止默认路径长阻塞休眠**：非 `#[ignore]` 测试路径中不得出现 `Duration::from_secs(N)` 且 `N >= 2` 的阻塞 `sleep`。
3. **临时目录必须防并发碰撞**：测试代码若同时使用 `env::temp_dir()` 与 `process::id()`，必须搭配单调递增原子计数器（`AtomicUsize` / `AtomicU64` / `AtomicU32` 或 `unique_test_suffix(`），防止同一进程内的并发测试线程写入同一路径。
4. **禁止测试内嵌套 `cargo` 构建/运行**：测试代码不得派生执行 `cargo build`、`cargo test` 或 `cargo run`，避免锁竞争与嵌套编译阻塞。
5. **100k 级发布态压测默认 `#[ignore]`**：十万节点或大规模渲染压测须标为 `#[ignore]`，按需在 `--release -- --ignored` 下显式执行；默认测试输入保持有界规模。

## `cargo-nextest` 分组与超时策略

`.config/nextest.toml` 为 `cargo-nextest` 预设了安全超时与资源互斥组：

- **默认超时**：`profile.default` 配置 `slow-timeout = { period = "15s", terminate-after = 2 }` 与 `fail-fast = false`（`profile.ci` 为 `period = "20s"`，`nana-packager` 覆盖为 `period = "30s"`）。
- **`gpu-serial`（`max-threads = 1`）**：覆盖 `nana-gpu`、`nana-frame-exchange`、`nana-ui`、`nana-ui-devtools`、`nana-wgpu-fork-tests`、`runtime-host-fixture`、`realtime-fixture`、`nana-mobile-probe` 与 `binary(ui-snapshots)`。
- **`os-global`（`max-threads = 1`）**：覆盖 `nana-window`、`nana-diagnostics` 与 `nana-ui-platform`，避免进程级全局单例、环境变量或原生窗口句柄状态相互干扰。

## 共享 GPU 测试设备、生命周期与 Linux 崩溃诊断

- **禁止跨 `libtest` 线程并发创建或销毁 `wgpu::Instance` / `wgpu::Device`**：Ubuntu 26.04 上的 Mesa 26.0 Lavapipe/LLVMpipe 在多线程并发构造或析构设备时容易触发 `SIGSEGV`，Windows NVIDIA Vulkan ICD 亦会与 `libtest` 线程退出发生加载器死锁。GPU 测试夹具须将 `wgpu::Instance`（及共享设备）缓存在 `OnceLock` 中跨测试进程常驻，使用可重入互斥守卫串行化 GPU 执行，并保证守卫声明在测试持有的 `GpuContext` / `Device` 之前，确保在设备析构及后台回收线程排空后再释放锁。
- **快照宿主自行串行**：`OffscreenSnapshots` 与 `HeadlessHost` 创建、绘制、回读和释放 GPU 对象都在同一把进程级锁内进行，使用方并行运行测试时不会在 GLES 驱动里互相等待，直到 wgpu 误报死锁。程序自身钩子里的 GPU 操作不在这把锁内。
- **CI 串行边界**：`.github/workflows/ci.yml` 的 `Run default-feature tests` 按 `.config/nextest.toml` 对上述 10 个 `gpu-serial` / `os-global` 包显式以 `-- --test-threads=1` 串行运行（`Run Gallery snapshot-gate tests` 同理）。
- **Linux 桌面会话**：`linux-desktop-session` 作业在私有会话总线和 Xvfb 下运行 `nana-window` 中 `#[ignore]` 的 `live_bus` / `live_x11` 用例，并用 `scripts/check-x11-input-shape.py` 读回真实窗口的输入形状。Wayland 不在其中。
- **Linux Core Dump 与 GDB 回溯保留**：Linux CI 会安装 `gdb`、放开 `ulimit -c unlimited` 并调用 [ci-linux-crash-capture.py](https://github.com/sena-nana/NanaUI/blob/main/scripts/ci-linux-crash-capture.py)；若发生原生崩溃，失败阶段会提取完整线程回溯至日志并上传 `linux-crash-diagnostics` 工件。

## 本地安全执行方式

- **不要并行启动多个 `cargo test` 或 GPU 负载**：同一时间只跑一个 Cargo 测试命令，并显式限制 `-j`（例如 `-j 6`）。
- **直接调用 `cargo test` 跑 GPU 或原生窗口套件时必须串行线程**：添加 `-- --test-threads=1`。
- **常用命令**：

```bash
# 1. 静态门禁：目标数量、命名与反卡死检查
python3 scripts/check-test-hygiene.py

# 2. 运行普通 CPU crate 测试（如 runtime / widgets / shell / headless / accesskit / code-editor）
cargo test -j 6 -p nana-ui-runtime --lib --locked -- --test-threads=4
cargo test -j 6 -p nana-ui-widgets -p nana-ui-shell --locked -- --test-threads=4

# 3. 串行运行 GPU / 原生窗口 crate 测试
cargo test -j 6 -p nana-gpu --locked -- --test-threads=1
cargo test -j 6 -p nana-ui-renderer --locked -- --test-threads=1
cargo test -j 6 -p nana-ui-host-desktop --locked -- --test-threads=1
cargo test -j 6 -p nana-ui --locked -- --test-threads=1
cargo test -j 6 -p nana-window --locked -- --test-threads=1

# 4. 打包校验与 Steam delta 用例
cargo test -j 6 -p nana-packager --test packager --locked steam_delta
```

变更诊断与路径约定可同时参考 [诊断与应用路径](diagnostics.md)。
