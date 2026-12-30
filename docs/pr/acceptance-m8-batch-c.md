# M8 批次 C 验收记录：结构同步（`F-XFER-003`）与数据迁移工具收口（`F-XFER-004`）

- 分支：`m8-batch-c-structure-sync`（基于 `main` `5679681`）
- 依据规格：[80-data-transfer-sync.md](../design/80-data-transfer-sync.md)（§§1.3、2.3、3、4、5.7、7、8、9.2 批次 C、10）
- 日期：2026-12-30

## 1. 交付范围

1. **SQL 方言与工具底层（`naviduck-sql`、`naviduck-postgres`、`naviduck-mysql`、`naviduck-sqlite`、`naviduck-util`）**：
   - `naviduck-util::text_diff`：`LineDiffKind`、`AlignedLine`、`compute_line_diff`（LCS/Myers 对齐、单行修改折叠与中文/CRLF 处理）。
   - `naviduck-sql::definition`：新增 `rename_created_object_name` 与 `routine_definition_kind`；`Dialect` 新增 `sequence_last_value_sql`、`sequence_restart_sql`、`drop_definition_sql`、`structure_rebuild_prologue_sql`、`structure_rebuild_epilogue_sql`。
   - `naviduck-postgres` / `naviduck-mysql` 实现 `sequence_last_value_sql` 与 `sequence_restart_sql`；`naviduck-sqlite` 实现表重建会话前缀/后缀（`PRAGMA foreign_keys = OFF` + `PRAGMA legacy_alter_table = ON`，防止 SQLite 3.26+ 自动改写子表外键目标为 `_table_old_...`）。
2. **实时结构差异与规划引擎（`crates/naviduck-schema/src/schema_diff.rs`）**：
   - `load_live_snapshot` / `diff_live_snapshots` / `rebuild_schema_deploy_steps` / `normalize_ddl_for_compare` / `detect_target_changes`。
   - 表对象按 `Compare Options` 维度裁剪（未勾选维度保留目标原值使 `TableDesign` `plan_with` 不生成变更），支持纯触发器增删改不误触发整表重建；非表对象（视图、区分 FUNCTION/PROCEDURE 的例程、序列、事件、表关闭时的独立索引）按词法归一化 DDL（忽略关键字大小写、保留字符串字面量大小写）比对；同名重载歧义项强制不可勾选；解析失败对象带错禁用勾选；外键拓扑正/逆序排序部署步骤；SQLite `occupied` 防重名冲突。
3. **结构同步管道与三步独立窗口（`crates/naviduck-transfer`）**：
   - `pipeline/structure_sync.rs`：`run_structure_compare`、`build_structure_deploy_plan`、`execute_structure_deploy`（部署前目标外部基线漂移检查、支持 `transactional_ddl` 时按对象包短事务、非自定脚本触发 SQLite 重建 `PRAGMA` 前后缀、执行结果汇总）。
   - `ui/ddl_diff_view.rs`：并排对齐 DDL Diff 视图与三色图例。
   - `ui/structure_sync/{mod.rs,options_dialogs.rs,step2_compare.rs}`：`StructureSyncWindow`（`816×690`，最小 `655×593`）、`Compare Options`（`660×590`，21 项布尔开关 + `IdentifierCase` 三档，单列唯一 `比较索引`）、`Deploy Options`（`544×145`，仅 `遇到错误时继续` 与 `在消息日志中包含部署查询`）、步骤二 `按操作分组`/`按对象类型分组` 三列表树（`Same` 默认折叠、只读子项明细、`DDL 比较`/`部署脚本` 页签与四项底部工具栏入口）、步骤三脚本执行/非事务性 DDL 警告横幅/外部基线变更确认对话框/`重新比较` 与 `Workspace::database_changed` + `TableStructureChanged` 联动刷新，以及 `StructureSync` 配置文件往返。
   - 能力门控：同 `structure_sync_key` 族且 `table_designer == true`（Oracle 禁用并提示，SQLite 开放），源/目标相同库模式禁用比较，跨族提示改用数据传输。
4. **入口与 `F-XFER-004` 收口（`crates/naviduck`、`crates/naviduck-navigator`）**：
   - `crates/naviduck`：Tools 菜单接入 `OpenStructureSync`、命令目录补齐 `tools.structure_sync`、`tools.dump_sql_file`、`file.run_sql_file`、`file.import_wizard`、`file.export_wizard`（共 7 个数据迁移工具全部在菜单与命令目录齐备；`command_catalog` 覆盖 157 项 macOS / 156 项非 macOS 命令），`popout.rs` 支持弹出窗口触发 `OpenStructureSync`。
   - `crates/naviduck-navigator`：`Node::Database` 与 `Node::Schema` 右键菜单新增 `nav.structure_sync`（按 `!dialect.features().table_designer` 禁用）。
   - `locales/transfer.yml`、`locales/app.yml`、`locales/navigator.yml` 补全 `en` 与 `zh-CN` 词条。

## 2. 本机验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 代码格式 | `cargo fmt --all -- --check` | 通过（exit 0） |
| 静态规范检查 | `bash scripts/check-raw-px.sh && bash scripts/check-i18n.sh && bash scripts/check-dialect-branches.sh && bash scripts/check-deps.sh` | 全部通过（exit 0） |
| Workspace Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | 通过（0 errors） |
| SQLite 离线集成测试 | `cargo test -p naviduck-transfer --test live --locked` | 通过：7 passed（含 `structure_sync::sqlite_structure_sync_handles_tables_fk_indexes_views_and_trigger_only_edits`） |
| 结构同步 Headless UI | `cargo test -p naviduck-transfer --test structure_sync_ui --locked` | 通过：1 passed（覆盖能力门控、三步流程、Compare/Deploy 选项弹窗、分组树/DDL Diff、基线漂移拦截、配置文件往返与 7 项迁移工具 Action） |
| 命令目录 | `cargo test -p naviduck --test command_catalog --locked` | 通过：1 passed |
| 各 crate 单元测试与其余应用集成测试 | 分批运行全工作区其余单测与集成测试（其中 `naviduck-redis` TLS、`naviduck-plugin --test slice4_drivers` 与 `naviduck --lib` 本地端口/钥匙串测试在沙箱外运行） | 全部通过（含 `naviduck-postgres` 6、`naviduck-schema` 52、`naviduck-transfer --lib` 53、`naviduck --lib` 36 及 `naviduck` 14 项应用集成测试） |
| 浅/深色截图（Metal） | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --locked` | 通过；已逐张人工目测 `target/snapshots/m8-structure-sync-{step1-light,step1-dark,options-light,step2-light,step2-dark,step3-light}.png`（含修复第 2 步 `Create`/`Delete` 源目标列归属后的复跑），对比度、对齐、差异高亮与页脚布局正常 |

## 3. 未在本机执行的 CI 门禁说明

1. **三库 `NAVIDUCK_LIVE=1` 实库测试（MySQL 8 / MariaDB 11 / PostgreSQL 16）**：
   - 本机 `docker info` 返回未连接（无运行中 Docker 守护进程），无法启动 `mysql`/`mariadb`/`postgres` 容器。
   - 多库结构同步往返测试（覆盖表/外键/视图/函数/过程/序列等）已写入 `crates/naviduck-transfer/tests/live/structure_sync.rs` 并挂载于 `crates/naviduck-transfer/tests/live.rs`，留待 CI `Integration` 工作流执行。
2. **依赖与漏洞审计**：
   - 本机未安装 `cargo-deny` 与 `cargo-audit`，留待 CI `security-audit` 工作流执行。
