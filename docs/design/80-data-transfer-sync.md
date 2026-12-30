# M8 规格：数据传输、数据同步与结构同步

> **编号说明**：遵循 `<里程碑号>0-<名称>.md` 惯例（`60-import-export.md`、`70-models-er.md`），本文档编号 `80`；M8 的五步「数据字典」向导与共享渲染引擎规格见姊妹篇 [81-data-dictionary.md](81-data-dictionary.md)。

覆盖功能：`F-XFER-001`（数据传输）、`F-XFER-002`（数据同步）、`F-XFER-003`（结构同步）、`F-XFER-004`（数据迁移工具，以迁移工具集收口，见 §1.1）。五步「数据字典」（`F-TOOL-004`）属 M8，规格见 [81-data-dictionary.md](81-data-dictionary.md)。

行为参考（仅本地核对，不复制原文）：`data_transfer.html`、`data_transfer_1.html` ~ `data_transfer_3.html`、`data_sync.html`、`data_sync_1.html` ~ `data_sync_4.html`、`structure_sync.html`、`structure_sync_1.html` ~ `structure_sync_3.html`、`data_migration.html`、`migration.html`、`hot_keys.html`。

尺寸与文案参考（本地 `reference/nib/*.json`、`cargo xtask nib-tree`、`reference/ax/*-menubar.json`、`zh-Hans.lproj/*.strings`）：`DataTransferWindowController`、`DataTransferGeneralModule`、`DataTransferOptionModule`、`DataTransferSummaryModule`、`DataTransferDeploymentModule`、`DataTransferRecordsetGenerator`、`DataTransferSQLPreviewDialog`、`DataSynchronizationWindowController`、`DataSynchronizationOptionModule`、`DataSynchronizationMappingModule`、`DataSynchronizationCompareModule`、`DataSynchronizationDeploymentOptionModule`、`DataSynchronizationMessageLogQuickModule`、`StructureSynchronizationWindowController`、`StructureSynchronizationGeneralModule`、`StructureSynchronizationOptionModule`、`StructureSynchronizationCompareModule`、`StructureSynchronizationDeploymentOptionModule`、`SynchronizationGeneralModule`、`SynchronizationDeploymentScriptModule`、`SynchronizationMessageLogModule`、`SynchronizationSQLEditingPanel`、`SynchronizationCompareProgressWindowController`。中文文案逐条核对自 `DataTransfer*.strings`、`DataSynchronization*.strings`、`StructureSynchronization*.strings`、`Synchronization*.strings`、`Localizable.strings` 与 `Localizable_Misc.strings`；英文标签取 nib `NSCell.NSContents` / `NSTitle`。

关键 nib 事实（写规格前已核对）：

1. `DataSynchronizationGeneralModule` 不存在：数据同步步骤一与结构同步步骤一共用 `SynchronizationGeneralModule`（内部模块 `890×443`），结构与 `StructureSynchronizationGeneralModule` 一致（源/目标卡片 + 中央 `36×36` 交换按钮 + 信息框）。
2. 四个主窗口均为 `NSWindowRect = {816, 690}`，顶部摘要/横幅条高 `72`（`NSCustomView {0,618},{816,72}`），底部操作栏高 `64`，中间步骤内容区为 `{0,64},{816,554}`。默认与最小尺寸（`NSMinSize`）：
   - 数据传输：`816×690`，最小 `655×492`（`NSFrameAutosaveName = NavicatDataTransferAutosave`）。
   - 数据同步：`816×690`，最小 `700×632`（`NavicatDataSyncAutosave`）。
   - 结构同步：`816×690`，最小 `655×593`（`NavicatStructureSyncAutosave`）。
3. `DataTransferDeploymentModule`（`714×535`）是**执行进度页**（标签实测：`对象:`、`已处理记录:`、`已传输记录:`、`错误:`、`时间:`、`消息日志:`），不是步骤二对象选择页；步骤三摘要页是 `DataTransferSummaryModule`（`Summary:` + 4 列表格 + 两个底部复选框）。步骤二「对象列表 + 传输模式明细」由 Navicat 代码动态装配，本文 §5.3 按 `data_transfer_2.html` 与 `Localizable` 文案给出完整布局。
4. 本机 AX 菜单导出确认「工具」菜单实际顺序为：`数据传输…`、`数据生成…`、`数据字典…`、`数据同步…`、`结构同步…`、`命令列界面…`、`服务器监控…`、`在数据库或模式中查找…`、`历史日志`。**没有**「数据迁移工具」或「模式分析」菜单项。
5. nib 中复选框的二进制状态位与运行时默认值不完全一致（Navicat 在代码初始化默认值），因此本文每个选项的默认值均显式写出，并注明依据（帮助页语义 + 安全默认 + nib 布局）；不直接照搬 nib 未归档状态位。

---

## 1. 范围、里程碑调整与非目标

### 1.1 M8 纳入范围与已拍板结论（2026-12-24 用户确认）

| 功能编号 | 功能 | M8 交付与收口方式 | 归属批次 |
| --- | --- | --- | --- |
| `F-XFER-001` | 数据传输 | 三步独立窗口：源/目标（连接或 SQL 文件）与高级选项 → 对象选择与逐表/视图传输模式（字段、记录集、记录集生成器、SQL 预览、传输为表） → 摘要与开始执行；支持跨数据库类型传输与类型映射；配置文件保存/加载；快捷键 `⇧⌘T` | 批次 A |
| `F-XFER-002` | 数据同步 | 四步独立窗口：连接与比较选项（插入/删除/更新） → 表映射（含键映射、字段映射、自动映射）与「比较 & 预览」/「比较 & 部署」 → 数据比较结果（行差异过滤、分页、逐表/逐行/按动作勾选、辅助查看器） → 部署脚本编辑/排序/执行与消息日志；配置文件 | 批次 B |
| `F-XFER-003` | 结构同步 | 三步独立窗口：连接与比较选项（22 项 + 标识符大小写） → 结构比较结果（按操作/按对象类型分组树、子结构差异、并排 DDL 比较、部署脚本） → 部署脚本编辑/排序/执行与消息日志；配置文件 | 批次 C |
| `F-XFER-004` | 数据迁移工具 | **不建独立窗口**（Navicat 无对应窗口/菜单项，`data_migration.html` 为总览帮助页）。以「迁移工具集齐备且入口可达」收口：导入向导、导出向导、转储 SQL 文件、运行 SQL 文件（M6 已完成）+ 数据传输、数据同步、结构同步（M8 批次 A/B/C） | 批次 C 收口 |
| `F-TOOL-004` | 数据字典 | 五步独立窗口：选择数据库/模式 → 选择对象与排序 → 选择模板 → 布局设置与预览 → 输出路径与生成；复用 M7 模板与 HTML 渲染引擎（下沉 `naviduck-schema`） | 批次 D（见 [81-data-dictionary.md](81-data-dictionary.md)） |

已拍板的四项范围与架构结论：

1. **`F-TOOL-003 模式分析` 移出 M8**：`schema_analysis.html` 与 `SchemaAnalysisViewController_mongodb.nib` 证实它仅适用于 MongoDB 集合/视图（抽样文档的字段类型与数据分布可视化、离群值识别，配置文件后缀 `.nsatmongodb`，入口在对象选项卡与数据编辑器工具栏而非「工具」菜单）。目标里程碑改为 `M14 后续（MongoDB 专项）`，同步修改 `01-feature-inventory.md`、`db/mongodb/features.md`、`142-mongodb.md`、`60-import-export.md` 和 `progress.md`。
2. **`F-XFER-004` 不造空壳窗口**：规格、菜单、代码和测试中均不新增「数据迁移工具」向导；`progress.md` 中该功能在批次 C 完成迁移工具集入口核验后标记 `完成`，说明列写明「由导入/导出向导、转储/运行 SQL 文件、数据传输/同步/结构同步共同覆盖（Navicat 无独立窗口）」。
3. **数据库矩阵采用「核心四库 + 能力驱动扩展」**（见 §1.3），生产代码禁止比较 `Dialect::id()`（`scripts/check-dialect-branches.sh` 检查），差异全部走 `DialectFeatures`、`Dialect` 能力方法、`DriverInfo` 标志或 `DefinitionKind`/`ObjectKind` 枚举。
4. **四个多步向导采用独立顶层窗口**（`gpui_kit::open_window`，`816×690`），与 Navicat nib 一致并支持并行任务；窗口内的二级配置弹窗（选项、记录集生成器、SQL 预览、映射编辑、部署选项、编辑脚本）使用所属窗口内的 `window.open_dialog`，且**最多一层子弹窗**（不弹中弹），避免焦点和遮罩叠加问题。

### 1.2 明确非目标（不得提前混入 M8）

- **M9 备份还原与自动运行调度**：不实现 `launchd` 计划、批处理作业编排、邮件通知（`F-AUTO-004/005`）、内置备份/还原（`F-AUTO-001~003`）、数据生成（`F-TOOL-006`，工具菜单 `数据生成…` 留给 M9 添加）。M8 只要求纯流水线与版本化配置文件可被未来 M9 无 GPUI 调用。
- **MongoDB / Redis 关系向导**：Redis（`Family::KeyValue`）与 MongoDB（`Family::Document`）不得进入关系型数据传输、数据同步、结构同步；不实现 MongoDB 集合传输、MongoDB `.js` 目标文件（`data_transfer.html` 提及的 JavaScript 文件目标）与跨类型同步到 MongoDB。上述能力与 `F-TOOL-003` 一并留待 MongoDB 后续专项。
- **结构同步跨异构方言生成迁移 DDL**：例如把 MySQL 表结构直接生成 PostgreSQL `ALTER` 语句。结构同步仅允许同一结构兼容族（见 §3.4）之间比较；跨数据库类型的结构与数据迁移走「数据传输」（`F-XFER-001`）。
- **双向数据合并 / 冲突仲裁**：数据同步严格单向（源 → 目标），不做双向同步，不做最后写入胜出或冲突合并界面。
- **非 SQL 格式作为「数据传输」目标**：M6 的 8 种导出格式（CSV/XLSX/JSON 等）仍归导出向导/结果集导出；数据传输的「文件」目标只输出 `.sql` 脚本。
- **物化视图作为数据传输/数据同步的数据源目标类别**：步骤二对象列表按帮助页列出非系统 `表` 与 `视图`；物化视图（`ObjectKind::MaterializedView`）不进入传输/数据同步列表（可在数据字典中包含）。

### 1.3 数据库支持矩阵（能力驱动、明确拒绝或显式跳过，绝不静默降级）

`table_designer` 指 `DialectFeatures::table_designer`；`structure_sync_compatible` 为本文 §3.4 新增的 `Dialect` 能力方法。

| 数据库 | `Family` | 数据传输（`F-XFER-001`） | 数据同步（`F-XFER-002`） | 结构同步（`F-XFER-003`） | 明确边界与能力门控 |
| --- | --- | --- | --- | --- | --- |
| **MySQL 8 / MariaDB 11** | `Relational` | 支持（同族/跨族、目标文件） | 支持（含 MySQL ↔ MariaDB） | 支持（同族含 MySQL ↔ MariaDB） | 核心 CI 实库验收库。`LOCK TABLES` 与事务互斥自动处理；`REPLACE INTO`、`INSERT IGNORE`、`ON DUPLICATE KEY UPDATE` 原生支持；触发器默认不随批量数据插入执行（高级选项可开） |
| **PostgreSQL 16** | `Relational` | 支持（同族/跨族、目标文件） | 支持 | 支持（PG ↔ PG） | 核心 CI 实库验收库。`has_schemas = true` 显示模式下拉；新建库/模式用 `naviduck_schema::object_design::plan`；`GENERATED ALWAYS` identity 列默认不映射写入；序列比较按 `lists_kind(Sequence, …)` 能力启用 |
| **SQLite** | `Relational` | 支持（同族/跨族、目标文件） | 支持 | 支持（SQLite ↔ SQLite） | 核心本地实库测试库（随 `cargo test -p naviduck-transfer` 离线/本地 SQLite 执行）。结构同步为**相对 Navicat 的增强偏差**（`structure_sync.html` 未列 SQLite），复用 `table_design::plan_with` 表重建引擎；SQLite 重建整表在事务内执行并保留不可回滚提示说明；忽略 `sqlite_*` 系统表与隐式 `rowid` |
| **达梦 DM8** | `Relational` | 受限/支持（按能力） | 支持（按 `read_export_query` + 行写入器能力） | 部分/按能力 | 关系方言 `table_designer` 支持范围内开放；不支持的表选项/例程在日志记录跳过原因。本地实库可选验证（`NAVIDUCK_DM_LIVE` 不强制进 CI），不进核心四库 CI 门禁 |
| **SQL Server** | `Relational` | 受限/支持（按能力） | 支持（按能力） | 部分/按能力 | `top_limit = true`，分页用 `OFFSET … ROWS FETCH NEXT … ROWS ONLY`；无原生 `REPLACE` 时走 `upsert_batch_sql`/`KeyProbe` 回退；不支持对象显式跳过日志 |
| **Oracle** | `Relational` | 受限/支持（按能力） | 受限/支持（注意 LOB 与取消限制） | **禁用** | `table_designer = false`（`145-oracle-integration.md` 首版暂缓表设计器），因此「比较」禁用并在界面显示原因「当前数据库不支持表结构设计迁移（Oracle 设计器待后续开放）」；数据同步跨 Oracle 写回按 `Dialect` 字面量能力执行，超过 `max_blob_literal_bytes` 的单字面量不截断、明确报错；`cancel_handle = None` 时「停止」仅在语句边界生效并在日志明确提示；结构同步不通过 `definition_family()` 判断兼容族（Oracle 返回 `None`），统一走 §3.4 新方法 |
| **Redis** | `KeyValue` | **禁用/拒绝** | **禁用/拒绝** | **禁用/拒绝** | 连接下拉仅列出 `Family::Relational` 连接；若配置文件引用 Redis 连接则报错拒绝加载该端点 |
| **MongoDB** | `Document` | **禁用/拒绝** | **禁用/拒绝** | **禁用/拒绝** | 同上；不进关系型 SQL 向导 |

---

## 2. 分批交付计划（规格 PR 合入后执行）

每个代码批次从最新 `main` 切分支并单独提 PR 到 `main`，规格文档和代码分开提交/分开 PR。所有批次共享本文同一套窗口骨架、配置存储、会话与部署脚本面板，因此必须严格 **A → B → C → D** 顺序合入（避免并行修改 `tokens.rs`、`transfer.yml`、`profile.rs`、`menus.rs` 造成冲突）。若后续需要并行开发 B 与 C，只允许在独立 worktree 开发并在各自合入前 rebase 最新 `main`。

### 2.1 批次 A：公共底座 + 数据传输（`F-XFER-001`）

- **分支建议**：`m8-batch-a-transfer`。
- **公共底座（后续批次直接复用）**：
  - `naviduck-app-state::actions` 四个 typed Action（`OpenDataTransfer`、`OpenDataSync`、`OpenStructureSync`、`OpenDataDictionary`，本批定义全部四个，外壳按批次接通已交付动作；主菜单项在对应批次才加入，未实现菜单不提前出现占位）。
  - `naviduck-transfer` 独立窗口打开器与窗口生命周期管理（`ui/xfer_window.rs`）：`TitleBar` 自定义标题栏（显示图标 + 窗口标题 + 当前步骤名）、`72pt` 顶部摘要横幅（源/目标徽标与名称、中间交换箭头或当前步骤说明）、步骤内容区（`min_h_0`）、`64pt` 底部操作栏（左侧配置文件控件/步骤辅助控件，右侧主操作按钮）、`window.on_window_should_close` 运行中关闭确认守卫、`cx.on_release` 会话清理。
  - 端点选择器 `ui/endpoint_picker.rs`（源卡片 + 目标卡片 + 交换按钮 + 连接/库/模式下拉 + 信息框，供数据传输、数据同步、结构同步三处复用；数据同步与结构同步步骤一禁用「文件」页签）。
  - `profile.rs` 扩展：`ProfileSubdir` 新增四个子目录、`TransferProfile` 新增四个变体（见 §3.6），提供通用 `save_profile_in` / `load_profile_in` / `list_profiles_in` 以及「从任意路径打开 / 另存到任意路径」辅助函数（JSON UTF-8、原子写）。
  - `naviduck-db` 的 `Relational::read_export_query`（六关系驱动实现，返回列元数据 `ExportColumn` + 无损 `ExportValue` 行，见 §3.3）。
  - `Dialect` 新增能力方法（`fetch_page_clause`、`replace_batch_sql`、`identity_values_override_sql`、`lock_table_sql`/`unlock_tables_sql`、`insert_delayed_supported` 用 `DialectFeatures::supports_insert_delayed` 表达，见 §3.4）。
  - `naviduck-util::type_map` 跨方言类型映射纯函数（§5.5）。
  - 共享部署脚本视图与执行面板 `ui/deploy_panel.rs` + 纯执行器 `pipeline/deploy.rs`（部署脚本选项卡、工具栏按钮组、执行进度/暂停/继续/停止、消息日志页、运行统计行），批次 A 先支撑「目标为连接的数据传输内部执行」，批次 B/C 直接挂到部署脚本页（数据传输对外主流程按 Navicat 是消息日志进度视图；共享执行器复用，视图保留各自 Navicat 布局）。
  - 共用行写入器 `pipeline/row_writer.rs`：从 `pipeline/import.rs` 抽取通用批量插入、`insert_ignore`、`upsert`、`replace`、`KeyProbe` 事务内逐行探测、`UPDATE`/`DELETE` 语句生成与 `exec_with_guard`，保持 M6 导入向导全部测试断言不变（纯重构）。
- **数据传输自身**：`pipeline/transfer.rs`、`pipeline/recordset.rs`（记录集 SQL、记录集生成器区间切分与校验）、`ui/data_transfer/`（步骤一~三、高级选项弹窗、步骤二传输模式明细面板、记录集生成器弹窗、SQL 预览弹窗、摘要页、进度日志页）；Tools 菜单新增「数据传输…」与快捷键 `⇧⌘T`、命令目录注册、导航器右键入口与拖表到目标库的入口（见 §4.5）。

### 2.2 批次 B：数据同步（`F-XFER-002`）

- **分支建议**：`m8-batch-b-data-sync`。
- **内容**：`pipeline/data_sync.rs`（映射解析、键有序流式归并比较、规范值比较 `value_cmp`、差异统计与预览缓存、按勾选集合生成部署语句）、`ui/data_sync/`（步骤一、比较选项弹窗 `544×165`、步骤二表/键/字段映射与映射编辑子弹窗、比较进度弹窗 `480×177`、步骤三行差异对比与过滤/分页/辅助查看器、步骤四部署脚本 + 部署选项 `544×181` + 消息日志 + 编辑脚本 `754×561`）。
- **依赖**：批次 A 的窗口骨架、端点选择器、配置文件子目录、`read_export_query`、`row_writer`、`pipeline/deploy.rs`、部署脚本工具栏/编辑排序弹窗。
- **外壳**：Tools 菜单在「数据字典…」（D 批次加入）前按 Navicat 顺序插入「数据同步…」的位置由菜单排序常量保证——为免菜单顺序在 B/C/D 间反复搬动，菜单构建按固定顺序列出已实现项：`数据传输…` → `数据字典…`（D 后显示）→ `数据同步…`（B 后显示）→ `结构同步…`（C 后显示），然后分隔线接 M6 之前的现有工具菜单项。B 合入时顺序为「数据传输…、数据同步…」位于分隔线前，符合相对顺序。

### 2.3 批次 C：结构同步（`F-XFER-003`）与 `F-XFER-004` 收口

- **分支建议**：`m8-batch-c-structure-sync`。
- **内容**：`naviduck-schema/src/schema_diff.rs`（实时结构快照加载、纯差异计算、子项差异 `SubItemDiff`、DDL 归一化、FK 拓扑部署顺序与部署语句生成，纯逻辑不依赖 GPUI）、`naviduck-sql` 或 `naviduck-schema` 的纯例程类型判别 `routine_definition_kind`（用 `span::spans`，不写新扫描器）、`naviduck-util::text_diff`（纯对齐行级 LCS/Myers 差异）、`ui/structure_sync/`（步骤一、比较选项 `660×590`、比较进度 `480×177`、步骤二结果树 + `DDL 比较`/`部署脚本` 双页签 + 分组下拉 + 右键菜单、步骤三部署页 + 部署选项 `544×145`）。
- **收口 `F-XFER-004`**：在本批 headless UI 测试中核验「工具」菜单已含数据传输…、数据同步…、结构同步…，且导入/导出向导、转储 SQL、运行 SQL 入口（菜单/导航器右键/命令目录）全部存在且命令目录 `command_catalog` 测试通过；在 `progress.md` 与本文验收清单将 `F-XFER-004` 标为 `完成`（若 `F-XFER-001~003` 有已知未关偏差，同步在 `F-XFER-004` 说明中引用）。

### 2.4 批次 D：数据字典（`F-TOOL-004`）

按 [81-data-dictionary.md](81-data-dictionary.md) 实施（分支建议 `m8-batch-d-data-dictionary`）。完成后 M8 里程碑验收项全部勾选，Tools 菜单顺序完整对齐 AX 导出（仅缺 M9 的「数据生成…」）。

---

## 3. 架构、驱动与 SQL 能力层

### 3.1 Crate 职责与依赖方向

严格遵守 `00-overview.md` §4.1 与 `AGENTS.md`：**feature crate 之间不得互相依赖**（唯一既有例外是 `naviduck-query → naviduck-grid`）。`naviduck-transfer` 绝不依赖 `naviduck-er`、`naviduck-grid`、`naviduck-query`、`naviduck-designer`。

- **`naviduck-model`（无 GPUI）**
  - `src/transfer.rs` 新增 M8 配置文件纯数据结构与 `ExportQueryPage`（§3.3、§3.6）。只依赖 `serde`/`serde_json` 与基础类型，不引用 `naviduck-schema` 或 `naviduck-sql` 的类型；比较选项的结构化表示在 `model` 中定义（纯 `bool`/`String`/`Option` 字段），运行时引擎做 `&options` 借用，无需类型转换层。
  - `TransferProfile` 增加 4 个变体，`version()` 同步覆盖 4 个变体（match 穷尽编译器强制检查）。
- **`naviduck-sql`（无 GPUI）**
  - `DialectFeatures` 新增字段 `supports_insert_delayed: bool`（默认 `false`；当前内置方言全部保持 `false`，原因见 §5.2 延迟插入选项说明）。
  - `Dialect` 新增能力方法：`fetch_page_clause`、`replace_batch_sql`、`identity_values_override_sql`、`lock_table_sql`、`unlock_tables_sql`、`structure_sync_key`/`structure_sync_compatible`（§3.4）。默认实现完备，不允许新增任何 `dialect.id()` 比较。
  - 纯例程判别函数 `routine_definition_kind(ddl: &str, lex: Lex) -> DefinitionKind`（放 `src/definition.rs`，逻辑等价于 `naviduck-er` 的 `classify_routine_kind` 但返回 `DefinitionKind::{Procedure, Function}`：跳过注释，扫到首个 `OpenParen` 停止，词 `PROCEDURE` → `Procedure`，词 `FUNCTION` → `Function`，否则默认 `Function`）。`naviduck-er` 不在本批强制改写；如顺手让 `naviduck-er` 调用同一函数，须保持 `er` 原测试不变。
- **`naviduck-db`（无 GPUI）**
  - `Relational` 新增 `read_export_query`（§3.3）。
  - 不改变既有 `read_export_batch` 签名与行为；驱动内部把「执行 SQL 并转 `ExportValue` 行」的私有函数复用给两个 trait 方法，避免两套字节/精度转换逻辑漂移。
- **`naviduck-util`（无 GPUI，只依赖 `naviduck-sql` + 现有纯依赖，不新增 `naviduck-model` 依赖）**
  - `src/type_map.rs`（跨方言类型映射，输入源类型字符串、`source_dialect`/`target_dialect` 的 `column_types()`、`default_column_type()`、`TypeArgs` 和 `crate::sql_type::type_kind`，输出目标类型定义片段与警告码）。类型名分类直接复用 `sql_type::type_kind` / `temporal_kind` / `choices`，不另写类型猜测正则。
  - `src/text_diff.rs`（批次 C，纯对齐行级差异：`compute_line_diff(left: &str, right: &str) -> Vec<AlignedLine>`，使用标准库实现 Myers 或 LCS 最短编辑序列，超长文件设行数上限保护如两侧各 `50,000` 行、超出回退按行号对齐，测试覆盖增/删/改/移动块与中文行）。不引入新外部 crate。
- **`naviduck-schema`（无 GPUI，受 `scripts/check-deps.sh` 检查）**
  - 新增 `src/schema_diff.rs`（批次 C，§7.3）。复用本 crate 的 `table_design::{self, TableDesign, TableSnapshot, load}` 与 `object_design::plan`、`naviduck_db::{Relational, DbResult}`、`naviduck_sql::Dialect` 能力方法、`naviduck_model::transfer` 中的比较选项纯数据结构。
  - 本 crate `Cargo.toml` 现有 `jiff`/`serde`/`serde_json`/`naviduck-db`/`naviduck-model`/`naviduck-sql` 足够支撑 `schema_diff`（如 `schema_diff` 需要生成稳定字符串 ID 直接用字符串哈希或拼接键，不新增 `uuid` 依赖；批次 D 字典下沉所需依赖在 81 规格列出）。
- **`naviduck-transfer`（feature crate）**
  - **纯逻辑子模块**（延续 `60-import-export.md` §3.1 铁律：`pipeline/*`、`codec/*`、`profile.rs` 内部**禁止 `use gpui_kit` 与 `naviduck_app_state`**）：
    - `pipeline/recordset.rs`：单表/视图 `SELECT` 构造、记录集过滤条件拼接、键集（keyset）分页、记录集生成器区间切分与校验、`SQL 预览`语句列表生成。
    - `pipeline/type_map_ddl.rs`：源 `TableDesign`/`ColumnInfo` + `type_map` → 目标 `TableDesign`（同族 `create_sql` 路径）或 `ImportColumnDef`（跨族/目标 `table_designer=false` 路径 `create_table_sql`），按 `TransferAdvancedOptions` 裁剪约束/索引/注释/选项，返回 `(ddl_statements, deferred_fk_statements, warnings)`。
    - `pipeline/row_writer.rs`：从 `pipeline/import.rs` 抽出的批量插入/Upsert/Ignore/Replace/Update/Delete SQL 与执行辅助，支持 `max_statement_bytes` 拆批（单语句字节数含 `;` 不超限；超单行上限回退普通单行 INSERT 语义，不截断值）。
    - `pipeline/transfer.rs`：数据传输流水线 `run_data_transfer(config, source_session, target_session_or_file_sink, cancel, cancel_slot, pause, on_event) -> TransferReport`。
    - `pipeline/value_cmp.rs`（批次 B）：`ExportValue` 规范比较 `canonical_eq(left, right, col_kind_hint)` 与键元组 `KeyTuple` 排序/比较（保证跨类型 `Int(1)` 与 `Numeric("1.00")`、布尔文本 `1/true` 等按规则相等）。
    - `pipeline/data_sync.rs`（批次 B）：映射校验、键有序归并比较 `compare_tables`、有界预览缓存与按键排除集、部署语句生成 `build_sync_deploy_statements`。
    - `pipeline/deploy.rs`（批次 A 建立）：通用有序 SQL 脚本执行器 `run_deploy_script`（事务、保存点隔离、多查询批次、遇错继续、消息日志开关、暂停边界、取消与 `outcome_unknown` 立即中止）。
    - `profile.rs` 扩展（§3.6）。
  - **GPUI 子模块**（全部在 `src/ui/` 下）：
    - 共享：`xfer_window.rs`（独立窗口壳与打开器）、`endpoint_picker.rs`、`deploy_panel.rs`、`script_edit_dialog.rs`（`SynchronizationSQLEditingPanel`）、`compare_progress.rs`（`SynchronizationCompareProgressWindowController` 模态进度，可在窗口内以 `open_dialog` 呈现）、`ddl_diff_view.rs`（批次 C，并排对齐行渲染）。
    - 功能子目录：`ui/data_transfer/`（批次 A）、`ui/data_sync/`（批次 B）、`ui/structure_sync/`（批次 C）、`ui/data_dictionary/`（批次 D，见 81）。
    - 每个子目录文件超 `1000` 行前按步骤/弹窗拆分（沿用 A-07 主文件 < 1000 行约束），严禁把状态堆进单个 god object。
