# M5 切片 1 验收记录：插件加载、管理、授权与最小 JS 命令闭环

- 分支：`m5-slice-1-plugin-skeleton`
- 规格：[docs/design/03-plugin-api.md](../design/03-plugin-api.md)（切片 1）
- 覆盖功能：`F-PLUG-001`、`F-PLUG-002`、`F-PLUG-008`、`F-PLUG-003`（命令面板部分）

## 1. 交付范围与架构落地

1. **依赖与隔离运行时接入**
   - 在根 `Cargo.toml` 接入 `gpui-shell = { version = "0.8.1", default-features = false, features = ["quickjs", "components", "gpui-fast"] }`（`gpui-kit` 同步解析到 `0.8.1` / `gpui-pre 0.3.10`）。
   - 为解决 `gpui-shell 0.8.1` 依赖的 `quickjs-jit-stdlib 0.14.1`（`rsa 0.10.0-rc.19`）与 `russh` 之间的 `rsa` 冲突及 `RUSTSEC-2023-0071`，按决策采用工作区内临时补丁 `vendor/quickjs-jit-stdlib`（应用上游 PR #46 升级 `rsa 0.10.0`）配合 `naviduck-db` 升级 `russh 0.66`。
   - 新建 `crates/naviduck-plugin`，独立承载发现校验、授权状态机、快捷键冲突守卫、`ShellRuntime` / `ScriptView` 封装及偏好设置 / 授权对话框 UI。

2. **插件目录发现与双 manifest 严格校验（`naviduck-plugin::manifest`）**
   - 从 `<config_dir>/plugins/*/` 发现含 `gpui-shell.json` 与 `naviduck.json` 的插件目录；缺失任一清单、目录或 `entry` 路径越界（`..` 或符号链接逃逸）、重名 ID、未知字段均标记为 `Invalid`；`api != 1`（含带未来扩展字段的 `api: 2`）与 `shell-version` 不兼容标记为 `Incompatible`；校验失败仅隔离单个插件，不阻塞应用启动与其余插件。

3. **`plugins.json` v1 持久化与配置迁移（`naviduck-model::plugins` / `migration`）**
   - `PluginsFile` 顶层自带 `"version": 1`，纳入 `ConfigKind::Plugins` 迁移管线，保存 `enabled`、`manifest_hash`、逐项 `GrantedCapabilities`、`GrantedPermissions` 与 `last_error`，不保存秘密；损坏自动备份 `.bak`，高版本只读拒绝覆写。

4. **授权模型与双重能力对话框（`naviduck-plugin::ui`）**
   - 新发现插件默认 `enabled: false` 且零 JS 执行。首次启用或 `manifest_hash` 变化时弹窗分栏展示 `gpui-shell` 系统能力与 `naviduck` 领域权限（附本地未签名插件风险提示），允许逐项取消勾选；加载 `ScriptView` 时冻结交集后的 `gpui_shell::Capabilities`；修改或撤销后自动重载或停用清理。

5. **最小 JS 命令闭环与生命周期隔离（`naviduck-app-state::registry` / `naviduck-plugin::{host,runtime,shortcuts}`）**
   - 扩展 `CommandInfo`（`CommandTitle::LocalizedMap`、`CommandKeywords`、`Arc` 闭包的 `CommandAction`/`CommandEnabled`）与 `RunPluginCommand { plugin_id, command_id }`；插件命令强制以 `<plugin_id>/` 为前缀。
   - 快捷键解析（`KeyBinding::load` / `Keystroke::parse_with_os`）与保留表比对，冲突（如 `cmd-w` / `secondary-w`）时拒绝绑定并记录告警，绝不覆盖内置快捷键。
   - 实现 `HostModule("naviduck")` 基础函数（`api_version`、`locale`、`notify`、`respond`、`next_event`）；插件运行时锚定主窗口，macOS 关掉最后一个主窗口时暂停卸载 JS 运行时、重开恢复，退出应用时 `shutdown_all`，重开偏好设置窗口不重复加载已启用插件；停用/重载立即调用 `unregister_source(&Source::Plugin(...))` 并清理 `KeyBinding`。

6. **非本切片范围确认**
   - 未实现切片 2 菜单/业务 API 与 M6 `FormatRegistry` 插件桥接、未实现切片 3 Dock 面板（`PluginPanel` / `ShellRoot`）与单元格格式化器、未实现切片 4 JS 数据库驱动。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 单元与回归测试（model / app-state / plugin） | `cargo test -p naviduck-model -p naviduck-app-state -p naviduck-plugin --lib` | 通过（model 31、app-state 31、plugin 6） |
| Headless UI 闭环测试 | `cargo test -p naviduck --test plugins` | 通过（覆盖首次授权/逐项取消、JS 异常隔离、`cmd-w` 冲突拒绝、`hello-sample` 命令面板执行与 `notify`/`respond`、重开偏好设置不重载、停用清除/重启用、撤销重弹窗、末窗关闭暂停/重开恢复、manifest 变更触发重授权） |
| 浅深色截图测试与目测 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过；已逐张查看 `preferences-plugins-{light,dark}.png`、`plugin-auth-dialog-{light,dark}.png`、`command-palette-plugin-{light,dark}.png` |
| 全量工作区测试 | `env -u CARGO_TARGET_DIR cargo test --workspace` | 通过（0 failures） |
| 格式与静态检查 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 全部通过（0 warnings / 0 errors） |
| 安全/许可审计 | `cargo deny`、`cargo audit` | 本机未安装 `cargo-deny` 与 `cargo-audit`，待 CI workflow 执行 |
| 实库容器测试 | Docker MySQL / MariaDB / PG live | 未运行（本切片未改动数据库方言/传输驱动行为，待 CI 执行） |
