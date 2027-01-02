# M9 规格：备份还原、提取 SQL、自动运行与环境设置

> **编号说明**：遵循 `<里程碑号>0-<名称>.md` 惯例（`60`、`70`、`80`），本文档编号 `90`；M9 的三步「数据生成」向导（`F-TOOL-006`、`F-DATA-015`）规格见姊妹篇 [91-data-generation.md](91-data-generation.md)。

覆盖功能：`F-AUTO-001`（内置备份）、`F-AUTO-002`（还原）、`F-AUTO-003`（备份配置文件）、`F-QRY-017`（提取 SQL）、`F-AUTO-004`（自动运行：批处理作业）、`F-AUTO-005`（自动运行：计划）、`F-PREF-009`（环境偏好设置，含 `30-query-editor.md` 预留的自定义外部编辑器路径）。

行为参考（仅本地核对，不复制原文）：`backup.html`、`backup_restore.html`、`build_in_backup_restore.html`、`restore.html`、`extract_sql.html`、`automation.html`、`automation_task.html`、`automation_schedule.html`、`preferences_env.html`。

尺寸与文案参考（本地 `reference/nib/*.json`、`cargo xtask nib-tree`、`reference/ax/*-menubar.json`、`reference/ax/*-已编辑.json`）：`BackupWindowController`、`BackupGeneralModule`、`BackupAdvancedModule`、`RestoreWindowController`、`RestoreGeneralModule`、`RestoreAdvancedModule`、`MessageLogModule`、`AutomationDesignGeneralModule`、`AutomationParamWindowController`、`ScheduleSetupWindowController`、`PreferencesEnvModule`。

已核对的关键 nib / AX 事实：

1. `BackupWindowController`：`NSWindowRect = {754, 561}`，`NSFrameAutosaveName = NavicatBackupAutosave`，标题 `Backup` → `备份`；底部操作栏 `{0,0},{754,64}` 含左侧 `NSSegmentedControl {20,20},{113,24}`（`Save Profile ▾`：`Save` / `Save As…`），右侧 `Close`（`{59,24}`）、`Backup`（`{70,24}`）、运行中 `Stop`（`{53,24}`）；上方内容区 `{0,64},{754,497}` 切换四页：`General`（`BackupGeneralModule`：`Connection Name:`、`Host:`、`Database:`、`Schema:`、`Comment:` 多行文本框）、`Object Selection`（数据库对象勾选树）、`Advanced`（`BackupAdvancedModule`：`Lock all tables`、`Use single transaction (InnoDB only)`、`Use specified file name` + 文件名框）、`Message Log`（`MessageLogModule` + 进度条）。
2. `RestoreWindowController`：`NSWindowRect = {754, 561}`，标题 `Restore Backup` → `还原备份`；底部操作栏 `Close`（`{69,24}`）、`Restore`（`{71,24}`）；内容区 `{0,64},{754,497}`：`General`（`RestoreGeneralModule`：只读显示 `Connection Name:`、`Database:`、`Backup Version:`、`Start Time:`、`End Time:`、`Database:`、`Database Type:`、`Comment:` 及底部权限提示 `Note: For restoring the backup, you must have Create, Drop and Insert privileges.`）、`Object Selection`（从备份清单按对象勾选部分还原）、`Advanced`（`RestoreAdvancedModule` 共 17 项还原选项复选框）、`Message Log`。
3. `AutomationDesignGeneralModule`（`826×798`）：顶部已选任务表 `826×224`（列：`Selected Job`、`Type`、`Attach to Email`、`Connection Type`、`Connection`、`Database`、`Schema`，空态提示 `Drag your available jobs to here`），下方三栏分割 `826×574`：左侧分类树 `175pt` 宽、中间参数/摘要栏 `264pt` 宽、右侧 `Available Job` 表 `385pt` 宽。批处理作业在对象窗格作为编辑器选项卡打开（或由主工具栏「自动运行」`tb-automation` / 对象选项卡管理）。
4. `AutomationParamWindowController`：`NSWindowRect = {662, 455}`，底部 `Cancel`/`OK`（`{76,24}`），承载批处理作业通知邮件与运行参数设置。
5. `ScheduleSetupWindowController`：`NSWindowRect = {297, 244}`，`NSMinSize = {213, 139}`，标题 `Schedule` → `计划`；引导语 `Run the Batch Job whenever the clock matches this pattern:`，五个定时字段：`Hour*:`（`0-23`）、`Minute*:`（`0-59`）、`Day of the Week:`（`0-6`）、`Day:`（`1-31`）、`Month:`（`1-12`），左下 `?` 帮助按钮与右侧 `Cancel`/`OK`。
6. `PreferencesEnvModule`（`729×624` 内容视图）：分为「可执行文件」（`Executables`）与「OCI 环境」（`OCI Environment`）两组，包含 `External Editor:` 等路径设置；在偏好设置窗口（`640×480`）作为「环境」（`Environment`）页滚动展示。
7. AX 主窗口工具栏顺序：`…` → `查询` → `备份`（`tb-backup`，`objects.backups`）→ `自动运行`（`tb-automation`，`objects.automation`）→ `模型` → `BI`；AX「文件 > 新建」菜单包含 `查询…`、`备份…`、`批处理作业…`、`模型工作区…`、`BI 工作区…`。

---

## 1. 范围、边界与非目标

### 1.1 M9 纳入范围

| 功能编号 | 功能 | 核心交付 | 归属批次 |
| --- | --- | --- | --- |
| — | 非 GPUI 核心抽离与无头连接运行时 | 从 `naviduck-transfer` 抽离纯逻辑至 `naviduck-transfer-core`，从 `naviduck-session` 抽离无 GPUI 驱动注册与会话构建至 `naviduck-drivers`（或共享层），为批处理与 `launchd` 无界面执行铺平依赖方向 | 批次 A |
| `F-PREF-009` | 偏好设置：环境 | 偏好设置「环境」页（`External Editor` 与外部 CLI 工具路径持久化）；`External Editor` 立即接入查询/转储/提取 SQL 的「使用外部编辑器打开」 | 批次 A |
| `F-AUTO-001` | 内置备份 | 独立备份窗口（`754×561`），流式生成版本化自包含 `.ndbak` 备份文件（gzip 压缩、可选 Argon2id + XChaCha20-Poly1305 口令加密、多段对象清单），写入连接范围 `.backups/` 并显示于导航树/对象选项卡「备份」分类 | 批次 B |
| `F-AUTO-002` | 还原 | 独立还原窗口（`754×561`），读取 `.ndbak` 元数据与对象清单、支持解密口令弹窗、按对象子集勾选、17 项还原选项、实时日志与事务/遇错继续控制 | 批次 B |
| `F-AUTO-003` | 备份配置文件 | 备份配置保存/加载/另存为（`profiles/<conn_id>/.transfer/backup/<name>.json`）与历史备份打开还原 | 批次 B |
| `F-QRY-017` | 提取 SQL | 从 `.ndbak` 备份文件离线提取（无需连接数据库）完整或指定对象子集的 `.sql` 脚本（原子写），支持在查询编辑器/外部编辑器/Finder 打开 | 批次 B |
| `F-TOOL-006` | 数据生成 | 三步向导（`816×690`）、约 40 种列数据生成器、外键拓扑序与联表采样、实时预览、选项与 SQL 预览（详见 [91-data-generation.md](91-data-generation.md)） | 批次 C |
| `F-DATA-015` | 生成数据入口 | 表查看器工具栏「生成数据」按钮，打开数据生成向导并预选当前表 | 批次 C |
| `F-AUTO-004` | 自动运行：批处理作业 | 批处理作业设计器（`AutomationDesignGeneralModule`）、作业列表对象管理、9 类任务编排（查询、备份、导入/导出向导、数据传输/同步/结构同步、数据字典、数据生成）、SMTP 邮件通知（`lettre` + `rustls`，支持附件）与运行日志 | 批次 D |
| `F-AUTO-005` | 自动运行：计划 | 计划表达式弹窗（`297×244`）、macOS `launchd` 用户代理 plist 管理与 `naviduck --run-job <id>` 无头 CLI 模式（不启动 AppKit/GPUI 窗口即可后台执行） | 批次 D |

