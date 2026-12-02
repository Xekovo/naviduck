# 配置目录版本化与迁移验收

日期：2026-12-02。分支：`m15-config-migration`，基于 `main` 的 `55bdffc`；规格 PR [#34](https://github.com/ekovovo/naviduck/pull/34) 已先合入 [10-shell.md](../design/10-shell.md)。对应 F-REL-004。

## 实现

- **纯迁移引擎（`naviduck-model::migration`，无 GPUI 依赖）**：
  - 统一以每文件顶层 `"version": 1` 作为版本契约，纳入 `settings.json`、`state.json`、`connections.json`、`favorites.json`、`snippets.json`、`profiles/<连接 ID>/.vgroups.json`、`profiles/<连接 ID>/.column-widths.json` 共 7 类文件；显式跳过 `autosave/`、`.outline/`、`.sql`、`machine-key` 与 `plugins/`。
  - 顺序迁移器在 JSON DOM 上执行单步变换，保留未知字段：`v1` 原样通过且零写入、不建 `backups/` 目录；缺 `"version"` 的旧对象与顶层数组形式的旧 `snippets.json` 迁移前先按相对路径原子备份到 `<config_dir>/backups/migration-<YYYYMMDDTHHMMSSZ>-<seq>/`，再通过 `paths::write_atomic` 升级为 `v1`（`snippets.json` 转为 `{"version": 1, "snippets": [...]}`）。
  - 损坏 JSON、`version == 0` / 非正整数、`version > 1`、备份失败或写入失败时，保留原文件字节不动、不静默丢数据，记录到 `MigrationReport::failures` 并继续其余文件。
- **存储兼容与防覆写（`naviduck-model`、`naviduck-app-state`、`naviduck`）**：
  - `favorites.json`（`Lists`）、`snippets.json`（`StoredSnippets` / `StoredOrLegacySnippets`）、`connections.json`（`ConnectionsFile`）、`.vgroups.json`（`StoredFile`）、`.column-widths.json`（`File`）与 `state.json`（`AppState`）均兼容缺失 `version` 的旧文件读取并保留未知字段。
  - `connections.json` 保留现有双布局反序列化与 `extra` 透传，迁移不触碰 `crypto` 与各 `profiles` 内的加密信封，迁移后仍可解锁和全量 `reencrypt`。
  - `JsonStore::save` 与 `ConnectionStore::commit` 拒绝覆盖磁盘上版本号无效或高于 `CURRENT_VERSION` 的文件；`AppState::save` 在启动迁移失败时阻止退出写回覆写原 `state.json`。
- **外壳启动接入（`naviduck`）**：
  - `run()` 与 `init()` 在读取 `settings.json` 初始化日志前执行 `migrate_config_dir(&paths::config_dir())`，日志就绪后记录迁移摘要与错误，并在主窗口打开后以本地化对话框（en / zh-CN）报告失败文件与备份目录。

## 本机验证

环境：macOS（arm64）。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `scripts/check-i18n.sh` | 通过 |
| `scripts/check-dialect-branches.sh` | 通过 |
| `scripts/check-deps.sh` | 通过 |
| `scripts/check-raw-px.sh` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test -p naviduck-model` | 27 项通过（含 `migration::tests` 7 项：空目录、v1 原样通过无备份、7 类旧格式 fixture 迁移+备份+排除文件+幂等、损坏/0/v99/格式错误失败注入、备份阻断、只读目录写失败、顺序多步迁移回滚） |
| `cargo test -p naviduck-app-state` | 29 项单元测试与 `store_errors` 1 项通过（含多 `profiles` 含主密码旧 `connections.json` 迁移后解锁与 `set_master_password` 重加密、`v99` 防覆写、旧 `favorites`/`snippets`/`.vgroups.json` 读取与迁移） |
| `cargo test -p naviduck --test config_migration` | 通过（启动混合旧/坏/高版本目录迁移、弹窗报告失败、`save_state` 不覆写失败文件，以及 7 类旧文件全量迁移与二次运行幂等） |
| `env -u CARGO_TARGET_DIR cargo test --workspace` | 通过（全部工作区测试套件退出码 0；2 项既有忽略项除外） |

## 验证边界

- 本地未安装 `cargo-deny` 与 `cargo-audit`（本次仅在 `naviduck-model` 新增工作区已有依赖 `jiff`），将由 CI 的 `Security Audit` 工作流复验。
- 未改动界面组件样式或截图测试场景；实库 Docker 测试与性能 spike 与配置目录迁移无涉，未重跑。
