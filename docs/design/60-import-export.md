# M6 规格：导入导出

> **编号说明**：仓库既有规格遵循 `<里程碑号>0-*.md` 惯例（`1x` 为 M1、`2x` 为 M2、`3x` 为 M3、`4x` 为 M4、`14x` 为 M14、`15x` 为 M15；`00-overview.md` 第 1 节在 M0 阶段曾笼统写作 `1x-*.md`）。为避免与 M1 的 `10 ~ 12` 冲突，本规格使用 `60-import-export.md`。

覆盖功能：`F-CONN-017`、`F-CONN-018`、`F-QRY-015`、`F-QRY-016`、`F-IO-001` ~ `F-IO-004`。

行为参考（仅本地核对，不复制原文）：`dump_execute_sql.html`、`import_wizard.html`、`import_wizard_1.html` ~ `import_wizard_8.html`、`export_wizard.html`、`export_wizard_1.html` ~ `export_wizard_5.html`、`connection.html`、`migration.html`。

尺寸参考（`cargo xtask nib-tree` 本地导出）：`DumpSQLFileWindowController`、`ExecuteSQLFileWindowController`、`ExecuteSQLFileGeneralModule`、`ExportConnectionWindowController`、`ImportConnectionAskReplaceWindowController`、`ExportWizardWindowController`、`ExportWizardFileFormatModule`、`ExportWizardSavingPathModule`、`ExportWizardTableColumnsModule`、`ExportWizardAdditionalOptionsModule`、`ExportWizardExecuteLogModule`、`ImportWizardWindowController`、`ImportWizardFileFormatModule`、`ImportWizardFilePathModule`、`ImportWizardChooseSheetTableModule`、`ImportWizardPlainTextRecordOptionsModule`、`ImportWizardTaggedRecordOptionsModule`、`ImportWizardAdditionalOptionsModule`、`ImportWizardTablesMappingModule`、`ImportWizardFieldsMappingModule`、`ImportWizardImportModeModule`、`ImportWizardStartImportModule`。

---

## 1. 范围与非目标

### 1.1 M6 纳入范围

| 功能编号 | 功能 | 核心交付 |
| --- | --- | --- |
| `F-CONN-017` | 导出与导入连接 | naviduck 自有版本化 JSON 连接包格式；可选包含加密凭据（需确认/口令保护）；支持连接组、`profiles + active` 与 ID 重映射 |
| `F-CONN-018` | 导入 Navicat `.ncx` | 解析 Navicat `.ncx` XML 连接配置文件并映射到 naviduck `Connection`/`Group`；支持版本识别、凭据解密/失败守卫与不支持项提示 |
| `F-QRY-015` | 运行 SQL 文件 | 对已打开或选中连接/库/模式流式切分并执行 `.sql` 文件；编码检测、批量大小、遇错继续、事务边界、取消与断连安全 |
| `F-QRY-016` | 转储 SQL 文件 | 将数据库/模式或所选表（仅结构 / 结构 + 数据）流式转储为可重放 `.sql` 文件 |
| `F-IO-003` | 导出结果集 | 从表查看器与查询结果的 `ResultGrid` 导出当前结果或选中矩形区域 |
| `F-IO-001` | 导入向导（八步） | 选择格式 → 选择文件 → 记录格式/工作表 → 格式选项 → 映射表 → 映射字段 → 导入模式 → 保存并开始（含配置文件读写） |
| `F-IO-002` | 导出向导（五步） | 选择格式 → 保存路径 → 选择字段 → 附加选项 → 保存并开始（含配置文件读写） |
| `F-IO-004` | 格式注册表（M6 骨架） | 在 `naviduck-app-state` 建立 `FormatRegistry` 与统一 `TransferFormat` 边界；M6 注册内置格式，M5 再接入 JS 插件格式 |

### 1.2 明确非目标（不得提前混入 M6）

- **M8 数据传输与同步**：跨库直接数据传输（`F-XFER-001`）、数据同步（`F-XFER-002`）、结构同步（`F-XFER-003`）、异构数据迁移（`F-XFER-004`）、模式分析与数据字典（`F-TOOL-003/004`）。
- **M9 备份还原与自动运行**：naviduck 内置备份/还原（`F-AUTO-001 ~ 003`）、从备份提取 SQL（`F-QRY-017`）、`launchd` 计划批处理（`F-AUTO-004/005`）、外部 CLI 工具路径偏好设置（`F-PREF-009`）。M6 仅允许**保存/加载导入导出配置文件**，不实现计划调度。
- **M5 插件运行时**：`gpui-shell` JS 运行时加载、插件目录扫描、权限弹窗与 `event.kind = "import" / "export"` 宿主循环（`F-PLUG-001 ~ 008`）。M6 只定义稳定的 `FormatRegistry` 与纯数据接口，不引入 QuickJS 或修改 `naviduck-plugin`。
- **M11 AI 功能**：智能字段映射建议、错误自然语言修复（`F-AI-*`、`F-QRY-018`）。
- **私有/外部工具与未承诺格式**：ODBC 数据源导入、MS Access（`.mdb`/`.accdb`）、DBF、Parquet（留给后续内置或插件格式），以及原生 CLI 包装工具（`mysqldump`、`pg_dump`、Oracle `Data Pump` `F-ORA-012`、`MongoDump`/`MongoImport`/`MongoExport` `F-MONGO-013`）。

### 1.3 数据库支持矩阵

M6 严格遵守「能力驱动、明确拒绝，绝不静默降级（no silent degrade）」原则。生产代码禁止按 `Dialect::id()` 分支，所有差异通过 `DriverInfo`、`Family`、`DialectFeatures` 与 `Dialect` 能力方法表达。

| 数据库 | `Family` | 连接导出/导入（`017/018`） | 运行 SQL 文件（`QRY-015`） | 转储 SQL 文件（`QRY-016`） | 结果集导出（`IO-003`） | 导入/导出向导（`IO-001/002`） | 明确边界与限制 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **MySQL / MariaDB** | `Relational` | 支持 | 支持 | 支持 | 支持 | 支持 | 支持 `DELIMITER`、`USE`、`SHOW CREATE TABLE`、`SET FOREIGN_KEY_CHECKS`；`transactional_ddl = false` |
| **PostgreSQL** | `Relational` | 支持 | 支持 | 支持 | 支持 | 支持 | 每库独立会话；转储与导入遵循 `Scope`（库 + 模式）与 `search_path`；DDL 来自目录合成；脚本内 `USE` 交服务器报错，不静默吞掉 |
| **SQLite** | `Relational` | 支持 | 支持 | 支持 | 支持 | 支持 | 转储读 `sqlite_schema`；自动忽略只读 `sqlite_*` 系统对象与隐式 `rowid` 列；写入冲突/只读库报错中止 |
| **达梦 DM8** | `Relational` | 支持 | 支持 | 部分/支持 | 支持 | 支持 | `SET SCHEMA` 识别；转储覆盖表/视图/序列/触发器（依赖 `object_ddl` 能力，缺失对象类型显式记录跳过原因）；`SP_CLOSE_SESSION` 取消会杀会话并触发断连提示，不重放 |
| **SQL Server** | `Relational` | 支持 | 支持 | 部分/支持 | 支持 | 支持 | 运行 SQL 复用 `Lex::MSSQL` 的 `GO` 批切分；`[bracket]` 引用；不支持的对象 DDL 在转储日志明确标明跳过原因，不静默丢对象 |
| **Oracle** | `Relational` | 支持 | 支持 | 部分/支持（仅表/可见 DDL） | 支持 | 受限支持 | 复用 `Lex::ORACLE`（`q'[]'` / `/` 块）与 `ALTER SESSION SET CURRENT_SCHEMA`；**当前 `cancel_handle = None`**（见 `145-oracle-integration.md`），运行/导入期间「停止」仅在语句边界生效并明确文案提示；`RAW`/`BLOB` 走 `HEXTORAW`，超过单字面量上限的 LOB 写入明确拒绝，不截断 |
| **Redis** | `KeyValue` | 支持 | **明确拒绝** | **明确拒绝** | 仅非 SQL 格式（CSV/JSON/TXT/MD） | **明确拒绝** | `dialect = None`；SQL 相关入口禁用或拒绝并提示「键值数据库不支持 SQL 导入导出」；键空间导出/备份留待 M9/M14（`F-REDIS-*`） |
| **MongoDB** | `Document` | 支持 | **明确拒绝** | **明确拒绝** | 仅非 SQL 格式（CSV/JSON/TXT/MD） | **明确拒绝** | `dialect = None`；`.js` 脚本、`mongoimport`/`mongoexport` 属 `F-MONGO-013` 后续；集合文档级导入导出由 `naviduck-doc` 后续专项立项，不强套关系列映射 |

---

## 2. 分批交付计划

M6 拆分为 **A → B → C** 三个可独立合入 `main`、独立验收的交付批次。调整评估：该顺序严格符合技术依赖——**A** 先建立无 GPUI 阻塞的流式 I/O、编码检测、取消/进度与安全执行底座；**B** 在 A 的脚本执行器和 `Dialect` 能力之上补齐可回放的 SQL 转储与连接迁移；**C** 最后复用底座与 `FormatRegistry` 交付多步向导与全部格式编解码。因此维持 A → B → C 顺序，不需重排。

### 2.1 批次 A：最小闭环（运行 SQL 文件 + 结果集导出 + 公共底座）

- **包含功能**：`F-QRY-015`（运行 SQL 文件）、`F-IO-003`（结果集导出，首批内置 `CSV` 与 `SQL INSERT`）、`FormatRegistry` 基础骨架（`F-IO-004` 最小接口）、`naviduck-transfer` crate 初始化与流式执行/取消/原子写入底座。
- **入口**：
  - 导航树已打开连接/数据库/模式右键 →「运行 SQL 文件…」；主菜单「文件 > 运行 SQL 文件…」；命令面板 `transfer.run_sql_file`；支持向导航树已打开连接/数据库/模式拖入 `.sql` 文件直接打开弹窗并预填路径。
  - 表查看器工具栏「导出」按钮（解除 `naviduck-grid/src/viewer/render.rs` 既有禁用状态）与右键「导出选区 / 导出当前结果…」。
  - 查询结果底部栏「导出」按钮（解除 `naviduck-query/src/results/render.rs` 既有禁用状态）与结果选项卡右键「导出结果…」。