### 1.2 明确非目标（不得提前混入 M9）

- **Navicat 专有 `.psc` / `.nb3` 二进制格式解析**：Navicat 的历史闭源二进制备份格式未公开文档，M9 定义开放、版本化、带校验的 naviduck 自有 `.ndbak` v1 格式（参见 **偏差 D1**）。
- **NoSQL 备份/还原与 SQL Server 原生设备备份**：Redis（`BackupNoSQLWindowController`）、MongoDB（`MongoDumpWindowController`/`MongoRestoreWindowController`）以及 MSSQL 服务端 `.bak` 设备备份（`BackupWindowController_mssql`）留待 M14 各自专项实现，不混入 M9 关系型内置备份。
- **M10 BI / M11 AI / M12 同步 / M13 HTTP 隧道**：不提前接入 BI 数据源/图表、AI 问答、目录同步或 HTTP 隧道。
- **Linux `systemd --user` / Windows Task Scheduler 自动注册**：遵循 [00-overview.md](00-overview.md) §3.6「macOS 首发」，M9 调度后端实现 macOS `launchd` 用户代理；非 macOS 平台保留批处理作业编辑、立即运行、计划配置保存与 `--run-job` CLI 执行能力，点击「设置计划」时明确提示系统定时代理尚未接入该平台（留作后续跨平台增强）。

### 1.3 数据库支持矩阵（能力驱动，禁止比较 `Dialect::id()`）

| 数据库 | `Family` | 内置备份（`001`）/还原（`002`） | 提取 SQL（`QRY-017`） | 数据生成（`TOOL-006`） | 批处理作业任务 | 明确边界与能力门控 |
| --- | --- | --- | --- | --- | --- | --- |
| **MySQL 8 / MariaDB 11** | `Relational` | 支持 | 支持 | 支持 | 全部 9 类任务 | 支持 `LOCK TABLES` / `Use single transaction (InnoDB only)`（`supports_lock_tables` 与 `supports_single_tx_snapshot` 能力标志控制）；`transactional_ddl = false` |
| **PostgreSQL 16** | `Relational` | 支持 | 支持 | 支持 | 全部 9 类任务 | 按 `Scope`（库 + 模式）备份与还原；支持表/视图/函数/序列/触发器等；`LOCK TABLES` 与 InnoDB 单事务复选框按能力禁用；生成数据时 `GENERATED ALWAYS` 列默认禁用写值 |
| **SQLite** | `Relational` | 支持 | 支持 | 支持 | 全部 9 类任务 | 跳过 `sqlite_*` 系统表与隐式 `rowid`；备份基于无损 DDL + `read_export_batch` + 拓扑序；还原在 `BEGIN IMMEDIATE` 事务内重建/恢复 |
| **达梦 DM8** | `Relational` | 受限/支持（按能力） | 支持 | 支持（按方言插入） | 按任务能力 | 依赖 `Dialect` 既有 `object_ddl` / `read_export_batch` / `insert_batch_sql`；缺失 DDL 能力的对象记录跳过原因；本地可选实库验证（`NAVIDUCK_DM_LIVE`） |
| **SQL Server** | `Relational` | 受限/支持（按能力） | 支持 | 支持（按方言插入） | 按任务能力 | 复用 `Lex::MSSQL` 与 `GO` 批切分；`identity_values_override_sql` 处理自增主键还原/生成；不实现 MSSQL 服务端 `.bak` 设备 |
| **Oracle** | `Relational` | 受限/支持（表/可见 DDL） | 支持 | 受限/支持 | 禁用结构同步子任务 | 复用 `read_export_batch` 与 `Dialect` 能力；超出 `max_blob_literal_bytes` 的 LOB 写入明确报错不截断；`cancel_handle = None` 时停止仅在语句边界生效 |
| **Redis / MongoDB** | `KeyValue` / `Document` | **禁用/拒绝** | **禁用/拒绝** | **禁用/拒绝** | 不列出连接 | 连接选择器仅列出 `Family::Relational`；若旧配置或批处理引用非关系型连接则显式报错拒绝 |

---

## 2. 架构、依赖方向与无头执行底座

### 2.1 crate 划分与依赖约束

为严格遵守 [00-overview.md](00-overview.md) §4.1「feature crate 之间不互相依赖」与「非 UI crate 不链接 GPUI（`scripts/check-deps.sh`）」两项工程硬约束，M9 批次 A 先理顺共享纯逻辑层：

```text
非 GPUI 纯核心层（必须通过 scripts/check-deps.sh）：
  naviduck-model            纯数据模型（新增 ObjectKind::Backup、.ndbak 元数据/配置、AutomationJob/Schedule 模型、EnvironmentSettings 字段）
  naviduck-drivers          [新增] 无 GPUI 驱动注册与会话工厂（注册 9 个内置驱动、ConnectParams 构建、SharedSession = Arc<Mutex<Option<Box<dyn Session>>>>）
  naviduck-transfer-core    [新增] 从 naviduck-transfer 抽离的纯执行引擎（encoding/io/codec纯逻辑/profile/runner/dump/export/import/transfer/data_sync/structure_sync/dictionary）
  naviduck-automation-core  [新增] 无 GPUI 备份/还原/提取SQL（.ndbak）、数据生成引擎、批处理作业调度/运行器、SMTP（lettre+rustls）、macOS launchd plist 后端

GPUI 应用状态与界面层：
  naviduck-session          保留 GPUI Sessions 实体、ScopeCache 与 OutlineCache；DriverRegistry 委托给 naviduck-drivers
  naviduck-transfer         保留 GPUI 向导窗口、FormatRegistry TransferFormat 包装与 i18n；核心流水线 re-export naviduck-transfer-core
  naviduck-automation       [新增] GPUI feature crate：Backup/Restore/ExtractSQL 窗口、BatchJobEditor 面板与作业管理、ScheduleSetup 对话框、DataGeneration 三步向导
  naviduck                  外壳：CLI --run-job 无头入口、Preferences > Environment、菜单/主工具栏/导航器对接
```

