# M9 规格：数据生成（三步向导）

> 本文档与 [90-backup-automation.md](90-backup-automation.md) 配套，覆写 M9「数据生成」相关功能与架构边界。公共无 GPUI 核心（`naviduck-drivers`、`naviduck-transfer-core`、`naviduck-automation-core`）及依赖约束见 `90-backup-automation.md` §2。

覆盖功能：`F-TOOL-006`（数据生成）、`F-DATA-015`（表查看器工具栏「生成数据」入口）。

行为参考（仅本地核对，不复制原文）：`data_generate.html`、`data_generate_1.html` ~ `data_generate_3.html`、`data_rdbms.html`。

尺寸与文案参考（本地 `reference/nib/*.json`、`cargo xtask nib-tree`、`reference/ax/*-menubar.json`）：`DataGenerationWindowController`、`DataGenerationGeneralModule`、`DataGenerationObjectSelectionModule`、`DataGenerationOptionModule`、`DataGenerationSummaryModule`、`DataGenerationTableGenerateOrderModule`、`DataGenerationDeploymentModule`、`DataGenerationSQLPreviewDialog`。

已核对的关键 nib 事实：

1. `DataGenerationWindowController`：`NSWindowRect = {816, 690}`，`NSMinSize = {655, 532}`，标题 `Data Generation` → `数据生成`。顶部横幅 `{0,618},{816,72}`（`Target Database` + 图标）；内容区 `{0,61},{816,557}`；底部栏高 `61`/`64` 含左侧 `NSSegmentedControl {20,20},{113,24}`（`Save Profile ▾`：`Save` / `Save As`）、`Load Profile`（`{96,24}`）、`Option`（`{65,24}`）、`Table Generation Order`（`{166,24}`），右侧 `Back`/`Next`（`{90,32}`）。
2. `DataGenerationGeneralModule`：目标连接（`Connection`）、数据库（`Database`）、模式（`Schema`）下拉 + `Information` 说明框（无「文件」页签）。
3. `DataGenerationObjectSelectionModule`：左右分栏，左侧 `Database Objects` 勾选树 + 底部 `NSSearchField`（`24pt` 高），右侧显示选中表的生成行数设置与各列生成器配置列表。
4. `DataGenerationOptionModule`：`NSWindowRect = {590, 600}`，标题 `Options` → `选项`，底部 `Cancel` / `OK`（`{66,24}` / `{70,24}`），5 个核心复选框：`Continue on error`、`Empty tables before generating data`、`Use transaction`、`Use extended insert statements`、`Run multiple insert statements`。
5. `DataGenerationTableGenerateOrderModule`：`NSWindowRect = {480, 270}`，列表 + `Cancel` / `OK`。
6. `DataGenerationSummaryModule`：第 3 步预览与确认页，`Preview` 标题、`Tables:` 下拉框（`120×24`）、`Regenerate` 按钮（`94×24`）及样本数据预览网格；点「开始」进入 `DataGenerationDeploymentModule`（`714×535` 内部布局：`Objects:`、`Processed Records:`、`Transferred Records:`、`Errors:`、`Time:`、进度条与 `Message Log:`）。
7. `DataGenerationSQLPreviewDialog`：`NSWindowRect = {600, 400}`，底部 `Cancel` / `OK`，展示当前表样例生成的 `INSERT` SQL。

---

## 1. 范围与入口

### 1.1 入口与预填

1. **主菜单「工具 > 数据生成…」**（`crates/naviduck/src/menus.rs`）：位于「数据传输…」之后、「数据字典…」之前，完全对齐 `reference/ax/*-menubar.json` 中 Tools 菜单顺序（`数据传输…` → `数据生成…` → `数据字典…` → `数据同步…` → `结构同步…`）。
2. **命令面板**：`tools.data_generation`（Action `OpenDataGeneration { scope: Option<Scope>, tables: Vec<String> }`）。
3. **导航树与对象选项卡**：右键数据库 / 模式 / 表（单选或多选）→ `数据生成…`，打开向导并自动预填连接/库/模式；若右键对象为表，在步骤二自动勾选这些表并默认跳转或定位到步骤二。
4. **表查看器工具栏入口（`F-DATA-015`）**：在 `crates/naviduck-grid/src/viewer/render.rs` 工具栏（`export` 之后或邻近操作组）新增「生成数据」按钮（仅 `ObjectKind::Table` 且会话空闲时启用；视图 `ObjectKind::View` 禁用），点击派发 `OpenDataGeneration` 打开数据生成向导并预填当前表。

