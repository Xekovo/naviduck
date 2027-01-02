# 验收记录：M9 批次 D — 批处理作业、计划与无头 CLI（`F-AUTO-004`、`F-AUTO-005`）

- **分支**：`m9-batch-d-automation-schedule`（基于 `main` `0d0ef0a`）
- **对应规格**：[90-backup-automation.md](../design/90-backup-automation.md)（§§2.2、4、7.1、8）、[02-design-tokens.md](../design/02-design-tokens.md)

## 1. 交付摘要

1. **纯数据模型与配置迁移（`naviduck-model` / `naviduck-app-state` / `naviduck-transfer-core` / `naviduck-ui`）**：
   - `naviduck-model::automation`：实现 `AutomationJob` v1、`BatchTask`、9 类 `BatchTaskKind`（`Query`、`Backup`、`Import`、`Export`、`DataTransfer`、`DataSync`、`StructureSync`、`DataDictionary`、`DataGeneration`）、`EmailNotificationConfig`、`SmtpSecurity`、`ScheduleSpec`、`JobRunStatus`、`JobRunSummary`、`TaskRunResult`、`JobRunRecord`，以及基于 `JobId` AAD 绑定加密的 `set_smtp_password` / `reveal_smtp_password`、`*_in(root)` 原子存储、`format_timestamp_ms` 与 `discover_saved_queries_in`。
   - `naviduck-model::connection` / `crypto` / `queries` / `backups`：下沉 `ConnectionsFile` 至 `naviduck-model::connection`（`naviduck-app-state::store` 重导出），补齐 `machine_key_in(root)` 与 `*_in(root)` 路径解析供无头模式传入 `--config-dir`。
   - `naviduck-model::transfer` / `naviduck-transfer-core::profile`：为 `ExportWizardProfileData` 与 `ImportWizardProfileData` 补充 `#[serde(default)] database: String` 与 `schema: Option<String>`，保证批处理查看详细信息与重连作用域。
   - `naviduck-model::migration`：新增 `ConfigKind::AutomationJob`，扫描 `automation/*.json` 并跳过 `automation/runs/` 历史运行日志目录。
   - `naviduck-app-state::actions`：新增 `OpenBatchJobList`、`NewBatchJob`、`OpenBatchJob { id }`。
   - `naviduck-ui::tokens::automation` 与 `assets`：落地 10 项 Batch D Token（`PARAM_*`、`SCHEDULE_*`、`DESIGN_*`）并在 `ExtraIcons` 新增 `Mail` 图标。
2. **零 GPUI 批处理执行器、SMTP 邮件与 cron/`launchd` 调度核心（`naviduck-automation-core`）**：
   - `batch.rs`：`run_batch_job` 顺序调度 9 类真实数据库任务，按连接分组复用并安全关闭 `SharedSession`，使用惰性 `KeySource::MachineLazy`（SQLite/无密文连接不触达钥匙串，主密码启用且未解锁或连接未保存密码时非交互模式立即失败返回 `CannotUnlockNonInteractively`）；记录 `JobRunRecord` 至 `<config_dir>/automation/runs/` 并更新作业 `last_run` 摘要；提供 `check_schedule_credentials` 预警检查。
   - `smtp.rs`：引入 `lettre 0.11.27`（仅 `smtp-transport` + `tokio1-rustls-tls` + `builder` + `hostname`，复用工作区 `rustls + ring` 无 OpenSSL/RSA），实现 `LettreSmtpSender`、`MockSmtpSender`、`build_lettre_message` 及 25 MiB 总附件上限裁剪与日志提示。
   - `schedule.rs`：实现 5 字段 cron 解析（`Hour`/`Minute`/`Weekday`/`Day`/`Month`，支持 `*`、`,`、`-`、`*/n` 与 0/7 周日等价）、`expand_calendar_intervals`（笛卡尔积展开与组合爆炸上限校验）、`has_day_and_weekday_and_semantics`、`LaunchdController` trait、`MacosLaunchdController`（写入 `~/Library/LaunchAgents/<label>.plist` 并调用 `launchctl bootout/bootstrap`）及 `MockLaunchdController`。
3. **无头 CLI（`naviduck --run-job`）**：
   - `crates/naviduck/src/cli.rs` 与 `main.rs`：`naviduck --run-job <id> [--config-dir <dir>] [--trigger manual|scheduled]` 在任何 AppKit / GPUI 初始化前执行（先跑无头配置迁移再跑 `run_batch_job`），结果按 `JobRunStatus` 返回退出码 `0` / `1`。
