# `gpui-kit` 1.1.0 与 Rust 1.100.1 升级验收

日期：2026-12-21。分支：`chore/upgrade-gpui-kit-1.1`。

## 变更摘要

- **Rust 工具链与 MSRV**：
  - 将 [rust-toolchain.toml](../../rust-toolchain.toml) 升至 `1.100.1`，[Cargo.toml](../../Cargo.toml) 与 [tools/oracle-spike/Cargo.toml](../../tools/oracle-spike/Cargo.toml) 的 `rust-version` 升至 `"1.100"`（`gpui-pre-macros` 使用 `str::trim_prefix` 需要 Rust `1.100+`）。
  - 同步更新 `.github/workflows/{integration,lint,preview,publish,smoke}.yml` 的 `RUST_TOOLCHAIN` 为 `1.100.1`，以及 [README.md](../../README.md) 与 [tools/oracle-spike/README.md](../../tools/oracle-spike/README.md) 中的 Rust 版本说明。
- **依赖与构建后端**：
  - 根 [Cargo.toml](../../Cargo.toml) 与 [Cargo.lock](../../Cargo.lock) 将 `gpui-kit` 升级为 `1.0`（锁定 `1.1.0`），设置 `default-features = false` 并启用 `gpui-fast`、`component`、`assets`、`x11`、`web-threads`（跳过默认后端 `gpui 0.3.0`，其 Apple 平台构建脚本会在离线环境调用 `cargo metadata`）。
  - `gpui-shell` 设为 `1.0`（锁定 `1.0.0`），继续与仓内 `vendor/quickjs-jit-stdlib` `0.14.1`（`rsa 0.10.0` 补丁）兼容；`[profile.dev.package]` 同步切换至 `gpui-fast*` 与 `gpui-*` 1.1 包名。
- **API 与行为适配**：
  - 适配 `gpui_kit::open_window` 异步化（返回 `Task<Result<(AnyWindowHandle, Entity<V>)>>` 且 builder 要求 `'static`）：更新连接管理、偏好设置、弹出窗口与主窗口打开逻辑及防重入守卫；在 `naviduck-test-support` 新增 `ready` / `open_window` / `open_headless_window` 并迁移全部测试与示例；修复 `closing_query_and_console_windows_preserves_in_flight_refreshes` 释放强引用 `host` 并在 `drop` 后执行 `cx.update(|_| {})` 排空实体析构。
  - 更新 `Path` 泛型移除与 `ValueMapping`（原 `SliderScale`）重命名；恢复 `ResultGrid` 行号标记列左键点击发出 `TableEvent::SelectRow(r)`；移除命令面板与 `CommandItem::label` 重复的 `.aria_label`；更新偏好设置与关闭/重载对话框测试以匹配 `RadioGroup` 保留显式 `ElementId` 及 `Dialog`/`AlertDialog` 首帧聚焦首控件的新行为；在 `naviduck-keyval` 测试中隔离 `NAVIDUCK_HOME`；修复 `snapshot.rs` 中 `MainWindow` 焦点与 `TableDesigner` 引用。
  - 修复 Rust `1.100.1` Clippy 新增告警（`let_unit_value`、`needless_range_loop`、`needless_bool`）。
- **文档与审计同步**：
  - 更新 [AGENTS.md](../../AGENTS.md)、[00-overview.md](../design/00-overview.md)、[progress.md](../progress.md)、[review.md](../../.agents/skills/review-and-fix/review.md)，以及 [deny.toml](../../deny.toml) 与 [.cargo/audit.toml](../../.cargo/audit.toml)（`instant` 已从依赖树移除，`chrono` 仅通过 `oracledb` 传递引入）。

## 本机验证

环境：macOS（arm64），Rust `1.100.1`。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `scripts/check-raw-px.sh` | 通过 |
| `scripts/check-i18n.sh` | 通过 |
| `scripts/check-deps.sh` | 通过 |
| `scripts/check-dialect-branches.sh` | 通过 |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | 通过 |
| `env -u CARGO_TARGET_DIR cargo test --workspace --locked` | 通过（108 个测试目标：691 passed，0 failed，2 ignored） |
| `env -u CARGO_TARGET_DIR cargo test --locked -p naviduck --test snapshot` | 通过（Metal 渲染 `target/snapshots/` 共 157 张浅/深色截图并抽查关键界面） |

## 验证边界

- 本机未安装 `cargo-deny` 与 `cargo-audit`，待 CI `Security Audit` 工作流复验。
- 本次未执行需要外部 Docker 容器的实库测试，也未离线拉取并编译独立子目录 `tools/oracle-spike`。
