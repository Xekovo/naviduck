# M5 切片 2 验收记录：菜单、导入导出格式与领域业务 API

- 分支：`m5-slice-2-menus-formats-apis`
- 规格：[docs/design/03-plugin-api.md](../design/03-plugin-api.md)（切片 2）
- 覆盖功能：`F-PLUG-003`（完整菜单锚点与 `when` 谓词）、`F-PLUG-004`、`F-IO-004`

## 1. 交付范围与架构落地

1. **主菜单锚点、右键菜单与 `when` 上下文谓词（`naviduck-app-state::registry` / `naviduck-plugin` / `naviduck` / `naviduck-grid` / `naviduck-query` / `naviduck-navigator`）**
   - `CommandWhen` 解析与求值支持 `has_connection`、`has_selection`、`has_editor`、`has_grid`，由壳层 `crates/naviduck` 注入 `HostUiHooks` 与 `plugin_menu_items(menu_slot, cx)`，保持 feature crate 之间零横向依赖。
   - 主菜单在 `file`、`edit`、`view`、`tools` 末段追加分隔线与插件命令项，应用层通过观察 `PluginHost` / `Sessions` / `Workspace` 自动刷新 `menus::set_menus`，并在语言切换后使用实时多语标题重建菜单与启用态。
   - 右键菜单接入 `grid.context`（`naviduck-grid` `ResultGrid` 与选区跟踪 `ActiveGrid`）、`query.context`（`naviduck-query` `SqlEditor`）、`navigator.connection` / `navigator.database` / `navigator.table`（`naviduck-navigator`）。

2. **领域业务 API 与隔离边界（`naviduck-plugin::{runtime,bridge}` / `naviduck-session` / `naviduck-sql-log`）**
   - `HostModule("naviduck")` 冻结并校验交集后的 `BTreeSet<PluginPermission>`，未授权调用由 Rust 侧直接返回拒绝错误。
   - `connections.read`（`list_connections`）：仅返回已脱敏的连接基础元数据（名称、驱动类型、主机、端口、默认库等），严格剔除密码、SSH 口令/密钥等秘密字段。
   - `query.execute`（`execute`）：通过 `Sessions::run_cancellable_operation_rel` 在独立操作会话执行 SQL，受 `CancelFlag`、`CancelHandle` 与超时三重取消控制；在 `LogEntry` / `Tag::with_source` 记入 `"plugin:<plugin_id>"` 来源标识；遇到断连等 `outcome_unknown` 时返回结构化错误，绝不自动重放。
   - `grid.read`（`grid_selection`）：读取当前活动结果网格的可见列与选区快照（排除隐藏列），受 10,000 行 / 16 MiB 上限约束。
   - `editor.write`（`insert_text`）：向当前活动查询编辑器插入文本，支持在 `ScriptView` 占用窗口更新槽位时自动退避 `cx.defer`。

3. **跨线程流式桥接与 M6 `FormatRegistry` 集成（`naviduck-model::transfer` / `naviduck-plugin::{bridge,formats}` / `naviduck-transfer::ui`）**
   - 在 `FormatMeta` 增加 `api_version: u32`（内置格式默认 `1`），manifest 校验发现格式声明 `api_version != 1` 时拒绝加载并标注版本不兼容。
   - 实现 `PluginBridge`（`StreamSender`/`StreamReceiver` 有界队列、`MAX_BRIDGE_CHUNK_BYTES = 16 MiB`、30s 空闲超时、非阻塞 `try_recv_chunk`）与 `PluginTransferFormat` / `PluginStreamExporter`：
     - 支持在「导出结果集」、五步「导出向导」和八步「导入向导」中流式分块读写；
     - 通过 `CancelFlag` 响应中途取消并向 JS 投递 `{ type: "cancel" }`；
     - 导出走同目录临时文件原子写入，导入预览由 Rust 侧读取文件样本；
     - 插件停用或重载时调用 `unregister_source(&Source::Plugin(...))` 从 `FormatRegistry` 清除格式。
   - `TransferFormat::options_schema` 与 `CustomOptionsState` / `render_custom_options` 渲染插件格式声明选项并持久化 `FormatOptions::CustomJson`；打开已保存向导配置时若格式未安装、已停用或版本不兼容，`Alert::error` 提示不可用并禁用「下一步」/「开始」，绝不静默回退 CSV 或覆写原配置。

4. **非本切片范围确认**
   - 未实现切片 3 Dock 面板（`PluginPanel` / `ShellRoot` 共存）与声明式单元格格式化器（`F-PLUG-005` / `F-PLUG-007`）；未实现切片 4 JS 数据库驱动（`F-PLUG-006`）。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 单元与集成测试（`naviduck-plugin`） | `cargo test -p naviduck-plugin --lib`、`cargo test -p naviduck-plugin --test slice2_apis` | 通过（lib 7 项、`slice2_apis` 3 项，覆盖 `connections.read` 脱敏、权限越界拒绝、`query.execute` 审计来源/`CancelHandle` 取消/`outcome_unknown` 仅调用一次、`PluginTransferFormat` 分块导出导入往返与 `CancelFlag` 中途取消） |
| M6 向导 UI 与失效配置守卫 | `cargo test -p naviduck-transfer --test dialogs` | 通过（9 项全过，含插件自定义选项渲染传递与失效格式保存配置拦截） |
| 菜单锚点、右键菜单与实时切换 UI | `cargo test -p naviduck --test plugins_slice2` | 通过（覆盖主菜单锚点、语言切换刷新、网格与导航器右键菜单、编辑器文本插入） |
| 浅深色截图测试与目测 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过；已逐张查看 `m5-unavailable-format-{light,dark}.png`、`m5-plugin-format-options-{light,dark}.png`（无截断遮挡、错误横幅与禁用按钮在浅深色下对比清晰） |
| 全量工作区测试 | `env -u CARGO_TARGET_DIR cargo test --workspace` | 通过（0 failures） |
| 格式与静态检查 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 全部通过（0 warnings / 0 errors） |
| 依赖审计 | `cargo deny`、`cargo audit` | 本机未安装对应二进制，留待 CI `security-audit` workflow 执行 |
| 实库容器测试 | Docker MySQL / MariaDB / PG live | 未运行（本切片未修改原生驱动或方言 SQL 生成，留待 CI `integration` workflow 验证） |