### 1.2 非目标

- 不支持向视图（View）或非关系型库（Redis / MongoDB）生成测试数据；向导步骤一的连接下拉仅列出 `Family::Relational` 连接，步骤二对象树仅列出可写表（过滤系统表）。
- 不做服务端存储过程编排或跨库联合外键（外键引用查找限于当前目标库/模式内存在或同批先生成的父表）。

---

## 2. 三步向导交互与子弹窗

### 2.1 步骤一：目标选择（`DataGenerationGeneralModule`）

- 复用连接/库/模式选择逻辑（仅列 `Family::Relational` 连接；选中未打开连接触发既有解锁/连接流程；`has_schemas = true` 时显示模式下拉）。
- 右侧/下方 `Information` 摘要区展示目标驱动名、服务器版本、字符集/库名与只读提示；未选定有效目标库（或带模式方言未选模式）时禁用「下一步」。

### 2.2 步骤二：对象与列生成器配置（`DataGenerationObjectSelectionModule`）

- **左栏（`Database Objects`，默认宽 `320pt` 可调）**：
  - 顶部标题 + 带复选框的表列表 + 底部搜索过滤框 + `全选` / `取消全选`。
  - 选择并高亮某张表时，异步加载其 `table_columns` 与 `foreign_keys`（缓存于向导状态，避免重复查询）并填充右栏；未加载完时显示加载指示，不得阻断其他交互。
- **右栏（选中表的生成配置）**：
  - 表级设置行：
    - `生成行数`（`number_of_rows`，默认 `1000`，允许 `1 ..= 10_000_000`，输入校验为正整数）。
    - `重置种子` / `确定性种子`（默认随机种子；支持固定种子以便回归与测试可复现）。
    - 快捷操作按钮：`自动匹配生成器`、`SQL 预览…`（打开 `DataGenerationSQLPreviewDialog` `600×400` 展示前 20 条拟生成的 `INSERT` 语句）。
  - 字段列表（每列一行，左侧勾选框决定是否出现在 `INSERT` 列清单中）：
    - **默认勾选规则**：普通列与无自增主键默认勾选；自增列（`AUTO_INCREMENT` / `SERIAL` / `IDENTITY` / `AUTOINCREMENT`）与数据库 `GENERATED ALWAYS` 计算列默认**不勾选**（由数据库自增或计算生成），允许用户手动勾选（若为 `IDENTITY` 强制覆盖走 `Dialect::identity_values_override_sql` 能力）。
    - **每列字段配置**：字段名 + 类型标签 + `生成器` 下拉（按 §3 分类检索/分组）+ 核心参数区（动态随所选生成器变化，如 `Min`/`Max`、`格式`/`正则`、`自定义列表`、`引用父表.列`）+ `NULL 百分比`（`0..=100`，仅对 `nullable == true` 列启用，默认可按非主键可空列给 `0%` 或用户调高；主键/NOT NULL 列强制禁用并保持 `0%`）+ `唯一值` 开关（`unique`，支持小域冲突重试或顺序递增保证）。

### 2.3 步骤三：预览与执行（`DataGenerationSummaryModule` + `DataGenerationDeploymentModule`）

- **预览态（`DataGenerationSummaryModule`）**：
  - `Tables:` 下拉框列出所有已勾选表；`Regenerate` 按钮按新种子重新生成内存预览样本（默认预览每表最多 `50` 行，不写库）。
  - 预览表格展示该表当前勾选列的生成样本与 `(NULL)` 样式。
  - 点击底部「开始」（`Start`）前：若 `Option` 中勾选了 `Empty tables before generating data`，弹出危险确认框列出将被清空的表名单，防止误删数据。
- **执行态（`DataGenerationDeploymentModule`）**：
  - 顶部统计：`Objects:`（已完成/总表）、`Processed Records:`、`Transferred Records:`（实际写入行数）、`Errors:`、`Time:`（`(0.0s)`）、分隔线、`Message Log:` 与底部进度条。
  - 底部按钮切换为「停止」（`Stop`）与禁用「上一步」；完成后恢复关闭按钮并提示摘要，随后派发 `WorkspaceEvent::DatabaseChanged` 通知表查看器与对象列表刷新统计行。

### 2.4 子弹窗与配置文件