- **`naviduck-app-state`**：`actions.rs` 新增 4 个 Action（见 §4.3），不在此存放具体传输状态机。
- **外壳 `crates/naviduck`**：
  - `main_window.rs` 对 4 个 `Open*` Action 挂 `.on_action`（主窗口内触发时 `cx.stop_propagation()` 并调 `naviduck_transfer` 打开器）。
  - `lib.rs` `register_app_actions` 额外注册全局 `cx.on_action` 兜底（处理命令面板/全局快捷键或直接 `cx.dispatch_action` 到 app 的情形；内部同样先 `cx.stop_propagation()` 再调打开器，确保任意路径只触发一次）。
  - `lib.rs` 新增辅助函数 `pub fn dispatch_in_main_window(action: Box<dyn gpui_kit::Action>, cx: &mut App)`：查找 `ForegroundMain` 中的主窗口 `AnyWindowHandle` 且 `cx.windows().contains(&h)` 时，`h.update(cx, |_, w, _| w.activate_window())` 并在 `cx.defer` 中 `window.dispatch_action(action, cx)`（遵循 `present_main_window` 对窗口槽位借用的保护）；若主窗口未开，先 `present_main_window(cx)` 再 `cx.defer` 重试派发。
  - `M8Window` 根视图对 `OpenConnectionId` 和 `OpenQueryDraft` 挂局部 `.on_action`：先 `cx.stop_propagation()`，再调 `dispatch_in_main_window` 转交主窗口（避免在独立窗口内创建无人管理的查询编辑器，或点了「打开连接」没反应）。
  - `menus.rs`：`bind_keys` 加 `KeyBinding::new("shift-cmd-t", OpenDataTransfer::default(), None)`；Tools 菜单按 §2 顺序插入已实现项；`menu_catalog.rs` 注册命令目录项（见 §4.4）。

### 3.2 专用会话模型与并发安全

所有长任务（加载端点目录、拉取记录集、比较、执行传输/同步/结构部署）都**不使用**导航器的共享主会话或 `Sessions::run_rel` 的元数据会话（避免阻塞对象树、污染 `search_path`/`USE` 或干扰打开中的事务），统一使用调用方自持的独立会话：

1. **获取会话**：端点连接必须已处于 `ConnState::Open`（若用户在下拉选中未打开连接，见 §5.1 自动打开流程）；确认 `Sessions::global(cx).read(cx).state(&conn_id).is_open()` 后，通过 `Sessions::global(cx).read(cx).new_session(&conn_id, database_opt)` 返回的 `JoinHandle` 在 `cx.spawn` 中 `await` 取得 `Box<dyn Session>`，包装成 `SharedSession`（`Arc<tokio::sync::Mutex<Option<Box<dyn Session>>>>`）存入窗口/任务状态。
   - 源与目标**即使属于同一个 `connection_id` 也各自持有独立的 `SharedSession`**（例如同库复制表时读写互不阻塞；数据同步同源同目标被拒绝，跨库同服务器时源读会话与目标写会话也分开）。
   - 每次任务运行新建（或复用但校验 `generation`）会话后，用 `naviduck_session::sessions::prepare_database`（若 `prepare_database_sql` 存在）或 `Dialect::set_search_path_sql(schema)` 设置上下文；所有 `Scope` 的表名 SQL 一律经 `dialect.qualified(scope, table)` 限定，不依赖裸 `search_path` 猜测。
2. **运行期后台执行**：流水线在 `naviduck_db::runtime` 上执行（参照 M6 `dump_sql_file` / `run_export_wizard`：`sessions::run_on(shared, |rel| async move { ... }.boxed()).await`），UI 经 `cx.spawn` 等待 `oneshot`/`JoinHandle` 结果或 mpsc channel 事件，所有 UI 更新在 `cx.update` / entity update 内完成并校验**任务代号 `run_id`**（窗口发起新一轮比较/传输时 `run_id += 1`，过期事件直接丢弃）。
3. **取消与连接代际**：
   - 任务开始记录 `(connection_id, Sessions::generation(conn_id))` 和 `cancel_slot`（来自 `sessions::session_cancel_handle(&shared)`）。点「停止」或「取消比较」：先置 `cancel: Arc<AtomicBool> = true`，再调用 `cancel_handle` 触发取消（与 M6 `cancel_slot` 用法一致）；若驱动 `cancel_handle()` 为 `None`（如 Oracle 首版），不阻塞 UI 等待，立即更新按钮状态为「正在停止…」并在日志打印「当前驱动不支持即时取消，将在当前语句结束后停止」（文案 en/zh 双语）。
   - 窗口 `cx.observe` 订阅 `Sessions`：若某任务关联连接的 `generation` 发生变化（用户手动关闭连接、重开连接、切换配置文件重连），立即触发取消并将会话 `take()` 关闭，报告 `fatal_error = connection_reset`，绝不向重连后的新会话继续未完成的写事务。
   - 释放：窗口关闭或流水线结束时 `let raw = session.lock().await.take()`，若有则 `let _ = raw.close().await`（后台任务内执行，不占 UI 线程）。
4. **错误分类（不可重放规则）**：任何写入（DDL/DML）返回的错误若 `DbError::is_session_lost()` 或 `is_outcome_unknown()` 为真，**立即中止整个任务**（忽略 `continue_on_error`），`report.outcome_unknown = true`，保留原始错误码/消息到消息日志与完成横幅，绝不自动重连重放。只有明确的语句级约束/语法/数据错误（非断连、非结果未知）在 `continue_on_error = true` 时记入错误并继续下一条。

### 3.3 无损查询接口 `Relational::read_export_query`

M6 的 `read_export_batch(scope, table, order_by, limit, offset)` 只能整表 `SELECT *` 分页，无法支持数据传输的自定义字段/过滤记录集/视图传输，也不满足数据同步的自定义键列排序与投影。新增接口：

```rust
// In naviduck-model/src/transfer.rs (pure data, serde derives optional but included for consistency)
pub struct ExportQueryPage {
    pub columns: Vec<ExportColumn>,
    pub rows: Vec<Vec<ExportValue>>,
}

// In naviduck-db/src/driver.rs on trait Relational
fn read_export_query<'a>(
    &'a mut self,
    sql: &'a str,
) -> BoxFuture<'a, DbResult<ExportQueryPage>>;
```

- **契约**：
  - `sql` 由调用方（`pipeline/recordset.rs` 纯函数）用目标会话方言拼好完整 `SELECT ... [WHERE ...] ORDER BY ... <fetch_page_clause>`，驱动**原样执行一次**，不包外层子查询、不二次分页、不改写 `ORDER BY`。
  - 返回无损 `ExportValue`：`Bytes` 保留原始字节（绝不产生 `"(BLOB) N bytes"` 占位串）、`Int(i64)`/`Numeric(String)` 保精度/`Bool`/`Null`/`Text`；`columns` 与 `rows` 列序严格一致，`ExportColumn.sql_type` 填驱动可得的 SQL 类型名（视图传输为表推导列类型时使用）。
  - 默认 trait 方法提供基于 `self.execute(sql)` 的回退（把 `ResultSet` 文本包成 `ExportValue::Text` 并生成 `ExportColumn { name, sql_type: None, kind: ... }`），仅供测试替身/未覆盖驱动兜底；**六个内置关系驱动（`naviduck-mysql`、`naviduck-postgres`、`naviduck-sqlite`、`naviduck-dameng`、`naviduck-mssql`、`naviduck-oracle`）必须全部 override**，复用各自 `read_export_batch` 的行转换函数（MySQL `query_export` 与 `col_meta`、PG `prepare` 取列类型 + 单次执行 + `pg_text_to_export_value`、SQLite `read_export_rows` + `stmt.column_names()`/`type` 映射、其余驱动参照各自 `read_export_batch` 实现），保持 `logged` SQL 日志、读取超时（MySQL `read_timeout`）与断连判定逻辑一致。
  - 所有查询均为只读 `SELECT`；`pipeline/recordset.rs` 对自定义过滤表达式只做拼接（用户输入的 `WHERE` 片段原样作为过滤表达式，由目标/源数据库校验语法，与 M6/M2 文本模式 WHERE 一致），不尝试把过滤串当多语句执行——生成 SQL 前用 `naviduck_sql::span::spans(filter, dialect.lex())` 校验**不含分号语句终止后的第二条语句**（允许末尾单个 `;`？统一要求过滤片段不含任何顶层分号，含顶层 `;` 时在输入框下方报错「筛选表达式只能是一条 WHERE 条件，不能包含多条语句」；参数占位符 `[$name]` 在记录集 SQL 中不支持，界面明确提示不支持 `[$]` 查询参数，原样由服务器报错或提前校验拒绝）。

### 3.4 新增 `Dialect` / `DialectFeatures` 能力（禁止产品 ID 分支）

| 名称 | 签名（示意） | 默认实现 | 覆盖要求 |
| --- | --- | --- | --- |
| `supports_insert_delayed`（`DialectFeatures` 字段） | `bool` | `false` | 全部内置方言保持 `false`（MySQL 8 与 MariaDB 10.4+ 均已不支持/废弃 `INSERT DELAYED`，开启会产生语法错误）。选项弹窗中该项恒禁用并显示原因 |
| `fetch_page_clause` | `fn fetch_page_clause(&self, limit: u64, offset: u64) -> String`（返回值不含前导空格） | 用 `self.limit_offset_sql(Some(limit), Some(offset))`（`Some(s)` 直接返回；`None` 时退回 `self.fetch_first` 分支） | `top_limit = true`（MSSQL）：`OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY`；`fetch_first = true`：同上 `OFFSET ... ROWS FETCH NEXT ... ROWS ONLY`（Oracle 12c+ / 23ai 支持）；其余方言：`LIMIT {limit} OFFSET {offset}`。要求调用 SQL 必有 `ORDER BY`（M8 所有分页查询强制带确定 `ORDER BY`）。各方言 crate 单测断言输出片段 |
| `replace_batch_sql` | `fn replace_batch_sql(&self, scope: &Scope, table: &str, columns: &[String], key_columns: &[String], value_tuples: &[Vec<String>]) -> Option<String>` | 委托 `self.upsert_batch_sql(...)`（`KeyProbe` 策略自然返回 `None`） | MySQL/MariaDB 覆盖为 `REPLACE INTO {qualified} ({cols}) VALUES {tuples}`；SQLite 可覆盖为 `INSERT OR REPLACE INTO ...`（或沿用默认 upsert，二者语义在 SQLite 主键冲突时等价，选默认 upsert 亦可，规格记录默认 upsert 以保持事务内更新行为一致，避免 SQLite `REPLACE` 删除触发器副作用）；PG 用默认 `ON CONFLICT (...) DO UPDATE`；返回 `None` 时走 `row_writer` 的 `KeyProbe` 事务回退 |
| `identity_values_override_sql` | `fn identity_values_override_sql(&self) -> Option<&'static str>` | `None` | PostgreSQL 返回 `Some("OVERRIDING SYSTEM VALUE")`（拼在 `INSERT INTO t (cols)` 之后、`VALUES` 之前）；仅当用户显式把值映射进 identity 列时使用；默认字段映射不选目标 identity/生成列 |
| `lock_table_sql` / `unlock_tables_sql` | `fn lock_table_sql(&self, qualified: &str, write: bool) -> Option<String>`；`fn unlock_tables_sql(&self) -> Option<&'static str>` | 均返回 `None` | MySQL/MariaDB 覆盖：`lock_table_sql` → `LOCK TABLES {qualified} READ`（`write=false`）或 `WRITE`（`write=true`）；`unlock_tables_sql` → `Some("UNLOCK TABLES")`。其他方言返回 `None` → 锁定源表/锁定目标表复选框禁用并附原因 |
| `structure_sync_key` / `structure_sync_compatible` | `fn structure_sync_key(&self) -> Option<&'static str>`；`fn structure_sync_compatible(&self, other: &dyn Dialect) -> bool` | `structure_sync_key` 默认 `None`；`structure_sync_compatible` 默认 `self.structure_sync_key().zip(other.structure_sync_key()).is_some_and(|(a, b)| a == b)` | 各关系方言返回稳定族字符串：MySQL 与 MariaDB 均返回 `Some("mysql")`，PG `Some("postgres")`，SQLite `Some("sqlite")`，DM8 `Some("dameng")`，MSSQL `Some("mssql")`，Oracle `Some("oracle")`（虽然 Oracle 结构同步因 `table_designer=false` 在入口禁用，key 仍正确实现以备将来开启）。**不比较 `Dialect::id()`**，也不依赖 `definition_family()`（其无 Oracle 变体） |

### 3.5 原子写与文件输出约定

- 目标为 `.sql` 文件（数据传输「文件」目标）或字典 HTML 文件时，统一采用同目录临时文件 + 原子替换：参照 M6 `io.rs` 的 `EncodedSink`/`open_text_export_sink` 原子写实现（内部写 `<filename>.tmp-<pid>`，写完 flush/关闭成功后再 `rename` 到目标路径；任何错误或取消清理临时文件，已存在的旧目标文件保持不变）。
- 文本编码复用 `crate::encoding::{TextEncoding, EncodedWriter}`（支持 UTF-8、UTF-8 BOM、UTF-16LE/BE、GB18030、GBK、Big5、Shift_JIS、EUC-KR、ISO-8859-1、Windows-1252，与 M6 导出向导一致；不可映射字符严格报错或按 M6 `EncodedWriter` 规则处理——沿用 M6 严格模式，不静默替换汉字为 `?`）。
- SQL 文件头部按目标 SQL 方言输出 `Dialect::dump_prologue_sql(false)`（若需要）或 `SET NAMES`/`search_path` 语句（仅当 `prepare_database_sql`/`session_context_sql` 适用且目标是独立回放文件时：输出 `USE`/`SET search_path` 由 `Dialect` 能力方法生成，跨库 SQL 文件回放仍需用户先建好目标库；文件开头注释写明生成时间与源对象，注释不含中文硬编码在生产源码里，运行时由 i18n 文案传入）。

### 3.6 配置文件存储与迁移（为 M9 自动运行预留）

沿用 M6 `profile.rs` 的目录惯例 `profile_dir_in(root, connection_id)`（即 `<config_dir>/profiles/<conn_id>/.transfer/<subdir>/<encode_segment(name)>.json`）和 `TransferProfile`（`#[serde(tag = "kind", rename_all = "snake_case")]`，`version: u32`）：

| `ProfileSubdir` 变体 | `folder_name()` | `TransferProfile` 变体（serde `kind`） | 存放目录所属连接 |
| --- | --- | --- | --- |
| `DataTransfer` | `"data-transfer"` | `DataTransfer { version, data: DataTransferProfileData }` → `"data_transfer"` | 源连接的 `connection_id`（源缺失时不允许保存，提示先选源连接） |
| `DataSync` | `"data-sync"` | `DataSync { version, data: DataSyncProfileData }` → `"data_sync"` | 源连接 `connection_id` |
| `StructureSync` | `"structure-sync"` | `StructureSync { version, data: StructureSyncProfileData }` → `"structure_sync"` | 源连接 `connection_id` |
| `DataDictionary`（批次 D） | `"data-dictionary"` | `DataDictionary { version, data: DataDictionaryWizardProfileData }` → `"data_dictionary"` | 第 1 步首个选择项的连接 `connection_id` |

- **版本**：沿用 `TransferProfile::CURRENT_VERSION = 1`。读取时 `version == 0` 或 `version > CURRENT_VERSION` 拒绝加载并显示明确错误，**绝不写回原文件**；未知 `kind` 或 JSON 损坏报错保留原文件。M6 已有 `export`/`import` 变体与旧文件读写完全不变（`profile.rs` 既有单测不改断言全过）。
- **凭据零落盘**：所有 M8 profile 只存 `connection_id`、对象名、映射、选项和输出路径，**不存密码、SSH 私钥口令或临时 token**。
- **通用读写辅助**：除针对具体 `TransferProfile` 变体的类型化包装外，`profile.rs` 提供内部通用函数 `save_profile_variant_in(root, conn_id, subdir, name, variant)`（校验 `name.trim()` 非空、`version = CURRENT_VERSION`、serde 编码、`naviduck_model::paths::write_atomic`）和 `load_profile_variant_in(...)`（校验 `subdir`/`kind` 匹配与版本上限），以及 `save_profile_to_path(path, &profile)` / `load_profile_from_path_any(&path)`（供「另存为到文件 / 从文件打开配置文件」任意路径 `.json` 读写，写前检查父目录存在，原子写）。
- **加载时引用校验与降级显示**：
  - 端点 `connection_id` 在 `ConnectionStore` 中不存在（连接已删除）→ 端点显示红色警告横幅 `配置引用的连接已不存在：<原连接名快照>`，连接下拉显示空/缺失占位，用户可手动重选另一连接；其余选项（对象勾选、字段映射、过滤条件、高级选项）保留不丢，但若按名称匹配对象失败则列出「源库已不存在的对象」清单并不勾选这些缺失项（`Explicit` 模式下剔除缺失对象并给出警告计数，用户确认后才开始）。
  - 目标 SQL 文件路径或配置文件中 `format_id` 等字段不适用于当前上下文时，按 M6 「缺失插件格式不静默回退 CSV」同款原则：若配置引用了未知目标方言（`target_dialect_key` 无法匹配驱动/方言注册表）则禁止开始并提示原因，绝不悄悄改用源方言冒充自定义目标。
- **窗口内配置文件 UI（与四个向导共用组件 `ProfileBar`）**：
  - 左下「加载配置文件」按钮（`96pt` 宽）：点击弹出下拉/菜单列出当前 `<源连接或当前目录约定>` 下的配置文件名（按不区分大小写字母排序，复用 `list_profiles`）；列表末尾分隔线 + `从文件打开…`（`cx.prompt_for_paths` 选 `.json`）。
    - 窗口刚打开未选源连接时，「加载配置文件」按钮点击后先提示先选择源连接（或允许浏览所有连接目录下的 `.transfer/<subdir>/` 聚合列表——为简单可预测，M8 首版「加载配置文件」下拉列出**所有已保存关系型连接目录**下对应 `<subdir>` 的配置文件并标注来源连接名？跨目录聚合需要遍历 `profiles/*/.transfer/...`，`naviduck-model` 可安全只读遍历。**采用聚合列表**：列出配置目录下所有连接的 `<subdir>` 配置文件，显示 `<配置名> — <所属连接名>`，用户无需先选对连接就能加载任意已存配置！加载后自动把源连接设为配置所属 `connection_id`（若配置文件内源连接 ID 存在），目标连接同样自动填上。这比 M6 单连接列表更适合跨连接同步工具，规格明确写出并配单测覆盖 `list_all_profiles_of_kind`）。
  - 左下「保存配置文件」菜单（按钮或下拉）：三项 `保存`（若当前会话已关联 profile 路径则原子覆盖；否则弹出命名输入对话框写入对应源连接目录）、`另存为…`（命名输入对话框，名称留空显示错误 `空白的配置文件名称无效。`（`Localizable_Misc` 原句），重名询问是否替换）、`另存到文件…`（`cx.prompt_for_new_path` 选择 `.json` 路径导出）。加载成功 toast/行内提示 `已加载配置文件`；保存成功显示配置名。

---

## 4. 公共窗口壳、入口、命令与 i18n

### 4.1 独立窗口壳与生命周期

- **打开函数**（`naviduck-transfer` 导出，由外壳 action handler 调用）：
  - `pub fn open_data_transfer_window(action: OpenDataTransfer, cx: &mut App)`
  - `pub fn open_data_sync_window(action: OpenDataSync, cx: &mut App)`（批次 B）
  - `pub fn open_structure_sync_window(action: OpenStructureSync, cx: &mut App)`（批次 C）
  - `pub fn open_data_dictionary_window(action: OpenDataDictionary, cx: &mut App)`（批次 D，见 81）
- **防重入守卫（AGENTS.md 异步 `open_window` 规则）**：在 `naviduck-app-state` 或 `naviduck-transfer` 的 GPUI 全局单例 `XferWindowRegistry`（`HashMap<XferToolKind, usize>` 在途计数 + `Vec<WeakWindowHandle>` 已开窗口弱引用）实现：
  - 同一 `cx.on_action` 同步执行期间重入直接忽略（`opening_in_flight` bool 守卫：从发起 `gpui_kit::open_window` 到 `await` 完成期间，来自**同一窗口/同一预填 key** 的重复触发忽略；预填 key = `(ToolKind, prefill_scope_key, objects_key)`，菜单空预填 key 的 `in_flight` 防止连点菜单连开两个空白窗）。`await` 返回后清除 `in_flight`，允许用户之后有意再开一个并行窗口（不同预填参数在在途期间也可各自打开）。
  - `gpui_kit::open_window` 结果用 `cx.spawn(async move |cx| ...)` 等待；`Ok((handle, entity))` 时把弱引用加入 `XferWindowRegistry` 并从视图 `cx.on_release` 清理；`Err(err)` 记录 `tracing::warn!` 并给前台窗口发错误通知（若主窗口存在）。
- **WindowOptions 与标题栏**：
  - `WindowOptions { window_bounds: Some(WindowBounds::Windowed(gpui_kit::Bounds::centered(None, tokens::window_size(W, H), cx))), window_min_size: Some(tokens::window_size(MIN_W, MIN_H)), ..TitleBar::window_options() }`。
  - 在视图 `new` / `render` 中调用 `window.set_window_title(&title)`（macOS 系统 Window 菜单与 AX 可读），自绘标题栏用 `TitleBar::new().child(...)` 显示 `lucide` 图标 + `title`（`truncated` + `min_w_0`）+ 当前步骤标题；语言切换时标题与按钮文案即时刷新（`rust-i18n` `t!` 在 render 中调用，`Settings` 切换已触发 `cx.refresh_windows()`）。
  - 窗口背景 `palette(cx).window_bg`，边框/分隔线 `palette(cx).separator`，不使用裸 `px(`/`rgb(`。
- **顶部 `72pt` 横幅条**（`transfer::WINDOW_HEADER_HEIGHT`）：
  - 数据传输/数据同步/结构同步：左侧源数据库图标 + `源数据库：<连接名 / 库.模式>`（或纯 `<库.模式>` 文本，标签与值同时展示，单行 `truncated`），中央源/目标图标与交换箭头图标（仅步骤一允许点横幅中央交换？横幅展示态只读，交换按钮在步骤一卡片之间），右侧目标数据库图标 + `目标数据库：<连接名 / 库.模式或文件路径>`。nib 文案 `源数据库` / `目标数据库` 作为行内前缀小标签（`label_secondary`）。
  - 数据字典（见 81）：单条 Heavy/粗体 13pt 步骤说明横幅。
- **内容区**：`flex_1().min_h_0()`，高度弹性（基准 `554pt`）。步骤指示器放在内容区顶部一行高 `28pt` 的步骤条（4 段或 3 段可点击步骤标题，已完成步骤可点回，未来未完成步骤在条件未满足时禁用点击并给出 tooltip 原因；步骤二/三主操作按钮由底部栏控制），步骤条样式与 M6 向导左侧步骤导航或顶部步骤导航保持同一视觉族（M8 用顶部横向步骤条以适配 `554pt` 内容高度）。
- **底部 `64pt` 操作栏**（`transfer::WINDOW_FOOTER_HEIGHT`）：
  - 左侧：`ProfileBar`（「加载配置文件」+「保存配置文件」菜单）；步骤特定辅助控件：结构同步步骤二左下放 `按操作分组 / 按对象类型分组` 下拉（nib `{20,12},{181,24}` `Group by Operation`），数据同步步骤三左下放 `显示相同的表和其他` 复选框（nib `{20,12}` `Show identical table and others`），其余步骤或运行态按需显示/隐藏。
  - 右侧按钮统一高 `32pt`（`transfer::NAV_BUTTON_HEIGHT`）、最小宽 `90pt`（`transfer::NAV_BUTTON_WIDTH`），间距 `8pt`（间距用具名 spacing token `rem` 倍数，禁止裸 `px`）。
- **忙碌与关闭守卫**：
  - 运行中（`busy = true`）：底部主操作改为 `停止`（比较时显示 `取消比较` 或 `停止`），支持暂停的任务显示 `暂停`/`继续` 切换按钮；禁用「加载配置文件」、配置编辑输入与步骤跳转，防止运行中改配置导致脚本与预览不一致。
  - `window.on_window_should_close` 回调中检查 `busy`：不忙返回 `true` 直接关闭；忙则返回 `false` 并 `open_alert_dialog`（`cx.set_reduce_motion` 仅测试需要）询问「任务正在进行，关闭窗口将停止任务。确定关闭吗？」按钮 `停止并关闭` / `取消`；确认后调用与「停止」相同的取消逻辑（置 `cancel` + `cancel_handle` + 会话中断），并在 `cx.defer` 中执行 `window.remove_window()`（若后台线程仍卡在驱动读上，取消句柄会唤醒；关闭窗口本身不阻塞等待 tokio join）。视图 `cx.on_release` 确保任何残余自有 `SharedSession` 在后台关闭。

### 4.2 端点选择器（步骤一，`SynchronizationGeneralModule` 布局）

- 左右两张卡片 `flex_1`（卡片内边距 `20pt` 对应 nib x=20），中间列宽 `48pt` 放 `36×36` 交换按钮（图标 `arrow-left-right` 或上下/左右箭头 Lucide 图标，先确认在 `ExtraIcons` 或默认 101 图标列表内；若缺则把 `arrow-left-right` 加进 `assets.rs` `ExtraIcons`）。点击交换按钮立即互换源和目标的完整选择（连接、库、模式；数据传输若目标在「文件」模式则交换按钮禁用，tooltip `目标为文件时不能交换`，因为文件不能作为源）。
- **卡片标题**：`源`（Medium 14pt，`font_weight: MEDIUM`）/ `目标`。
- **目标类型切换**（仅数据传输目标卡片）：单选按钮或分段控件 `连接` / `文件`（`DataTransferGeneralModule` 中两个 radio `Connection`/`File`），默认 `连接`。
- **连接字段**：
  - 标签 `连接` + `Select` 下拉（下拉项来自 `ConnectionStore::global(cx)` 中全部 `Family::Relational` 的已保存连接，按连接组/名称排序与导航器一致；显示连接图标、名称和 `（未打开）` 灰色后缀表示当前 `Closed` 状态；行文本用 `truncated`）。右侧 `16×16` 旋转进度指示（加载库/模式列表时显示）。
  - 选择**未打开**的连接后：界面自动派发一次打开请求——在所属 M8 窗口内通过 `dispatch_in_main_window(Box::new(OpenConnectionId { id }), cx)` 触发既有连接打开流程（含主密码/钥匙串解锁提示与失败弹窗），同时本地连接状态监听 `Sessions` 的 `ConnState`：变成 `Open` 后自动加载数据库列表；变成 `Failed(msg)` 时在下方 `信息` 框显示失败原因并允许重新选择或点「重试连接」按钮（再次派发 `OpenConnectionId`）。
  - 配置文件中加载的连接若已被删除：下拉框显示占位 `已删除的连接（请重新选择）`，下方信息框显示原连接名快照与 `connection_id` 短码。
- **数据库 / 模式下拉**：
  - `数据库` 下拉：`list_databases` 结果（过滤 `dialect.is_system_database`? 显示全部但默认不预选系统库，下拉项包含非系统库优先；与导航器一致过滤 `is_system_database` 除非用户在偏好开启显示系统对象——为简单明确，端点选择器只列出**非系统数据库** `!dialect.is_system_database(db)`，SQLite 数据库名默认 `main` 或文件附加库，主选 `main`；空列表时显示加载失败/为空提示与重试图标按钮）。选中源连接后默认数据库优先取连接配置的默认库（`conn.general.database`），否则 `Scope.database` 非空时取之，否则第一个非系统库。
  - `模式` 下拉：仅当 `dialect.features().has_schemas` 为真时渲染（MySQL 系不渲染该行）；通过 `list_schemas` 加载并过滤 `!dialect.is_system_schema`；默认值依次取 `Scope.schema`、`dialect.default_schema()`（PG 为 `public`）、首个非系统模式。当切换数据库且该数据库不在当前会话默认库时，用 `Sessions::new_session(conn_id, Some(db))` 开新查询会话执行 `list_schemas`（不污染共享会话）。
- **信息框**（`信息` Medium 14pt 标题 + 只读文本区，nib `404×130` 滚动区）：
  - 展示选中端点摘要（多行纯文本，用 i18n 模板）：连接名称、驱动显示名（`DriverRegistry::name`）、服务器版本（连接 `Open` 状态携带的 `version`）、主机与端口（SQLite 显示文件路径）、当前配置文件名（`conn.active()` profile 名）、数据库与模式、以及端点状态提示（例如 `已连接` / `未连接（将在开始或比较时打开）` / 连接错误原因）。全部文本是 UI 展示，不进 SQL。

### 4.3 Typed Action 定义（`naviduck-app-state/src/actions.rs`）