- **用户流程**：
  1. 运行 SQL 文件：选择连接/库/模式 → 选 `.sql` 文件 → 自动识别或手动改编码 → 设置批量大小、遇错继续、不自动提交 → 点「开始」→ 实时查看进度条、已执行语句数与错误日志 → 可点「停止」取消；完成后联动刷新连接元数据与安全表。
  2. 导出结果集：在表查看器或查询结果点击「导出」→ 选范围（当前结果 / 选中区域）与格式（CSV / SQL）→ 配置列名、分隔符/编码或表名/方言选项 → 选目标路径（若存在则二次确认覆盖）→ 原子写出结果并可「打开文件 / 在 Finder 中显示」。
- **前置依赖**：无 M6 外部依赖；需在 `naviduck-app-state` 新增 `FormatRegistry` 与对应 `actions`，在 `naviduck` 外壳接入路由，在 `naviduck-sql` 补充增量词法切分/事务切换能力接口。
- **验收标准**：
  - 流式切分并执行大于 50 MB 的多语句 `.sql` 文件（含 `DELIMITER` / `GO` / `$tag$` / `q'[]'`），内存占用不随文件线性膨胀；
  - 断连 `outcome_unknown` 时强制中止并提示，绝不自动重放；
  - `ResultGrid` 选区（含单格、矩形、带隐藏列剔除语义、含 `NULL` 和多行换行文本）导出 CSV 与 SQL `INSERT` 准确往返。

### 2.2 批次 B：迁移与备份（转储 SQL 文件 + 连接导出导入 + `.ncx` 导入）

- **包含功能**：`F-QRY-016`（转储 SQL 文件）、`F-CONN-017`（naviduck 连接导出与导入）、`F-CONN-018`（导入 Navicat `.ncx`）。
- **入口**：
  - 导航树与对象选项卡的数据库/模式/表（支持多选）右键 →「转储 SQL 文件 ▸ 仅结构 / 结构 + 数据」。
  - 主菜单「文件 > 导出连接…」「文件 > 导入连接…」；导航树空白处右键「导入连接…」；命令面板对应命令。
- **用户流程**：
  1. 转储 SQL 文件：选择保存路径 → 确认目标库/模式/对象列表与模式（仅结构 / 结构 + 数据）→ 点「开始」流式查询 DDL 与行数据写入 `.sql` → 完成后可「打开」（在查询编辑器中打开）、「使用外部编辑器打开」或「在 Finder 中显示」。
  2. 连接导出/导入：勾选要导出的连接（含组层级），决定是否包含密码（需显式确认与口令保护）；导入时选择 `.ndconn.json` 或 `.ncx`，预览解析结果与不支持/不可解密警告，处理同名冲突（替换/跳过/保留两者/取消，支持全部应用），验证后原子提交到 `ConnectionStore`。
- **前置依赖**：依赖批次 A 的流式文件/取消/进度基础设施，以及在 `naviduck-db` 增加的无损类型值读取/流式分页接口（解决当前 `ResultSet` 将 SQLite BLOB 转为 `"(BLOB) N bytes"` 的有损问题）。
- **验收标准**：
  - 对 MySQL、MariaDB、PostgreSQL、SQLite 库（含外键引用、触发器、视图、函数、BLOB/CLOB/特殊字符）执行「转储 SQL 文件 → 新建空库 → 运行 SQL 文件」往返后结构与数据一致；
  - `profiles + active` 多配置文件连接导出/导入后全部 profile 的密码、SSH/SSL 参数均可用；
  - `.ncx` 脱敏 fixture 导入覆盖正常映射、未知驱动拒绝、加密密码无法解密告警且不静默丢凭据。

### 2.3 批次 C：完整向导与格式生态（八步导入 + 五步导出 + 内置格式全集）

- **包含功能**：`F-IO-001`（八步导入向导）、`F-IO-002`（五步导出向导）、`F-IO-004`（内置格式全集：TXT、CSV、Excel `.xlsx`、HTML、XML、JSON、SQL、Markdown；并支持导出向导保存/加载配置文件）。
- **入口**：
  - 对象工具栏「导入向导」「导出向导」（仅在表/视图/查询分类按能力启用）；
  - 表查看器工具栏「导入」「导出」；
  - 导航树/对象选项卡的表、视图右键 →「导入向导…」「导出向导…」；
  - 拖放 `.csv`/`.txt`/`.xlsx`/`.json`/`.xml` 文件到对象选项卡或导航树表/数据库节点，自动启动导入向导并预填文件路径与目标表。
- **用户流程**：严格遵循第 4.6 节的五步导出与八步导入状态机，支持向导步骤来回跳转保留状态、保存/恢复 `.ndtransfer` 配置文件、预览解析行与类型推导、选择六种导入模式、实时统计与日志。
- **前置依赖**：依赖批次 A 的执行/取消/原子写模型、批次 B 的无损二进制读写与方言批量写入能力，以及已拍板确认的 Excel `.xlsx` 读写依赖（`calamine` + `rust_xlsxwriter`，见第 7 节开放问题 3）。
- **验收标准**：
  - 八步导入与五步导出完整走通，覆盖 8 种内置格式、6 种导入模式（含主键校验）、新表自动建表、配置文件保存加载；
  - 10 万行导入/导出不阻塞 UI 线程，支持中途停止、遇错继续与执行后导航树/表查看器自动刷新。

---

## 3. 架构与依赖

### 3.1 Crate 职责划分

严格遵守 `00-overview.md` 第 4 节与 `AGENTS.md` 依赖方向规则：**feature crate 之间禁止互相依赖**（`naviduck-query → naviduck-grid` 为唯一既定例外）；所有跨 feature 协作通过 `naviduck-app-state::actions` 和纯数据结构体完成，由外壳 `crates/naviduck` 组合入口。

1. **`naviduck-model`**（无 GPUI，受 `scripts/check-deps.sh` 检查）
   - 存放跨 crate 共享的纯同步数据定义（全部使用标准 `String`/`Vec<u8>`，不使用 `gpui_kit::SharedString`）：`FormatId`、`FormatCapabilities`、`FormatMeta`、`FormatOptions`、`ExportValue`、`ExportColumn`、`ExportDataset`（供 `naviduck-grid`/`naviduck-query` 经 `Arc<ExportDataset>` 传给外壳，避免深拷贝大结果集）、`TransferProfile`、`TransferStats`、`TransferError`。
2. **`naviduck-app-state`**（GPUI 状态层）
   - 在 `registry.rs` 通过 `global_registry!(FormatRegistry, FormatEntry)` 提供 `FormatRegistry`（与 `CommandRegistry` 同构，支持 `Source::Builtin` 与 `Source::Plugin(PluginId)`，停用插件时 `unregister_source` 批量清理）；`FormatEntry` 包含 `meta: FormatMeta`、`title: CommandTitle`（语言切换后即时重新解析）及异步桥接 trait `Arc<dyn TransferFormat>`（使用标准库 `Pin<Box<dyn Future<...> + Send>>` 返回未来对象）；
   - 在 `actions.rs` 定义导入导出相关 typed Actions：`RunSqlFile`、`DumpSqlFile`、`ExportResultSet`（携带 `Arc<ExportDataset>`）、`ExportConnections`、`ImportConnections`、`OpenImportWizard`、`OpenExportWizard`。
3. **`naviduck-sql` / `naviduck-db`**（无 GPUI，受 `scripts/check-deps.sh` 检查）
   - `naviduck-sql`：新增流式词法语句切分器 `ScriptSplitter`（直接复用 `span::Lex` 状态机，禁止另写扫描器，并须有单元测试证明与 `split_script` 切分结果逐条等价）；在 `DialectFeatures`（如 `errors_abort_transaction`、`supports_multi_statement_batch`、`supports_multi_row_insert`、`needs_delimiter_for_routines`）与 `Dialect` 新增转储/导入/脚本执行所需能力方法（禁止任何产品 ID 分支）。
   - `naviduck-db`：在 `Relational` 新增无损流式/分批读值接口（携带原始 `Bytes` 而非有损显示文本）与只读/事务安全执行契约。
4. **`naviduck-transfer`**（M6/M8 feature crate）
   - **纯逻辑子模块（内部严格禁止 `use gpui_kit` 与 `naviduck-app-state` 引用，保持可独立在 `tokio` 单测与未来抽离为 `naviduck-transfer-core` 给 M9/CLI 使用）**：
     - `codec/`：内置格式读写器（CSV、TXT 定宽/分隔、SQL、JSON、XML、HTML、Markdown、Excel `.xlsx`）；
     - `encoding/`：BOM 检测、UTF-8/UTF-16/GB18030/GBK/Big5/Windows-1252 转码流；
     - `runner/`：SQL 文件流式切分执行状态机；
     - `dump/`：对象依赖排序、DDL 拼接与数据流式转储状态机；
     - `pipeline/`：导入/导出行流管道、类型推断、字段映射与六种导入模式 SQL 生成；
     - `conn_bundle/`：naviduck 连接包序列化/校验与 `.ncx` XML 解析/映射；
     - `profile/`：导入导出配置文件（JSON 版本化保存与加载）；
     - `io/`：原子写临时文件（`paths::write_atomic` 或流式 `.part` + `rename`）、覆盖前检测。
   - **GPUI 界面子模块**：
     - `ui/`：运行 SQL 对话框、转储 SQL 对话框、结果集导出对话框、连接导出/导入及冲突确认对话框、五步导出向导、八步导入向导、进度与日志面板。
     - 通过 `Sessions::new_session` / `Sessions::run_rel` / `sessions::run_on` 与 `ConnectionStore` / `Workspace` 协作；对外暴露 `init(cx)` 与对话框/向导打开函数给 `crates/naviduck`。
5. **`crates/naviduck`**（应用外壳）
   - 在启动时调用 `naviduck_transfer::init(cx)`（注册内置格式与窗口动作处理器）；
   - 在 `menus.rs` / `menu_catalog.rs` 注册全局菜单与命令目录项；
   - 接收来自 `naviduck-grid`、`naviduck-query`、`naviduck-navigator` 派发的 `naviduck_app_state::actions`，调起 `naviduck_transfer` 对应窗口/对话框。

### 3.2 依赖方向图

```mermaid
flowchart TD
  shell["naviduck (app shell)"] --> transfer["naviduck-transfer"]
  shell --> featConn["naviduck-connection"]
  shell --> featNav["naviduck-navigator"]
  shell --> featGrid["naviduck-grid"]
  shell --> featQuery["naviduck-query"]
  shell --> plugin["naviduck-plugin (M5)"]

  transfer --> ui["naviduck-ui"]
  transfer --> appState["naviduck-app-state"]
  transfer --> session["naviduck-session"]
  transfer --> db["naviduck-db"]
  transfer --> sql["naviduck-sql"]
  transfer --> util["naviduck-util"]
  transfer --> model["naviduck-model"]

  featNav --> appState
  featGrid --> appState
  featQuery --> featGrid
  featQuery --> appState
  plugin --> appState

  session --> db
  db --> sql
  db --> model
  util --> sql
  appState --> model
```