1. **选项弹窗（`DataGenerationOptionModule`，`590 × 600` pt）**：
   - `遇到错误时继续`（`continue_on_error`，默认 `false`）
   - `生成数据前清空表`（`empty_tables`，默认 `false`）
   - `使用事务`（`use_transaction`，默认 `true`；在 `errors_abort_transaction == true` 且 `continue_on_error == true` 时使用逐批保存点，复用 `naviduck-transfer-core::pipeline::deploy` 策略）
   - `使用扩展插入语句`（`extended_insert`，默认 `true`，仅当方言支持多行 `VALUES (...), (...)` 时生效）
   - `在每个运行中运行多个插入语句`（`multiple_insert_statements`，默认 `false`，按方言 `supports_multi_statement_batch` 门控）
   - 批大小（`batch_size`，默认 `1000` 行/批）
2. **表生成顺序弹窗（`DataGenerationTableGenerateOrderModule`，`480 × 270` pt）**：
   - 默认按已选表之间的外键依赖拓扑排序（父表在前、子表在后；存在自引用或环时按字母序打破环并在提示行说明）。
   - 支持上移/下移调整自定义生成顺序，与「自动拓扑排序」一键重置。
3. **配置文件（`ProfileSubdir::DataGeneration`）**：
   - 保存在 `profiles/<conn_id>/.transfer/data-generation/<name>.json`，`TransferProfile::DataGeneration { version: 1, data: DataGenerationProfileData }`。
   - 保存目标数据库/模式、选项、表生成顺序、每表生成行数及每列生成器与参数；不含密码。

---

## 3. 生成器目录与算法规范（`naviduck-automation-core::datagen`）

全部生成器均为无 GPUI 纯 Rust 实现，接收确定性 `ChaCha8Rng`（支持可复现测试与「重新生成」）、行索引 `row_index: u64`、表/列元数据与当前上下文（如已插入的父表主键值缓存），输出 `ExportValue`（无损写入 `row_writer` / `insert_batch_sql`）。

### 3.1 内置生成器分类（共 42 种，覆盖 Navicat 约 40 类生成器）

| 分类 | 生成器（`GeneratorKind`） | 参数与行为 |
| --- | --- | --- |
| **基础与数值（7）** | `AutoIncrement` | 起始值 `start: i64`（默认 1）、步长 `step: i64`（默认 1） |
| | `RandomInteger` | 范围 `min: i64`..=`max: i64`（按列有符号/无符号范围自动夹紧） |
| | `RandomDecimal` | `min: f64`..=`max: f64`、`scale: u8`（默认按列精度或 2，输出 `ExportValue::Numeric` 保证精确小数） |
| | `Boolean` | `true_weight: u8`（0–100%，默认 50%） |
| | `Constant` | 固定文本/数值字面量 |
| | `NullValue` | 始终输出 `ExportValue::Null` |
| | `BitFlags` | 固定宽度位串 / 0..=1 整数 |
| **文本与标识（8）** | `Uuid` | UUID v4 或 v7（可配置大写/小写/无连字符） |
| | `RandomString` | 最小/最大长度、字符集（字母/数字/字母数字/可打印 ASCII/中文常用字） |
| | `Regex` | 支持常见有限正则子集生成（`[A-Z]`、`[a-z]`、`[0-9]`、`\d`、`\w`、字面量、`{m}`、`{m,n}`、`?`、`+`/`*` 上界夹紧至 16、分组选择 `(A\|B\|C)`）；不支持回溯/前瞻并在配置界面即时校验报错 |
| | `LoremWords` | 英文/中文词句段落生成（词数/句数范围） |
| | `CustomList` | 从用户给定列表（换行/逗号分隔）顺序或随机抽取，支持权重 |
| | `EnumSet` | 自动从列 SQL 类型（如 `ENUM(...)`/`SET(...)` via `naviduck_util::sql_type`）提取候选项 |
| | `JsonDocument` | 生成结构合法的 JSON 对象/数组文本（可配置键数/深度，保证 `JSON.parse` 有效） |
| | `RandomBytes` | 指定字节长度范围的二进制 `ExportValue::Bytes` |
| **个人与联系（10）** | `FullName` | 支持 `en` / `zh-CN` 词库（内置静态数组，不依赖外网/外部文件） |
| | `FirstName` | `en` / `zh-CN` 名字 |
| | `LastName` | `en` / `zh-CN` 姓氏 |
| | `Username` | 基于小写字母数字与下划线组合（`user_xxxx` 或名拼组合） |
| | `Email` | 合法 RFC 风格测试邮箱（`local@example.com` 等常用测试域名） |
| | `Phone` | `zh-CN` 11 位测试号段（`138xxxx`）或标准格式号码（可配置模式） |
| | `Gender` | 性别标签（`M`/`F` 或 `男`/`女` 等可配集合） |
| | `Age` | 整数年龄范围（默认 `18..=75`） |
| | `CompanyName` | `en` / `zh-CN` 企业名 |
| | `JobTitle` | 常见职位名 |
| **地理与区域（5）** | `Country` | 国家/地区名或 ISO-3166 两字母码 |
| | `ProvinceState` | 省/州名 |
| | `City` | 城市名 |
| | `StreetAddress` | 街道门牌号 |
| | `PostalCode` | 邮政编码（6 位数字或 US 5 位） |
| **网络与金融（6）** | `Ipv4` | 随机合法 IPv4 地址（排除保留地址可选，默认 RFC 5737 / 普通随机） |
| | `Ipv6` | 标准 8 组 16 进制 IPv6 |
| | `MacAddress` | `XX:XX:XX:XX:XX:XX` |
| | `Url` | `https://example.org/...` 合法 URL |
| | `DomainName` | 合法二级/三级域名 |
| | `CurrencyAmount` / `CreditCardLuhn` | 货币金额（`Numeric`）与通过 Luhn 校验的测试卡号（仅限测试前缀如 `4000...`） |
| **时间与日期（4）** | `Date` | `start_date`..=`end_date`（`jiff::civil::Date`，格式 `YYYY-MM-DD`） |
| | `Time` | `start_time`..=`end_time`（`HH:MM:SS`） |
| | `DateTime` | `start_dt`..=`end_dt`（`YYYY-MM-DD HH:MM:SS`） |
| | `Year` | `min_year`..=`max_year`（默认 `1990..=2030`） |
| **关系与引用（2）** | `ForeignKeyLookup` | 按父表和被引用列采样真实存在值或本批刚插入父表值（若父表无可用值且列非空则明确报错中止，若可空则按策略输出 `NULL`） |
| | `ColorHex` | `#RRGGBB` 颜色码 |