关键边界验证：
1. `scripts/check-deps.sh` 白名单加入 `naviduck-drivers`、`naviduck-transfer-core`、`naviduck-automation-core`，CI 强制校验三者 normal 依赖不出现 `gpui-kit`。
2. `naviduck-automation`（feature crate）只依赖 `naviduck-ui`、`naviduck-app-state`、`naviduck-model`、`naviduck-db`、`naviduck-sql`、`naviduck-schema`、`naviduck-session`、`naviduck-util`、`naviduck-transfer-core`、`naviduck-automation-core`，**不依赖 `naviduck-transfer` 或任何其他 feature crate**。
3. `naviduck-headless` 可直接依赖 `naviduck-automation-core` 与 `naviduck-transfer-core` 验证无 GPUI 编译与 SQLite 端到端运行。

### 2.2 独立无头运行模式（`naviduck --run-job`）

为了满足 `F-AUTO-005`「naviduck 未运行时也能执行」，`crates/naviduck/src/main.rs` 在调用 `naviduck::run()`（初始化 GPUI / AppKit `NSApplication`）之前解析命令行参数：

- `naviduck --run-job <job_id>`：
  1. 解析可选参数 `--config-dir <path>`（或继承 `NAVIDUCK_HOME`，方便测试隔离）与 `--trigger scheduled|manual`。
  2. 执行 `naviduck_model::migration::migrate_config_dir`（若配置目录含未迁移旧文件且需保持幂等），初始化文件日志到 `paths::log_dir()/automation/<job_id>.log`。
  3. 读取 `connections.json` 与 `<config_dir>/automation/<job_id>.json`。
  4. **凭据解锁策略（绝不挂起等待弹窗）**：
     - 当 `connections.json` 为 `machine` 模式时，读取本机密钥（macOS 登录钥匙串 / Linux `machine-key` / Windows 凭据管理器）并解密所有任务用到的连接与 SMTP 凭据；
     - 若任务引用了 `save_password = false` 的连接，或 `connections.json` 启用了 **主密码（`master` 模式）**，无头进程无法弹窗询问用户密码，**立即失败记录明确错误原因**（`cannot unlock credentials non-interactively: master password or unsaved connection password`）、更新 `last_run` 为失败状态、发送失败通知邮件（若 SMTP 凭据本身不依赖主密码或仅记录错误）并以非零状态码退出。
  5. 通过 `naviduck_automation_core::run_batch_job` 在 `naviduck_db::runtime` 上按序执行全部任务，写入运行历史 `<config_dir>/automation/runs/<job_id>-<ts>.json`，更新作业 `last_run`，执行完成返回退出码 `0`（任一任务失败且未标为仅告警时返回 `1`）。
- 因为在进入 `gpui_kit::application()` 之前即完成分支并退出，macOS 后台定时触发时**不会在程序坞（Dock）弹出图标，也不会激活主窗口**；同时复用同一个打包后的 `Naviduck.app/Contents/MacOS/naviduck` 可执行文件，无需维护第二套 macOS/Windows/Linux 安装包二进制与签名流程，并共享主应用的钥匙串访问签名身份。

---

## 3. 内置备份、还原与提取 SQL（`F-AUTO-001`..`003`、`F-QRY-017`）

### 3.1 对象分类与文件存放路径

- **模型枚举**：在 `naviduck_model::object::ObjectKind` 新增 `Backup`（`key = "backup"`）。
- **备份文件存放**：作用域 `<scope>` 下的 `.ndbak` 备份文件保存在：
  `profiles/<conn_id>/<database>[/<schema>]/.backups/<encoded_name>.ndbak`
  - 以 `.` 开头的 `.backups` 目录不与用户表/数据库同名目录冲突（数据库/模式名开头的 `.` 已由 `encode_segment` 编为 `%2E`）。
  - `naviduck_model::queries::list` 只读取直属 `.sql` 文件，不受 `.backups/` 子目录影响。
- **备份配置文件存放**：沿用 M6/M8 `ProfileSubdir` 约定，新增 `ProfileSubdir::Backup`（目录 `profiles/<conn_id>/.transfer/backup/<name>.json`）与 `TransferProfile::Backup { version: 1, data: BackupProfileData }`。
- **用户指定外部路径**：在「高级」页勾选「使用指定文件名」时，除写入 `.backups/` 登记或指定输出路径外，若用户输入自定义文件名（不含目录分隔符则落在 `.backups/`，若为绝对路径/显式路径则在 `.backups/` 写入轻量指针或直接支持绝对路径，具体规则：如果只填文件名如 `daily_prod`，文件保存到 `.backups/daily_prod.ndbak`；若包含路径分隔符或用户浏览选定了外部目录，则同时支持从该路径备份/还原，且 `.backups/` 中默认按时间戳命名 `YYYYMMDDHHMMSS.ndbak` 以便在导航器「备份」分类列出）。
- **导航树与对象选项卡**：
  - `Relational::object_kinds()` / `TreeBuilder` 将 `ObjectKind::Backup` 与 `ObjectKind::Query` 同列为本地文件型分类（不依赖服务器目录查询），位于「查询」之后、「模型」之前（对齐 `20-objects.md` §2）。
  - 对象选项卡「详细信息」视图列：`名称`、`修改日期`、`大小`、`数据库类型`、`备注`（从 `.ndbak` 头部轻量读取，加密备份未输密码时仍可读取明文元数据头中的版本、起止时间、库名、加密标记和备注，不暴露对象名与数据）。
  - 主工具栏「备份」按钮（`tb-backup`，`objects.backups`）点击后在对象选项卡切换到「备份」分类并启用。
  - 右键菜单：
    - 「备份」分类节点：`新建备份…`、`从文件还原备份…`、`从备份提取 SQL…`、`刷新`；
    - 单个备份对象节点：`还原备份…`（双击同此）、`提取 SQL…`、`新建备份…`、`重命名`、`删除`（需确认，删除磁盘 `.ndbak` 文件）、`在 Finder 中显示`。

### 3.2 `.ndbak` v1 文件格式规范

`.ndbak` 为自描述、流式、版本化二进制归档格式，支持部分对象还原与离线 SQL 提取而无需重解析完整数据段：