> 关键约束验证：`naviduck-transfer` **不依赖** `naviduck-connection`、`naviduck-navigator`、`naviduck-grid`、`naviduck-query`、`naviduck-designer`、`naviduck-plugin` 或任何具体驱动 crate（`naviduck-mysql` 等）；`naviduck-model`、`naviduck-db`、`naviduck-sql`、`naviduck-util` 不链接 GPUI，`scripts/check-deps.sh` 保持全绿。

### 3.3 格式注册表与 M5 插件边界（`F-IO-004`）

为保证 M6 先建好注册表而 M5 无需重构即可接入 JS 插件格式（参考 `03-plugin-api.md` §2 与 §5.1）：

- **注册表位置**：`naviduck-app-state::registry::FormatRegistry`（Global，类型 `Registry<FormatEntry>`）。
- **元数据声明**（`FormatMeta`，纯数据，可序列化到向导/插件 manifest）：
  - `id: FormatId`（内置如 `"csv"`、`"txt"`、`"xlsx"`、`"json"`、`"xml"`、`"html"`、`"sql"`、`"markdown"`；插件为 `"<plugin_id>/<format_id>"`）；
  - `api_version: u32`（当前 `1`，高于宿主支持版本时拒绝注册）；
  - `name_key_or_text`（内置走 crate-local translator 保证语言切换即时刷新；插件使用 manifest 静态本地化标题）；
  - `extensions: Vec<String>`（如 `["csv"]`、`["htm", "html"]`）；
  - `capabilities: FormatCapabilities`：
    - `can_import: bool`
    - `can_export: bool`
    - `supports_result_set_export: bool`（如 CSV/SQL/JSON/XML/HTML/Markdown/Excel 为 `true`）
    - `supports_multi_object_same_file: bool`（如 Excel 多 sheet、SQL 同文件、JSON/XML 待约束）
    - `supports_append: bool`
    - `supports_encoding: bool`（二进制容器格式如 `.xlsx` 为 `false`，固定 UTF-8 内部 XML）
    - `options_schema: FormatOptionKind`（内置映射到对应步骤 3/4 选项页；插件格式可通过声明式键值选项或默认无附加选项运行）
- **统一异步执行接口**（`TransferFormat: Send + Sync`）：
  - `meta(&self) -> &FormatMeta`
  - `export_stream(&self, target: ExportTarget, schema: &[ExportColumn], stream: RowStream, options: &FormatOptions, cancel: &CancellationFlag) -> BoxFuture<'_, Result<TransferStats, TransferError>>`
  - `inspect_import(&self, source: &ImportSource, options: &FormatOptions) -> BoxFuture<'_, Result<ImportInspection, TransferError>>`（探测表/工作表名、列头与前 N 行样本）
  - `import_stream(&self, source: &ImportSource, options: &FormatOptions, cancel: &CancellationFlag) -> BoxFuture<'_, Result<ImportRowStream, TransferError>>`（流式吐出分块 `ResultChunk`，每批包含原始文本/`NULL`/`Bytes`）
- **M6 / M5 分工边界**：
  - M6 仅注册 `Source::Builtin` 格式；所有向导和结果集导出只通过 `FormatRegistry` 查询可用格式与能力，禁止在 UI 里硬编码格式列表。
  - M5 实现时，`naviduck-plugin` 只需在 `naviduck.json` 校验 `formats` 后，构造一个 `PluginTransferFormat` 适配器（把 `export_stream` / `import_stream` 转成 `03-plugin-api.md` §5.1 的 `"export"` / `"import"` 事件与 `respond_chunk` 通道），再向 `FormatRegistry` 调用 `register(..., Source::Plugin(plugin_id), ...)` 即可。M6 不提前实现 JS 运行时或事件队列。

### 3.4 公共模型：文件读写、流式处理、进度、取消、错误与原子写入

1. **大文件流式处理**：
   - 导出/转储采用「游标/分页拉取 → 格式化 → `BufWriter`（64 KiB 缓冲）直接落盘」流水线，内存仅保留单批数据（默认 1,000 行/批，可根据大 LOB 行自动缩批），不将整表或整份输出拼成单个 `String`。
   - 导入/运行 SQL 文件采用「`BufReader` 分块读取 + 编码解码器 + 增量语句/记录切分」，不调用 `std::fs::read_to_string` 整文件读入。
2. **编码与 BOM 处理**：
   - 通过 `encoding_rs`（已在 `Cargo.lock` 中）统一支持：UTF-8（可选 BOM）、UTF-16LE、UTF-16BE、GB18030、GBK、Big5、Shift_JIS、EUC-KR、ISO-8859-1、Windows-1252。
   - **读取检测优先级**：① 显式 BOM 字节序（`EF BB BF` UTF-8、`FF FE` UTF-16LE、`FE FF` UTF-16BE）→ ② 用户显式指定的编码（默认 Auto / UTF-8）→ ③ 严格 UTF-8 校验失败时**明确报错提示选择编码**，禁止静默用 `U+FFFD` 替换损坏字符并写入数据库（运行 SQL 文件/导入时出现解码错误必须立即暴露）。
   - **写出规则**：默认 UTF-8 无 BOM；勾选/选择 `UTF-8 (BOM)` 时在文件头写入 `0xEF 0xBB 0xBF`（解决 Excel 直接双击打开中文 CSV 乱码问题）；使用非 UTF-8 编码导出时，若某字符在目标编码下不可表示，**明确记录警告/报错**（受「遇到错误时继续」控制），不静默吞字。
3. **原子写入与覆盖确认**：
   - **新建/覆盖模式**：先在同目录创建临时文件 `<目标文件名>.naviduck-tmp-<pid>-<seq>`（同文件系统保证 `rename` 原子性），全程失败或用户取消时删除临时文件，**绝不破坏磁盘已有同名文件**；全部成功且 `flush` / `sync_data` 完成后，原子替换为目标路径。
   - **覆盖确认**：在写入启动前检查目标文件是否存在；系统文件保存对话框自身确认之外，对于向导步骤 2 批量路径或带时间戳路径冲突，明确提示「目标文件已存在，是否覆盖？（覆盖 / 跳过 / 取消）」。
   - **追加模式**（导出向导勾选「追加到输出文件」）：不允许用于 SQL 结构转储或已有 JSON/XML 根容器文件（明确禁用或报错「该格式不支持追加模式」）；仅允许 CSV / TXT（在存在文件时跳过表头行追加数据行），写入前先检查编码与 BOM 一致性，不匹配时拒绝追加。
4. **进度与取消**：
   - 后台任务通过共享 `TransferProgress`（`Arc<AtomicU64>` 已处理字节/行数/语句数 + 节流通道每 100ms 向 UI 推送状态与日志批次）汇报，避免每行一次 `cx.notify()` 拖垮界面。
   - 取消包含两层：① 本地 `CancellationFlag`（`Arc<AtomicBool>`），在批边界、行边界、文件读写边界立即生效；② 数据库侧调用 `session.cancel_handle()` 中断正在执行的 SQL。
   - UI 关闭对话框/选项卡时，若任务仍在运行，先弹出确认（「中止并关闭 / 继续运行」）；确认中止则先触发取消并等待本机清理完成。
5. **连接生命周期与代际守卫**：
   - 凡涉及写入或长流式会话的任务（运行 SQL 文件、转储 SQL、导入/导出向导）一律通过 `Sessions::new_session` + `sessions::run_on` 自持独占会话，**绝不复用共享元数据会话 `Sessions::run_rel`**（`run_rel` 仅用于启动向导前的只读目录查询，如列库/模式/表/列信息）。
   - 任务启动时记录 `Sessions::generation(&conn_id)`，并订阅 `SessionsEvent`。一旦收到同一连接的 `Closed` 或 `Reopening` 事件：立即置位 `CancellationFlag`、尝试调用 `session.cancel_handle()`、在当前调用结算后关闭自持会话并标为中断（若写语句已发出则按 `outcome_unknown` 提示），同时按代际丢弃过期界面更新与刷新。
6. **与既有执行/结果/会话模块的复用点**：
   - **SQL 切分**：`naviduck-sql::span::spans` 与 `naviduck_db::sql::split_script`（在 M6 基于同一 `Lex` 状态机包装成流式 `ScriptSplitter`，不复制词法规则）。
   - **数据库执行与会话安全**：`Sessions::run_rel`（只读目录）、`Sessions::new_session` + `sessions::run_on`（独占执行）、`sessions::prepare_database`、`Relational::execute`（单次提交不重放、`outcome_unknown` 结构化标记）、`Dialect::set_search_path_sql` / `restore_search_path_sql`、`naviduck_db::log`（自动记录到 `QueryExec.log` 与历史日志查看器，M6 不另写日志体系）。
   - **表格与提交**：`naviduck-grid` 的选区边界与投影顺序读取（隐藏列不导出，除非用户另选完整表导出）；结果集导出直接消费当前已接受网格数据，不触及未提交空白新增草稿。
   - **联动刷新**：运行 SQL 文件与导入向导只要向驱动提交过至少一条 SQL，无论成功、部分失败还是取消，若连接代际仍有效，结束时均沿用 `naviduck-query::run::RefreshAfterRun` 模式通知 `Workspace::database_changed(connection_id)`，同步更新导航树、DDL 与安全表查看器。

---

## 4. 逐功能行为规格

### 4.1 运行 SQL 文件（`F-QRY-015`）

- **目标与会话**：
  - 打开弹窗时自动读取当前工作区选中的连接、数据库、模式；只读展示连接/库/模式，允许在未开始前确认（未打开的连接先按 `F-CONN-012` 打开，支持密码/主密码解锁）。
  - 通过 `Sessions::new_session` 创建**本次运行独占的物理会话**（不占用导航树元数据会话，也不污染正在编辑的查询编辑器事务），运行前执行 `prepare_database` 与 `set_search_path_sql`（如有模式），运行结束后关闭该会话。