### 3.2 列自动匹配策略（`auto_match_generator`）

1. 若列存在外键引用（`ForeignKey`）→ 自动绑定 `ForeignKeyLookup { ref_schema, ref_table, ref_column }`，并将父表排在生成顺序前列。
2. 若列为非外键主键：整数选 `AutoIncrement`（若非数据库自增且已勾选）；文本/CHAR(36)/UUID 类型选 `Uuid`；否则按类型回退。
3. 基于列名小写启发式（仅在明确匹配时提升体验，可随时手动改选）：
   - `*email*` → `Email`；`*phone*` / `*mobile*` / `*tel*` → `Phone`；`*uuid*` / `*guid*` → `Uuid`；`*url*` / `*website*` → `Url`；`*ip*` → `Ipv4`；`*mac*` → `MacAddress`；`*zip*` / `*postal*` → `PostalCode`；`*city*` → `City`；`*country*` → `Country`；`*company*` / `*org*` → `CompanyName`；`*username*` → `Username`；`*name*` → `FullName`；`*price*` / `*amount*` → `RandomDecimal`。
4. 其余列按 `naviduck_util::sql_type::type_kind(sql_type)` 映射：`Integer` → `RandomInteger`、`Real`/`Numeric` → `RandomDecimal`、`Boolean` → `Boolean`、`Date` → `Date`、`Time` → `Time`、`DateTime`/`Timestamp` → `DateTime`、`Json` → `JsonDocument`、`Binary` → `RandomBytes`、`Enum`/`Set` → `EnumSet`、`Text` → `RandomString`（长度受列声明最大长度夹紧，例如 `VARCHAR(10)` 不生成超长字符串导致插库截断错误）。

### 3.3 外键采样、唯一性约束与执行安全

