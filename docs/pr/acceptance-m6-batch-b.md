# M6 批次 B（迁移与备份）验收记录

- **分支**：`m6-batch-b`
- **对应规格**：[60-import-export.md](../design/60-import-export.md)（批次 B：`F-QRY-016`、`F-CONN-017`、`F-CONN-018` 与 6 驱动无损 `read_export_batch`）
- **日期**：2026-12-03

## 1. 交付内容摘要

1. **无损批量读值底座（`naviduck-db` + 6 关系驱动 + `naviduck-sql`）**
   - `naviduck-db::Relational` 新增带默认分页回退的 `read_export_batch`（返回 `Vec<Vec<ExportValue>>`），并在 MySQL、PostgreSQL（含 `bytea` 十六进制与转义格式解码）、SQLite、达梦 DM8、MSSQL、Oracle 全部实现无损读取，保留 `ExportValue::Bytes`、精确整型/高精度十进制、布尔、NULL 与文本，保持既有 `ResultSet`、表查看器与查询结果网格零破坏。
   - `naviduck-sql::DialectFeatures` / `Dialect` 新增 `needs_delimiter_for_routines`、`supports_extended_insert`、`max_blob_literal_bytes`、`bool_literal`、`drop_if_exists_sql`、`dump_prologue_sql`、`dump_epilogue_sql`、`consistent_dump_begin_sql`、`consistent_dump_end_sql`、`dump_routine_terminator`；MySQL 与 PostgreSQL `object_ddl` 补齐 `ObjectKind::Trigger` 支持；生产代码零 `dialect.id()` 分支。
2. **`F-QRY-016` 转储 SQL 文件（`naviduck-transfer::dump` + `ui::DumpSqlDialog`）**
   - 纯逻辑模块 `dump.rs`（零 `gpui_kit` / `naviduck-app-state` 引用）：外键依赖拓扑排序与环检测、方言一致性快照事务、按对象阶段顺序输出（序列/类型/域 → 表结构与数据 → 独立索引 → 视图/实体化视图 → 函数/事件/触发器）、`DELIMITER ;;` / `GO` / `/` 自动包装、`ExportValue` 无损转义（含 PostgreSQL NUL 拒绝、Oracle 2000 字节 `HEXTORAW` 限额检查）、扩展 `INSERT` 控长与同目录原子写。
   - 对 DM8 / MSSQL / Oracle 支持的对象按能力输出，遇到不支持或 DDL 不可读对象时在日志和 `report.skipped` 明确记录跳过原因。
   - 入口接入导航树数据库/模式/表右键、对象选项卡多选表右键（`转储 SQL 文件 ▸ 结构和数据… / 仅结构…`）及命令面板 `transfer.dump_sql_file`；完成后支持「在查询编辑器中打开」「使用外部编辑器打开」「在 Finder 中显示」。
3. **`F-CONN-017` naviduck 连接导出与导入（`naviduck-transfer::conn_bundle` + `ui::{ExportConnectionsDialog, ImportConnectionsDialog}`）**
   - 纯逻辑模块 `conn_bundle.rs`：版本化 `.ndconn.json`（`version: 1`、`format: "naviduck-connections"`）、勾选连接与祖先组裁剪、保留全部 `profiles + active`（规范化 active 槽位确保反序列化后 AAD 索引一致）。
   - 导出密码策略按已确认开放问题 2：默认不导出密码；勾选「导出密码」默认用 Argon2id + XChaCha20-Poly1305 口令加密（每 profile 每字段独立 AAD `{conn_id}/{profile_ix}/{field}`），空口令时弹显式明文风险二次确认后才允许写入；本地主密码锁定时先在弹窗内解锁。
   - 导入校验格式、版本号与组环引用（损坏/高版本/组环直接拒绝，不改内存和磁盘）；支持冲突弹窗（跳过 / 替换 / 保留两者 / 取消 + 全部应用），替换保留原 `ConnectionId` 并在目标连接已打开时提示立即重新打开；全量遍历所有 `profiles` 重加密后经 `ConnectionStore::replace_file` 原子提交。
   - 入口接入主菜单「文件 > 导出连接… / 导入连接…」、导航树空白处右键「导入连接…」及命令面板 `transfer.export_connections` / `transfer.import_connections`（内置命令目录总数从 114 更新为 117）。