统一用 `#[derive(Clone, PartialEq, Debug, Action)]`、`#[action(namespace = naviduck, no_json)]`，与 `OpenExportWizard` 同命名空间或新增 `xfer` 命名空间（建议 namespace = `naviduck` 保持与 M6 `OpenExportWizard` 一致；`Scope` 字段和 `OpenExportWizard` 相同已验证可 `Action`）：

```rust
pub struct OpenDataTransfer {
    pub source: Option<Scope>,
    pub target: Option<Scope>,
    /// Pre-checked source table/view names (from table context menu or drag-drop).
    pub objects: Vec<String>,
}

pub struct OpenDataSync {
    pub source: Option<Scope>,
    pub target: Option<Scope>,
}

pub struct OpenStructureSync {
    pub source: Option<Scope>,
    pub target: Option<Scope>,
}

pub struct OpenDataDictionary {
    pub scope: Option<Scope>,
}
```

- 为四个结构实现 `Default`（全字段空/`None`），供快捷键、菜单项、命令面板无参触发。
- `source`/`target`/`scope` 为 `None` 时，打开器用 `bridge::resolve_wizard_scope(None, cx)` 同款逻辑预填当前 `Workspace` 选中的连接/库/模式（注意跨 crate helper 可见性：把 `resolve_wizard_scope` 从 `pub(crate)` 提为 `pub` 供 M8 内部模块复用即可，不出 crate）。

### 4.4 菜单、快捷键与命令面板

- **Tools 菜单**（`crates/naviduck/src/menus.rs`）：
  - 在各批次落地时加入对应项，最终顺序（在 `历史日志`/`命令列界面` 等现有项之前的独立分组，分组末尾一条 `separator`）：
    1. `menu.data_transfer` → `数据传输…` / `Data Transfer…`（Action `OpenDataTransfer::default()`，快捷键标签 `shift-cmd-t`；Navicat AX 原文 `数据传输…` 带省略号）
    2. `menu.data_dictionary` → `数据字典…` / `Data Dictionary…`（批次 D；Action `OpenDataDictionary::default()`；无快捷键）
    3. `menu.data_sync` → `数据同步…` / `Data Synchronization…`（批次 B；Action `OpenDataSync::default()`；无快捷键）
    4. `menu.structure_sync` → `结构同步…` / `Structure Synchronization…`（批次 C；Action `OpenStructureSync::default()`；无快捷键）
    - 省略号字符统一用中文菜单惯例 `…`（与仓库现有 `menu.run_sql_file` 等文案写法保持一致，查看 `app.yml` 现有 `…` 写法）。
    - 分组后保留现有 `命令列界面…`、`历史日志`、`服务器监控…`、在数据库中查找、用户、权限等项不动；`数据生成…` 不添加（留 M9 `F-TOOL-006`）。
- **快捷键**：仅数据传输绑定 `shift-cmd-t`（`hot_keys.html` 实测 `SHIFT-COMMAND-T = 数据传输`）。`KeyBinding::new("shift-cmd-t", OpenDataTransfer::default(), None)`，上下文 `None`（全局可触发，即使焦点在 SQL 编辑器 Input 内也优先于文本输入？`shift-cmd-t` 不是文本字符输入，全局绑定可触发；若编辑器捕获需在 headless UI 测试验证从查询编辑器焦点按 `shift-cmd-t` 能打开数据传输窗口，不能打开时调整谓词或在 `Input` 前捕获）。其它三个工具 `hot_keys.html` 无快捷键，不自定义绑定（与基线一致）。
- **命令目录（`menu_catalog.rs` + `command_catalog` 测试）**：
  - 为每个已交付 Action 注册 `CommandInfo`：稳定 ID `xfer.data-transfer`、`xfer.data-sync`、`xfer.structure-sync`、`tool.data-dictionary`（或沿用仓库现有菜单命令 ID 风格——先查看 `menu_catalog.rs` 现有前缀风格保持一致，规格建议 `tools.data_transfer` 等点分风格，实施时与 `menu_catalog.rs` 现有项同构），中英文标题随语言切换重解析，关键词包含 `transfer`/`同步`/`结构`/`字典` 等，快捷键文本对应 `shift-cmd-t`（其他无），`show_in_palette = true`，`Action` 实例与菜单相同；`command_catalog` 测试的 ID 唯一、Action 可构造、快捷键可解析断言必须通过。
  - 在 `scripts/check-i18n.sh` 的 `scripts/i18n-dynamic-keys.txt` 登记任何新增的动态 key（尽量避免动态 `t!(...)`：步骤标题、枚举标签用静态 `match` 返回 `t!("...")` 字面量；确需动态 key 时逐条登记路径与理由）。

### 4.5 导航器右键与拖放入口（跨 feature 只走 Action）

`naviduck-navigator` 不依赖 `naviduck-transfer`，只 `use naviduck_app_state::actions::*` 并 `window.dispatch_action`：

| 入口 | 菜单项文案（zh / en） | 触发 Action 与预填 | 启用条件 |
| --- | --- | --- | --- |
| 导航树数据库/模式节点右键 | 数据传输… / Data Transfer… | `OpenDataTransfer { source: Some(scope), target: None, objects: vec![] }` | 节点对应已打开连接且 `Family::Relational`（沿用 M6 `RunSqlFile` 右键启用规则；未打开节点禁用） |
| 导航树数据库/模式节点右键 | 数据同步… / Data Synchronization…（批次 B） | `OpenDataSync { source: Some(scope), target: None }` | 同上 |
| 导航树数据库/模式节点右键 | 结构同步… / Structure Synchronization…（批次 C） | `OpenStructureSync { source: Some(scope), target: None }` | 同上，且 `dialect.features().table_designer` 为 true（Oracle 禁用并 tooltip 原因） |
| 导航树表/视图节点或对象选项卡表/视图多选右键（批次 A） | 数据传输… / Data Transfer… | `OpenDataTransfer { source: Some(scope), target: None, objects: 选中的非系统表/视图名 }` | 同上；视图右键传入视图名（步骤二只勾选这些对象，传输模式默认自动） |
| 表/视图拖放到导航树目标数据库/模式节点（批次 A，如导航树已有拖放通道） | — | 目标库/模式与源在**同一连接同一库/模式**：沿用 M2 既有复制表行为（若当前导航树尚未支持拖表复制，则 M8 不新建树内拖放框架，改为在文档偏差注明「树内拖表复制未接入」并保留右键「数据传输…」）；跨连接或跨库/模式拖放：派发 `OpenDataTransfer { source: Some(src_scope), target: Some(dst_scope), objects: dragged_tables }` 并预填目标 | 源与目标均已打开且 `Relational`；否则不改变落点 |

- **结构检查**：如果 `naviduck-navigator` 当前树组件未暴露自定义拖放落点回调，不为本功能重构导航树拖放引擎；在规格偏差与 `progress.md` 记录该子项，右键入口与预填完整交付即可验收 `F-XFER-001`（把右键预填测试列为必须项，拖放入口标为「若现有拖放通道支持则接入，否则记偏差」）。
- 数据同步/结构同步的步骤一收到 `target: None` 时目标默认空（用户手选）；收到 `target: Some` 时预填目标。若 `source` 预填后源与目标相同，按各功能校验规则处理（数据同步源目标完全相同禁止比较；结构同步源目标完全相同允许点比较但全部结果为 `相同` 并提示无需修改，不禁止打开）。

### 4.6 i18n 与文案规范

- `naviduck-transfer` 已有 `i18n!("locales", fallback = "en")` 与 `locales/transfer.yml`（单一文件，内部 `en:` 和 `zh-CN:` 两个根——注意 M6 规格曾写 `en.yml`/`zh-CN.yml`，**实际文件是 `locales/transfer.yml`**，实施沿用现有单文件结构，在 `transfer:` 键空间下新增子命名空间：`xfer.common.*`、`xfer.profile.*`、`xfer.endpoint.*`、`xfer.dt.*`、`xfer.ds.*`、`xfer.ss.*`、`xfer.dd.*`）。
- 所有新 key 同时写 `en` 和 `zh-CN`，且同一扁平 key 不得在不同 crate 的 yml 中重复定义不同英文（`check-i18n.sh` 检查跨 crate key 冲突，前缀 `transfer.xfer.*` 保证唯一）。
- 生产 `.rs`（非 `#[cfg(test)]` 之前部分）**严禁出现中文字符**（`check-i18n.sh` 强制），中文只允许在 `locales/transfer.yml` 与测试中；SQL 注释预览文本也走 `t!` 生成或纯英文 ASCII 固定格式。
- 中文术语严格取自 Navicat 本地 `.strings` 与帮助页（下表为主要键对照，实施按此表录入，禁止自造同义词如把「比较 & 预览」写成「对比预览」）：

| 英文（en） | 中文（zh-CN） | 出处 |
| --- | --- | --- |
| Data Transfer / Data Synchronization / Structure Synchronization / Data Dictionary | 数据传输 / 数据同步 / 结构同步 / 数据字典 | `WindowController.strings` |
| Source / Target | 源 / 目标 | `GeneralModule.strings` |
| Connection / File | 连接 / 文件 | `DataTransferGeneralModule.strings` |
| Database / Schema | 数据库 / 模式 | `GeneralModule.strings` |
| Information | 信息 | `GeneralModule.strings` |
| Load Profile | 加载配置文件 | `WindowController.strings`（保存配置文件菜单 tooltip `ibShadowedLabels`） |
| Save / Save As / Save Profile | 保存 / 另存为 / 保存配置文件 | `WindowController.strings` |
| Back / Next | 上一步 / 下一步 | `WindowController.strings` |
| Options / Option | 选项 | `DataTransferWindowController` / `DataSynchronizationWindowController` |
| Compare / Recompare / Compare & Preview / Compare & Deploy | 比较 / 重新比较 / 比较 & 预览 / 比较 & 部署 | `WindowController.strings` / `Localizable` |
| Show identical table and others | 显示相同的表和其他 | `DataSynchronizationWindowController.strings` |
| Group by Operation / Group by Object Type | 按操作分组 / 按对象类型分组 | `StructureSynchronizationWindowController.strings` |
| Pause / Stop / Start / Cancel / OK | 暂停 / 停止 / 开始 / 取消 / 好（对话框主确认按钮统一用 `确定`，与 naviduck M1~M7 既有对话框一致；此为相对 Navicat nib「好」的一致性适配） | nib + 一致性适配 |
| Deployment Options / Deployment Script / Reorder Script / Edit Deployment Script | 部署选项 / 部署脚本 / 重新排序脚本 / 编辑部署脚本 | 对应 `.strings` |
| Copy Script to Clipboard / Open Script in Query Editor | 复制脚本到剪贴板 / 在查询编辑器打开脚本 | `WindowController.strings` |
| DDL Comparison / Source Object / Target Object / Operation | DDL 比较 / 源对象 / 目标对象 / 操作 | `StructureSynchronizationCompareModule.strings` |
| Message Log / Summary: / Objects: / Errors: / Time: | 消息日志 / 摘要: / 对象: / 错误: / 时间: | `DataTransferDeploymentModule.strings` 等（冒号按 nib 半角或中文界面原样 `摘要:`，统一照 `.strings` 原值） |
| Processed Records / Transferred Records | 已处理记录 / 已传输记录 | `DataTransferDeploymentModule.strings` |
| Insert / Update / Delete / Same | 插入 / 更新 / 删除 / 相同 | `DataSynchronizationCompareModule.strings` |
| All Rows / Difference / Show Assistant Viewer | 所有行 / 不同 / 显示辅助查看器 | `DataSynchronizationCompareModule.strings`（`All Rows` 菜单实测中文为 `所有行`） |
| records per page | 条记录（每页） | `DataSynchronizationCompareModule.strings` |
| Select All / Deselect All | 全选 / 取消全选 | `.strings` |
| Continue on error / Drop target objects before create | 遇到错误时继续 / 创建前删除目标对象 | `DataTransferOptionModule.strings`（注意 nib 原文 `Continue on error` 译为 `遇到错误时继续`，`Drop target objects before create` 译为 `创建前删除目标对象`） |

对话框按钮说明：上表 `OK` 一项为清晰起见明确结论——**M8 窗口内子弹窗的确认按钮中文用 `确定`、英文用 `OK`**（与 `naviduck-transfer` M6 弹窗一致），不单独引入 `好`；文案来源注明为全站一致性适配。

---

## 5. 数据传输（`F-XFER-001`）

### 5.1 公共窗体与步骤流转

- 窗口默认 `816×690`，最小 `655×492`，标题 `数据传输` / `Data Transfer`。
- 3 个步骤：`1 选择连接和高级选项` → `2 选择对象和传输模式` → `3 确认和开始`（底部/步骤条短标签 `选择连接`、`选择对象`、`确认`，完整说明在步骤页标题或 tooltip）。
- 底部右侧按钮按状态切换：
  - 步骤 1：无「上一步」；右侧 `选项…`（或放底部中间，nib 在左下 `{245,20}`——规格放底部左二 `ProfileBar` 右侧的 `选项` 按钮，宽 `72pt` 同 nib）+ 右侧 `下一步`。`下一步` 启用条件：源连接与目标已选且非「文件路径为空」，源数据库非空；若目标为连接，目标数据库非空，且通过 §5.1 同源同目标冲突预检（仅警告级别，步骤三最终硬校验）。
  - 步骤 2：左侧 `ProfileBar`；右侧 `上一步` + `下一步`（选中对象数 ≥ 1 且高级模式对象校验通过才启用，否则禁用并在对象表上方显示原因）。
  - 步骤 3（摘要）：左侧 `ProfileBar` + 摘要复选框；右侧 `上一步` + `开始`（`Start`）。
  - 运行态（`DataTransferDeploymentModule` 视图替换内容区）：底部右侧 `暂停`/`继续` + `停止`；完成后 `暂停`/`停止` 隐藏或禁用，出现 `完成`（或 `上一步` 返回摘要改配置重新运行，按钮文案 `返回` / 复用 `上一步`）。`上一步` 在运行中禁用。

### 5.2 步骤一：高级选项弹窗（`DataTransferOptionModule`，`600×600`）

在所属窗口内 `window.open_dialog` 打开（理想宽 `600`、高 `600`，超出父视口时按 `min(viewport - margin, ideal)` 夹紧，内容区滚动，底部 `取消` / `确定` 固定可见，防 `AGENTS.md` 遮罩误关坑；按钮行总宽不超过弹窗内宽）。

弹窗按源/目标服务器能力动态启停控件（**源和目标不同族时，表结构选项按「源可读 ∩ 目标可写」取能力交集；仅对目标连接有意义的目标执行选项在目标为「文件」时按 §5.1 规则禁用或转为脚本输出控制**）。三栏分组（左 `Table Options 表选项`，右上 `Record Options 记录选项`，右下 `Other Options 其他选项`；两栏或三栏自适应：弹窗 `600pt` 内三列排不下时，用左右两列布局：左列 `表选项`，右列上方 `记录选项`、下方 `其他选项`——nib 原坐标正是左列 x=20 w=254、右列 x=282 w=313 的两列三盒布局，严格照此两列三盒）：

#### A. 表选项（左列盒标题 `表选项` / `Table Options`）

| 字段名（`TransferAdvancedOptions` 字段） | 英文（nib） | 中文（nib `.strings`） | 默认值 | 启用/显示条件与行为 |
| --- | --- | --- | --- | --- |
| `create_tables` | Create tables | 创建表 | `true` | 开启时目标不存在表则建表；关闭且目标表不存在时记录「目标表不存在且未启用创建表」错误（或跳过该对象，取决于 `continue_on_error`），绝不静默写入失败。视图目标需配合视图自身 `transfer_as_table` 或建视图语句 |
| `include_indexes` | Include indexes | 包含索引 | `true` | 缩进子项；`create_tables` 开启时可改，目标 `supports_extended_insert`/建表能力支持索引；在数据插入后创建普通非唯一索引 |
| `include_foreign_keys` | Include foreign key constraints | 包含外键约束 | `true` | 缩进子项；外键在数据插入完成后以 `deferred_fk` 方式创建（降低循环引用/乱序失败）；若方言不支持分离添加外键（如 SQLite 只能在建表时写 FK），则在 `create_sql` 内联输出并在日志说明外键顺序依赖 |
| `include_uniques` | Include uniques | 包含唯一键 | `true` | 缩进子项；唯一约束随建表或索引阶段创建 |
| `include_rules` | Include rules | 包含规则 | `false`（nib 虽有控件，规则在多数库需独立定义） | 当前方言无独立规则元数据能力（内置 6 关系方言均不支持规则目录读取）→ **禁用**并在 tooltip 写明不支持；保留 profile 字段兼容读取 |
| `include_checks` | Include checks | 包含检查 | `true` | 缩进子项；目标 `Dialect` 支持 check 约束（非 MySQL 部分版本会拒绝部分 CHECK 时由 `TableDesign`/DDL 执行按服务器报错，不预吞） |
| `include_engine` | Include engine/table type | 包含引擎或表类型 | `true`（仅目标 `TableOptionStyle::Clauses` 启用） | 缩进子项；仅目标 `table_option_style() == Clauses` 时启用，否则禁用 |
| `include_charset` | Include character set | 包含字符集 | `true`（按目标支持） | 缩进子项；目标支持表/列字符集（`TableOptionStyle::Clauses` 或 `supports_column_charset`）时启用，否则禁用 |
| `include_auto_increment` | Include auto increment | 包含自动递增 | `true` | 缩进子项；控制建表是否保留自增/identity 属性与列默认自增值（`DialectFeatures::supports_identity` 或自增关键字能力；目标无自增能力时映射类型并告警） |
| `include_other_table_options` | Include other table options | 包含其他表选项 | `false` | 缩进子项；默认关闭避免把源库文件路径/表空间名等物理属性带到异构目标（`table_designer` 同族时方可开启） |
| `include_triggers` | Include triggers | 包含触发器 | `false` | 缩进子项；批量数据插入完成后创建触发器，避免传输中途触发业务触发器副作用；跨方言目标无对应触发器语法时跳过并记日志 |
| `include_excludes` | Include excludes | 包含排除 | `true` | 缩进子项；仅目标 `DialectFeatures::supports_exclude` 为 true 时启用（仅 PG） |
| `include_storage` | Include storage | 包含存储 | `false` | 缩进子项；表空间/存储参数（PG tablespace / storage），目标为 PG 时启用，其他禁用 |
| `convert_object_name` | Convert object name to | 转换对象名称为 | `false` | 勾选后子项单选生效；只转换**目标对象名**与自定义映射默认名（不修改用户手动在目标名称框里改过的名字？规则：未手动覆盖过的对象名按转换规则重算；手动改过的目标名保留，界面给提示） |
| `name_case_lower` / `name_case_upper`（枚举 `ObjectNameCase::{Lower, Upper}`） | Lower case / Upper case | 小写 / 大写 | `Lower`（`小写`） | 单选（radio），仅 `convert_object_name = true` 时可选。ASCII 字母转小写/大写，非 ASCII（中文等）保持不变 |

#### B. 记录选项（右上盒标题 `记录选项` / `Record Options`）

| 字段 | 英文 | 中文 | 默认 | 说明与能力门控 |
| --- | --- | --- | --- | --- |
| `create_records`（nib `Create records`；帮助页称「插入记录」） | Create records | 创建记录 | `true` | 关闭时不传输任何行数据，只处理结构（目标为文件时也不写 INSERT）。关闭时其下记录类选项禁用 |
| `ignore_lob` | Ignore LOB/LONG/RAW | 忽略 LOB、LONG 或 RAW | `false` | 勾选后 `type_kind` 为 Blob/大文本 LONG/CLOB 类的列不进入 SELECT 投影与写入列清单；步骤二字段自定义列表中这些列自动取消勾选并禁用；目标列 NOT NULL 无默认值可能导致插入失败的风险在 tooltip 说明 |
| `lock_target_tables` | Lock target tables | 锁定目标表 | `false` | 仅目标方言 `lock_table_sql(..).is_some()` 时启用（MySQL/MariaDB）；**与 `use_transaction`/`use_single_transaction` 互斥**：勾选锁定时自动取消事务勾选并禁用事务复选框（MySQL `LOCK TABLES` 隐式提交并释放事务锁） |
| `use_transaction` | Use transaction | 使用事务 | `true` | 目标写入启用事务（目标为文件时禁用；`lock_target_tables` 开启时禁用） |
| `multi_insert_batch`（nib `Run multiple insert statements`） | Run multiple insert statements | 运行多个插入语句 | `true` | 允许把多条 INSERT 合并为一个多查询批次发送（目标连接且 `DialectFeatures::supports_multi_statement_batch` 时采用多语句 round-trip；不支持多语句的方言自动降级为逐语句在同一事务中执行并在 tooltip 说明——此降级是等价执行方式，结果一致，不算静默丢功能，但界面开关说明写明） |
| `use_complete_insert` | Use complete insert statements | 使用完整插入语句 | `true` | INSERT 语句包含 `(col1, col2, ...)` 列名清单（强烈建议保持默认开，防止列顺序差异错位；默认开与帮助页完整示例一致且更安全） |
| `use_extended_insert` | Use extended insert statements | 使用扩展插入语句 | `true`（仅 `supports_extended_insert` 启用） | 多行 `VALUES (...), (...)` 合并写入；`max_statement_kb` 子输入框（标签 `最大语句大小:` + `KB`，整数范围 `16 ~ 65536`，默认 `256` KB） |
| `max_statement_kb` | Maximum Statement Size: | 最大语句大小: | `256` | 扩展 INSERT 单条最大 KB（换算字节 `kb * 1024`）；若某一行单独就超过该值，回退为该行普通单条 INSERT（照帮助页原规则），不再触发扩展合并 |
| `use_delayed_insert` | Use delayed insert statements | 使用延迟插入语句 | `false` | 因 `supports_insert_delayed == false` **恒禁用**；tooltip 说明「当前数据库/方言不支持延迟插入（MySQL 8 已移除该语法）」 |
| `use_ignore_insert` | Use ignore insert statements | 使用忽略插入语句 | `false` | 与 `use_replace_insert` **互斥**：勾选忽略自动取消替换。SQL 生成走 `row_writer`：`insert_ignore_strategy` 原生批量优先，不支持原生时事务内 `probe_row_exists` 跳过重复键（与 M6 `AppendWithoutUpdate` 同语义） |
| `use_replace_insert` | Use replace insert statements | 使用替换插入语句 | `false` | 与 `use_ignore_insert` **互斥**。走 `replace_batch_sql`（MySQL `REPLACE INTO`、PG `ON CONFLICT DO UPDATE`）或 `KeyProbe` 事务内存在即更新/删除重插回退；需要目标表有主键/匹配键，目标表无主键时该表禁用替换并在日志说明退化为普通 INSERT 或报错？规则：**目标表无主键/唯一键时不允许静默退化**，在步骤二校验中把使用替换且目标无主键的对象标红并阻止开始（除非用户改用普通/忽略插入） |
| `blob_hex_format` | Use hexadecimal format for BLOB | 为 BLOB 使用十六进制格式 | `true` | 影响二进制字面量格式：`true` 时统一用 `Dialect::blob_literal(bytes)`（MySQL `X'…'`/十六进制字面量、PG hex bytea 格式等）。首版所有驱动只提供十六进制无损字面量，`false` 无差异，因此该复选框默认 `true` 且**禁用切换**（tooltip：「二进制始终以十六进制无损字面量写入」），避免提供改了没效果的开关 |

#### C. 其他选项（右下盒标题 `其他选项` / `Other Options`）

| 字段 | 英文 | 中文 | 默认 | 说明与能力门控 |
| --- | --- | --- | --- | --- |
| `continue_on_error` | Continue on error | 遇到错误时继续 | `false` | 默认安全中止。开启后仅跳过语句级可恢复错误；断连/`outcome_unknown` 仍然立即中止（见 §3.2） |
| `lock_source_tables` | Lock source tables | 锁定源表 | `false` | 仅源方言 `lock_table_sql` 支持（MySQL 系 `READ` 锁）时启用。锁定期间所有源读取在同一个源 `SharedSession` 上顺序执行，结束时（含出错/取消）执行 `unlock_tables_sql` 并关闭源会话；与源侧一致性读互斥或叠加时以服务器行为为准，界面注明「锁表期间源库写入会被阻塞」 |
| `create_target_db_schema` | Create target database/schema if not exist | 创建目标数据库或模式（如果不存在） | `false` | 目标为连接时启用；开始前若目标库或模式不存在，用 `naviduck_schema::object_design::plan` 生成建库/建模式 DDL 在事务外执行；不支持建库权限时执行报错按原错误显示，不假装已建 |
| `use_show_create_ddl` | Use DDL from SHOW CREATE TABLE | 使用 SHOW CREATE TABLE 中的 DDL | `false`（跨族时禁用） | 仅当源与目标**结构同族**（`structure_sync_compatible`）且源驱动支持 `dump_table_ddl`/`object_ddl` 时启用。开启时同族源表直接取源 `object_ddl`/`dump_table_ddl` 的 DDL，经 `rename_create_table`（`naviduck_sql::dialect` 已有此公共函数处理改名与 schema 限定）或目标限定名改写到目标名执行（跳过不支持跨实例的 DEFINER 由 `include_definers` 控制），不重建类型映射；跨族或目标为文件 `Custom` 方言时禁用 |
| `include_definers` | Include definers | 包含定义者 | `false` | 默认关闭：DDL/视图/例程 SQL 中去除 `DEFINER = ...` 子句或改为当前用户（若 `naviduck_sql` 无去 DEFINER 工具函数，在 `naviduck-sql` 新增纯函数 `strip_definer(ddl: &str, lex: Lex) -> String` 用 `span::spans` 删除 `DEFINER` `=` 到下一个标识符段，配单测覆盖反引号/单引号 definer），开启时保留原文 DEFINER |
| `use_single_transaction` | Use single transaction | 使用单一事务 | `false` | 所有目标写入包在一个事务里（仅 `use_transaction = true` 时可用；与 `lock_target_tables` 互斥；目标 `transactional_ddl = false` 时 DDL 不可回滚，在预览/日志提示「DDL 在非事务型数据库不可回滚」） |
| `drop_before_create` | Drop target objects before create | 创建前删除目标对象 | `false` | 勾选时若 `create_tables` 未勾则自动勾选 `create_tables`；`use_cascade` 子项随之可用；危险确认见 §5.5 |
| `drop_cascade`（子项） | Drop with CASCADE | 用级联删除 | `false` | 仅 `drop_before_create` 勾选且目标 `DialectFeatures::supports_drop_cascade` 时启用；`drop_object_sql(..., cascade)` 生成带 CASCADE 的 DROP |
| `empty_target_before_insert` | Empty target tables before creating records | 创建记录前清空目标表 | `false` | 仅对「已存在且未删除重建」的目标表执行 `DELETE FROM`；与 `create_records` 联动（`create_records=false` 时禁用）。开始前若启用了该选项且存在未重建目标表，弹出明确二次确认列出将被清空的目标表名（见 §5.5） |
| `include_source_schema` | Include source schema name | 包含源模式名称 | `false` | 目标对象限定名包含源模式名时勾上才拼源 schema 前缀（跨 schema 同名复制/异库同构场景用）；默认目标表仅放在目标选定 `Scope` 下，不拼源 schema |
| `include_owners` | Include owners | 包含所有者 | `false` | 目标 `table_designer` 同族且源有 owner 元数据时保留 `OWNER TO`/owner 属性（`Dialect::table_owner_sql` 支持时启用），否则禁用 |

**目标为「文件」时高级选项弹窗的可用性**：步骤一目标切到「文件」后，弹窗标题上方显示提示「目标为 SQL 文件：选项将转换为脚本生成规则」。可用项：`create_tables`（写 DDL）、`include_*` 结构选项、`convert_object_name`、`create_records`（写 INSERT）、插入形式（完整/扩展/最大 KB/忽略/替换）、`continue_on_error`（目标为文件回放时不影响文件内容，**禁用**）、`use_show_create_ddl`（若「SQL 格式」= 与源服务器相同则可用）、`drop_before_create`（在文件开头对象 DDL 前写 `DROP TABLE IF EXISTS` 等，危险确认仍照常弹）；纯运行期锁定/事务写入选项（`lock_source_tables` 仍可用于读源、锁定目标禁用、`use_transaction` 改写为文件内 `BEGIN/COMMIT` 包裹则可用——规定 `use_transaction` 在文件模式下表示在 SQL 文件首尾写事务包裹语句，仅当目标 SQL 方言有 `begin_transaction()` 且非 DDL 自动提交冲突时生成）。

### 5.3 步骤二：选择对象和传输模式（`data_transfer_2.html`）

布局（内容区 `min_h_0` 纵向分两部分，比例约 `1 : 1` 或拖动分隔）：

