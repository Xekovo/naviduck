# 验收记录：M9 批次 B — 内置备份、还原与提取 SQL（`F-AUTO-001`..`003`、`F-QRY-017`）

- **分支**：`m9-batch-b-backup-restore`（基于 `m9-batch-a-core-env` `121be65`）
- **对应规格**：[90-backup-automation.md](../design/90-backup-automation.md)（§8 批次 B 清单）、[00-overview.md](../design/00-overview.md)

## 1. 交付摘要

1. **归档模型、配置文件与设计 token（`naviduck-model` / `naviduck-transfer-core` / `naviduck-ui` / `naviduck-app-state` / `naviduck-sql`）**：
   - `naviduck-model` 新增 `ObjectKind::Backup`、`backups` 模块（`.ndbak` v1 明文头解析、`NdbakHeader`/`NdbakCompression`/`NdbakEncryptionMeta`/`NdbakStats`、`.backups/` 枚举/重命名/删除与路径解析）与 `TransferProfile::Backup { version, data }`；`naviduck-transfer-core` 新增 `Backup` profile 存储与共享 `dump_table_target`/`generate_table_inserts` 辅助。
   - `naviduck-sql` 新增 `DialectFeatures::{supports_lock_tables, supports_single_tx_snapshot}`（在 `MysqlDialect` 启用）与 `Dialect::empty_table_sql`；`naviduck-db::session_exec` 新增 `shared` 辅助函数。
   - `naviduck-ui` 在 `tokens::automation` 登记备份/还原/提取窗口与控件尺寸，在 `ExtraIcons` 新增 `ArchiveRestore` 与 `FileOutput`。
   - `naviduck-app-state` 新增 `OpenBackupWindow`、`OpenRestoreWindow`、`OpenExtractSqlDialog`、`RevealBackup` 动作与 `WorkspaceEvent::BackupsChanged`。
2. **零 GPUI 备份/还原/提取引擎（`crates/naviduck-automation-core`）**：
   - 实现 `.ndbak` v1 容器：可选 gzip 压缩、可选 Argon2id（`m=65536, t=3, p=1`）+ 分块 XChaCha20-Poly1305（`AAD=[chunk_index, is_final]`）加密与尾部 SHA-256 完整性校验；写入采用 `tempfile` 临时文件 + `AtomicFileWriter` 原子提交，取消或失败绝不覆盖已有归档或留下半截文件。
   - 实现 `run_backup`（依赖拓扑排序、表/视图/函数/事件/序列/类型/触发器转储、`LOCK TABLES` 与 `SINGLE_TX` 互斥）、`run_restore`（17 项选项、`ScriptSplitter` + 多行 INSERT 拆分、PostgreSQL `SAVEPOINT` 容错、未知结果/断连保护 `outcome_unknown`/`session_lost` 不重放）与完全离线的 `extract_sql_file`。
   - 接入 `scripts/check-deps.sh`（强制零 GPUI 依赖）与 `.github/workflows/integration.yml`（`NAVIDUCK_LIVE=1` 三库回归覆盖 `naviduck-automation-core`）。
3. **内置窗口与主壳/导航器接入（`crates/naviduck-automation` / `naviduck-navigator` / `naviduck` / `naviduck-headless`）**：
   - 新建 `naviduck-automation`：备份窗口（`754×561`，常规/对象选择/高级/消息日志四页、加密密码确认、Profile 保存/加载、成功触发 `backups_changed`）、还原窗口（`754×561`，明文元数据展示、加密解锁框、17 项选项、破坏性操作二次确认）与提取 SQL 对话框（`620×520`，完全离线提取、编码选择、覆盖确认、打开查询编辑器/外部编辑器/Finder）。
   - `naviduck-navigator` 接入 `ObjectKind::Backup`：导航树节点、详情视图列（修改时间/大小/数据库类型/注释）、右键/对象工具栏操作（新建备份、还原、提取 SQL、在 Finder 显示、重命名、删除）与主工具栏 `tb-backup`；`naviduck` 接入 `File > New > Backup…`、`Tools > Restore Backup…` / `Extract SQL…`、命令目录（162 macOS / 161 非 macOS）及双击 `ObjectKind::Backup` 打开还原窗口。
   - `naviduck-headless` 新增 `headless_backup_extract_and_restore_round_trip_sqlite` 验证零 GPUI 备份、离线提取与还原闭环。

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