4. **`F-CONN-018` 导入 Navicat `.ncx`（`naviduck-transfer::ncx` + `ui::ImportConnectionsDialog`）**
   - 纯逻辑模块 `ncx.rs`：基于已有 `quick-xml` 流式解析（32 MiB 上限防异常文件），映射基础连接参数、嵌套 `<Group>` / `GroupName`、多 `<Profile>`、SSH、SSL（校验本地密钥路径存在并警告）、颜色与备注，忽略 Navicat 私有路径并对未知驱动（如 `ODBC`）与不支持的 HTTP 隧道/企业认证显式告警或跳过。
   - 内置历史公开的 Ver 1.1（Blowfish）与 Ver 1.2（AES-128-CBC，经 OpenSSL 交叉验证）标准解密及可选解密口令输入；按已确认开放问题 1，遇到版本不识别或解密失败密文时在导入预览强制要求用户显式选择「清空不可读密码后导入」或「跳过」，严禁静默丢失凭据。
   - 在 `crates/naviduck-transfer/tests/fixtures/` 归档 5 份完全脱敏测试 fixture（`sample_v12.ncx`、`corrupted.ncx`、`cyclic_groups.ndconn.json`、`future_version.ndconn.json`、`valid_bundle_none.ndconn.json`）。
5. **Token、i18n 与视觉验收**
   - `crates/naviduck-ui/src/tokens.rs` 与 `docs/design/02-design-tokens.md` 登记 `DUMP_SQL_WIDTH/HEIGHT`（`655×480`）、`EXPORT_CONN_WIDTH/HEIGHT`（`480×422`）、`IMPORT_CONN_WIDTH/HEIGHT`（`540×440`）、`IMPORT_CONFLICT_WIDTH/HEIGHT`（`480×117`）、`LIST_BOX_HEIGHT`（`210`）。
   - `transfer.yml`、`navigator.yml`、`app.yml` 成对补齐 `en` / `zh-CN`，无新增动态 key，生产 `.rs` 零中文。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式化 | `cargo fmt --all --check` | 通过 |
| 静态检查 | `cargo clippy --workspace --all-targets -- -D warnings` | 通过（零警告） |
| 方言分支 / i18n / 依赖方向 / 裸值 / 纯逻辑隔离 | `scripts/check-dialect-branches.sh`、`check-i18n.sh`、`check-deps.sh`、`check-raw-px.sh`、`rg` 检查纯逻辑子模块 | 全部通过 |
| 传输单元测试与 SQLite 转储→回放往返 | `cargo test -p naviduck-transfer --lib` | 23 passed, 0 failed |
| 脱敏 Fixture 与 DM8/MSSQL/Oracle 能力转储集成测试 | `cargo test -p naviduck-transfer --test fixtures_import` | 5 passed, 0 failed |
| 弹窗 Headless UI 测试（含主密码解锁、明文二次确认、坏密文守卫、冲突替换与重连提示） | `cargo test -p naviduck-transfer --test dialogs` | 5 passed, 0 failed |
| 命令目录回归（117 项 en / zh-CN） | `cargo test -p naviduck --test command_catalog` | 1 passed, 0 failed |
| 全工作区离线单测与集成测试 | `env -u CARGO_TARGET_DIR cargo test --workspace -- --skip snapshots` | 全部通过 |
| 浅深色视觉截图（Metal） | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 生成并逐张目测 `m6-dump-sql-{light,dark}.png`、`m6-export-conn-{light,dark}.png`、`m6-import-conn-{light,dark}.png`、`m6-import-conflict-{light,dark}.png`（共 8 张，全部清晰无重叠、无截断溢出） |
| 实库容器、`cargo deny` 与本地 `.ncx` 样本 | Docker / `cargo-deny` / `reference/` | 本机未启动 Docker 守护进程且未安装 `cargo-deny`，未运行 MySQL/MariaDB/PG 容器实库及 `cargo deny`；`aes`/`blowfish`/`cipher`/`sha1`/`quick-xml`/`base64` 均为既有 `Cargo.lock` 依赖（MIT / Apache-2.0）；本地 `reference/` 无现成 `.ncx` 样本，个别版本分组 XML 变体仍标记为「待实测」 |