- **表单选项**（对照 `ExecuteSQLFileGeneralModule.nib`）：
  - **文件**：路径文本框 + `...` 选择按钮（支持多选？首版单文件选择，提示文本显示大小）。
  - **编码**：默认「自动检测 (UTF-8 / BOM)」，可选显式编码列表。
  - **批量大小（Batch Size）**：默认 `100`（控制一次进度刷新与批内语句数 / 多语句合并发送上限，仅在勾选「在每个运行中运行多个查询」时生效）。
  - **遇到错误时继续**：默认不勾选。勾选后单条普通 SQL 报错会记录完整 `DbError`（`[语句序号/行号] 代码 - 消息`）并继续下一条；**例外**：一旦发生 `error.is_session_lost()`（断连 / 超时杀会话）或文件解码/I/O 错误，**立即停止**，绝不忽略继续。
  - **在每个运行中运行多个查询**：默认不勾选。勾选时，将不含事务控制/上下文切换（`USE` / `SET search_path` / `SET SCHEMA` / `ALTER SESSION` / `DELIMITER` / `BEGIN` / `COMMIT` / `ROLLBACK`）的连续普通语句按 `Batch Size`（且总字节不超过驱动上限，默认 1 MiB）合并执行，仅当方言 `DialectFeatures::supports_multi_statement_batch` 为 `true` 时启用；不支持多语句单包执行的驱动（如 Oracle）自动禁用该项并提示「此数据库按单条语句逐一执行」。**若同时勾选了「遇到错误时继续」**，强制退回按单条语句逐句执行（禁用多语句合并），避免同批首条失败吞掉后续语句并确保每条错误精确定位。
  - **不自动提交 / `SET AUTOCOMMIT=0`**：默认不勾选。勾选后：
    - 开始前向方言请求 `Dialect::script_autocommit_off_sql()`（例如 MySQL `SET autocommit = 0`，其他支持显式事务的方言用 `begin_transaction()`）；
    - 若同时勾选了「遇到错误时继续」且 `DialectFeatures::errors_abort_transaction` 为 `true`（如 PostgreSQL 在语句出错后事务进入 `25P02` 中止态），每条普通语句前后使用方言保存点（`savepoint_sql` / `rollback_savepoint_sql` / `release_savepoint_sql`）隔离失败，避免后续全部语句因 `25P02` 级联失效；
    - 脚本执行期间若全部成功且未出现用户取消，结尾发送 `COMMIT`；
    - 若中途出错中止或用户取消（且会话尚未断开），弹出确认对话框询问「回滚本次未提交的更改（默认安全选项）/ 提交已执行部分」，并在正文注明：脚本内部若包含 `COMMIT` 或隐式提交 DDL（当 `!dialect.features().transactional_ddl` 时），已提交的更改无法回滚；若会话已断开（`is_session_lost()`）则不再弹窗发 `ROLLBACK`，直接提示连接中断交由服务端回滚未提交事务。
- **流式切分与进度**：
  - 使用 `naviduck-sql::ScriptSplitter` 增量喂入文件块，识别行号、字符/字节偏移，跳过纯注释与空白语句，`DELIMITER` 指令行即时生效而不发送给服务器。
  - 实时展示：当前已读取字节 / 总字节百分比、已执行语句数、成功数、失败数、耗时，以及滚动日志区（仅保留最近 2,000 行到内存滚动展示，完整执行摘要可复制/导出）。
- **断连与 `outcome_unknown`**：
  - 严格复用 `Relational::execute`：已提交语句若在等待响应时断连，返回 `is_session_lost() && is_outcome_unknown()`；立即中止后续所有语句，用本地化错误提示明确说明「第 N 条语句已提交但连接中断，服务器执行结果未知，后续语句已停止且不会自动重放」。
- **日志与刷新**：
  - 所有执行的 SQL 由驱动侧 `naviduck_db::log` 写入 `QueryExec.log`；只要提交过至少一条 SQL，任务结束（含失败/取消）后触发 `Workspace::database_changed`。

### 4.2 转储 SQL 文件（`F-QRY-016`）

- **范围与模式**：
  - 右键数据库或模式时：默认导出该范围下可见对象（按当前「显示隐藏/系统对象」规则过滤系统库/系统模式，允许在对话框内进一步勾选排除对象）；右键一张或多张表时：预选这些表。
  - 模式选项：「仅结构」与「结构 + 数据」。
- **转储文件结构与顺序**（仅结构 / 结构 + 数据）：
  1. **头部注释**：生成工具标识、源服务器版本（脱敏，不含密码）、源库/模式名、转储时间戳、字符集说明。
  2. **前置会话设置**（通过 `Dialect::dump_prologue_sql(disable_fk)`）：例如 MySQL 的 `SET NAMES utf8mb4; SET FOREIGN_KEY_CHECKS = 0;`，SQLite 的 `PRAGMA foreign_keys = OFF;`，PG 按需设置安全搜索路径等。
  3. **结构 DDL 顺序**（受 `Relational::object_kinds()` 与能力约束）：
     - 先序列 / 自定义类型 / 域（PG / DM / Oracle 等，避免建表默认值引用不存在的序列或类型）；
     - 再表（按外键拓扑排序——无环按被引用表在前、有环时靠前置关闭外键或将 `ALTER TABLE ... ADD CONSTRAINT FOREIGN KEY` 拆到表数据之后，视方言能力而定）：每张表按选项先写 `Dialect::drop_if_exists_sql`，再写 `Relational::object_ddl` 获取的 `CREATE TABLE`（SQLite 跳过 `sqlite_sequence` 的 `CREATE TABLE` 避免语法报错）；
     - 独立索引（当 `DialectFeatures::standalone_indexes` 且 `object_ddl` 未内联时）；
     - 表数据（仅「结构 + 数据」模式）；
     - 视图、实体化视图（按依赖或安全顺序）；
     - 函数、过程、触发器、事件（必要时自动插入 `DELIMITER ;; ... DELIMITER ;` ——由 `DialectFeatures::needs_delimiter_for_routines` 控制，禁止判断 `dialect.id()`！）。
  4. **后置还原设置**（`Dialect::dump_epilogue_sql(disable_fk)`）：恢复外键检查等。
- **数据值、字符串、LOB 与二进制转义**：
  - 必须通过批次 B 在 `Relational` 新增的无损读行接口读取每列真实值（`ExportValue::Null | Bool | Int | Float | Text | Bytes`），**不得使用带 `"(BLOB) N bytes"` 截断文本的 `ResultSet`**。
  - 转义规则全部委托给 `Dialect`：
    - `NULL` → `NULL`；
    - 字符串 → `Dialect::string_literal`（正确处理单引号翻倍、反斜杠、控制字符/换行；当文本含 NUL `\0` 且 `DialectFeatures::text_rejects_nul` 如 PostgreSQL 时，显式报错拒绝或跳过，不静默截断）；
    - 二进制 / BLOB / `bytea` / `RAW` → `Dialect::binary_literal(&bytes)`（如 MySQL `0x...`、PG `'\\x...'::bytea`、SQLite `X'...'`、Oracle `HEXTORAW('...')`、MSSQL/DM `0x...`）；
    - 日期时间 / 数值 → 原样保留精度与小数秒/时区，不经 IEEE-754 浮点精度损毁高精度 `DECIMAL`/`NUMERIC`（保持十进制字符串直出或按类型引用）；
    - 事务与批量 `INSERT`：每张表数据按扩展插入大小上限（默认 256 KB，可配置，单行超限时退化为单条 `INSERT`）分批；方言支持时可选 `BEGIN ... COMMIT` 包裹每表或每批数据以加速回放。
- **事务一致性**：
  - 在独占只读转储会话上执行（如 MySQL `START TRANSACTION WITH CONSISTENT SNAPSHOT` / PG `BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY` / SQLite `BEGIN`），由 `Dialect::consistent_dump_begin_sql()` 提供，确保多表转储时的数据快照一致；若方言无快照语法则退回单表分页读并在日志注明非全局快照。
- **完成后操作**：对照 `DumpSQLFileWindowController.nib` 底部「打开」下拉按钮：支持「在查询编辑器中打开」（超阈值文件提醒大文件提示后按 M3 规则打开）、「使用外部编辑器打开」、「在 Finder 中显示」。

### 4.3 结果集导出（`F-IO-003`）

- **数据来源与作用域**：
  - 表查看器 & 查询结果：均导出当前内存中已加载并经投影处理的结果数据（`GridModel` 当前可见列与可见排序，已隐藏列不导出）；不触发额外全表网络查询（导出整表/全库大量数据请使用「导出向导」）。
  - 作用域选项：
    - **当前结果**（默认）：当前页/当前结果集全部已加载行（自动排除未提交的空白新增行草稿；若有未提交修改，提示导出的是「当前网格可见值（含未提交编辑）」还是仅导出，明确按所见即所得并提示）；
    - **选中区域**：当用户框选了矩形/行/列选区（含多于 1 格或整行/整列选中）时默认可用，只导出选区交叉的行列。
- **首批格式（批次 A）与扩展（批次 C）**：
  - 批次 A 内置：**CSV（`*.csv`）**、**SQL `INSERT`（`*.sql`）**；
  - 批次 C 自动接入 `FormatRegistry` 中所有 `supports_result_set_export == true` 的格式（TXT、Excel `.xlsx`、JSON、XML、HTML、Markdown 及 M5 插件格式）。
- **CSV 规则**：
  - 标准 RFC 4180：字段含分隔符、引号、CR/LF 时用文本限定符包裹并将内部限定符双写；
  - 可选「包含列标题」（默认开启）、「分隔符」（默认 `,`）、`NULL` 表示（默认空字符串，可选 `NULL` 字面量）、「编码」（默认 UTF-8，可选 UTF-8 with BOM / UTF-16LE / GB18030 等）。
- **SQL `INSERT` 规则**：
  - 目标表名：若结果有统一表名（表查看器或单表 `ColumnOrigin`）自动预填并按当前方言加引号，否则允许用户填写表名（如 `exported_table`）；
  - 列名使用网格可见列名；`NULL` 输出 `NULL`；值按目标库方言的 `Dialect::typed_literal` 格式化；
  - 当连接无 SQL 方言（`MongoDB` / `Redis`）时，**禁用/不提供 SQL 格式**，仅允许 CSV/JSON/TXT/Markdown 等非 SQL 格式。
  - **既有限制透明提示**：若当前结果网格中存在 SQLite `"(BLOB) N bytes"` 等有损占位字符串，在界面给予提示（「结果网格中的二进制列为摘要显示；如需无损导出二进制数据请使用导出向导」），不静默把 `"(BLOB) 16 bytes"` 伪装成原始二进制。
- **覆盖确认与取消**：
  - 系统保存面板确认目标路径，原子写入临时文件后替换；导出大结果集（如 10 万行）在后台执行，提供可取消进度反馈。

### 4.4 naviduck 连接导出与导入（`F-CONN-017`）