- **上半区：数据库对象列表**
  - 工具行：左侧全选复选框 + 搜索框（按名称过滤表/视图，占位 `搜索对象` / `Search objects`）；右侧计数标签：
    - `all_objects == true`（全选规则）时显示 `(*)`，与 Navicat `data_transfer_2.html` 完全一致：表示传输所有当前及**配置保存后新增**的对象（不随源库新增对象失效；加载配置文件或点「刷新列表」时重新展开源库当前全部非系统表/视图）；
    - `all_objects == false`（显式勾选）时显示 `(k/n)`（`k` = 已勾选数，`n` = 当前源列表中对象总数）。
  - 对象表格（虚拟化或行数有界列表，默认列出非系统 `表` 和 `视图`，带类型图标）：
    - 列 1（复选框，`32pt`）：勾选单个对象；支持表头全选/取消全选与右键菜单 `全选`、`取消全选`、`反选`（`反向选择`）。切换单行勾选会把 `selection` 模式转为 `Explicit`（除非之前 `all_objects == true` 用户只是取消勾选某几行——支持 `all_objects=true` 下记录 `excluded_names: HashSet<String>` 排除项，使表头 `(*)` 语义与局部取消兼容：模型定为 `SelectionSpec { mode: AllMatching { excluded: BTreeSet<String> } | Explicit { selected: BTreeSet<String> } }`；当用户在全选状态下取消个别行时保持 `AllMatching { excluded }` 并显示 `(*)` 还是 `(*)` 表示排除若干？为与帮助 `(*)` 严格定义一致——帮助明确 `(*)` = 所有对象包括新对象，`(#/#)` = 只传已勾选项，新对象不传：**一旦取消任何一行勾选，立即切换为 `Explicit`（只传显式勾选的剩余对象，新对象不传）并显示 `(k/n)`**；只有点表头全选才进入 `AllMatching`（`excluded` 为空）显示 `(*)`。逻辑简单、100% 符合帮助原文）。
    - 列 2：`源对象`（图标 + 名称，`truncated` + `min_w_0`）。
    - 列 3：`目标名称`（默认同名经 `convert_object_name` 转换；只读摘要，具体改名在下半区编辑；未勾选行变灰）。
    - 列 4：`传输模式`（`自动` / `高级` 标签；双击行或选中行在下半区编辑）。
  - 右键菜单：`全选`、`取消全选`、分隔线、`自动（重置为默认传输模式）`、`高级…`（聚焦下方明细区）。

- **下半区：选中对象的传输模式明细（未选中行时显示空态提示 `选择一个表或视图以自定义传输模式`）**
  - 顶部一行：对象名标签 + `传输模式` 下拉/单选 `自动`（`Auto`） / `高级`（`Advanced`），切换对象时面板显示该对象的独立 `ObjectTransferMode`（数据结构按源对象名存于 `HashMap<String, ObjectTransferMode>`，切换行不丢配置）。
  - `自动`：下方显示摘要只读文本（全部字段、全部行、默认批次大小 `1000` 行/批）；视图额外显示 `传输为表` 复选框（默认 `false`：`false` 时在目标创建同名视图或执行视图定义；`true` 时按源查询结果列建普通目标表并插入数据）。
  - `高级`：显示以下可编辑控件（所有控件修改实时写入 `ObjectTransferMode` 并 `cx.notify()`，若窗口尺寸较矮则下半区整体垂直滚动）：
    1. `目标名称`：单行输入框（默认转换后的目标名；留空校验红框提示 `目标名称不能为空`；同一批已勾选对象的目标名称不能重复，重名时在输入框下方显示冲突对象名并禁用「下一步」）。
    2. 字段区：
       - 单选 `全部字段`（默认）/ `自定义字段`。
       - 选 `自定义字段` 时显示字段映射小表（列：勾选、`源字段`、`目标字段`（可编辑单行输入或 Select 目标已有列名/输入新名）、类型 `type_name` 只读）+ `+`（添加字段行，弹出源字段下拉选择尚未添加的源字段）/ `-`（删除选中字段行）按钮；默认进入 `自定义字段` 时预填源表全部非生成列并按名称映射到目标同名列（若目标表已存在，则 `目标字段` 下拉提供目标列列表与源字段名）。
       - 至少勾选/保留 1 个字段，否则校验错误阻止下一步。开启全局 `ignore_lob` 时 LOB 字段默认不勾选且禁用勾选。
    3. 记录范围区（三选一 radio）：
       - `全部行`（默认）。
       - `每批次的行数`：右侧数值输入框（正整数，默认 `1000`，范围 `1 ~ 10_000_000`）；含义是流式读取和写入的分批行数上限（开启即按批分页读取并逐批发送/事务提交；帮助原文「如果未启用，则表中的所有数据将作为单个事务发送到目标服务器」——当选择 `全部行` 且 `use_transaction` 开启且未开 `use_single_transaction` 时，写入仍按内部缓冲批 `1000` 行发送但在同一事务内提交，只有选择「每批次的行数」且显式配置批次时才按该批边界提交事务（`use_transaction` 开启时）；若 `use_transaction` 关闭则按网络/语句批次逐批发。把这条事务边界写清楚并配测试断言）。
       - `自定义记录集`：下方显示记录集列表（每行一个过滤表达式输入框 + 删除按钮）+ `+ 添加记录集` 按钮 + `记录集生成器…` 按钮 + `SQL 预览` 按钮；列表为空时视为全部行（或提示添加表达式，规格规定：空列表等同无额外过滤，「自定义记录集」标题行右侧显示 `+`/`记录集生成器…`/`SQL 预览`）。记录集列表非空时，每个表达式生成一个独立记录集 `WHERE <expr>`，按列表顺序传输；表达式里不拼分号（校验拒绝顶层 `;`）。
       - 复选框 `对每个记录集使用事务`（`use_transaction_per_recordset`）：仅全局 `use_transaction = true` 且 `use_single_transaction = false` 时可选，默认 `false`；开启时每个记录集单独提交事务（失败回滚当前记录集，前面已提交记录集保留，日志明确显示已提交范围）；关闭且非单一事务时按批次提交。
    4. 视图专属：`传输为表` checkbox（仅源对象是视图时可见，默认 `false`；对表不显示）。

#### A. 记录集生成器弹窗（`DataTransferRecordsetGenerator`，`474×211`）

- 一层子弹窗 `window.open_dialog`（标题 `记录集生成器` / `Recordset Generator`）。
- 五行表单（标签右对齐列宽 `150pt`，输入列 `182pt` 对齐 nib x=182）：
  1. `字段名称:`（nib `字段名称:`）：可输入 ComboBox 或 `Select` 下拉，列出当前表类型为**整数或日期/日期时间**的字段（`type_kind` Int 类 或 `temporal_kind` 为 Date/DateTime/Timestamp；排除小数带刻度列以保证均匀步长）。
  2. `类型:`（nib `类型:`）：单选/下拉 `整数` 或 `日期`（随字段类型自动默认；也可手动切，但若字段类型不匹配则值校验按所选类型解释）。
  3. `开始值:`（`Start Value:`）：单行输入。
  4. `结束值:`（`End Value:`）：单行输入。
  5. `记录集数量:`（`Number of Recordsets:`）：单行数值输入，默认 `10`（整数）。
  - 底部注意文字（`12pt` 灰字）：`注意：值仅支持整数和日期`（nib 原句 `注意：值仅支持整数和日期`；若类型为日期时间允许 `YYYY-MM-DD HH:MM:SS` 并提示）。
- 校验（使用 `Localizable_Misc` 实测原文）：
  - 数量非整数或 `< 1` 或 `> 10000`：`记录集数应在 1 和 10000 之间`。
  - 整数解析失败：`开始值应为整数` / `结束值应为整数`；`开始值 >= 结束值`：`开始值必须小于结束值`。
  - 日期解析失败（支持 `YYYY-MM-DD` 或 `YYYY-MM-DD HH:MM:SS`）：`开始值应为日期` / `结束值应为日期`；开始不早于结束：`开始日期必须早于结束日期`。
  - 显示在弹窗底部红字 Alert，不关闭弹窗。
- 确认后生成区间逻辑（纯函数 `split_integer_ranges(start: i128, end: i128, n: usize) -> Vec<(i128, i128)>` / `split_date_ranges(start, end, n) -> Vec<(String, String)>` 放 `pipeline/recordset.rs` 并单测）：
  - 共 `n` 个左闭右开区间 `[lo_i, hi_i)`，首区间 `lo_0 = start`，末区间右端 `hi_{n-1}` 包含结束值（最后一区间为 `[lo_{n-1}, end]` 闭区间，或 `hi_{n-1} = next(end)`；为避免 datetime 秒边界歧义，最后一区间用 `field <= end` 而前 `n-1` 个区间用 `field >= lo_i AND field < hi_i`，首区间若 `start` 为下界则用 `field >= start`——精确规则：所有区间条件为 `field >= lo_i AND field < hi_i`（除最后一个写 `field >= lo_{n-1} AND field <= end`）；整数用 `total = end - start`，步长基准 `step = total.div_ceil(n as i128)` 但保证恰好 `n` 段非空：`start + k * (total / n)` 的均匀分割公式 `lo_k = start + total * k / n`（向下取整整除），最后一右界 `end`，保证 `lo_k < lo_{k+1}` 当 `total >= n`；若 `total < n`（整数范围太窄不够分 n 段）则提示 `开始值必须小于结束值` 或自动提示「整数区间跨度不足以分成指定数量的记录集」并拒绝生成）。
  - 日期区间：用 `jiff` 把开始/结束解析为时间戳（或 civil date 转秒/毫秒差），总跨度按整数毫秒/秒等分为 `n` 段（均匀分割公式 `start_ms + span_ms * k / n`），格式化为源字段兼容的字面量（用 `dialect.string_literal(&formatted)` 或日期字面量包在表达式里？过滤器是 SQL 表达式，日期字符串字面量用 `dialect.string_literal(&s)` 得到 `'2026-01-01 00:00:00'` 由服务器隐式或显式 cast；SQLite/MySQL/PG 均接受字符串与 date 列比较，PG 也接受未类型化字符串字面量与 date 比较）。生成后**追加**到当前对象自定义记录集列表（不清空用户已有记录集，除非用户先清空列表），并留在步骤二。

#### B. SQL 预览弹窗（`DataTransferSQLPreviewDialog`，`600×400`）

- 一层子弹窗（标题 `SQL 预览` / `SQL Preview`），主体为只读等宽 SQL 文本区（等宽字体、横向/纵向滚动、可选中复制；用只读 `Editor` 或 `Input` 只读编辑器——`AGENTS.md` 提示 `EditorState` 可设只读或用 `Text` 渲染；M4 注释预览用只读 SQL 编辑器，复用 `naviduck-ui` 现有只读 SQL 展示模式）。
- 显示当前选中对象在高级模式下各记录集/批次将执行的 `SELECT` 语句（完整 SQL 文本，使用源会话方言 `dialect.quote_ident`/`qualified` 生成），自定义记录集逐条列出并以注释分隔记录集序号（注释文本走 `t!` 生成纯 ASCII 序号格式如 `-- Recordset 1`，英文固定格式便于预览干净）。
- 底部右侧 `关闭` / `确定` 按钮（一个按钮即可关闭，nib 有 OK/Cancel 两个按钮但预览无编辑，规格提供 `关闭` 主按钮 + `复制到剪贴板` 次按钮，截图稳定）。

### 5.4 步骤三：摘要页（`DataTransferSummaryModule`）

- 标题 `摘要:`（Medium 14pt）。
- 摘要表格 4 列：`源对象`（图标+名称）、`类型`（表/视图）、`目标`（连接目标显示 `<目标库.模式>.<目标名称>`，文件目标显示目标 SQL 文件名或对象注释）、`传输模式`（自动，或高级摘要如 `自定义字段 (8) · 3 个记录集`）。行数据只列已勾选且校验通过的对象；列表上方一行小字显示总计 `共 N 个对象`（i18n 模板）。
- 表格下方两个复选框（nib `DataTransferSummaryModule` 实测）：
  - `遇到错误时继续`（绑定 `advanced.continue_on_error`）
  - `创建前删除目标对象`（绑定 `advanced.drop_before_create`；勾选同样自动补 `create_tables = true`）
- 点 `开始` 前按顺序执行以下守卫：
  1. 参数校验：源/目标有效、源库/模式非空、目标连接已打开或能自动打开（`dispatch_in_main_window(OpenConnectionId)` 并提示「连接正在打开，请稍候再点开始」若尚未 Open；已在 `Open` 则直接开始）；目标文件路径非空。
  2. 同源自毁硬保护：目标为连接且 `(target.connection_id, target.database, target.schema) == (source.connection_id, source.database, source.schema)`，并且存在某个已勾选对象的**最终目标表名**等于其源表名（或等于另一个已勾选源表的源表名，且映射形成覆盖环），同时勾选了 `drop_before_create`（或 `empty_target_before_insert`）：**直接拒绝开始**，弹出错误对话框列出危险对象名，说明「同库传输会删除/清空源表本身，请修改目标名称或取消删除/清空选项」。**此保护不受任何确认框绕过**。
  3. 替换插入无主键校验（§5.2 B 的 `use_replace_insert`）：若某对象目标表存在/将建但无可用主键列，报错阻止开始并提示关闭替换插入。
  4. 危险操作确认（一个合并的 AlertDialog，逐行列出将发生的危险操作）：
     - `drop_before_create` 为真 → 段落 1 用 Navicat 原句 `你确定要在创建之前删除目标对象吗？`（`'Are you sure to drop target objects before create?'` → `'你确定要在创建之前删除目标对象吗？'`）+ 将删除的现有目标对象数量与名称预览（通过目录查询或已知目标表交集计算；异步查询进行中确认按钮禁用显示加载中）。
     - `empty_target_before_insert` 且非 drop 重建的已存在目标表 → 段落 2 `以下已存在目标表的数据将被清空后重新写入：` + 表名清单。
     - 若两项都不涉及，不弹确认框直接开始。确认按钮 `继续` / 取消按钮 `取消`（确认弹窗宽复用 `transfer::IMPORT_CONFLICT_WIDTH`（`480pt`），足够放下按钮行，避免触发窄弹窗遮罩误关）。
  5. 目标为文件时若最终文件已存在 → 弹出覆盖确认（`文件已存在，确定要覆盖吗？` + 文件路径，`覆盖` / `取消`）；确认后流水线采用原子替换，未开始前旧文件保持不动。

### 5.5 跨类型类型映射规则（`naviduck-util::type_map`）

源列类型名来自 `ColumnInfo.type_name`（同族建表路径直接用 `table_design::load` 的 `DesignColumn.definition` 裁剪），跨族路径用 `ImportColumnDef` 组装：

- 解析源类型名：忽略外层引号/库修饰，提取基础名（大写归一）、长度/精度与刻度参数 `(l, s)`、`UNSIGNED` 标志、`ZEROFILL`、enum/set 括号内值列表长度；用 `naviduck_util::sql_type::type_kind` 确定 `TypeKind` 大类（Int、Float/Decimal、String、Binary/Blob、Bool、Temporal、Json、Enum 等实际 `TypeKind` 变体以实现为准，实施时对照 `sql_type.rs:5` 的 `pub enum TypeKind` 精确匹配）。
- 在目标方言 `target_dialect.column_types()` 中优先按规范类型名或 `synonyms` 精确匹配（不区分大小写）并尊重其 `TypeArgs`：
  - `TypeArgs::Length` 拼 `BASE(n)`，`TypeArgs::LengthAndScale` 拼 `BASE(p, s)`，`TypeArgs::None` 不拼长度（防止给 PG `integer` 或 `timestamp` 拼出非法长度；PG `varchar(n)`/`numeric(p,s)` 自身 `args` 决定拼写）。
- 各 `TypeKind` 跨族映射矩阵（若目标 `column_types()` 无对应名则回退 `default_column_type()` 并记 warning）：
  - **布尔**（源 `BOOLEAN`/`BOOL`/`BIT(1)`/`TINYINT(1)` 且目标支持布尔）：映射目标布尔类型（PG `boolean`）；若源是 `TINYINT(1)` 且目标也是 MySQL 则保留 `tinyint(1)`（同族保留原定义优先）。
  - **整数**（源 TinyInt/SmallInt/Int/BigInt）：
    - 目标支持同宽度整数类型时匹配宽度；`UNSIGNED` 在目标支持 `supports_unsigned` 时追加 `UNSIGNED`，目标不支持无符号（PG/SQLite）时：若源为 `TINYINT UNSIGNED` → 目标小整数（`smallint`）；`SMALLINT UNSIGNED` → `int`；`INT UNSIGNED` → `bigint`；`BIGINT UNSIGNED` → PG `numeric(20)`（避免超出 `bigint` 有符号范围溢出），其他族回退更大整型或 `numeric(20)`，并记录警告 `无符号列已映射到更大类型或高精度数值以容纳上限`。
  - **小数/浮点**：`DECIMAL/NUMERIC` 映射目标 decimal/numeric 类型保留 `(p, s)`（超目标最大精度如 PG numeric 最大 1000 内保留；若源 `FLOAT`/`DOUBLE` 映射目标浮点 `REAL`/`DOUBLE PRECISION` 或目标对应 `ColumnType`）；`FLOAT` 不带 `(p,s)` 原样长度参数丢弃。
  - **字符串**：`CHAR(n)` → 目标 `CHAR`/`CHARACTER` 类 `Length` 类型；`VARCHAR(n)` → 目标 `VARCHAR` 类 `Length` 类型（无长度上限的文本如 `TEXT`/`MEDIUMTEXT`/`LONGTEXT` → 目标 `TEXT` 类 `TypeArgs::None` 类型，不强行给 `varchar` 编长度；目标只有带长度 varchar 时才取上限长度）。源 `VARCHAR` 无长度时默认 `255`。
  - **二进制/BLOB**：`BINARY(n)`/`VARBINARY(n)` → 目标定长/变长二进制类型（目标无 varbinary 如 PG 统一 `bytea`）；`BLOB`/`TINYBLOB`/`MEDIUMBLOB`/`LONGBLOB` → 目标 `BLOB`/`BYTEA` 类 `TypeArgs::None` 类型。
  - **日期/时间**：`DATE` → `DATE`；`TIME` → `TIME`（保留精度参数仅当目标 `args` 支持）；`DATETIME`/`TIMESTAMP` → 源 `TIMESTAMP` 带时区语义在 PG 映射 `TIMESTAMPTZ`/`TIMESTAMP WITH TIME ZONE`（若目标 `column_types` 中有该同义类型，否则 `TIMESTAMP`），`DATETIME` 在 PG 映射 `TIMESTAMP`；SQLite 目标按 `column_types` 提供的 `TEXT`/`DATETIME` 等规范类型（以 SQLite dialect `column_types` 实际列表为准，不比较产品名）。
  - **JSON**：目标 `column_types` 含 `jsonb`（PG）→ 优先 `jsonb`（若源就是 JSONB 或通用 JSON 映射到 `json` 更稳妥：规则为源 `JSON` → 目标 `json` 若 `column_types` 有 `json` 则 `json`，否则 `jsonb`，都没有则目标 `TEXT` 类并告警），MySQL 目标 `JSON`。
  - **ENUM / SET**：源 `ENUM('a','b')` → 若源目标同族且开启建表保留原 enum 定义（同族 `TableDesign` 路径保留）；跨族目标无原生匿名 ENUM 语法 → 映射为 `VARCHAR(max(选项长度, 32))`（或目标 `TEXT` 若选项长度不可得），记录警告 `枚举/集合类型已转换为 VARCHAR（未创建自定义枚举类型）`；`SET` 同理映射 `VARCHAR(255)` 并告警。
  - **UUID**：目标 `column_types` 有 `uuid` 则 `uuid`，否则 `CHAR(36)`/`VARCHAR(36)` 或 `TEXT`。
  - 所有 `TypeMapResult.warnings` 收集后进入步骤三摘要警告区与传输消息日志（`continue_on_error` 不影响类型映射警告——类型映射警告只是提示信息，传输仍按映射类型执行，绝不静默省略列）。

同族建表路径（源与目标 `structure_sync_compatible` 且源 `TableDesign` 加载成功、目标 `table_designer` 为 true）：
- 从源 `TableDesign` clone 后应用高级选项裁剪：`columns` 按字段映射过滤与改目标名/映射类型（若同族未跨类型则保留原 definition 中类型部分）、按 `include_auto_increment`/`include_charset`/`include_checks`/`include_uniques`/`include_primary`（PK 恒随 `create_tables` 保留）清理 `constraints` 字符串列表中的对应 `EntryKind` 条目（用现有 `naviduck_schema::table_design::parse_entry` 解析约束条目分类，**不手写字符串扫描**）、`indexes` 按 `include_indexes` 清空或保留、`options` 按 `include_engine`/`include_charset`/`include_other_table_options`/`include_storage` 清空或保留、`comment`（表注释默认同源保留，受目标能力约束）、`triggers`（`include_triggers` 为 false 时设 `Some(Vec::new())` 避免 `TableDesign` 的 `None` 语义取回快照触发器！注意 `TableSnapshot.triggers` 与 `TableDesign.triggers: Option` 的 `None` 陷阱——显式设置 `Some(vec![])` 清空，测试必须覆盖防止意外建触发器）、`partition`（`include_other_table_options` 控制分区子句，默认不跨库带分区）。
- 外键延迟：`include_foreign_keys = true` 且源约束中含外键时，若外键通过 `TableDesign::create_sql` 内联会阻碍插入顺序，方案：将 FK 条目先从建表 `constraints` 中剔除，再用 `table_design` 的外键生成方法生成 `ALTER TABLE ... ADD CONSTRAINT ...` 放入 `deferred_fk`（若 `naviduck-schema` 已有生成单条外键 ALTER 的 `pub` 方法则复用；否则把 FK 保留在 `create_sql` 中同时靠 FK 拓扑序建表+插数——按表拓扑顺序「建一张表 → 插一张表的数据」执行（父表建完并插完数据再建子表并插子表数据），既不需要拆 ALTER 也能保证 FK 引用已存在数据！自引用表在插入内同一批或按主键序插入；跨表环（A↔B）拓扑排序检测到环时回退为「建全部表（含内联 FK）→ 按拓扑/名称序插数据，若服务器报 FK 约束错且 `continue_on_error` 记录，或关闭会话 FK 检查 `Dialect::import_fk_check_sql`（M6 已有 `import_fk_check_sql` 能力方法！）在传输会话首尾临时关闭 FK 检查并恢复）。
  **选定最终清晰方案**：同族路径复用 `TableDesign::create_sql`（含内联 FK，不改写约束字符串拼接）+ 按 **FK 拓扑序逐表「建表 → 清空（如需）→ 插数据」**，并在任务开始时若 `include_foreign_keys` 对自引用/环表有风险，调用 `Dialect::import_fk_check_sql`（`Option<(&str, &str)>`，关闭/开启语句）在目标会话执行关闭 FK 检查、结束后（含错误/取消 `finally`）恢复开启（仅当 `use_single_transaction` 不冲突且方言支持该会话开关；SQLite 不支持事务内切 FK pragma 时跳过关闭并在 FK 拓扑序内插入）。这样零新造 DDL 拼接、完全复用 M4/M6 已测函数，行为可靠。跨族路径（`create_table_sql`）同理在 `create_table_sql` 后插入数据，若 `create_table_sql` 含 PK 无 FK 或 FK 处理按方言默认函数结果执行，`include_foreign_keys` 在跨族路径只通过 `import_fk_check_sql` 或已知索引约束方法尽力附加，不能生成时把「跨类型目标的外键约束不自动补建（主键/索引按 `create_table_sql` 能力）」明确写进偏差并在摘要警告。把这个跨族限制明确写出来，比假装支持跨族完整 FK DDL 诚实得多！

### 5.6 数据传输流水线（`pipeline/transfer.rs`）

`TransferJobConfig`（纯数据，由 UI `From` 配置构造，可被 M9 直接构造运行）：
- `source: Scope`、`target: TransferTarget`（`Connection(Scope)` 或 `SqlFile { path: PathBuf, encoding: TextEncoding, dialect_choice: DialectChoice }`）、`advanced: TransferAdvancedOptions`、`objects: Vec<ResolvedTransferObject>`（已解析好勾选与高级模式的执行对象列表；`AllMatching` 模式在任务启动时先由源 `list_objects` 展开成 `ResolvedTransferObject` 快照再执行，运行中途源库新增表不插入本次运行，保证本次运行确定性——`(*)` 对**下一次**从配置文件启动生效！）。
- 打开会话与事务初始化：
  - 源会话：独立 `SharedSession`，设 `prepare_database` 到源数据库；若 `lock_source_tables` 执行 `LOCK TABLES <t1> READ, <t2> READ, ...`（先收集全部源表限定名一次锁定，避免多次 `LOCK TABLES` 释放前一把锁——MySQL 多次 `LOCK TABLES` 会隐式释放先前锁！规格强调**合并成单条 `LOCK TABLES a READ, b READ`** 或仅锁当前批次表？合并单条多表 `LOCK TABLES` 最正确，SQL 长度受表数影响但在合理范围内；分批锁定 64 表一组不行因为会释放，所以一次列出全部源表限定名）。结束时 `UNLOCK TABLES`（正常、错误、取消路径都在 `finally` 尝试）。
  - 目标会话（连接目标）：独立 `SharedSession`，设 `prepare_database`/`search_path` 到目标库/模式；若 `create_target_db_schema` 且目标库/模式不存在，先用元数据会话/独立管理会话在目标库外执行建库/建模式（PostgreSQL 建库不能建在将连接的同一库事务里，`object_design::plan` 生成语句用 `execute` 在管理连接执行；建模式在当前库执行 `CREATE SCHEMA`），完成后重设目标会话库上下文。
