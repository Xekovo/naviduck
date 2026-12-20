# M7 切片 4 验收记录：图表导出与打印、数据字典、模型自动恢复

分支：`m7-slice-4-export-dict-recovery`
规格：[70-models-er.md](../design/70-models-er.md)（§1、§5.2、§11、§12、§14、§16、§17）
Design Tokens：[02-design-tokens.md](../design/02-design-tokens.md)（`model.*`、`dictionary.*`）

## 1. 实现范围

1. **图表离屏导出、全屏预览与 macOS 打印（`F-MDL-009`）**
   - 导出管线（`crates/naviduck-er/src/diagram_editor/export.rs`、`crates/naviduck-ui/src/diagram/{view.rs,export.rs}`）：
     - `DiagramView::to_scene` 输出连线首尾基数标签、维度/数仓角色前缀（`[Fact]`、`[Dim]`、`[Bridge]` 等）、对比度标题文字颜色及 `PK`/`FK`/`•` 行标记；校准 SVG 文本基线并补齐分页 `to_pdf_with_progress`（按纸张尺寸切页渲染并支持 `AtomicBool` 中途取消）。
     - 在工具栏「导出图表到…」、`File > Export To ▸`（图元编辑器外置灰）及 `Diagram > Export Diagram To ▸` 接入 `PNG…` / `SVG…` / `JPG…` / `PDF…`：弹出默认命名路径选择、后台线程编码、可取消进度弹窗及同目录临时文件原子写入（`write_atomic_export`）。
   - 全屏演示预览（`NAVDiagramPresentationView`）：
     - 图表工具栏全屏按钮、`Diagram > Fullscreen Preview` 与 `ToggleDiagramPresentation` 触发演示模式，隐藏窗口标题栏、菜单栏、主工具栏、Dock 选项卡与侧边栏、状态栏、工作区顶栏与内部选项卡及图表工具栏/对象栏/属性栏，仅保留可缩放/平移的画布与退出提示浮层；按 `Esc` 或点击「退出预览」还原进入前的停靠窗格、全屏与属性栏可见性（跨 `MainWindow` 与 `PoppedOut` 均生效）。
   - macOS 独占打印入口：
     - `File > Print…`（`⌘P`）与 `Diagram > Print…`（`⌘P`）仅在 `cfg!(target_os = "macos")` 注册和展示（Linux / Windows 菜单与命令目录不出现）；经 `DiagramPrintHook`（`crates/naviduck/src/print_macos.rs`）以 `NSPrintOperation` + `NSPDFImageRep` + 自定义 `NSView` 渲染分页临时 PDF 并打开系统打印面板，结束、取消或失败后均删除临时 PDF。
2. **维度与数据仓库画布增强（`70-models-er.md` §1、§5.2）**
   - `PlacementTool::Table(TableRole)` 与 `SelectTableRoleTool`：在维度（Fact / Dimension / Bridge / Outrigger）和数据仓库（Hub / Link / Satellite / Point-in-time / Reference）模型图表工具栏「表」按钮旁提供角色选择器菜单，点画布直接放置对应角色表，未显式选色时按角色默认标题配色，并在图表对象侧栏与卡片标题展示角色徽标。
3. **模型数据字典编辑器与 HTML 生成器（`F-MDL-010`）**
   - 替换切片 1 在 [workspace.rs](../../crates/naviduck-er/src/workspace.rs) 的数据字典占位视图，完整实现 `DictionaryEditorView`（`crates/naviduck-er/src/dictionary/`）：
     - `616×699pt` 设计区、`34pt` 顶栏（生成按钮 + 源模型选择器）与 6 页签：模板（Standard / Simple / Modern / Detailed 4 套内建模板预览）、封面（开关/文本/徽标与自定义背景图像 base64 内嵌）、目录（开关与说明）、页眉与页脚（面包屑/左页脚/页码与字体）、主体内容（节开关/介绍文本/全部或子集对象复选与搜索/字体）及纸张（纸张预设、自定义尺寸、方向、四向页边距、背景模式）。配置全部持久保存在 `.nmodel` 的 `DataDictionaryDoc::config`。
     - 生成对话框与文件输出：默认文件名 `DataDictionary_YYYYMMDDHHMMSS.html`，支持时间戳、覆盖现有文件（默认拒覆盖并提示）、遇错继续、可取消后台生成与原子落盘；完成后展示输出路径、成功对象数并支持打开文件/打开所在文件夹；失败保留既有配置与错误日志。自包含 HTML 含内联 CSS、`@page` 规则、可点击目录锚点、转义表名、角色徽标与视图/函数 DDL。
