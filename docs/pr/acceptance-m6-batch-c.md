# M6 批次 C（完整向导与格式生态）验收记录

- **分支**：`m6-batch-c`
- **对应规格**：[60-import-export.md](../design/60-import-export.md)（批次 C：`F-IO-001` 八步导入向导、`F-IO-002` 五步导出向导、`F-IO-003` 全格式结果集导出、`F-IO-004` 8 种内置格式注册）
- **日期**：2026-12-04

## 1. 交付内容摘要

1. **依赖选型与模型 / 方言契约扩展**
   - `crates/naviduck-transfer/Cargo.toml` 引入 `calamine = 0.39`（MIT，默认关闭 `chrono`）与 `rust_xlsxwriter = 0.105`（MIT OR Apache-2.0，开启 `constant_memory`），同步升级 `quick-xml = 0.42` 并更新 `ncx.rs`；经 `Cargo.lock` 核查，12 项新增传输/解压包均为 MIT / Apache-2.0 / CC0-1.0，零 GPL。
   - `naviduck-model::transfer` 扩展 `FormatCapabilities`、`DataFormatOptions`、`TxtOptions`、`ExcelOptions`、`JsonOptions`、`XmlOptions`、`HtmlOptions`、`MarkdownOptions`、`ImportMode`、`ImportAdvancedOptions`、`ImportInspection`、`TableMapping`、`FieldMapping`、`ExportWizardProfileData`、`ImportWizardProfileData` 与 `TransferProfile`。
   - `naviduck-sql::dialect` 新增 `UpsertStrategy`、`InsertIgnoreStrategy` 与导入 DDL / UPSERT / 外键检查方言方法，在 `naviduck-mysql`、`naviduck-postgres`、`naviduck-sqlite` 实现原生批量 SQL，其余关系驱动自动回退 `KeyProbe`，生产代码零 `Dialect::id()` 分支。
   - `naviduck-app-state::registry` 扩展 `TransferFormat`（`begin_export_file` / `inspect_import_path` / `stream_import_source` 与 `StreamExporter`），并新增 `OpenExportWizard` / `OpenImportWizard` Action。
2. **`F-IO-004` & `F-IO-003` 全 8 种内置格式生态**
   - `naviduck-transfer::codec` 完成并注册全部 8 种内置格式：`csv`、`txt`（分隔符 / 固定宽度）、`xlsx`（`constant_memory` 流式多工作表写出 + `calamine` 多工作表读取，禁用编码选择器）、`json`（标准数组与兼容 `{"records": [...]}`）、`xml`（元素/属性读写与多层嵌套检测告警）、`html`（转义与结构化表格）、`markdown`（GFM 管道表、管道符转义与数值右对齐）及 `sql`（dialect-quoted `INSERT`，拒绝无方言结果集）。
   - `value_format` 统一提供双端日期序/分隔符/补零/四位年、`blank_on_zero`、小数符号与 Hex/Base64/None 二进制格式化解析。
   - `ExportResultDialog`（结果集导出）升级支持全部 8 种内置格式（`.xlsx` 自动禁用编码选择器）。
3. **`F-IO-002` 五步导出向导（`720 × 620`）与流式管线**
   - 纯逻辑模块 `naviduck-transfer::pipeline::export`（零 GPUI/app-state 依赖）基于独占读会话与 `Relational::read_export_batch` 无损分批导出表、视图与已保存查询（排除无标题查询），支持单/多对象单文件输出、时间戳命名、遇错继续、取消手柄及仅在批边界等待的 `PauseController`（暂停时不占数据库锁）。
   - 5 步弹窗（格式 → 保存路径与对象 → 选择字段 → 附加选项与数据格式 → 执行日志与统计）支持全为已保存查询时自动跳过第 3 步、`800×500` 窄视口响应式高度钳位及 `.transfer/export/<name>.json` 配置文件保存/加载。
