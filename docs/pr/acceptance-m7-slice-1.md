# M7 切片 1（工作区与画布）验收记录

分支：`m7-slice-1-workspace-canvas`
对应规格：[docs/design/70-models-er.md](../design/70-models-er.md)（§4–§6，`F-MDL-001`–`F-MDL-004`）

## 1. 完成范围

- **`naviduck-util::diagram`**：拆分纯几何、正交/曲线路由、纸张规格与 Sugiyama 分层自动布局为 `mod`/`routing`/`paper`/`layout` 模块。
- **`naviduck-ui::diagram` 与外壳基础**：
  - 落地 17 套 ER 自绘形状 SVG（`crates/naviduck-ui/assets/icons/er/`）、`ShapePalette`/`render_shape_item`、`DiagramView` 混合画布与就地编辑覆盖层、`DiagramOverview` 缩略导航与缩放条；显式背景填充（黄便签/蓝图层/自定义表头色）按相对亮度自动选择深色或浅色前景文字对比度。
  - 在 `crates/naviduck-ui/src/tokens.rs`（`tokens::model`、`tokens::diagram`）与 `docs/design/02-design-tokens.md` 登记实测 token；新增 `MenuSurface::ModelWorkspace` 与 `tabs::set_model_surface`。
- **`naviduck-er` 文档与面板**：
  - `.nmodel` v1 持久化与原子保存、目录列表、工作区搜索过滤、离线 DDL 预览与按方言类型推导（`parse_inline_field`）。
  - `ModelListPanel`：读取内部 `config_dir()/models/`，支持新建、打开外部 `.nmodel`、重命名、确认删除与在访达中显示。
  - `ModelWorkspacePanel`：32pt 顶部工具栏（新建模型/图表/数据字典、类别筛选 `全部/模型/图表/数据字典`、详细/图标视图、过滤搜索与保存/属性栏开关）、详细信息与图标双视图、右属性窗格（`FormRow::hug_label` + 单行 `truncated`）、内部项目选项卡与脏关闭守卫、Save/Save As/Save As External。
  - `NewModelDialog`：支持 Conceptual / Logical / Physical，Physical 可选建模方法与关系型目标数据库/版本。
  - `ModelEditorView`：三栏布局（150pt 模型树 / 中央设计区与常规·DDL 页 / 213pt 属性栏），支持概念/逻辑实体及关系与继承、物理表/视图/函数、表角色（Dimension / Fact / Snowflake）与删除级联清理引用图表。
  - `DiagramEditorView`：66pt 顶部工具栏（含工具条横向滚动容器）、163pt 图表对象侧栏、画布与 17 种形状面板（142×271）、289pt 属性检查器与 244pt 概览导航器、自动布局选项弹窗（`AutoLayoutDialog`）、对齐分布/组合/解组/锁定/Z 序/自适应大小/重排连接件/剪贴板/右键菜单与 10 MiB 图像放置限制。
- **外壳集成（`crates/naviduck`）**：
  - 注册 `ModelListPanel` / `ModelWorkspacePanel`、主工具栏「模型」按钮（`objects.models`）、`File > New > Model Workspace…`、`File > Open External File > Model…`、`Model` 与 `Diagram` 菜单、快捷键与 `MenuCatalog` 命令条目。

## 2. 本切片未包含项（按规格顺延后续切片）

- 模型转换向导与正向/逆向工程（`F-MDL-005`、`F-MDL-006`、`F-MDL-007`、`F-MDL-008`、模型转换）：分别归属切片 2 与切片 3。
- 工作区内「新建数据字典」当前仅创建字典文档并打开切片 4 占位页（完整 HTML 生成与模板编辑器归属切片 4 `F-MDL-010`）。

## 3. 验证结果

### 代码检查与静态脚本（终版代码实测）

- `cargo fmt --all --check`：通过（exit 0）。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过（exit 0）。
- `scripts/check-raw-px.sh`：`raw-value check passed`。
- `scripts/check-i18n.sh`：通过（exit 0）。
- `scripts/check-dialect-branches.sh`：通过（exit 0）。
- `scripts/check-deps.sh`：`dependency check passed`。

### 单元测试与 Headless UI 测试（终版代码 `env -u CARGO_TARGET_DIR cargo test --workspace`，沙箱外）

- `naviduck-util`（`--lib`）：44 passed, 0 failed。
- `naviduck-ui`（`--lib`）：21 passed, 0 failed（含 `every_icon_used_in_the_sources_loads`）。
- `naviduck-ui`（`--test diagram`）：5 passed, 0 failed。
- `naviduck-er`（`--lib`）：5 passed, 0 failed（文档往返、搜索过滤、级联清理、类型推导）。
- `naviduck-er`（`--test er_ui`）：5 passed, 0 failed（模型列表与保存刷新、三种模型创建校验、工作区筛选/视图切换/选项卡/脏关闭守卫、逻辑实体设计与级联删除、画布放置/对齐/自动布局/剪贴板/10 MiB 图像拒收）。
- `naviduck`（`--lib` 与 14 个集成测试含 `command_catalog`）：`--lib` 36 passed, 0 failed；14 个集成测试各自 1 passed, 0 failed。
- 全工作区其余非实库测试均通过；未启库时 `naviduck-oracle` `--test live`（1 ignored）与 `naviduck-query` `--lib`（1 ignored）跳过实库项，`snapshot` 目标配置了 `test = false` 需单独运行。

### 浅/深色视觉截图（`env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot`，沙箱外）

- 于最终功能/界面修改完成后（仅早于随后的 `cargo fmt` 与测试/弹窗回调类型别名 clippy 清理）跑通 `snapshot` 并逐张查看 `target/snapshots/` 下新增 12 张 M7 截图（截图不入库）：
  - `m7-model-list-light.png` / `m7-model-list-dark.png`
  - `m7-workspace-detail-light.png` / `m7-workspace-detail-dark.png`
  - `m7-workspace-icon-light.png`
  - `m7-new-model-dialog-light.png` / `m7-new-model-dialog-dark.png`
  - `m7-model-editor-light.png` / `m7-model-editor-dark.png`
  - `m7-diagram-editor-light.png` / `m7-diagram-editor-dark.png`
  - `m7-auto-layout-dialog-light.png`
- 目测发现并已修正三处界面问题，随后重跑截图复验通过：工作区顶部工具栏窄宽度下不再裁切保存与属性按钮；概览属性栏改用 `FormRow::hug_label()` + 单行 `truncated`；图表工具栏改为跨三栏全宽显示，蓝图层与黄便签前景字色按背景亮度自适应。