4. **模型工作区自动恢复与偏好设置（`F-PREF-008`）**
   - 在 `Settings` 新增 `model_autosave_secs: Option<u32>`（默认 `Some(30)`），偏好设置「自动恢复」页增加「自动保存已修改的模型工作区」单选组（每 15 秒 / 30 秒 / 1 分钟 / 3 分钟 / 5 分钟 / 永不）。
   - `crates/naviduck-er/src/recovery.rs` 定时原子写 `config_dir()/autosave/models/<workspace_id>.nmodel`（保留完整 `WorkspaceDoc`、已打开内部选项卡、激活页签与当前选择），当设置为永不时跳过；`on_app_quit` 调用 `naviduck_er::flush_on_quit(cx)`；保存 / 另存 / 关闭选择「不保存」时清理快照；启动时在 `naviduck_query::check_recovery_then` 之后串联 `naviduck_er::check_recovery` 对话框，仅恢复比磁盘源文件更新的快照，并以可编辑脏态还原且不覆盖原 `.nmodel` 文件（直到用户显式保存）。

## 2. 检验结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式与静态检查 | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| 脚本检查 | `scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 全部通过 |
| 命令目录与快捷键 | `cargo test -p naviduck --test command_catalog` | 通过（macOS 149 项内置命令 / 非 macOS 148 项） |
| 资产图标与图表渲染 | `cargo test -p naviduck-ui --lib`、`cargo test -p naviduck-ui --test diagram` | `21 passed`（含 `every_icon_used_in_the_sources_loads`）、`5 passed` |
| 偏好设置 UI | `cargo test -p naviduck --test preferences_entry` | 通过（含模型工作区自动恢复间隔切换） |
| `naviduck-er` 单元测试 | `cargo test -p naviduck-er --lib` | `21 passed`（含模板 HTML 渲染、覆盖保护与自动恢复时间戳新旧校验） |
| `naviduck-er` UI 集成测试 | `cargo test -p naviduck-er --test er_ui` | `17 passed`（含 `slice4_*` 4 项新增：维度角色放置、PNG/SVG/JPG/PDF 导出及失败回显/全屏 Esc 还原/打印钩子清理、字典 6 页签与持久化、推进时钟自动保存/Never 跳过/退出 flush/重启恢复） |
| 其余工作区包全量回归 | `cargo test -p naviduck --lib`、`cargo test -p naviduck-headless -p naviduck-schema -p naviduck-session -p naviduck-sql -p naviduck-sql-log -p naviduck-sqlite -p naviduck-transfer -p naviduck-ui -p naviduck-util` | `env -u CARGO_TARGET_DIR cargo test --workspace` 前段通过，唯一例外是既有 `naviduck-redis` 单测 `ssl_switches_the_rustls_connector` 在无头 macOS 进程触发系统钥匙串信任设置 `Os(Error { code: -36 })`；其余工作区全部包均已单独跑通并通过 |
| 浅深色截图 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过；逐张目测 `m7-diagram-dimensional-*`、`m7-dictionary-editor-*`、`m7-dictionary-generate-dialog-*`、`m7-model-recovery-dialog-*`、`m7-prefs-autorecovery-*` 浅深色共 10 张 |
| Release 画布与导出目测 | `env -u CARGO_TARGET_DIR cargo run --release -p naviduck-ui --example diagram_spike` | 通过；0/120 帧超 16.6ms（Hybrid drag avg 594.8µs / zoom 638.1µs / pan 572.2µs），并目测 `target/diagram-spike/diagram-spike.{png,jpg,svg}` 中文与正交连线无裁切错位 |
| 依赖许可证与漏洞审计 | `cargo deny --all-features check`、`cargo audit` | 本机未安装 `cargo-deny` / `cargo-audit`（本次仅新增 `Cargo.lock` 既有 `objc2-app-kit` / `objc2-foundation` 的编译特性，未引入新三方 crate），交由 CI `security-audit` 工作流复验 |