```text
+---------------------------------------------------------------+
| Magic: b"NDBAK\x01\x00\x00" (8 bytes, version=1)             |
+---------------------------------------------------------------+
| Header Length: u32 LE                                         |
| Header JSON (UTF-8, unencrypted metadata):                    |
|   {                                                           |
|     "version": 1,                                             |
|     "backup_id": "uuid",                                      |
|     "connection_id": "...",                                   |
|     "connection_name": "...",                                 |
|     "driver": "mysql|postgres|sqlite|...",                    |
|     "database": "...",                                        |
|     "schema": null | "...",                                   |
|     "server_version": "...",                                  |
|     "started_at": "RFC3339",                                  |
|     "finished_at": "RFC3339",                                 |
|     "comment": "...",                                         |
|     "compression": "gzip" | "none",                           |
|     "encrypted": false | {                                    |
|       "kdf": "argon2id",                                      |
|       "salt_b64": "...",                                      |
|       "m_cost": 65536, "t_cost": 3, "p_cost": 1,              |
|       "cipher": "xchacha20poly1305"                           |
|     },                                                        |
|     "stats": { "objects": N, "rows": M, "raw_bytes": B }      |
|   }                                                           |
+---------------------------------------------------------------+
| Payload Envelope (compressed, and encrypted if encrypted!=false):
|   If encrypted:                                               |
|     Chunked AEAD stream (24-byte nonce prefix + 64 KiB        |
|     chunks with per-chunk counter AAD + final tag flag so     |
|     truncated/tampered archives are always rejected)          |
|   Payload stream (gzip or raw):                               |
|     1. Manifest JSON frame (length-prefixed):                 |
|        ordered list of BackupObjectEntry:                     |
|          { kind, name, row_count, has_ddl, has_data,          |
|            statements_count }                                 |
|     2. Per-object SQL Section frames (length-prefixed):       |
|        { kind, name, phase: "ddl"|"data"|"after_data",        |
|          sql_statements: Vec<String> }                        |
+---------------------------------------------------------------+
| Footer Checksum: SHA-256 (32 bytes) over Header + Payload     |
+---------------------------------------------------------------+
```

设计要点：
1. **流式写出与原子替换**：先写入同目录临时文件 `NamedTempFile::new_in`，计算增量 SHA-256 后 `sync_all` 并原子替换目标 `.ndbak`；取消或中途出错时**绝不覆盖已有同名文件，不留半截 `.ndbak`**。
2. **复用 M6 `dump` 无损 DDL 与数据生成**：DDL（`dump_table_ddl` 含 `after_data` 外键延迟约束、视图、函数、过程、事件、序列、触发器）与行数据（`read_export_batch` 无损 `ExportValue` → 方言字面量/十六进制 BLOB/精确小数）直接复用 `naviduck-transfer-core::dump` 核心引擎，确保中文、二进制 BLOB、循环外键与多方言一致性。
3. **分段索引帧**：每个对象的 `ddl` / `data` / `after_data` 语句分段封装，因此「还原」选部分表或「提取 SQL」选部分对象时，只需流式过滤匹配的 `(kind, name)` 帧即可，**无需重度 SQL 解析器还原语义边界**。
4. **未压缩/加密默认策略**：默认开启 `gzip` 压缩（`compression = "gzip"`）；加密为可选复选框 + 口令确认框，密码不写入 `.ndbak` 也不写入配置文件明文（若定时批处理作业需使用加密备份，使用「备份配置文件」只保存是否加密的标志及可选经本机密钥加密的口令引用）。

### 3.3 备份窗口（`BackupWindowController`，`F-AUTO-001`、`F-AUTO-003`）

- **窗口**：独立顶层窗口 `754 × 561` pt（最小 `600 × 460` pt），标题「备份」/ `Backup`（可附连接/库名）。
- **四页切换（顶部或主区 Tab 栏，与 `BackupWindowController` 四模块对应）**：
  1. **常规（`General`）**：只读显示 `连接名称:`、`主机:`、`数据库:`、`模式:`（仅 `has_schemas = true` 显示）；可编辑 `注释:`（`Comment`）多行文本框。
  2. **对象选择（`Object Selection`）**：按对象类型分组树列出当前作用域全部非系统对象（表、视图、函数、过程、事件、序列、触发器随表或独立列出）；默认**全选**（或加载配置文件中的已选集合）；底部提供 `全选` / `取消全选` 与搜索过滤框。
  3. **高级（`Advanced`）**：
     - `锁定所有表`（`lock_all_tables`，默认 `false`；仅当方言 `supports_lock_tables` 为 true 时启用，与下面单事务互斥）。
     - `使用单一事务（仅适用于 InnoDB）`（`single_transaction`，默认 `false`；仅当方言 `supports_single_tx_snapshot` 为 true 时启用，与锁表互斥）。
     - `使用指定的文件名`（`use_specified_file_name`，默认 `false`；勾选后可输入文件名或浏览选择保存位置，下方提示实际完整路径）。
     - `压缩备份文件`（`compress`，默认 `true`）—— naviduck 扩展实用项，控制 gzip 压缩。
     - `加密备份文件`（`encrypt`，默认 `false`；勾选后显示口令与确认口令输入框，长度不可为空，两次不一致禁止开始）。
  4. **消息日志（`Message Log`）**：复用 `MessageLogModule` 布局（`对象`、`已处理记录`、`已传输记录`、`错误`、`时间`、`分隔线`、日志视图、进度条）。
- **底栏（`64pt`）**：
  - 左侧：`Save Profile ▾`（下拉含 `保存`、`另存为…`，存入 `ProfileSubdir::Backup`）及 `加载配置文件…`。
  - 右侧：`关闭`、`停止`（仅运行中启用，触发 `CancelFlag` 与 `CancelHandle`）、`备份`（主按钮，点击自动切换到「消息日志」页并开始）。
- **完成后联动**：备份成功写入 `.ndbak` 后，派发事件刷新对应作用域的 `Catalog` 与对象列表，新备份立即出现在导航树与对象选项卡「备份」分类中。

### 3.4 还原窗口（`RestoreWindowController`，`F-AUTO-002`）

