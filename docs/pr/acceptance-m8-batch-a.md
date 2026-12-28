# M8 批次 A 验收记录：公共底座 + 数据传输（F-XFER-001）

分支：`m8-batch-a-transfer`（基于合入 M7 后的 `main` 提交 `9c44287`）
规格：[80-data-transfer-sync.md](../design/80-data-transfer-sync.md)（§§1–5、§§8–9）与 [02-design-tokens.md](../design/02-design-tokens.md)
功能：`F-XFER-001`（含 M8 公共底座、独立窗口壳、跨库类型映射、`Dialect` 能力扩展与跨驱动 `read_export_query`）

## 1. 实现范围

1. **纯模型、工具与跨数据库类型映射（无 GPUI）**
   - `crates/naviduck-model/src/transfer.rs`：扩展 `EndpointProfileRef`（`connection_id`、`connection_name_snapshot`、`database`、`schema`）、`DialectChoice`（`SameAsSource` / `Custom { dialect_key }`）、`TransferTargetConfig`、`RecordRangeMode`（`AllRows` / `BatchRows { rows }` / `CustomRecordsets`）、`TransferAdvancedOptions` 及 `TransferProfile`。
   - `crates/naviduck-util/src/type_map.rs`：实现跨方言类型映射 `map_column_type` / `map_table_schema`（整数无符号扩宽、浮点/定点数、时间类型、LOB、JSON/UUID/布尔与 `ENUM`/`SET` 转 VARCHAR 告警，以及按目标 `Dialect` `column_types` 能力拼装参数和无匹配回退），对应 `sql_type.rs` 与 `naviduck-util/Cargo.toml` 更新。
   - `crates/naviduck-sql/src/{definition.rs, dialect.rs, lib.rs}`：扩展 `Dialect` 能力与 DDL 生成契约，覆盖例程判定、DEFINER 剥离及目标对象重命名等共用语法能力。
2. **驱动层无损行读取（`read_export_query`）**
   - 在 `crates/naviduck-db/src/driver.rs` 新增 `Relational::read_export_query`，并在 `naviduck-mysql`、`naviduck-postgres`、`naviduck-sqlite`、`naviduck-dameng`、`naviduck-mssql`、`naviduck-oracle` 与 `naviduck-plugin` 全部分支实现；`scripts/check-dialect-branches.sh` 通过（无 `dialect.id()` 比较）。
3. **传输引擎与配置文件（`naviduck-transfer`）**
   - `encoding.rs`（`without_bom`）与 `profile.rs`：`ProfileSubdir` 新增 `data-transfer/` 目录读写、`TransferProfile` v1 序列化、跨连接配置文件聚合与高版本/坏文件拒绝保护，M6 既有 profile 测试零改动通过。
   - `pipeline/{row_writer.rs, import.rs, recordset.rs, type_map_ddl.rs, deploy.rs, transfer.rs}`：
     - `SendSqlWriter` 与 `SqlFile` 输出，取消/失败原子写不破坏旧文件；
     - `row_writer` 支持逐条/扩展批插入（受 `max_statement_kb` 与单行超限回退保护）、完整插入、`IGNORE` / `REPLACE`、identity override 与无原生 Upsert 方言的 `KeyProbe` 回退；
     - `recordset` 支持自定义列、`WHERE` 自定义筛选（拒绝顶层分号注入）与整数/日期分段记录集生成器；
     - `type_map_ddl` 处理 `create_tables` / `include_*` 裁剪、FK 拓扑排序与 `triggers` 清空；
     - `deploy` / `transfer` 封装事务、`use_transaction + continue_on_error` 保存点隔离、`PauseController::set_paused` 批边界暂停/恢复、`CancelHandle` 停止、会话代际校验与 `outcome_unknown` 不重放保护。
4. **M8 公共独立窗口 UI 与数据传输三步流程**
   - `crates/naviduck-ui/src/tokens.rs`：按 `80-data-transfer-sync.md` §8.1 补齐 `tokens::transfer`（含 `816×690` 默认尺寸、`655×492` 最小尺寸、`72pt`/`64pt` 头尾与各类对话框尺寸）与 `tokens::dictionary`；`crates/naviduck-app-state/src/actions.rs` 注册 `OpenDataTransfer`、`OpenDataSync`、`OpenStructureSync`、`OpenDataDictionary`。
   - `crates/naviduck-transfer/src/ui/{xfer_window.rs, endpoint_picker.rs, script_edit_dialog.rs, deploy_panel.rs}`：独立非模态顶层窗口壳（在途防重入守卫、`TitleBar` 标题、语言刷新、关闭清理自有 `SharedSession`）、源/目标 `EndpointCard` 对（支持 `Connection` / `SqlFile`、`36×36` 交换、已删除连接占位重选与异步元数据加载隔离）、`ProfileBar` 加载/保存弹出层及共享 `DeployPanel` / `SynchronizationSQLEditingPanel`。
   - `crates/naviduck-transfer/src/ui/data_transfer/{mod.rs, options_dialog.rs, step2_objects.rs, step3_summary.rs}`：
     - 步骤 1：源/目标卡片、目标 SQL 文件、编码与 SQL 方言选择、`600×600` 高级选项弹窗（能力门控与互斥约束）；
     - 步骤 2：对象勾选与 `(*)` / `(k/n)` 全选语义、`自动` / `高级` 传输模式、右键 `NativeMenu`、目标重命名与重名拦截、自定义字段、记录集生成器（`474×211`）、`600×400` SQL 预览与视图「传输为表」；
     - 步骤 3：摘要 4 列表格、同源同库模式同名 drop/清空硬拦截、`drop_before_create` / `empty_target` / SQL 文件覆盖二次确认、实时进度/日志、`Pause` / `Stop`、完成打开/导出入口及 `WorkspaceEvent::DatabaseChanged` 广播。