- **文件格式**（`.ndconn.json` 或 `.json`，UTF-8 JSON）：
  ```json
  {
    "version": 1,
    "format": "naviduck-connections",
    "exported_at": "2026-12-02T09:00:00Z",
    "crypto": { "kind": "none" },
    "groups": [ { "id": "g-...", "name": "...", "parent": null } ],
    "connections": [ /* 完整 Connection 对象，含 profiles + active、databases、color、starred、remark、extra */ ]
  }
  ```
  - 仅导出用户勾选的连接及其祖先连接组（避免导出无关空组；支持「全选 / 取消全选」，对照 `ExportConnectionWindowController.nib`）。
- **密码与秘密字段处理**：
  - **默认不导出密码**（勾选框「导出密码 / Export Password」默认不勾选）：所有 `Connection` 的每个 `profile` 下 `general.password`、`ssh.password`、`ssh.passphrase` 置为 `null`，并将对应 `save_password` / `save_passphrase` 设为 `false`。
  - **勾选「导出密码」**：
    1. 弹出显式确认提示：说明导出文件将包含连接凭据；
    2. 若当前 `ConnectionStore` 处于主密码锁定状态（`is_locked()`），先走现有主密码解锁对话框；若本机密钥读取失败或某连接密文不可解，列出无法解密的连接名（与 `12-secrets.md` 一致，不静默伪造）；
    3. 要求用户设置**导出加密口令**（使用与 `12-secrets.md` 相同的 Argon2id + XChaCha20-Poly1305 派生密钥，`crypto` 字段写为 `{"kind":"passphrase","salt":...,"m_kib":19456,"t":2,"p":1,"check":...}`，每个 profile 的每个秘密字段固定以 `{conn_id}/{profile_ix}/{field}` 作为 AAD 单独加密，**绝不写入本机钥匙串密钥本身**）；若某连接部分秘密字段在本地已损坏/无法解密，先列出受影响连接与字段并要求用户确认是否清空该项后导出或取消；若用户留空导出口令，必须进行二次明确确认并写入 `{"kind":"plain"}`（仅当用户明确同意明文存放时才写明文，见第 7 节开放问题 2）。
- **导入流程与冲突处理**：
  - 读取与校验：检查 `format == "naviduck-connections"` 与 `version == 1`；`version > 1`、损坏 JSON 或存在连接组循环引用（`parent` 形成环或指向自身）时立即报错拒绝，不动内存与磁盘；若连接引用的 `group` 不存在，则置顶（`group = None`）并在导入摘要警告或按严格校验拒收（均不得造成树遍历死循环）。
  - 若 `crypto.kind == "passphrase"`，先弹出输入导出密码对话框校验 `check`；密码错允许重试，取消则中止导入。
  - 若本地 `ConnectionStore` 启用了主密码且锁定，先解锁；然后获取本地存储密钥。
  - **组与 ID 重映射**：
    - 忽略或重映射导入文件里的旧 `GroupId` / `ConnectionId`：对新增组生成新 `GroupId`（按名称+父组与本地现有组合并或新建，维持父子拓扑顺序）；对新增连接一律生成全新 `ConnectionId`（`new_connection_id()`），杜绝覆盖本地已有连接目录 `profiles/<id>/`！
  - **名称冲突处理**（对照 `ImportConnectionAskReplaceWindowController.nib`）：
    - 当目标组下已存在同名连接时弹出冲突询问：「连接“xxx”已存在。是否替换？（跳过 / 替换 / 保留两者 / 取消）」，带「对所有冲突执行此操作」复选框。
    - 选「替换」：更新该目标连接配置（保留其目标 `ConnectionId`），对所有 `profiles` 的秘密字段用目标 `ConnectionId`（AAD `{target_conn_id}/{field}`，走 `ConnectionsFile::set_profile_secret`）重新加密，不删除其既有本地查询文件夹；若目标连接当前处于打开状态（`Sessions::state(id).is_open()`），提示用户并通过 `ReopenConnectionId` / `Sessions::close_for_reopen` 重新打开以生效（见 `11-connection.md` 第 4 节）；
    - 选「保留两者」：生成新 `ConnectionId` 与不冲突名称（如 `xxx (2)`）；
    - 选「跳过」：保留本地不变。
  - **全量 `profiles` 重加密与原子保存**：
    - 导入过程中必须遍历每个连接 `profiles` 数组的**每一项**，解密导入凭据并用本地 `ConnectionStore` 密钥 + 最终 `ConnectionId` 重新加密（参照 `ConnectionsFile::reencrypt`）；
    - 所有连接转换并加密成功后，构造单个候选 `ConnectionsFile` 通过 `ConnectionStore::commit` 一次性原子落盘。任一步失败，内存与磁盘保持原样。

### 4.5 Navicat `.ncx` 导入（`F-CONN-018`）

- **文件格式与解析**：
  - 解析 Navicat 导出的 XML 格式 `.ncx`（根节点 `<Connections Ver="1.1">` / `<Connections Ver="1.2">` 及内部 `<Connection .../>` 元素；使用已在 `Cargo.lock` 的 `quick-xml` 流式解析，严格限制 XML 实体/大小防止异常文件拖死）。
  - 实际样本字段在代码落地前用脱敏/真实 Navicat 导出文件再做一次字段核对，本节先固化已知核心映射与未知项处理原则：

| `.ncx` 源字段/属性 | naviduck 目标映射 | 状态 / 备注 |
| --- | --- | --- |
| `ConnectionName` | `Connection::name` | 必选，缺失时回退 `Host_Port` |
| `ConnType` | `Connection::driver` | 映射：`MYSQL`→`mysql`，`MARIADB`→`mariadb`，`PGSQL`/`POSTGRESQL`→`postgres`，`SQLITE`→`sqlite`，`MSSQL`→`mssql`，`ORA`/`ORACLE`→`oracle`，`DM`/`DAMENG`→`dameng`（`待实测`），`MONGODB`→`mongodb`，`REDIS`→`redis`。其他类型（如 `SNOWFLAKE`、`ODBC`）**明确拒绝并列入导入报告** |
| `Host`, `Port`, `Database`, `DatabaseFileName`, `UserName`, `SavePassword` | `general.*` | 端口校验 `u16`；SQLite `DatabaseFileName` → `general.file` |
| `Password` | `general.password` | 见下方「加密与不可读凭据守卫」 |
| `Encoding`, `AutoConnect`, `KeepAlive`, `KeepAliveInterval`, `Compression`, `Socket`, `ConnTimeout`, `ReadTimeout`, `WriteTimeout`, `InitQueries` | `advanced.*` | 空或无效数值回退默认值 |
| `SSL`, `SSL_Mode`, `SSL_ClientKey`, `SSL_ClientCert`, `SSL_CACert`, `SSL_Cipher`, `SSL_CRL`, `SSL_VerifyCert` | `ssl.*` | 字符串路径照录；若本地文件不存在，导入后在摘要中**警告**路径失效 |
| `SSH`, `SSH_Host`, `SSH_Port`, `SSH_UserName`, `SSH_AuthenMethod`, `SSH_Password`, `SSH_SavePassword`, `SSH_PrivateKey`, `SSH_Passphrase`, `SSH_SavePassphrase` | `ssh.*` | `SSH_AuthenMethod` 映射 `Password`/`PublicKey`/`Both`；未知认证方式拒绝并警告 |
| 分组属性 / `<Group>`（若存在） | `groups` + `Connection::group` | 按 `.ncx` 版本结构还原组层级（具体 XML 节点格式标注 `待实测`） |
| `Color`, `Remark` | `color`, `remark` | 颜色映射到 naviduck 7 色板，未知颜色忽略并记摘要 |
| Navicat Cloud / Project ID、`DriverVersion`、`SettingsLocation`（指向 Navicat 目录）、窗口状态 | **明确忽略** | 绝不把 `SettingsLocation` 指向 Navicat 自身目录；始终生成全新 `ConnectionId` |
| `HTTPTunnel`、`Kerberos`/`PAM`/`Azure AD`/`Windows Auth` | **明确不支持 / 警告** | M6 不支持 HTTP 隧道（M13）与外部企业认证；导入时标记「不支持的认证/隧道模式，已跳过对应配置」 |

- **加密密码与不可读凭据守卫（严禁静默丢失）**：
  - Navicat `.ncx` 中的 `Password` / `SSH_Password` / `SSH_Passphrase` 通常为加密十六进制串（Ver 1.1 为 Blowfish，Ver 1.2 为 AES-128-CBC；部分版本或企业导出可能不含密码，或采用用户口令/新版未知加密格式）。
  - 处理规则：
    1. 若密码字段本身为空且 `SavePassword == false`：正常映射为「未保存密码」。
    2. 若密码字段**非空**：尝试按对应 `.ncx` 版本已知算法解密；若解密结果不是有效 UTF-8 或版本算法不支持，或 `.ncx` 带有独立保护密码：
       - 首先提示是否需要输入 `.ncx` 解密密码（如适用）；
       - 若仍无法解密，**绝不静默丢弃成空密码并显示“导入成功”**！必须在导入预览/确认弹窗中列出所有凭据不可读的连接，让用户显式选择：「清空不可读密码并导入（将 `save_password` 设为 `false`，连接时手动输入）」或「跳过这些连接 / 取消导入」。
- **总结报告**：导入完成后展示清晰摘要（成功导入 N 个、跳过 M 个、不支持的驱动/字段清单、SSL/SSH 本地密钥路径缺失警告）。

### 4.6 导入与导出向导（`F-IO-001`、`F-IO-002`）

#### 4.6.1 导出向导（五步，对照 `ExportWizard*.nib` 与 `export_wizard_1 ~ 5.html`）

- **公共窗体框架**（`720 × 620`）：顶部标题 + 步骤指示（1/5 ~ 5/5）；底部左侧「配置」（读取/保存/另存为配置文件）+ 执行后「打开」按钮，右侧「上一步」「下一步」「开始 / 暂停 / 停止 / 关闭」。
- **步骤 1 — 选择文件格式**（`ExportWizardFileFormatModule`）：
  - 从 `FormatRegistry` 读取全部 `can_export == true` 的格式：TXT (`*.txt`)、CSV (`*.csv`)、Excel (`*.xlsx`)、HTML (`*.htm;*.html`)、XML (`*.xml`)、JSON (`*.json`)、SQL (`*.sql`)、Markdown (`*.md`) 及已注册插件格式。
  - 校验：必须选中 1 种格式才能「下一步」。