- **窗口**：独立顶层窗口 `754 × 561` pt（最小 `600 × 460` pt），标题「还原备份」/ `Restore Backup`。
- **四页结构**：
  1. **常规（`General`）**：
     - 顶部目标信息：`连接名称:`、`数据库:`（及模式，若适用；从文件打开还原时允许选择目标连接/库/模式，从某作用域右键打开时预填当前目标）。
     - 备份信息只读表单：`备份文件:`（路径 + `浏览…`）、`备份版本:`、`开始时间:`、`结束时间:`、`数据库:`、`数据库类型:`、`注释:`；若为加密备份且尚未解锁，显示「解密备份」提示条与「输入密码…」按钮（选定文件时若 `encrypted != false` 立即弹出密码框）。
     - 底部权限提示：`注意：要还原备份，你必须拥有 Create、Drop 和 Insert 权限。`
  2. **对象选择（`Object Selection`）**：读取 `.ndbak` Manifest 显示备份内对象勾选树（默认全选，支持勾选子集进行部分还原）；跨不同数据库类型还原时弹出警告（允许或禁用取决于方言是否一致：同 `structure_sync_key` 默认允许，异构禁用或显式警示）。
  3. **高级（`Advanced`）**—— 完整对齐 `RestoreAdvancedModule` 17 项选项与安全默认值：
     - `遇到错误时继续`（`continue_on_error`，默认 `false`）
     - `创建表`（`create_tables`，默认 `true`）
       - `覆盖现有的表`（`overwrite_tables`，默认 `true`；`create_tables = false` 时禁用；为 true 时在建表前执行 `DROP TABLE IF EXISTS`）
       - `创建主键和索引`（`create_indexes`，默认 `true`）
       - `覆盖现有的索引`（`overwrite_indexes`，默认 `false`）
       - `创建触发器`（`create_triggers`，默认 `true`）
       - `覆盖现有的触发器`（`overwrite_triggers`，默认 `false`）
     - `创建记录`（`create_records`，默认 `true`）
       - `写入时锁定表`（`lock_tables_for_write`，默认 `false`；按 `supports_lock_tables` 能力门控）
       - `使用事务`（`use_transaction`，默认 `true`；与锁表互斥）
       - `清空表`（`empty_table`，默认 `false`；不删表结构时先 `TRUNCATE` / `DELETE`）
       - `使用扩展插入语句`（`extended_insert`，默认 `true`）
     - `覆盖现有的视图`（`overwrite_views`，默认 `true`）
     - `覆盖现有的函数`（`overwrite_functions`，默认 `true`）
     - `覆盖现有的事件`（`overwrite_events`，默认 `true`；按 `lists_kind(Event)` 门控）
     - `覆盖现有的序列`（`overwrite_sequences`，默认 `true`；按 `lists_kind(Sequence)` 门控）
     - `覆盖现有的类型`（`overwrite_types`，默认 `true`；按 `lists_kind(Type)` 门控）
  4. **消息日志（`Message Log`）**：统计 + 进度条 + 日志流。
- **危险操作确认与事务安全**：
  - 点击「还原」前，若开启 `overwrite_tables` 或 `empty_table`，弹出明确二次确认框，说明将覆盖/清空目标对象。
  - 执行期断连且 `outcome_unknown == true` 时立即中止并报错，绝不自动重放；还原完成后刷新目标连接目录与打开的表查看器缓存。

### 3.5 提取 SQL（`F-QRY-017`）

- **入口**：导航树/对象选项卡选中备份右键 `提取 SQL…`，或「备份」分类右键 `从备份文件提取 SQL…`。
- **对话框**（紧凑型弹窗 `560 × 440` pt）：
  - 源备份文件（只读路径或浏览；若已加密先要求密码解密）。
  - 可选对象子集勾选列表（默认全选备份中的全部对象）。
  - 目标 `.sql` 文件路径（默认 `<backup_stem>.sql`）与编码选择（默认 UTF-8，无 BOM）。
  - 进度与结果栏（完成后提供「在查询编辑器中打开」、「使用外部编辑器打开」、「在 Finder 中显示」）。
- **纯离线执行**：完全在 `naviduck-automation-core` 本地执行，不连接数据库服务器，使用 `AtomicFileWriter` 原子写入 `.sql`。

---

## 4. 自动运行：批处理作业与计划（`F-AUTO-004`、`F-AUTO-005`）

### 4.1 批处理作业数据模型与存储

- 存储路径：`<config_dir>/automation/<encoded_job_id>.json`（每个作业一个独立文件，版本化 `"version": 1`，与 `MigrationReport` 同级受版本化管理；`naviduck-model::migration` 同步纳入 `AutomationJob` 目录扫描支持，缺版本号旧文件兼容补写 `"version": 1`）。
- 数据结构（位于 `naviduck-model::automation`）：
  - `id: String`（UUID 或稳定 ID）、`name: String`、`version: u32`（`1`）
  - `tasks: Vec<BatchTask>`：
    - `task_id: String`、`attach_to_email: bool`、`enabled: bool`
    - `kind: BatchTaskKind`（9 类）：
      1. `Query { object: ObjectRef }`（已保存 `.sql` 查询）
      2. `Backup { connection_id: String, profile_name: String }`
      3. `Import { connection_id: String, profile_name: String }`
      4. `Export { connection_id: String, profile_name: String }`
      5. `DataTransfer { connection_id: String, profile_name: String }`
      6. `DataSync { connection_id: String, profile_name: String }`
      7. `StructureSync { connection_id: String, profile_name: String }`
      8. `DataDictionary { connection_id: String, profile_name: String }`
      9. `DataGeneration { connection_id: String, profile_name: String }`
  - `continue_on_error: bool`（单个任务失败后是否继续执行后续任务，默认 `false`）
  - `email: EmailNotificationConfig`（`enabled: bool`、`only_on_error: bool`、`smtp_host`、`smtp_port: u16`、`security: SmtpSecurity` (`StartTls`/`Tls`/`None`)、`username`、`password: Option<Secret>` 使用 `naviduck-model::crypto` 加密存储、或允许沿用连接加密方案、`from: String`、`to: Vec<String>`、`subject: String`、`body_prefix: String`、`include_log: bool`）
  - `schedule: Option<ScheduleSpec>`：
    - `enabled: bool`
    - `hour: String`（`*` 或 `0-23` 表达式）、`minute: String`（`*` 或 `0-59` 表达式）、`weekday: String`（`*` 或 `0-6`，`0` 为周日）、`day: String`（`*` 或 `1-31`）、`month: String`（`*` 或 `1-12`）
    - `plist_label: Option<String>`（macOS `com.ekovovo.naviduck.job.<id>`）
  - `last_run: Option<JobRunSummary>`（最近执行时间、触发方式、状态、耗时、错误摘要、日志文件路径）。

### 4.2 批处理作业工作区与设计器（`F-AUTO-004`）

- **入口**：
  - 主工具栏「自动运行」（`tb-automation` / `objects.automation`）：在对象选项卡切换到「自动运行」视图，或打开批处理作业列表管理面板（新建、编辑、立即运行、设置计划、删除、查看上次运行日志）。
  - 主菜单「文件 > 新建 > 批处理作业…」（`NewBatchJob`）、命令面板 `automation.new_batch_job` / `automation.open_list`。
- **批处理作业设计器面板（`AutomationDesignGeneralModule`，`826×798` 参考布局）**：
  - 顶部工具栏：`保存`（`⌘S`）、`另存为…`、`开始`（运行当前作业）、`停止`、`设置任务计划…`、`通知邮件 / 参数…`（打开 `AutomationParamWindowController` `662×455`）、`继续遇错` 开关、任务上移/下移/移除按钮。
  - 上区（高度 `224pt`）：已选任务表格（列：`已选作业`、`类型`、`附加到邮件` 复选框、`连接类型`、`连接`、`数据库`、`模式`）；空表显示居中提示 `将可用的作业拖放到这里`（同时支持双击右侧可用任务或点击「添加」按钮加入，避免纯拖放不可达）。
  - 下区三栏（最小可用高度自适应，默认比例对齐 `175 : 264 : 385`）：
    - 左栏（`175pt`）：任务源树（按连接展开或按类别分组：查询、备份配置文件、导入/导出/数据传输/数据同步/结构同步/数据字典/数据生成配置文件）。
    - 中栏（`264pt`）：所选可用任务或已选任务的只读摘要详情（目标库/源目标/配置文件路径/文件存在性检查；若配置文件或连接已缺失，以警示色标出）。
    - 右栏（`385pt`）：`可用作业` 列表（支持搜索过滤，支持拖拽至上区或双击添加）。
  - 运行态与输出：点击「开始」时在底部或抽屉展开执行日志流，实时显示当前第 `k/n` 个任务进度、总耗时和日志；支持在应用内实时取消（`CancelFlag`），以及可选发送测试邮件验证 SMTP 配置。
