# M8 批次 B 验收记录：数据同步（`F-XFER-002`）

- 分支：`m8-batch-b-data-sync`
- 依据规格：[80-data-transfer-sync.md](../design/80-data-transfer-sync.md)（§§6、8、9）
- 日期：2026-12-28

## 1. 交付范围

1. **比较与同步核心引擎（`crates/naviduck-transfer/src/pipeline/`）**：
   - `value_cmp.rs`：`KeyAtom` / `KeyTuple`、`normalize_decimal`、`normalize_temporal_text`、`key_atom_from_value`、`canonical_eq`（覆盖精确十进制归一化、布尔 `0`/`1`/`true`/`false`、时间空格/`T` 分隔、BLOB 字节对比与 `NULL`）。
   - `data_sync.rs`：`SpillDir`（析构自动清理、4 GiB 容量上限）、`ColumnMeta::is_valid_key_column`（兼容 SQLite `INTEGER PRIMARY KEY`）、`load_table_metas`、表/键/字段映射校验与自动映射、单侧数据库游标 keyset + 对向批量 `IN` 键探测有界内存比较引擎（`run_data_sync_compare`）、`SyncDeployPlan`（`50,000` 条内存排序上限 + 流式尾部迭代、剪贴板 `64 MiB` 上限、查询编辑器 `20,000` 条上限）与 `execute_sync_deploy_plan`。
   - `deploy.rs`：新增 `run_deploy_script_with_tail`，支持超出 50,000 条门槛后的流式尾部 SQL 执行；保持 Batch A 的 `run_deploy_script` 不变。
2. **四步独立向导与配套弹窗（`crates/naviduck-transfer/src/ui/`）**：
   - `data_sync/mod.rs`、`options_dialogs.rs`、`step2_mapping.rs`、`step3_compare.rs`：`DataSyncWindow`（`816×690`，最小 `700×632`）、比较选项弹窗（`544×165`，默认全勾，全不勾禁用确定）、表/键/字段映射与键映射弹窗（`560×420`）/ 字段映射弹窗（`560×480`，非空键校验、target 列去重、identity/生成列默认不映射、覆盖手改确认）、步骤三摘要表与 `显示相同的表和其他`、六档记录过滤（`所有行`/`不同`/`插入`/`更新`/`删除`/`相同`）、插入/更新/删除动作勾选与单行勾选、分页、并排自定义差异网格（`grid_inserted`/`grid_deleted`/`grid_edited`）及右键 `全选`/`取消全选`/`显示辅助查看器`（`640×480`）、预览 `20,000` 行截断提示。
   - `compare_progress.rs`：`CompareProgressState` 与共享比较进度弹窗（`480×177`），实时展示表名与阶段，支持取消并保留上次完整结果。
   - `deploy_panel.rs` 与 `script_edit_dialog.rs`：四项工具栏入口（部署选项 `544×181` 含多语句批量能力门控、重新排序脚本打开 `754×561` 编辑弹窗含 `#N` 序号列/选中行内联编辑器/恢复原文、剪贴板 `64 MiB` 截断提示、查询编辑器 `OpenQueryDraft` 转入主窗口目标库），`20,000` 行日志缓存上限。
3. **入口与国际化**：
   - `crates/naviduck`：`Tools -> Data Synchronization…` 菜单项、动作 `OpenDataSync`、命令面板 `tools.data_sync` 与弹出窗口宿主联动（`command_catalog` 更新至 152 项 macOS / 151 项非 macOS）。
   - `crates/naviduck-navigator`：`Node::Database` 与 `Node::Schema` 右键菜单 `nav.data_sync`（`OpenDataSync`）。
   - `crates/naviduck-transfer/locales/transfer.yml` 等同步补齐 `en` 与 `zh-CN` 文案。

## 2. 本机验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 代码格式 | `cargo fmt --all -- --check` | 通过（exit 0） |
| 静态规范检查 | `bash scripts/check-raw-px.sh && bash scripts/check-i18n.sh && bash scripts/check-dialect-branches.sh && bash scripts/check-deps.sh` | 全部通过（exit 0） |
| Workspace Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | 通过（0 warnings / 0 errors） |
| Workspace 全量测试 | `env -u CARGO_TARGET_DIR cargo test --workspace --locked` | 通过：111 套件，763 passed / 0 failed / 2 ignored（2 项 ignored 为既有 `naviduck-oracle` 与 `naviduck-query` 外部环境用例） |
| SQLite 离线集成测试 | `cargo test -p naviduck-transfer --test live --locked` | 通过：6 passed |
| 数据同步 Headless UI | `cargo test -p naviduck-transfer --test data_sync_ui --locked` | 通过：1 passed（覆盖四步完整流转与弹窗交互） |
| M8 10 万行性能基准 | `/usr/bin/time -l env -u CARGO_TARGET_DIR NAVIDUCK_M8_SPIKE=1 cargo test -p naviduck-transfer --test m8_spike --locked -- --nocapture` | 通过：10 万行数据传输 `421.97ms`，10 万行数据同步（10% 差异）比较 `769.73ms`；进程 max RSS `236,732,416` B（~225.8 MiB），peak memory footprint `193,397,456` B（~184.4 MiB） |
| 浅/深色截图（Metal） | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过；已逐张人工目测 `target/snapshots/m8-data-sync-{step1-light,step1-dark,step2-light,step3-light,step3-dark,step4-light}.png`，对比度、对齐、差异配色与页脚布局均正常 |

## 3. 未在本机执行的 CI 门禁说明

1. **三库 `NAVIDUCK_LIVE=1` 实库测试（MySQL 8 / MariaDB 11 / PostgreSQL 16）**：
   - 本机 `docker info` 返回 `/Users/eko/.orbstack/run/docker.sock` 未连接，无运行中 Docker 守护进程，无法启动 `mysql`/`mariadb`/`postgres` 容器。
   - 多库跨类型数据同步与 PostgreSQL 保存点遇错继续（`use_transaction` + `continue_on_error`）集成用例已写入 `crates/naviduck-transfer/tests/live/data_sync.rs` 并挂载于 `crates/naviduck-transfer/tests/live.rs`，留待 CI `Integration` 工作流执行。
2. **依赖与漏洞审计**：
   - 本机未安装 `cargo-deny` 与 `cargo-audit`，留待 CI `security-audit` 工作流执行。
