# M7 切片 2 验收记录（逆向与 ER 图表）

范围：对应 [70-models-er.md](../design/70-models-er.md) 第 7、13、15、16、17 节，落地 `F-MDL-005`（逆向数据库到模型）与 `F-OBJ-003`（对象选项卡 ER 图表视图）。

## 1. 实现摘要

- **`F-MDL-005` 逆向数据库到模型（`naviduck-er`）**
  - 纯逆向与导入逻辑位于 `crates/naviduck-er/src/reverse/mod.rs`：
    - `load_reverse_scope` 在只读元数据会话（`Sessions::run_rel`）中读取表、视图、函数、存储过程，通过 `naviduck_schema::table_design::load` 加载表结构与约束并用 `Catalog` / `r.foreign_keys` 补充行内 `REFERENCES` 外键（如 SQLite），不从同名字段猜测外键。
    - `classify_routine_kind` 基于 `naviduck_sql::span` 识别跳过注释后的 `PROCEDURE` / `FUNCTION` 定义；`ModelDefinition::from_ddl` 与 `definition_ddl_preview` 支持展示原始逆向 DDL。
    - `apply_reverse_import` 支持新建或覆盖物理模型（表、视图、函数、存储过程）及向逻辑/概念模型生成实体与显式外键关系，并可将导入对象添加到新建或已有图表执行自动布局，返回逐对象结果日志（Imported / Skipped / Failed）。
  - 三步向导对话框 `ReverseDatabaseDialog` 位于 `crates/naviduck-er/src/reverse/wizard.rs`（`800×600pt`，`header 72pt`，树头 `28pt` / 行 `18pt`，`footer 63pt`）：
    - Step 1：选择源连接/数据库/模式（按 `has_schemas` 显隐）与目标（新建模型或当前打开工作区中的现有模型；未连接源点击下一步自动触发 `OpenConnectionId` 并展示进度与错误）。
    - Step 2：分组对象树（Tables/Views/Functions/Procedures）、列展开、全选/取消全选、搜索过滤、`Overwrite` 冲突标记与解析失败禁用标记、导入到图表开关与目标图表下拉。
    - Step 3：就绪汇总 -> `Start` 本地应用导入并写 `Message Log`，完成后打开目标模型与图表选项卡、标脏工作区并切换主按钮为 `Close`。
  - 入口接线：工作区 `Tools > Reverse Engineering > Reverse Database to Model…`、命令面板 `er.reverse_database`、`NavigatorPanel` 已连接关系型连接/数据库/模式节点右键菜单。

- **`F-OBJ-003` 对象选项卡 ER 图表视图（`naviduck-navigator` + `naviduck-ui`）**
  - `naviduck-ui::diagram::DiagramView` 新增 `row_drag_connect` 字段与 `RowDragConnected` 事件、行级世界坐标命中与虚线箭头实时预览。
  - `naviduck-navigator::catalog::Catalog` 新增 `ForeignKeys` 缓存槽位、`Requirement::ForeignKeys`、`Catalog::foreign_keys` 查询接口及连接关闭/`refresh_scope`/`refresh_connection` 失效与重载链路。
  - `ObjectsPanel` 工具栏右侧切换器扩展为三段（`List` / `Detail` / `ER Diagram`，`network` 图标），`er_scope_status` 仅在已打开关系型连接且作用域完整时启用，禁用时悬停提示原因（无连接、非关系型、未连接、未选数据库或模式）。
  - `ErDiagramView`（`crates/naviduck-navigator/src/er_view.rs`）读取表、`table_columns`、`foreign_keys` 渲染卡片与跨表外键连线，支持缩放（按钮/⌘0/滚轮）、选择/手型平移、拖动卡片位置会话内保持与新表增量放置、自动布局、纸张大小切换（默认 A4 纵向）、字段类型/注释开关、导出 PNG、双击打开表/设计字段、悬停外键高亮源/目标列，以及拖放字段创建外键/右键删除外键的 SQL 预览确认弹窗与 `Sessions::run_operation_rel` 提交（SQLite `rebuilds_tables` 禁用并给出说明弹窗）。

- **设计 Token 与图标**
  - 新增 `tokens::model::{IMPORT_WIDTH, IMPORT_HEIGHT, WIZARD_HEADER_HEIGHT, WIZARD_FOOTER_HEIGHT, IMPORT_TREE_HEADER_HEIGHT, IMPORT_TREE_ROW_HEIGHT, IMPORT_BODY_HEIGHT, IMPORT_TREE_HEIGHT}` 与 `tokens::er::{TOOLBAR_HEIGHT, SQL_PREVIEW_HEIGHT}` 并登记到 [02-design-tokens.md](../design/02-design-tokens.md)。
  - `ExtraIcons` 新增 `Network` 与 `ArrowLeftRight`。

## 2. 验证结果

| 检查项 | 结果 | 范围与说明 |
| --- | --- | --- |
| `cargo fmt --all --check` | 通过 | 全工作区 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 | 全工作区零警告 |
| `scripts/check-i18n.sh` / `check-dialect-branches.sh` / `check-deps.sh` / `check-raw-px.sh` | 通过 | 中英文 locale、`Dialect::id()` 分支禁用、crate 依赖边界与 token 规范 |
| `cargo test -p naviduck-ui --test diagram` / `resolves_own_lucide_and_default_icons` | 通过 | 画布交互与图标资源（5 项 + 1 项） |
| `cargo test -p naviduck-er` | 通过 | 10 项单测 + 8 项 headless UI 测试（含 SQLite 逆向新建工作区、冲突覆盖、逻辑模型非猜测守卫及 MySQL/PG 实库测试框架） |
| `cargo test -p naviduck-navigator` | 通过 | 27 项单测（含 `normalized_fk_name`、MySQL/PG `build_add_fk_plan`/`build_drop_fk_plan`、`Catalog::foreign_keys`）+ 5 个集成测试套件（含 `er_diagram` 2 项测试） |
| `cargo test -p naviduck --test command_catalog` | 通过 | 内置命令目录 138 项唯一性、双语本地化与动作检查 |
| `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过 | 全量浅/深色截图生成并逐张目测 Slice 2 新增的 `m7-er-diagram-view-light/dark.png` 与 `m7-reverse-wizard-light/dark.png`（首次目测发现 `er.yml` 未插值变量并修复重跑确认） |
| `cargo test --workspace`（`BypassSandbox` + 补充残余包） | 部分说明 | 已测覆盖 `naviduck`（含 36 项 `--lib` 与全部集成套件）、`naviduck-er`、`naviduck-navigator`、`naviduck-schema`、`naviduck-session`、`naviduck-sql`、`naviduck-util` 等全部相关 crate 均通过；`naviduck-redis::config::tests::ssl_switches_the_rustls_connector` 在当前 runner 会话因 macOS 钥匙串 `os error -36` 失败（与本变更无关） |
| `NAVIDUCK_LIVE=1` 三库实测 | 未执行 | 本机当前未运行 OrbStack / Docker 守护进程（`docker.sock` 不存在），`live_reverse_engineering_reads_mysql_mariadb_postgres` 与 `live_er_view_reads_and_edits_fks_on_mysql_mariadb_and_postgres` 已编译验证结构，待启动 Docker 后补跑 |