5. **外壳与导航树接线**
   - `crates/naviduck/src/{lib.rs, main_window.rs, popout.rs, menus.rs, menu_catalog.rs}`：注册 `MainWindowForwarder`、响应 `OpenDataTransfer`、绑定快捷键 `⇧⌘T`、加入 `Tools > 数据传输…` 菜单并登记 `"tools.data_transfer"`（`command_catalog` 更新至 macOS `151` / 非 macOS `150` 项命令）；未实现批次（数据同步/结构同步/数据字典）菜单项未提前暴露。
   - `crates/naviduck-navigator/src/navigator/{menus.rs, row.rs}`：关系型数据库/模式/表与视图分类/表/视图右键加入「数据传输…」预填入口，并支持跨库拖放 `DraggedObjects` 到 `Node::Database` / `Node::Schema` 打开预填数据传输窗口。
   - **i18n**：`crates/naviduck-transfer/locales/transfer.yml`（`transfer.xfer.*`）、`crates/naviduck/locales/app.yml`（`menu.data_transfer`）与 `crates/naviduck-navigator/locales/navigator.yml`（`nav.data_transfer`）成对补齐 `en` 与 `zh-CN` 文案。

## 2. 视觉截图审查与修正记录

- 首轮生成 `target/snapshots/m8-data-transfer-*.png` 后高清逐张目测，发现并修复 3 处界面问题：
  1. `xfer_window.rs`：非 Navicat 默认主题下 `p.accent` 与 `p.selection_text` 同色导致步骤徽标文字不可见，改为跟随组件主题的 `cx.theme().primary` / `cx.theme().primary_foreground`；
  2. `endpoint_picker.rs`：目标端点标题与单选框之间补充 `.gap(tokens::form::ROW_GAP.rems())`；
  3. `data_transfer/options_dialog.rs`：调整滚动区高度比例至 `0.90`（文件目标预留顶部提示条高度），使默认 `690pt` 窗口下的「表选项」全部复选框与「其他选项」完整落盘且无硬像素字面量。
- 修正后重跑 `snapshot` 复核 `m8-data-transfer-step1-light.png`、`m8-data-transfer-step1-dark.png`、`m8-data-transfer-options-light.png`、`m8-data-transfer-step2-light.png` 与 `m8-data-transfer-step2-dark.png`，浅深色对比度、截断、控件间距与弹窗高度均正常；截图仅保留在本地 `target/snapshots/`，未提交进 git。

## 3. 已知限制与待 CI 闭环项

- 本机运行环境未安装 / 未启动 Docker 守护进程（`DOCKER_UNAVAILABLE`），且未安装 `cargo-deny` 与 `cargo-audit` CLI：
  - `crates/naviduck-transfer/tests/live/data_transfer.rs` 已包含 MySQL 8 / MariaDB 11 / PostgreSQL 16 跨库与跨类型传输测试（受 `NAVIDUCK_LIVE=1` 门控），本机运行 `--test live` 时 SQLite 离线与 SQL 文件回放用例实跑通过、三服务端用例按设计跳过；推送并开启 PR 后由 GitHub Actions `Integration` 与 `Security Audit` 工作流执行完整三库与依赖审计验证。
- `Workspace` 内部新增无外部依赖变动：`Cargo.lock` 仅新增工作区内部 crate 边（`naviduck-util` -> `naviduck-model`，`naviduck-transfer` -> `naviduck-schema`）。

## 4. 验证结果（末次修改后全部重跑）

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式与静态脚本 | `cargo fmt --all -- --check && bash scripts/check-i18n.sh && bash scripts/check-dialect-branches.sh && bash scripts/check-deps.sh && bash scripts/check-raw-px.sh` | **通过**（exit 0；`dependency check passed`、`raw-value check passed`） |
| 全工作区 Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **通过**（exit 0，0 错误） |
| 全工作区测试（沙箱外完整运行） | `env -u CARGO_TARGET_DIR cargo test --workspace --locked` | **通过**（exit 0；**109 套件、754 passed、0 failed、2 ignored**；其中 2 项 ignored 为既有需独立环境开关的 `naviduck-oracle` 与 `naviduck-query::oracle_plan_text` 实库测试；含 `naviduck-transfer --lib` 46 项、`dialogs` 11 项、`fixtures_import` 7 项、`live` 5 项、`xfer_windows` 2 项、`command_catalog` 等全部通过） |
| 浅深色视觉截图与目测 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | **通过**（exit 0）；已逐张查看 `m8-data-transfer-step1-{light,dark}.png`、`m8-data-transfer-options-light.png`、`m8-data-transfer-step2-{light,dark}.png` |
| 三库实库（`NAVIDUCK_LIVE=1`） | `docker info` -> `DOCKER_UNAVAILABLE` | **本机未执行**（Docker 守护进程不可用；SQLite 离线传输及 SQL 回放用例已在 `--workspace` 实跑通过，MySQL/MariaDB/PG 用例已合入 `tests/live/data_transfer.rs` 待 CI `Integration` 验证） |
| 依赖许可证与安全审计 | `cargo deny --all-features check && cargo audit` | **本机未执行**（未安装 `cargo-deny` / `cargo-audit`；`Cargo.lock` 未引入任何新外部第三方 crate） |
