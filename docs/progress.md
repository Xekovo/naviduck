# 实现进度

本文件记录各里程碑和各功能的实现状态，是唯一的进度来源。功能的定义见 [功能清单](design/01-feature-inventory.md)，里程碑的定义见 [总览](design/00-overview.md#6-里程碑)。

**维护规则**
- 每个 PR 都要同步更新本文件：改动里程碑状态、功能状态，以及“临时偏差与遗留”一节。
- 状态只用四种：`完成`、`部分`（写明缺什么）、`进行中`、`未开始`。
- 某个功能拖到后续里程碑时，在“说明”列写明目标里程碑，并在功能清单中同步修改。
- “验证”一栏写明是哪个测试或检查证明了它，无法自动验证的写“目测”。

## 1. 里程碑

| 里程碑 | 状态 | 分支 | 规格 | 说明 |
| --- | --- | --- | --- | --- |
| M0 参考资料与设计文档 | 完成 | `m0-reference-and-specs` | 00 ~ 03、10、11 | |
| M1 应用外壳和连接管理 | 完成 | `m1-shell-connection` | 10-shell、11-connection | 部分 token 仍是暂定值，待 AX 实测（见第 3 节） |
| M2 对象树、对象选项卡、表查看器 | 完成 | `m2-specs`、`m2-objects-grid`、`m2-visual-acceptance` | 20-objects、21-table-viewer | 并排目测、AX 实测 token 修正、10 万行滚动 spike 与实库数据走查均已补齐；见 [M2 视觉验收记录](pr/acceptance-m2-visual.md) |
| M3 查询编辑器 | 完成 | `feat/m3`、`codex/m3-completion`、`m3-visual-acceptance` | 30-query-editor、31-query-results | 语法配色（浅/深色）、解释视图与消息页措辞均已完成 Navicat 并排目测并修正。见 [本机验收记录](pr/acceptance-m3.md) 与 [M3 视觉验收记录](pr/acceptance-m3-visual.md)。查询创建工具（F-QRY-013）移到 M7 |
| M4 表设计器及其他对象设计器 | 完成 | `feat/m4-remainder` | 40、41、42、43 | 查询创建工具留在 M7。偏差见第 4 节。见 [验收记录](pr/acceptance-m4-remainder.md) |
| M5 插件体系 | 完成 | `m5-slice-1-plugin-skeleton`、`m5-slice-2-menus-formats-apis`、`m5-slice-3-panels-formatters`、`m5-slice-4-js-drivers` | [03-plugin-api](design/03-plugin-api.md) | 切片 1（目录发现、授权、插件页与命令面板闭环，见 [验收记录](pr/acceptance-m5-slice-1.md)）、切片 2（主菜单/右键菜单锚点与 `when` 谓词、`connections.read`/`query.execute`/`grid.read`/`editor.write` 领域 API、M6 `FormatRegistry` 流式桥接，见 [验收记录](pr/acceptance-m5-slice-2.md)）、切片 3（Dock 面板 `PluginPanel` / 占位恢复与声明式 `cell_formatters`，见 [验收记录](pr/acceptance-m5-slice-3.md)）与切片 4（`JsDriver`/`JsSession`/`JsDialect` 关系型 JS 数据库驱动、本地 SVG/栅格图标 `plugin-asset://`、凭据隔离及停用自动关连，见 [验收记录](pr/acceptance-m5-slice-4.md)）已全部完成并经单测、Mock HTTP SQL + QuickJS 端到端、headless UI、浅深色截图与静态检查验收 |
| M6 导入导出 | 完成 | `m6-specs`、`m6-specs-review`、`m6-batch-a`、`m6-batch-b`、`m6-batch-c`、`m6-live-verification` | [60-import-export](design/60-import-export.md) | 批次 A（[验收记录](pr/acceptance-m6-batch-a.md)）、批次 B（[验收记录](pr/acceptance-m6-batch-b.md)）与批次 C（[验收记录](pr/acceptance-m6-batch-c.md)）代码已全部落地并通过单测、8 格式往返、10 万行 CSV/XLSX 基准、SQLite 实库、headless UI、静态检查及浅深色截图目测；[实库收尾](pr/acceptance-m6-live.md) 补齐 MySQL、MariaDB、PostgreSQL 回归、51 MiB 脚本和依赖审计。`.ncx` 样本与诊断文案限制见第 4 节 |
| M7 模型和 ER 图 | 完成 | `m7-slice-0-canvas`、`m7-slice-1-workspace-canvas`、`m7-slice-2-reverse-er`、`m7-slice-3-engineering-compare`、`m7-slice-4-export-dict-recovery`、`m7-query-builder`、`m7-query-builder-pr2`、`m7-query-builder-pr3` | [70-models-er](design/70-models-er.md)、[71-query-builder](design/71-query-builder.md) | 全部切片与查询创建工具已完成：切片 0（[验收记录](pr/acceptance-m7-slice-0.md)）、切片 1（`F-MDL-001`–`004`，[验收记录](pr/acceptance-m7-slice-1.md)）、切片 2（`F-MDL-005`、`F-OBJ-003`，[验收记录](pr/acceptance-m7-slice-2.md)）、切片 3（`F-MDL-003`/`004` 转换、`F-MDL-006`–`008`，[验收记录](pr/acceptance-m7-slice-3.md)）、切片 4（`F-MDL-009`/`010`、`F-PREF-008`，[验收记录](pr/acceptance-m7-slice-4.md)）；查询创建工具（`F-QRY-013`）PR1（[PR1 验收](pr/acceptance-m7-query-builder-pr1.md)）已合入 PR #65、PR2（[PR2 验收](pr/acceptance-m7-query-builder-pr2.md)）已合入 PR #66，PR3（[PR3 验收](pr/acceptance-m7-query-builder-pr3.md)）已随 PR #68 合入 `main`（合并提交 `58870c9`），`main` 与 PR 的 CI `Integration`（MySQL/MariaDB/PG `NAVIDUCK_LIVE`）均已通过，`F-QRY-013` 收口为 `完成`（PR 上 3 个 macOS/MSRV 任务是被 main 推送并发取消的 `cancelled`，非测试失败） |
| M8 数据传输与同步 | 完成 | `m8-specs`、`m8-batch-a-transfer`、`m8-batch-b-data-sync`、`m8-batch-c-structure-sync`、`m8-batch-d-data-dictionary` | [80-data-transfer-sync](design/80-data-transfer-sync.md)、[81-data-dictionary](design/81-data-dictionary.md) | 全部四个代码批次与规格已落地：批次 A（公共底座 + `F-XFER-001` 数据传输，[验收](pr/acceptance-m8-batch-a.md)）、批次 B（`F-XFER-002` 数据同步，[验收](pr/acceptance-m8-batch-b.md)）、批次 C（`F-XFER-003` 结构同步 + `F-XFER-004` 收口，[验收](pr/acceptance-m8-batch-c.md)）、批次 D（`F-TOOL-004` 数据字典 + 渲染引擎下沉 `naviduck-schema`，[验收](pr/acceptance-m8-batch-d.md)）；`F-TOOL-003` 模式分析经核对仅适用于 MongoDB，移至 `M14 后续（MongoDB 专项）`。本机静态检查/全工作区测试/SQLite 实库/基准与浅深色截图均已通过，三库 `NAVIDUCK_LIVE=1` 与依赖审计留待 CI |
| M9 备份与自动运行 | 完成 | `m9-specs`、`m9-batch-a-core-env`、`m9-batch-b-backup-restore`、`m9-batch-c-data-generation`、`m9-batch-d-automation-schedule` | [90-backup-automation](design/90-backup-automation.md)、[91-data-generation](design/91-data-generation.md) | 规格文档与全部四个代码批次均已完成并验收：批次 A（PR #78）、批次 B（PR #79）、批次 C（数据生成 `F-TOOL-006`、`F-DATA-015`，[验收记录](pr/acceptance-m9-batch-c.md)）与批次 D（批处理作业、计划与无头 CLI `F-AUTO-004`、`F-AUTO-005`，[验收记录](pr/acceptance-m9-batch-d.md)）；三库 `NAVIDUCK_LIVE=1` 与依赖审计待 CI |
| M10 BI | 未开始 | | | |
| M11 AI 助手 | 进行中 | `m11-specs`、`m11-batch-a-config-client` | [110-ai-assistant](design/110-ai-assistant.md) | 规格 PR #83 已合入；批次 A（`F-AI-001` 配置模型、主密码联动加密、OpenAI/Anthropic/Gemini 流式 HTTP/SSE 客户端、`Preferences > AI` 与 `Select Model`）已完成，见[验收记录](pr/acceptance-m11-batch-a.md) |
| M12 同步（替代 Cloud） | 未开始 | | | |
| M13 HTTP 隧道 | 未开始 | | | |
| M14 其他数据库 | 进行中 | `feat/dameng`、`feat/redis`、`feat/mongodb`、`feat/mssql`、`m14-oracle-spike` | db/、140-dameng、141-redis、142-mongodb、143-mssql、144-oracle、145-oracle-integration | 达梦 DM8 已接入（`naviduck-dameng`，dm-pure 驱动）：连接/导航/表查看器/查询编辑器/表设计器迁移/用户只读列表，实库测试 10 项本地通过。dm-pure 1.2.4 的四处协议补丁待接自建镜像仓库（第 4 节），接上后 LOB/EXPLAIN/SET SCHEMA/取消响应的守卫自动转正。见 [验收记录](pr/acceptance-dameng.md)。Redis 已接入首版（`naviduck-redis` + `naviduck-keyval`，fred 驱动）：连接/键空间导航/键数据编辑器/命令面板，实库测试 10 项通过（规格 [141-redis.md](design/141-redis.md)，验收记录 [pr/acceptance-redis.md](pr/acceptance-redis.md)）；哨兵/集群/Pub/Sub 等见第 4 节偏差。MongoDB 已接入首版（`naviduck-mongodb` + `naviduck-doc`，官方 `mongodb` 驱动）：连接/文档库与集合导航/集合数据编辑器（网格/树/JSON）/命令列界面；`FakeDocDriver` headless UI 测试、浅深色截图 7 张与 Docker `mongo:8` 实库测试（2 项）全部通过（规格 [142-mongodb.md](design/142-mongodb.md)，验收记录 [pr/acceptance-mongodb.md](pr/acceptance-mongodb.md)）。Microsoft SQL Server 已接入首版（`naviduck-mssql`，`tiberius` 0.13.0 纯 Rust TDS + rustls）：常规/SSL/SSH/ADO.NET 连接参数/URI、导航到对象与表子项、表查看器分批与网格提交、`GO` 批切分与 `KILL` 取消/`SHOWPLAN_TEXT` 解释、基础表设计与 `DefinitionFamily::Mssql`；全量单元测试/静态检查/浅深色截图与 Docker `mssql` 实库测试（`mssql_end_to_end`）全部通过（规格 [143-mssql.md](design/143-mssql.md)，验收记录 [pr/acceptance-mssql.md](pr/acceptance-mssql.md)）。Oracle 已接入基础版（`naviduck-oracle`，官方 Thin beta.6）：TCP 服务名认证/模式与常用目录/只读 DDL/表查看器与事务提交/SQL 和 PL/SQL/文本解释；取消、TLS/SSH 和设计器暂缓。Linux + Oracle 23.26.4.0.0 实库与浅深色截图通过，见 [验收记录](pr/acceptance-oracle-integration.md) |
| M15 发布 | 部分 | `codex/macos-adhoc-signing`、`m15-resumable-update`、`m15-config-migration` | 150-macos-distribution、10-shell | 工作流、安装包、`latest.json`、应用内更新已在仓库里；无证书时免费临时签名与验签已接入并经本机验证；应用内更新已支持 HTTP Range 断点续传与暂停/恢复，并升级 `curve25519-dalek` 至 5.1.0 修复 `RUSTSEC-2026-0620`（见 [验收记录](pr/acceptance-resumable-update.md)）；配置目录版本化与升级迁移（F-REL-004）已完成（见 [验收记录](pr/acceptance-config-migration.md)）。正式公证仍需证书与凭据（第 4 节） |

## 2. 当前里程碑：M11（AI 助手，优先推进）

规格见 [110-ai-assistant.md](design/110-ai-assistant.md)。按 `00-overview.md`「规格 PR 和代码 PR 分开」规则，先在 `m11-specs` 定稿规格，再按批次 A → B → C 依次切代码分支实施与提 PR。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 规格与索引文档（`m11-specs`） | 完成 | `110-ai-assistant.md` 已定稿（核对 `AIAssistantModule`、`AIAssistantManageChatViewController`、`AIAssistantAttachSchema*`、`AIAssistantViewInstructionsWindowController`、`PreferencesAIModule*` nib 尺寸/控件与 AX 菜单/信息窗格页签）；同步更新 `00-overview.md`、`02-design-tokens.md`、`progress.md` |
| 批次 A：配置模型、加密、流式客户端与偏好设置「AI」页（`F-AI-001`） | 完成 | `naviduck-model::ai` & `migration`、`naviduck-app-state::ai_bridge`（`set_master_password_all`）、`naviduck-ai`（Mock HTTP/SSE 4 项单测 + `ai_prefs_ui`）、`naviduck` `preferences_entry`、全工作区静态检查与 `m11-prefs-ai-{light,dark}.png` / `m11-model-chooser-{light,dark}.png` 截图通过（依赖审计待 CI），见[验收记录](pr/acceptance-m11-batch-a.md) |
| 批次 B：信息窗格 AI 助手聊天（`F-AI-002`） | 未开始 | 预计包含 `InfoPanel` 经 `ai_bridge` 嵌入、多会话与 `ai_chats/` 持久化、代码块动作、`Attach Schemas`（`400×600`）/`Attach Tab`、对比/分叉/压缩 |
| 批次 C：询问 AI 与 AI 修复查询（`F-AI-003` / `F-QRY-018`） | 未开始 | 预计包含查询工具栏/菜单/结果「摘要」入口、行级 Diff 与单步撤销写回、SQL 方言转换、自定义 AI 处理与「在新聊天中继续」 |

### M9 收尾记录（已完成）

M9 规格见 [90-backup-automation.md](design/90-backup-automation.md) 与 [91-data-generation.md](design/91-data-generation.md)，全部四个代码批次已合入 `main`。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 规格与索引文档（`m9-specs`） | 完成 | `90-backup-automation.md`、`91-data-generation.md` 已定稿（核对 `Backup*`、`Restore*`、`Automation*`、`ScheduleSetup*`、`DataGeneration*`、`PreferencesEnvModule` nib 尺寸/最小尺寸与 AX 菜单/工具栏）；同步更新 `00-overview.md`、`02-design-tokens.md`、`CONTEXT.md`、`progress.md`。规格本地提交待用户授权推送与开 PR |
| 批次 A：纯核心抽离与环境设置（`F-PREF-009`） | 完成 | 抽离零 GPUI `naviduck-drivers` 与 `naviduck-transfer-core`（`naviduck-db::session_exec` 共享会话执行器），`naviduck-headless` SQLite 转储往返通过；落地 `Preferences > Environment` 与查询/转储 SQL「使用外部编辑器打开」接线，全部静态检查、全工作区测试与 `m9-prefs-environment-{light,dark}` 截图通过，见[验收记录](pr/acceptance-m9-batch-a.md) |
| 批次 B：内置备份、还原与提取 SQL（`F-AUTO-001`..`003`、`F-QRY-017`） | 完成 | `naviduck-automation-core` `.ndbak` v1 归档（gzip、Argon2id + XChaCha20-Poly1305、SHA-256、原子写入/取消保护）、`naviduck-automation` 备份/还原/提取 SQL 三窗口与配置文件、`ObjectKind::Backup` 接入导航器/对象栏/`tb-backup`、SQLite 与无头回归及 8 张浅深色截图通过（三库 `NAVIDUCK_LIVE=1` 与审计待 CI），见[验收记录](pr/acceptance-m9-batch-b.md) |
| 批次 C：数据生成（`F-TOOL-006`、`F-DATA-015`） | 完成 | 43 类列生成器、外键拓扑与采样、三步向导、`Options`/`Table Generation Order`/`SQL Preview`、`Tools > Data Generation…`、导航树与表查看器工具栏入口，见[验收记录](pr/acceptance-m9-batch-c.md)（三库 `NAVIDUCK_LIVE=1` 与审计待 CI） |
| 批次 D：批处理作业、计划与无头 CLI（`F-AUTO-004`、`F-AUTO-005`） | 完成 | 9 类任务顺序编排、`BatchJobListPanel`/`BatchJobEditorPanel`（拖放/上移下移/`⌘S`/运行日志/关闭保护）、`AutomationParamDialog` SMTP 邮件通知（`lettre` + `rustls`、`Attach to Email`、25 MiB 上限）、`ScheduleSetupDialog`（5 字段 cron + macOS `launchd` plist 代理）与 `naviduck --run-job` 无头 CLI、版本化迁移及 `tb-automation` /「文件 > 新建 > 批处理作业…」接线，见[验收记录](pr/acceptance-m9-batch-d.md) |

### M8 收尾记录（已完成）

M8 全部四个代码批次与规格均已合入 `main`（批次 A [验收](pr/acceptance-m8-batch-a.md)、批次 B [验收](pr/acceptance-m8-batch-b.md)、批次 C [验收](pr/acceptance-m8-batch-c.md)、批次 D [验收](pr/acceptance-m8-batch-d.md)），对应功能状态见第 3 节。

### 架构拆分背景（M4 起沿用）

已实现的三种数据库拆成独立 crate：`naviduck-mysql`（含 MariaDB）、`naviduck-postgres`、`naviduck-sqlite`。`Dialect` 是 trait，扫描器只看 `Lex`。目录和补全 SQL 在各会话实现里；`naviduck-db` 保留 `Driver`/`Session`/`Relational` 契约、连接与 SSH 编排、执行恢复和结果集读取。表设计的语句差异是方言上的能力方法，执行顺序仍在 `naviduck-schema`。连接表单读 `DriverInfo` 的多主机、超时、连接参数和 SSL 模式。界面按方言能力方法（`like_text_cast`、`standalone_indexes`、`table_option_style`、`explain_style` 等）和 `DriverInfo` 标志分支，没有按 `Dialect::id()` 的比较。相对拆分前有三处行为变化：没有方言时查询补全为空（以前回退到 MySQL 关键字）；未绑定连接的网格按输入的原文显示，不再加引号；表设计器标签在连接消失后显示缺失连接面板，未保存的草稿关闭前要确认。验证见第 5 节。

### M3 收尾记录

M2 的任务都已完成，逐项记录见 git 历史；M2 的功能状态仍在第 3 节。

| 任务 | 状态 | 说明 |
| --- | --- | --- |
| SQL 编辑器技术验证（30-query-editor 第 1 节） | 完成 | 继续用 `EditorState`；括号高亮、查找、占位符用区间装饰；5 万行上色后滚动和输入平均约 2.9ms，数据见规格第 1 节 |
| 驱动扩展：列来源、会话 ID、PostgreSQL NOTICE、MySQL 读取超时、PostgreSQL 取消走 TLS | 完成 | 31 第 1 节。所有发出的 SQL 经 `naviduck_db::log` 记录；`list_databases` 改为默认方法走 `execute` |
| 分句器返回区间并支持 `DELIMITER` | 完成 | `split_script` 按方言处理引号、`#` 注释、`$tag$` 和 E 字符串 |
| `naviduck-query`：查询选项卡、目标选择、运行、停止、查询参数 | 完成 | 30 第 2 节，31 第 2、3 节 |
| 结果：结果选项卡、消息、摘要、固定、位置、命名、可编辑结果、保留之前的查询结果 | 完成 | 提交流程提成 `naviduck_grid::commit`；结果有单元格编辑器和只读表单视图。保留结果时标签有关闭按钮；右键动作挂在查询编辑器上 |
| 查询分析和状态 [My] | 完成 | 31 第 4.5 节 |
| 查询解释：网格、文本、JSON、可视化、统计信息 | 完成 | 计划解析、占比、统计和布局在 `naviduck_util::explain` |
| 编辑：查找替换、格式菜单、美化 SQL、简化 SQL、剪贴板堆栈、缩放、语法配色实测 | 完成 | 语法配色已按 Navicat 17 并排实测更新 `themes/navicat.json`（浅/深色），偏好设置仍可自定义 |
| 代码补全与代码补全信息 | 完成 | `naviduck_db::outline`，关键字和内置函数在 `naviduck-db` 的方言里 |
| 代码段，信息窗格的预览、代码段、标识符页 | 完成 | 存储在 `naviduck_app_state::snippets` |
| 保存查询、对象分类“查询”、外部文件 | 完成 | `naviduck_model::queries` |
| 自动恢复 | 完成 | 正常退出不询问，随布局恢复（30 第 8 节） |
| 偏好设置：编辑器、代码补全、自动恢复、高级页的日志选项 | 完成 | 30 第 9 节，31 第 6 节 |
| 历史日志、QueryExec.log | 完成 | 31 第 6 节 |
| 命令列界面 | 完成 | 31 第 7 节 |
| SQL 输入处的自动补全 | 完成 | 筛选文本、命令列、代码段编辑框和表设计器里写 SQL 的框共用 `naviduck-sql` 的排序与命中高亮；见 [验收记录](pr/acceptance-sql-field-completion.md) |
| 批量删除后底部 SQL 状态文字溢出修复 | 完成 | 共享单行组件处理显式换行并保留悬停原文，表查看器与查询结果固定底栏高度；见 [验收记录](pr/acceptance-status-overflow.md) |
| TLS 依赖审计补丁更新 | 完成 | `rustls-webpki` 升至 0.103.16、`webpki-roots` 升至 1.0.10；audit 与 deny 均通过，未新增忽略项；见 [验收记录](pr/acceptance-status-overflow.md) |
| 查询执行后的对象与表格联动刷新 | 完成 | `codex/query-auto-refresh`；同连接已加载目录、DDL 和安全表格自动更新，编辑/事务保留，关闭查询窗口后仍通知；226 项测试、39 张本地截图及三项性能检查通过，见 [验收记录](pr/acceptance-query-refresh.md) |
| 联动刷新验证时的依赖审计补丁更新 | 完成 | `ctutils` 0.4.4、`tokio` 1.53.3 修复新公布的问题；audit 与 deny 通过，未新增忽略项，见同份验收记录 |

### 架构基础优化（独立分支）

从 `upstream/main` 的 `4c403de` 创建 `codex/architecture-foundations`，规格见 [05-architecture-foundations.md](design/05-architecture-foundations.md)。初版基线未含 M4；2026-10-24 冲突同步已合入最新 main 的 M4 与查询执行联动刷新。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 数据库执行与会话安全 | 完成 | DB live 15 项与 lib 内的三驱动操作会话回归：普通 SQL 不重放、元数据恢复、事务丢失守卫、重连后取消；生成写入使用独立短期会话，错误保留原始诊断及结构化状态 |
| 配置保存事务 | 完成 | core 失败注入与 connection UI：候选先落盘，失败不改变内存/密钥或重连；缺失 ID 在回调前整体拒绝，密码保存失败仍以本次凭据连接；StoreError 由 core 统一本地化 |
| 查询结果的数据与来源 | 完成 | query/model/viewer 回归：网格唯一拥有当前行，保留空白新增行；固定结果绑定原来源，识别的 USE/search_path 记录实际上下文及完整 PG 路径，来源未知时拒绝跨会话同步；脏排序拒绝，隐藏列拒绝回传，提交成功后的重载失败不重复写入。当前没有查询结果手动刷新用户入口，内部刷新守卫只是未来调用的约束 |
| PR #14 review 修复收尾 | 完成 | 八条评论均补充实现及回归；2026-10-22 基于最新 main 整理到 `codex/pr14-review-followup`，保留作者修复与 #15，实库模式 232 项/37 套件、静态检查、在线审计、37 张截图及三项 release 性能复验通过；显式重开保留本地草稿，恢复前提示旧事务状态和未知写入结果 |
| PR #17 AI 与作者 review 修正 | 完成 | 旧配置错误格式化入口与 DbError 结构体兼容、操作会话随关闭/重开取消、提交后保留独立空白草稿；手动刷新声明收窄为内部守卫与提交后同步，未增加用户入口。五条 AI 与七条作者评论已处理；249 项/39 套件、静态检查、在线审计、37 张截图与三项 release 复验通过，ctutils/Tokio 安全补丁已更新。逐条说明见 [验收记录](pr/acceptance-architecture-foundations.md#pr-17-ai-与作者-review-修正2026-10-24) |
| PR #17 与最新 main 冲突同步 | 完成 | 合并 `4ffa185` 的 M4 与查询执行联动刷新，保留操作生命周期和草稿保护，补齐自动刷新代际校验与排队重开回归；284 项/43 套件、fmt/clippy/裸值/审计、58 张浅深色截图及三项 release 复验通过。保留 main 依赖并升级 `crypto-bigint` 0.7.6，见架构验收记录 |

初版及 CI 时序修复在 2026-10-21 验证过 215 项测试与 29 张截图；两项基线证书依赖漏洞已补丁更新，deny 与在线 audit 当时通过。PR #14 的 Intel 代码段对话框测试已固定动画/调度时序，并连续复跑 20 次。本轮 review 修复的行为、逐条评论映射、回归入口及最终验证见 [验收记录](pr/acceptance-architecture-foundations.md)。

### 命令目录渐进改造

参考 Herdr 的单一命令表（菜单、快捷键、命令面板和文档共享）与可搜索入口；保留 typed GPUI Action，不采用字符串 dispatcher、QuickJS 受信 mod、可变 JSON 布局或独立 core daemon。改造顺序和边界写在 [03-plugin-api.md](design/03-plugin-api.md#21-命令目录的落地顺序)。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 阶段 1：内置命令影子目录 | 完成 | `CommandRegistry` 登记菜单级内置命令及连接、导航分类命令；标题按 crate-local i18n 在语言切换后重新解析。`cargo test -p naviduck --test command_catalog` 检查唯一 ID、完整标题、可解析快捷键和真实 Action；`scripts/check-i18n.sh` 通过 |
| 阶段 2：命令面板 | 完成 | `feat/command-palette`；外壳 `crates/naviduck` 组合只读命令面板（`secondary-shift-p` / `OpenCommandPalette`），按标题、ID、关键词与 `CommandTarget`（支持页脚 chip 与 `@<target>`/`target:<target>` 内联前缀）过滤排序，展示 `show_in_palette` 与 `enabled` 状态（禁用项置灰跳过不触发），语言切换后重解析标题，确认后恢复焦点并 `dispatch_action` 现有 typed Action；菜单栏与既有快捷键不变。`command_catalog`、`command_palette` UI 测试、浅深色截图目测与工作区全量测试通过，见 [验收记录](pr/acceptance-command-palette.md) |
| 阶段 3：Quick Open | 未开始 | 复用 `CommandTarget` 解析连接、数据库和对象；带参数命令不进普通命令列表 |
| 阶段 4：快捷键投影 | 未开始 | 替换手写 `bind_keys` 前必须先覆盖上下文谓词与同一 Action 的多绑定 |
| 阶段 5：静态菜单投影 | 未开始 | 收藏夹、最近对象、checked 状态和数据库类型子菜单保持手写 |

### Linux / Windows 偏好设置入口修复

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 窗口内菜单与设置快捷键 | 完成 | `m4-cross-platform-settings`；非 macOS 主窗口显示 `AppMenuBar`，设置使用 Ctrl+,；复用原菜单、Action 与单例设置窗口。Linux 菜单点击、工具栏隐藏、快捷键、窗口复用与关闭重开、语言切换及浅深色截图已验证；Windows/macOS 原生运行态待验。见 [验收记录](pr/acceptance-cross-platform-settings.md) |

### 整体审查遗留工作（`refactor/remaining-work`）

来源：[2026-10-26 遗留清单](cr/2026-10-26-remaining-work.md)。该清单建议按主题拆成多个 PR；本次按用户要求放在同一个分支/PR，逐项纯迁移。验收记录见 [pr/acceptance-remaining-work.md](pr/acceptance-remaining-work.md)。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| R-04 / D-05 统一 SQL 扫描与词法 | 完成 | 新 `naviduck-sql` 的 `span::spans` 是唯一词法层（字符串/引号标识符/注释/`$tag$`/`[$name]` 参数/括号深度/语句边界，含 MySQL `DELIMITER` 与 `BEGIN…END`）；分句、参数、格式菜单、表格筛选、表设计解析共用它，各消费者的跳过函数已删。回归在 `naviduck-sql` 的 span 测试与 `naviduck-grid` 的跨消费者一致性测试 |
| D-08 / A-06 Catalog/OutlineCache 统一缓存 | 完成 | `ScopeCache<K,T>` 泛型化；Catalog 五类缓存用 typed key + `LoadId`，`require/require_all/reload_all/require_selection` 是唯一加载入口，objects 面板的 `ensure_loaded` 与 `stalled_load` 已删。目录生命周期、失败重试、延迟代际测试在 `catalog.rs`/`catalog_lifecycle.rs`/`database_refresh.rs` |
| A-01 拆 app-state | 完成 | `naviduck-core` 删除，GPUI 状态迁到 `naviduck-app-state`，纯数据留在 `naviduck-model`；322 处 import 按模块迁移，无兼容 facade |
| A-02 core/驱动去 gpui | 完成 | `naviduck-db` 只依赖 model；`naviduck-headless` 用 model+db 跑 SQLite；`scripts/check-deps.sh` 在 CI 检查依赖方向并禁止 `crates/naviduck-core` 回潮 |
| A-03 table_design 拆出 | 完成 | 新 `naviduck-schema` 持有表草稿/表单/迁移计划，复用 R-04 的词法层；`rg 'table_design' crates/naviduck-db/src` 为空，实库 DDL 测试随模块迁移 |
| A-07 god object/超长文件 | 完成 | viewer/results/editor/form/model/update 主文件分别为 768/348/922/534/139/27 行，全部 < 1000（update < 600）；`TableSession`/`TableView`、`ResultSession`、storage/edit/projection、`enum AfterCommit` 均已拆出；纯搬家，断言未改 |
| A-10 Connection `profiles + active` | 完成 | `profiles: Vec<Profile>` + `active` 取代字段交换；`connections.json` 写旧布局、读两种布局；7+ 配置文件/重名/空名/两种 JSON/panic 恢复都有测试 |
| S-07 共享 i18n 后端 | 完成（方案 1） | 保持 crate-local 契约；动态 key 必须登记 `scripts/i18n-dynamic-keys.txt`（19 条），`check-i18n.sh` 检查；契约写入 00-overview |

### M7 模型和 ER 图

规格见 [70-models-er.md](design/70-models-er.md) 与 [71-query-builder.md](design/71-query-builder.md)。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 规格：模型和 ER 图 | 完成 | `70-models-er.md`：模型工作区、图表画布、概念/逻辑/物理模型、逆向/正向工程、同步与比较、导出、数据字典、对象选项卡 ER 图表视图、自动恢复；画布基元分到 `naviduck-ui::diagram` 与 `naviduck-util::diagram`，不新增 feature→feature 依赖 |
| 规格：查询创建工具 | 完成 | `71-query-builder.md`：三栏布局、SELECT 子集结构化模型与 SQL 生成、卡片/联接/子查询层、准则页签、与编辑器的双向同步 |
| 切片 0：画布技术验证 | 完成 | 规格第 2 节：200 节点 release 基准（Hybrid avg 0.57~0.62 ms / CanvasOnly 0.49~0.55 ms，均 <16 ms）、中文 25%~400% 测量截断与 rem/zoom 缓存键、resvg 离屏导出 SVG/PNG/JPG/PDF（白底、中文字体）、headless 点击/拖动/键盘/剪贴板；结论写回规格第 2 节，见 [验收记录](pr/acceptance-m7-slice-0.md) |
| 切片 1：工作区与画布 | 完成 | F-MDL-001~004（模型列表/工作区/模型编辑器/画布/外壳菜单，不含切片 3 模型转换），见 [验收记录](pr/acceptance-m7-slice-1.md) |
| 切片 4：图表导出与打印、数据字典、模型自动恢复 | 完成 | F-MDL-009、F-MDL-010、维度/数据仓库画布角色选择与徽标、F-PREF-008 模型自动恢复（偏好设置、定时/退出 flush、启动恢复、保存清理）与 macOS `NSPrintOperation` 打印，见 [验收记录](pr/acceptance-m7-slice-4.md) |
| 切片 2：逆向与 ER 图表 | 完成 | `F-MDL-005`、`F-OBJ-003`：三步逆向向导、SQLite/MySQL/MariaDB/PG DDL/FK/视图/函数/过程解析与导入图表、Objects 选项卡 ER 图表视图及拖放/右键外键 DDL 确认；静态检查、单测、headless UI、浅深色截图与 `NAVIDUCK_LIVE=1` 三库实测全部通过，见 [验收记录](pr/acceptance-m7-slice-2.md) |
| 切片 3：工程与比较 | 完成 | `F-MDL-003`/`004` 模型转换、`F-MDL-006`~`008`：模型层级与方言转换向导、`DialectFeatures::supports_drop_cascade`、FK 拓扑排序与断环 SQL 导出（UTF-8 无 BOM 原子写）、模型→数据库 / 数据库→模型 / 工作区比较三用同步向导（22 项比较选项、脚本编辑排序、并发基线校验、事务与非事务部署及局部清理）、菜单与命令接入；静态检查、单测、headless UI、`NAVIDUCK_LIVE=1` MySQL/MariaDB/PG/SQLite 实库往返及浅深色截图全部通过，见 [验收记录](pr/acceptance-m7-slice-3.md) |
| 查询创建工具 PR1：模型、SQL 生成、子集解析与编辑器同步 | 完成 | F-QRY-013 第 1 片（已随 `ekovovo/naviduck` PR #65 合入）；启用工具栏按钮/查询菜单勾选/⌥⌘B/命令目录，解析失败确认替换为空与目标切换清空确认，写回一步撤销且回同步模型，临时占位面板待 PR2 替换；不依赖 `naviduck-er`，见 [PR1 验收记录](pr/acceptance-m7-query-builder-pr1.md) |
| 查询创建工具 PR2：三栏布局、对象窗格与图表窗格 | 完成 | 已随 PR #66 合入：三栏可拖分隔条与登记 token、目录加载/搜索/重试与双击拖放添加、自动外键联接、卡片 `*`/字段复选框、别名内联编辑与冲突拒绝、移除级联、联接类型菜单与字段/表关系视图、子查询层进出面包屑；见 [PR2 验收记录](pr/acceptance-m7-query-builder-pr2.md) |
| 查询创建工具 PR3：准则页签、SQL 窗格与实库收尾 | 完成 | 已随 PR #68 合入 `main`（`58870c9`），`main` CI `Integration`（含 MySQL/MariaDB/PG `NAVIDUCK_LIVE` 生成 SQL 实库测试）已通过；七个可编辑准则页签、只读 SQL 窗格开关与空态、字段右键运算符菜单、目录手动+事件刷新与缺失表不参与 SQL、重开/弹出恢复均已落地，见 [PR3 验收记录](pr/acceptance-m7-query-builder-pr3.md) |

### M14 达梦 DM8 接入

规格与阶段 0 技术验证见 [140-dameng.md](design/140-dameng.md) 和 [验收记录](pr/acceptance-dameng.md)。| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 阶段 0 技术验证与规格 PR | 完成 | 九项验证 + 四补丁定位见验收记录；规格 `140-dameng.md`、`db/dameng/features.md` |
| 能力层（界面零分支） | 完成 | `DialectFeatures` 三新字段、`ExplainStyle::TextLines`、设计器方言钩子、`DefinitionFamily::Dameng` 各臂、`session_setup` 识别 `SET SCHEMA`（`0012f4e`） |
| `naviduck-dameng` crate | 完成 | dialect/words/metadata/driver + locales；方言、目录 SQL、类型映射、错误码映射 23 项单元测试；plan 测试在 `naviduck-schema`（迁移语句四项） |
| 共享层接线 | 完成 | `plan.rs` 调 `add_column`/`modify_column`（PG/MySQL/SQLite 回归不变）；`naviduck-session::init` 注册；`check-deps.sh` 加名单；自绘图标 `icons/db/dameng.svg` |
| 用户工具只读列表 | 完成 | `Unavailable` + `account_list_sql=Some` 时渲染只读列表（隐藏新建/设计、禁双击）；SQLite 原因文本行为不变；`security_plan` 测试补 Dameng 契约 |
| 迁移不可回滚提示 | 完成 | 预览页在 `transactional_ddl=false` 时显示固定提示（达梦与 MySQL 同样适用，能力驱动不按产品分支） |
| 实库测试 | 完成 | `NAVIDUCK_DM_LIVE=1` 10 项本地通过（2026-11-25 补丁接线后单线程与并行各跑一次）：连接/错误密码、目录八方法、中文、LOB、事务与 DDL 隐式提交、取消杀会话、SET SCHEMA、分页、EXPLAIN、lazy fetch、设计器迁移语法；DM 镜像不进 CI（许可）。LOB/EXPLAIN/SET SCHEMA 三项守卫已随补丁接线转正 |
| dm-pure 补丁接线 | 完成 | 四补丁按验收记录并对照 Go 驱动（`gitee.com/chunanyong/dm`）重建，推送到自建镜像 `github.com/ekovovo/dm-rs`（分支 `fix/protocol-lob-explain-error-status`，仅改 `src/client.rs`）；根 Cargo.toml `[patch.crates-io]` git 依赖接线，Cargo.lock 已提交；实库测试 10 项全通过，三个守卫转正。上游恢复后提 PR，发修复版后切回 crates.io |

### M14 Redis 接入（第一批）

规格与选型见 [141-redis.md](design/141-redis.md)。驱动 fred 10.1.0（MIT，异步；redis-rs 2.0 仍在 RC 落选）。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 阶段 0 规格与选型 | 完成 | fred/redis-rs 对比、API 核对见规格；规格先单独提交 |
| `KeyValue` 能力层扩展 | 完成 | `KeyValueData` 五种键类型 + `Other`；scan/type/ttl/读写/删改名/TTL/execute_command 共 19 个方法（`naviduck-db`）；`get` 并入 `read` 后删除 |
| `DriverInfo.dialect` 改 Option + `database_number` 标志 | 完成 | 非 SQL 家族无方言（Redis `dialect=None`）；连接表单对 `multi_host \|\| database_number` 显示数据库输入 |
| `naviduck-redis` crate | 完成 | 独立/SSL（rustls-ring，与 mysql_async 同一 crypto provider）/SSH 隧道复用 `naviduck_db::connect`；读命令断连重试一次，写命令不重放报 outcome_unknown；lazy SELECT 切库 |
| 会话接线 | 完成 | `Sessions::open` 按 `key_value()` 取数据库列表；`run_kv`/`run_on_kv`；`driver_defaults("redis")`；`naviduck-session` 注册（第 6 个内置驱动）；picker 的 NoSql 分类自动出现 |
| 实库测试 | 完成 | docker compose 加 `redis` 服务（ACL 文件挂载）；`NAVIDUCK_REDIS_LIVE=1` 10 项通过：连接/错误密码/ACL 用户、CONFIG databases 探测、SCAN 分批与 pattern、五种键类型往返、TTL/持久化、改名删除、命令执行与 WRONGTYPE 错误码、SELECT 切库、初始数据库 |
| 键空间导航（批次 2a） | 完成 | `Selection::Key`、`Node::Key`/`Node::LoadMore`、keyspace 分页模块（SCAN 250 键/批、⌘R 重扫、连接失效）；键右键菜单打开/新建/重命名/删除；keyspace 3 项单元测试 |
| 键数据编辑器（批次 2b） | 完成 | 新 `naviduck-keyval` crate（GPUI）：按键类型渲染 String/List/Hash/Set/ZSet 值区、成员增删、TTL 设置与持久化、删除键；会话经 `new_session` 自持、`on_removed` 归还；i18n en/zh-CN；`naviduck-ui` 的 tree-sitter-sql 特性补进自身依赖（暴露的既有问题） |
| 静态检查 | 完成 | fmt/clippy（-D warnings 等价清零，含批次 1 潜伏的 clippy::field_reassign_with_default 等）/check-deps/check-i18n/check-dialect-branches/check-raw-px、全工作区测试 74 套件通过；实库测试 10 项复跑通过 |
| 命令列界面（批次 3） | 完成 | 逐行命令、引号分词、编号输入、文本表结果、错误标红；入口在键值连接右键；历史日志走驱动侧 logged |
| 截图与 headless 测试（批次 3） | 完成 | fake KV 驱动（naviduck-test-support::kv）支撑离线 UI 测试：键树/编辑器/命令面板浅深色截图 5 张目测通过；headless 编辑器测试（加载/写入往返/选择发布）；截图流程抓出并修复 keyspace 状态机 bug（首扫永不启动） |
| 验收记录 | 完成 | [pr/acceptance-redis.md](pr/acceptance-redis.md)；141-redis.md §7.2 验收清单前六项勾选，哨兵/集群等清单项随偏差后续 |

### M14 MongoDB 接入

规格与选型见 [142-mongodb.md](design/142-mongodb.md)。驱动选用官方 `mongodb` 3.9（Apache-2.0，rustls-tls + ring + dns-resolver）。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 规格与选型 | 完成 | 官方 `mongodb` 驱动选型与能力边界见 [142-mongodb.md](design/142-mongodb.md)，规格先单独提交（`d7fdd75`） |
| `Document` 能力层与驱动 | 完成 | `DriverInfo.initial_database` 标志（无产品名分支）+ `Document` 12 方法；`naviduck-mongodb` 纯 Rust 实现（URI/TLS/SSH/Extended JSON `_id`/日志记录），8 项单测通过 |
| 会话、URI 与导航树 | 完成 | `naviduck-session` 注册第 7 个驱动；`mongodb://` URI 与 `driver_defaults("mongodb")`；`naviduck-navigator` `docspace.rs`/`docops.rs` 集合浏览、新建/重命名/删除、⌘R 刷新、系统库过滤、对象选项卡与信息窗格 |
| 集合数据编辑器与命令面板 | 完成 | 新 `naviduck-doc` crate：`CollectionViewer`（网格/树/JSON 三视图、Filter/Sort、分页、文档增改删对话框）与 `DocConsole`（`show`/`db.runCommand`/`db.<coll>.*`）；i18n en/zh-CN |
| 截图与 headless 测试 | 完成 | `naviduck-test-support::doc`（`FakeDocDriver`）支撑 `naviduck-doc` headless 往返测试与 `naviduck` 快照测试；`picker` + `mongo-*` 共 8 张浅深色截图目测通过 |
| 实库与静态检查 | 完成 | 静态检查（check-raw-px/check-i18n/check-dialect-branches/check-deps/fmt/clippy）与全工作区离线测试通过；Docker `mongo:8` 实库测试 `NAVIDUCK_MONGO_LIVE=1 cargo test -p naviduck-mongodb --test live`（2 项）通过 |
| 验收记录 | 完成 | [pr/acceptance-mongodb.md](pr/acceptance-mongodb.md)；[142-mongodb.md](design/142-mongodb.md) §7.2 验收清单全部勾选 |

### M14 Microsoft SQL Server 接入

规格与选型见 [143-mssql.md](design/143-mssql.md) 和 [验收记录](pr/acceptance-mssql.md)。驱动选用纯 Rust TDS 异步驱动 `tiberius` 0.13.0（`tds80` + `rustls`）。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 规格定稿 | 完成 | [143-mssql.md](design/143-mssql.md) 独立提交（`733afec`）；覆盖边界、DriverInfo、会话/线程模型、方言能力、类型映射与偏差 D1–D7 |
| 词法与能力层 | 完成 | `Lex::MSSQL` 在 `naviduck-sql` 扫描器中支持 `GO` 批分隔行、`[bracket]` 标识符与嵌套 `/* */` 注释；新增 `DialectFeatures::top_limit`、`ExplainStyle::ShowplanText`、`savepoint_sql`/`rollback_savepoint_sql`/`release_savepoint_sql`/`drop_index_sql`、`DefinitionFamily::Mssql` |
| `naviduck-mssql` 纯 Rust crate | 完成 | `MssqlDriver`/`MssqlSession`/`MssqlDialect`/`metadata`/`words` + `locales/mssql.yml`（en/zh-CN）；连接探测 `SERVERPROPERTY` 构造会话级方言；ADO.NET 参数解析与非法认证拒绝；`ColumnData` 映射与错误码断连判定单测通过 |
| 工作区接线与图标 | 完成 | `naviduck-session` 注册第 8 个内置驱动；`Sessions::open` 默认库按 `driver_defaults` 解析；`naviduck-query`/`naviduck-schema`/`naviduck-designer`/`naviduck-db`/`naviduck-util`/`naviduck-model`/`naviduck-app-state`/`naviduck-headless` 能力接线；原创 SVG 图标 `icons/db/mssql.svg` |
| 静态检查、全量测试与截图 | 完成 | fmt/clippy（`-D warnings`）/check-deps/check-dialect-branches/check-i18n/check-raw-px 与全工作区离线测试通过；`snapshot` 输出包含 SQL Server 图标（`picker.png`）与连接表单（`form-mssql.png`）及浅深色主窗截图并通过目测 |
| 实库测试 | 完成 | `docker-compose.yml` `mssql`（SQL Server 2022），切换 `tiberius` TLS 后端为 `rustls` 修复 macOS SecureTransport 握手失败后，`NAVIDUCK_MSSQL_LIVE=1 cargo test -p naviduck-mssql --test live`（`mssql_end_to_end`）通过 |

### M7 模型和 ER 图

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-MDL-001 模型工作区与列表 | 完成 | `naviduck-er` 文档/搜索单测、`er_ui` headless UI、`command_catalog`、`m7-model-list-*`/`m7-workspace-*`/`m7-new-model-dialog-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-1.md) | 模型列表管理、`.nmodel` v1 持久化与打开/另存/外存、三种模型创建向导、详细/图标双视图、类别筛选与搜索过滤、属性栏、内部项目选项卡与脏关闭守卫 |
| F-MDL-002 图表画布 | 完成 | `naviduck-util::diagram`、`naviduck-ui` `--test diagram`、`er_ui`、`m7-diagram-editor-*`/`m7-auto-layout-dialog-light` 浅深色截图、[验收记录](pr/acceptance-m7-slice-1.md) | 缩放/平移/选择/对齐分布/网格与页面边框/吸附、Sugiyama 自动布局与参数弹窗、17 种 ER 形状面板、图层/组合/锁定/Z 序/重排连接件/剪贴板/右键菜单、10 MiB 图像放置、就地文本编辑与方言字段类型推断、244pt 概览导航条 |
| F-MDL-003 物理模型 | 完成 | `naviduck-er` 单测、`er_ui`、`m7-model-editor-*`/`m7-convert-dialog-*` 浅深色截图、[切片 1 验收](pr/acceptance-m7-slice-1.md)、[切片 3 验收](pr/acceptance-m7-slice-3.md) | 物理模型库/模式/表/视图/函数三栏设计器、维度与数据仓库表角色及右键菜单、离线 DDL 预览、删表清理图表与跨数据库方言/抽象层级转换 |
| F-MDL-004 概念与逻辑模型 | 完成 | `naviduck-er` 单测、`er_ui`、`m7-new-model-dialog-*`/`m7-convert-dialog-*` 浅深色截图、[切片 1 验收](pr/acceptance-m7-slice-1.md)、[切片 3 验收](pr/acceptance-m7-slice-3.md) | 概念/逻辑模型创建、实体/属性/关系/继承编辑与级联清理，以及概念/逻辑/物理互转向导与方言类型映射 |
| F-MDL-006 正向工程 | 完成 | `naviduck-er` 单测、`er_ui`（SQLite 与 `NAVIDUCK_LIVE=1` 三库同步部署）、`m7-export-sql-dialog-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-3.md) | 已完成导出 SQL/Script（FK 拓扑排序、CASCADE 能力开关、原子写与查询编辑器打开）及同步模型到数据库（对比/脚本编辑排序/并发基线检查/MySQL 8、MariaDB 11、PostgreSQL 16 与 SQLite 实库往返） |
| F-MDL-007 同步数据库到模型 | 完成 | `naviduck-er` 单测、`er_ui`、`NAVIDUCK_LIVE=1`（`naviduck-er` + `naviduck-schema`）、`m7-sync-compare-result-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-3.md) | 已完成从实时目录对比差异并局部应用至工作区模型（创建/修改/删除及图表引用级联清理），MySQL 8 / MariaDB 11 / PostgreSQL 16 / SQLite 实测通过 |
| F-MDL-008 比较模型工作区 | 完成 | `naviduck-er` 单测、`er_ui`、`command_catalog`、`m7-sync-compare-result-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-3.md) | 已完成跨工作区模型比对、分组/筛选、DDL 并排对比、引用脚本切换及只修改当前工作区的应用更改流程（确认且不改动参照） |
| F-MDL-009 图表导出、预览与打印 | 完成 | `naviduck-ui` `diagram` 单测、`er_ui`、`command_catalog`、`m7-diagram-dimensional-*` 浅深色截图、`diagram_spike` 导出目测、[验收记录](pr/acceptance-m7-slice-4.md) | 2× PNG/JPG、白底 SVG 与分页 PDF 离屏导出（后台编码+可取消进度+原子写）、全屏预览（隐藏全部外壳栏与边栏，`Esc` 还原）及 macOS 独占 `File/Diagram > Print…`（`NSPrintOperation`+`NSPDFImageRep`，结束后清理临时 PDF） |
| F-MDL-010 模型数据字典 | 完成 | `naviduck-er` `dictionary` 单测、`er_ui`、`m7-dictionary-editor-*`/`m7-dictionary-generate-dialog-*` 浅深色截图、HTML 目测、[验收记录](pr/acceptance-m7-slice-4.md) | 6 页签（模板/封面/目录/页眉与页脚/主体内容/纸张）持久化至 `.nmodel`、4 套内置模板、全部/子集对象范围与自包含 HTML 生成（内联 CSS、`@page`、base64 图像、可点击目录与角色徽标、时间戳/覆盖选项） |
| F-PREF-008 自动恢复（模型工作区） | 完成 | `naviduck-er` `recovery` 单测、`er_ui` 推进时钟回归、`preferences_entry`、`m7-model-recovery-dialog-*`/`m7-prefs-autorecovery-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-4.md) | 偏好设置「自动恢复」新增模型工作区间隔（15s/30s/1m/3m/5m/永不，默认 30s）；原子快照保存文档与内部选项卡/选区、`on_app_quit` flush、启动链式恢复弹窗（脏态打开且不改原 `.nmodel`）与保存/放弃保存清理 |

### M14 Oracle 驱动技术验证

分支 `m14-oracle-spike`，阶段 0 规格 [144-oracle.md](design/144-oracle.md)，基础接入规格 [145-oracle-integration.md](design/145-oracle-integration.md)。用户确认先接入可用基础能力，未解决的特性暂缓。

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 阶段 0 规格 | 完成 | 连接、目录、中文与类型、LOB、事务、分页、解释、取消及执行模型的判据先独立提交 |
| 官方 Thin 驱动实库技术验证 | 完成 | `oracledb 26.0.0-beta.6` + kiri / Oracle `23.26.4.0.0`；空库与重复运行各 16 项探针完成且清理成功（含限制确认和一项配置核对）。结论：有条件继续 Thin 路线；取消/TLS/SSH 留待后续，会话失效由基础接入按结构化错误处理，见 [验收记录](pr/acceptance-oracle-spike.md) |
| 应用驱动与界面基础接入 | 完成 | 第九个内置驱动、服务名必填/保存、能力开关、常用目录与只读 DDL、类型与共享表格提交、q/nq/PLSQL、文本解释；正式 Driver/Session/Relational 实库与解释专项通过，headless 表单/停止/设计入口及八张截图覆盖，见 [基础接入验收](pr/acceptance-oracle-integration.md) |
| 扩展能力 | 未开始 | 即时取消、TLS/SSH/wallet/TNS/SID/管理员认证、对象设计器、复杂类型/大值写回与原始时区编辑暂缓；旧服务器和其他平台另行实测，不标完成 |

### chrono → jiff（RUSTSEC-2026-0543）

| 任务 | 状态 | 验证与说明 |
| --- | --- | --- |
| 八个直接依赖 chrono 的 crate 迁移到 jiff 0.2 | 完成 | util（RFC3339 解析）、sql-log（LogEntry 时间与 QueryExec.log 渲染）、db、schema、navigator、grid（日历数学换 `civil::Date`）、query（运行/结果/历史/恢复）、session（仅声明未用，直接移除）；`chrono::DateTime<Local>` → `jiff::Zoned`，`NaiveDate` → `civil::Date`，格式化改手写字段拼接（jiff strtime 无 `%.3f` 指令）。同步修正两个从未真正跑过的测试断言：LOB 测试的 CLOB 构造（`repeat(16000)` 只有 112000 字符，`take(136000)` 从未截断）与 designer 测试对 catalog 测试遗留触发器的跨测试依赖 |
| 依赖审计 | 完成 | 当时 chrono 仅剩 gpui-base（gpui-kit 0.8.0）的传递依赖；本次 Oracle 也传递引入，审计仍通过且未新增豁免，`deny.toml` 与 `.cargo/audit.toml` 的 RUSTSEC-2026-0543 豁免保留并更新注释；全工作区 fmt/clippy/69 套件通过 |

### M4 表设计器


| 任务 | 状态 | 说明 |
| --- | --- | --- |
| 规格与开发分支 | 完成 | 从 `codex/m3-completion` 的 `4bb20ea` 创建 `codex/m4-table-designer`；规格先单独提交 |
| `naviduck-designer` 与导航入口 | 完成 | 对象工具栏新建/设计、表右键和表下元素入口；独立选项卡、关闭守卫、草稿随布局恢复；作者 review 已补对象身份、设计/数据分别复用、查看器菜单与快捷键 |
| 字段、约束、索引、选项与 SQL 预览 | 部分 | 八列字段网格、类型/长度/默认值等属性控件、结构化索引/外键/检查已完成；表达式和高级 SQL 框已接补全。三种方言选项表单和迁移已接入，存储引擎私有属性仍经高级定义编辑 |
| 迁移计划与保存 | 完成 | 三种方言及 MariaDB 实库验证；SQLite 重建先把旧表改名为 `_表_old_日期` 并留下，不删除；预览页去掉保存、改为执行；外键校验/依赖检查；外部结构变化拒绝覆盖；失败保留草稿 |
| 界面与本机检查 | 完成 | headless 编辑/预览/执行/失败恢复、条目重载重排、关闭守卫与无改动关闭；浅深色截图与第 5 节检查，详见验收记录 |
| 其余对象、安全与工具 | 完成 | 共用定义设计器、表设计器排除/触发器/分区、整表重建、用户与权限、维护、信息窗格依赖与成员、服务器监控、在库中查找。SQLite 用户认证扩展未编入发行版，面板只说明原因。见 [验收记录](pr/acceptance-m4-remainder.md) |
| 依赖审计补丁 | 完成 | `ctutils` 升至 0.4.5（RUSTSEC-2026-0385）、`tokio` 升至 1.54.1（RUSTSEC-2026-0386）；audit 与 deny 均通过，未新增忽略项 |
| 界面对齐 | 完成 | 表设计器编辑字号、连续关闭未保存选项卡、测试连接底栏、选中色、对象列表详细信息、系统对象开关、新建连接菜单、缺省主题与行底纹、关于文案、全局解锁；CI lint 修复后全工作区 clippy 与 334 项测试通过。见 [验收记录](pr/acceptance-ui-polish.md) |
| 表注释与分区回读 | 完成 | MySQL 和 MariaDB 正确区分表注释里的 `PARTITION BY` 与实际分区子句；只改注释时保留分区定义。见[验收记录](pr/acceptance-partition-comments.md) |
| PR #36 依赖审计修复 | 完成 | `rusqlite` 0.41.1 / `libsqlite3-sys` 0.39.1（RUSTSEC-2026-0459）与 `russh` 0.65.1（RUSTSEC-2026-0495）；未新增忽略项。见[验收记录](pr/acceptance-partition-comments.md) |
| PostgreSQL 重建的序列归属 | 完成 | 以系统目录中的归属为准，只迁移保留的原列所拥有的普通序列；实库验证自增状态、共享序列和归属变化冲突检查。见[验收记录](pr/acceptance-postgres-sequence-ownership.md) |

## 3. 功能状态

只列出已经开始的里程碑涉及的功能；其余功能都处于“未开始”状态。

### M1

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-APP-001 主窗口布局 | 完成 | snapshot、目测 | |
| F-APP-002 主工具栏 | 部分 | snapshot | 按钮尺寸是暂定值；除“连接”外的按钮在后续里程碑启用 |
| F-APP-003 菜单栏 | 部分 | `preferences_entry` headless UI、Linux 浅深色截图；[验收记录](pr/acceptance-cross-platform-settings.md) | macOS 保留系统菜单，Linux/Windows 增加窗口内菜单（Linux 已验，Windows 待原生验证）。菜单随对象窗格的当前选项卡切换：查询编辑器有查询和格式，表查看器有表，其余没有这两项。未实现的菜单项仍随各里程碑加入 |
| F-APP-004 状态栏 | 完成 | snapshot | |
| F-APP-005 编辑器选项卡 | 部分 | snapshot | M2 加入表查看器和 DDL 选项卡；弹出为新窗口未做 |
| F-APP-006 显示或隐藏窗格 | 完成 | 目测 | |
| F-APP-007 窗口与布局持久化 | 完成 | state 单元测试、`present_main_window_reopens_after_the_last_window_closes`、`present_main_window_targets_the_main_window_next_to_other_windows`、目测 | 关掉最后一个窗口后，点程序坞图标或「显示主窗口」按已保存布局再开主窗口；主窗口仍开着时只激活它，即使别的窗口在最前面，也不会另开一个。菜单命令在窗口自身 update 内派发，激活推迟到该 update 结束后 |
| F-APP-008 全屏与专注模式 | 部分 | | 全屏已完成；专注模式在 M2 |
| F-APP-009 浅色与深色外观 | 完成 | snapshot、theme 单元测试 | |
| F-APP-010 界面语言 | 完成 | settings 单元测试、目测 | |
| F-APP-017 日志文件 | 部分 | | 应用日志已完成；SQL 日志在 M3 |
| F-APP-018 关于与检查更新 | 完成 | update 单元测试、[验收记录](pr/acceptance-resumable-update.md) | 两个渠道都读 nightly 上的 `latest.json`（没有则试最新稳定版；`releases` 是各版本列表），不含预发布时跳过预发布和 nightly。摘要为空则拒绝安装（支持 `sha256:` 前缀与 `SHA256SUMS` 回退）。下载支持断点续传（`.part` + 原子写入 `.part.json`、`Range`/`If-Range`、302 重新解析、`206`/`200`/`416`/`403` 与断流退避重试、每 1 MiB 刷盘、文件锁与磁盘空间检查）；下载后校验 SHA-256，暂停/关闭弹窗/中断保留断点，取消或校验失败清理，已校验包跳过重下。nightly 用清单里的 `built_at` 和本构建时间严格比较，相同则已是最新。安装开始后改为不定进度，文案是挂载、复制、验证签名、替换或打开安装包。没有本机安装包时按钮是打开发布页，清单读取失败记 warn。启动检查最多每两天一次，失败不记检查时间。手动检查：没有活动窗口时用最前面的窗口；还没有发布版本单独提示。就地替换先把新包放到旁边，失败时删掉半成品再移回旧包。重新启动等当前进程退出后再打开。关于页：nightly 显示渠道和构建时间；tag 构建在编译前把 workspace 版本改成 tag |
| F-APP-019 欢迎界面 | 部分 | snapshot | 有空状态提示；首次启动引导窗口未做 |
| F-PREF-001 偏好设置窗口 | 完成 | `preferences_entry` headless UI、Linux 浅深色截图；[验收记录](pr/acceptance-cross-platform-settings.md) | 菜单或快捷键打开单例：macOS ⌘,；Linux/Windows Ctrl+,。Linux 的菜单点击、隐藏工具栏、重复打开、关闭后重开及语言切换已覆盖 |
| F-PREF-002 常规 | 完成 | settings 单元测试、theme 单元测试 | 主题（Naviduck、Default，缺省 Default）、外观、语言、自动连接、自动检查更新、包含预发布版本、显示模式下的对象、显示表下的对象、显示系统对象（缺省开，与查看菜单「显示隐藏项目」同一项）。已经写进 settings.json 的值不会被改掉 |
| F-PREF-010 高级 | 部分 | | 设置位置、主密码已完成；日志选项未做 |
| F-CONN-001 新建连接：选择类型 | 完成 | snapshot | |
| F-CONN-002 连接表单：常规 | 完成 | ui 测试、snapshot | |
| F-CONN-003 连接表单：高级 | 部分 | snapshot | 读取和写入超时只保存，到 M3 执行查询时才生效 |
| F-CONN-004 连接表单：数据库 | 完成 | 目测 | |
| F-CONN-005 连接表单：SSL | 完成 | live 测试（PostgreSQL） | 不支持 CRL（native-tls 的限制） |
| F-CONN-006 连接表单：SSH | 完成 | live 测试、代码检查 | 默认按 known_hosts 校验（首次信任），连接表单可关闭 |
| F-CONN-008 兼容性 [My] | 未开始 | | 按钮还没有接入 |
| F-CONN-009 备注 | 完成 | 目测 | |
| F-CONN-010 测试连接 | 完成 | live 测试、connection `a_locked_save_asks_for_the_master_password` | 结果在按钮行上方的通栏：测试中可取消，成功显示服务器版本，失败显示原始错误。见 [验收记录](pr/acceptance-ui-polish.md) |
| F-CONN-011 编辑、复制、删除连接 | 完成 | store 单元测试 | |
| F-CONN-012 打开、关闭连接 | 完成 | ui 测试、live 测试、tabs 测试、connection `reopen` 与 navigator `recovery_tests` | 关闭连接时关掉该连接的编辑器选项卡（含弹出窗口），不另询问；显式重新打开先确认，复用 Reopening 保留选项卡、查询文本和本地行草稿，旧事务与临时状态无法恢复。查看器与查询编辑器的草稿保留已由真实重开回归验证 |
| F-CONN-013 连接组 | 完成 | store 单元测试、navigator UI 测试 | M2 加入拖放和原地新建、重命名 |
| F-CONN-014 连接颜色 | 完成 | snapshot | |
| F-CONN-020 密码存储 | 完成 | crypto、store 单元测试、unlock UI 测试、`failed_password_save_still_uses_credentials_once`、`a_locked_save_asks_for_the_master_password` | 设计见 12-secrets.md。打开、编辑、保存、复制和修改主密码在锁定时都走同一个解锁对话框。macOS 调试构建一次读取仍可能连弹两次钥匙串框。重加密要么全部完成要么文件不动；保存密码失败提示未保存，本次连接仍使用内存凭据 |
| F-NAV-001 连接树 | 完成 | ui 测试 | M1 到数据库层级，M2 到对象层级（见下表） |
| F-NAV-003 筛选 | 部分 | | 搜索已完成；快速筛选在 M2 |
| F-NAV-006 右键菜单 | 部分 | | 连接和组的菜单已完成 |
| F-NAV-008 键盘操作 | 部分 | | 方向键、⌘R 已完成；Delete 删除未做 |
| F-INFO-001 常规 | 部分 | snapshot | 没有“共享”按钮（M2） |
| F-INFO-010 最大化与还原 | 完成 | 目测 | |

### M2

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-APP-005 编辑器选项卡 | 完成 | tabs 测试、snapshot | 对象选项卡拖走会回到最左；选项卡条滚动时它仍会跟着走（第 4 节）。偏好设置的“在新窗口中打开”见 F-PREF-003 |
| F-APP-008 全屏与专注模式 | 完成 | 目测 | 表查看器工具栏右侧和“显示”菜单切换；隐藏导航窗格和信息窗格并进入全屏 |
| F-APP-011 收藏夹 | 完成 | favorites 单元测试、tabs 测试 | 收藏夹菜单、带 ID 的收藏（⌥⇧0~9 添加、⌃⇧0~9 打开） |
| F-APP-012 启动画面 | 完成 | tabs 测试 | 选项卡右键“添加到启动画面”，偏好设置“选项卡”页管理 |
| F-APP-013 最近使用 | 完成 | tabs 测试 | “文件 > 打开最近使用”，最多 10 项 |
| F-APP-014 通过 URI 打开 | 完成 | uri 单元测试 | 按连接名称匹配，其次按主机和端口；没有“其他选项”里的手动映射 |
| F-APP-015 通过 URI 共享 | 完成 | uri 单元测试 | 信息窗格“常规”页的“共享”按钮，可隐藏主机信息 |
| F-PREF-003 选项卡 | 完成 | 目测 | 在新窗口中打开、启动画面列表 |
| F-PREF-005 记录 | 完成 | settings 单元测试、model 单元测试、目测 | 限制记录、每页记录数、自动开始事务、修改后同步、点击编辑、网格字号、行底纹（缺省无）、无主键提示。字体系族仍是默认字体；数据分析颜色在 M10（第 4 节） |
| F-CONN-015 管理连接窗口 | 完成 | ui 测试 | 搜索匹配名称、类型、主机、端口、用户名、分组并高亮。工具栏直接调用连接命令。表格超出窗口时显示横向滚动条 |
| F-CONN-016 通过 URI 新建连接 | 完成 | uri 单元测试 | 支持 mysql://、mariadb://、postgres(ql):// 和带 `type` 的 naviduck URI |
| F-CONN-019 重载 [My] | 完成 | reload 单元测试、MySQL 8.4 / MariaDB 11 实测 | 只提供两者都支持的 FLUSH 选项，见第 4 节 |
| F-CONN-021 连接配置文件 | 完成 | connection、store 单元测试、ui 测试 | 右键“切换连接配置文件”；PostgreSQL 多节点在常规页，live 测试覆盖。切换时编辑器选项卡保留并重新连上 |
| F-NAV-001 连接树（到对象层级） | 完成 | navigator 单元测试、database_refresh UI 测试、snapshot | PostgreSQL 多一层模式。打开连接后已展开的节点会重新加载；查询完成后刷新同连接已加载目录及打开的 DDL，旧请求不覆盖新缓存。目录在渲染中被读取时，树比较修订号后重绘。单击或方向键选到别的对象时回到“对象”选项卡 |
| F-NAV-002 表下元素 | 完成 | sqlite 测试、live 测试 | 字段、索引、外键、触发器。主键字段用钥匙图标。字段可右键重命名，双击打开表设计器并选中该字段 |
| F-NAV-003 筛选 | 完成 | navigator UI 测试 | 搜索与快速筛选（连接类型、活跃对象、已标星） |
| F-NAV-004 仅显示活跃对象 | 完成 | 目测 | 已打开的连接和已展开的数据库 |
| F-NAV-005 扁平连接 | 完成 | 目测 | 即“隐藏连接组” |
| F-NAV-006 右键菜单 | 完成 | 目测 | 后续里程碑的菜单项显示为禁用 |
| F-NAV-007 虚拟组 | 完成 | vgroups 单元测试 | 对象的虚拟组在连接目录的 `.vgroups.json`；连接的分组就是连接组 |
| F-NAV-008 键盘操作 | 完成 | navigator keys 测试 | M2 加入 Delete / ⌘⌫ 删除。方向键能走过表下的字段和文件夹行 |
| F-OBJ-001 对象列表视图 | 完成 | snapshot（`objects-list.png`）、目测 | 连接打开把列表清掉后，下一帧会重新请求 |
| F-OBJ-002 详细信息视图 | 完成 | snapshot（`objects.png`、`objects-dark.png`）、目测 | 可按列排序、选择列 |
| F-OBJ-004 对象工具栏 | 部分 | snapshot | 打开、删除、清空、截断已完成；设计、新建在 M4 |
| F-OBJ-005 对象组与扁平列表 | 完成 | 目测 | |
| F-OBJ-006 显示隐藏项和已删除项 | 部分 | live 测试 | 显示隐藏项目（系统库和系统模式）已完成；“已删除的项目”属于 Navicat Cloud，不实现 |
| F-OBJ-007 表概况 | 完成 | objects 单元测试 | “查看 > 显示表概况”。列表底部显示当前选中对象已有的属性，不另查目录 |
| F-OBJ-008 对象操作 | 部分 | dialect 单元测试、sqlite 测试、live 测试、DB `sessions::tests` | 删除、清空、截断、复制表、重命名已完成，生成 SQL 使用独立短期会话；断连错误提供原连接的重新打开入口。新建、设计在 M4 |
| F-INFO-001 常规 | 完成 | snapshot | 含“共享”按钮；有多个配置文件时显示当前配置文件 |
| F-INFO-002 DDL | 完成 | live 测试、snapshot | |
| F-INFO-007 字段 | 完成 | info 单元测试 | 信息窗格字段页在表查看器选中列时只显示该列，没有对应列时显示全部 |
| F-DATA-001 网格视图 | 完成 | grid UI 测试、spike（0/300 帧超 8.3ms）、snapshot、目测 | 表头排序图标与基线不同（见第 4 节） |
| F-DATA-002 表单视图 | 完成 | 目测 | 当前页逐字段编辑，上一条/下一条。单元格编辑器见 F-DATA-011 |
| F-DATA-011 单元格编辑器 | 完成 | editor 单元测试 | 网格下方的文本、十六进制、图像、网页、JSON、枚举/集合。JSON 页有语法高亮。二进制图像只预览；网页只显示源码；枚举值只来自类型字符串 |
| F-DATA-012 外键数据选择 | 完成 | metadata 单元测试、sqlite 测试 | 右键打开被引用列的值。同一列多条外键用第一条；单击写入；默认 1000 条 |
| F-DATA-003 编辑记录 | 完成 | grid UI 测试、viewer UI 测试、date 单元测试 | 离开已修改的行会提交；翻页、排序、筛选、刷新前也先提交。日期、时间、日期时间列双击打开选择器 |
| F-DATA-010 原始数据模式 | 完成 | dialect 单元测试、model 单元测试 | 字符串列显示为带引号的 SQL 字面量；之后输入的非空文本按表达式写入 |
| F-DATA-004 事务 | 完成 | live 测试、viewer UI 测试 | 偏好设置可在打开表时自动开始事务。事务里每批修改用保存点包住 |
| F-DATA-005 区域选择与复制粘贴 | 完成 | model 单元测试、grid UI 测试 | 表头点击或菜单可选中整列。拖动表头经过单元格不改选区。焦点不在网格时，右键会先聚焦再弹出菜单，菜单项才能生效。表头右键在捕获阶段停掉 DataTable 的空浮层，避免它抢走焦点 |
| F-DATA-006 筛选与排序窗格 | 完成 | filter 单元测试、`where_text_collapses_a_pasted_line_break`、`a_single_line_sql_editor_does_not_scroll` | 创建工具、文本模式、右键快速筛选。文本模式的 WHERE 和 ORDER BY 用单行 SQL 编辑器补全当前表字段、条件关键字（`AND`/`OR` 等，不含 `SELECT`）和已载入的表。括号只包住全部条件；在列表的值不含逗号 |
| F-DATA-007 查找与替换 | 部分 | model 单元测试 | 查找栏是模式下拉（查找 / 替换 / 查找列）加输入框、上一个、下一个、完成。查找框回车是下一个，替换框回车是替换当前并跳到下一个。递增搜索在模式菜单里，默认关。不跨页 |
| F-DATA-008 导航栏与分页 | 完成 | live 测试、viewer ownership 测试、query_refresh UI 测试、snapshot | 刷新按钮在加载时旋转，至少半圈；外部查询后自动更新当前页、总数及字段，保留筛选排序分页；编辑和事务阻止自动刷新并提示 |
| F-DATA-009 格式设置 | 完成 | model 单元测试、dialect 单元测试、grid UI 测试、column_widths 单元测试、viewer 投影回归 | 隐藏列、行高、冻结到此列、冻结列、解除所有冻结列、恢复默认顺序、拖拽列顺序、数字右对齐。隐藏列投影拒绝时保留菜单、列与待提交值；成功后才更新菜单。打开表按内容定列宽；拖过的列按表保存在连接目录的 `.column-widths.json`，只记下拖动过的列。列顺序和冻结只在打开的查看器里保留 |
| F-DATA-013 字段信息 | 完成 | grid 单元测试、目测 | 同一个表头单元格里显示字段名和带颜色的类型图标；右键可关。显示类型时表头 34pt，数据行保持设置的行高 |
| F-DATA-014 显示 SQL | 完成 | truncated UI 测试、snapshot、目测 | 底部栏显示最近的 SQL；批量 SQL 的换行折成空格，单行省略，悬停保留全文。预览窗口用只读 SQL 编辑器，含待提交语句；见 [验收记录](pr/acceptance-status-overflow.md) |

### M3

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-QRY-001 查询编辑器 | 完成 | query editor 测试、snapshot | 行号、折叠、括号高亮、自动换行、缩放；编辑器偏好即时生效。不自动补右括号 |
| F-QRY-002 代码补全 | 完成 | completion 单元测试（含 `a_completed_word_gains_a_space_and_a_snippet_keeps_its_text`、`a_completion_replaces_the_whole_identifier_and_keeps_space_outside_quotes`）、sqlite 测试、live 测试、outline 单元测试、`a_column_name_uses_the_property_color` | `.` 之后按数据库、表、别名给出候选；前缀、连续包含、跨字符三档排序（`mocfg` → `mount_cfgs`），命中的字符涂蓝；替换整个标识符，词末尾加一个空格，已有引号不套第二层，代码段按原文插入。字段名记到主题的 `property` 色，子句片段里的标识符同样。Tab 确认、Esc 打开；补全信息在连接目录的 `.outline/`。排序在 `naviduck-sql`，筛选文本、命令列、代码段编辑框和表设计器共用。补全浮层没有图标（偏差） |
| F-QRY-003 查找与替换 | 完成 | find 单元测试、query editor 测试 | 模式下拉里有正则表达式、大小写符合、整个字；递增搜索始终开着，到末尾不回绕。查找框回车是下一个，替换框回车是替换当前并跳到下一个 |
| F-QRY-004 SQL 格式 | 完成 | sql_format 单元测试、query editor 测试 | 缩排、注释、大小写、美化 SQL（sqlformat，记号序列不变）、简化 SQL，每条命令一步撤销 |
| F-QRY-005 剪贴板堆栈 | 完成 | format 单元测试、query editor 测试 | 10 项，⇧⌘V 连按依次替换 |
| F-QRY-006 运行 | 完成 | query editor 测试、query_refresh UI 测试、live 测试 | 运行、运行当前语句、运行已选择的、停止、遇到错误时继续；出错的语句用诊断标出。执行结束通知原连接更新，包含部分失败、取消和执行中关闭窗口；解释不通知，固定结果保留执行时快照。重连后重放最近一次成功的 `USE` / `SET search_path`。⌘R 在查询编辑器和表查看器里不落到全局刷新 |
| F-QRY-007 查询结果 | 完成 | query editor 测试、results 单元测试、truncated UI 测试、snapshot、`accepted_results_keep_their_rows_and_original_source` | 最多 20 个结果集；`-- NAME:` 命名；固定、三种位置。“保留之前的查询结果”默认关闭，打开后留下上次的结果和解释，标签上可关闭；消息和摘要仍只记这一次。结果标签右键在焦点停在编辑器时生效。已有结果时切到新页面仍显示结果；结果页上的位置按钮直接切换，不依赖焦点。查询结果右键没有快速筛选。单表且含主键的 SELECT 可编辑；待提交值或空白草稿阻止排序，保留已接受排序箭头；提交后同步按原结果来源读取，重载失败不重复写入。当前没有结果手动刷新用户入口，内部守卫不能视为已交付的交互。底部 SQL 和提交状态保持单行，悬停保留原文 |
| F-QRY-008 查询解释 | 完成 | explain 单元测试、live 测试（MySQL 8、MariaDB 11、PostgreSQL 16）、snapshot | 可视化、网格、文本、JSON、统计信息、信息；不能下载 PNG（偏差） |
| F-QRY-009 查询参数 | 完成 | query editor 测试、sql_text 单元测试 | |
| F-QRY-010 代码段 | 完成 | snippets 单元测试、info 测试、query editor 测试 | 预设片段只读；占位符 Tab 跳转 |
| F-QRY-011 保存查询 | 完成 | queries 单元测试、query editor 测试 | 无标题先问名称；外部文件；外部修改提示重新加载；对象分类“查询” |
| F-QRY-012 历史日志 | 完成 | log 单元测试、history 测试、snapshot | 仅显示错误、暂停、表头开关 |
| F-QRY-014 命令列界面 | 完成 | console 单元测试、console 测试、Unicode 列宽测试、`console_enter_confirms_completion_instead_of_running` | mysql / psql 的输出样式；输入区与查询编辑器同一套补全，菜单打开时回车不执行、方向键不翻历史。普通 SQL 完成后与查询面板共用刷新通知，关闭窗口不丢通知，未完成的输入不通知；不支持客户端命令（偏差） |
| F-INFO-004 预览 | 完成 | 目测 | |
| F-INFO-005 代码段 | 完成 | info 测试、`an_untyped_snippet_offers_no_names_and_a_typed_one_keeps_its_driver` | 标签筛选、搜索、右键菜单、拖到编辑器。编辑框按所选数据库类型补全关键字、内置函数和同类型片段名，画在主窗口遮罩上以免菜单被挡住；类型为“全部”时不补全 |
| F-INFO-006 标识符 | 完成 | info 测试 | 双击或拖动插入名称 |
| F-APP-016 自动恢复 | 完成 | recovery 单元测试、query editor 测试 | 正常退出不询问（偏差） |
| F-APP-017 日志文件（SQL 日志） | 完成 | log 单元测试 | QueryExec.log 每次启动清空 |
| F-PREF-004 编辑器 | 完成 | theme 单元测试（含 `syntax_colors_override_the_theme` 的字段色）、目测 | 语法颜色按外观分开保存，含字段色 |
| F-PREF-006 代码补全 | 完成 | 目测 | |
| F-PREF-008 自动恢复 | 完成 | 目测 | |
| F-PREF-010 高级（日志选项） | 完成 | 目测 | 应用日志的位置和级别下次启动生效 |
| F-CONN-003 连接表单：高级（读取超时生效） | 部分 | live 测试 | MySQL 读取超时生效；写入超时仍只保存，见 31 第 10 节 |

### M4

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-DSG-001 表设计器：字段 | 部分 | designer headless 测试、snapshot、table_design 测试（含 `chosen_types_use_the_spelling_the_server_prints_back`）、`expression_completion_lists_draft_columns_and_definition_lists_types`、`an_unedited_definition_and_check_keep_their_line_breaks` | 八列字段网格与下方属性区；类型菜单使用该库回读的拼写，整数类型不编辑长度；长度/小数点/不是 null/主键/MySQL 注释及默认值、排序规则、字符集、无符号、零填充、ON UPDATE、自动递增、PG identity 模式和生成表达式控件。默认值、生成表达式、ON UPDATE 按草稿字段名和条件关键字补全，字段定义用整份关键字并另列类型名。拖放、完整方言属性和运行态尺寸对照未完成 |
| F-DSG-002 表设计器：索引 | 部分 | 三服务端与 SQLite 实库、snapshot | 结构化索引列表、字段选择、方法、唯一、注释/部分索引条件表单；MySQL KEY 同页编辑；复杂索引属性保留到高级页 |
| F-DSG-003 表设计器：外键 | 部分 | 三服务端实库、SQLite 级联 UI/外键校验/回滚测试、浅深色截图 | 独立外键列表及结构化表单；引用模式/表/字段从连接元数据级联选择，支持按序多字段、自引用草稿、异步过期隔离与失败重试；刷新图标至少转半圈；类型/唯一键兼容性由执行检查，完整方言属性待做 |
| F-DSG-004 唯一与检查 | 部分 | SQL 计划测试、三服务端与 SQLite 实库、`an_unedited_definition_and_check_keep_their_line_breaks` | 检查名称与表达式表单、索引唯一开关；MySQL 移除部分 CHECK 明确拒绝；唯一约束有单独定义并保留，完整方言属性待做 |
| F-DSG-007 表设计器：选项 | 部分 | 选项单元测试、三服务端与 SQLite 实库、designer UI、浅深色截图 | MySQL 23 项常用选项；PG 拥有者/表空间/继承/存储参数/UNLOGGED，含事务修改与并发检测；SQLite STRICT、WITHOUT ROWID（含已有表，预览写明隐式 rowid 会丢掉）。引擎私有属性经高级定义保留，未知参数变更明确拒绝 |
| F-DSG-009 注释与 SQL 预览 | 完成 | designer headless（含预览页放弃修改后立即清掉 SQL）、PG 实库、浅深色 snapshot、注释计划测试、MySQL/MariaDB 实库 `live_table_options_and_dialect_attributes` | 表/字段注释与只读 SQL 预览；MySQL/MariaDB 的表注释可以包含 `PARTITION BY`；PG 支持已有注释读取、修改、清空、重命名跟随、复制、旧草稿迁移、失败回滚和外部变化检查；SQLite 无数据库注释语法 |
| F-DSG-010 表设计器：保存 | 完成 | table_design 实库、designer headless、tabs 测试、`postgres_column_reorder_rebuilds_without_cascade`、`postgres_rebuild_keeps_constraint_names_and_serial_defaults`、`live_postgres_reorder_preserves_sequence_ownership_and_defaults`、`postgres_identity_can_be_added_and_sequence_options_stay_fixed`、`sqlite_rebuild_keeps_generated_columns_and_combines_renames`、`sqlite_rename_with_a_trigger_edit_keeps_the_other_trigger`、`sqlite_rename_and_trigger_edit_keeps_update_of_and_the_view`、`sqlite_strict_rebuild_preserves_data_and_converts_without_rowid`、`live_type_names_round_trip_from_the_server` | 新建/差异迁移、先预览后执行、失败保留草稿、目录与补全刷新。PostgreSQL 现有列重排、identity 添加/删除/模式切换、SQLite 生成列、已有表 WITHOUT ROWID 和合并重命名走事务内整表重建。命名主键/唯一/排除先用临时名，保留列的普通序列按系统目录确认的归属转移，完整默认表达式保留；引用其他列或其他表的序列不改归属。序列的 start/increment 不能改。未知选项、删除仍被依赖的字段、附加库上的表重建仍拒绝 |
| F-DSG-005 排除约束 | 完成 | `exclude` SQL 计划测试 | PostgreSQL 排除约束可添加、修改、删除并预览 |
| F-DSG-006 触发器 | 完成 | 表设计计划测试 | 三种库可编辑触发器文本；SQLite 只改触发器时不重建整表。PostgreSQL/MySQL 打开已有表时读取触发器定义，列重排重建会按原文建回。表单仍是自由文本，事件固定为 `FOR EACH ROW` |
| F-DSG-008 分区 | 完成 | 表设计计划测试、`mysql_partition_keeps_the_partition_name`、`partition_clause_ignores_table_comment_text`、MySQL/MariaDB 实库 `live_table_options_and_dialect_attributes` | MySQL 可改分区，填写的分区名写入 `PARTITION` 子句；回读 `SHOW CREATE TABLE` 时识别版本注释包装。PostgreSQL 已有表不能改分区方式，已有子分区不加载 |
| F-DSG-011 视图设计器 | 完成 | `definition_plans_cover_each_object_kind` | 定义、MySQL 算法/安全性/检查选项、SQL 预览、预览数据。已有视图仍按整段 DDL 打开。新建后再次保存时，外部变更守卫比较服务器 DDL，不拿编辑器正文去比。查询创建工具在 M7，面板里不出现 |
| F-DSG-012 实体化视图 | 完成 | 同上、`refresh_materialized_view` | 新建、SQL 预览、刷新、预览数据 |
| F-DSG-013 函数与过程 | 完成 | 同上 | 新建、SQL 预览、带参数时先询问再运行 |
| F-DSG-014 事件 | 完成 | 同上 | 名称、计划、定义；计划必须是一条语句 |
| F-DSG-015 数据库与模式 | 完成 | 同上 | 新建和编辑。已有库不能改字符集；删除数据库的菜单项仍禁用 |
| F-DSG-016 附加数据库 | 完成 | 同上 | 附加、分离、查看 sqlite_master。不能分离 main |
| F-DSG-017 表空间 | 完成 | 同上 | 新建；已有表空间不能改位置 |
| F-DSG-018 PostgreSQL 其他对象 | 完成 | 同上 | 类型、域、序列、扩展、外部服务器、聚合、转换、运算符、排序规则。计划测试覆盖每种语句 |
| F-DSG-019 MySQL 其他对象 | 完成 | 同上、`lists_kind` | MariaDB 10.3+ 显示序列；MySQL 不显示 |
| F-OBJ-009 维护 | 完成 | `security_statements_cover_each_product` | 表和数据库菜单打开维护面板，先显示语句再执行。SQLite 只对 main 做 VACUUM |
| F-INFO-003 使用与被使用 | 完成 | `relation_plan` | 信息窗格页。PostgreSQL 用 pg_depend；MySQL 只用外键目录；SQLite 在 sqlite_master 里按名字匹配 |
| F-INFO-008 成员、成员属于、权限 | 完成 | 同上 | 信息窗格页，只读。SQLite 显示缺少用户认证扩展，不执行 SQL |
| F-SEC-001 MySQL 用户 | 部分 | `security_statements_cover_each_product` | 工具栏打开用户列表；双击进入设计器（常规、高级、成员属于、成员、服务器权限、对象权限、SQL 预览）。密码不回读，预览里显示为 `***`。实库创建仍未跑 |
| F-SEC-002 MySQL 角色 | 完成 | 同上 | 角色走 CREATE ROLE，不带主机 |
| F-SEC-003 PostgreSQL 用户、角色、组 | 完成 | 同上 | 组是 NOLOGIN。可改登录、超级用户、建库、建角色、继承、复制、连接限制和有效期 |
| F-SEC-004 权限管理员 | 完成 | 同上 | 以对象为中心授予或撤销。SQLite 不提供，面板说明原因 |
| F-SEC-005 SQLite 用户 | 部分 | 同上 | 发行版没有用户认证扩展。面板说明原因，不执行 SQL |
| F-TOOL-001 服务器监控 | 完成 | 同上 | 进程、变量、状态，当前页有选中态，自动刷新走当前页。PostgreSQL 结束进程用 `pg_cancel_backend`，变量页只读。移到新窗口不停止刷新。SQLite 不提供 |
| F-TOOL-002 在库中查找 | 完成 | 同上 | ⇧⌘F。包含、全字、前缀、正则和区分大小写。非法正则在查找时报告，不发给服务器。SQLite 正则在计划阶段拒绝；MySQL 区分大小写的 LIKE 用 `LIKE BINARY`，正则在模式前加 `(?-i)`。结果仍是文本，不能双击。数据搜索每个对象最多 100 行 |

### M5 插件体系（切片 1–4）

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-PLUG-001 插件加载 | 完成 | `naviduck-plugin` manifest 单测、`plugins` headless UI | `<config_dir>/plugins/*/` 只读发现（默认停用、零 JS 执行），严格校验 `gpui-shell.json` 未知字段 / `shell-version` 与 `naviduck.json` `api == 1` / 路径逃逸 / 重名 ID；单个插件错误完全隔离 |
| F-PLUG-002 能力授权 | 完成 | `naviduck-plugin` 权限交集单测、`plugins` headless UI、`plugin-auth-dialog-*` 浅深色截图、[验收记录](pr/acceptance-m5-slice-1.md) | 首次启用或 manifest 哈希变化时弹窗分栏展示 `gpui-shell` 系统能力与 `naviduck` 领域权限（含本地未签名风险提示），支持逐项取消、查看/修改后重载、一键撤销；`plugins.json` v1 持久化与迁移 |
| F-PLUG-003 命令与菜单 | 完成 | `naviduck-app-state` 注册表单测、`naviduck-plugin` 快捷键与 `slice2_apis`、`plugins`/`plugins_slice2` headless UI、`command-palette-plugin-*` 浅深色截图、[验收记录](pr/acceptance-m5-slice-2.md) | 已完成命令面板、快捷键冲突拒绝、`RunPluginCommand` 事件循环，以及主菜单插件锚点（File/Edit/View/Tools）、网格/查询/导航器右键菜单（`grid.context`/`query.context`/`navigator.*`）、`when` 上下文谓词（`has_connection`/`has_selection`/`has_editor`/`has_grid`）与语言切换实时刷新 |
| F-PLUG-004 导入导出格式 | 完成 | `naviduck-plugin` `slice2_apis` 集成测试、`naviduck-transfer` `dialogs`、`m5-plugin-format-options-*`/`m5-unavailable-format-*` 浅深色截图、[验收记录](pr/acceptance-m5-slice-2.md) | `PluginTransferFormat`/`PluginStreamExporter` 跨线程有界流桥接 M6 `FormatRegistry`，支持结果集导出/导出向导/导入向导（含 `options_schema` 渲染）、Rust 侧采样/流式读取、中途 `CancelFlag` 取消、停用 `unregister_source` 清理与格式 `api_version` 不兼容拦截 |
| F-PLUG-005 单元格格式化器 | 完成 | `naviduck-app-state` 单测、`naviduck-grid` `grid` 集成、`naviduck` `plugins_slice3`、`m5-cell-formatters-*` 浅深色截图、10 万行 `spike` 基准、[验收记录](pr/acceptance-m5-slice-3.md) | `CellFormatterRegistry` 预编译 `types`/`column`/`value` 规则，支持 `unix_timestamp`/`json_pretty`/`enum_map`/`number`/`template`/`color`（仅限语义颜色 token），无效规则跳过告警、`Raw Data` 自动旁路且复制/编辑始终保持原始值 |
| F-PLUG-006 JS 驱动 | 完成 | `naviduck-plugin` manifest 单测与 `slice4_drivers`、`naviduck-ui` `assets`、`naviduck` `plugins_slice4`、`m5-js-driver-*` 浅深色截图、[验收记录](pr/acceptance-m5-slice-4.md) | `DriverInfo::icon` 升级 `Cow<'static, str>` 与默认字段、`plugin-asset://` 安全图标资产与 `embedded_image`、`JsDriver`/`JsSession`/`JsDialect`（目录八方法、分块结果、取消与 `outcome_unknown`）、严格凭据隔离及停用前先 `Sessions::close` 后关 VM |
| F-PLUG-007 Dock 面板 | 完成 | `naviduck-plugin` `coexistence_verify` 与 `slice3_panels`、`naviduck` `plugins_slice3`、`m5-plugin-panel-*`/`m5-plugin-panel-placeholder-*` 浅深色截图、[验收记录](pr/acceptance-m5-slice-3.md) | `PanelRegistry`（`plugin:<plugin_id>/<panel_id>`）+ `PluginPanel` 直接包装 `ScriptView`（无嵌套 `ShellRoot`），支持左/右/下/中停靠、弹出独立窗口与布局恢复、双语恢复占位页、启用实时水合及停用先视图后 VM 清理 |
| F-PLUG-008 插件管理 | 完成 | `plugins` headless UI、`preferences-plugins-*` 浅深色截图 | 偏好设置新增「插件」页：名称、版本、状态徽章、授权摘要、错误/快捷键告警展示，支持启用、停用、重载、查看/修改/撤销授权，重开偏好设置不重复加载；macOS 关掉最后一个主窗口暂停、重开恢复，退出应用统一释放运行时 |

### M6 导入与导出（批次 A / B / C）

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-QRY-015 运行 SQL 文件 | 完成 | `naviduck-sql` 流式切分单测、`naviduck-transfer` 编解码与执行单测、`dialogs` headless UI、`m6-run-sql-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-a.md)、[三库脚本、51 MiB SQL 基准](pr/acceptance-m6-live.md) | 已完成 BOM/严格字符解码、`ScriptSplitter` 流式切分、取消句柄与标志位、遇错继续、`AUTOCOMMIT=0`（含 PostgreSQL `SAVEPOINT` 隔离）、`outcome_unknown` 不重放、连接关闭中断与 Navigator 右键/文件拖放入口；三库遇错继续、停止后回滚与断连中止实测通过 |
| F-IO-003 导出结果集 | 完成 | `naviduck-transfer` 8 格式编解码、`fixtures_import` 往返与原子写单测、`dialogs` headless UI、`m6-export-result-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-c.md) | 表查看器（菜单选择「导出当前结果…」/「导出向导…」）与查询结果网格支持当前结果/矩形选区导出为全部 8 种内置格式（`csv`/`txt`/`xlsx`/`json`/`xml`/`html`/`markdown`/`sql`）；`.xlsx` 自动禁用编码选择器；覆盖确认与同目录临时文件原子写生效；SQLite `(BLOB) N bytes` 占位单元格提示；NoSQL 网格隐藏 SQL 格式 |
| F-IO-004 插件格式 | 完成 | `naviduck-app-state` 注册表单测、`naviduck-plugin::slice2_apis`、`naviduck-transfer::dialogs`、`m5-plugin-format-options-*`/`m5-unavailable-format-*` 浅深色截图、`scripts/check-deps.sh` | `FormatRegistry`、`FormatMeta::api_version`、`TransferFormat::options_schema` 与自定义选项 UI、保存向导配置缺失格式拦截（错误提示、禁用开始且不回退/不覆写原配置）及 `naviduck-plugin` 流式格式桥接全链路已落地 |
| F-QRY-016 转储 SQL 文件 | 完成 | 6 驱动 `read_export_batch` 实现与 SQLite/PG 单测、`naviduck-transfer` SQLite 转储→回放往返回归、`fixtures_import` DM8/MSSQL/Oracle 能力测试、`dialogs` headless UI、`m6-dump-sql-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-b.md)、[三库空库回放](pr/acceptance-m6-live.md) | 外键拓扑序、无损 BLOB/精确数值、方言 prologue/epilogue/`DELIMITER`/`GO`/`/`、不支持对象显式跳过日志、原子写与完成后在查询编辑器/外部编辑器/Finder 打开均已落地；MySQL/MariaDB 保留空 BLOB，PostgreSQL 在数据后恢复外键以支持循环引用 |
| F-CONN-017 导出与导入连接 | 完成 | `naviduck-transfer::conn_bundle` 单测、`fixtures_import`、`dialogs` headless UI（含主密码解锁、空口令明文二次确认、冲突替换与已开连接重连提示）、`m6-export-conn-*`/`m6-import-conflict-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-b.md) | `.ndconn.json` v1、保留 `profiles + active` 与祖先组层级、Argon2id + XChaCha20-Poly1305 口令加密、组环/高版本/损坏拒绝、ID 重映射、全 profile 重加密与原子落盘 |
| F-CONN-018 导入 Navicat `.ncx` | 完成 | `naviduck-transfer::ncx` 单测（含 OpenSSL 交叉验证）、脱敏 `sample_v12.ncx`/`corrupted.ncx` fixture 回归、`dialogs` headless UI 坏密文守卫测试、`m6-import-conn-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-b.md) | 支持 Ver 1.1 Blowfish / Ver 1.2 AES-128-CBC 与可选口令解密、嵌套组/多配置/SSH/SSL 映射、未知驱动拒绝与坏密文显式弹窗选择（清空导入/跳过，绝不静默丢凭据）；本地 `reference/` 无现成 `.ncx` 样本，个别版本分组变体标注待实测 |
| F-IO-002 导出向导 | 完成 | `naviduck-transfer` 编解码与流式导出单测、`fixtures_import` 8 格式往返与 10 万行 CSV/XLSX 基准、`dialogs` headless UI（含 `800×500` 窄窗、查询跳过第 3 步与配置文件读写）、`m6-export-wizard-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-c.md)、[三库 10 万行 CSV 逐字节往返与 SQLite 导出向导 CSV/XLSX 帧耗时、峰值内存](pr/acceptance-m6-live.md) | 五步导出向导（`720×620`）覆盖全部 8 种内置格式、表/视图/已保存查询（排除无标题查询，全为查询时自动跳过第 3 步）、无损 `read_export_batch` + `constant_memory` 流式 `.xlsx`、批边界暂停/恢复不占库锁、时间戳与同文件多对象、`.transfer/export/<name>.json` 配置文件及「文件」菜单/导航器/对象栏/表查看器/命令面板入口；分页导出在批边界停止后保留原文件 |
| F-IO-001 导入向导 | 完成 | `naviduck-transfer::pipeline` 类型推导/智能匹配/SQLite 6 模式回归、`naviduck-sql` Dialect import SQL 测试、`dialogs` 8 步 UI（含嵌套 XML 告警、`441×222` 高级选项、`DatabaseChanged` 联动刷新）、`m6-import-wizard-*`/`m6-import-wizard-adv-*` 浅深色截图、[验收记录](pr/acceptance-m6-batch-c.md)、[三库六模式与 10 万行 CSV](pr/acceptance-m6-live.md) | 八步导入向导（`754×506` + `441×222` 高级弹窗）覆盖 CSV/TXT/XLSX/JSON/XML、交互式固定宽度标尺/分隔符、XML 嵌套告警、实时日期预览、1000 行类型推导与智能匹配、20 行预览、`is_new` 建表、全部 6 种导入模式（`Append`/`Update`/`AppendOrUpdate`/`AppendWithoutUpdate`/`Delete`/`Copy`，MySQL/PG/SQLite 走原生批量 DDL/Upsert，其他方言走 `KeyProbe` 回退，无主键禁用键匹配模式）、`WorkspaceEvent::DatabaseChanged`、外部文件拖放与导航器/对象栏/表查看器入口；有界分批读取，Copy 中止及源读取失败时回滚表内写入 |

### M7 模型和 ER 图

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-MDL-001 模型工作区与列表 | 完成 | `naviduck-er` 文档/搜索单测、`er_ui` headless UI、`command_catalog`、`m7-model-list-*`/`m7-workspace-*`/`m7-new-model-dialog-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-1.md) | 模型列表管理、`.nmodel` v1 持久化与打开/另存/外存、三种模型创建向导、详细/图标双视图、类别筛选与搜索过滤、属性栏、内部项目选项卡与脏关闭守卫 |
| F-MDL-002 图表画布 | 完成 | `naviduck-util::diagram`、`naviduck-ui` `--test diagram`、`er_ui`、`m7-diagram-editor-*`/`m7-auto-layout-dialog-light` 浅深色截图、[验收记录](pr/acceptance-m7-slice-1.md) | 缩放/平移/选择/对齐分布/网格与页面边框/吸附、Sugiyama 自动布局与参数弹窗、17 种 ER 形状面板、图层/组合/锁定/Z 序/重排连接件/剪贴板/右键菜单、10 MiB 图像放置、就地文本编辑与方言字段类型推断、244pt 概览导航条 |
| F-MDL-003 物理模型 | 完成 | `naviduck-er` 单测、`er_ui`、`m7-model-editor-*`/`m7-convert-dialog-*` 浅深色截图、[切片 1 验收](pr/acceptance-m7-slice-1.md)、[切片 3 验收](pr/acceptance-m7-slice-3.md) | 物理模型库/模式/表/视图/函数三栏设计器、维度与数据仓库表角色及右键菜单、离线 DDL 预览、删表清理图表与跨数据库方言/抽象层级转换 |
| F-MDL-004 概念与逻辑模型 | 完成 | `naviduck-er` 单测、`er_ui`、`m7-new-model-dialog-*`/`m7-convert-dialog-*` 浅深色截图、[切片 1 验收](pr/acceptance-m7-slice-1.md)、[切片 3 验收](pr/acceptance-m7-slice-3.md) | 概念/逻辑模型创建、实体/属性/关系/继承编辑与级联清理，以及概念/逻辑/物理互转向导与方言类型映射 |
| F-MDL-006 正向工程 | 完成 | `naviduck-er` 单测、`er_ui`（SQLite 与 `NAVIDUCK_LIVE=1` 三库同步部署）、`m7-export-sql-dialog-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-3.md) | 已完成导出 SQL/Script（FK 拓扑排序、CASCADE 能力开关、原子写与查询编辑器打开）及同步模型到数据库（对比/脚本编辑排序/并发基线检查/MySQL 8、MariaDB 11、PostgreSQL 16 与 SQLite 实库往返） |
| F-MDL-007 同步数据库到模型 | 完成 | `naviduck-er` 单测、`er_ui`、`NAVIDUCK_LIVE=1`（`naviduck-er` + `naviduck-schema`）、`m7-sync-compare-result-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-3.md) | 已完成从实时目录对比差异并局部应用至工作区模型（创建/修改/删除及图表引用级联清理），MySQL 8 / MariaDB 11 / PostgreSQL 16 / SQLite 实测通过 |
| F-MDL-008 比较模型工作区 | 完成 | `naviduck-er` 单测、`er_ui`、`command_catalog`、`m7-sync-compare-result-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-3.md) | 已完成跨工作区模型比对、分组/筛选、DDL 并排对比、引用脚本切换及只修改当前工作区的应用更改流程（确认且不改动参照） |
| F-MDL-009 图表导出、预览与打印 | 完成 | `naviduck-ui` `diagram` 单测、`er_ui`、`command_catalog`、`m7-diagram-dimensional-*` 浅深色截图、`diagram_spike` 导出目测、[验收记录](pr/acceptance-m7-slice-4.md) | 2× PNG/JPG、白底 SVG 与分页 PDF 离屏导出（后台编码+可取消进度+原子写）、全屏预览（隐藏全部外壳栏与边栏，`Esc` 还原）及 macOS 独占 `File/Diagram > Print…`（`NSPrintOperation`+`NSPDFImageRep`，结束后清理临时 PDF） |
| F-MDL-010 模型数据字典 | 完成 | `naviduck-er` `dictionary` 单测、`er_ui`、`m7-dictionary-editor-*`/`m7-dictionary-generate-dialog-*` 浅深色截图、HTML 目测、[验收记录](pr/acceptance-m7-slice-4.md) | 6 页签（模板/封面/目录/页眉与页脚/主体内容/纸张）持久化至 `.nmodel`、4 套内置模板、全部/子集对象范围与自包含 HTML 生成（内联 CSS、`@page`、base64 图像、可点击目录与角色徽标、时间戳/覆盖选项） |
| F-PREF-008 自动恢复（模型工作区） | 完成 | `naviduck-er` `recovery` 单测、`er_ui` 推进时钟回归、`preferences_entry`、`m7-model-recovery-dialog-*`/`m7-prefs-autorecovery-*` 浅深色截图、[验收记录](pr/acceptance-m7-slice-4.md) | 偏好设置「自动恢复」新增模型工作区间隔（15s/30s/1m/3m/5m/永不，默认 30s）；原子快照保存文档与内部选项卡/选区、`on_app_quit` flush、启动链式恢复弹窗（脏态打开且不改原 `.nmodel`）与保存/放弃保存清理 |
| F-QRY-013 查询创建工具 | 完成 | PR1/PR2/PR3 单测与 headless UI、SQLite 生成 SQL 实库执行测试、CI `Integration` 在 PR #68 及 `main` `58870c9` 的 MySQL/MariaDB/PG `NAVIDUCK_LIVE` 实库测试通过、浅深色截图、[PR3 验收记录](pr/acceptance-m7-query-builder-pr3.md) | 三片均已实现并合入 `main`（规格行为验收清单 6 项已勾选）；非主键索引列标记等小项偏差见 PR3 验收记录 |
| F-XFER-001 数据传输 | 完成 | `naviduck-util::type_map`、`naviduck-sql`、`naviduck-transfer --lib`（46 项）、`--test live`（5 项 SQLite 实库及回放）、`--test xfer_windows`（2 项 headless UI）、`command_catalog`、`m8-data-transfer-*` 浅深色截图、[批次 A 验收记录](pr/acceptance-m8-batch-a.md) | 批次 A 交付（`80-data-transfer-sync.md`）：三步独立窗口（`816×690`），源/目标连接或 SQL 文件、跨数据库类型映射、自定义字段/记录集/记录集生成器/SQL 预览/视图传输为表、高级选项弹窗与危险确认、配置文件 v1 与快捷键 `⇧⌘T`。三库 `NAVIDUCK_LIVE=1` 用例已写入 `tests/live/data_transfer.rs`，因本机无 Docker 守护进程留待 CI `Integration` 验证；`cargo-deny`/`cargo-audit` 本机未安装 |
| F-XFER-002 数据同步 | 完成 | `value_cmp`/`data_sync` 逻辑单测（52 passed）、`naviduck-transfer --test live`（6 passed 含 SQLite 实库）、10 万行 `m8_spike` 基准、`data_sync_ui` headless UI 测试、`m8-data-sync-*` 6 张浅深色截图、`command_catalog` 入口测试、[验收记录](pr/acceptance-m8-batch-b.md)；三库 `NAVIDUCK_LIVE=1` 与 PG 保存点集成用例已写入 `tests/live/data_sync.rs` 待 CI | 四步独立窗口、插入/删除/更新选项、表/键/字段映射、「比较 & 预览」与「比较 & 部署」、有界内存键探测比较、六档行过滤与差异高亮/辅助查看器、部署脚本排序编辑/部署选项/执行日志与配置文件；多库实测留待 CI 执行 |
| F-XFER-003 结构同步 | 完成 | `naviduck-util::text_diff`、`naviduck-sql` 增量单测、`naviduck-schema::schema_diff` 单测、`naviduck-transfer --lib`（53 项）与 `--test live`（SQLite 往返及仅改触发器不重建整表）、`structure_sync_ui` headless UI、`m8-structure-sync-*` 6 张浅深色截图目测、[验收记录](pr/acceptance-m8-batch-c.md)；三库 `NAVIDUCK_LIVE=1` 用例已写入 `tests/live/structure_sync.rs` 待 CI | 批次 C 交付（`80-data-transfer-sync.md`）：三步独立窗口、21 项布尔比较选项与标识符大小写、实时快照差异与归一化 DDL 对比、操作/类型分组树、并排对齐 DDL Diff、目标基线检查与配置文件 `structure-sync`；核心四库（含 SQLite 重建引擎）支持，Oracle 因 `table_designer=false` 禁用 |
| F-XFER-004 数据迁移工具 | 完成 | `command_catalog`（157 macOS / 156 非 macOS）、`structure_sync_ui` 七项 Action 构造验证与主/右键菜单接线、[验收记录](pr/acceptance-m8-batch-c.md) | 覆盖全部 7 项迁移工具入口：导入向导、导出向导、转储 SQL 文件、运行 SQL 文件（M6）+ 数据传输、数据同步、结构同步（M8）；Oracle 因 `table_designer=false` 禁用结构同步入口 |
| F-TOOL-004 数据字典 | 完成 | `naviduck-util::format`（49 项）、`naviduck-schema::dictionary`（53 项）、`naviduck-er`（23 项 + `er_ui`）、`naviduck-transfer`（57 项 + `live` 8 项 + `data_dictionary_ui` + `m8_spike` 200×30 806ms）、`command_catalog`（158 macOS / 157 非 macOS）、`m8-dictionary-*` 与 `m7-dictionary-*` 浅深色截图目测、[验收记录](pr/acceptance-m8-batch-d.md)；三库 `NAVIDUCK_LIVE=1` 已挂入 `tests/live/data_dictionary.rs` 待 CI | 批次 D 交付（`81-data-dictionary.md`）：下沉 `naviduck-schema::dictionary` 共享引擎（M7 `.nmodel` 完全兼容）；五步独立窗口（多连接/库/模式范围、对象勾选与排序、4 套模板预设、5 段布局与纯 GPUI 样张预览、路径/时间戳/覆盖保护与生成日志）；支持实时读取与 `table_designer=false` 列降级回退、Profile v1 `data-dictionary` 及主菜单/命令面板/导航树右键预填入口 |
| F-TOOL-003 模式分析 | 未开始 | — | 经核对 `schema_analysis.html` 与 nib **仅适用于 MongoDB**（集合/视图样本文档类型与分布分析，`.nsatmongodb`），原误排入 M8，2026-12-24 经用户确认移出至 `M14 后续（MongoDB 专项）`，已同步改 `01-feature-inventory.md` |

### M9 备份与自动运行

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-PREF-009 环境 | 完成 | `naviduck-drivers`/`naviduck-transfer-core`/`naviduck-app-state`/`naviduck-headless` 单测、`preferences_entry` UI 测试、`m9-prefs-environment-{light,dark}.png` 截图、[验收记录](pr/acceptance-m9-batch-a.md) | 抽离零 GPUI 的 `naviduck-drivers` 与 `naviduck-transfer-core` 供 CLI/headless 复用；落地 `Preferences > Environment`（全部路径字段、选择/清除与存在性指示、持久化至 `settings.json`）及 `External Editor` 接入查询（`OpenQueryExternally`）、转储 SQL（`dump-open-external`）与提取 SQL（`extract-open-external`），无效路径提示错误并安全回退 |
| F-AUTO-001 备份（`.ndbak`） | 完成 | `naviduck-automation-core`（4 lib + 2 live）、`naviduck-model`（33 项）、`naviduck-navigator`（28 lib + 5 集成）、`naviduck-automation` UI 测试、`naviduck-headless`、`m9-backup-{general,advanced}-{light,dark}.png`、[验收记录](pr/acceptance-m9-batch-b.md) | `.ndbak` v1 归档（可选 gzip、Argon2id + XChaCha20-Poly1305、SHA-256 校验、原子写入/取消不覆写）；备份窗口（`754×561` 四页、全选/子集、互斥锁表与单事务、Profile v1）；自动刷新 `ObjectKind::Backup` |
| F-AUTO-002 还原备份 | 完成 | `naviduck-automation-core`（SQLite 往返、加密解锁与 `outcome_unknown` 保护）、`naviduck-automation` UI 测试、`m9-restore-advanced-{light,dark}.png`、[验收记录](pr/acceptance-m9-batch-b.md)；三库 `NAVIDUCK_LIVE=1` 已接入 `integration.yml` 待 CI | 还原窗口（`754×561`）：明文头读取、加密弹窗解锁、部分对象筛选、17 项还原选项、PG 保存点、破坏性覆盖二次确认与断连安全停止不重放；`ObjectKind::Backup` 双击/右键默认入口 |
| F-AUTO-003 备份配置文件 | 完成 | `naviduck-model` `TransferProfile::Backup`、`naviduck-transfer-core` `ProfileSubdir::Backup` 往返、`naviduck-automation` UI 回归、[验收记录](pr/acceptance-m9-batch-b.md) | 支持备份窗口底部保存、另存为与加载配置文件，持久化选定对象、`BackupOptions` 与压缩/注释选项（不落盘加密密码），按连接目录隔离存储 |
| F-QRY-017 提取 SQL | 完成 | `naviduck-automation-core::extract_sql`、`naviduck-automation` UI 测试、`naviduck-headless`、`command_catalog`、`m9-extract-sql-{light,dark}.png`、[验收记录](pr/acceptance-m9-batch-b.md) | 完全离线从 `.ndbak`（含加密归档解锁）提取完整或选定对象 SQL 并原子写出 `.sql`，支持「在查询编辑器中打开」「使用外部编辑器打开」与「在 Finder 中显示」 |
| F-TOOL-006 数据生成 | 完成 | `naviduck-automation-core::datagen`（7 项单测 + SQLite 实库 + 10 万行 `m9_spike` 1.09s）、`naviduck-transfer-core` 配置文件往返、`data_generation_ui` headless UI、`command_catalog`、`m9-datagen-*-{light,dark}.png`（12 张）、[验收记录](pr/acceptance-m9-batch-c.md)；三库 `NAVIDUCK_LIVE=1` 用例已接入 `tests/live.rs` 待 CI | 三步独立向导（`816×690`，最小 `655×532`）、43 类确定性生成器、列自动匹配与 `VARCHAR(N)`/整数域夹紧、自增/标识/计算列默认不勾选、`NULL %` 与唯一性校检、外键拓扑排序与采样、`Options`（`590×600`）/`Table Generation Order`（`480×270`）/`SQL Preview`（`600×400`）、预览 `Regenerate` 与 `ProfileSubdir::DataGeneration` |
| F-DATA-015 生成数据入口 | 完成 | `naviduck-grid` `generate_data_toolbar_button_is_enabled_for_table_and_disabled_for_view`、`naviduck-navigator` 菜单接线、[验收记录](pr/acceptance-m9-batch-c.md) | 表查看器工具栏 `export` 后新增「生成数据」按钮（仅 `ObjectKind::Table` 且会话空闲时启用，视图禁用），点击派发 `OpenDataGeneration` 预填目标并直达步骤 2 |
| F-AUTO-004 批处理作业 | 完成 | `naviduck-model::automation`、`naviduck-automation-core::batch/smtp`（18 lib + 4 live）、`naviduck-automation --test automation_ui`、`command_catalog`（165/164）、`m9-batch-{list,designer,params}-{light,dark}.png`、[验收记录](pr/acceptance-m9-batch-d.md) | `BatchJobListPanel` 与 `BatchJobEditorPanel`（`224pt` 上表 + `175pt` 分类/可用作业/`264pt` 摘要、拖放/双击添删改序、缺失引用警告、执行日志与未保存保护），支持 9 类任务顺序执行、`Continue on error`、`Attach to Email` 与 `AutomationParamDialog`（`662×455`、`lettre` + `rustls`） |
| F-AUTO-005 任务计划与无头执行 | 完成 | `naviduck-automation-core::schedule`、`naviduck --test headless_run_job`（真实二进制 CLI + 主密码拒绝）、`naviduck --test config_migration`、`naviduck-automation --test automation_ui`、`m9-batch-schedule-{light,dark}.png`、[验收记录](pr/acceptance-m9-batch-d.md) | `ScheduleSetupDialog`（`297×244`、5 字段 cron 即时校验与 `launchd` AND 语义提示、未保存密码/主密码警告）生成 macOS `LaunchAgents` plist；`naviduck --run-job <id> [--config-dir <dir>]` 在无 GUI/AppKit 状态下迁移配置并执行作业、持久化 `runs/` 历史与退出码 |

### M11 AI 助手

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-AI-001 AI 助手配置 | 完成 | `naviduck-model::ai`、`naviduck-app-state::ai_bridge`、`naviduck-ai`（Mock HTTP/SSE + `ai_prefs_ui`）、`preferences_entry`、`m11-prefs-ai-{light,dark}.png` / `m11-model-chooser-{light,dark}.png`、[验收记录](pr/acceptance-m11-batch-a.md) | `ai.json` v1、API Key 复用 `CryptoMode` 加密与主密码同步重加密（未设 Key 不触碰钥匙串）、OpenAI 兼容/Anthropic/Gemini SSE 客户端、`Preferences > AI` 与 `Select Model`（`480×360`）；`cargo-deny`/`cargo-audit` 留待 CI |
| F-AI-002 与 AI 聊天 | 未开始 | — | 见 [110-ai-assistant.md](design/110-ai-assistant.md) §4（批次 B）：信息窗格「AI 助手」页、`ai_chats/` 持久化、流式气泡与代码块四动作、`Attach Schemas`（`400×600`）/`Attach Tab`、多助手对比、分叉与压缩 |
| F-AI-003 / F-QRY-018 询问 AI 与 AI 修复查询 | 未开始 | — | 见 [110-ai-assistant.md](design/110-ai-assistant.md) §5（批次 C）：查询工具栏/菜单「询问 AI / 更换 AI 助手 / AI 处理」、结果「摘要」页报错行「通过 AI 修复」/「询问 AI」、行级 Diff 与单步撤销写回、SQL 方言转换、自定义 AI 处理与「在新聊天中继续」 |

### M14 Oracle

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-ORA-001 连接常规设置 | 部分 | connection headless、正式 Driver 实库、浅深色截图 | TCP + 服务名 + 普通认证已接入；TNS/SID/管理员角色暂缓 |
| F-ORA-002 模式 | 部分 | 正式 Relational 八项目录方法实库、headless tabs | 模式与六类对象目录/列/主外键/补全/只读 DDL 已接入；其他 Oracle 专属分类后续 |
| F-ORA-003 表设计器差异 | 未开始 | headless tabs 验证禁用 | 基础查看和提交已接入共享表查看器，专属设计器暂缓 |
| F-ORA-004 视图与实体化视图 | 部分 | 正式目录与 GET_DDL 实库 | 视图浏览和 DDL 已接入；实体化视图与设计器暂缓 |
| F-ORA-005 过程、函数与包 | 部分 | 实库函数/过程目录和 DDL、SQL 切分回归 | 函数/过程只读浏览，PL/SQL 可在查询编辑器执行；包/设计/OUT 游标/调试暂缓 |
| F-ORA-006 其他对象 | 部分 | 序列/索引/触发器目录与 DDL 实库 | 序列/索引/触发器基础浏览已接入；同义词/类型/链接/目录/Java 等暂缓 |

F-ORA-007～013 未开始；共享读写/事务/分页、文本解释和边界详见 [验收记录](pr/acceptance-oracle-integration.md)。

### M15

| 功能 | 状态 | 验证 | 说明 |
| --- | --- | --- | --- |
| F-REL-001 打包 | 部分 | publish 工作流（仅 `v*` tag 与手动 `workflow_dispatch` 触发；在 `main` 手动触发时安装包经 artifact 汇总后统一替换 `nightly`）；PR 预览构建产出 macOS aarch64 DMG artifact（7 天）；`scripts/check-macos-bundle-icon.sh` | macOS DMG、Windows zip / MSI / `.msi.zip`、Linux deb / rpm / AppImage / tarball，附 `latest.json` 和 `SHA256SUMS`。`cargo bundle` 的图标路径相对仓库根目录，打包后检查 `naviduck.icns`。未在每台机器上安装验证 |
| F-REL-002 签名与公证 | 部分 | 本机真实签名/篡改/DMG 回归、完整应用首帧；publish/lint 配置检查 | 无证书时本地打包和发布共用免费临时签名脚本，严格验签失败则停止；完整签名应用经过 DMG 复制、整包替换仍可启动。两架构 CI 已接入回归，远端未跑；正式签名与公证未实测。见 [验收记录](pr/acceptance-macos-signing.md) |
| F-REL-003 自动更新 | 完成 | update 单元测试、[验收记录](pr/acceptance-resumable-update.md) | 与 F-APP-018 同一条路径：读 `latest.json` 的 `releases`、支持断点续传并校验 SHA-256。tag 的发布说明由 changelogithub 写入清单。tag 在清单上传成功后取消 draft。tag 构建在编译前把 workspace 版本改成 tag，不改仓库里的 Cargo.toml |
| F-REL-004 迁移或升级 | 完成 | `naviduck-model` `migration` 单元测试、`naviduck-app-state` `store`/`favorites`/`snippets`/`vgroups` 回归、`naviduck` `config_migration` 集成测试、[验收记录](pr/acceptance-config-migration.md) | 7 类受管配置文件统一自带顶层 `"version": 1`，纯迁移器放在不依赖 GPUI 的 `naviduck-model::migration`；缺失 `version` 的旧文件与顶层数组 `snippets.json` 在原子备份至 `backups/migration-<ts>-<seq>/` 后顺序升级为 `v1`，保留全部字段与 `connections.json` 双布局/秘密信封，支持重复运行幂等与失败隔离（保留原文件不覆写）；外壳启动前调用并在主窗口打开后弹窗提示失败项 |

## 4. 临时偏差与遗留

| 项目 | 引入于 | 计划处理 |
| --- | --- | --- |
| 根 `Cargo.toml` 暂以 `vendor/quickjs-jit-stdlib` 补丁覆盖 `quickjs-jit-stdlib 0.14.1`（应用上游 PR #46 将 `rsa` 升至 `0.10.0`），配合 `naviduck-db` 升级 `russh 0.66`，解决 `gpui-shell 1.0.0`（`0.8.1` 起）与 `russh` 间的 `rsa 0.10.0-rc.*` 冲突；工作区已升级到 `gpui-kit 1.1.0` + `Rust 1.100.1`，`gpui-shell` 暂锁 `1.0.0`（`1.1.0` 要求 `quickjs-jit-stdlib =0.15.0`） | M5 切片 1 | 待 `gpui-shell 1.1+` 与 `quickjs-jit-stdlib 0.15+` 含 `rsa 0.10.0` 正式版对齐后，升级 `gpui-shell` 并删除 `vendor/quickjs-jit-stdlib` 与根 `Cargo.toml` 中对应 `[patch.crates-io]` 行；[本地依赖审计已通过](pr/acceptance-m6-live.md)、[升级验收](pr/acceptance-gpui-kit-1.1.md) |
| 中文 `.ncx` 导入预览仍展示英文的缺失路径、HTTP 隧道和未知驱动诊断 | M6 批次 B | 将解析器诊断与界面文案分离，补齐中英文映射和预览回归；见[截图复核](pr/acceptance-m6-live.md#未覆盖范围) |
| `reference/` 无真实 Navicat `.ncx` 样本，部分版本的嵌套分组 XML 变体待实测 | M6 批次 B | 当前仅用脱敏 fixture 验证。拿到授权的脱敏样本后核对分组与多配置映射；[三库实测与审计已完成](pr/acceptance-m6-live.md) |
| Oracle Thin beta.6 未公开 cancel/break，超时恢复失败可使会话失效；TLS/SSH 尚未实测，时区值转 UTC | M14 基础接入 | 已完成基础接入，停止/设计入口按能力禁用，会话失效与结果未知不重放 SQL；取消/TLS/SSH/设计器/复杂类型/大值写回/原始时区及其他版本平台暂缓，见 [验收记录](pr/acceptance-oracle-integration.md) |
| Linux/Windows 窗口内菜单高 28pt 为暂定适配值；本轮仅在 Linux 验证，Windows 与 macOS 原生回归、窄窗口及各动态菜单组合待验 | M1 跨平台修复 | 按 [验收记录](pr/acceptance-cross-platform-settings.md) 在对应平台补验；除设置 Ctrl+, 外，其余历史 Cmd 快捷键的跨平台适配另行处理 |
| Redis 键编辑器成员区是简单行列表（无 DataTable 列宽/单元格编辑器），String 用单行输入；命令面板（批次 3）、浅深色截图、headless UI 测试未做 | M14 | 批次 3 补命令面板与截图；DataTable 化与分页读值按 Navicat 并排实测后决定 |
| 键编辑器成员列表最多渲染 500 行，大键的分页读值（read 的 offset/count）未接界面 | M14 | 编辑器接 `read` 分页与「加载更多」时一并处理 |
| Redis 键空间搜索框是本地过滤已加载键，服务端 pattern 重扫（keyspace.search 已移除待复用） | M14 | 与批次 3 的命令面板一起决定交互形态 |
| Redis 首版只有独立连接：哨兵/集群、Pub/Sub、ACL 用户管理、.nbr 备份、命令监控、Stream/JSON 编辑、键前缀分组均未做（141-redis.md 第 6 节偏差 D1–D4） | M14 | 按 F-REDIS 编号各自独立任务推进；fred 的哨兵/集群 API 已具备 |
| Redis SSL 始终校验服务器证书，`verify_server_cert=false`（自签证书跳过校验）不支持；CA/客户端证书未接入 | M14 | 需要 rustls 自定义 verifier 时再加 |
| Redis `cancel_handle=None`（首版命令均为快速命令）；`session_id=None`（CLIENT ID 未接） | M14 | 命令监控/MONITOR 类长任务时接 CLIENT KILL 与 CLIENT ID |
| Redis 数据库编号 fred 上限 255，超过报错而不是静默取模 | M14 | 无（服务器实际配置极少超过 16） |
| DM 实库测试为本地可选，不进 CI（DM 开发版许可仅限学习/测试/开发，1 年试用） | M14 | `NAVIDUCK_DM_LIVE=1` + `DM_PORT` 手动执行；起容器命令见 live.rs 文件头 |
| 迁移预览的不可回滚提示按 `transactional_ddl=false` 能力显示，MySQL 预览页也因此新增同一提示（此前没有） | M14 | 能力驱动、文案事实正确；与 Navicat 并排实测后如需收敛再按能力细分 |
| 连接表单/导航树/表查看器/查询编辑器对 DM 的整体界面目测未做（需要本机连 DM 实例走查） | M14 | 下一轮连同 CS=0 与 mode 2/4 实例一起验收 |
| 表设计器已恢复字段网格和结构化表单；引擎私有属性表单、字段拖放和运行态 Navicat 并排仍未做 | M4 | ⌘↑ / ⌘↓ 移动字段。并排对照不阻塞本里程碑 |
| 未知表选项、删除仍被依赖的字段、附加库上的表重建仍然拒绝 | M4 | 不自动丢掉依赖对象，不猜测生成表达式里的标识符 |
| 不做加密 SQLite，不换 `bundled`，不做就地加密或解密，不做 SQLite 2 | M4 | 保持 rusqlite `bundled` |
| 发行版没有编入 SQLite 用户认证扩展 | M4 | F-SEC-005 保持部分：面板说明原因，不执行 SQL |
| 类型选择和连接表单是窗口内的模态对话框，而不是独立窗口 | M1 | AX 实测后决定 |
| 暂定 token：按钮高度、连接表单尺寸、偏好设置分类栏宽度（`toolbar.height`、`navigator.row.height`、`list.header.height`、`grid.row.height`、`grid.type_header.height` 已在 M2 视觉验收按 AX 实测替换） | M1 | 运行 `tools/ax-dump.swift` 替换其余暂定值。偏好设置窗口已按 nib 改为 640 × 480 |
| SQLite 加密数据库、新建 SQLite 2 不支持 | M1 | 已决定不做。见上一行 |
| 结果网格每个可排序列的表头都显示默认排序图标，Navicat 只在已排序的列上显示 | M2 | 自绘表头，或向 gpui-component 提议选项 |
| 修改标记颜色（已修改单元格、待删除行）是暂定值 | M2 | 与 Navicat 并排实测后替换 |
| SQL 编辑器的语法配色未与 Navicat 并排实测 | M2 | 已于 M3 视觉验收按 Navicat 17 并排实测替换 `themes/navicat.json`（浅/深色）；偏好设置“编辑器”页仍可自定义 |
| 表查看器的总行数查询和数据查询共用一个会话，按顺序执行 | M2 | 大表 COUNT 拖慢翻页时另开会话 |
| 关闭有未提交修改的表查看器时，gpui-kit 的关闭按钮隐藏，标题里用 ● 代替：gpui-kit 没有关闭前询问的钩子，靠 `Panel::closable` 拒绝关闭再由 `naviduck_ui::tabs` 的关闭守卫询问 | M2 | gpui-kit 提供关闭前钩子后改用它 |
| MySQL 的 UPDATE 不检查是否匹配到行：它报告的是实际改变的行数 | M2 | 需要时对会话打开 `CLIENT_FOUND_ROWS` |
| 关闭弹出的编辑器窗口时直接放回主窗口，Navicat 会询问 | M2 | 保证未提交的修改不丢失；需要询问时再加对话框 |
| 对象选项卡里虚拟组显示为“组标题 + 缩进的成员”，Navicat 是可进入的文件夹 | M2 | 与 Navicat 并排实测后调整 |
| SQLite 的外键没有名称，表下的外键显示为“→ 被引用表” | M2 | 无 |
| 截断文本的悬停提示在文本完整显示时也会出现 | M2 | 需要时测量排版宽度，只在截断时显示 |
| 滚动条在指针位于滚动区域时才出现（`ScrollbarMode::Hover`）。悬停才出现时，鼠标不能靠一条看不见的滚动条开始横向滚动，竖直滚轮也不会被转成横向。选项卡条没有独立滚动条，标题上的竖直滚轮会转成横向滚动 | M2 | 无 |
| 重载只提供 PRIVILEGES、LOGS、STATUS、TABLES、USER_RESOURCES：MySQL 8.4 已移除 FLUSH HOSTS，MariaDB 不支持 OPTIMIZER_COSTS；每个选项单独执行 | M2 | 按服务器版本显示可用选项 |
| PostgreSQL 多节点的成员用多行文本（每行一个 主机:端口）编辑，Navicat 是可增删的列表；经 SSH 隧道时只连第一个节点 | M2 | 与 Navicat 并排实测后调整 |
| 连接配置文件包含常规、高级、SSL、SSH 四页的设置；名称、分组、颜色、备注所有配置文件共用 | M2 | 无 |
| 通过 URI 打开时没有“其他选项”（手动映射到现有连接或新建连接）；匹配不到时提示错误 | M2 | 需要时加映射对话框 |
| 选项卡上的连接颜色画在标题下方的细条，Navicat 的确切样式待实测 | M2 | 与 Navicat 并排实测后调整 |
| 隐藏列是对已加载页的投影，不能隐藏最后一列；待提交的修改会先提交再重新投影 | M2 | 无 |
| 行高是对话框里输入的点数，只作用于当前网格 | M2 | 与 Navicat 并排实测后调整 |
| 表单视图只编辑当前页，用上一条/下一条切换记录 | M2 | 需要跨页记录导航时再接分页 |
| 原始数据模式在“查看”菜单和表查看器工具栏，不在“显示”子菜单；只影响之后输入的值 | M2 | 无 |
| 日期选择器按周一作为一周的开始；时间列只有文本框和确定，日期列点选即写入 | M2 | 需要时改成跟随系统周起始日；“今天”已按本地时区取日期 |
| 查找和替换只搜索当前已加载的页，不跨页 | M2 | 需要时按页继续查找 |
| 筛选括号只包住全部条件，不能嵌套；“在列表”按逗号拆开，值本身不能含逗号。解析不了的 WHERE 留在文本模式 | M2 | 需要多层括号时再把条件做成树 |
| 单元格编辑器在网格下方，不在信息窗格。十六进制是单元格文本的 UTF-8；网页只显示 HTML 源码；二进制图像只预览不写入；枚举和集合只在类型字符串列出取值时出现；JSON 页有高亮，没有语法高亮的语言菜单 | M2 | 网格能保存原始字节后再把图像写回单元格 |
| 外键选择只列出被引用列，不显示该表的其他列；同一列有多条外键时用第一条；单击写入，不是双击 | M2 | 需要整行预览时再加列清单 |
| 列顺序和冻结只留在打开的表查看器里，不写入连接目录。行标记列始终固定在最左。SQLite ROWID 是查询末尾的只读列，不写入 UPDATE/INSERT | M2 | 需要记住列顺序时再按表写入该连接的目录 |
| 双击列顶右边框把该列再调成适合内容（`data_format.html`）。`DataTable` 的拖动手柄在 gpui-kit 内部，delegate 挂不上 | M2 | gpui-kit 把双击列边交给 delegate 后再做 |
| 网格字体只改字号，字体系族仍是界面默认字体；没有系统字体面板 | M2 | 需要选字体时再接系统字体面板 |
| 关掉“修改后同步记录”后，未填写的新列在提交前显示 `(Default)`，生成值要手动刷新才出现；每三行底纹不涂表格下方的空白行 | M2 | 无 |
| 对象选项卡固定为第一个，拖走会弹回。选项卡条滚动时它仍一起移动：gpui-kit 的 TabBar 没有单个选项卡冻结 | M2 | 向 gpui-component 要选项卡条前缀，或自绘选项卡条 |
| 网格列线、新增行、选中选项卡和工具栏图标的颜色按一张深色截图暂定 | M2 | 与 Navicat 并排实测后替换 |
| macOS 调试构建读取本机密钥时，系统可能连续弹出两个钥匙串授权框。“始终允许”绑在代码签名上，每次编译签名都变 | M1 | 正式签名（M15）后授权才能留下来。读取仍用 `keyring`，见 [12-secrets.md](design/12-secrets.md) |
| 免费发布使用 ad-hoc 签名，完整性已验，但没有 Apple 开发者身份或公证，系统仍可能要求“仍要打开”。正式签名仍用 `codesign --deep`，只给 DMG staple，更新换上的 `.app` 没有票据 | M15 | 免费路径无需客户端重签，建议装到用户可写目录；公证需证书与 Apple 凭据同时存在。正式分发在有公证包后再改成逐个签名并给 `.app` staple；钥匙串授权变化仍按 12-secrets 的遗留处理 |
| 数据分析的条形图、高亮颜色不在记录偏好里 | M2 | M10 |
| 补全浮层没有图标，用说明文字区分对象类型；关掉“自动选择第一个建议项目”后第一项仍画成选中的样子 | M3 | gpui-kit 的补全浮层支持图标后改用 |
| 拖进编辑器的文字插在光标处，不在落点；不能从编辑器把代码拖进代码段页 | M3 | gpui-kit 公开坐标到文本位置的换算后改为落点 |
| 正常退出时不询问是否保存查询：未保存的文本写入自动保存，随布局回到原选项卡；“恢复”是主窗口里的对话框 | M3 | 需要时加退出询问 |
| 查询结果的修改在独立操作会话上提交，不参与编辑器里手动开启的事务；表单视图只读 | M3 | 共享元数据会话不再承接生成写入；查询编辑事务是否合并仍待 Navicat 并排实测后决定 |
| 代码补全的别名只看当前语句里的 FROM / JOIN，不解析子查询作用域 | M3 | 需要时接语法树 |
| 可视化解释不能下载为 PNG；节点尺寸暂定 | M3 | 需要时再做 |
| 命令列界面分输出区和输入区，不支持 `\d`、`.tables` 等客户端命令 | M3 | 需要时加显示宽度表 |
| 弹出窗口里的查询编辑器没有代码段和标识符页 | M3 | 无 |
| MySQL 的“写入超时”仍只保存 | M3 | mysql_async 提供发送超时后接上 |
| `Reference` 本机帮助原文缺失；Windows 集成认证、Azure AD 令牌、F-MSSQL-003/004/008/009/010、客户端双向 TLS/CRL、查询结果 `ColumnOrigin`、已有列默认约束与扩展属性修改首版未做（143-mssql.md 第 8 节 D1–D7） | M14 | 按 F-MSSQL 编号在后续迭代补齐 |
| `naviduck-schema` 的表选项解析（`mysql_span`/`pg_storage`/`pg_clause`）仍在通用 crate 里，只按 `TableOptionStyle` 分派；表设计在 `enriches_from_catalog` / `rebuilds_tables` 下仍直接执行 PostgreSQL catalog SQL 和 SQLite 重建 SQL（`sqlite_schema`、`sqlite_sequence`、`PRAGMA`）；关键字表是手抄的保留字集合，不是脚本从官方文件生成 | 拆 crate | 接第四个数据库前把选项解析和上述 SQL 搬进方言方法（会形成 schema → 方言 crate 的依赖，需要在 00-overview 里先定方向），并让关键字表由脚本生成 |
| 已有视图/函数/事件仍按整段 DDL 打开；用户面板不能改已有账号；查找结果不能双击；PostgreSQL 已有分区子表不加载；触发器表单没有事件和语句级；库/模式选项不标脏。列重排丢触发器、命名约束/`serial` 重建失败、二次保存被拒、移窗取消监控、分区名、监控语义和查找 SQL 已在 `9dccbb6` 修掉。其后补了冲突检查读失败、空基线禁止再保存、新建列不改序列归属，以及 MySQL 区分大小写正则。PostgreSQL 重建已改按真实归属转移序列，见[验收记录](pr/acceptance-postgres-sequence-ownership.md) | M4 | 按 [pr/review-pr-31.md](pr/review-pr-31.md) 第 7 节的未修清单做。相关功能行仍标「完成」，不在本轮整批改成「部分」 |
| `F-TOOL-003` 模式分析实为 MongoDB 专属（`.nsatmongodb`），已从 M8 移出；MongoDB 集合的数据传输/数据同步与 `.js` 目标 SQL/JS 文件也暂未支持 | M8 规格 | 移至 `M14 后续（MongoDB 专项）` 立项实现，见 `80-data-transfer-sync.md` §1.2/§1.3 与 `01-feature-inventory.md` |
| M8 中 Oracle 因 `table_designer=false` 禁用结构同步；跨类型数据传输目标的外键与引擎私有物理表选项不承诺自动完整重建（摘要警告中显式列出未建项） | M8 规格 | 待 `F-ORA-003` 表设计器与各目标方言 DDL 能力开放后扩大范围；见 `80-data-transfer-sync.md` §1.3 与偏差 D10 |
| 数据传输超 `200,000` 条差异的流式 spill 与脚本界面展示上限（内存排序前 `50,000` 条、剪贴板 `64 MiB`、查询编辑器打开 `20,000` 条上限提示）；`INSERT DELAYED` 与规则比较等历史项按能力禁用 | M8 规格 | 为内存/帧安全与服务器语法现实设定的明确边界，执行本身不漏语句；见 `80-data-transfer-sync.md` §6.5/§6.7/§5.2 与偏差 D7/D9 |
| 导航器树「拖表到目标库触发数据传输」已通过现有 `DraggedObjects` 跨库/跨模式拖放至 `Node::Database` / `Node::Schema` 接入预填入口（`naviduck-navigator/src/navigator/row.rs`），不依赖重构树拖放引擎 | M8 批次 A | 已按规格闭环（与右键菜单共用预填入口），待多库拖动场景继续覆盖回归 |

## 5. 验证

整体审查修复的验收记录见 [pr/acceptance-overall-review.md](pr/acceptance-overall-review.md)。

| 检查 | 命令 | 说明 |
| --- | --- | --- |
| 格式与静态检查 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` | CI 执行 |
| 裸值检查 | `scripts/check-raw-px.sh` | CI 执行 |
| i18n 检查 | `scripts/check-i18n.sh` | CI 执行；字面量 key 必须在本 crate 定义，动态 key 必须登记在 `scripts/i18n-dynamic-keys.txt` |
| 方言分支检查 | `scripts/check-dialect-branches.sh` | CI 执行；生产代码不得比较 `dialect.id()`，方言差异写成能力方法，界面能力写成 `DriverInfo` 标志 |
| 依赖方向检查 | `scripts/check-deps.sh` | CI 执行；model/db/sql/schema/util/sql-log/headless/mysql/postgres/sqlite 的 normal 依赖不得出现 `gpui`，`crates/naviduck-core` 不得回潮 |
| 依赖审计 | `cargo deny --all-features check`、`cargo audit` | CI 的 security-audit 工作流执行，配置在根目录 `deny.toml` 和 `.cargo/audit.toml`；只有直接依赖的 unmaintained 会失败，无补丁的 `RUSTSEC-2023-0071`（rsa）在两边都忽略 |
| 单元测试与 headless UI 测试 | `cargo test --workspace` | CI 执行 |
| 实库测试 | `docker compose up -d --wait mysql mariadb postgres ssh && NAVIDUCK_LIVE=1 cargo test -p naviduck-db -p naviduck-schema -p naviduck-query -p naviduck-transfer --lib --test live --locked` | CI 的 integration 工作流和本地都执行；`--lib` 包含操作写入完成后元数据断连恢复的三驱动回归和 `naviduck-schema` 的表设计 DDL 回归，`naviduck-transfer` 覆盖三库回放、六模式与大表往返。测完执行 `docker compose down` |
| M6 SQL 文件帧耗时 | `NAVIDUCK_M6_SPIKE=1 cargo test -p naviduck-transfer --test dialogs large_script_frame_baseline -- --nocapture` | 本地执行，SQLite + headless 对话框；[实库与基准记录](pr/acceptance-m6-live.md) |
| M6 导出向导帧耗时与内存 | `NAVIDUCK_M6_EXPORT_SPIKE=csv cargo test -p naviduck-transfer --test dialogs --locked large_export_frame_baseline -- --nocapture`，再改为 `xlsx` | SQLite 10 万行，逐行或逐单元格校验；[按进程测量最大 RSS](pr/acceptance-m6-live.md#导出向导基准) |
| 截图 | `cargo test -p naviduck --test snapshot` | 本地执行，输出 `target/snapshots/`；macOS 用 Metal 跑完整场景，Linux 用 WGPU 验证主窗口、应用菜单与偏好设置的浅深色外观 |
| 结果网格性能 | `cargo run --release -p naviduck-grid --example spike` | 本地执行，需要 Metal |
| M7 画布基准与导出样例 | `env -u CARGO_TARGET_DIR cargo run --release -p naviduck-ui --example diagram_spike` | 本地执行，需要 Metal；输出帧耗时、中文测量、`target/diagram-spike/` 下截图与 SVG/PNG/JPG/PDF 样例 |
| 导航树性能 | `cargo run --release -p naviduck-navigator --example tree_spike` | 本地执行，需要 Metal |
| SQL 编辑器性能 | `cargo run --release -p naviduck-query --example editor_spike` | 本地执行，需要 Metal；`NAVIDUCK_SPIKE_LINES` 改行数，截图写到 `target/editor-spike-*.png` |
| 查询解释实库测试 | `docker compose up -d --wait && NAVIDUCK_LIVE=1 cargo test -p naviduck-query live_plans` | 本地执行；MySQL 8、MariaDB 11、PostgreSQL 16 的计划都能解析 |
| Oracle 基础接入实库 | `cargo test -p naviduck-oracle --test live -- --ignored --nocapture`、`cargo test -p naviduck-query oracle_plan_text -- --ignored --nocapture` | 先用 Kiri 启动 `tools/oracle-spike/compose.yml` 的独立项目并设置一次性 `NAVIDUCK_ORACLE_PASSWORD`，测试后 down --volumes；完整命令及限制见 [验收记录](pr/acceptance-oracle-integration.md) |
| 达梦实库测试（本地可选） | `NAVIDUCK_DM_LIVE=1 cargo test -p naviduck-dameng --test live` | 手动起 DM8 容器后执行（命令见 live.rs 文件头与验收记录），测完 `docker stop dm8-utf8 && docker rm dm8-utf8`；补丁接线后 LOB/EXPLAIN/SET SCHEMA 三项守卫转正（守卫保留，检测未打补丁的 dm-pure 时跳过并说明原因） |
| M8 SQLite 传输/同步/结构/字典离线集成测试（代码批次启用） | `cargo test -p naviduck-transfer --test live --locked` | M8 用例挂在 `tests/live.rs` 子模块中，无 `NAVIDUCK_LIVE` 时 SQLite 用例照常运行、三库用例跳过；随 `cargo test --workspace` 与 CI Lint 执行 |
| M8 三库实库测试（CI `Integration` 自动执行） | `docker compose up -d --wait mysql mariadb postgres ssh && NAVIDUCK_LIVE=1 cargo test -p naviduck-db -p naviduck-schema -p naviduck-query -p naviduck-transfer --lib --test live --locked` | 与 CI `.github/workflows/integration.yml` 命令一致：M8 跨库/跨类型传输、数据同步保存点与跨类型同步、结构同步往返、数据字典生成用例均放入 `naviduck-transfer/tests/live/` 下并在 `tests/live.rs` 声明，CI 无需改配置即覆盖；测完 `docker compose down` |
| M8 10 万行传输/同步基准（代码批次后本地执行） | `NAVIDUCK_M8_SPIKE=1 cargo test -p naviduck-transfer --test m8_spike --locked -- --nocapture` | 独立 `tests/m8_spike.rs`：10 万行传输与数据同步（0 差异与 10% 差异）的内存有界性、UI 帧耗时与峰值 RSS 记录到批次验收记录 |
