# 验收记录：M9 批次 C — 数据生成（`F-TOOL-006`、`F-DATA-015`）

- **分支**：`m9-batch-c-data-generation`（基于 `main` `16e52ce`）
- **对应规格**：[91-data-generation.md](../design/91-data-generation.md)（§5.2 验收清单）、[90-backup-automation.md](../design/90-backup-automation.md)

## 1. 交付摘要

1. **模型、配置文件、Token 与共享命令（`naviduck-model` / `naviduck-transfer-core` / `naviduck-ui` / `naviduck-app-state`）**：
   - `naviduck-model::datagen` 新增 `GeneratorCategory`、`GeneratorKind`（43 类内置列生成器）、`GeneratorLocale`、`StringCharset`、`UuidVariant`、`ColumnGeneratorConfig`、`DataGenerationOptions`、`DataGenerationColumnProfile`、`DataGenerationTableProfile` 与 `DataGenerationProfileData`。
   - `naviduck-model::transfer` 新增 `TransferProfile::DataGeneration`；`naviduck-transfer-core::profile` 新增 `ProfileSubdir::DataGeneration` 及保存/加载往返辅助。
   - `naviduck-ui::tokens::automation` 登记 `DATAGEN_MIN_WIDTH/HEIGHT`（`655×532`）、`DATAGEN_OPTION_WIDTH/HEIGHT`（`590×600`）、`DATAGEN_ORDER_WIDTH/HEIGHT`（`480×270`）与 `DATAGEN_OBJECT_TREE_WIDTH`（`320`）。
   - `naviduck-app-state::actions` 新增 `OpenDataGeneration { scope, tables }`。
2. **零 GPUI 数据生成引擎（`naviduck-automation-core::datagen`）**：
   - `corpus.rs` + `corpus_zh.json`：内置离线 `en` / `zh-CN` 静态词库（不依赖外网与 `rust-i18n`）。
   - `regex_gen.rs`：有限正则子集解析器与确定性生成器（支持字符类、转义、`{m,n}`/`?`/`+`/`*` 上界夹紧至 16、分组选择 `(A|B|C)`；显式拒绝前瞻/后顾 `(?...)`、反向引用 `\1..\9`、逆序区间等不支持语法）。
   - `generators.rs`：基于 `ChaCha8Rng` 的 43 类确定性生成器、Luhn 校验和卡号生成、`Uuid` v4/v7、JSON 合法生成、SQL 整数有符号/无符号界限与 `VARCHAR(N)` 长度夹紧、`NOT NULL`/主键列强制 `NULL % = 0`、唯一值域基数前置校验与去重，以及基于外键/主键/列名与 `sql_type` 的 `auto_match_generator`。
   - `runner.rs`：`load_table_columns_meta`（联动 `naviduck-schema::table_design` 识别 `AUTO_INCREMENT`/`SERIAL`/`IDENTITY`/`GENERATED ALWAYS` 并默认不勾选）、`compute_generation_order`（复用 `topo_sort_tables` 拓扑排序与断环）、`preview_table_rows`（50 行内存预览）、`preview_table_sql`（20 条 `INSERT` 预览，支持 `identity_values_override_sql`）、`load_fk_pools_for_table`（每列最多采样 10,000 去重值）与 `run_data_generation`（逆拓扑清空表、事务与 PG 保存点隔离、`outcome_unknown` 立即中止不重放、取消标志与 `CancelHandle`）。