执行 `env -u CARGO_TARGET_DIR cargo test --workspace --offline`（退出码 0，全工作区零失败；其中本批关键覆盖与结果如下）：

| 范围 | 测试目标 | 观测结果 |
| --- | --- | --- |
| 核心引擎与模型 | `naviduck-automation-core`（lib / `live` SQLite 离线部分） | 4 + 2 passed; 0 failed（含加密错密/篡改/截断拒绝与取消不覆写） |
|  | `naviduck-model`（lib） | 33 passed; 0 failed |
|  | `naviduck-transfer-core`（lib） | 57 passed; 0 failed |
|  | `naviduck-headless`（lib / `headless`） | 7 + 2 passed; 0 failed |
| UI 与桌面外壳 | `naviduck-automation`（`backup_restore_ui` headless UI） | 1 passed; 0 failed |
|  | `naviduck-navigator`（lib + 5 个集成测试） | 28 + 1 + 1 + 2 + 1 + 1 passed; 0 failed |
|  | `naviduck-ui`（lib / `diagram` / `truncated`） | 22 + 6 + 1 passed; 0 failed |
|  | `naviduck`（lib 36 项 + 全部集成测试含 `command_catalog`、`app_menu`、`snapshot` 等） | 全部 passed; 0 failed |
| 条件跳过项 | `naviduck-oracle` `tests/live.rs`、`naviduck-query` 1 项需本机实例用例、`naviduck-automation-core` `live_tridb_*` | 维持 `ignored` 或无 `NAVIDUCK_LIVE` 跳过（本机 `docker info` 无运行中 Docker 守护进程） |

> 注：早期单独运行一次全工作区并发测试时，`naviduck-er` `dictionary::render::tests::mixed_model_html_preserves_structure_escaping_and_stable_anchors` 曾因同二进制内并发切换全局 locale 偶发失败；单独复跑 `naviduck-er --lib`（23/23）与最终整套 `env -u CARGO_TARGET_DIR cargo test --workspace --offline` 均全数通过。

### 2.3 Metal 截图测试与视觉目测

执行 `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --offline`（退出码 0），并逐张查看本批新增的 8 张浅/深色截图（均位于本地 `target/snapshots/`，不提交至 git）：
- `m9-backup-general-light.png` / `m9-backup-general-dark.png`
- `m9-backup-advanced-light.png` / `m9-backup-advanced-dark.png`
- `m9-restore-advanced-light.png` / `m9-restore-advanced-dark.png`
- `m9-extract-sql-light.png` / `m9-extract-sql-dark.png`

初版目测发现 `FormRow` 表单行标签在 `locales/automation.yml` 中多写了尾随冒号导致显示双冒号（如 `连接名称::`、`备份文件::`），已清除全部 `FormRow` 标签尾随冒号并重跑截图复核：浅/深色主题下标签单冒号清晰、路径文本省略号截断自然、层次缩进与禁用态准确、按钮与输入框无裁切或遮挡。

### 2.4 CI 留待项

- **三库 `NAVIDUCK_LIVE=1` 实库测试**：本机无运行中 Docker 守护进程（`docker info` 连接 `/var/run/docker.sock` 失败），MySQL 8 / MariaDB 11 / PostgreSQL 16 的备份、还原与中文/BLOB 往返用例已写入 `crates/naviduck-automation-core/tests/live.rs` 并接入 `.github/workflows/integration.yml`，交由 CI `Integration` 工作流执行验证。
- **依赖安全与许可审计**：本机未安装 `cargo-deny` 与 `cargo-audit`，交由 CI `security-audit` 工作流执行。
