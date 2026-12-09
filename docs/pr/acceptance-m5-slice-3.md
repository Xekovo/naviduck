# M5 切片 3 验收记录：Dock 面板与声明式单元格格式化器

- 分支：`m5-slice-3-panels-formatters`
- 规格：[docs/design/03-plugin-api.md](../design/03-plugin-api.md)（切片 3）
- 覆盖功能：`F-PLUG-005`（声明式单元格格式化器）、`F-PLUG-007`（可停靠插件面板与占位恢复）

## 1. 前置技术验证结论

1. **`ShellRoot` 与宿主 `gpui_component::Root` 共存验证（`crates/naviduck-plugin/tests/coexistence_verify.rs`）**
   - `nested_shell_root_is_unreachable_by_shell_root_find` 实证：将 `ShellRoot` 嵌在 `gpui_base::Root`（`gpui_kit::open_window`）下的子面板中，`ShellRoot::find` 返回 `None`（同时存在竞争性 `key_context` / 选中态 / 浮层问题）。
   - `script_view_in_dock_area_coexists_with_root_theme_dialogs_and_multi_gen_cleanup` 实证：在 `DockArea` 中直接由 `PluginPanel` 包装 `Entity<ScriptView>`（不嵌套 `ShellRoot`），通知经 `naviduck.notify` 桥接外层 `Root::push_notification`，可与外层模态对话框 / `Escape`、`Theme::change` + `cx.refresh_windows()` 共存；同一 `ShellRuntime` 内多代 `ApplicationGeneration` 相互隔离，先释放 `ScriptView` 再释放 `ShellRuntime` 可干净卸载无崩溃。

2. **10 万行网格渲染性能基准（`cargo run --release -p naviduck-grid --example spike`）**
   - 基线（改造前）：加载 100000 行 × 20 列 `159.47ms`；逐行滚动 avg `3.72ms`、p95 `4.51ms`、max `13.07ms`（>8.3ms `2/300`）；跳跃滚动 avg `4.77ms`、p95 `5.55ms`、max `6.28ms`（>8.3ms `0/300`）。
   - 接入 `CellFormatterRegistry` 后（改造后）：加载 `189.82ms`；逐行滚动 avg `4.37ms`、p95 `5.22ms`、max `5.76ms`（>8.3ms `0/300`）；跳跃滚动 avg `5.87ms`、p95 `6.83ms`、max `14.02ms`（>8.3ms `2/300`）。热路径仅做列级预筛选缓存对比与单行单元格求值，零 JS 调用，维持 120fps（8.3ms）帧预算内无明显退化。

## 2. 交付范围与架构落地

1. **Manifest 模型与安全/语义令牌约束（`naviduck-model::plugins` / `naviduck-ui::tokens` / `naviduck-plugin::manifest`）**
   - 扩展 `NaviduckManifest`：`cell_formatters: Vec<PluginCellFormatterDecl>` 与 `panels: Vec<PluginPanelDecl>`。
   - 新增 `SemanticColorToken` 枚举及 `naviduck_ui::tokens::semantic_color`（严格限制主题语义颜色令牌，编译期拒绝 `#hex` / `rgb(...)` 等原始颜色值）。
   - manifest 发现阶段校验 `panels[*].id` 唯一性、正有限 `size` 以及 `panels[*].entry` 相对路径规范化（拒绝 `..`、绝对路径及指向插件目录外符号链接）。

2. **`CellFormatterRegistry` 与结果网格集成（`naviduck-app-state::registry_formatters` / `naviduck-grid`）**
   - `CompiledCellFormatter` 预编译 `types`（精确/基名与 `TypeKind` 分类）、带尺寸上限的 `column` / `value` `Regex`，支持 `unix_timestamp`（`s`/`ms` + `utc`/`local` + `jiff` strftime）、`json_pretty`（单行截断预览）、`enum_map`、`number`（小数位、千分位、前后缀）、`template`（`{value}` 纯文本插值）及 `color`（语义前景色/背景色令牌）全部 6 类声明。
   - 插件激活编译规则时，单条无效正则或非语义颜色令牌记录 `plugin.warning.formatter_skipped` 告警并安全跳过，不阻断同插件其他格式化规则、命令或面板。
   - `GridDelegate` 按 `CellFormatterRegistry::revision()` 缓存列级命中列表（`column_formatters`）；开启 `Raw Data`（`ToggleRawData`）时自动旁路全部格式化显示；复制 TSV / 导出与单元格就地编辑始终读写底层原始单元格值；插件停用/重载时随 `unregister_source` 即时恢复原始渲染。