- **SMTP 通知邮件（`AutomationParamWindowController`，`662×455`）**：
  - 使用纯 Rust `lettre`（禁用 OpenSSL，启用 `tokio1-rustls-tls` 与 `ring` 以与工作区其余 TLS 保持统一 crypto provider，并在实施批次确认 `cargo deny` 全绿）。
  - 勾选 `attach_to_email` 的任务若产出输出文件（导出向导输出、数据字典 HTML、转储/提取 `.sql`、备份 `.ndbak`；单封邮件总附件大小设默认上限 25 MiB，超限时改为日志警告并附带前 N 项或跳过超大文件，不导致内存溢出），执行完成后打包附加发送；开启 `include_log` 时附带本次执行摘要日志文本。
  - **测试覆盖**：`SmtpTransport` 抽象为 trait，单元测试与离线集成测试使用内存 mock SMTP 或本地回环测试服务器验证 MIME 报文、附件与错误处理，不依赖外网 SMTP。

### 4.3 计划设置与 macOS `launchd` 调度（`F-AUTO-005`）

- **计划对话框（`ScheduleSetupWindowController`，`297 × 244` pt，最小 `213 × 139` pt）**：
  - 提示文本：`每当系统时钟符合以下模式时运行批处理作业：` / `Run the Batch Job whenever the clock matches this pattern:`
  - 5 个输入行（每行左标签、中文本框/组合框、右范围提示）：
    1. `小时*:`（`0-23`）—— 必填，默认 `*`
    2. `分钟*:`（`0-59`）—— 必填，默认 `0`
    3. `星期几:`（`0-6`）—— 下拉/输入，默认 `*`（0=周日 .. 6=周六，支持 `*`）
    4. `日期:`（`1-31`）—— 默认 `*`
    5. `月份:`（`1-12`）—— 默认 `*`
  - 表达式解析器（纯函数 `naviduck_automation_core::schedule`）：
    - 支持 `*`、单值 `5`、逗号列表 `1,15`、闭区间 `1-5`、步长 `*/15` 或 `8-18/2`。
    - 非法值或越界值实时标红并禁用「确定」；`小时` 和 `分钟` 不可为空。
  - 左下 `?` 按钮切换显示简明表达式说明（`*` 任意、`,` 列表、`-` 范围、`/` 间隔）。
  - 底部按钮：`移除计划`（仅当已存在计划时显示）、`取消`、`确定`。
- **macOS `launchd` 后端**：
  - 将 `ScheduleSpec` 展开为 `launchd` `StartCalendarInterval` 字典或字典数组（例如 `Minute = 0, Hour = 2`；当多个字段为小集合时做笛卡尔积展开，并设定上限如 1000 个 interval 防止 `*` 被误写成超长 plist，超出上限提示用户用更简洁表达或步长展开规则）。
  - **注意 `launchd` 语义对齐**：在 cron / `launchd` 中当同时指定 `Day` 与 `Weekday` 时，macOS `launchd` 对同一字典内的 `Day` 与 `Weekday` 取「同时满足（AND）」，为对齐常规直观语义并在规格中明确记录：若两者均为 `*` 则省略；若仅指定其一则写入对应键；若同时指定两者（非 `*`），UI 明确标注「在指定日期且为指定星期几时触发（macOS launchd `StartCalendarInterval` 语义）」或生成组合条目并写明。
  - plist 写入 `~/Library/LaunchAgents/com.ekovovo.naviduck.job.<sanitized_id>.plist`（权限 `0644`，原子写），通过 `launchctl bootstrap gui/<uid> <plist>` 注册；修改计划前先 `bootout` 旧任务再写入并 `bootstrap`；删除作业或移除计划时 `bootout` 并删除 plist。
  - **可测试性**：所有文件操作与 `launchctl` 调用封装在 `LaunchdController` trait 背后（注入临时目录与 mock 命令执行器），单测验证 plist XML 生成（`plist` crate 或严格 XML 转义）、`StartCalendarInterval` 展开数量边界、重名/特殊 ID 清理与幂等安装/卸载；不在测试里污染宿主机 `~/Library/LaunchAgents`。
  - **未保存密码/主密码检查**：点击「确定」启用计划时，扫描作业内任务涉及的所有连接：若存在 `save_password == false` 或当前启用了主密码（`master` 模式），弹出显式提示告知「后台计划运行无法弹窗输入密码，请先保存密码或关闭主密码」，防止计划静默配置却次次失败。

---

## 5. 偏好设置：环境（`F-PREF-009`）

### 5.1 配置字段与持久化

在 `naviduck_app_state::settings::Settings` 中新增 `#[serde(default)] pub environment: EnvironmentSettings`（`settings.json` 保持 `"version": 1`，缺省字段向后兼容）：

| 字段 | 类型 | 默认值 | 用途与接入状态 |
| --- | --- | --- | --- |
| `external_editor` | `Option<String>` | `None` | **M9 立即接入**：当非空且路径有效时，查询「使用外部编辑器打开」、转储 SQL「使用外部编辑器打开」、提取 SQL「使用外部编辑器打开」优先用该应用/编辑器打开文件；为空时回退系统默认关联应用；路径无效/不存在时弹窗提示并回退询问 |
| `mysqldump_path` | `Option<String>` | `None` | 外部 `mysqldump` 路径配置与存在性检查（供用户配置外部 CLI 工具路径，内置备份仍用 naviduck 纯 Rust `.ndbak`） |
| `pg_dump_path` | `Option<String>` | `None` | 外部 `pg_dump` 路径配置与存在性检查 |
| `sqlite3_dylib_path` | `Option<String>` | `None` | 对齐 `PreferencesEnvModule` `SQLite3 Dynamic Library Path *:` 配置项（当前发行版仍使用 `bundled` rusqlite，界面加注只读说明留作扩展） |
| `sqlplus_path` | `Option<String>` | `None` | 外部 `sqlplus` 路径（预留/M14 Oracle CLI 联动） |
| `mongosh_path` / `mongodump_path` / `mongorestore_path` / `mongoimport_path` / `mongoexport_path` | `Option<String>` | `None` | 对齐 `PreferencesEnvModule` Mongo 工具路径配置（供 M14 MongoDB 工具使用） |
| `use_bundled_oci` / `oracle_home` / `tns_admin` | `bool` / `Option<String>` | `true` / `None` / `None` | 对齐 `PreferencesEnvModule` `OCI Environment` 分组持久化（Oracle 当前默认 Thin 驱动，界面注明） |

