# 验收记录：M9 批次 A — 纯核心抽离与环境设置（`F-PREF-009`）

- **分支**：`m9-batch-a-core-env`（基于 `m9-specs` `9c9e5fd`）
- **对应规格**：[90-backup-automation.md](../design/90-backup-automation.md)（§8 批次 A 清单全部勾选）、[00-overview.md](../design/00-overview.md)

## 1. 交付摘要

1. **零 GPUI 共享会话执行器与驱动注册表（`naviduck-db::session_exec` + `naviduck-drivers`）**：
   - 在 `crates/naviduck-db/src/session_exec.rs` 抽离 `SharedSession`、`prepare_database`、`run_on`、`run_on_doc`、`run_on_kv`、`session_cancel_handle`、`with_doc`、`with_kv`、`with_rel` 与 `not_relational`，不依赖 GPUI。
   - 新增纯 Rust crate `crates/naviduck-drivers`（`builtin_drivers`、`builtin_driver`、`open_shared_session`），汇总内置 9 套数据库驱动；`naviduck-session` 改为委托给 `naviduck-drivers` 并重导出 `naviduck_db::session_exec`，保持现有 API 不变。
   - 根 `Cargo.toml` 为 `uuid` 启用 `features = ["v4", "serde"]`，保证 `naviduck-schema` 等纯核心 crate 在不拉入 `gpui-kit` 时也可独立编译。
   - `scripts/check-deps.sh` 将 `naviduck-drivers` 与 `naviduck-transfer-core` 纳入零 GPUI 依赖检查。
2. **零 GPUI 数据传输与转储核心（`naviduck-transfer-core`）**：
   - 新建 `crates/naviduck-transfer-core`，完整承载编码、安全路径/I/O、`TransferProfile`、连接配置组迁移、`.ncx` 解析、流水线（传输/数据同步/结构同步/数据字典/转储）、`dump.rs` 与全部导入导出编解码器（`TransferCodec` + `builtin_codec` + `XML_NESTED_WARNING_CODE`）。
   - `crates/naviduck-transfer` 移除重复的纯业务逻辑文件，改为依赖 `naviduck-transfer-core` 并通过 `format_module!` 宏注入各自字面量 `t!(...)` 双语文案，M6 / M8 全部 UI 与集成测试回归未改断言全部通过。
3. **无头核心验证扩展（`naviduck-headless`）**：
   - `naviduck-headless` 接入 `naviduck-drivers` 与 `naviduck-transfer-core`，新增 `headless_driver_and_transfer_core_round_trip_sqlite` 验证零 GPUI 条件下 SQLite 驱动建连、会话查询与 SQL 转储往返。
4. **偏好设置「环境」页与外部编辑器接线（`F-PREF-009`）**：
   - `crates/naviduck-app-state/src/settings.rs` 新增 `EnvironmentSettings`、`Settings.environment`、`ExternalLaunch`、`resolve_external_editor_command` 与 `open_in_external_editor`。
   - `crates/naviduck/src/preferences/env.rs`、`preferences.rs` 与 `locales/app.yml` 新增「环境」（`prefs-page-environment`）设置页：包含外部编辑器及各类 CLI/工具路径输入框、文件选择器（`Choose…`）、`Clear` 按钮与路径存在性提示（`Exists` / `Missing`）。
   - `naviduck-navigator` 的 `OpenQueryExternally` 与 `naviduck-transfer` 转储 SQL 的 `dump-open-external` 接入 `open_in_external_editor`：已配置有效路径时用外部编辑器启动；留空时回退系统默认打开（`cx.open_with_system`）；路径无效或启动失败时给出明确错误提示并安全回退。

## 2. 验证结果

### 2.1 静态检查与代码规范

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式检查 | `cargo fmt --all -- --check` | 通过（退出码 0） |
| 裸值检查 | `scripts/check-raw-px.sh` | 通过（`raw-value check passed`） |
| i18n 检查 | `scripts/check-i18n.sh` | 通过（退出码 0） |
| 方言分支检查 | `scripts/check-dialect-branches.sh` | 通过（退出码 0） |
| 依赖方向检查 | `scripts/check-deps.sh` | 通过（`dependency check passed`） |
| Clippy | `cargo clippy --workspace --all-targets --offline -- -D warnings` | 通过（退出码 0） |

### 2.2 全工作区单元与集成测试

执行 `env -u CARGO_TARGET_DIR cargo test --workspace --offline`（退出码 0，零失败；涉及本批核心改动与回归的关键结果如下）：

| 范围 | 测试目标 | 观测结果 |
| --- | --- | --- |
| 零 GPUI 核心与驱动 | `naviduck-drivers`（lib） | 2 passed; 0 failed |
|  | `naviduck-db`（lib / dialects / error_api / live / sqlite） | 14 + 5 + 2 + 15 + 2 passed; 0 failed |
|  | `naviduck-session`（lib） | 10 passed; 0 failed |
|  | `naviduck-transfer-core`（lib） | 57 passed; 0 failed |
|  | `naviduck-headless`（lib / headless） | 6 + 2 passed; 0 failed |
| 应用状态与传输 UI/流水线 | `naviduck-app-state`（lib / store_errors） | 41 + 1 passed; 0 failed |
|  | `naviduck-transfer`（`data_dictionary_ui` / `data_sync_ui` / `dialogs` / `fixtures_import` / `live` / `m8_spike` / `structure_sync_ui` / `xfer_windows`） | 1 + 1 + 11 + 7 + 8 + 2 + 1 + 2 passed; 0 failed |
|  | `naviduck-navigator`（lib + 5 个集成测试） | 27 + 1 + 1 + 2 + 1 + 1 passed; 0 failed |
| 桌面外壳与偏好设置 | `naviduck`（lib 含 `update::tests` 全部回环下载校验） | 36 passed; 0 failed |
|  | `naviduck`（14 个集成测试含 `preferences_entry`、`command_catalog`、`app_menu`、`tabs` 等） | 每套 1 passed; 0 failed |
| 其余条件跳过项 | `naviduck-oracle` `tests/live.rs`、`naviduck-query` 1 项依赖本机实例的 `#[ignore]` 用例 | 维持 `ignored`（需对应数据库环境，本次离线未启用） |

> 说明：在 Cursor 沙箱内运行时，`naviduck` 的 8 个 `update::tests` 因本地回环端口受限出现 `Operation not permitted (os error 1)`，以及 `tests/snapshot.rs` 因访问 Metal 设备受限失败；上述完整通过结果均在沙箱外以 `env -u CARGO_TARGET_DIR` 运行取得。

### 2.3 Metal 截图测试与视觉目测

执行 `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --offline`（退出码 0），并逐张查看本批新增的浅/深色截图（均位于本地 `target/snapshots/`，不提交至 git）：
- `m9-prefs-environment-light.png`
- `m9-prefs-environment-dark.png`

目测确认「偏好设置 → 环境」在浅色与深色主题下侧栏高亮、表单分组标题「可执行文件:」、输入框与「选择...」按钮对齐整齐，中英文说明文字清晰、无截断或遮挡。

### 2.4 CI 留待项

- **三库 `NAVIDUCK_LIVE=1` 实库测试**：本批次不涉及 SQL 方言或跨库实库行为变更；三库联测交由 CI `Integration` 工作流执行。
- **依赖安全与许可审计**：`cargo-deny` 与 `cargo-audit` 未在本机安装，交由 CI `security-audit` 工作流执行 `cargo deny --all-features check` 与 `cargo audit`。
