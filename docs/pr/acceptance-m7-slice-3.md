# M7 切片 3 验收记录：工程与比较

分支：`m7-slice-3-engineering-compare`
规格来源：[70-models-er.md](../design/70-models-er.md)（§5.3、§8、§9、§10、§15、§16、§17）

## 1. 实现范围

1. **模型转换（`F-MDL-003` / `F-MDL-004`，[70-models-er.md §5.3](../design/70-models-er.md#5-模型编辑器与模型类型f-mdl-003f-mdl-004)）**
   - `crates/naviduck-er/src/convert/mod.rs`、`dialog.rs`：`ModelConvertDialog`（1020×615pt）支持概念 / 逻辑 / 物理三层模型以及跨关系型方言互转，经 `Dialect` 能力（列名/数据类型/自增/行内与分离注释/EXCLUDED/触发器等）驱动转换，不比较 `Dialect::id()`。
   - 视图/例程定义 SQL 原样保留不改写；物理→低抽象层将视图转为只读实体、移除例程并产出结构化转换通知；勾选「转换相关图表」时复制匹配图表并重映射 `model_id`、`referenced_object_id` 与连线。
2. **正向 SQL 导出（`F-MDL-006`，[70-models-er.md §8.1](../design/70-models-er.md#8-正向工程f-mdl-006)）**
   - `crates/naviduck-sql/src/dialect.rs` 与 `crates/naviduck-postgres/src/dialect.rs`：新增 `DialectFeatures::supports_drop_cascade` 与 `Dialect::drop_object_sql`，并修复 `Dialect::qualified` 在空前缀下多出前导分隔符的问题。
   - `crates/naviduck-er/src/forward/`：`ExportModelSqlDialog`（579×453pt）提供对象多选、FK 拓扑排序（循环引用延后为 `ALTER TABLE ... ADD CONSTRAINT`）、能力门控选项开关、UTF-8 无 BOM 原子写入、覆盖确认及经 `OpenQueryDraft` 在查询编辑器中打开。
3. **三用同步与比较工作区（`F-MDL-006` / `F-MDL-007` / `F-MDL-008`，[70-models-er.md §8.2–§10](../design/70-models-er.md#8-正向工程f-mdl-006)）**
   - `crates/naviduck-er/src/sync/mod.rs`、`dialog.rs`：共用目录快照与差异引擎（22 项 `CompareOptions`、`use_cascade`、`identifier_case`）、`ModelSynchronizationWindowController` 复用界面（816×690pt，行高 32pt）、分组/筛选、字段级子差异展开、并排 DDL 对比、可编辑/上下移动/复制/在查询编辑器打开的部署或引用脚本、并发基线偏移保护、事务/非事务执行并触发 `WorkspaceEvent::DatabaseChanged`，以及比较模型工作区只修改当前工作区并级联清理图表引用。
4. **外壳与本地化（`crates/naviduck` / `crates/naviduck-ui`）**
   - `crates/naviduck-app-state/src/actions.rs`：登记 `OpenQueryDraft`、`ConvertModel`、`ExportModelSql`、`SyncModelToDatabase`、`SyncDatabaseToModel`、`CompareModelWorkspaces`。
   - `crates/naviduck/src/menus.rs`、`menu_catalog.rs`、`main_window.rs`：补齐 Tools 子菜单、命令面板索引（内置命令总数 `138 → 143`）及 `en`/`zh-CN` 翻译。
   - `crates/naviduck-ui/src/tokens.rs` & `docs/design/02-design-tokens.md`：登记 `model::{CONVERT_*, EXPORT_*, SYNC_*, COMPARE_ROW_HEIGHT}`。

## 2. 本次实跑验证结果

| 验证项 | 命令 | 结果 |
| --- | --- | --- |
| 代码格式与静态检查 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 通过（0 警告/0 错误） |
| 专项规则检查 | `scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 全部通过 |
| `naviduck-er` 单元测试 + UI 集成测试 | `cargo test -p naviduck-er` | `lib` 18 项全部通过（含逻辑类型转换、拓扑排序与断环、`diff_snapshots`、工作区比对清理、SQLite 同步执行与基线漂移拦截）；`er_ui` 13 项全部通过 |
| `naviduck` 命令与 UI 集成测试 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --lib --test app_menu --test close_prompt --test command_catalog --test command_palette --test config_migration --test plugins --test plugins_slice2 --test plugins_slice3 --test plugins_slice4 --test preferences_entry --test present_main --test present_main_other_windows --test query_refresh --test tabs` | `--lib` 36 项（含本地 mock HTTP 更新器）及 14 个集成测试套件全部通过，`command_catalog` 143 条中英双语命令验证通过 |
| 涉及 crate 与工作区其他套件 | `cargo test -p naviduck-sql -p naviduck-schema -p naviduck-postgres -p naviduck-ui -p naviduck-er`、`cargo test -p naviduck-navigator -p naviduck-plugin -p naviduck-query -p naviduck-transfer -p naviduck-doc -p naviduck-designer`、`NAVIDUCK_HOME=/tmp/naviduck-keyval-test cargo test -p naviduck-keyval`、`env -u CARGO_TARGET_DIR cargo test -p naviduck-plugin --test slice4_drivers` | 全部通过（注：`naviduck-keyval` 单测因未自行隔离 `NAVIDUCK_HOME` 在沙箱内触发 `File exists`，传入临时 `NAVIDUCK_HOME` 后通过；`naviduck-query` 内 Oracle `explain` 专项因无 Oracle 环境变量按原样 `ignored`） |
| 浅/深色 UI 截图测试 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 全套截图通过，已人工核对 `target/snapshots/m7-convert-dialog-{light,dark}.png`、`m7-export-sql-dialog-{light,dark}.png`、`m7-sync-compare-result-{light,dark}.png`；排查并修复了步骤徽章 `p.accent` 与 `p.selection_text` 同色对比度缺陷及非 ASCII 模型名导出路径变 `_____.sql` 问题，重跑截图后再次核查确认 |
| MySQL 8 / MariaDB 11 / PostgreSQL 16 实库（`NAVIDUCK_LIVE=1`） | `docker compose up -d --wait mysql mariadb postgres` 后运行 `env -u CARGO_TARGET_DIR NAVIDUCK_LIVE=1 cargo test -p naviduck-er`、`env -u CARGO_TARGET_DIR NAVIDUCK_LIVE=1 cargo test -p naviduck-navigator --test er_diagram`、`env -u CARGO_TARGET_DIR NAVIDUCK_LIVE=1 cargo test -p naviduck-schema --lib`，结束后 `docker compose down` | **全部通过**：`naviduck-er`（18 lib + 13 `er_ui`，含 `live_forward_and_sync_round_trip_mysql_mariadb_postgres` 与修正后的 `live_reverse_engineering_reads_mysql_mariadb_postgres` 逆向视图/外键/函数/过程）、`naviduck-navigator --test er_diagram`（2 项，含三库 ER 视图与外键读写）及 `naviduck-schema --lib`（48 项）均通过，容器已清理退出 |