- **步骤 2 — 选择保存路径**（`ExportWizardSavingPathModule`）：
  - 默认文件夹 +「更改…」目录选择器；
  - 待导出对象复选表格（若从表/视图/已保存查询节点进入则预勾当前对象；支持全选、取消全选；**未保存的无标题查询**不出现在此列表，需通过 `F-IO-003` 结果集导出或先保存后再进向导）；
  - 当所选格式 `supports_multi_object_same_file == true`（如 Excel 多工作表、SQL 同文件）时，提供「将已选择的导出到同一文件」开关及合并文件名输入；否则每个对象独立一行设置目标文件名，自动补全格式扩展名；
  - 编码下拉框（当 `supports_encoding == true` 时启用；Excel `.xlsx` 禁用并固定 UTF-8）；
  - 「添加时间戳」复选框 + 格式选择（`YYYYMMDD`、`YYYYMMDD_HHMMSS` 等）；
  - 校验：至少勾选 1 个对象且所有勾选对象输出路径合法。
- **步骤 3 — 选择字段**（`ExportWizardTableColumnsModule`）：
  - 当导出源为**已保存查询**（无固定表字段元数据或按查询结果集直接导出）时，**自动跳过本步**（导航条标为跳过，「上一步」从第 4 步直接回第 2 步）；
  - 多对象时顶部「源表」下拉切换每个对象；
  - 「所有字段」开关（默认勾选，开启时锁定下方复选框代表导出全列，避免表新增列失效）+ 全选/取消全选 + 字段列表（含列名与类型）。
  - 校验：每个已勾选对象至少保留 1 个导出字段。
- **步骤 4 — 选择附加选项**（`ExportWizardAdditionalOptionsModule`）：
  - 按所选格式动态显示选项，公共项含「追加到输出文件」（仅兼容格式启用）与「遇到错误时继续」；
  - 文件格式区：包含列的标题、XML 使用属性格式、JSON 导出为旧格式（`{"RECORDS": [...]}` 根键 vs 新格式顶层数组 `[...]`）、记录分隔符（LF/CR/CRLF）、字段分隔符（Tab/Semicolon/Comma/Space/None/Other Symbol）、文本限定符（`"`/`'`/无）、SQL（仅数据/结构+数据/包含 DROP/扩展 INSERT/最大语句 KB）；HTML/Markdown 可选表标题与对齐；
  - 数据格式区：如果零留空白、零填充日期、日期排序（MDY/DMY/YMD/YDM/DYM/MYD）、日期分隔符、时间分隔符、小数点符号、二进制数据编码（Base64 / Hex `0x` / 无编码）。
- **步骤 5 — 保存并开始**（`ExportWizardExecuteLogModule`）：
  - 覆盖检查：非追加模式下若目标文件已存在，开始前弹出覆盖确认；
  - 执行：后台独占只读会话（按对象逐个分页/流式读出，再流式写临时文件并原子替换）；
  - 面板展示：当前源对象、总计、已处理、耗时、滚动日志与进度条；支持「暂停 / 继续」（在行批边界暂停，不持长数据库锁挂起事务）与「停止」（取消当前查询并清理未完成的临时文件）；
  - 配置文件：可随时点「保存 / 另存为」将步骤 1~4 选项写入配置目录的 `profiles/<conn_id>/.transfer/export/<名称>.json`（`version: 1`），后续重新打开向导可直接加载复用。

#### 4.6.2 导入向导（八步，对照 `ImportWizard*.nib` 与 `import_wizard_1 ~ 8.html`）

- **公共窗体框架**（`754 × 506`）：底部含配置文件「保存 / 另存为」、步骤「上一步 / 下一步」、「停止」、「开始」。
- **步骤 1 — 选择文件格式**（`ImportWizardFileFormatModule`）：
  - 从 `FormatRegistry` 读取 `can_import == true` 的格式：TXT、CSV、Excel (`*.xlsx`)、XML、JSON 及插件格式（ODBC / Access 明确不提供）。
- **步骤 2 — 选择文件**（`ImportWizardFilePathModule`）：
  - 「添加文件…」多文件选择 + 列表删除；编码下拉（自动检测 / 手动指定；Excel 禁用）。
  - 校验：至少存在 1 个可读非空文件。
- **步骤 3 — 记录格式 / 选择工作表**（`ImportWizardPlainTextRecordOptionsModule` / `TaggedRecordOptionsModule` / `ChooseSheetTableModule`）：
  - **TXT / CSV**：记录分隔符（LF/CR/CRLF）；选择「分隔符」（字段分隔符 + 文本限定符）或「固定宽度」（可视化列断点标尺：点击添加断点、拖动调整、双击移除）。
  - **XML / JSON**：指定代表一条记录的标签/节点路径（XML 单层记录标签；多层嵌套 XML 明确提示「暂不支持多层嵌套 XML，请平铺或选择叶子记录节点」）；XML 可勾选「将标签的属性视为表字段」。
  - **Excel `.xlsx`**：工作表复选列表（全选、取消全选、反选）。
- **步骤 4 — 格式选项**（`ImportWizardAdditionalOptionsModule`）：
  - 字段名称行（复选框 + 1-based 行号，默认第 1 行；取消勾选时自动生成 `field1, field2...`）；
  - 数据行范围（起始行 ~ 可选结束行）；
  - 日期时间格式（日期排序、日期时间排序、日期分隔符、四位数年份、时间分隔符）+ **实时样例预览**；
  - 其他格式（小数点符号、二进制数据编码：Base64 / Hex `0x`）。
- **步骤 5 — 映射表**（`ImportWizardTablesMappingModule`）：
  - 列出每个源（文件名 / 工作表）：源名 → 目标表（可下拉选库/模式内现有表，或输入新表名）；
  - 若目标表名不在现有表列表中，自动勾选「新表（Is New）」状态；多表支持批量检查重名/非法标识符。
- **步骤 6 — 映射字段**（`ImportWizardFieldsMappingModule`）：
  - 顶部源表切换下拉；
  - 映射网格：勾选导入、源字段、目标字段（现有表下拉匹配；新表可编辑名称）、目标类型（下拉取自 `Dialect::column_types()`，自动对样本前 1,000 行推导整数/小数/布尔/日期时间/文本长度）、长度、小数点、允许 NULL、主键开关；
  - 快捷菜单：「全部智能匹配」（忽略大小写与下划线近似匹配）、「全部按顺序匹配」、「全部取消匹配」、「复制字段」、「重新检测数据类型」；
  - 网格下方或切换标签提供**前 20 行解析结果预览**，方便用户确认分隔符/编码/日期格式未配错。
  - **关键校验**：若将在第 7 步选择 `Update`、`Append/Update`、`Append without update`、`Delete` 任一按主键匹配的模式，目标映射中必须至少勾选 1 个主键列（现有表读主键元数据，允许用户显式指定匹配键列；无任何匹配键时步骤 7 对应模式禁用并明确提示原因）。
- **步骤 7 — 选择导入模式**（`ImportWizardImportModeModule`）：
  - 六选一单选组（在 `01-feature-inventory.md` 所列 5 种模式基础上，按 Navicat 17 `ImportWizardImportModeModule.nib` 补齐「追加但不更新」）：
    1. **追加（Append）**：将全部源行 `INSERT` 到目标表。
    2. **更新（Update）**：按匹配键 `UPDATE` 目标表已有行；未匹配行忽略。
    3. **追加或更新（Append/Update）**：按匹配键存在则 `UPDATE`，不存在则 `INSERT`（通过 `Dialect` 能力方法生成方言原生 Upsert 或事务内键探测写入，禁止比较 `Dialect::id()`）。
    4. **追加但不更新（Append without update）**：匹配键已存在则跳过，不存在则 `INSERT`。
    5. **删除（Delete）**：按匹配键 `DELETE` 目标表记录。
    6. **复制（Copy）**：先清空目标表全部记录（`DELETE FROM` 或支持事务时优先可回滚清空），再插入全部源记录；点击「开始」前对已有数据的目标表弹出二次确认。
  - 「高级…」子弹窗（`441 × 222`）：
    - 在每个运行中运行多个查询（视方言批量能力而定）
    - 使用扩展 INSERT 语句 + 最大语句大小（KB，默认 `256` KB；不支持多行值的方言禁用）
    - 使用 NULL 取代空白字符串
    - 忽略外键约束（仅当方言提供安全会话级开关如 `Dialect::dump_prologue_sql(true)` 时可用，否则禁用并提示）
    - 遇到错误时继续
- **步骤 8 — 保存并开始**（`ImportWizardStartImportModule`）：
  - 建表：若步骤 5 标记为「新表」，先通过 `Dialect` 能力（与 `naviduck-schema` 共用标识符引号和类型拼写）生成并执行 `CREATE TABLE`（建表失败时立即停止该表导入并记入错误日志，**不向不存在的表发成千上万条失败 INSERT**）。
  - 执行流：在独占操作会话上执行（遵循 `05-architecture-foundations.md` 不重放规则）；当未勾选「遇到错误时继续」且方言事务可控时，尽量包在批事务/整表事务内以便失败回滚（明确提醒不支持事务 DDL 的库新建表本身不可回滚）。
  - 统计面板：`Table: i/n`、`Added`、`Updated`、`Deleted`、`Processed`、`Error`、`Time`、滚动错误日志与进度条。
  - 完成后：发送 `Workspace::database_changed` 刷新对象树与打开的查看器；支持「保存 / 另存为」配置文件至 `profiles/<conn_id>/.transfer/import/<名称>.json`。

---

## 5. 界面与工程约束

### 5.1 入口汇总

| 入口位置 | 菜单 / 控件 | 对应动作 | 生效范围 / 启用条件 |
| --- | --- | --- | --- |
| 主菜单「文件」 | 「运行 SQL 文件…」「导出连接…」「导入连接…」 | `RunSqlFile` / `ExportConnections` / `ImportConnections` | 「运行 SQL 文件」在选中已打开关系型连接时启用；连接导入导出始终启用 |
| 导航树连接节点右键 | 「运行 SQL 文件…」 | `RunSqlFile` | 已打开的连接且 `Family::Relational` |
| 导航树数据库/模式节点右键 | 「运行 SQL 文件…」「转储 SQL 文件 ▸ 仅结构 / 结构 + 数据」 | `RunSqlFile` / `DumpSqlFile` | 已打开的连接且 `Family::Relational` |
| 导航树/对象选项卡表/视图右键 | 「导入向导…」「导出向导…」「转储 SQL 文件 ▸ …」（仅表） | `OpenImportWizard` / `OpenExportWizard` / `DumpSqlFile` | 仅 `Family::Relational`；非 SQL 连接对应项禁用并附原因 |
| 对象选项卡工具栏 | 「导入向导」「导出向导」 | `OpenImportWizard` / `OpenExportWizard` | 表/视图/查询分类且 `Family::Relational` |
| 表查看器工具栏 | 「导入」「导出」 | 批次 A：「导入」保持禁用，「导出」触发 `ExportResultSet`；批次 C：「导入」触发 `OpenImportWizard`（预填当前表），「导出」提供「导出当前结果 / 导出向导…」菜单（分别对应 `ExportResultSet` 与 `OpenExportWizard`） | 表查看器加载完成且非提交中；NoSQL 无此查看器 |
| 查询结果底部栏 | 「导出」 | `ExportResultSet` | 结果集非空 |
| 拖放（Drag & Drop） | 拖 `.sql` 到库/连接；拖 `.csv/.xlsx/.json/.xml` 到表/库 | `RunSqlFile` / `OpenImportWizard` | 目标连接已打开且 `Family::Relational` |
| 命令面板（`⇧⌘P`） | 影子命令目录注册上述全局命令 | 对应 typed Action | 受各自 `CommandInfo::enabled` 约束 |