4. **图形界面与全入口接线（`naviduck-automation` / `naviduck`）**：
   - `BatchJobListPanel`（`automation.batch_job_list`）：作业列表、筛选、新建/编辑/开始/停止/设置任务计划/上次运行日志弹窗/重命名/删除确认（删除时卸载 `launchd` 代理）。
   - `BatchJobEditorPanel`（`automation.batch_job_editor` / `AutomationDesignGeneralModule`）：上区 `224pt` 已选任务表（支持拖拽投放、双击添加、`Attach to Email` 勾选、添加/移除/上移/下移与缺失引用警告），下区三栏布局（`175pt` 分类、可用作业搜索列表、`264pt` 详情摘要）、执行日志抽屉、保存/`⌘S`/另存为与未保存关闭确认保护。
   - `AutomationParamDialog`（`662×455`）与 `ScheduleSetupDialog`（`297×244`，即时字段校验、`?` 语法说明、`launchd` AND 语义与凭据提示、移除计划）。
   - 外壳接线：主工具栏 `tb-automation`（`objects.automation`）、「文件 > 新建 > 批处理作业…」（`file.new_batch_job`）、命令面板（`165` macOS / `164` 非 macOS）、`MainWindow` 与应用级动作转发。

## 2. 验证结果

### 2.1 静态检查与代码规范

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式检查 | `cargo fmt --all -- --check` | 通过（退出码 0） |
| 裸值检查 | `scripts/check-raw-px.sh` | 通过（`raw-value check passed`） |
| i18n 检查 | `scripts/check-i18n.sh` | 通过（退出码 0） |
| 方言分支检查 | `scripts/check-dialect-branches.sh` | 通过（退出码 0） |
| 依赖方向检查 | `scripts/check-deps.sh` | 通过（`dependency check passed`） |
| Clippy | `cargo clippy --workspace --all-targets --offline -- -D warnings` | 通过（退出码 0） |

### 2.2 全工作区测试与专项集成验证

| 范围 | 命令 / 用例 | 观测结果 |
| --- | --- | --- |
| 全工作区锁定离线测试 | `cargo test --workspace --locked --offline` | 通过（退出码 0，仅环境相关 `oracle_plan_text_does_not_execute_dml_or_commit_the_user_transaction` 1 项按设计 ignored） |
| 数据模型与迁移 | `naviduck-model`（lib 36 项）与 `naviduck --test config_migration`（1 项） | 通过：`AutomationJob` 序列化/AAD 加密、v1 版本迁移扫描与 `--run-job` 启动迁移 |
| 批处理核心（cron / `launchd` / SMTP / 9 任务执行） | `naviduck-automation-core`（lib 18 项 + SQLite `live` 4 项 + `m9_spike` 1 项） | 通过：cron 解析与展开、Mock `launchctl` 安装/卸载、`lettre` MIME 邮件正文与附件上限封装、真实 SQLite 批处理回归 |
| 无头 CLI 端到端 | `naviduck --test headless_run_job`（1 项） | 通过：真实 `naviduck` 二进制以 `--run-job` + `--config-dir` 执行 SQLite 查询 + 导出 + `.ndbak` 备份（退出码 0），并验证启用主密码时非交互拒绝（退出码 1） |
| Headless UI 集成 | `naviduck-automation --test automation_ui`（1 项） | 通过：设计器添任务/`Attach to Email`/参数邮件弹窗/保存 -> 列表执行 SQLite + 校验 `MockSmtpSender` 附件 -> `ScheduleSetupDialog` 非法输入拦截与 `MockLaunchdController` 注册/删除卸载 |
| 图标资源与命令目录 | `naviduck-ui`（22 + 6 + 1 项）与 `naviduck --test command_catalog`（1 项） | 通过：`every_icon_used_in_the_sources_loads` 全部加载（含新增 `mail`），命令目录 `165`/`164` 含 `file.new_batch_job` 与 `objects.automation` |

### 2.3 Metal 截图测试与视觉目测

执行 `cargo test -p naviduck --test command_catalog --test snapshot --offline`（退出码 0），生成并逐张目测本批新增的 8 张浅/深色截图（留在本地 `target/snapshots/`，不提交 git）：
- `m9-batch-list-{light,dark}.png`
- `m9-batch-designer-{light,dark}.png`
- `m9-batch-params-{light,dark}.png`
- `m9-batch-schedule-{light,dark}.png`

初版目测发现两处布局细节并修复后重跑截图复核：
1. 设计器上部已选作业表的右侧定宽列过宽，导致窄对象窗格下「已选作业」列与可用作业名称列被挤压换行；收紧已选作业列宽配比、表头启用单行截断、可用作业搜索栏独立换行及工具栏 `flex_wrap`，重跑后名称与多列完整对齐。
2. 参数与通知邮件弹窗默认高度下「正文前缀」行略微落于滚动视口边缘之下；改用 `FormRow::compact()` 与紧凑行距后，全表单无需滚动即可完整呈现于 `662×455` 视口内。

### 2.4 CI 留待项

- **三库 `NAVIDUCK_LIVE=1` 实库与真实 SMTP 中继验证**：本机无运行中的 Docker 守护进程（`no docker`），三库批处理回归（`tests/live.rs`）留待 CI `Integration` 工作流；真实 SMTP 中继投递不在自动化测试覆盖范围。
- **依赖安全与许可审计**：本机未安装 `cargo-deny` 与 `cargo-audit`，新增 `lettre 0.11.27` 及其 6 个传递依赖的许可与漏洞审计交由 CI `security-audit` 工作流执行。