3. **三步向导界面、子弹窗与全入口接线（`naviduck-automation` / `naviduck-grid` / `naviduck-navigator` / `naviduck`）**：
   - `naviduck-automation::ui::data_generation`：实现三步向导窗口（`816×690`，最小 `655×532`）：步骤 1 目标连接（仅列 `Family::Relational`）/库/模式与信息摘要、步骤 2 左树 `320pt` 对象筛选 + 右侧行数/种子/自动匹配/`SQL Preview…`（`600×400`）与动态列生成器参数卡片（含即时正则错误校验）、步骤 3 预览（`Tables:` 切换 + `Regenerate`）与执行日志/统计面板（`empty_tables` 二次确认、完成后派发 `WorkspaceEvent::DatabaseChanged`）、`Options`（`590×600`）、`Table Generation Order`（`480×270`）与 `Save/Load Profile`。
   - 主菜单「工具 > 数据生成…」（位于「数据传输…」后、「数据字典…」前）、命令面板 `tools.data_generation`（`command_catalog` 163 macOS / 162 非 macOS）、主窗/弹出窗 `OpenDataGeneration` 派发、导航树库/模式/表分类/表右键菜单、以及表查看器工具栏 `F-DATA-015`「生成数据」按钮（仅 `ObjectKind::Table` 且会话空闲时启用，视图禁用；携带表参数打开向导并直达步骤 2）。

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

### 2.2 全工作区测试与 10 万行基准

| 范围 | 命令 | 观测结果 |
| --- | --- | --- |
| 全工作区离线测试（含回环网络/UI/文档测试） | `env -u CARGO_TARGET_DIR cargo test --workspace --offline` | 通过（退出码 0，全工作区零失败；其中 `naviduck-automation-core` lib 11 项、SQLite `live` 2 项、`naviduck-automation` `data_generation_ui` 1 项、`naviduck-grid` `viewer` 2 项、`naviduck` `command_catalog` 1 项、`naviduck-ui` `every_icon_used_in_the_sources_loads` 全部通过） |
| 10 万行流式生成与插库基准 | `NAVIDUCK_M9_SPIKE=1 cargo test -p naviduck-automation-core --test m9_spike --locked --offline -- --nocapture` | 通过：`[m9_spike] generated & inserted 100,000 rows in 1086.82ms (92011 rows/sec)`（debug 构建，SQLite 精确写入 100,000 行） |
| 条件跳过项 | `live_tridb_data_generation_round_trip`、`naviduck-oracle` `tests/live.rs` | 本机无 Docker 守护进程（`docker info` 不可用），无 `NAVIDUCK_LIVE=1` 时跳过 |

### 2.3 Metal 截图测试与视觉目测

执行 `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --offline`（退出码 0），并逐张查看本批新增的 12 张浅/深色截图（均留在本地 `target/snapshots/`，不提交 git）：
- `m9-datagen-step1-{light,dark}.png`
- `m9-datagen-step2-{light,dark}.png`
- `m9-datagen-options-{light,dark}.png`
- `m9-datagen-order-{light,dark}.png`
- `m9-datagen-sql-preview-{light,dark}.png`
- `m9-datagen-step3-{light,dark}.png`

初版目测发现两点问题并立即修复后重跑截图复核：
1. 步骤 2 右栏列配置卡片原为单行布局，生成器下拉框 `300pt` 将列名与 `唯一值` 复选框挤出/重叠，已调整为两行结构（第 1 行：勾选/列名/类型/徽标/`NULL %`/唯一值；第 2 行：`生成器`下拉；第 3 行：动态参数），复核浅/深色截图均无裁切或重叠；
2. 选项弹窗 `批大小` 原用 `FormRow` 导致标签与上方复选框左缘未对齐，且定高在 6 项下留白偏多，已改为左对齐横排与 `max_h` 自适应高度，复核布局紧凑对齐。

### 2.4 CI 留待项

- **三库 `NAVIDUCK_LIVE=1` 实库测试**：本机无运行中 Docker 守护进程，`live_tridb_data_generation_round_trip`（MySQL 8 / MariaDB 11 / PostgreSQL 16 父子表外键、`IDENTITY`/`AUTO_INCREMENT`/`ENUM`/`DECIMAL`/`BLOB` 与保存点回归）已写入 `crates/naviduck-automation-core/tests/live.rs` 并接入 `.github/workflows/integration.yml`，交由 CI `Integration` 工作流执行验证。
- **依赖安全与许可审计**：本机未安装 `cargo-deny` 与 `cargo-audit`，交由 CI `security-audit` 工作流执行。