### 5.2 反馈、空态与窄窗口

- **进度与失败反馈**：任务进行中禁用修改配置按钮，「关闭」改为「停止/取消」；完成时区分「全部成功（绿色摘要）」「部分成功（存在忽略错误，黄色警告 + 错误数与查看日志）」与「失败/中断（红色错误，显示原始 `DbError` 与 `outcome_unknown` 说明）」。
- **空态**：结果集为 0 行时导出提示「当前结果为空，将仅导出列标题（如已勾选）」；导入文件为空或无可解析列时阻止进入步骤 5 并给出清晰定位提示。
- **窄窗口行为**：主窗口最小尺寸 `800 × 500`（`window::MIN_WIDTH/HEIGHT`）。向导模态对话框宽度与高度在小于父窗口可用区时自动按外层边距夹紧并在内部表单区启用垂直/水平滚动条，底部操作栏按钮始终完整可见（防止触发 `AGENTS.md` 中的「窄对话框内容溢出遮罩导致误关」坑）。
- **单行截断**：所有文件名、路径、连接名、表名、字段名在列表/表格/状态行中一律使用 `naviduck_ui::skin::truncated`，父级 flex 容器必加 `min_w_0`。

### 5.3 Token、Icon 与 i18n 约束

- **Token**：以下来自 nib 与暂定尺寸的新 token 在代码实施阶段统一写入 `crates/naviduck-ui/src/tokens.rs` 并在 `docs/design/02-design-tokens.md` 登记来源；界面代码禁止裸 `px(...)` / 颜色值（必须例外处加 `// raw-px: <理由>`）：

| token | 值（pt） | 来源 |
| --- | --- | --- |
| `transfer.run_sql_window` | `640 × 480` | `nib:ExecuteSQLFileWindowController/NSWindowRect` |
| `transfer.dump_sql_window` | `655 × 480` | `nib:DumpSQLFileWindowController/NSWindowRect` |
| `transfer.export_conn_window` | `480 × 422` | `nib:ExportConnectionWindowController/NSWindowRect` |
| `transfer.import_conn_conflict_window` | `480 × 117` | `nib:ImportConnectionAskReplaceWindowController/NSWindowRect` |
| `transfer.export_wizard_window` | `720 × 620` | `nib:ExportWizardWindowController/NSWindowRect` |
| `transfer.import_wizard_window` | `754 × 506` | `nib:ImportWizardWindowController/NSWindowRect` |
| `transfer.import_mode_adv_window` | `441 × 222` | `nib:ImportWizardImportModeModule/NSWindowRect` |
| `transfer.wizard_footer_height` | `52` | 暂定：参照向导底栏高度 `64` / `52`（待并排目测） |
| `transfer.log_view_height` | `240` | `nib:ExportWizardExecuteLogModule` / `ImportWizardStartImportModule` 日志框高度 `241`/`242` |

- **图标**：按需增补的 Lucide 图标（如 `upload`、`download`、`file-spreadsheet`、`file-up`、`file-down`）必须在实现时加入 `crates/naviduck-ui/src/assets.rs` 的 `ExtraIcons`，确保 `every_icon_used_in_the_sources_loads` 测试通过；**不提取 Navicat 原生图标**。
- **i18n**：`crates/naviduck-transfer/locales/en.yml` 与 `zh-CN.yml` 成对补齐；遵守 `scripts/check-i18n.sh` 规则——**生产代码（`crates/*/src/**/*.rs` 非测试段）禁止出现中文字符**；每个格式、向导步骤或导入模式使用静态匹配或把动态 key 逐条登记在 `scripts/i18n-dynamic-keys.txt`，确保 `scripts/check-i18n.sh` 通过。

---

## 6. 测试与验收

### 6.1 分批测试策略（脱敏 fixture）

所有测试使用的 `.ncx`、`.ndconn.json`、`.csv`、`.xlsx`、`.sql` fixture 统一放在 `crates/naviduck-transfer/tests/fixtures/`，仅使用虚假主机（`127.0.0.1` / `db.example.invalid`）、测试账号（`test_user`）与随机生成口令，**严禁提交真实业务连接、真实密码或 Navicat 专有原文样本**。所有等待 `naviduck-db` 异步任务完成的 `#[gpui_kit::test]` 用例开头必须调用 `cx.executor().allow_parking()`；打开弹窗或向导后执行点击的用例初始化时必须调用 `cx.set_reduce_motion(true)`（参见 `AGENTS.md` 已知的坑）。

| 测试类型 | 批次 A | 批次 B | 批次 C |
| --- | --- | --- | --- |
| **单元测试（非 GPUI）** | 流式 `ScriptSplitter`（与 `split_script` 等价性及 `DELIMITER`/`GO`/`$tag$`/`q'[]'`/大文件分块）；BOM 与多编码检测/错误拒收；CSV 转义与 SQL `INSERT` 字面量；原子写入失败保留原文件 | `.ndconn.json` 加解密、多 profile 全遍历、组环校验与 ID 重映射、损坏/高版本拒绝；`.ncx` XML 解析、映射、坏密文拒绝；转储拓扑排序与 BLOB/NUL/精度转义 | 8 种格式编解码往返（TXT 定宽/分隔、CSV、Excel、JSON 新旧格式、XML 属性/元素、HTML、Markdown）；类型推导与 6 种导入模式 SQL 计划；配置文件序列化幂等 |
| **实库测试（`NAVIDUCK_LIVE=1`）** | MySQL 8 / MariaDB 11 / PG 16 / SQLite 执行含存储过程、触发器、出错继续、`AUTOCOMMIT=0`（含 PG `SAVEPOINT` 隔离）回滚、中间停止、连接关闭中断与 `outcome_unknown` | 三服务端 + SQLite「转储库/表 → 新库运行回放」结构+数据（含二进制 BLOB/中文/外键环）全等校验 | 六种导入模式在 MySQL/PG/SQLite 实库往返（追加/更新/Upsert/无更新追加/删除/复制）；大表（≥ 5 万行）流式导出导入一致性 |
| **Headless UI 测试（`#[gpui_kit::test]`）** | 运行 SQL 对话框（选文件/编码/开始/取消/报错定位）；表查看器与查询结果点击「导出」弹出并完成 CSV/SQL 导出及覆盖确认 | 转储 SQL 对话框；连接导出（密码确认、主密码解锁）与导入冲突弹窗（跳过/替换/保留两者/全部应用、已开连接重连提示） | 五步导出向导与八步导入向导全步跳转、条件跳过（查询跳过选列）、字段映射/预览、保存与加载配置文件 |
| **浅深色截图与性能** | 运行 SQL / 结果导出弹窗浅深色截图（`目测`）；50 MB SQL 流式运行内存与帧耗时基线 | 转储 SQL / 连接导入导出 / 冲突弹窗浅深色截图（`目测`） | 五步导出 / 八步导入典型步骤浅深色截图（`目测`）；10 万行 CSV/Excel 流式导出内存峰值与帧耗时检查 |

### 6.2 验收清单（分批勾选）

**批次 A 验收**
- [x] `F-QRY-015`：支持 UTF-8 / UTF-8 BOM / UTF-16LE / UTF-16BE / GB18030 / GBK / Big5 / Shift_JIS / EUC-KR / ISO-8859-1 / Windows-1252 严格编解码（拒绝损坏字节与不可映射字符）；流式切分执行 `ScriptSplitter` 与 `spans` 全方言等价；取消、遇错继续、`AUTOCOMMIT=0`（含 PG `errors_abort_transaction` 保存点隔离）、连接关闭/重开终止与 `outcome_unknown` 不重放均通过单测、SQLite 实库及 headless UI 校验。（注：本机未启用 Docker 守护进程，MySQL/MariaDB/PG 容器实库与 50 MB 压测暂记录为未测项；见 `../pr/acceptance-m6-batch-a.md`。）（验证：`单测` + `SQLite` + `headless UI` + `目测`）
- [x] `F-IO-003`：表查看器与查询结果网格支持当前结果/选区导出为 CSV 与 SQL `INSERT`；覆盖确认与同目录临时文件原子写保护生效；NoSQL 结果拒绝 SQL 格式；SQLite `(BLOB) N bytes` 占位单元格显示显式警告。（验证：`单测` + `headless UI` + `目测`）
- [x] `FormatRegistry` 在 `naviduck-app-state` 就绪，M6 仅以 `Source::Builtin` 注册且无 feature 间循环依赖；纯逻辑子模块不含 `gpui_kit` / `naviduck-app-state` 引用。（验证：`单测` + `scripts/check-deps.sh`）

**批次 B 验收**
- [x] `F-QRY-016`：`Relational::read_export_batch` 已在全部 6 个关系驱动实现无损读取；SQLite 实库「转储 → 新建空库 `F-QRY-015` 运行回放」（含外键拓扑序、视图、触发器、无损 BLOB `X'...'`、中文与 NULL）及 DM8/MSSQL/Oracle 能力驱动转储与不支持对象显式跳过日志均通过单测、集成测试、headless UI 与浅深色截图目测。（注：本机未启用 Docker 守护进程，MySQL/MariaDB/PG 容器实库往返暂留待 CI/Docker 环境复验；见 `../pr/acceptance-m6-batch-b.md`。）（验证：`单测` + `SQLite` + `headless UI` + `目测`）
- [x] `F-CONN-017`：连接导出/导入保留 `profiles + active` 与祖先组层级；勾选「导出密码」支持 Argon2id + XChaCha20-Poly1305 口令加密及空口令明文二次确认，导入覆盖版本/格式/组环校验、跨 profile 全量重加密、主密码解锁、ID 重映射、冲突处理（跳过/替换/保留两者/取消/全部应用）及替换已开连接重连提示，全部通过单测、fixture 回归、headless UI 与浅深色截图目测。（验证：`单测` + `headless UI` + `目测`）
- [x] `F-CONN-018`：`.ncx` 导入支持 Ver 1.1（Blowfish）/ Ver 1.2（AES-128-CBC，经 OpenSSL 交叉校验）与可选解密口令、嵌套组/属性/多配置/SSH/SSL 映射、未知驱动拒绝与不可读密文显式弹窗选择（清空导入/跳过，绝不静默丢密码），已归档全脱敏 `.ncx`/`.ndconn.json` fixture。（注：本地 `reference/` 无现成 `.ncx` 样本，部分 Navicat 版本分组 XML 变体仍标注 `待实测`；见 `../pr/acceptance-m6-batch-b.md`。）（验证：`单测` + `headless UI` + `目测`）