4. **`F-IO-001` 八步导入向导（`754 × 506` + `441 × 222` 高级选项）与导入管线**
   - 纯逻辑模块 `naviduck-transfer::pipeline::import` 与 `mapping`（零 GPUI/app-state 依赖）实现 1,000 行类型推导、智能字段匹配（同序匹配、清空、重推）、20 行实时预览、`is_new` 新建表及全部 6 种导入模式（`Append` / `Update` / `AppendOrUpdate` / `AppendWithoutUpdate` / `Delete` / `Copy` 事务回滚与确认），完成后在主窗口派发 `WorkspaceEvent::DatabaseChanged`。
   - 8 步弹窗支持 CSV/TXT/XLSX/JSON/XML 检查、交互式固定宽度断点标尺、嵌套 XML 告警、`format_datetime_preview` 实时样例、无主键（PK）时禁用需键匹配模式，以及 `441 × 222` 模态「高级…」配置浮层和 `.transfer/import/<name>.json` 配置文件保存/加载。
5. **入口全接入、Token 与 i18n**
   - 接入主菜单「文件 > 导入向导… / 导出向导…」、命令面板（内置命令目录 117 → 119）、导航树（库/模式/分类/表/视图/已保存查询右键与 `.csv`/`.txt`/`.xlsx`/`.json`/`.xml` 拖放）、对象选项卡工具栏（「导入向导」「导出向导」及文件拖放）、表查看器工具栏（「导入」与「导出 ▸ 导出当前结果… / 导出向导…」）以及 `MainWindow` / `PoppedOut` Action 处理。
   - `naviduck-ui::tokens` 与 `docs/design/02-design-tokens.md` 补齐全部 Batch C token；`ExtraIcons` 新增 `Pause` / `FileUp` / `FileDown` / `SlidersHorizontal` / `ArrowRight`；`transfer.yml` / `navigator.yml` / `grid.yml` / `app.yml` 成对补齐 `en` / `zh-CN`。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式化与静态检查 | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` | 通过（零警告） |
| 脚本检查 | `scripts/check-i18n.sh`、`check-dialect-branches.sh`、`check-deps.sh`、`check-raw-px.sh`、`naviduck-ui every_icon_used_in_the_sources_loads` | 全部通过 |
| 传输单元测试 | `cargo test -p naviduck-transfer --lib --offline` | 34 passed, 0 failed（含 SQLite 6 模式 + 导出往返、类型推导、1,000 行智能匹配、配置文件读写与多格式编解码） |
| Headless 向导 UI 测试 | `cargo test -p naviduck-transfer --test dialogs --offline` | 8 passed, 0 failed（覆盖 `800×500` 窄视口、查询自动跳过第 3 步、嵌套 XML 告警、`441×222` 高级弹窗、SQLite 真实写入 + `DatabaseChanged` 与配置文件加载） |
| 8 格式往返与 10 万行基准 | `cargo test -p naviduck-transfer --test fixtures_import --offline` | 7 passed, 0 failed；100,000 行 × 6 列 Debug 实测：CSV 导出 `609ms` / 导入 `231ms`，XLSX（`constant_memory` / `calamine`）导出 `5587ms` / 导入 `7472ms` |
| 主程序与全工作区测试 | `cargo test --workspace --exclude naviduck --offline`、`cargo test -p naviduck --tests`（跳过 `snapshot` 后 10 个集成套件）、`env -u CARGO_TARGET_DIR cargo test -p naviduck --lib --offline`（36 passed）、`NAVIDUCK_HOME=/tmp/naviduck-kv-test cargo test -p naviduck-keyval --offline` | 全部通过（含 `command_catalog` 119 项双语校验） |
| 浅深色视觉截图（Metal） | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --offline` | 生成并逐张目测 `m6-export-result-{light,dark}.png`、`m6-export-wizard-{light,dark}.png`、`m6-import-wizard-{light,dark}.png`、`m6-import-wizard-adv-{light,dark}.png`（全部组件、Step 导航、`441×222` 浮层与底部按钮清晰无裁剪） |
| 容器实库与依赖审计 | Docker / `cargo-deny` | 本机未启动 Docker 守护进程（`DOCKER_DOWN`）且未安装 `cargo-deny`/`cargo-audit`，MySQL/MariaDB/PG 容器 `NAVIDUCK_LIVE=1` 实库 6 模式回归与 `cargo deny` / `audit` 留待 CI 执行 |