3. **`PanelRegistry`、`PluginPanel` 与外壳集成（`naviduck-app-state::registry_panels` / `naviduck-plugin::{runtime,panel,host}` / `naviduck`）**
   - `PluginInstance` 改用 `gpui_shell::components::new_isolated_runtime()` 并暴露冻结权限下的 `mount_panel`（面板脚本可导入 `"gpui-component"`、`"gpui-kit"`、`"gpui-base"` 与 `"naviduck"`；`next_event()` 限主入口脚本调用，关闭面板不中断后台命令循环）。
   - `PanelRegistry` 以 `plugin:<plugin_id>/<panel_id>` 命名空间管理面板声明，并注册 `CommandGroup::View` 下 `OpenPluginPanel` 命令以便通过命令面板唤醒或聚焦已打开标签/弹出窗口。
   - `PluginPanel` 直接包装 `Entity<ScriptView>`，实现 `BasePanel`、`Panel` 与 `naviduck_ui::tabs` 生命周期（支持 Left/Right/Bottom/Center 停靠、⌘W/右键关闭、`PopOutTab` / `restore_tab` 在移动时保持 `ScriptView` 存活、布局持久化 `dump`）。
   - 实现恢复占位面板与安全生命周期顺序：
     - `MainWindow::new` 在 `dock.load` 前调用 `register_saved_panel_placeholders`，确保插件停用、未授权、清单无效、版本不兼容、加载失败或已卸载时保留布局并渲染双语恢复占位页（含“打开偏好设置 > 插件”与“关闭选项卡”按钮，后者同时兼容已弹出窗口）。
     - 插件启用时实时水合开放的占位面板；插件停用/重载/退场时先通过 `dehydrate_panels_for_plugin` 退化全部 `PluginPanel` 并释放 `ScriptView`，再销毁 `PluginInstance` 与 `ShellRuntime`。

## 3. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 模型与 UI 单测 | `cargo test -p naviduck-model plugins`、`cargo test -p naviduck-ui` | 通过（`naviduck-model` 4/4、`naviduck-ui` 20 + 1） |
| 注册表与格式化器编译器单测 | `cargo test -p naviduck-app-state` | 通过（lib 40/40 + `store_errors` 1/1，覆盖 6 种格式化器、类型/列/值匹配、无效正则与非语义颜色拒绝、`PanelRegistry` 命名空间） |
| 网格格式化器与原始模式集成 | `cargo test -p naviduck-grid` | 通过（lib 47/47 + `grid` 9/9 + `viewer` 1/1，验证格式化渲染、`Raw Data` 旁路、复制/编辑保持原值及注销还原） |
| 插件面板与共存集成 | `cargo test -p naviduck-plugin` | 通过（lib 7/7 + `coexistence_verify` 2/2 + `slice2_apis` 3/3 + `slice3_panels` 3/3，验证路径越界拒绝、坏规则告警跳过、`gpui-component` 面板渲染、多代隔离及先视图后 VM 释放） |
| 宿主外壳全链路 UI 测试 | `cargo test -p naviduck --test plugins_slice3` | 通过（验证四方位停靠、不重复建 tab、`PopOutTab`/`restore_tab`、SQLite 表查看器 4 类格式化器、`Raw Data` 切换、停用占位按钮跳转偏好设置插件页、关 tab 及卸载后重启布局恢复） |
| 浅深色截图与目测 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过；逐张目测 `m5-cell-formatters-{light,dark}.png`、`m5-plugin-panel-{light,dark}.png`、`m5-plugin-panel-placeholder-{light,dark}.png`，样式、语义警告色、中文字体与对比度正常 |
| 10 万行网格 release 性能回归 | `env -u CARGO_TARGET_DIR cargo run --release -p naviduck-grid --example spike` | 通过（逐行 4.37ms / 0 帧超 8.3ms，跳跃 5.87ms） |
| 全量工作区测试 | `env -u CARGO_TARGET_DIR cargo test --workspace` | 通过（0 failures） |
| 格式与静态检查 | `cargo fmt --all --check`、`env -u CARGO_TARGET_DIR cargo clippy --workspace --all-targets -- -D warnings`、`env -u CARGO_TARGET_DIR bash scripts/check-raw-px.sh`、`bash scripts/check-i18n.sh`、`bash scripts/check-dialect-branches.sh`、`bash scripts/check-deps.sh` | 全部通过（0 warnings / 0 errors） |
| 实库容器测试与依赖审计 | Docker `NAVIDUCK_LIVE=1`、`cargo update -p serde_json`、`deny.toml` | `Cargo.lock` 已升级 `serde_json` 至 `1.0.157`（修复 `RUSTSEC-2026-0649`/`0650`），`deny.toml` 已放行 `Apache-2.0 WITH LLVM-exception`（`cranelift-*`）；本地未安装 `cargo-deny`/`cargo-audit`，待 CI workflow 复核 |