**批次 C 验收**
- [x] `F-IO-002`：五步导出向导覆盖 8 种内置格式、保存路径与时间戳、字段选择（已保存查询自动跳过，无标题查询不列入）、附加选项、进度/批边界暂停与停止及 `.transfer/export/<name>.json` 配置文件保存加载。（注：本机未启动 Docker 守护进程，MySQL/MariaDB/PG 容器实库复验留待 CI；见 `../pr/acceptance-m6-batch-c.md`。）（验证：`单测` + `SQLite` + `headless UI` + `100k 流式基准` + `目测`）
- [x] `F-IO-001`：八步导入向导覆盖 TXT/CSV/Excel/XML/JSON、交互式固定宽度标尺/分隔符、XML 嵌套告警、格式选项实时日期样例、映射表与新建表（`is_new`）、1000 行类型推导与智能匹配、20 行预览、六种导入模式（无主键自动禁用键匹配模式）与 `441×222` 高级选项弹窗、执行统计、`WorkspaceEvent::DatabaseChanged` 联动刷新及 `.transfer/import/<name>.json` 配置文件保存加载。（注：同上，MySQL/MariaDB/PG 6 模式容器实库待 CI 复验；见 `../pr/acceptance-m6-batch-c.md`。）（验证：`单测` + `SQLite` + `headless UI` + `目测`）
- [x] 全量本地静态与功能检查（`fmt`、`clippy`、`check-deps.sh`、`check-dialect-branches.sh`、`check-i18n.sh`、`check-raw-px.sh`、`cargo test`、10 万行 CSV/XLSX 基准、浅深色截图目测通过并附验收记录 `../pr/acceptance-m6-batch-c.md`；`cargo deny` / `audit` 与 Docker 容器 `NAVIDUCK_LIVE=1` 由 CI 执行，新增 crate 均已按 `Cargo.toml` / `Cargo.lock` 核对为 MIT / Apache-2.0 / CC0-1.0 无 GPL）。（验证：`本地全检` + `目测`；`CI 待跑`）

### 6.3 `docs/progress.md` 待更新功能行（随各代码批次转正）

| 功能编号 | 名称 | 归属批次 | 代码落地前状态 | 完成后目标状态与验证要求 |
| --- | --- | --- | --- | --- |
| `F-QRY-015` | 运行 SQL 文件 | A | 未开始 | 完成；单测 + 三库/SQLite 实库 + headless UI + 浅深色截图 |
| `F-IO-003` | 导出结果集 | A | 未开始 | 完成（A 批含 CSV/SQL，C 批补全格式）；单测 + headless UI + 截图 |
| `F-IO-004` | 插件格式（M6 注册表部分） | A / C | 未开始 | 部分（M6 注册表与内置格式完成；JS 插件加载留 M5）；单测 |
| `F-QRY-016` | 转储 SQL 文件 | B | 未开始 | 完成；转储→回放实库回归 + 单测 + headless UI + 截图 |
| `F-CONN-017` | 导出与导入连接 | B | 未开始 | 完成；加密/重映射/冲突单测与 headless UI + 截图 |
| `F-CONN-018` | 导入 Navicat `.ncx` | B | 未开始 | 完成；脱敏 `.ncx` fixture 单测 + 坏密文守卫回归 + 截图 |
| `F-IO-002` | 导出向导 | C | 未开始 | 完成；8 格式编解码单测 + 实库 + headless UI + 截图 |
| `F-IO-001` | 导入向导 | C | 未开始 | 完成；6 导入模式实库回归 + headless UI + 截图 |

---

## 7. 开放问题（待拍板）

以下问题无法仅靠现有规格或仓库代码确定，需在对应代码批次开工前由用户拍板。每个问题均列出「问题 / 建议默认值 / 风险 / 影响的批次」：

1. **Navicat `.ncx` 密码解密覆盖范围（已确认，采用建议默认值）**
   - **问题**：历史公开文档化的 Navicat `.ncx`（Ver 1.1 Blowfish / Ver 1.2 AES-128-CBC）采用固定密钥，但 Navicat 新版本或受密码保护的 `.ncx` 可能使用用户口令或平台级保护；同时仓库本身无现成 `.ncx` 样本。
   - **已采纳结论（采用建议默认值）**：内置支持历史公开的 Ver 1.1（Blowfish）/ Ver 1.2（AES-128-CBC）标准算法解密与可选解密口令输入；对任何版本不识别或解密失败的密文，严格弹窗询问「清空密码后导入（连接时手输）/ 跳过」，严禁静默丢失凭据。若有本地 `reference/` 样本，核对字段后仅保留脱敏 fixture 进仓库，未拿到的边界标注为「待实测」。
   - **风险**：若用户使用最新版 Navicat 导出的 `.ncx` 变更了加密方案，可能只能导入连接元数据而需重输密码（安全无损）。
   - **影响的批次**：批次 B（`F-CONN-018`）。

2. **naviduck 连接导出勾选「导出密码」时的保护机制（已确认，采用建议默认值）**
   - **问题**：勾选「导出密码」时，是否强制要求用户输入一个导出加密口令，还是允许用户确认后导出明文密码？
   - **已采纳结论（采用建议默认值）**：默认强制输入导出加密口令（使用 `naviduck_model::crypto` 的 Argon2id + XChaCha20-Poly1305 加密）；若用户留空口令，弹显式警告二次确认（「空口令将以明文保存密码，存在泄露风险，确定继续？」）后才允许无口令导出。
   - **风险**：强制口令最安全，但自动化脚本/快速同人分享可能偏好允许显式确认后的无口令文件。
   - **影响的批次**：批次 B（`F-CONN-017`）。

3. **Excel（`.xlsx`）读写依赖选型与许可证合规（已确认，采用建议默认值）**
   - **问题**：`Cargo.lock` 尚无 `.xlsx` 读写 crate。`00-overview.md` 要求许可证兼容 Apache-2.0（禁止 GPL）且需通过 `cargo deny`。
   - **已采纳结论（采用建议默认值）**：读取采用 `calamine`（MIT，默认关闭 `chrono` 特性），写出采用 `rust_xlsxwriter`（MIT / Apache-2.0 双许可，开启 `constant_memory` 流式低内存模式）。两者均通过 `cargo deny` 许可证与安全审计约束。
   - **风险**：引入新依赖需经 `cargo deny` 与二进制体积增量检查。
   - **影响的批次**：批次 C（`F-IO-001`、`F-IO-002`、`F-IO-004`）。

4. **NoSQL（MongoDB / Redis）在 M6 的导出导入定位（已确认）**
   - **问题**：MongoDB（`Document`）与 Redis（`KeyValue`）已接入首版，在 Navicat 中各自有独立的 `MongoExport`/`MongoImport`（`F-MONGO-013`）及键值备份。M6 是严格拒绝 NoSQL 进入关系向导，还是顺带为 MongoDB 集合提供 JSON/CSV 简化导出？
   - **已采纳结论（默认值）**：M6 仅允许从已打开的命令行/结果网格导出非 SQL 格式（CSV/JSON/TXT/MD；批次 A 支持 CSV）；关系型「运行 SQL / 转储 SQL / 8 步导入 / 5 步导出」明确拒绝 `Document`/`KeyValue`（禁用并提示），将 MongoDB 集合导入导出留给 M14 `F-MONGO-013`。
   - **风险**：短期内用户在 MongoDB 集合右键点不到 M6 导入导出向导，但能防止把文档嵌套模型强塞进关系列映射造成数据失真。
   - **影响的批次**：批次 A（`F-IO-003` 菜单过滤）、批次 B（`F-QRY-016`）、批次 C（`F-IO-001/002`）。

5. **M14 新增关系型驱动（DM8 / MSSQL / Oracle）在「转储 SQL」的覆盖深度（已确认，采用建议默认值）**
   - **问题**：MySQL/PG/SQLite 已有完整对象设计器与 `object_ddl`；而 DM8/MSSQL/Oracle 首版 `object_ddl` 覆盖面有限（例如 Oracle 暂缓包/复杂对象、MSSQL 无完整触发器/存储过程转储验证）。
   - **已采纳结论（采用建议默认值）**：批次 B 优先对 MySQL/MariaDB/PostgreSQL/SQLite 保证全库结构+数据往返（含外键/视图/函数/触发器/BLOB/中文）；DM8/MSSQL/Oracle 对 `object_kinds()` + `object_ddl()` 已支持的表/视图/索引/序列/触发器输出结构与数据，对暂未支持的复杂对象在转储日志和完成摘要中明确打印跳过原因，不静默假装完整备份。
   - **风险**：用户若误以为 DM/Oracle 转储包含包体/表空间全量对象，可能遗漏对象——通过转储完成摘要中的显式警告列清单即可缓解。
   - **影响的批次**：批次 B（`F-QRY-016`）。

6. **无损二进制读取改造范围（局部导出接口 vs 全局 `ResultSet` 升级，已确认）**
   - **问题**：当前 `Relational::execute` 返回 `ResultSet`（`Vec<Vec<Option<String>>>`），SQLite 会把 `Blob` 格式化为 `"(BLOB) N bytes"`，MySQL 会对 `Bytes` 做 `from_utf8_lossy`。是在 `Relational` 新增仅用于转储/导出的 `read_export_batch`（返回 `ExportValue`），还是直接把 `ResultSet` 全局升级为保留原始字节？
   - **已采纳结论（默认值）**：在 `naviduck-db` 为 `Relational` 新增带默认分页回退的 `read_export_batch`（返回 `ExportValue`），由各关系型驱动实现无损读取（批次 B 落地），保持既有 `ResultSet`、表查看器与查询结果网格零破坏；批次 A 结果集导出对 SQLite `(BLOB)` 占位符做显式界面提示并引导使用批次 B/C 导出。
   - **风险**：选择局部接口可使批次 A 零阻塞、低风险落地；代价是批次 A 结果集导出仍受 `ResultSet` 文本化限制，无法从表查看器直接无损导出 SQLite BLOB。
   - **影响的批次**：批次 A（`F-IO-003` 边界提示）、批次 B（`F-QRY-016`）、批次 C（`F-IO-002`）。