- **外键池加载**：在生成子表前，针对 `ForeignKeyLookup` 引用的 `(parent_schema, parent_table, parent_col)`，分批从数据库读取最多 `10_000` 个去重现有值（`SELECT DISTINCT col FROM parent LIMIT 10000`）作为外键采样池（若同批刚刚生成并成功提交了父表，在写入子表前从数据库刷新该池，确保父子键严格满足外键约束）。
- **唯一性保障**：对标记 `unique == true` 或单列唯一索引/主键列：维护当前生成窗口内去重集合（上限与生成行数匹配；`AutoIncrement` 天然单调唯一；`RandomInteger`/`CustomList` 若域基数小于请求行数，在校验阶段提前报错提示「唯一值数量不足」而不是无限死循环）。
- **分批插入与取消**：复用 `naviduck-transfer-core::pipeline::row_writer` 的方言 `INSERT` 构建与 `exec_with_guard`，每批（默认 1000 行）检查 `CancelFlag`，停止后回滚当前未提交批事务；`outcome_unknown == true` 立即报错中止，绝不重放。

---

## 4. 新增 Token（已同步登记 [02-design-tokens.md](02-design-tokens.md)）

详见 [90-backup-automation.md](90-backup-automation.md) §7.1（`DATAGEN_MIN_WIDTH/HEIGHT`、`DATAGEN_OPTION_WIDTH/HEIGHT`、`DATAGEN_ORDER_WIDTH/HEIGHT`、`DATAGEN_OBJECT_TREE_WIDTH`），主窗体 `816×690`、横幅 `72`、底栏 `64`、SQL 预览 `600×400` 均直接复用 M8 已登记 token，不重复定义。

---

## 5. 测试策略与验收清单

### 5.1 测试分层

| 层级 | 覆盖重点 |
| --- | --- |
| 纯逻辑单测（`naviduck-automation-core`） | 42 种生成器在固定种子下的确定性、字符长度夹紧 `VARCHAR(N)`、正则生成器边界与非法语法拒绝、Luhn 测试卡号校验、UUID 格式、JSON 合法性、拓扑排序含环检测与断环、自增/主键/计算列默认勾选规则、`NULL` 百分比在 `NOT NULL` 列强制为 0%、唯一列去重与域不足提前报错 |
| 实库往返（SQLite 离线 + 三库 `NAVIDUCK_LIVE=1`） | 含自增主键 + 外键父子表 + `DECIMAL` + `DATE/DATETIME` + `ENUM`（MySQL）+ `BLOB` + 中文表生成数据并实际插入，验证行数精确、外键无违例、`empty_tables` 清空后重插、遇错继续与事务回滚、PG 保存点隔离；`outcome_unknown` 注入测试替身中止不重放 |
| Headless UI 测试（`naviduck-automation` + `naviduck-grid`） | 主菜单 `Tools > Data Generation…`、表查看器「生成数据」工具栏按钮（表启用、视图禁用）、向导步骤校验、`Options`（`590×600`）与 `Table Generation Order`（`480×270`）、`SQL Preview`（`600×400`）、预览 `Regenerate`、Profile 保存/加载、生成完成后 `DatabaseChanged` 通知 |
| 性能与截图 | 10 万行本地生成与批量插入基准（`NAVIDUCK_M9_SPIKE=1`，验证流式分批内存有界且 UI 帧不卡顿）；`crates/naviduck/tests/snapshot.rs` 新增数据生成向导三步、选项弹窗、生成顺序弹窗、SQL 预览弹窗浅深色截图并目测 |

### 5.2 验收清单（批次 C 完成后勾选）

- [x] 三步向导主窗（`816×690`，最小 `655×532`）、选项弹窗（`590×600`）、表生成顺序弹窗（`480×270`）、SQL 预览弹窗（`600×400`）全部落地并通过浅深色截图目测。
- [x] 支持 43 类列生成器、列自动匹配、外键采样、唯一性校验与长度夹紧；可空列才允许设置 `NULL` 百分比；自增/计算/标识列默认不勾选。
- [x] 预览 `Tables:` 切换与 `Regenerate` 实时刷新（不写库）；执行阶段统计（`Objects`/`Processed Records`/`Transferred Records`/`Errors`/`Time`）、进度条、停止取消、遇错继续与清空表二次确认完整。
- [x] 配置文件（`ProfileSubdir::DataGeneration`）保存/加载往返一致；`F-DATA-015` 表查看器工具栏入口与 `Tools > Data Generation…`（顺序对齐 AX）全部可用。
- [x] SQLite 实库、10 万行基准与全工作区静态检查全部通过；三库 `NAVIDUCK_LIVE=1`（MySQL/MariaDB/PG 父子表外键往返）用例已写入 `naviduck-automation-core/tests/live.rs` 并接入 `integration.yml`（本机无 Docker 守护进程，留待 CI 执行，见 [验收记录](../pr/acceptance-m9-batch-c.md)）。