### 5.2 偏好设置界面（`crates/naviduck/src/preferences/`）

- 左侧导航栏新增 `环境` / `Environment` 分类（图标 `wrench` 或 `folder-cog`，确认加入 `assets.rs`）。
- 右侧采用分组滚动列表（适配 `640×480` 偏好设置窗体，`min_h_0` + 纵向滚动条）：
  - 分组一「可执行文件」（`Executables`）：`外部编辑器:`（`External Editor:`，含输入框 + `浏览…` + `清除` + 路径状态徽标）、`mysqldump 路径:`、`pg_dump 路径:`、`SQLite3 动态库路径:`、`SQL*Plus 路径:`、`Mongo 工具路径` 折叠/子项。
  - 分组二「OCI 环境」（`OCI Environment`）：`使用捆绑的 OCI 库`、`ORACLE_HOME`、`TNS_ADMIN`。
- `30-query-editor.md` §7 与 §8「使用外部编辑器打开」统一经 `naviduck_app_state::settings::Settings` 的 `environment.external_editor` 启动（macOS 上支持选择 `.app` 包 via `open -a <app> <file>` 或可执行文件）。

---

## 6. 分批交付计划（规格 PR 合入后执行）

| 批次 | 分支建议 | 交付内容 |
| --- | --- | --- |
| **批次 A** | `m9-batch-a-core-env` | 抽离 `naviduck-drivers`（无 GPUI）与 `naviduck-transfer-core`（无 GPUI）；`naviduck-transfer` 保持对外兼容与 UI；`naviduck-session` / `naviduck-headless` 对接；实现 `F-PREF-009` 偏好设置「环境」页与 `External Editor` 接通。全量静态检查 + `check-deps.sh` + M6/M8 零回归 |
| **批次 B** | `m9-batch-b-backup-restore` | 创建 `naviduck-automation-core`（`.ndbak` v1 读写/压缩/加密/清单/提取）与 `naviduck-automation`（Backup/Restore/Extract SQL 窗口）；`ObjectKind::Backup` 接入 `naviduck-model` / `naviduck-navigator` / `MainToolbar`（`tb-backup`）/ `File > New > Backup…`；SQLite + 三库 `NAVIDUCK_LIVE` 备份→部分还原→提取 SQL 往返测试 + headless UI + 浅深色截图 |
| **批次 C** | `m9-batch-c-data-generation` | 在 `naviduck-automation-core` 实现 ~40 种列生成器、FK 拓扑序与采样引擎；在 `naviduck-automation` 实现三步数据生成向导（`816×690`）、`Options`（`590×600`）、`Table Generation Order`（`480×270`）、`SQL Preview`（`600×400`）与 `ProfileSubdir::DataGeneration`；接入 `Tools > Data Generation…` 与表查看器工具栏 `F-DATA-015` 入口；SQLite + 三库 `NAVIDUCK_LIVE` + 10 万行生成基准 + 截图 |
| **批次 D** | `m9-batch-d-automation-schedule` | 在 `naviduck-automation-core` 实现 9 类任务统一运行器、SMTP（`lettre` + `rustls`）、cron 表达式解析与 macOS `launchd` plist 后端；实现 `naviduck --run-job` 无头 CLI；在 `naviduck-automation` 实现批处理作业设计器（`AutomationDesignGeneralModule`）、`AutomationParamWindowController`、`ScheduleSetupWindowController` 与主工具栏 `tb-automation` / `File > New > Batch Job…`；`naviduck-model::migration` 纳入 `automation/` 版本化；全量测试 + 无头 CLI 端到端回归 + 浅深色截图 + M9 验收收口 |

---

## 7. Token、图标与工程约束

### 7.1 新增 Token（代码批次写入 `tokens.rs` 并已预登记在 [02-design-tokens.md](02-design-tokens.md)）

| token（`tokens::automation` 与 `tokens::transfer`） | 值（pt） | 来源 |
| --- | --- | --- |
| `automation::BACKUP_WIDTH` / `BACKUP_HEIGHT` | `754` / `561` | `nib:BackupWindowController/NSWindowRect` 与 `RestoreWindowController/NSWindowRect` |
| `automation::BACKUP_MIN_WIDTH` / `BACKUP_MIN_HEIGHT` | `600` / `460` | 暂定（`BackupWindowController`/`RestoreWindowController` 无显式 `NSMinSize`，防窄窗截断底栏） |
| `automation::BACKUP_FOOTER_HEIGHT` | `64` | `nib:BackupWindowController` 底部操作栏（内容区自 `y=64` 起） |
| `automation::PARAM_WIDTH` / `PARAM_HEIGHT` | `662` / `455` | `nib:AutomationParamWindowController/NSWindowRect` |
| `automation::PARAM_FOOTER_HEIGHT` | `56` | `nib:AutomationParamWindowController` 底部栏 `{662, 56}` |
| `automation::SCHEDULE_WIDTH` / `SCHEDULE_HEIGHT` | `297` / `244` | `nib:ScheduleSetupWindowController/NSWindowRect` |
| `automation::SCHEDULE_MIN_WIDTH` / `SCHEDULE_MIN_HEIGHT` | `213` / `139` | `nib:ScheduleSetupWindowController/NSMinSize` |
| `automation::DESIGN_TOP_HEIGHT` | `224` | `nib:AutomationDesignGeneralModule` 顶部已选任务区 `{826, 224}` |
| `automation::DESIGN_CAT_WIDTH` | `175` | `nib:AutomationDesignGeneralModule` 左栏树宽 `175` |
| `automation::DESIGN_DETAIL_WIDTH` | `264` | `nib:AutomationDesignGeneralModule` 中栏摘要宽 `264` |
| `automation::EXTRACT_WIDTH` / `EXTRACT_HEIGHT` | `560` / `440` | 暂定（提取 SQL 对话框，对齐 `transfer::IMPORT_CONN_WIDTH` 紧凑风格） |
| `automation::DATAGEN_MIN_WIDTH` / `DATAGEN_MIN_HEIGHT` | `655` / `532` | `nib:DataGenerationWindowController/NSMinSize` |
| `automation::DATAGEN_OPTION_WIDTH` / `DATAGEN_OPTION_HEIGHT` | `590` / `600` | `nib:DataGenerationOptionModule/NSWindowRect` |
| `automation::DATAGEN_ORDER_WIDTH` / `DATAGEN_ORDER_HEIGHT` | `480` / `270` | `nib:DataGenerationTableGenerateOrderModule/NSWindowRect` |
| `automation::DATAGEN_OBJECT_TREE_WIDTH` | `320` | 暂定（三步向导 `816` 宽窗口内左对象树与右字段生成器配置分栏比例，待目测） |

