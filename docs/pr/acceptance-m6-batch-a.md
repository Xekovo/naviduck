# M6 批次 A（最小闭环）验收记录

- **分支**：`m6-batch-a`
- **对应规格**：[60-import-export.md](../design/60-import-export.md)（批次 A：`F-QRY-015`、`F-IO-003`、`F-IO-004` 注册表骨架）
- **日期**：2026-12-03

## 1. 交付内容摘要

1. **领域模型与注册表边界**
   - `naviduck-model::transfer`：新增纯数据格式元数据、能力声明（`FormatCapabilities`）、数据集快照与选区切片（`ExportDataset`）、CSV/SQL 选项、`SqlSyntax` 桥接 trait 与 `TransferError`（零 GPUI 依赖）。
   - `naviduck-app-state::registry`：新增 `FormatRegistry`（`Global`）、`TransferFormat`、`FormatEntry`；`actions` 新增 `transfer.run_sql_file` 与 `transfer.export_result_set`；命令目录登记内置命令 `transfer.run_sql_file`（总数从 113 更新为 114）。
2. **SQL 方言能力与流式脚本切分（`naviduck-sql`）**
   - `DialectFeatures` 新增 `errors_abort_transaction` 与 `supports_multi_statement_batch`；`Dialect` 新增 `script_autocommit_off_sql()` 与 `blob_literal()`，在 6 个关系方言 crate（MySQL/PostgreSQL/SQLite/DM8/MSSQL/Oracle）按能力实现，无 `dialect.id()` 分支。
   - `naviduck-sql::splitter::ScriptSplitter` 复用 `span::ScannerCore` 实现流式增量切分，`DELIMITER`、`GO`、`$tag$`、`q'[]'`、PL/SQL `/` 及 `END IF` 跨分片边界行为与全量扫描完全一致。
3. **传输核心与弹窗（`naviduck-transfer`）**
   - `encoding`：支持 BOM 自动识别与 UTF-8 / UTF-8 BOM / UTF-16LE / UTF-16BE / GB18030 / GBK / Big5 / Shift_JIS / EUC-KR / ISO-8859-1 / Windows-1252 严格编解码（拒绝非法字节与不可映射字符，不做静默替换）。
   - `io::AtomicFileWriter`：同目录临时文件 + `sync_data` + `rename` 原子替换，取消/失败自动清理临时文件，保留原文件。
   - `codec::{csv, sql}`：RFC 4180 CSV（自定义分隔符/换行符/BOM/列名/NULL 标记）与方言转义 `INSERT` 批量输出（NoSQL 无方言时明确拒绝 SQL 格式）。
   - `runner`：流式读取+解码+切分流水线在独立会话 `SharedSession` 执行，支持取消标志与 `CancelHandle`、遇错继续、`AUTOCOMMIT=0`（含 PostgreSQL `SAVEPOINT` 错误隔离及结束前提交/回滚提示）、`outcome_unknown` 不重放以及连接关闭/重开中断。
   - `ui::{RunSqlDialog, ExportResultDialog}`：已接入 File 菜单、命令面板、导航树右键（连接/库/模式）、`.sql` 外部文件拖放至导航树、表查看器「导出」按钮、查询结果底部「导出」按钮与弹出窗口动作绑定。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式化 | `cargo fmt --all --check` | 通过 |
| 静态检查 | `cargo clippy --workspace --all-targets -- -D warnings` | 通过（零警告） |
| 方言分支 / i18n / 依赖方向 / 裸值 | `bash scripts/check-dialect-branches.sh && bash scripts/check-i18n.sh && bash scripts/check-deps.sh && bash scripts/check-raw-px.sh` | 全部通过 |
| 传输单元测试与 SQLite / FakeRel 回归 | `cargo test -p naviduck-transfer --lib` | 11 passed, 0 failed |
| 弹窗 Headless UI 测试 | `cargo test -p naviduck-transfer --test dialogs` | 2 passed, 0 failed |
| 全工作区单测与集成测试 | `env -u CARGO_TARGET_DIR cargo test --workspace` | 全部通过（含 `command_catalog` 114 项、`naviduck-ui` 图标扫描 20 项、`naviduck-sql` 流式切分全分片等价测试等） |
| 浅深色视觉截图（Metal） | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 生成并逐张目测 `m6-run-sql-light.png`、`m6-run-sql-dark.png`、`m6-export-result-light.png`、`m6-export-result-dark.png`（首次截图发现「编码/批量大小」标签重叠与连接 UUID 展示问题并已修复复测） |
| 实库容器与 `cargo deny` | Docker / `cargo deny` | 本机未启动 Docker 且未安装 `cargo-deny`，未运行容器实库及 `cargo deny`；`encoding_rs = "0.8.42"` 为既有 `Cargo.lock` 依赖（`MIT OR Apache-2.0`） |
