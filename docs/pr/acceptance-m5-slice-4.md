# M5 切片 4 验收记录：JS 数据库驱动（`F-PLUG-006`）

- 分支：`m5-slice-4-js-drivers`
- 规格：[docs/design/03-plugin-api.md](../design/03-plugin-api.md)（切片 4）
- 覆盖功能：`F-PLUG-006`（JS 数据库驱动）

## 1. 交付范围与架构落地

1. **`DriverInfo` 与连接默认属性模型（`naviduck-db` / `naviduck-model` / `naviduck-session`）**
   - 将 `naviduck_db::DriverInfo::icon` 从 `&'static str` 升级为 `Cow<'static, str>`，新增可选 `default_host`、`default_user`、`default_database` 与 `visible_fields`，同步更新所有内置驱动与测试替身。
   - `Connection::new_with_defaults` / `Connection::suggested_name_for` 与 `DriverRegistry::new_connection` / `supports_network` / `file_based` 统一从驱动元数据解析默认主机、端口、用户名、初始数据库与网络能力，覆盖新建连接、URI 解析、表单与导航树信息页。
   - `naviduck-model::plugins` 新增 `PluginDriverFamily`（API v1 仅开放 `relational`）与 `PluginDriverDecl` manifest 架构。

2. **插件本地图标资产与渲染安全（`naviduck-ui::assets` / `naviduck-plugin::manifest` / `naviduck-connection` / `naviduck-navigator`）**
   - 新增默认插件驱动彩色图标 `crates/naviduck-ui/assets/icons/db/plugin.svg`，在 `NaviduckAssets` 建立 `plugin-asset://<plugin_id>/<rel_path>` 内存资产存储与 `embedded_image` 辅助函数（防止 GPUI `img()` 将自定义 scheme 当作远程 URI，统一走 `AssetSource::load`）。
   - `naviduck-plugin::manifest` 在发现阶段校验驱动 ID 唯一性、关系型限制与相对图标路径（拒绝绝对路径、`..`、符号链接逃逸、非白名单扩展名及超大文件）；停用或卸载插件时随 `unregister_plugin_assets` 清理资产缓存。

3. **`JsDriver` / `JsSession` / `JsDialect` 与宿主生命周期（`naviduck-plugin::{bridge,formats,drivers,host}`）**
   - 实现 `JsDriver`（命名空间 `<plugin_id>/<driver_id>`、`Source::Plugin`）、`JsDialect`（`table_designer: false`，只读 SQL 引用与说明支持）及 `JsSession`（实现 `Driver`、`Session` 与 `Relational` 目录八方法：数据库/表/视图/函数/事件/列/索引/DDL）。
   - 支持分块结果流（`DriverColumnChunk` / `ResultMeta` / `read_export_batch`）、大整数字符串保真、`CancelHandle` 双向取消（`cancel_tx` + `bridge.push_cancel` + `op: "cancel"`）、`outcome_unknown` / `disconnected` 非重放语义，以及经 `naviduck_db::log::logged` 记录的脱敏执行日志（明文密码/SSH 短语绝不落日志）。
   - 实现严格凭据隔离：秘密字段仅随所属驱动的 `driver.connect` 调用下发一次，不通过通用扩展 API 暴露给任何其他插件或跨驱动查询。
   - `PluginHost::unload_runtime_and_commands` 在关闭 QuickJS VM 之前先通过 `Sessions::close` 安全关闭所有使用 `<plugin_id>/*` 驱动的活动会话，使表查看器随 `Closed` 关窗、`QueryEditor` 保留文档并清空实库连接，再注销 `DriverRegistry` 与图标资产。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| QuickJS + Mock HTTP SQL 端到端与凭据隔离 | `env -u CARGO_TARGET_DIR cargo test -p naviduck-plugin --test slice4_drivers` | 2/2 通过（覆盖成功连接、错误密码鉴权失败、目录八方法、分块结果、大整数字符串保真、执行中 `CancelHandle` 取消、`outcome_unknown` 不重放、停用自动关闭会话，以及跨插件/非驱动读取凭据拒绝与 `network` 权限拦截） |
| 宿主外壳全链路 headless UI 测试 | `cargo test -p naviduck --test plugins_slice4` | 1/1 通过（覆盖 Picker 展示插件驱动与 `plugin-asset://` 图标、新建连接默认端口/用户/库填充、测试连接反馈、连接打开、导航树展开、表查看器浏览、查询编辑器执行、停用后会话与 `TableViewer` 清理及 `QueryEditor` 文档保留） |
| 核心模型/UI/插件单测与集成 | `cargo test -p naviduck-model`、`cargo test -p naviduck-db`、`cargo test -p naviduck-ui`、`cargo test -p naviduck-session`、`cargo test -p naviduck-connection`、`cargo test -p naviduck-navigator`、`cargo test -p naviduck-plugin` | 全部通过（含 `naviduck-model` lib 32、`naviduck-db` lib 14、`naviduck-ui` lib 21 + `truncated` 1、`naviduck-session` lib 9、`naviduck-connection` lib 5 + 4 integration、`naviduck-navigator` lib 25 + 4 integration、`naviduck-plugin` lib 8 + `coexistence_verify` 2 + `slice2_apis` 3 + `slice3_panels` 3 + `slice4_drivers` 2） |
| 工作区其余 crate 测试 | `cargo test -p naviduck`、`cargo test -p naviduck-schema ...` | 除 `naviduck-redis::config::tests::ssl_switches_the_rustls_connector`（本机 macOS 信任设置读取 `-36 I/O error`，与 M5 无关）外，其余所有 crate 单测与集成测试均通过 |
| 浅深色截图与目测 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过；逐张目测 `m5-js-driver-picker-{light,dark}.png` 与 `m5-js-driver-form-{light,dark}.png`，`ClickHouse JS` 本地 SVG 图标、选中高亮、默认端口 `8123` / 用户 `analyst` / 初始数据库 `analytics` 及深浅色对比度正常 |
| 格式与静态检查 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`bash scripts/check-raw-px.sh`、`bash scripts/check-i18n.sh`、`bash scripts/check-dialect-branches.sh`、`bash scripts/check-deps.sh` | 全部通过（0 warnings / 0 errors） |