- 执行顺序（连接目标）：
  1. 若 `drop_before_create`：先 DROP 已存在的目标视图（逆拓扑序）与目标表（FK 逆拓扑序，`dump::topo_sort_tables` 反向，找不到元数据时按名称逆序；`drop_object_sql(..., if_exists=true, cascade)` 用 `Dialect` 现有签名参数——调用前核对 `drop_object_sql` 参数签名，`driver` 编译器保证一致），写入消息日志。
  2. 若 `create_tables`：对视图默认生成视图 DDL（源视图 `object_ddl` 或 `DefinitionDraft` 经 `object_design::plan` 改目标视图名生成），对表生成 `create_sql` 或 `create_table_sql` 并执行；`create_tables = false` 不执行 DDL。若同一目标表 `create_tables=false` 且目标表不存在 → 记对象级错误并按 `continue_on_error` 决定继续或中止（绝不向其发送 INSERT）。若 `include_triggers` 为 true 且触发器在数据后建，收集触发器 SQL 到 `after_data`。
  3. 数据写入（若 `create_records` 且对象有字段与记录集）：
     - 若 `empty_target_before_insert` 且目标表未在本轮 drop 重建（若 drop 重建则表本来就是空的无需重复 DELETE），执行 `DELETE FROM <target_table>`（在表事务内）。
     - 事务模式：
       - `use_single_transaction`：开启事务后所有表按拓扑序依次插入，最后统一 `COMMIT`；任何错误或取消在未提交前 `ROLLBACK`（即使 `continue_on_error=true`，发生 `errors_abort_transaction` 或行失败若已记错误并跳过，在 PG 上无 SAVEPOINT 时事务已中止 → **规则：`use_single_transaction=true` 时忽略 `continue_on_error`（遇到第一个错误即整体回滚）**，界面 tooltip 提前说明，日志打印原因。这避免 PG 单事务内继续执行失败的坑）。
       - 非单一事务且 `use_transaction`：默认按表（或按批次若配置了「每批次的行数」/自定义记录集并勾选 `对每个记录集使用事务`）划分事务边界。表级事务内如果 `continue_on_error` 为 true 且 `errors_abort_transaction` 为 true（PG），用保存点包住每条/批 INSERT（`SAVEPOINT` / `ROLLBACK TO SAVEPOINT`），错误时回滚到保存点继续下一行，表末 `COMMIT`（已跳过的行计入错误与未传输数，`已处理记录` 与 `已传输记录` 之差体现跳过行数）；非 `errors_abort_transaction` 直接执行捕获语句错误继续。
       - 所有事务语句通过 `Dialect::begin_transaction()` 和方言 commit/rollback（`COMMIT`/`ROLLBACK` 标准关键字在 `Dialect` 或直接字符串——检查 `Dialect` 有无 `commit_sql`/`rollback_sql`，若无用 `"COMMIT"`/`"ROLLBACK"` 标准 SQL，M6 `runner.rs` 已有事务执行常量可复用其 helper）。
     - 批大小与语句大小：读取批次默认 `fetch_batch = 1000` 行（自定义「每批次的行数」指定 `batch_rows` 时读取与写入批次都取 `batch_rows`）。分页统一用 `ORDER BY <主键列，无主键时用第一个字段> ASC` + `fetch_page_clause(batch_limit, offset)`（记录集模式下每个记录集独立 offset 从 0 起），跨库行为确定且易测；并发写入可能造成 offset 漂移，日志提示用户可开启「锁定源表」获得一致读快照。
     - INSERT 生成：列名列表按 `use_complete_insert` 决定；值字面量通过 `crate::dump::format_dump_value(&val, target_dialect)`（复用 M6 NUL 拒绝、`max_blob_literal_bytes` 上限报错与 `blob_literal`/`string_literal`/`bool_literal`），若目标 identity 列被显式包含则按 `identity_values_override_sql` 插入 `OVERRIDING SYSTEM VALUE`。
       - 普通模式：`use_extended_insert` 为 true 且目标 `supports_extended_insert` → 多行 `INSERT ... VALUES (...), (...)`，累计 SQL 字节长度不超过 `max_statement_kb * 1024` 切分语句；`multi_insert_batch` 为 true 且 `supports_multi_statement_batch` → 把多条完整 SQL 用 `;` 拼成一次 `execute`（仍控制在 `max_statement_bytes * 4` 批次上限内防止网络包过大）。
       - 忽略/替换模式：优先 `insert_ignore_batch_sql` / `replace_batch_sql`；返回 `None`（KeyProbe）时调 `row_writer` 的 `KeyProbe` 回退（与 M6 导入共享同一实现）。`ignore_lob` 或自定义字段导致目标 NOT NULL 无默认值列缺失时让数据库报错按错误处理策略执行，不伪造默认值。
     - 每批成功后回调 `TransferEvent::Progress { objects_done, objects_total, current_object, processed_rows, transferred_rows, errors, elapsed_ms }`（`processed_rows` = 从源成功读取并尝试处理的行数；`transferred_rows` = 服务器确认成功写入/新增或更新的行数；读取成功的行数在每批返回后立即累加 `processed_rows`，只有目标写入成功才累加 `transferred_rows`，跳过错行时两者拉开差距——定义明确可测）。批次间检查 `pause.wait_if_paused(&cancel).await` 与 `cancel.load()`。
     - 取消处理：取消时当前语句返回（或 cancel_handle 中断当前查询）后，若有未提交事务执行 `ROLLBACK`（执行回滚本身给一个短超时或尽力执行，若会话已断直接关闭），写日志 `已取消`（i18n 文案）并返回 `cancelled = true` 报告；已提交的先前表不回滚（除非 `use_single_transaction` 单事务内全部回滚），结果横幅明确区分「已完成/部分完成（已取消）/失败」。
  4. 数据后触发器（`include_triggers` 收集的触发器 DDL）：按对象逐个执行，失败按 `continue_on_error` 处理；结束时若开启过 `import_fk_check_sql` 或源表锁，恢复 FK 检查与 `UNLOCK TABLES`。
- 目标为 SQL 文件时：
  - 目标方言 = `与源服务器相同` 用 `source_dialect`；`自定义` 用所选目标 SQL 方言（从 `DriverRegistry` 中已知关系驱动的 dialect 列表，取 `Arc<dyn Dialect>`）。
  - 打开 `EncodedWriter` 原子临时 sink（编码可选，默认 UTF-8），写文件头注释、目标库上下文语句（`dialect.prepare_database_sql(db)` 若存在且非空）、`use_transaction` 时写 `begin_transaction()`。
  - 逐对象按顺序写：若 `drop_before_create` 写 `drop_if_exists_sql(scope, kind, target_name)`（返回 `Option<String>`，`Some` 才写，不支持 IF EXISTS 的对象记录警告不写盲 DROP）；`create_tables` 写 `format_ddl_block`（`dump.rs` 已有公共函数加结尾 `;` 与 `DELIMITER`/`GO` 处理）输出 DDL；`create_records` 边读源批边用与连接模式相同的 SQL 生成器写 INSERT 行（文件模式忽略/替换按目标 SQL 方言生成，文件中的 `INSERT` 若包含多语句客户端分隔符由 `format_ddl_block` 处理）。`use_transaction` 结束时写 `COMMIT;`；取消/错误时文件目标清理临时文件（不替换已有目标文件）并保留旧文件，若此前不存在目标文件则不留下半截文件。
  - 完成后报告 `output_path`（或主窗口查询编辑器打开 SQL 文件入口？文件模式完成后提供「在 Finder 中显示」与「在查询编辑器中打开」？Nib 顶部菜单有 `Open` / `Open with External Editor` / `Show in Finder`——这是完成后打开产物菜单。在进度页完成摘要区提供三个小按钮：`打开`（用 `cx.open_url(file://...)` 或系统默认打开 SQL；更好对齐 Navicat 菜单语义：「打开」按钮下拉三项 `打开`（系统默认应用）、`使用外部编辑器打开`（复用 M6 `open_in_external_editor` 若有，或 `OpenExternalQueryPath` 交给 naviduck 查询编辑器？nib 同时有 `Open` 和 `Open with External Editor` 和 `Show in Finder`，M6 转储完成页已实现了这三个入口，直接复用 M6 `dump_sql.rs` 完成面板的实现方式与 helper！）——规格写：复用 M6 `dump_sql.rs` 完成后的「打开 / 使用外部编辑器打开 / 在 Finder 中显示」三入口组件/helper，行为与 M6 完全一致，并附带「返回摘要」按钮）。

### 5.7 数据迁移工具（`F-XFER-004`）收口验收标准

Navicat `data_migration.html` 原文列举的工具为：导入向导、导出向导、数据传输、数据同步、结构同步、转储 SQL 文件、运行 SQL 文件。M8 不增加第 8 个重复窗口，验收标准为以下 7 个入口在 naviduck 中全部可用（连接/库/模式适用范围内）：
1. 导入向导（M6 已完成，`OpenImportWizard`）。
2. 导出向导（M6 已完成，`OpenExportWizard`）。
3. 转储 SQL 文件（M6 已完成，`DumpSqlFile`）。
4. 运行 SQL 文件（M6 已完成，`RunSqlFile`）。
5. 数据传输（M8 批次 A，`OpenDataTransfer` + `shift-cmd-t` + Tools 菜单）。
6. 数据同步（M8 批次 B，`OpenDataSync` + Tools 菜单）。
7. 结构同步（M8 批次 C，`OpenStructureSync` + Tools 菜单，按 §1.3 能力矩阵启用）。

验证方式：headless UI / `command_catalog` 断言 Tools 菜单与命令目录包含上述命令，且从 Tools 菜单分别触发前三个 M8 窗口（独立 `open_window` 句柄有效、标题正确）；在 `progress.md` 标 `F-XFER-004` 为 `完成`，说明写明覆盖关系与 Oracle 结构同步限制。

---

## 6. 数据同步（`F-XFER-002`）

### 6.1 窗口与步骤流转

- 窗口默认 `816×690`，最小 `700×632`（`data_sync` `NSMinSize`），标题 `数据同步` / `Data Synchronization`。
- 4 步：1 `选择连接和比较选项` → 2 `选择表映射` → 3 `查看数据比较结果` → 4 `编辑和运行脚本`（帮助页 4 步标题：`选择连接和比较选项（步骤一）`、`选择表映射（步骤二）`、`查看数据比较结果（步骤三）`、`编辑和运行已选择的脚本（步骤四）`）。
- 底栏左侧在步骤一显示 `ProfileBar` + `选项` 按钮（打开 `DataSynchronizationOptionModule`）；步骤二显示 `ProfileBar` + 键/字段映射批量菜单入口；步骤三左下显示 `显示相同的表和其他` 复选框（默认 `false`——只显示有数据差异或状态异常的表；勾选后显示包含相同数据的表在内的全部已映射表。依据：帮助说「取消勾选…来隐藏具有相同数据的表和其他」，但为了大库比较后聚焦差异，规格默认 `false` 并在偏差/适配说明写明默认只显示差异表；若评审更偏帮助字面默认勾选，改默认值为一行代码与一处测试）。
- 底栏右侧按步骤显示（nib `DataSynchronizationWindowController` 控件集）：
  - 步骤 1：`选项`（亦可只保留左下 `选项`，右侧为简洁只放导航/主操作；规格右下：`下一步`（进入步骤二表映射））。进入步骤二时自动加载两端表列表并做默认映射。
  - 步骤 2：`上一步`、`比较 & 预览`、`比较 & 部署`（nib 有 `Compare & Preview`，帮助页明确同时存在 `比较 & 部署`）。`比较 & 预览` 需至少 1 张已启用映射且键映射非空的表，否则禁用并提示。`比较 & 部署` 同样要求映射有效。
  - 步骤 3：`上一步`（回到步骤二改映射）、`重新比较`（用当前映射与选项重新跑比较，结果刷新步骤三）、`下一步`（生成部署脚本并进入步骤四）。
  - 步骤 4（部署脚本页）：`上一步`（回步骤三预览，若尚未执行；执行完成后也可返回）、`开始`（未运行时执行部署）、运行时 `暂停`/`继续` 与 `停止`（nib 右侧常驻 `Pause`、`Stop` 控件，非运行态禁用或隐藏；规格非运行态隐藏，保持界面干净）、执行后 `重新比较`（直接回步骤三触发重新比较，用于验证同步结果应为 0 差异）。
- 步骤一/二之间切换不重复拉库列表（缓存已加载连接代际内的库/表元数据，手动点「刷新」或 `重新比较` 时重新读取实时目录）。

### 6.2 步骤一与比较选项弹窗（`DataSynchronizationOptionModule`，`544×165`）

步骤一复用 §4.2 端点选择器（不显示「文件」目标）。校验：源与目标均为 `Relational`；**禁止源与目标解析为完全相同的 `(connection_id, database, schema)`**（同一库自己同步自己没有意义且删除/更新会造成混乱，「比较」前禁用并提示「源和目标的数据库/模式不能相同」）。允许源目标不同数据库类型族（跨族数据同步经字段映射 + 目标方言字面量写入，Oracle 等按 §1.3 边界执行）。

`选项` 弹窗（`544×165` 理想尺寸，`open_dialog` 在父窗口内居中，内边距 `38pt` 标题 `选项`）：
- 三个全宽复选框（精确 `.strings` 文案）：
  1. `insert`：`Insert: Insert records if the records do not exist in the destination(s)` → `插入：如果这个记录不存在目标，插入记录`（默认 `true`）
  2. `delete`：`Delete: Delete extra records from the destination(s)` → `删除：从目标删除额外的记录`（默认 `true`）
  3. `update`：`Update: Update the destination if the record is different from the source` → `更新：如果这个记录与源不同，更新目标`（默认 `true`）
- 行为：三项**全不勾**时 `确定` 禁用并提示至少启用一种同步动作（没有任何动作可同步）。这三项开关决定步骤三初始勾选哪些差异类别（未启用类别在步骤三仍可看到差异计数，但对应动作默认不勾选，用户可在步骤三手动启用，部署脚本严格按当前勾选状态生成——使选项成为初始默认而非隐藏限制，符合帮助「在默认情况下，所有动作均已勾选。你可以取消勾选你不想应用的复选框」）。`DataSyncCompareOptions` 存 `insert`、`delete`、`update` 三个 bool 供步骤三初始化。

### 6.3 步骤二：表、键与字段映射（`DataSynchronizationMappingModule`）

- 顶部工具行：搜索框（过滤源/目标表名）、按钮 `自动映射`（重新按名称智能匹配目标表与键/字段，弹确认「重新自动映射会覆盖手动调整的映射，确定继续？」仅当用户改过映射时弹）、计数标签 `已映射 X / 源表总数 Y`。
- 映射表（行高、虚拟化；nib 表格 `814×448`）列：
  1. 启用复选框（默认：源与目标存在同名表的行默认勾选；未匹配到目标表的行默认**不勾选**并在目标表列显示可输入下拉 `（选择目标表）`）。
  2. `源表`（`Source Table` → `源表`）：图标 + 源表名（含字段数/PK 状态提示 tooltip）。
  3. `目标表`（`Target Table` → `目标表`）：可输入下拉（目标库的表列表 + `--` 禁用项 + 允许手动输入目标新表名？数据同步是使**已有目标数据**一致；若目标表不存在，数据同步步骤 1 没有「创建表」选项——规则：**目标表下拉只允许选择目标已存在的表或 `--`**，不输入新表名（新建目标表请用数据传输或结构同步）。若用户想要的同名目标表尚不存在，在步骤 2 行内显示警告 `目标表不存在` 且该行默认禁用勾选，并提供「打开数据传输」快捷按钮？简单处理：未匹配行目标列显示 `--`，用户可从下拉手动指定任意现有目标表名；提供只含现有表的过滤下拉）。
  - 默认同名匹配规则：按标识符大小写规则（源目标双方方言 `is_case_sensitive` 判断——复用 `IdentifierCase` 逻辑：源或目标 folds_unquoted 时按默认规则，简单起见默认匹配先精确同名，未命中再尝试不区分 ASCII 大小写唯一匹配，若多个同名大小写变体冲突则不自动匹配并标提示）。仅双方唯一确定同名才自动配对。
  - 行级右键菜单：`全选`、`取消全选`、`自动映射键和字段`、`编辑键映射…`、`编辑字段映射…`、`禁用映射`（设为 `--`）。
- 子列/映射状态列：
  - `键映射`（`Key Mapping` → `键映射`）：显示如 `id ↔ id`（多键显示 `id, org_id ↔ id, org_id` 或点击打开编辑）；源表无主键且未手动指定键时显示红色 `未设置键`。
  - `字段映射`（`Field Mapping` → `字段映射`）：显示 `已映射 5 / 6 字段`；点击或双击单元格打开对应映射编辑子弹窗（一层 `open_dialog`）。
- 底部状态栏（nib 两个 `--` 按钮位于左下，作为提示/切换辅助）：规格放提示文字 `只有已勾选且完成键映射的行才会参与比较；键列必须非空。`（`12pt` 灰字），比两个含义不明的 `--` 按钮清晰（记入 UI 适配说明）。
- **键映射编辑子弹窗**（`transfer::MAPPING_EDIT_WIDTH × HEIGHT` 暂定 `560×420`，标题 `键映射` / `Key Mapping`）：
  - 两列表格 `源键列` ↔ `目标键列`（每行一个源列下拉 + 一个目标列下拉，可用行数对应复合键最多 `min(src_cols, dst_cols)`，提供 `+ 添加键列` / `- 删除`）。
  - 自动初始化：源主键列按同名（或手动指定源键顺序）映射到目标同名列；源无主键时默认建议空键并要求用户至少选择 1 列，或自动选中第一个非空整数列作为建议但要求用户确认？规则：**源无主键时不自动猜键**，初始键映射为空并提示用户手动选择（用户必须选才启用行），防止用非唯一列同步导致错误更新/删除多行。
  - 键列下拉只列**不可为 NULL** 的列（`ColumnInfo.nullable == false`；若用户选了一张所有列都可 NULL 的表，提示「没有非空列可作同步键」，该表不能映射）；目标键下拉过滤排除已被其他键行选中的目标列。
  - 校验：至少 1 对键映射、键列非空、目标键列不重复；`确定` 在未通过时禁用。
- **字段映射编辑子弹窗**（`560×480` 暂定，标题 `字段映射` / `Field Mapping`）：
  - 表格列：`传输`（checkbox）、`源字段`、`源类型`（小字灰）、`目标字段`（下拉目标列或输入目标列名——数据同步只更新目标现有表的已有列，下拉只列目标列！不允许写目标不存在的列名，防止执行时列不存在报错）。
  - 工具按钮：`按名称匹配`（默认智能匹配：精确同名优先，未匹配目标列若与源列同名忽略大小写匹配）、`全部匹配`（全部字段勾选，仅同名/手动选定项生效）、`全部取消`、说明标签 `键列默认映射用于定位记录，不在 SET 中重复更新`。
  - 默认字段映射：同名非目标生成列映射并勾选（键列自动包含映射但标记 `is_key`，SET 时跳过键列）；目标 identity / 自动生成列（源类型或 `TableDesign` 标 identity/generated）默认**不勾选**（tooltip 说明目标自增/生成列默认不写，用户可手动勾选并提示 `OVERRIDING SYSTEM VALUE` 或服务器生成行为）。
  - 校验：已勾选字段中至少键列全部映射，且非键可更新字段数可为 0（若 0 个非键字段勾选，在步骤三禁用该表的 `更新` 动作，但允许插入/删除）；目标非键字段不能重复映射两个源字段。

### 6.4 比较引擎（`pipeline/data_sync.rs` + `value_cmp.rs`）

- **会话**：源、目标各自独立 `SharedSession`（即使同 `connection_id` 也不同 session）。源库与目标库分别设上下文。若 `table_designer`/目录可读，读取两端列元数据 `table_columns` 用于默认值与类型提示，写入一律走 `Scope` 限定。
- **比较单位**：每张已勾选且映射有效的表：
  - `source_table`、`target_table`；`key_pairs: Vec<(String src_key, String dst_key)>`；`value_pairs: Vec<(String src_col, String dst_col)>`（已勾选非键字段映射；为比较「是否不同」，需比较源侧对应非键值列；更新 SQL 只更新非键目标列）。
  - 投影列：源查询 `SELECT src_key1, ..., src_val1, ... FROM qualified_src [WHERE extra_filter? — 数据同步步骤 1 无自定义 WHERE 过滤，比较整表] ORDER BY src_key1 ASC, src_key2 ASC ... <fetch_page_clause>`；目标查询 `SELECT dst_key1, ..., dst_val1, ... FROM qualified_dst ORDER BY dst_key1 ASC ... <fetch_page_clause>`。
  - 若某列同时是键又是更新值，只在投影里取一次（键列参与排序，值列排除与键同名的源列——非键 `value_pairs` 定义为源列名不在 `src_key` 集合中的已映射字段）。
- **按键集批量探测比较（不假设两侧排序一致）**：
  - 源表和目标表各自用自己的 `ORDER BY 本侧键列 ASC` + keyset 游标单调分页，游标条件（`WHERE (k1 > v1) OR (k1 = v1 AND k2 > v2) OR ...`，展开式 `AND/OR` 跨方言通用，字面量按各自方言由 `format_dump_value` 生成；`fetch_page_clause(limit, 0)`）由各自数据库执行，Rust 侧从不在源键与目标键之间比较大小时，因此不受两侧 collation 差异影响。每页固定 `COMPARE_BATCH_ROWS = 1000` 行；返回行数小于 `limit` 即本侧结束。
  - **Insert / Update / Same 检测**：从源侧拉一批 `B`（≤1000）行（键列 + 已勾选非键值列）。在目标会话执行批量键探测：`SELECT 键列, 值列 FROM qualified_dst WHERE <键匹配本批键> ORDER BY dst_key...`——单列键用 `WHERE k IN (lit1, lit2, ...)`，多列键展开为 `(k1 = a AND k2 = b) OR (...)`；按 `max_statement_bytes` 拆成多条探测 SQL。把这批命中的目标行放进 `HashMap<KeyTuple, Vec<ExportValue>>`（≤1000 项）。遍历源批：未命中 → 差异 `Insert`；命中且非键值经 `canonical_eq` 不相等 → 差异 `Update`（记录源/目标两行值）；相等于 → `Same`（计数）。
  - **Delete 检测（目标多余行）**：目标表同样用单侧 keyset 游标拉一批 `B` 行（键列 + 已勾选非键值列），去源会话执行同样的批量键探测得到源侧存在的键集合；目标有而源没有的键 → 差异 `Delete`（保留目标行值供预览与删除语句使用）。
  - **内存与往返**：任意时刻内存只有当前两侧批次（各 ≤1000 行），不随表大小增长；内存中只处理批内键，`KeyTuple` 的规范化编码（整数十进制串、字符串原字节、`Bytes` hex）使 HashMap 查找不受两侧值表示差异影响。键列按相等匹配，天然不受源/目标 collation 对排序的影响。代价是每批一次对向键探测查询（主键/索引命中，毫秒级往返）。取消或断连时按批粒度立刻停止。
  - 若某侧表无主键：单侧游标改为 `ORDER BY <第一个字段>` 且需要真正的唯一排序键；无主键表在步骤二给出提示，仍使用 `OFFSET` 分页（`fetch_page_clause(limit, offset)`）逐批对齐探测（同一时刻仍只持有一批）。

- **值相等规范（`value_cmp::canonical_eq`）**：仅对非键映射值列按源/目标列类型提示比较：
  - `Null` 仅等于 `Null`；`Bytes(a)` 等于 `Bytes(b)` 当且仅当字节完全相等（若一侧 `Bytes` 一侧 `Text` 且该列是二进制类型，支持把文本按 hex（带或不带 `0x`/`X`）解析相等？驱动已把二进制读成 `Bytes`，不做跨类型猜测：`Bytes` 与 `Text` 不相等，除非文本恰为十六进制且列类型为 binary 时再兼容解析——首版规则简单明确：`Bytes` 仅等于 `Bytes`，其余走下面规则）。
  - 数值比较（源列 `TypeKind` 为数值或两侧都是 `Int`/`Numeric` 时）：`Int(i)` 转十进制字符串，`Numeric(s)`/`Text(s)`（仅当 `is_plain_sql_number(s)` 为真）按十进制规范化比较：去 `+`、去整数前导零、小数部分去尾部零（全零小数去小数点）、`-0` 归一为 `0`，再比较符号、整数部、小数部字符串（不用 `f64` 防精度丢失，`1.00` == `1`，`100` != `100.01`）。非合法数字文本退回字符串原值比较。
  - 布尔比较（源列布尔类型或 `Bool`）：`Bool(true)`、`Int(1)`、`Text("1"/"true"/"TRUE")` 归一为真，`Bool(false)`、`Int(0)`、`Text("0"/"false"/"FALSE")` 归一为假。
  - 日期时间文本规范化：仅归一分隔符（`T` → 空格）与去掉小数秒尾部全零尾零（如 `"2026-01-01T12:00:00.000000"` == `"2026-01-01 12:00:00"`），其他时区/格式差异按文本比较不相等（避免误判跨时区值），文档写明此规则与单测。
  - 其余 `Text` 按原字符串精确比较（保留首尾空格差异）。
  - 注意 MySQL `UPDATE` 报告的是 changed rows 而非 matched rows（`progress.md` 已知项）：数据同步的 `已更新` 计数在部署阶段以「脚本成功执行条数」或数据库返回影响行数分别记录（消息日志报告 `执行成功语句数`，预览阶段差异计数用比较引擎算出的差异行数，两者语义不同在 UI 分别标注清楚：步骤三列标题是「更新」（将更新的记录数），部署日志统计是执行语句成功/失败数）。

### 6.5 步骤三：查看数据比较结果（`DataSynchronizationCompareModule`）

- **比较过程**：点 `比较 & 预览` 后，窗口弹出模态比较进度对话框（`compare_progress.rs`：`480×177` pt，标题与说明 `正在比较数据库...`，当前对象标签显示正在比较的表与阶段 `正在获取字段`/`正在获取源表的信息`/`正在获取目标表的信息`/`正在比较 "%s" 的数据`（这些文案在 `Localizable_Misc` 中逐字存在，en key 按对应英文构建），进度条不定进度或按已完成表/总表百分比，右下 `取消` 按钮）。取消后丢弃本次部分结果，留在步骤二（或保留上次已完成结果，规格：取消保留上一次完整比较结果，若是首次比较则留在步骤二并 toast 已取消），后台立即取消源/目标查询句柄。
- **完成结果模型**：
  - `TableSyncSummary { source_name, target_name, insert_count, update_count, delete_count, same_count, structure_warning: Option<String>, error: Option<String>, enabled_insert, enabled_update, enabled_delete, selected: bool, preview_rows_cached: usize, preview_truncated: bool, excluded_record_keys: HashSet<KeyTuple> }`。
  - `enabled_insert/update/delete` 初始取步骤 1 三个选项值；若某表 `update_count == 0` 或未映射非键字段则该表更新 checkbox 禁用。
  - 差异行记录（用于生成脚本与预览）：每行差异存 `DiffRecord { kind: Insert|Update|Delete, key: KeyTuple, source_vals: Option<Vec<ExportValue>>, target_vals: Option<Vec<ExportValue>> }`。为防止超大差异撑爆内存，设置**每表差异行内存上限 `MAX_IN_MEMORY_DIFFS_PER_TABLE = 200_000`**：比较中差异行超出该上限时，引擎停止把后续差异行存入内存 `Vec`（继续完成全部计数统计使总数准确），同时设置 `overflowed_to_spill = true`——超限时将全量差异（含前 20 万行已缓冲部分一次性 flush）写入**任务私有临时 spill 文件**（`std::env::temp_dir()/naviduck-xfer-<pid>-<uuid/random>/diff-<table_hash>.bin` 用 `serde_json` 行分隔流式写入，任务结束或窗口关闭清理临时目录；文件权限默认用户私有）。部署脚本生成与脚本编辑列表若遇到超 20 万条语句，同样采用流式读取 spill 文件顺序生成部署并支持「编辑脚本」时明确提示「差异行数过大，排序编辑窗口仅展示前 20,000 条预览，完整脚本仍可复制/导出或在执行时全量执行」——
    为控制首版复杂度并防止脚本页 OOM，把规则定得更清晰且完全可实现：
    - **所有差异行直接流式写入任务临时 JSONL spill 文件**（内存只保留当前 1000 行批缓冲 + 按表聚合索引偏移量，或简单起见**不做随机索引**：步骤三预览只缓存前 `10_000` 行差异用于快速翻页展示 + 计数精确；当用户点 `下一步` 生成部署脚本时，从 spill 文件流式逐行读取，应用「表勾选、三类动作勾选、逐行排除 `excluded_record_keys`」过滤后生成有序部署语句；若过滤后部署语句数 ≤ `50_000` 条则在内存 `Vec<DeployStatement>` 中供完整展示/排序编辑；若 > `50_000` 条则内存只保留前 `50_000` 条供预览和编辑，剩余部分在执行部署时从 spill 文件按同一过滤与顺序流式追加执行，界面在步骤四顶部显示明确提示横幅 `脚本共 N 条，界面展示前 50,000 条；执行时将运行全部勾选的语句`）。
    - **若用户在超 `50_000` 条模式下使用「重新排序脚本」或复制全部/查询编辑器打开**：`复制脚本到剪贴板` 和 `在查询编辑器打开脚本` 可以流式拼接全部勾选 SQL 文本（剪贴板太大时上限警告 `SQL 文本超过 64 MiB，已截断/仅复制前 50,000 条`——设明确上限 `64 MiB` 防止把系统剪贴板撑爆；`在查询编辑器打开脚本` 同样最多打开 `20,000` 条并 toast 说明），而点 `开始` 执行始终按完整过滤集（含手动顺序调整的前部 + 后续流式部分按原顺序追加——如果用户重排了前 5 万条，全量执行顺序以「已编辑的内存语句」+「未展示剩余语句按 spill 原顺序」拼接并在提示横幅写明，规则确定可测）。
    - 临时 spill 文件使用 `serde_json::to_writer` 逐行写 `DiffRecord`（`ExportValue` 已 derive Serialize/Deserialize，可直接序列化，Bytes 自动序列化为数组或 hex 由 serde 默认——文件临时且私有，性能足够；大 BLOB 行若 spill 文件总量超过 `2 GiB` 则停止缓存明细并提示仅统计？首版加安全上限：单任务临时 spill 总量上限 `4 GiB`，接近上限时报明确错误中止比较并清理临时文件，不静默丢行）。任务结束/取消/重新比较/窗口释放时删除临时目录（`std::fs::remove_dir_all` 仅限自己创建的带 pid+随机子目录，路径由程序生成不来自用户输入）。