- 复用既有 token：`transfer::SYNC_WINDOW_WIDTH/HEIGHT`（`816×690`，数据生成主窗同尺寸）、`transfer::WINDOW_HEADER_HEIGHT`（`72`）、`transfer::WINDOW_FOOTER_HEIGHT`（`64`）、`transfer::NAV_BUTTON_WIDTH/HEIGHT`（`90×32`）、`transfer::SQL_PREVIEW_DIALOG_WIDTH/HEIGHT`（`600×400`，`DataGenerationSQLPreviewDialog` 与 `DataTransferSQLPreviewDialog` 尺寸完全一致）、`transfer::LOG_VIEW_HEIGHT`（`240`）、`form::*`、`list::ROW_HEIGHT`、`palette(cx)` 语义色。

### 7.2 图标与 i18n

- Lucide 图标预先核对 `crates/naviduck-ui/src/assets.rs` `ExtraIcons` 与 gpui-kit 内置列表（预计使用 `database-backup`、`calendar-clock`、`sparkles` / `wand-2`、`archive-restore`、`file-output`、`mail`、`play`、`square`、`plus`、`minus`、`arrow-up`、`arrow-down`、`wrench`、`lock`、`key-round` 等；实施时必须确保 `every_icon_used_in_the_sources_loads` 全绿）。
- `naviduck-automation` 独立加载 `i18n!("locales", fallback = "en")`，`crates/naviduck-automation/locales/automation.yml` 同时写 `en` 与 `zh-CN`，无 GPUI 核心 `naviduck-automation-core` 与 `naviduck-transfer-core` 不依赖 `rust-i18n`，向界面返回结构化错误码/枚举由 UI 层本地化。

---

## 8. 验收清单（代码批次实施时逐项核对勾选）

**批次 A：纯核心抽离与环境设置**（[验收记录](../pr/acceptance-m9-batch-a.md)）
- [x] `naviduck-drivers`、`naviduck-transfer-core` 零 GPUI 依赖通过 `scripts/check-deps.sh`，`naviduck-headless` 编译与 SQLite 回归通过。
- [x] M6 / M8 全部既有 `naviduck-transfer` 单测、`live`、`dialogs`、`xfer_windows`、`data_sync_ui`、`structure_sync_ui`、`data_dictionary_ui` 零修改断言通过。
- [x] `F-PREF-009` 偏好设置「环境」页落地：全部字段持久化至 `settings.json`，`External Editor` 接通查询（`OpenQueryExternally`）/ 转储 SQL（`dump-open-external`）的「使用外部编辑器打开」，无效路径有明确提示并安全回退（提取 SQL `F-QRY-017` 于批次 B 接入）；`preferences_entry` 测试与浅深色截图通过。

**批次 B：备份、还原与提取 SQL（`F-AUTO-001`..`003`、`F-QRY-017`）**（[验收记录](../pr/acceptance-m9-batch-b.md)）
- [x] `.ndbak` v1 归档读写：压缩/不压缩、加密/不加密、错误密码/篡改/截断文件拒绝（SHA-256 + AEAD 校验），不留半截文件、取消不覆写已有文件。
- [x] 备份窗口（`754×561`）：四页、对象树全选/子集、互斥锁表与单事务、配置文件保存/加载；成功备份自动刷新导航树/对象选项卡 `ObjectKind::Backup`。
- [x] 还原窗口（`754×561`）：明文元数据读取、加密解密框、部分对象还原、17 项选项、破坏性操作二次确认、断连 `outcome_unknown` 不重放；SQLite 本机通过，`NAVIDUCK_LIVE=1` 三库往返（表/视图/函数/触发器/序列/BLOB/中文）用例已接入 `integration.yml` 待 CI。
- [x] 提取 SQL（`F-QRY-017`）：完全离线提取完整或选定对象 SQL，原子写入并支持打开查询编辑器/外部编辑器/Finder。
- [x] 入口：`tb-backup` 工具栏按钮、「文件 > 新建 > 备份…」、导航树/对象选项卡「备份」右键与双击；headless UI + 浅深色截图通过。

**批次 C：数据生成（`F-TOOL-006`、`F-DATA-015`，详见 `91-data-generation.md` §5.2）**（[验收记录](../pr/acceptance-m9-batch-c.md)）
- [x] 见 [91-data-generation.md](91-data-generation.md) §5.2 验收清单（三库 `NAVIDUCK_LIVE=1` 与审计待 CI）。

**批次 D：自动运行与计划（`F-AUTO-004`、`F-AUTO-005`）**（[验收记录](../pr/acceptance-m9-batch-d.md)）
- [x] 批处理作业设计器（`AutomationDesignGeneralModule`）与作业列表管理：9 类任务添加/删除/重排/拖动/启用禁用/配置文件缺失校验、`Attach to Email` 勾选、保存/另存为/立即运行/停止。
- [x] SMTP 通知（`AutomationParamWindowController` `662×455`）：TLS/STARTTLS/凭据加密保存、Mock/回环 SMTP 测试验证日志与附件发送及附件大小上限处理。
- [x] 计划对话框（`ScheduleSetupWindowController` `297×244`）：5 字段 cron 表达验证、`launchd` `StartCalendarInterval` plist 生成与 `LaunchdController` 注入单测（包含未保存密码/主密码警告）。
- [x] `naviduck --run-job <id>` 无头模式：不触发 AppKit/GPUI 窗口与 Dock 图标即可执行真实批处理作业、记录运行历史/日志并按非交互解锁策略返回明确退出码；配置迁移器纳入 `automation/` 版本化检查。
- [x] 主工具栏 `tb-automation`、「文件 > 新建 > 批处理作业…」、命令面板、headless UI 与浅深色截图全部通过，全工作区静态检查（`fmt`/`clippy`/四项检查）与离线测试全绿（`cargo deny`/`cargo audit` 与三库实库留待 CI）。

---

## 9. 已定偏差记录

| # | 项目 | Navicat 基线 | naviduck M9 做法与理由 |
| --- | --- | --- | --- |
| D1 | 备份文件格式 | 专有二进制 `.psc` / `.nb3` | 使用开放、版本化、带 SHA-256 与 Argon2id+XChaCha20-Poly1305 可选加密的 `.ndbak` v1 格式；原生专有格式无公开规范且无法安全跨版演进 |
| D2 | MSSQL/NoSQL 备份 | 各自专用设备/CLI 备份窗口 | 留待 M14 各自专项，不在 M9 关系型内置备份混入 `.bak` / `mongodump` / `redis` RDB 语义 |
| D3 | 批处理任务编辑拖放 | 只支持从下表拖到上表 | 同时保留拖放与双击/「添加」/「上移下移」按钮，保障无障碍键盘操作与 headless UI 测试可达性 |
| D4 | 无头后台运行的密码保护 | Navicat 调度独立 Helper | 复用 `naviduck --run-job <id>` 在初始化 GPUI 前退出（macOS 共享同一签名身份访问登录钥匙串）；启用主密码或未保存密码的连接在计划设置时给出明确警示，后台执行绝不挂起等待弹窗 |
| D5 | 非 macOS 定时计划 | Windows Task Scheduler 等 | 本项目 macOS 首发（`00-overview.md` §3.6），M9 交付 macOS `launchd` 调度与全平台手工/CLI 运行；Linux/Windows 系统定时器集成留待后续 |