- **步骤三布局**（nib 上表 `750×190` + 下区 `750×310`）：
  - 顶部表摘要表（高度约 `190pt`，虚拟化行）列：`☑`（表级全选/部分选中三态复选框，勾选状态 = 该表至少一条可执行差异记录被勾选）、`源表`、`目标表`、`插入`（数量，列头右对齐）、`更新`（数量）、`删除`（数量）。相同表（差异全 0）在 `显示相同的表和其他 = false` 时隐藏；有 `structure_warning` 或读取失败 `error` 的表默认不勾选、显示警告图标和错误 tooltip（错误详情可右键「查看错误」或状态栏显示）。
  - 表行勾选与动作勾选：选中表后，表内记录列表带自己的过滤与勾选；提供表上方动作快捷复选框或右键菜单 `全选`、`取消全选`、`仅选插入`、`仅选更新`、`仅选删除`（对应帮助「所有动作均已勾选。你可以取消勾选你不想应用的复选框」——在选中表的记录工具行右侧放 3 个小复选框 `插入`/`更新`/`删除` 控制当前表的这三类动作勾选，切换时批量勾选/取消该表对应类型的全部记录（更新 `excluded_record_keys`），比藏右键直观且可测）。
  - 下部工具行（nib `All Rows` 下拉 `{20,279},{166,21}` + 右侧分页控件 `{364,279}`）：
    - 左侧过滤器下拉（`Select` 或下拉按钮）6 项精确文案：`所有行`（`All Rows`） / `不同`（`Difference`） / `插入`（`Insert`） / `更新`（`Update`） / `删除`（`Delete`） / `相同`（`Same`），默认 `不同`（`Difference`——帮助：默认显示所有不同记录）。行为：`所有行` 需要同时显示相同行——由于相同行流式经过不一定全存 spill（spec 优化：spill 只存差异行，相同行计数不存明细！则 `相同` 过滤器若无明细时如何处理？规则：比较时默认把 `Same` 行明细也写入 spill？100 万相同行也写 spill 浪费 IO。规定：只有 `insert/update/delete` 差异行写入 spill；`相同` 明细不写盘，当用户在预览过滤器选 `相同` 或 `所有行` 时，界面提示并提供一次按需查询加载当前页相同行——为免复杂分页，**规格默认把 Same 明细在有界前 `10_000` 行预览缓存里保留，且 spill 记录所有四类（insert/update/delete/same）仅当表差异非零或过滤器需要时**——太绕。
      **简化定案**：预览行视图数据源 = 比较时保留的**有界行样本缓存（每表最多 `20_000` 行记录，按源/目标读取顺序均匀截取或前 20,000 行）** 用于 `所有行`/`不同`/`插入`/`更新`/`删除`/`相同` 六档即时过滤；同时**全部差异行（insert/update/delete）写入 spill 文件**保证部署 100% 完整；`相同` 档在样本缓存内展示相同行并在超过缓存上限时标注 `仅显示前 20,000 行样本`。六档过滤器立即可用、纯内存查询 O(缓存大小)、逻辑统一、无额外数据库往返！差异计数列显示的是**全表精确差异计数**，样本缓存截断不影响部署，界面在预览超上限时显示灰色提示 `预览最多缓存每表前 20,000 行，部署包含全部差异`。干净、好测、无歧义，就这么写！）
    - 右侧分页控件（针对下部源/目标对比网格当前过滤结果，页大小默认 `100` 行/页，可选/输入正整数；翻页按钮 tooltip 精确文案：`第一页`、`上一页`、`下一页`、`最后一页`；中间页码输入框与 `条记录（每页）` 标签；按钮在无数据或首/末页禁用）。
  - 下部并排对比网格（左右两块等宽 `flex_1` 面板，左标题栏显示源图标 + 源表名，右标题栏显示目标图标 + 目标表名；每个面板一个只读网格表格）：
    - 行对齐规则（`Insert` 源有目标无 → 左行显示源数据，右行对应位置留空；`Delete` 目标有源无 → 左行空或置灰占位，右行显示目标数据；`Update` 两侧同行键对齐并排显示；`Same` 两侧相同；列数按映射的非键+键显示列对齐，每行左侧多一个行勾选框列只画在左面板行首或统一用共享行选择——用**一个共享外层行列表 + 行内两栏各渲染 cells** 比两个独立 Table 同步选中滚动简单得多：自绘虚拟化或分页行容器（已分页最多 100~500 行/页，直接渲染当前页行无需重虚拟化！每页默认 100 行，DOM 节点数可控），每行左侧 checkbox + 左侧字段 cells + 中间分隔 + 右侧字段 cells，左右行天然一一对齐且点击任意行同步高亮选中）。
    - 单元格显示：值按表格网格惯例展示（NULL 斜体灰字 `(NULL)`、`Bytes` 显示 `(BLOB) n bytes` 样式占位或 hex 前 16 字节预览——注意 `ExportValue::Bytes` 有真实长度，显示 `0x` 前 16 字节 hex + 长度摘要或 `<Binary n bytes>`（用 i18n 格式模板），完整字节不参与文本截断崩溃；文本含换行折叠为单行空格；每格 `truncated`（网格单元格不加悬停提示按 AGENTS.md 规则，但双击或选中行在下方/辅助查看器看全文——规格单元格只截断不加 hover tooltip 遵守 AGENTS 性能规则）。
    - 差异高亮：当前行中值不同的字段单元格背景用 `palette(cx).grid_edited`；`Insert` 行左侧行号/标记图标或整行淡背景 `palette(cx).grid_inserted`，`Delete` 行整行背景 `palette(cx).grid_deleted`（选中行时保留勾选框与前景对比度，`palette(cx)` 非 Navicat 主题回退已在现有 palette 处理）。
    - 单元格勾选交互：行首复选框勾选 = 该差异记录参与部署（`Insert` 插入、`Update` 更新、`Delete` 删除）；`Same` 行复选框禁用（无部署动作）。被取消勾选行的前景变灰，键加入该表 `excluded_record_keys`（切换后实时更新内存预览选中数和表头三态 checkbox）。
    - 右键菜单（在容器上用自定义右键处理并遵守 `AGENTS.md` 右键焦点坑：捕获阶段 `stop_propagation` 防 `DataTable` 空菜单抢焦点、先聚焦视图再 `NativeMenu` 或用自建菜单）：`全选`、`取消全选`、分隔线、`显示辅助查看器`。注意 `DataTable` 组件右键坑（`AGENTS.md` 说明 `DataTable` 空菜单抢焦点问题）——因此步骤三行对比区**不用 `DataTable`**，直接基于普通 flex 行渲染（已分页，性能无忧），右键捕获更可控；表摘要列表行数通常几十到几千，若用 `DataTable` 同样按 `AGENTS.md` 处理右键捕获或直接用自建行列表。规格指定步骤三两个列表都用普通虚拟化/分页行渲染组件，避开 `DataTable` 空右键菜单问题。
  - **辅助查看器（`Show Assistant Viewer`）**：选中一条或多条行（行点击选中，`⌘`/`Control` 点击多选）后右键点 `显示辅助查看器`（或双击行）：打开一层子弹窗（`640×480` 暂定，宽按 `transfer` 对话框夹紧规则处理）展示所选行逐字段纵向对照表：`字段`（源字段名 ↔ 目标字段名）、`源值`、`目标值`、`差异`（相同/不同标签）；不同行用 `grid_edited` 背景；多选多行时顶部行选择下拉或上一个/下一个切换当前行，底部显示 `第 i / N 行`；关闭后焦点回到比较结果区。

### 6.6 步骤四：编辑和运行脚本（`data_sync_4.html` + `SynchronizationDeploymentScriptModule`）

- 顶部内部选项卡或分段切换两个视图：`部署脚本`（`Deployment Script`）与 `消息日志`（`Message Log`）（与结构同步共用 `deploy_panel.rs`）。
- `部署脚本` 视图：
  - 工具行按钮（按 nib 菜单项与帮助页表格全部提供，分组为左侧直接可见按钮 + 「更多」下拉或全部横向紧凑按钮；`816` 宽可放下 4 个小按钮 + 右侧开始按钮）：
    1. `部署选项`（按钮/菜单项打开部署选项弹窗）
    2. `重新排序脚本`（帮助页菜单叫 `重新排序脚本`，帮助表格叫 `编辑脚本`；按钮标签用 `重新排序脚本`，打开的窗口标题用 `编辑部署脚本`）
    3. `复制脚本到剪贴板`（成功后 `cx.write_to_clipboard` + toast `已复制`；超过 §6.5 上限截断时通知明确说明）
    4. `在查询编辑器打开脚本`（组装 SQL 文本后经 `dispatch_in_main_window(Box::new(OpenQueryDraft { connection: target_conn_id, database: target_db, schema: target_schema, sql }))` 在主窗口打开新查询草稿；脚本超过 `20,000` 条时按 §6.5 上限截取并 toast 提示）
  - SQL 脚本视图：只读等宽滚动文本区（按当前勾选表与记录、当前语句顺序生成；无选中脚本时显示空态提示 `没有可执行的脚本`）。按 `table` 分组排序默认顺序（生成时顺序：按步骤三表格显示顺序或源表名字母序？Navicat 默认按比较顺序；规格默认顺序 = **表按源表名字母升序，同表内按 `插入` → `更新` → `删除` 顺序**（或按操作顺序？为可预测与测试断言，定为表名升序 + 表内 Insert → Update → Delete 顺序），每条语句一个 `DeployStatement { label: "<table>: <动作摘要>", sql: String }`）。
- 部署选项弹窗（`DataSynchronizationDeploymentOptionModule`，`544×181`，标题 `部署选项`）4 个复选框（精确 `.strings`）：
  | 字段 | 英文 | 中文 | 默认值 | 门控与行为 |
  | --- | --- | --- | --- | --- |
  | `use_transaction` | Use transaction | 使用事务 | `true` | 发生错误回滚当前事务；`Dialect` 会话支持事务时启用（全部 6 关系驱动支持事务语句） |
  | `continue_on_error` | Continue on error | 遇到错误时继续 | `false` | 遇可恢复错误继续后续语句；`outcome_unknown` 强制中止 |
  | `batch_multiple` | Run multiple queries in each execution | 在每个运行中运行多个查询 | `false` | 仅目标 `DialectFeatures::supports_multi_statement_batch` 为 true 时启用，否则禁用并提示原因；开启后每次执行把最多 `100` 条语句（且总字节 ≤ `256 KiB`）用 `;` 合并一次执行 |
  | `log_queries` | Include deployment query in message log | 在消息日志中包含部署查询 | `false` | 开启后每执行一条/批部署查询把 SQL 文本追加到消息日志；关闭时只写执行进度、成功/失败摘要和出错语句原文（出错语句总是写入日志以便定位） |
- `编辑部署脚本` 弹窗（`SynchronizationSQLEditingPanel`，`754×561`，标题 `编辑部署脚本`）：
  - 顶部左侧两个箭头图标按钮 `24×24`（`arrow-up` / `arrow-down`，nib 两个 `24×24` 按钮）+ 可选置顶/置底菜单；表格占满主体（nib `754×458`），底部右侧 `取消` 与 `确定`（`66×24` 基准高度，宽 `66pt`）。
  - 表格列（nib 2 列 + 右键 `全选`/`取消全选`）：第 1 列复选框（是否包含该条脚本，默认全勾选），第 2 列 `文本`（SQL 单行等宽文本，`truncated` + `min_w_0`，悬停显示完整 SQL——此表非网格高频滚动单元格，允许悬停 tooltip）与序号列（窄列宽 `48pt` 显示顺序号）。
  - 交互：单击选中行、⌘ 点击多选、右键 `全选` / `取消全选`；选中行按 ↑/↓ 按钮上移/下移一位（多选整体块移动保持相对顺序），支持双击 `文本` 单元格弹出 SQL 编辑小输入或在底部展开多行 SQL 编辑框修改当前语句文本（规格：底部选中行下方放可折叠或常驻单行/多行 SQL 文本编辑框，修改后 `确定` 保存进语句列表，提供 `还原原始语句` 按钮恢复该条原始 SQL；规则清晰可测）。
  - `确定` 把编辑后的 `Vec<DeployStatement>` 顺序与勾选状态写回步骤四脚本状态，`取消` 放弃本次弹窗内编辑。

### 6.7 执行与消息日志（`pipeline/deploy.rs`）

- `消息日志` 视图（`SynchronizationMessageLogModule`）：顶部 4 组标签/值（`标签` 4 行）显示 `总计` / `成功` / `失败`（或错误） / `时间`（耗时秒），分隔线下方只读等宽滚动日志文本区（日志行数上限 `20,000` 行，超出丢弃最旧行并显示首行提示 `（日志过长，已省略较早条目）`）。
- 点 `开始`：禁用脚本编辑/排序与选项修改；脚本页与消息日志页保持可切换查看。执行器 `run_deploy_script` 在目标专用会话（独立 `SharedSession`）上运行：
  - 先 `prepare_database` 到目标库/模式，记录 SQL 会话上下文；若 `use_transaction` 执行 `BEGIN`（`dialect.begin_transaction()`）。
  - 逐条或按 `batch_multiple` 合批执行（检查 `cancel` 和 `pause`）；每条/批记录耗时与结果；出错时：
    - 若 `is_session_lost() || is_outcome_unknown()` → 立即中止整个任务，`report.aborted_unknown = true`，日志打原始错误，不重连不重放。
    - 否则若 `continue_on_error == false` → 若事务开启执行 `ROLLBACK` 并停止，报告回滚（数据同步 DML 在支持事务的表上可整体回滚；非事务表如 MyISAM 服务器自动部分提交，日志按 `DialectFeatures`/表引擎实际能力诚实报告执行状态，提示「当前表可能不支持事务回滚」）。
    - 若 `continue_on_error == true` 且事务开启且 `errors_abort_transaction` → 执行 `ROLLBACK TO SAVEPOINT`（每条语句前 `SAVEPOINT sp_i`），累加 `failed` 后继续；成功项保留在事务内最后 `COMMIT`。
  - 完成后 `COMMIT`（若事务仍开启且未整体回滚）；写总结日志用 `Localizable_Misc` 语义 `完成部署（总计：%s，成功：%s，失败：%s）`（zh：`完成部署（总计：{total}，成功：{succeeded}，失败：{failed}）`，en：`Deployment finished (total: {total}, succeeded: {succeeded}, failed: {failed})`）；若失败 > 0 显示黄色/红色摘要（`完成，但发生错误` / `失败`），全成功显示绿色摘要（`比较完成` / `同步完成` 视操作）。
  - 完成后发 `Workspace::global(cx).update(cx, |ws, cx| ws.database_changed(target_conn_id.clone(), cx))`，让打开的表查看器按既有机制收到刷新通知。

---

## 7. 结构同步（`F-XFER-003`）

### 7.1 窗体与步骤流转

- 窗口默认 `816×690`，最小 `655×593`（`StructureSynchronizationWindowController/NSMinSize`），标题 `结构同步` / `Structure Synchronization`。
- 3 步：1 `选择连接和比较选项`（步骤一）→ 2 `查看结构比较结果`（步骤二）→ 3 `编辑和运行脚本`（步骤三，标题沿用 `data_sync_4` 语义或 `编辑和运行脚本`）。
- 底栏左侧：
  - 步骤 1：`ProfileBar` + `选项` 按钮（nib `Options` `{235,20}`）。（nib 还有 `Manage Connections` 按钮：在步骤一底部提供 `管理连接` 小按钮，点击经 `dispatch_in_main_window` 触发既有 `ManageConnections` Action 打开连接管理窗口，与 `SynchronizationWindowController` 的 `Manage Connections` 对应——检查 `ManageConnections` Action 在 `naviduck-app-state::actions` 存在（`reverse/wizard.rs` import 了 `ManageConnections`），直接派发 `ManageConnections` 转主窗口即可）。
  - 步骤 2：左侧放 `按操作分组` 下拉按钮（`Select` 或下拉菜单，两项 `按操作分组` / `按对象类型分组`，默认 `按操作分组`——nib `Group by Operation` 初始选中）。
  - 步骤 3：`ProfileBar`（运行中禁用）。
- 底栏右侧：
  - 步骤 1：`比较`（主按钮，宽 `80~90pt`；`Back` 在步骤 1 禁用或不显示；nib 有 `Back`/`Compare`/`Recompare`，规格步骤 1 显示 `比较`，不显示无效 `上一步`）。启用条件：源与目标连接已选、目标与源 `Family::Relational`、双方 `dialect.features().table_designer == true`（Oracle 禁用并在按钮旁显示原因文本）、`source_dialect.structure_sync_compatible(target_dialect)` 为 true（不同族禁用并提示「结构同步要求源和目标属于同一数据库类型族；跨类型迁移请使用数据传输」）、源目标 `(connection, database, schema)` 不完全相同（完全相同则按钮禁用提示「源和目标相同，无需同步」）。
  - 比较运行中：弹出比较进度模态（`480×177`）并禁用窗口控件；比较完成后进入步骤 2。
  - 步骤 2：右侧 `上一步`（回步骤 1 保留比较结果，可改连接/选项；改连接后旧比较结果标记过期需重新比较，规格简化：从步骤 2 回步骤 1 时若修改了源/目标/选项则清空比较结果回步骤 1 状态；未修改直接点「比较/重新比较」可复用或重算——为简单明确：底部右侧提供 `上一步`、`重新比较`、`下一步`（进入步骤三部署脚本））。`重新比较` 使用当前选项立即重新执行比较并留在步骤 2 刷新结果（nib 右下 `Recompare` 按钮）。
  - 步骤 3：未运行 `上一步`（回步骤 2）+ `开始`；运行中 `暂停`/`继续` 不用于结构同步？nib `StructureSynchronizationWindowController` 也有 `Pause`/`Stop` 按钮，规格支持批间 `暂停`/`继续` 与 `停止`（DDL 在语句边界暂停，已在执行的单条 DDL 等其完成或取消；非事务 DDL 暂停提示已执行部分不回滚）；执行完成后 `重新比较`（回步骤 2 重新拉取实时结构对比验证是否已无差异）+ `上一步`。

### 7.2 比较选项弹窗（`StructureSynchronizationOptionModule`，`660×590`）

在所属窗口内 `window.open_dialog`（标题 `选项` 或 `比较选项`：nib heading `Compare Options` → `比较选项`，窗口标题用 `选项` 与工具窗口按钮一致；规格标题用 `比较选项` 更清晰，顶部粗体标题 `比较选项`）。尺寸理想 `660×590`（按父窗口视口夹紧、内容区滚动、底部 `取消`/`确定` 固定）。

选项分组与默认值（`StructureCompareOptions` 存于 `naviduck-model::transfer`，字段均为 bool，`identifier_case` 为枚举）：

**表与子项（层级缩进：一级 `x` 无缩进，表子项左缩进对应 `188 - 168 = 20pt` 用 `ml` spacing token 或 `px` 由 token 定义）**：

| 字段 | 英文（nib） | 中文（nib `.strings`） | 默认 | 能力门控（源与目标需同时满足） |
| --- | --- | --- | --- | --- |
| `tables` | Compare tables | 比较表 | `true` | `object_kinds` 含 Table；关闭时禁用全部 10 个表子项复选框（显示 `.checked(val && enabled)` 或保留勾选但禁用灰色，行为同 M7 `CompareOptionsDialog` 用 `checked(val && enabled)` 视觉清晰） |
| `primary_keys` | Compare primary keys | 比较主键 | `true` | `tables` 子项；表内 PK 差异 |
| `foreign_keys` | Compare foreign keys | 比较外键 | `true` | `tables` 子项；外键差异在 FK 拓扑顺序生成 ADD/DROP |
| `indexes`（表下） | Compare indexes | 比较索引 | `true` | `tables` 子项；表上普通二级索引差异 |
| `excludes` | Compare excludes | 比较排除 | `true` | 子项；仅双方 `supports_exclude` 启用（PG） |
| `uniques` | Compare uniques | 比较唯一键 | `true` | 子项 |
| `checks` | Compare checks | 比较检查 | `true` | 子项 |
| `charset` | Compare character set | 比较字符集 | `true` | 子项；表字符集/默认排序规则（`normalize` 中 `charset`/`collation` 合控于该开关） |
| `auto_increment` | Compare auto increment value | 比较自动递增值 | `true` | 子项；列 auto_increment 属性（注意该选项名是 `自动递增值` 但 Navicat 帮助页描述为「比较表的自动递增值」，索引/自增列属性由 `table_design` 处理；表 `AUTO_INCREMENT=n` 当前计数器值比较属于 `sequence_last_value`/`table_options`，规格把该开关绑定到列自增属性与表选项中的自增值比较开关一致，默认开） |
| `partitions` | Compare partitions | 比较分区 | `true` | 子项；仅双方 `supports_partitions` 启用 |
| `table_options`（子项） | Compare table options | 比较表选项 | `true` | 子项；表引擎/其他表选项差异（受 `include` 范围按 `table_option_style` 支持） |

**一级其他选项（nib x=168 一级行）**：

| 字段 | 英文 | 中文 | 默认 | 门控 |
| --- | --- | --- | --- | --- |
| `views` | Compare views | 比较视图 | `true` | 双方 `object_kinds` 含 `View`（nib 此框 cf2 为 0，但 Navicat 常用默认开视图比较；规格显式默认 `true` 并注明） |
| `functions` | Compare functions | 比较函数 | `true` | 双方 `object_kinds` 含 `Function`（涵盖 Function 与 Procedure：用 `routine_definition_kind` 区分函数/过程并支持分别比较，全部归入 `functions` 开关或把过程也归入函数开关——规格：`functions` 控制函数与过程，对象树中类型徽标分别显示「函数」与「过程」） |
| `standalone_indexes`（对应 nib 第二个 `Compare indexes`） | Compare indexes | 比较索引 | `true` | 仅双方 `object_kinds()` 含 `ObjectKind::Index`（如 SQLite/PG 支持目录列独立索引时；无独立索引目录种类时**隐藏**该重复标签行，避免用户看到两个同名「比较索引」困惑——记入规格适配说明：nib 两个同名 `Compare indexes` 中，表内那个始终显示在表子项；独立索引行仅在 `object_kinds` 包含 `Index` 时显示，SQLite 显示为独立索引（因为 SQLite 的索引是 `sqlite_master` 独立对象，虽表内 `indexes` 已含 SQLite 索引定义，`standalone_indexes` 与表内索引同时勾会重复建索引！防重复规则：**若表 `tables` 开启且 `indexes`（表下索引）开启，独立索引项自动不重复生成 `CREATE INDEX`——schema_diff 对表上已比较的索引去重，只对不属于已选表（例如表 `tables=false` 时的独立索引）或显式独立索引项生成；为避免逻辑复杂，规格决定：M8 不显示第二个独立 `Compare indexes` 行，所有表上普通索引统一由表下 `比较索引` 控制（包括 SQLite），`ObjectKind::Index` 在独立索引列表中仅当 `tables == false && indexes` 时补充处理，UI 只保留一个 `比较索引`（表下子项）。写入偏差/适配说明，消除双同名歧义与重复 DDL 风险。）** |
| `sequences` | Compare sequences | 比较序列 | `true`（仅支持序列时启用并默认开） | 双方 `object_kinds()` 含 `Sequence` 且 `dialect.lists_kind(ObjectKind::Sequence, driver_name, server_version)` 为 true 时启用（MariaDB 10.3+ 启用、MySQL 8 禁用；PG 启用） |
| `triggers` | Compare triggers | 比较触发器 | `true` | 双方表触发器/独立 `Trigger` 支持（表设计快照 `triggers` 或 `object_ddl`；无独立 Trigger 目录时通过表快照 `triggers` 比较并归入触发器差异，表下触发器变更并入该表 `Modify` 或独立触发器项——规则：表快照已含 `triggers` 比较在表 `Modify` 内体现，不重复生成独立 DROP/CREATE TRIGGER 两次；`triggers` 开关控制 `TableDesign` 中 `triggers` 字段参与差异与 `create_sql`/`plan` 是否含触发器） |
| `events` | Compare events | 比较事件 | `true` | 双方 `object_kinds()` 含 `Event` 且 `object_ddl` 可读（MySQL/MariaDB 启用；PG/SQLite 无 Event 目录自动禁用或隐藏——规格：不支持的事件种类禁用并勾选无效，复用统一置灰规则） |
| `storage` | Compare tablespace and physical attributes | 比较表空间和实体属性 | `true` | 目标支持表空间/存储选项时启用（PG `table_option_style` / MySQL tablespace 属性），其他禁用 |
| `rules` | Compare rules | 比较规则 | `false` | 内置方言无规则目录能力 → 禁用（tooltip 说明不支持规则比较） |
| `definer` | Compare definers | 比较定义者 | `false` | 例程/视图定义者比较（默认 `false` 避免不同服务器用户名差异造成伪差异） |
| `use_cascade` | Drop with CASCADE | 用级联删除 | `false` | 仅双方 `supports_drop_cascade` 启用；控制 DROP 语句是否带 `CASCADE` |
| `sequence_last_value` | Compare sequence last values | 比较序列最后值 | `false` | 序列当前值/last_value 比较（开启时生成 `ALTER SEQUENCE ... RESTART WITH ...` 类语句——**跨库执行 `setval` 语义**：PG 用 `setval(seq, val)` 查询/语句或 `ALTER SEQUENCE ... RESTART`（注意 `ALTER SEQUENCE RESTART` 非事务安全在并发写时有风险，DDL 部署场景可接受并日志警告）；仅 `sequences` 启用且方言提供序列重置 SQL 能力方法 `sequence_restart_sql(qualified, value)` 时启用，默认 `None` 则禁用。首版在 `Dialect` 加 `sequence_restart_sql`（默认 `None`，PG 实现 `Some(format!("SELECT setval('{}', {}, false))", ...))` 或用 `ALTER SEQUENCE ... RESTART WITH`——PG `ALTER SEQUENCE name RESTART WITH n` 简单标准 DDL 可在部署脚本列表中直接显示，PG 支持；MySQL 不支持序列，MariaDB 序列 `ALTER SEQUENCE ... RESTART` 支持由各自 dialect 方法给出，默认 `None` 自动禁用） |

- `比较排序规则` 不在 nib 单列（帮助页 `structure_sync_1.html` 文字列了「比较排序规则」，nib 合并进 `比较字符集`）：规格在 `charset` 开关中同时控制 charset 与 collation（帮助与 nib 协调，偏差/说明注明）。
- 底部 `标识符大小写相关:`（nib `Identifier Case Sensitivity:` → `标识符大小写相关:`）标签 + `Select` 下拉，三项精确中文：`默认` / `大小写相关` / `不区分大小写`（英文 `Default` / `Case Sensitive` / `Case Insensitive`；注意菜单 strings 给的是 `大小写相关` 和 `不区分大小写`，其中 `Case Insensitive` 与 `Ignore` 语义对应忽略大小写——`IdentifierCase::{ServerDefault, Respect, Ignore}` 映射：`默认`→`ServerDefault`、`大小写相关`→`Respect`、`不区分大小写`→`Ignore`）。默认 `ServerDefault`（`is_case_sensitive(dialect)` 逻辑：PG 未加引号折叠大小写规则——沿用 M7 `CompareOptions::is_case_sensitive` 的语义：默认时按 `dialect.features().folds_unquoted || folds_unquoted_upper` 判断）。

### 7.3 实时结构快照与比较引擎（`naviduck-schema::schema_diff`）

**为什么不直接调 `naviduck-er/src/sync/mod.rs`**：该文件属于 feature crate `naviduck-er`（`naviduck-transfer` 不能依赖），且其 `CatalogSnapshot`/`ModelTable`/`ModelDefinition` 耦合了 `.nmodel` 模型文档、`WorkspaceDoc` 模型角色与模型比对模式。`F-XFER-003` 的输入是**两个实时数据库作用域**（live DB ↔ live DB），因此在纯数据/驱动层 crate `naviduck-schema` 新建独立的 `schema_diff` 模块，直接基于本 crate 已测的 `table_design`（`TableDesign`、`TableSnapshot`、`load`、`plan_with`）与 `object_design`/`Dialect` 写实时对比，M7 既有 `naviduck-er` 代码零改动、零回归风险。

纯数据结构（全部在 `naviduck-schema/src/schema_diff.rs`，不引用 GPUI）：

- `LiveTableSnapshot { pub name: String, pub design: TableDesign, pub snapshot: Option<TableSnapshot>, pub ddl: String, pub comment: Option<String>, pub parse_error: Option<String> }`
  - 加载单表：调用 `table_design::load(rel, scope, name)`（内部读 `table_columns`/`table_children`/`foreign_keys`/`object_ddl`/`table_options_sql` 等）得到 `TableSnapshot`（含 `design`、`ddl`、`triggers`）；`ddl` 字段取 `TableSnapshot.ddl` 或 `object_ddl(scope, Table, name)`。加载失败某张表记录 `parse_error`/`error` 而不中断整个库比较（该表项标为 `不可比较`，默认不勾选，展示错误原因；若 `list_objects` 本身失败则整个比较任务失败返回原始 `DbError`）。
- `LiveDdlObject { pub kind: SchemaItemKind, pub name: String, pub match_key: String, pub ddl: String, pub normalized_ddl: String, pub error: Option<String> }`
  - 用于视图、物化视图、函数/过程、序列、事件、（可选）独立触发器/索引等非 `TableDesign` 对象；`ddl` 取 `r.object_ddl(scope, ObjectKind::..., name)`；空 DDL 或非空错误记入 `error`。
  - `match_key`：默认按 `identifier_case` 规范化后的名称；函数/过程在 `object_kinds` 只有 `Function` 目录时用 `routine_definition_kind(&ddl, dialect.lex())` 区分 `Function` 与 `Procedure` 子类（子类不同不匹配为同名项，各自按 Create/Delete 处理）。PG 重载例程若 `list_objects` 同名返回多项：`name` 冲突时按 `ObjectInfo.properties` 中的稳定参数签名（如存在）拼 `match_key`，否则将同名多项标记为 `ambiguous = true`、比较状态 `不可比较` 且不默认勾选（不覆盖 HashMap 静默丢项）。
- `LiveSchemaSnapshot { pub database: String, pub schema: String, pub tables: Vec<LiveTableSnapshot>, pub objects: Vec<LiveDdlObject> }`
  - 异步加载器 `load_live_snapshot(rel: &mut dyn Relational, scope: &Scope, opts: &StructureCompareOptions, driver_name: &str, server_version: &str, include_system: bool, cancel: &AtomicBool, on_progress: &mut dyn FnMut(String)) -> DbResult<LiveSchemaSnapshot>` 放 `schema_diff.rs`（`Relational` 是 async trait，`cancel` 每加载一个对象后检查，取消时返回特定取消错误或调用方包装 `Option`——用 `Result<Option<LiveSchemaSnapshot>, DbError>` 返回 `Ok(None)` 表示取消，语义干净）。
  - 系统对象过滤：`!include_system && (dialect.is_system_object(&obj.name))` 跳过。
  - 独立 `ObjectKind::Trigger` 处理：由于表快照 `design.triggers`/`TableSnapshot.triggers` 已承载表触发器，`triggers` 开关直接参与表 `Modify` 比较（当表仅触发器不同时，`op = Modify` 但子项明细显示「触发器已更改」，生成的语句由 `plan_with`/`create_sql` 触发器差异生成——核对 `table_design::plan_with` 是否单独处理 `triggers` 字段差异：M7 `build_table_diff` 已把 `norm_src.triggers != norm_tgt.triggers` 算作非 Same 并调 `plan_with`（M7 `tests` 验证过触发器差异生成 DDL，`F-DSG-006` 表设计触发器测试已验收），因此直接复用 `table_design::plan_with` 即可，但需验证「只改触发器时 `plan_with` 是否生成 DROP/CREATE TRIGGER」——`progress.md` F-DSG-006 写着「三种库可编辑触发器文本；SQLite 只改触发器时不重建整表」，说明 `table_design::plan_with` **已支持只改触发器时只输出触发器 DDL 而不重建整表**！太好了，直接调用 `plan_with` 即可得到正确 SQL）。
- **表比较与 `TableDesign` 归一化**：
  - 从源 `design` clone 出 `src_design`，从目标 `TableSnapshot`（有则用 `snapshot.design` clone 并以 `snapshot` 为 `before` 传给 `plan_with`，无则用 `TableSnapshot::from_design(tgt.design, tgt_ddl)`）取目标 `before`。
  - 按 `StructureCompareOptions` 归一化双方 `design`（私有纯函数 `normalize_design(design: &TableDesign, opts, dialect) -> NormalizedDesign`）：未启用的比较维度（如 `charset=false` 时忽略 `options` 中 charset 子句、`primary_keys=false` 时忽略主键条目、`foreign_keys=false` 忽略 FK 条目、`indexes=false` 忽略普通索引等）在比较视图中从 `constraints`/`indexes`/`options` 剔除对应条目（分类用 `parse_entry` + `EntryKind`，与 M4 `EntryKind` 变体一致，不手写子串 `contains` 解析）。
  - 构造喂给 `plan_with` 的 `aligned_target_design`：把源 `design` 按选项合并到目标 `before.design` 上——即保留未参与比较的维度原值（目标当前值），覆盖参与比较的维度为源值（字段列表始终整体随 `tables` 比较：列的新增/删除/修改/顺序变化按 `src_design.columns` 与 `before.design.columns` 由 `table_design` 编辑逻辑计算，列 `definition` 字符串中若关闭了 `charset`/`auto_increment` 子选项则剥离对应片段——实现方式：复用 `table_design::edit_column` 或比较维度替换，确保 `plan_with` 只生成被勾选维度的变更）。如果 `plan_with` 或维度剥离逻辑过于复杂导致某子选项无法独立裁剪 SQL，宁可把对应子项差异如实标为「比较项在组合迁移中整体随表生成」并在规格明确粒度：**`tables` 下字段增删改总是随表比较；子复选框控制对应约束/属性集合是否参与差异计算与 SQL 生成（`normalize_design` 后构造 `after_design`：未启用项保留目标原值，因此 `plan_with` 对保留项自然生成零变更语句）**——这是最关键的实现诀窍：构造 `after_design` 时，对**未勾选**的维度直接从 `before.design`（目标）拷贝对应字段/条目回 `src_design`（例如 `foreign_keys=false` 时把目标的 FK 约束保留进 `after_design`，源新增 FK 不加入、目标独有 FK 不移除），然后 `plan_with(d, scope, Some(before_snap), &after_design, occupied_sqlite)` 就只会生成被勾选维度的差异 SQL，且天然与 `before` 对齐！对于列内嵌属性（列字符集、自增、NOT NULL 等）按列属性粒度：`charset=false` 时把目标列 `definition` 中的 charset 子句保留或用源列名映射目标列定义——简单可靠做法：`auto_increment`/`charset` 等列内属性开关通过 `table_design` 已有的列属性解析/构造 helper（若公开函数不够，在 `table_design` 模块内新增 `pub fn merge_column_options_for_compare(src_def, tgt_def, keep_options)` 纯函数放 `naviduck-schema` 内实现并用词法 span 剥离指定选项，单测验证 SQL 计划不生成未勾选属性变更）。
  - `occupied_sqlite` 参数：调用 `table_design::sqlite_table_names(rel_target, scope)` 获取目标已占用表名传给 `plan_with`（SQLite 重建表临时命名避冲突必需；非 SQLite 返回空 Vec）。
  - 表间 `op` 判定：
    - 源有目标无 → `Create`（`statements = plan_with(d_target, target_scope, None, &src_design_for_target, &occupied)`，目标 `Scope` 与目标名；`src_design_for_target.name` 改为目标对象名——结构同步默认同名匹配，目标名即源对象名，无改名选项）。
    - 源无目标有 → `Delete`（`statements = d_target.drop_object_sql(target_scope, ObjectKind::Table, &tgt.name, true, opts.use_cascade)` 过滤 `None` 展开为 Vec；若 `drop_if_exists`/`drop_object_sql` 返回 `None` 则该对象不可自动生成删除语句，标警告且不默认勾选）。
    - 双方都有 → 归一化比较差异 + `after_design` 与 `before` 差异：先用子项差异 `compute_sub_diffs(src, tgt, opts)` 与归一化字段对比判断 `is_same`；非 Same 时调 `plan_with` 得到 `statements`；若 `plan_with` 返回 `Err(e)`：不伪造 `-- error` 当可执行 SQL（M7 把 Err 包成 `-- {e}` 注释是预览兜底，M8 更严格）：将 `statements` 置空、`error = Some(e.to_string())`（以文本显示在详情/日志，脚本中只放纯注释说明或不放语句，且该 item **强制不可勾选** `selected=false, selectable=false`），防止用户部署一个空改动却被计入成功。`stmts` 为空且无 error 时归为 `Same`。
  - `source_ddl`（DDL 比较左窗格）：源表取源真实 DDL `src.ddl`（服务器 `object_ddl`/`SHOW CREATE` 原文），右窗格 `target_ddl` 取目标真实 DDL `tgt.ddl`（帮助页：并排显示源和目标数据库中该对象的语句——用真实服务器 DDL 最忠实；Create 时目标右窗格为空字符串，Delete 时源左窗格为空字符串）。规范化比较用 `design` 而不是比较原始 DDL 字符串（避免注释空格/大小写差异造成假差异）。
- **非表对象比较（`LiveDdlObject`）**：按 `(SchemaItemKind, norm(match_key))` 匹配：
  - DDL 归一化比较 `normalized_ddl`：把 DDL 中 schema 前缀替换为中性占位、压缩连续空白、去行尾空格、按 `case_sensitive` 规则处理标识符大小写（仅处理未加引号标识符关键字大小写用 `span::spans` 排除字符串字面量——关键字 `CREATE`/`create` 大小写差异不应算结构差异！用 `spans` 遍历，对字符串字面量 token 保持原文，对词 token 转小写比较，既忽略 SQL 关键字大小写差异又保留字符串常量大小写语义，非常精确！）。
  - `normalized_ddl` 相等 → `Same`；源独有 → `Create`（`statements = vec![ddl_with_target_qualification]`：源 DDL 含源库/schema 前缀时剥离或重写为目标 `Scope`——非表 DDL 改库前缀复杂，规则：结构同族且源 DDL 来自 `object_ddl` 一般不带数据库前缀（MySQL `SHOW CREATE VIEW` 不带 db 前缀或带 `` `db`.`view` ``），用 `Dialect::qualified(target_scope, name)` 对首行 `CREATE ... <name>` 的对象名替换（`naviduck_sql::dialect::rename_create_table` 对表可用，对视图/函数写同类的纯函数 `rename_created_object_name(ddl, kind, new_qualified, lex)` 在 `naviduck-sql` 用 `spans` 定位 `CREATE [OR REPLACE] [TEMP/ALGORITHM...] <KIND>` 后的标识符 token 替换为 `quote_ident(name)`，字符串和注释不动，单测覆盖 IF NOT EXISTS/OR REPLACE/quoted identifier）→ 若无法安全重写且 DDL 引用了源库名则把对象标 `需手动处理` 并在脚本中给出原 DDL 注释警告（不静默把视图建到源库））。
  - 目标独有 → `Delete`：`d_target.drop_object_sql(target_scope, mapped_object_kind(kind), &obj.name, true, opts.use_cascade)` 生成 DROP；`Procedure`/`Function` 用对应 `DefinitionKind`/`drop_keyword`（`Dialect::drop_keyword(ObjectKind::Function)` 对函数与过程区分需 `DefinitionKind` 参数 —— `drop_object_sql` 签名核对后用 `ObjectKind::Function` 或 `DefinitionKind::Procedure` 对应的现有 `object_design` 删除语句方法；`object_design` 或 `definition` 已有例程 drop SQL 逻辑（M7 `routine_drop_sql` 处理过 routine drop），规格指定 `Dialect` 方法用 `drop_keyword`/`drop_object_sql` 并在函数/过程分支用 `DefinitionKind` 生成正确 `DROP FUNCTION` / `DROP PROCEDURE`（PG 函数/过程 DROP 需要参数签名时，PG `DROP FUNCTION IF EXISTS name` 对无重载可用、有重载需签名——`object_ddl`/`list_objects` 若提供完整签名在 DROP 中使用签名标识，确保 PG 重载可删）。实施时核对 `drop_object_sql` 现有签名，必要时给 `Dialect` 增加默认方法 `drop_definition_sql(&self, scope: &Scope, kind: DefinitionKind, name: &str, cascade: bool) -> Option<String>` 复用现有 `definition` 模块能力，避免新造 SQL）。
  - 双方都有但 `normalized_ddl` 不同 → `Modify`：视图用 `object_design::plan` 生成 `CREATE OR REPLACE` 或 `DefinitionDraft`（源 DDL 若是 `CREATE VIEW` 目标方言 `definition_statements` 或 `object_design::plan` 支持 replace 则用；不支持原位替换视图时生成 `DROP VIEW IF EXISTS` + `CREATE VIEW` 两条语句（明确标注非原子重建）），函数/过程同理（`CREATE OR REPLACE` 支持性由 `Dialect` `definition_statements` 或现有 `object_design::plan` 决定，不支持时 DROP+CREATE 或标记不可自动修改——规格：优先 `object_design::plan` 处理源 DDL 解析出的 `DefinitionDraft` 更新语句；解析失败回退 DROP + 原 DDL 语句并给出警告，禁止把未加 `IF EXISTS` 的盲 DROP 放进默认脚本）。
- **子项差异 `sub_items: Vec<SubItemDiff>`**（树展开显示，参考 M7 结构：`label`、`op: Added|Removed|Changed`、`source_detail`、`target_detail`）：
  - 表子项来自 `normalize_design` 前后 `columns`/`constraints`（PK/FK/check/exclude/unique）/`indexes`/`triggers`/`options` 按名称匹配的增/删/改对比；未启用的比较维度不生成 `sub_items`（与选项行为一致）。
  - 非表对象无子项（DDL 对比页展示全部细节）。
- **部署顺序（`rebuild_steps(items, target_dialect, scope)`）**：
  - 只取 `selected && selectable && op != Same` 的项（同一对象生成多条 SQL 时保持该对象内部语句顺序连续，不拆散不同对象的内部语句，除非外键延迟需要——`plan_with` 已按 M4 顺序产出语句，直接按对象块排布）。
  - 顺序（与 M7 `rebuild_deployment_steps` 相同拓扑原则）：
    1. 删除非表对象（视图/物化视图/函数/过程/触发器独立项）→ 删除表（按表外键引用逆拓扑序，`order_tables_by_fk(reverse=true)`）。
    2. 创建表（FK 正拓扑序，父表先于子表，用稳定 Kahn 拓扑排序，平局按名称字典序保证确定性）。
    3. 修改表（按名称序或 FK 序，保持确定性）。
    4. 创建/修改其他对象（视图、函数/过程、序列、事件等按对象种类固定顺序再按名称序）。
  - `DiffItem.key` 稳定格式：`schema_diff:{kind}:{norm_name}`，复选框与选择状态以 `key` 为键保存，树分组变化不改变 `selected` 状态；`rebuild_steps` 在每次勾选切换、取消勾选或从步骤二进步骤三时重新计算 `steps`（用户在「编辑部署脚本」手动改过的顺序，在勾选状态变化后重算会覆盖手动排序——规格：一旦用户在步骤三做过手动排序/编辑（`script_customized = true`），回到步骤二改勾选后重新生成默认脚本并提示「选择已更改，已重新生成默认脚本顺序（原手动排序已重置）」，诚实且不丢数据静默混淆）。
- **基线与并发外部变更保护**：记录比较完成时目标每个选中对象的 `before_ddl`/`snapshot` 摘要哈希。点击 `开始` 执行部署前（或在部署选项中默认开启基线校验，规则为默认执行前自动校验），用目标会话重新读取待修改/删除对象的当前 DDL 摘要：
  - 若某个待 `Modify`/`Delete` 目标对象的实时 DDL 与比较时目标快照不一致（部署前别人改过目标表），弹出警告确认对话框列出发生外部变更的对象名，选项 `仍要继续执行` / `取消并重新比较`（默认聚焦取消；M7 已有 `BaselineChange`/`detect_baseline_changes` 概念，M8 按同样安全思想实现纯函数 `detect_target_changes(before: &BTreeMap<String, String>, current: &BTreeMap<String, String>) -> Vec<String>` 放 `schema_diff.rs` 并单测）。
  - 新建（`Create`）对象若目标在比较后已被同名创建：默认从 `drop_if_exists` 语义区分——`Create` 的 `create_sql` 若不带 `IF NOT EXISTS` 会被服务器报错，正确行为是在部署前检查发现同名表已被他人创建时同样列入「外部变更警告」清单，由用户决定取消/重新比较，绝不自动 DROP 别人刚建的表。

### 7.4 步骤二：结构比较结果视图（`StructureSynchronizationCompareModule`）

- 上半区：结果树（nib `NSScrollView` + `NSOutlineView`，列结构按 cell view 实测：左列 `Source Object` `源对象`（checkbox + 类型/状态图标 + 名称）、中列 `Operation` `操作`（宽约 `70pt`，放操作图标或短文本标签 `新建`/`修改`/`删除`/`相同`）、右列 `Target Object` `目标对象`（目标图标 + 名称；Delete 时右列为空/`—`，Create 时左列为空或源名在右——nib `render` 逻辑：`Create` 左空右目标名，`Delete` 左源名右空（与 M7 `dialog.rs:1676` 一致：`Delete` 时 `left_name` 处理、`Create` 时 `right_name` 处理），规格：
  - `Create`：`源对象` 列显示源名（或空，为清晰规格统一：`源对象` 列始终显示源对象名（无则 `—`），`目标对象` 列显示将创建的目标名（`Delete` 时显示将被删除的目标名但带删除线或灰字）——比左右空列更易读，但为贴近 nib `Source Object`/`Target Object` 双列原义：`Create` 左列空/显示 `-` 右列目标名；`Delete` 左列源名右列 `-`；`Modify`/`Same` 左右同名。采用这个贴合 nib 的规则，配列头 tooltip 和操作列图标/文字让含义明确）。
  - 分组：
    - `按操作分组`（默认）：4 个顶层组 `修改`（或 `创建`/`修改`/`删除`/`相同`——操作组标题与顺序固定：`创建`（Create）、`修改`（Modify）、`删除`（Delete）、`相同`（Same），或按 M7 `op_group_order` Create=0, Modify=1, Delete=2, Same=3；组行可折叠/展开，显示组内对象计数；「相同」组默认折叠且其对象 checkbox 禁用）。
    - `按对象类型分组`：按对象类型分顶层组（`表`、`视图`、`函数`、`过程`、`序列`、`事件` 等，按固定类型顺序排序），子行仍带操作列图标/标签。
  - 对象行展开子节点显示 `sub_items`（缩进子行：子项名称 + 子操作 `新增`/`移除`/`更改`（对应 `Added`/`Removed`/`Changed`）+ `source_detail`/`target_detail` 摘要）。父对象行 checkbox 控制整个对象是否纳入部署；子行不单独放 checkbox（避免局部列勾选与 `plan_with` 整体语句不一致；行尾说明 tooltip `部署以对象为最小单位`）。右键菜单：`全选`（勾选所有可勾选且非 Same 的对象）、`取消全选`、`只选修改与新建`/`排除相同项`（可选增强项 `全选`/`取消全选` 必有）。
  - 树行右键/复选切换必须通知承载行渲染的状态实体并 `cx.notify()`（遵守 `AGENTS.md` 关于行由子状态渲染的规则）。
- 下半区：选项卡 `DDL 比较` 与 `部署脚本`（`TabBar` + `Tab` 组件，标签精确 `DDL 比较`、`部署脚本`）：
  - `DDL 比较`：并排两栏 `flex_1`，顶部各显示源库标签与目标库标签（含图标）：
    - 左栏头 `源` + 源对象名（`源数据库` 标签）；右栏头 `目标` + 目标对象名。
    - 行对齐差异渲染用 `naviduck_util::text_diff::compute_line_diff(source_ddl, target_ddl)` 得到 `AlignedLine` 序列：
      - `Same`：两侧正常文字色 `p.label` 背景 `control_bg`。
      - 仅源有的行（部署时将在目标新增）：左栏该行背景 `p.grid_inserted`（右侧对应占位空行背景 `fill_tertiary`）。
      - 仅目标有的行（部署时将从目标删除）：右栏该行背景 `p.grid_deleted`（左侧占位空行 `fill_tertiary`）。
      - 成对替换（Change）行：左栏与右栏该行背景均用 `p.grid_edited`。
      - 等宽字体（`cx.theme().mono_font_family`）+ 行号列（`11pt` `label_secondary` 右对齐固定宽 `40pt` token 化或复用 `Pt`），每行 `flex` 不换行、`min_w_0`，超长行横向滚动容器（`.overflow_x_scroll()` 水平滚动条，或每行文本不换行 `.whitespace_nowrap()`），底部图例行显示 3 种色块含义（`将在目标新增` / `将在目标删除` / `修改内容`），颜色全部取自 `palette(cx)`。
      - 高度用 token `transfer::DDL_DIFF_HEIGHT`（暂定 `200pt`，随窗口缩放 flex 调整；窗口内容区 `554pt` 扣除树区最小高度与选项卡栏后，树与下区用可拖分隔条或固定比例 flex 分配，最小高度保护避免窄高窗口溢出）。
  - `部署脚本`：只读等宽 SQL 文本区（当前选中对象的部署语句按 `rebuild_steps` 顺序拼接，语句间 `;\n` 分隔并确保语句本身以 `;` 结尾；无选中项时显示空态文案 `未选择要部署的对象`）。下方或上方工具行提供菜单按钮 `部署选项`（或下拉菜单，包含完整 4 项菜单与 nib `StructureSynchronizationWindowController` 菜单一致：`部署选项`、`重新排序脚本`、`复制脚本到剪贴板`、`在查询编辑器打开脚本`——规格在下半区上方放一行小工具栏，左侧放 `部署选项…` 按钮和 `重新排序脚本` 图标/文字按钮，右侧放下拉菜单按钮含 4 项，保证每项都一键可达且不拥挤）。

### 7.5 步骤三：部署脚本与执行（`structure_sync_3.html`）

- 复用批次 A/B 的 `deploy_panel.rs` 与 `script_edit_dialog.rs`（`754×561` 编辑部署脚本窗口）与 `pipeline/deploy.rs`：
  - `部署脚本` 视图展示全部步骤 SQL 与工具栏四入口（部署选项、编辑/重新排序脚本、复制到剪贴板、在查询编辑器打开脚本——打开查询草稿的目标连接/库/模式一律取**目标端点** `target Scope`，与数据同步一致）。
  - 部署选项弹窗（`StructureSynchronizationDeploymentOptionModule`，`544×145`，标题 `部署选项`）**只有 2 个复选框**（nib 实测确认无 `使用事务`、无 `在每个运行中运行多个查询`）：
    1. `遇到错误时继续`（`continue_on_error`）：默认 `false`。
    2. `在消息日志中包含部署查询`（`log_queries`）：默认 `false`。
  - 事务策略（由于弹窗无事务开关，引擎按表/对象粒度自动决定）：DDL 在 `DialectFeatures::transactional_ddl == true` 的方言上，把**单个表对象的全部变更语句**包在一个短事务内（对象内失败回滚本对象变更，不半途留下半个改过的表；对象间不包全局大事务，以便 `continue_on_error` 跳过失败对象继续后续对象），非事务 DDL 方言（MySQL 等）逐语句执行并在部署脚本页顶部常驻提示 `当前数据库的 DDL 不可回滚，部分执行无法自动恢复`（`transactional_ddl=false` 时显示，复用 M4 迁移预览不可回滚提示模式，文案与 M4 一致风格）。
  - 执行前先做 §7.3 的目标外部变更基线检查（失败/断连立即中止不重放；有外部变更弹确认框）。执行时进度显示已完成对象/总对象、当前对象名、耗时；消息日志页显示 `总计`、`成功`、`失败`、`时间` 与日志行（出错语句 SQL 总是写日志，`log_queries=true` 写所有已执行 SQL）。完成后调用 `Workspace::database_changed(target_conn_id)` 并发 `TableStructureChanged`（dispatch 到 app，全局 `cx.on_action` 刷新 `Catalog` 与 `OutlineCache`——核对 `TableStructureChanged` 结构字段 `scope` 后构造；这样导航树与打开的表查看器自动刷新结构）。

---

## 8. Token、图标、错误与工程约束

### 8.1 新增 token（代码实施时写入 `tokens.rs` 并同步 `02-design-tokens.md`）

本规格已在 [02-design-tokens.md](02-design-tokens.md) 预登记以下 M8 token；代码中禁止出现未加注释的裸 `px(`/`rgb(`。单位 `Pt(n).rems()`（基准 13）：

| token（位于 `tokens::transfer`，字典专属项位于 `tokens::dictionary` 见 81） | 值（pt） | 来源 |
| --- | --- | --- |
| `SYNC_WINDOW_WIDTH` / `SYNC_WINDOW_HEIGHT` | `816` / `690` | `nib:DataTransferWindowController`、`DataSynchronizationWindowController`、`StructureSynchronizationWindowController` `/NSWindowRect` |
| `TRANSFER_MIN_WIDTH` / `TRANSFER_MIN_HEIGHT` | `655` / `492` | `nib:DataTransferWindowController/NSMinSize` `{655,492}`（数据字典共用） |
| `DATA_SYNC_MIN_WIDTH` / `DATA_SYNC_MIN_HEIGHT` | `700` / `632` | `nib:DataSynchronizationWindowController/NSMinSize` |
| `STRUCTURE_SYNC_MIN_WIDTH` / `STRUCTURE_SYNC_MIN_HEIGHT` | `655` / `593` | `nib:StructureSynchronizationWindowController/NSMinSize` |
| `WINDOW_HEADER_HEIGHT` | `72` | `nib:*WindowController` 顶部 `NSCustomView {0,618},{816,72}` |
| `WINDOW_FOOTER_HEIGHT` | `64` | `nib:*WindowController` 底部操作栏（`64 + 554 + 72 = 690` 推得，与顶部/内容区 NSFrame 精确吻合） |
| `NAV_BUTTON_WIDTH` / `NAV_BUTTON_HEIGHT` | `90` / `32` | `nib:DataTransferWindowController` `Back`/`Next` `{90,32}` |
| `OPTION_BUTTON_WIDTH` | `72` | `nib:DataSynchronizationWindowController` `Options` `{72,24}` 宽度基准（高度沿用按钮 32 或小按钮） |
| `SWAP_BUTTON_SIZE` | `36` | `nib:SynchronizationGeneralModule` / `DataTransferGeneralModule` 交换 `NSButton {36,36}` |
| `TRANSFER_OPTION_WIDTH` / `TRANSFER_OPTION_HEIGHT` | `600` / `600` | `nib:DataTransferOptionModule/NSWindowRect` |
| `DATA_SYNC_OPTION_WIDTH` / `DATA_SYNC_OPTION_HEIGHT` | `544` / `165` | `nib:DataSynchronizationOptionModule/NSWindowRect` |
| `STRUCTURE_OPTION_WIDTH` / `STRUCTURE_OPTION_HEIGHT` | `660` / `590` | `nib:StructureSynchronizationOptionModule/NSWindowRect` |
| `DATA_SYNC_DEPLOY_OPTION_WIDTH` / `DATA_SYNC_DEPLOY_OPTION_HEIGHT` | `544` / `181` | `nib:DataSynchronizationDeploymentOptionModule/NSWindowRect` |
| `STRUCTURE_DEPLOY_OPTION_WIDTH` / `STRUCTURE_DEPLOY_OPTION_HEIGHT` | `544` / `145` | `nib:StructureSynchronizationDeploymentOptionModule/NSWindowRect` |
| `RECORDSET_GEN_WIDTH` / `RECORDSET_GEN_HEIGHT` | `474` / `211` | `nib:DataTransferRecordsetGenerator/NSWindowRect` |
| `SQL_PREVIEW_DIALOG_WIDTH` / `SQL_PREVIEW_DIALOG_HEIGHT` | `600` / `400` | `nib:DataTransferSQLPreviewDialog/NSWindowRect` |
| `SCRIPT_EDIT_WIDTH` / `SCRIPT_EDIT_HEIGHT` | `754` / `561` | `nib:SynchronizationSQLEditingPanel/NSWindowRect` |
| `COMPARE_PROGRESS_WIDTH` / `COMPARE_PROGRESS_HEIGHT` | `480` / `177` | `nib:SynchronizationCompareProgressWindowController/NSWindowRect` |
| `COMPARE_PROGRESS_BAR_HEIGHT` | `20` | `nib:SynchronizationCompareProgressWindowController/NSProgressIndicator {440,20}` |
| `DEPLOY_PANEL_BAR_HEIGHT` | `39` | `nib:SynchronizationDeploymentScriptModule` 顶部工具栏 `{0,366},{539,39}` |
| `MAPPING_EDIT_WIDTH` / `MAPPING_EDIT_HEIGHT` | `560` / `420` | 暂定（键映射子弹窗尺寸，待并排目测） |
| `FIELD_MAPPING_WIDTH` / `FIELD_MAPPING_HEIGHT` | `560` / `480` | 暂定（字段映射子弹窗尺寸，待并排目测） |
| `ASSISTANT_VIEWER_WIDTH` / `ASSISTANT_VIEWER_HEIGHT` | `640` / `480` | 暂定（辅助查看器子弹窗尺寸，待并排目测） |
| `DDL_DIFF_HEIGHT` | `200` | 暂定（结构同步并排 DDL 对比区最小高度基准，待并排目测） |
| `DIFF_LINE_NUMBER_WIDTH` | `40` | 暂定（并排 DDL 行号列宽） |
| `TREE_SUB_INDENT` | `20` | `nib:StructureSynchronizationOptionModule` 表子项 x=`188` 相对一级 x=`168` 缩进 `20pt` |

- 复用既有 token 不重复新建：`tokens::list::ROW_HEIGHT`（列表行高）、`tokens::model::COMPARE_ROW_HEIGHT`（`32pt`，结果树行如需较高行高时可选，默认仍优先用 `list::ROW_HEIGHT`）、`tokens::transfer::LOG_VIEW_HEIGHT`（`240`）、`tokens::transfer::PREVIEW_HEIGHT`（`150`）、`tokens::transfer::IMPORT_CONFLICT_WIDTH`（`480`，确认弹窗宽度基准）、`tokens::font::SIZE_SMALL` 等现有字体 token；选项缩进使用上表 `transfer::TREE_SUB_INDENT`（`20pt`）；其余小间距统一用 gpui 标准 rem 间距类（如 `.gap_2()`、`.px_3()`、`.ml_4()`，不写 `Pt(...)` 裸构造也不写 `px(...)`）。所有固定尺寸统一使用具名 token 或 rem 间距类。
- 颜色：全部用 `palette(cx)`（`window_bg`、`control_bg`、`separator`、`label`、`label_secondary`、`danger`、`success`、`accent`、`grid_inserted`、`grid_deleted`、`grid_edited`、`fill_tertiary`），`palette(cx)` 在非 Navicat 主题下未覆盖 `grid_inserted/grid_deleted/grid_edited` 沿用现有网格行为（M2 既有机制），不新增颜色常量。

### 8.2 图标清单（Lucide）

- 使用前先查 `crates/naviduck-ui/src/assets.rs` 的 `ExtraIcons` 和 gpui-kit 默认图标；本功能预计需要：`table`、`table-2`（表）、`eye`（视图）、`arrow-left-right`（源目标交换）、`arrow-up`、`arrow-down`（脚本排序）、`copy`、`file-code`（查询编辑器打开脚本）、`play`、`pause`、`square`（停止）、`rotate-cw`（重新比较/刷新）、`plus`、`minus`、`file-text`（SQL 文件/脚本）、`folder-open`（浏览文件）、`triangle-alert` 或 `alert-triangle`（按项目 Lucide 命名实际名核对，`naviduck` 现有代码里搜 `lucide("` 看已有写法）、`circle-check`/`check`（成功）、`info`（提示）。
- 代码实施时任何新增字面量 `lucide("...")` 或 `button(id, "...", ...)` 都必须通过 `every_icon_used_in_the_sources_loads` 测试；运行时拼接的图标名（如按 `SchemaItemKind` 映射图标函数）在 `assets.rs` 单元测试中显式断言全部可加载。**不提取、不使用 Navicat 原生图标。**

### 8.3 数据库调用与测试环境坑（从 `AGENTS.md` 继承并列为验收硬约束）

- UI 等待真实数据库返回（`Sessions::new_session` 返回的 `JoinHandle`、`naviduck_db::runtime::spawn`）的 headless 测试，测试开头必须 `cx.executor().allow_parking()`，否则偶发 `Detected activity on thread … Your test is not deterministic`。
- 打开独立窗口后用 `naviduck_test_support::open_window` 测试打开器的实体逻辑或直接调用返回视图的构造器测试；测试顶层 `open_window` 时 `drop` 返回的强引用 `Entity<V>` 或显式关闭窗口以验证释放。窗口内二级 `window.open_dialog` 后的点击测试：初始化 `cx.set_reduce_motion(true)`；每次打开弹窗/派发会改变界面的 Action 后，先 `render_frame` / `run_until_parked()` 再输入文字或点击（同一 `update_window` 闭包内 `notify` 与点击不要混在同一帧导致位置偏移）。
- `Dispatch action` 前 `render_frame` 并聚焦目标元素；确认按钮点击优先用稳定 `ElementId`（`DataTable` 行不进测试注册表，步骤二/三用 `click_at` 或普通可注册按钮/行元素）。
- 定时器相关（生成耗时 `(0.0s)` 刷新、自动刷新提示、暂停检测 tick）在 headless 测试中必须 `advance_clock` 推进才触发。
- 所有新 ElementId 使用领域稳定键（如 `format!("xfer-dt-object-{}", stable_id_hash)` 或源表名哈希/编码——注意 `ElementId` 若用含 `/` 或特殊字符的长字符串也可以 Hash；禁止使用会随排序变化的数组下标 `ElementId::Integer(i)` 做持久选择/状态键，仅作为测试点击句柄时也优先用语义 id 字符串）。`AGENTS.md` 规定禁止用索引/随机值/翻译后文本做 ElementId：对象行用 `ElementId::Name(format!("xfer-table-{}", percent_or_hex_encoded_name))` 这类稳定业务 ID，不用 `uuid::new_v4` 每次渲染随机生成。

---

## 9. 测试策略与验收清单

### 9.1 测试分层与命令

所有离线/实库测试数据库只用 `docker-compose.yml`（`mysql:8.4` 端口 `13306`、`mariadb:11` 端口 `13307`、`postgres:16` 端口 `15432`，账号 `root`/`postgres` 密码 `naviduck`）与临时 SQLite 文件，**严禁读取本机真实保存连接或密码**。

| 层级 | 位置与覆盖重点 | 运行命令 |
| --- | --- | --- |
| 纯函数单元测试 | `naviduck-util::type_map`（各 TypeKind 跨族映射、无符号扩宽、enum→varchar 告警、长度/精度参数按 `TypeArgs` 拼接、目标 `column_types` 无匹配回退）、`naviduck-util::text_diff`（增/删/改/相邻块对齐、重复行、CRLF、中文）、`Dialect` 新增方法在各驱动 crate 的单测、`naviduck-sql` 例程判别/`strip_definer`/`rename_created_object_name` | `cargo test -p naviduck-util -p naviduck-sql -p naviduck-schema -p naviduck-mysql -p naviduck-postgres -p naviduck-sqlite -p naviduck-dameng -p naviduck-mssql -p naviduck-oracle --lib` |
| `naviduck-transfer` 纯逻辑单测（无 GPUI） | `recordset.rs` SQL 生成（引号、`custom filter` 拒绝顶层分号、keyset WHERE 展开、记录集生成器整数/日期切分恰好 N 段无重叠无缺口、首末边界闭开正确、各类非法值精确错误码）；`row_writer`（普通/扩展 KB 拆分单行超限回退/忽略/替换/identity override/KeyProbe 回退 SQL 快照断言）；`type_map_ddl`（`include_*` 裁剪、`triggers` `Some(vec![])` 清空陷阱、DDL 目标名重写）；`pipeline/deploy` 在 SQLite 内存库/文件库上测事务回滚、遇错继续保存点、停止、`outcome_unknown` 注入（用测试替身 `Relational` 返回 `DbError::with_session_loss`）中止不重放；`profile.rs` 新旧 6 种 profile 读写往返、版本过高拒绝、损坏 JSON 不改原文件、跨连接聚合列表、特殊字符名编码 | `cargo test -p naviduck-transfer --lib` |
| `naviduck-transfer` 实库集成测试（SQLite 离线常跑） | SQLite 跨文件/跨库传输（含 BLOB 无损字节、中文、NULL、浮点精度字符串、视图、自定义字段、自定义 WHERE 记录集、记录集生成器、目标 SQL 文件输出再经 `run_sql_file` 回放一致性、同库同名 drop 自毁拦截）；SQLite 数据同步（增/改/删计数、逐行排除、键映射/字段映射、预览过滤六档、超 1000 批边界大表同步、部署脚本排序修改后执行结果匹配）；SQLite 结构同步（加列/改类型/加索引/外键/视图/触发器差异→执行→重新比较结果全部 `Same`、子选项关闭时不生成对应变更、外部基线变更拦截） | `cargo test -p naviduck-transfer --test live --locked`（不带 `NAVIDUCK_LIVE` 时三库用例跳过、SQLite 用例照常运行；确认现有 `tests/live.rs` 的 env 门控写法照做） |
| 三服务端实库测试（CI 自动执行） | 放入 `crates/naviduck-transfer/tests/live/` 新子模块并在 `tests/live.rs` 加 `#[path] mod ...`（CI `.github/workflows/integration.yml` 第 41 行已对 `-p naviduck-transfer --lib --test live` 带 `NAVIDUCK_LIVE=1` 跑 MySQL/MariaDB/PG 容器，**无需修改 CI 配置即自动覆盖**）。覆盖：MySQL↔MariaDB 互传与互同步（大小写、字符集、自增、ENUM/BLOB）、MySQL/MariaDB/PG 两两跨类型数据传输（含类型映射警告、BLOB/中文/NULL/大十进制）、PG 多 schema 与序列/视图/函数结构同步（含循环 FK 拓扑与 `setval`/序列重启）、数据同步三库各自「比较→修改部分行→部署→重比较为 0 差异」以及跨类型 MySQL→PG 数据同步、`use_transaction + continue_on_error` 在 PG `errors_abort_transaction` 下保存点隔离验证（失败行回滚保存点、后续行成功提交） | `docker compose up -d --wait mysql mariadb postgres ssh && NAVIDUCK_LIVE=1 cargo test -p naviduck-transfer --lib --test live --locked`，测完 `docker compose down` |
| Headless UI 测试 | `naviduck-transfer/tests/`（新建 `xfer_windows.rs`、`data_sync_ui.rs`、`structure_sync_ui.rs`）用 `naviduck-test-support` fake/内存驱动或 SQLite 会话：独立窗口打开（标题 `816×690`/`min_size`、非模态可同时开两个不同预填窗口且防在途重入）；菜单/快捷键 `shift-cmd-t` 派发；端点下拉选择未打开连接触发 `OpenConnectionId` 转主窗口；步骤校验（未勾选对象禁用下一步、重名目标名拦截、替换无主键拦截、同源自毁拦截不弹可绕过框、清空目标确认）；高级选项互斥（忽略/替换互斥、锁表与事务互斥、延迟插入禁用、Oracle 结构同步禁用）；传输模式自定义字段/记录集生成器（错误提示原文断言、确认后记录集列表追加）/SQL 预览文本包含预期 SQL；配置文件加载缺失连接告警与重选；数据同步映射编辑、比较取消、步骤三过滤/分页/行勾选/动作勾选/辅助查看器开关、部署选项与编辑脚本排序后脚本顺序变化、在查询编辑器打开脚本经 `dispatch_in_main_window` 到达主窗口；结构同步分组切换、树勾选刷新、DDL 双栏高亮行存在、部署后触发 `database_changed` | `cargo test -p naviduck-transfer --test xfer_windows --test data_sync_ui --test structure_sync_ui` |
| 浅深色截图与目测 | `crates/naviduck/tests/snapshot.rs` 新增 M8 场景（各窗口首步、高级选项、步骤二高级明细、摘要页、数据同步映射、数据比较结果差异高亮、结构比较结果树+DDL 比较、部署脚本页与编辑脚本弹窗、记录集生成器与 SQL 预览弹窗等；独立窗口场景用 Metal headless 渲染对应窗口根视图成 PNG 到 `target/snapshots/m8-*.png`，浅色+深色成对） | `cargo test -p naviduck --test snapshot`，逐张查看 `target/snapshots/` 浅深色图并留本地不提交 git |
| 大表性能基准（本地） | 10 万行表数据传输与数据同步（无差异 + 10% 差异）验证内存不随行数线性膨胀、UI 帧耗时不阻塞（比较期间主线程帧基准复用 M6 `large_script_frame_baseline` 模式，`NAVIDUCK_M8_SPIKE=1` 环境变量门控）；记录峰值 RSS 与比较耗时写验收记录 | `NAVIDUCK_M8_SPIKE=1 cargo test -p naviduck-transfer --test m8_spike --locked -- --nocapture`（独立 `tests/m8_spike.rs`） |
| 静态检查全量 | 每次代码批次收尾运行 `progress.md` §5 全部检查：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh`、`cargo test --workspace`、`cargo deny --all-features check`、`cargo audit` | 见 `progress.md` §5（沙箱环境注意 `env -u CARGO_TARGET_DIR` 规则） |

### 9.2 验收清单（代码批次完成后逐项勾选，规格 PR 阶段保持未勾选）

**批次 A：公共底座 + 数据传输（`F-XFER-001`）**（验收记录见 [../pr/acceptance-m8-batch-a.md](../pr/acceptance-m8-batch-a.md)）

- [x] 独立窗口壳：`gpui_kit::open_window` 异步打开、在途防重入守卫、允许多个已开窗口并行、自绘 `TitleBar` 标题与 `set_window_title`、语言切换刷新文案、`window_min_size` 按各 nib `NSMinSize` 生效、窗口释放后台关闭全部自有 `SharedSession`。（验证：`headless UI` + `浅深色截图`）
- [x] 端点选择器：列出全部已保存 `Relational` 连接（非 SQL 连接不出现），选择未打开连接触发既有解锁/连接流程，成功后加载非系统数据库（PG 加载非系统模式），源/目标交换按钮在连接↔连接间互换全部设置、目标为「文件」时禁用交换，信息框显示连接/驱动/版本/库模式。（验证：`headless UI` + `浅深色截图`）
- [x] 高级选项弹窗（`600×600`）包含 §5.2 全部选项，默认值逐项与表一致；忽略/替换互斥、锁定目标/源表与事务互斥（MySQL 多表合并单条 `LOCK TABLES` 并在结束/取消时 `UNLOCK TABLES`）、`supports_insert_delayed=false` 禁用延迟插入、跨类型/不支持选项按能力禁用并附原因；目标为「文件」时执行期选项正确转换或禁用；所有弹窗宽度按视口夹紧且 `取消/确定` 按钮永不被遮罩溢出区遮挡。（验证：`单测` + `headless UI` + `浅深色截图目测`）
- [x] `Relational::read_export_query` 在全部关系驱动覆盖实现（BLOB 字节、精确十进制、整数、布尔、NULL 无损返回，列元数据与行对齐），生产代码无 `dialect.id()` 比较；新增 `Dialect` 方法单测通过。（验证：`单测` + `SQLite 实测` + `check-dialect-branches.sh`；三库 `NAVIDUCK_LIVE=1` 待 CI `Integration` 执行）
- [x] 跨类型类型映射（`type_map`）与目标建表：同族 `TableDesign::create_sql` 路径和跨族/`table_designer=false` 的 `create_table_sql` 路径均实现；`include_*` 各裁剪项与 `triggers` 清空生效；`include_foreign_keys` 按拓扑顺序/会话 FK 开关保证引用可插入；映射警告在摘要和日志中明确列出。（验证：`单测` + `SQLite 实测`）
- [x] 步骤二对象列表默认未勾选（从表右键/多选进入时预勾选指定对象），`(*)` 与 `(k/n)` 语义精确符合帮助（全选进入 `AllMatching` 显示 `(*)`，取消任一行转 `Explicit` 显示 `(k/n)`）；`自动`/`高级` 模式、目标名称改名与重名拦截、全部/自定义字段、全部行/每批次行数/自定义记录集（事务边界规则符合 §5.3）、记录集生成器（整数/日期范围与数量校验错误文案精确、恰好 N 个连续区间）、SQL 预览弹窗、视图 `传输为表` 全部可用。（验证：`单测` + `headless UI` + `浅深色截图`）
- [x] 步骤三摘要 4 列表格与两个同步复选框正确；同源自毁（同连接同库模式同名目标且 drop/清空）硬拦截不可确认绕过；`drop_before_create` 用 Navicat 原句弹确认、`empty_target` 非重建清空目标表列清单二次确认、目标 SQL 文件已存在弹覆盖确认。（验证：`单测` + `headless UI` + `SQLite 实测`）
- [x] 执行与日志页：`对象:`、`已处理记录:`、`已传输记录:`、`错误:`、`时间:`、`消息日志:` 实时刷新且定义准确；暂停/继续在批边界生效不占锁死循环、停止取消查询并回滚当前未提交事务、连接代际变化立即中止、`outcome_unknown` 绝不重放；目标 SQL 文件原子写（取消/失败不留半截文件、不动旧文件）与编码转换往返正确；完成后复用 M6 打开/外部编辑器/Finder 入口。（验证：`单测` + `SQLite 实库` + `headless UI`）
- [x] 配置文件：新增 `ProfileSubdir` 与 `TransferProfile` 变体 `version: 1` 读写、`profiles/<conn_id>/.transfer/data-transfer/` 路径、`save`/`另存为…`/`另存到文件…`/`加载配置文件`（跨连接聚合列表 + `从文件打开…`）完整；不存密码；缺失连接给警告并允许重选不丢其余配置；高版本/坏文件拒绝且不覆写原文件；M6 既有 profile 测试零改动通过。（验证：`单测` + `headless UI`）
- [x] 入口与快捷键：Tools 菜单「数据传输…」、快捷键 `⇧⌘T`、命令目录 `command_catalog`、导航树库/模式/表/视图右键预填与拖放入口全部工作；未实现的其他 M8 菜单项不提前出现。（验证：`headless UI` + `command_catalog` 测试）
- [ ] `F-XFER-001` 实库与静态检查：本地 `fmt`/`clippy`/四项静态脚本/`check-deps`/SQLite 离线实库/全工作区 109 套件 754 项测试与 5 张 M8 浅深色截图目测已全绿；因本机无 Docker 守护进程及 `cargo-deny`/`cargo-audit` CLI，三库 `NAVIDUCK_LIVE=1`（`tests/live/data_transfer.rs`）与依赖审计留待 CI `Integration` / `Security Audit` 通过后勾选。（验证：见 `../pr/acceptance-m8-batch-a.md`）

**批次 B：数据同步（`F-XFER-002`）**

- [x] 比较选项弹窗（`544×165`）三句精确文案与默认全勾，全不勾禁用确定；步骤二自动映射同名表（仅同库名/唯一大小写匹配才自动配）、手动选现有目标表或 `--` 禁用、未设置非空键映射的行禁用比较并明确提示；键映射/字段映射子弹窗校验目标列不重复、键列非空、identity/生成列默认不写入映射；「自动映射」在覆盖手改前确认。（验证：`单测` + `headless UI` + `目测`）
- [x] 比较引擎有界内存（单侧 keyset 游标由数据库单调推进 + 每批对向 `IN` 探测，不在 Rust 比较跨 collation 键序，单表任意行数内存不线性增长）、`value_cmp` 精确十进制/布尔/时间分隔/字节比较规则单测覆盖；Insert/Update/Delete/Same 全量精确计数；比较进度弹窗（`480×177`）实时显示当前表与阶段，可取消并保留上次完整结果。（验证：`单测` + `SQLite` + `m8_spike`；`三库实测` 用例已入 `tests/live/data_sync.rs` 待 CI）
- [x] 步骤三摘要列（`☑`/源表/目标表/插入/更新/删除）、`显示相同的表和其他` 过滤、记录过滤六档（`所有行`/`不同`/`插入`/`更新`/`删除`/`相同`）与分页（第一页/上一页/下一页/最后一页/`条记录（每页）`）、并排源/目标值高亮（`grid_inserted`/`grid_deleted`/`grid_edited`）、逐行与按动作（插入/更新/删除）勾选取消、右键 `全选`/`取消全选`/`显示辅助查看器`（多行字段对照与差异高亮）均生效且自定义行渲染不受 `DataTable` 空右键菜单抢焦点影响；预览缓存超 `20,000` 行提示样本截断但部署仍含全部差异。（验证：`单测` + `headless UI` + `目测`）
- [x] 部署语句按当前勾选状态与顺序生成；步骤四 `部署脚本`/`消息日志` 双视图、四工具栏入口（部署选项 `544×181` 四项默认值与多语句批量能力门控、重新排序脚本打开 `754×561` 编辑弹窗支持上下移动/全选/改 SQL 文本/取消放弃、复制到剪贴板含 64 MiB 上限提示、在查询编辑器打开经 `OpenQueryDraft` 转到主窗口目标库）完整；执行支持事务回滚、PG 保存点隔离遇错继续、多查询批次（仅 `supports_multi_statement_batch`）、日志开关（出错语句必写日志）、暂停/继续、停止、`outcome_unknown` 立即中止；完成后 `database_changed` 联动刷新并提供 `重新比较` 验证 0 差异。（验证：`单测` + `SQLite` + `headless UI` + `目测`；`三库实测` 含 PG 保存点用例已入 `tests/live/data_sync.rs` 待 CI）
- [x] 数据同步配置文件（`data-sync` 目录与 `data_sync` tag）保存/加载往返保留映射与选项，部署大差异 spill 临时文件在结束/取消/重比较/关窗时清理；SQLite 实库通过、MySQL/MariaDB/PG `NAVIDUCK_LIVE` 及跨类型同步测试已写入待 CI 执行，10 万行性能基准记录进 `../pr/acceptance-m8-batch-b.md`。（验证：`单测` + `SQLite` + `headless UI` + `基准`）

**批次 C：结构同步（`F-XFER-003`）与数据迁移工具（`F-XFER-004`）**（验收记录见 [../pr/acceptance-m8-batch-c.md](../pr/acceptance-m8-batch-c.md)）

- [x] 结构兼容族（`structure_sync_key`）与同 `table_designer` 能力门控生效：跨族（如 MySQL↔PG）禁用比较并指引去数据传输，源目标完全相同禁用，Oracle（`table_designer=false`）禁用并说明原因；SQLite 结构同步开启（能力增强偏差已在规格和验收记录说明）。（验证：`单测` + `headless UI`）
- [x] 比较选项弹窗（`660×590`）含 §7.2 全部选项、默认值、表子项禁用联动与 `supports_exclude`/`supports_partitions`/`supports_drop_cascade`/`lists_kind(Sequence)`/`sequence_restart_sql` 能力门控；标识符大小写三档（`默认`/`大小写相关`/`不区分大小写`）；只保留一个无歧义的 `比较索引` 项（规则见 §7.2）。（验证：`单测` + `headless UI` + `目测`）
- [x] `schema_diff` 实时快照对比：表字段/主键/外键/索引/唯一/检查/排除/自增/字符集/分区/表选项/触发器按勾选维度参与差异（未勾选维度保留目标原值使 `plan_with` 不生成对应 SQL），表快照差异、非表对象（视图、函数/过程区分、序列、事件）按归一化 DDL（词法 token 忽略 SQL 关键字大小写但保留字符串字面量大小写）对比；同名重载歧义项不覆盖不静默勾选；解析失败对象强制不可勾选；FK 正/逆拓扑部署顺序（父先建、子先删）、`plan_with` SQLite 重建（`occupied` 表名防冲突）正确。（验证：`单测` + `SQLite 实库`；三库 `NAVIDUCK_LIVE=1` 用例已入 `tests/live/structure_sync.rs` 待 CI）
- [x] 步骤二分组下拉（`按操作分组` 默认 / `按对象类型分组`）、三列树（`源对象`/`操作`/`目标对象`）与可展开 `sub_items` 明细（子项无单独复选框，部署以对象为单位）、复选切换即时刷新 `部署脚本` 页、`DDL 比较`（并排真实源/目标 DDL，行级 LCS/Myers 对齐与三色高亮图例、行号、不换行横向滚动）与 `部署脚本` 页签、底部菜单四入口可用。（验证：`单测` + `headless UI` + `浅深色截图目测`）
- [x] 步骤三部署：选项弹窗（`544×145`）只有 `遇到错误时继续` 与 `在消息日志中包含部署查询` 两项（默认 false）；`transactional_ddl=false` 显示不可回滚提示，支持事务时按对象包事务；部署前目标外部基线变更检测并弹确认（不自动 DROP 别人新建同名表）；执行/暂停/停止/消息日志/`重新比较` 闭环，部署成功后重比较全部差异为 `Same`（含触发器只改不重建整表验证）；结束后触发 `database_changed`/`Catalog`/`OutlineCache` 刷新。（验证：`SQLite 实库` + `headless UI` + `浅深色截图目测`；三库 `NAVIDUCK_LIVE=1` 用例已入 `tests/live/structure_sync.rs` 待 CI）
- [x] 结构同步配置文件（`structure-sync` / `structure_sync`）完整往返；SQLite 实库往返通过，`NAVIDUCK_LIVE` MySQL/MariaDB/PG（含 PG 序列/视图/函数/schema、MySQL/MariaDB 外键与触发器）用例已入 `tests/live/structure_sync.rs` 待 CI；`progress.md` 与规格勾选同步。（验证：`单测` + `SQLite 实库` + `headless UI`）
- [x] `F-XFER-004` 数据迁移工具收口：7 个组成工具入口全部存在且可用（M6 四件套 + 本里程碑传输/数据同步/结构同步），Tools 菜单相对顺序符合 AX，`command_catalog` 与 headless 测试验证通过，`progress.md` 标 `F-XFER-004` 为 `完成` 并写明覆盖关系与 Oracle 结构同步限制。（验证：`command_catalog` + `headless UI`）

---

## 10. 已定偏差与适配汇总（区别于后续临时遗留）

| # | 项目 | Navicat 基线 | naviduck M8 做法与理由 |
| --- | --- | --- | --- |
| D1 | `F-TOOL-003 模式分析` | 仅适用于 MongoDB 的集合模式分析 | 移出 M8 至 `M14 后续（MongoDB 专项）`（用户拍板）；不在关系型结构工具里伪装实现 |
| D2 | `F-XFER-004 数据迁移工具` | 无独立窗口，帮助页概述迁移工具集 | 不建空壳窗口，以 7 个工具入口齐备收口为 `完成`（用户拍板） |
| D3 | 窗口层级 | 主向导是独立 NSWindow，选项/生成器/部署编辑也是子 NSWindow | 主向导对齐为独立顶层窗口（用户拍板）；二级配置窗用所属窗口内 `window.open_dialog` 且最多一层子弹窗，获得可靠焦点圈定与遮罩点击保护 |
| D4 | SQLite 结构同步 | `structure_sync.html` 支持列表未列 SQLite | 基于已验证的 `table_design` 重建引擎开放 SQLite↔SQLite 结构同步（用户拍板的能力驱动矩阵），进本地 SQLite 实库测试 |
| D5 | 比较选项 `比较索引` 出现两次 | nib 表下子项与一级行各有一个同名 `Compare indexes` | UI 只显示表下子项的一个 `比较索引`（表普通索引统一由此控制；表关闭时不单独列出重复建索引风险项），避免两个同名开关歧义和重复 `CREATE INDEX` |
| D6 | 数据同步步骤三默认可见表 | 帮助提到取消勾选「显示相同的表和其他」隐藏相同表 | 规格默认 `显示相同的表和其他 = false`（先聚焦有差异表，勾选即显示全部），减少大 schema 比较后噪音 |
| D7 | 部署脚本超长文本与编辑 | 脚本页/排序窗展示全部语句 | 差异行超 `200,000` 条走私有临时 spill 文件流式执行，界面展示/排序前 `50,000` 条并显示明确提示横幅；复制上限 `64 MiB`、查询编辑器打开上限 `20,000` 条并提示，保证内存与 UI 帧安全，执行本身绝不漏句 |
| D8 | 系统菜单/工具栏按钮文案 `OK` | nib 为「好」 | 子弹窗确认按钮统一 `确定` / `OK`，与全站 M1~M7 对话框一致 |
| D9 | 表选项里的历史遗留项 | 帮助/nib 列有「使用延迟插入语句」「包含规则」「为 BLOB 使用十六进制格式」 | `INSERT DELAYED` 在现代 MySQL/MariaDB 已语法错误，按 `supports_insert_delayed=false` 禁用；规则无目录能力禁用；BLOB 统一用无损十六进制 `blob_literal` 展示禁用态说明，不做改了无效的假开关 |
| D10 | 跨族建表的完整外键/引擎私有属性 | Navicat 跨库类型映射包含部分外键转换 | 跨族目标表用 `Dialect::create_table_sql`（与 M6 导入同一契约），主键/类型按 `type_map` 精确映射并给警告；跨族外键/表级私有物理选项不承诺自动完整重建，摘要警告中明确列出未建项（同族完整保留），绝不静默假装完整 |
| D11 | `Open`/`Compare` 子弹窗的图标与标题栏 | Navicat 原生专有图标与 AppKit 工具栏样式 | 用 Lucide 图标与 `naviduck-ui` 皮肤/主题 token（项目决策 #3 不提取 Navicat 图标），尺寸按 nib pt 转 rem token |

---

## 11. 开放问题记录（全部已于规格阶段拍板）

本文档涉及的四项关键产品/架构开放问题（`F-TOOL-003` 归属、`F-XFER-004` 收口方式、数据库支持矩阵、规格与代码批次切分及窗口形态）已于 **2026-12-24 与用户逐条确认**，结论已直接落入 §1.1、§2、§4.1。规格正文中的其余默认值均按第 5/6/7 节显式表格固化，代码实施阶段不再留无默认值的待办；若并排目测或实库测试发现某个暂定 token（如 `MAPPING_EDIT_WIDTH/HEIGHT`）不合适，按 `AGENTS.md` 流程改 `tokens.rs` 并在 `02-design-tokens.md` 更新来源说明即可，不改行为契约。
