# M7 规格：模型和 ER 图

覆盖 F-MDL-001 ~ F-MDL-010、F-OBJ-003（对象选项卡的 ER 图表视图），以及 F-PREF-008 中模型工作区的自动恢复间隔。查询创建工具（F-QRY-013）见 [71-query-builder.md](71-query-builder.md)，两者共用同一套画布基元；五步「数据字典」工具（F-TOOL-004）属 M8，复用本文第 12 节的文档模型与输出规则，不在 M7 范围。

行为来源：`model.html`、`model_*.html` 帮助页；本地 nib `ModelWorkspace*`、`ModelLevelSelectScreen`、`ModelDatabaseSelectScreen`、`ModelConvertGeneralModule`、`ModelImport*`、`ModelExport*`、`ModelSynchronization*`、`ModelAutoLayoutPanel`、`ModelSearchBar`、`ModelAdvancedSearchBar`、`ModelObjectAddPanel`、`ModelPropertyTabModule`、`ERDiagramViewController`、`NAVPropertyFontControl`、`NAVPropertyPaperSizeControl`；`ax:menubar` 的「文件 > 新建 > 模型工作区…」「打开外部文件 > 模型…」。帮助页只给出流程和选项名，尺寸与默认值以下文标注的 nib 数值和暂定值为准；标注「暂定」的在对应切片视觉验收时并排目测补正，并登记到 [02-design-tokens.md](02-design-tokens.md)。

## 1. 范围与分批交付

适用数据库：首版验收针对一期关系型连接（MySQL/MariaDB、PostgreSQL、SQLite）；后来接入的达梦、SQL Server、Oracle 等关系型驱动按方言能力遵循同样的入口规则，但不列入 M7 验收（各自的模型/ER 差异在后续迭代补充）。非关系型对象（MongoDB 集合、预定义对象）和 Redis 模型不在 M7，模型相关入口对非关系型连接不显示。

模型类型与建模方法全部进入规格：概念、逻辑、物理；物理含关系型、维度（事实、维度、桥接、外展）和数据仓库（中心、链接、附属、时间点、参考）。物理模型覆盖表、视图、函数/过程；概念与逻辑模型覆盖实体、属性和关系。维度/数据仓库的表类型在离线建模与正向工程中与普通表等同，只影响图标、画布标题、「新建表」菜单和文档分组（第 5 节）。

| 切片 | 内容 | 退出标准 |
| --- | --- | --- |
| 0 画布技术验证 | 第 2 节的验证项与基准，结论写回第 2 节 | 验证项与实测数字写入规格；不通过则调整方案后再开切片 1 |
| 1 工作区与画布 | 通用画布基元；`naviduck-er` 骨架与 `.nmodel`；模型工作区面板（列表、详细信息/图标视图、搜索、属性）；新建模型窗口；模型编辑器（对象窗格、对象编辑器）；图表编辑器（画布、图元、图层、对齐、自动布局、属性窗格、概览、右键菜单、键盘与剪贴板） | F-MDL-001~004 验收项；浅深色截图；headless UI 测试 |
| 2 逆向与 ER 图表 | 逆向数据库到模型向导；对象选项卡 ER 图表视图（自动生成、缩放、手型、自动布局、拖放新建外键、导出 PNG、纸张大小） | F-MDL-005、F-OBJ-003 验收项；三库实库测试 |
| 3 工程与比较 | 导出模型到 SQL/Script；同步模型到数据库；同步数据库到模型；比较模型工作区；转换模型 | F-MDL-006~008、F-MDL-003 转换验收项；三库实库测试 |
| 4 导出、文档与恢复 | 图表导出 PNG/SVG/JPG/PDF、全屏预览、打印（macOS）；模型数据字典；维度/数据仓库表类型的图元与菜单完善；模型工作区自动恢复（F-PREF-008） | F-MDL-009、010、F-PREF-008 验收项；浅深色截图；退出/恢复回归 |

首版不做：工作区云同步（M12 接入同一 `.nmodel` 和设置）、Navicat 专有模型文件互操作（外部文件只读写 naviduck 自己的 `.nmodel`）、MongoDB 模型对象、图表协作与批注、Linux/Windows 的打印入口。

## 2. 架构与共享画布（切片 0 结论写回本节）

- 新增 GPUI feature crate `naviduck-er`：模型文档、模型工作区、模型编辑器、图表编辑器、工程向导、导出与数据字典。依赖 `naviduck-ui`、`naviduck-app-state`、`naviduck-model`、`naviduck-db`、`naviduck-sql`、`naviduck-schema`、`naviduck-session`、`naviduck-util`，不依赖其他 feature crate。`crates/naviduck` 在 `init` 里调用 `naviduck_er::init`，模型面板按 `naviduck_ui::tabs` 生命周期接入对象窗格。
- 通用画布分两层，三处复用同一套基元，不新增 feature→feature 依赖（`naviduck-query`、`naviduck-navigator` 直接使用 `naviduck-ui` 和 `naviduck-util`，不依赖 `naviduck-er`）：
  - `naviduck-util::diagram`（无 GPUI，纯函数）：视口坐标与缩放换算、网格吸附、对齐与分布、包围盒与命中几何、连线锚点与走线（直线/正交/曲线、端点偏移、重路由）、自动布局（分层布局、节点去重叠、连线避让；输入质量 1~5 与对象距离 1~7）、分页与纸张换算。全部有单元测试。
  - `naviduck-ui::diagram`（GPUI 组件）：通用画布交互元素 `DiagramView`，负责缩放（⌘滚轮/捏合、以指针为中心、⌘0 重置）、平移（手型工具、按住空格）、点击/⇧⌘ 多选/框选、拖动与吸附、缩放手柄、连线端点拖动与吸附高亮、⇧ 点击增删顶点、悬停高亮、双击、右键、键盘微移与 Delete、网格与页面边框绘制、概览（minimap）与缩放条；场景以几何/样式描述（`SceneItem`：矩形、文本、图像、路径、连接线、层级）交给调用方填充。同一份场景描述供屏幕绘制和导出使用。
- 模型语义（图元类型、卡片内容、属性窗格、关系基数、外键）留在 `naviduck-er`；查询创建工具的表卡和连线在 `naviduck-query`；对象选项卡 ER 图表视图的图元在 `naviduck-navigator`。
- 切片 0 技术验证（在 `naviduck-ui` 的样例场景里做，先写代码分支验证，结论与本节的取舍写回本节后再开切片 1）：
  1. 200 个表卡、200 条连线、20 个形状/图像的场景，在 release 下的拖动/缩放帧耗时和 release 基准（目标 16ms 内，按实测写回）；比较「绝对定位子元素」与「`canvas` 直接绘制」的取舍（建议：文本与交互区用子元素或命中表，连线与网格用 `canvas` 路径，与 `explain_visual.rs` 的现有做法一致）。
  2. 中文文本测量与截断在 25%~400% 缩放下的行为；布局/测量缓存的失效键含 `window.rem_size()` 与 zoom。
  3. 离屏导出 PNG 的路径与中文字体/图像（选型时核对许可证，禁止 GPL）；SVG 输出 `<text>` 和嵌入图像；PDF 输出（暂按页面位图嵌入，见第 11 节）。
  4. 拖放/剪贴板/键盘焦点与 `TestAppContext` 的可测性（headless 下坐标换算和点击命中可断言）。
  - 结论写回：选用的绘制方式、依赖清单与许可证、实测帧数、已知限制。

### 切片 0 结论（2026-12-17，验收记录 [acceptance-m7-slice-0](../pr/acceptance-m7-slice-0.md)）

- **绘制方式**：采用混合方案——表卡/形状的矩形、文字与图像用绝对定位的 GPUI 子元素，网格、连线与矢量形状由单个背景 `canvas` 绘制（`naviduck-ui::diagram::SampleDiagram` 的 `Hybrid` 模式）。与「全部在一个 canvas 里绘制」对比：200 表卡 + 200 连线 + 20 形状/图像的场景，release 下（1440×900 headless 窗口，zoom 0.75，`window.draw` 计一帧，不含 GPU present）混合模式拖动/缩放/平移平均 0.59/0.62/0.57 ms、p95 0.64/0.67/0.63 ms、最大 0.80 ms；纯 canvas 模式平均 0.51/0.55/0.49 ms、p95 0.55/0.59/0.55 ms、最大 0.74 ms。两者都远低于 16.6 ms 目标；纯 canvas 每帧只快约 50–80 µs，但需要自己承担文本 shaping/裁剪/焦点与无障碍，因此选混合方案，文本与交互区复用 GPUI 元素，连线、网格、形状走 canvas 路径（与 `explain_visual.rs` 一致）。两种模式截图一致（`target/diagram-spike/diagram-spike-*.png`）。
- **中文文本测量与截断**：`DiagramTextCache` 用 GPUI 文本系统按当前 rem 与 zoom 测量（字号 px = pt × rem/13 × zoom），超宽时二分字符边界加 `…`。真实字体（macOS `PingFang SC`）下「客户订单明细表查询结果汇总统计」在 25%、50%、100%、200%、400% 缩放的整行宽为 48.47、96.93、193.48、371.31、736.02 px，截断到 60 pt 时为 `客户订…`、`客户订…`、`客户订…`、`客户订单…`、`客户订单…`（宽 12.44、24.85、49.08、115.12、227.35 px，均不超过可用宽度）。子像素取整会让高缩放下可容纳的字数略有变化，因此缓存键 `TextKey` 包含 `rem_size`、`zoom`、字号、最大宽度（浮点位模式）、文本与粗体/斜体，任一变化都重新测量；`naviduck-ui` 集成测试覆盖 25%~400% 截断、键区分与命中。
- **离屏导出**：`Scene` 同时供屏幕与导出使用，导出固定白底黑字（`SceneTheme::export`）。SVG 直接由场景生成（`<text>` 带字体族列表 `PingFang SC, Hiragino Sans GB, Heiti SC, Microsoft YaHei, Noto Sans CJK SC, sans-serif` 与字号/粗细，图像以 base64 data URI 内嵌，路径/矩形/椭圆保持矢量）；PNG/JPEG 用同一 SVG 经 usvg + resvg 以 2× 光栅化（fontdb 加载系统字体渲染中文字形，`image` 编码，JPEG 质量 90）；PDF 按纸张大小与内容范围分页，每页渲染为 2× JPEG 位图嵌入最小 PDF（`/DCTDecode`），测试检查页数与 MediaBox。小场景（480×242 pt）release 实测：SVG 1.7 KB/0.23 ms、PNG 35 KB/37 ms、JPG 36 KB/20 ms、PDF 79 KB/47 ms（单页）。导出模块 `naviduck-ui::diagram::export` 不依赖 GPUI，可在后台线程调用。
- **依赖清单与许可证**：`naviduck-ui` 直接新增 `resvg 0.46.0`（Apache-2.0 OR MIT）、`image 0.25.10`（MIT OR Apache-2.0，png/jpeg 编码）、`base64 0.22.1`（MIT OR Apache-2.0）、`serde`（MIT OR Apache-2.0）与 `naviduck-util`；传递使用 `usvg 0.46.0`（Apache-2.0 OR MIT）、`tiny-skia 0.11.4`（BSD-3-Clause）、`fontdb 0.23.0`（MIT）。全部已在 `Cargo.lock` 与 `deny.toml` 的 allow 列表内（gpui-fast 已依赖 resvg/usvg/image），未引入新包，无 GPL。
- **Headless 可测性**：`TestAppContext` 下按世界→屏幕换算坐标 `click_at` 命中表卡、`drag` 拖动并吸附 10 pt 网格、方向键微移 1 pt / ⇧ 方向键 10 pt、Delete 级联删除连线、⌘C/⌘V 经应用剪贴板（JSON 负载）复制粘贴，`Hybrid`/`CanvasOnly` 两种模式均通过；画布根元素用 `test_support()` 观察，`canvas` prepaint 记录画布 bounds 供事件换算。
- **已知限制**：① 帧耗时用 headless `window.draw`（布局与场景/绘制命令构建），不含 GPU present，与其它 spike 口径相同；② 样例未做视口裁剪，切片 1 的 `DiagramView` 按可见区域裁剪图元并在 rem/zoom 变化时重测文本；③ 导出文本基线暂按 `origin.y + 0.8 × 字号` 估算，与屏幕 GPUI 基线有细微差异，切片 4 视觉验收按字体度量校准；④ PDF 首版整图一次光栅化后按页裁剪，超大图表内存为整图位图，必要时切片 4 改逐页渲染；⑤ 纯 canvas 模式下的 2 张示例图像仍用 `img` 子元素（`paint_image` 需先解码为 `RenderImage`）；⑥ 导出依赖系统安装中文字体，无 CJK 字体的环境回退 `sans-serif`。

## 3. 工作区文档与持久化

- `.nmodel` 是 UTF-8 JSON，顶层 `version: 1`。未知版本、缺字段或解析失败时给出具体文件路径和原因，拒绝打开，不覆盖原文件。
- 模型工作区内部存储为 `config_dir()/models/<id>.nmodel`（`NAVIDUCK_HOME` 随配置目录隔离）；「文件 > 保存」原子写回（`naviduck_model::paths::write_atomic`）。外部文件用「文件 > 打开外部文件 > 模型…」选择，单个 `.nmodel`；编辑后「保存」写回原文件，「另存为外部文件…」复制到新路径，「另存为…」写入工作区列表成为内部工作区。
- 文档结构（实现名可在代码中调整，语义固定）：
  - `Workspace { id, name, models, diagrams, dictionaries }`。模型、图表、数据字典的名称在各自类别内非空且唯一；重名时不关闭对话框，在输入框下方提示。
  - `Model { id, name, kind, databases }`。`kind` 为概念、逻辑或物理（`method`: 关系型/维度/数据仓库；物理带目标数据库类型和版本）。模型内按数据库/模式组织对象；创建物理模型时自动建立一个默认数据库/模式并设为默认（名字默认 `Database`，暂定）。
  - 物理对象：表（复用 `naviduck_schema::table_design::TableDesign`，附加 `role`：普通/事实/维度/桥接/外展/中心/链接/附属/时间点/参考）、视图、函数/过程（定义文本和类型，复用 `naviduck_sql::definition` 的分类）。概念/逻辑对象：实体（属性列表：名称、逻辑类型、主键、索引标记、注释）和关系（两端实体与基数）。
  - `Diagram { id, name, default_model, symbol_style, font, options, paper, pages, items, layers, groups }`。图元用稳定对象 ID 引用模型对象，对象可在多个图表中复用；每个图表保存自己的位置、大小、样式、层级、锁定、分组和连线。图表专属图元（笔记、标签、图像、形状、图层）只存在于该图表。
  - 数据字典对象只保存配置（选择的对象和顺序、模板、版式设置），不内嵌生成物（第 12 节）。
- 关闭守卫：工作区内有未保存修改时选项卡标题带 ●，关闭（⌘W、右键关闭、关窗）先询问「是否保存对模型工作区的更改？」，选项为取消/不保存/保存，复用查询编辑器的关闭守卫交互。工作区标题为 `名称` 或外部文件名，不写连接颜色条。
- 工作区里的对象 ID 只在本工作区内使用；比较/合并/逆向/同步都按 (数据库/模式, 对象种类, 名称) 匹配对象，不跨文件假设 ID 相同。删除模型对象时，引用它的图表图元一并移除，删除确认中列出涉及哪些图表（不提供撤销）。

## 4. 模型工作区（F-MDL-001）

- 入口：主工具栏「模型」按钮（`CommandTarget::Workspace` 的 `objects.models` 命令）打开「模型」列表选项卡；「文件 > 新建 > 模型工作区…」直接新建。列表列出 `config_dir()/models/` 内的内部工作区（名称、修改时间），并提供新建、打开外部文件、重命名、删除（确认）和「在访达/资源管理器中显示」（`ax:menubar` 的模型菜单项）。无文件时显示空态说明和新建按钮。
- 打开一个工作区得到一个编辑器选项卡（可弹出为新窗口）。工作区内部布局照帮助页「工作区」：
  - 顶部工作区工具栏（高 `model.workspace.topbar_height` 32pt，nib:ModelWorkspaceDesignViewController/NAVBaseView）：新建模型、新建图表、新建数据字典；右侧类别切换按钮「全部/Model/Diagram/Data Dictionary」的等价集合（图标视图下按类别筛选：全部、模型、图表、数据字典），以及搜索框（200×24pt，nib）和两个 20×20 按钮（视图/筛选，暂定用途：切换到详细信息/图标视图、过滤）。
  - 搜索框支持 `ModelSearchBar`/`ModelAdvancedSearchBar` 的过滤菜单：区分大小写开关（Ignore Case）、包含/开头/完整单词/结尾匹配；过滤当前列表。
  - 内容窗格：详细信息视图为表格（名称、类型、修改时间；行高 19pt，表头 28pt，按列排序——nib:ModelWorkspaceDesignViewController/NAVTableView）和图标视图（缩略图网格，底部或顶部「详细信息/图标」切换，对应帮助页）。空工作区显示引导文案（创建模型或从数据库逆向 / 设计图表 / 正向到数据库，三项动作对应帮助页空态图）。
  - 属性窗格（右侧）：选中工作区或项目时显示常规信息（名称、类型、路径/所属模型）；「查看 > 显示属性」切换。隐藏后不占宽度。
  - 项目选项卡栏：工作区内打开的项目（模型、图表、数据字典）各占一个内部选项卡，位于工作区工具栏下方；关闭项目选项卡回到工作区概览。内部选项卡与主编辑器选项卡互不嵌套；整个工作区选项卡被弹出时内部状态随面板迁移（`naviduck_ui::tabs::removed` 返回 true 时不丢弃）。
- 新建模型窗口（`ModelLevelSelectScreen`，659×483pt，标题 `New Model`）：模型名称输入框；模型类型三个带示意图的选项 Physical / Logical / Conceptual；物理模型显示「建模方法」弹窗（关系型/维度/数据仓库，默认关系型）和「目标数据库」弹窗及「版本」弹窗（从应用已支持的数据库类型和版本中给出，默认 MySQL 8.4 / MariaDB 11 / PostgreSQL 16 / SQLite 3 这类当前支持列表，具体版本项由驱动注册表提供）；逻辑/概念模型隐藏这三项。确定：名称为空或重名时在窗口内提示；物理模型未选数据库时禁用确定。取消/Esc 关闭。新建成功后在当前工作区打开该模型选项卡并设为当前项目。
- 新建图表、新建数据字典使用同一风格的名称输入小窗（名称为空/重名提示；图表新建后打开图表编辑器，数据字典见第 12 节）。
- 单独模型窗口的 `ModelDatabaseSelectScreen`（415×240，已有工作区里新建物理模型时只问名称/数据库/版本）在建物理模型于工作区内时复用同一组字段。

## 5. 模型编辑器与模型类型（F-MDL-003、F-MDL-004）

### 5.1 模型编辑器布局

- 三栏（`ModelWorkspaceModelDesignViewController`）：左模型窗格宽 150pt（nib），中间对象编辑区，右属性窗格宽 213pt（nib）；左栏底部是 28pt 高的模型搜索栏（`ModelAdvancedSearchBar`）。
- 模型窗格是树：模型 → 数据库/模式（物理模型）→ 对象分类（表/实体、视图、函数）→ 对象。右键模型或数据库可「新建数据库」「新建模式」；名称冲突时拒绝。对象工具栏提供新建（按分类）、设计、删除；「连接与模型无关」的前提下按钮不依赖已打开连接。
- 左栏双击对象：打开对象编辑器并在画布中定位对应图元（有帮助页「在图表画布中查找对象」）。对象编辑器占据中间栏；右栏「常规」显示名称、所属数据库/模型、类型、位置/大小（图元属性）和摘要，「DDL」显示该对象的 CREATE 语句预览（模型内生成，不执行）。
- 模型搜索栏过滤树节点：匹配节点保留祖先路径并自动展开；区分大小写/匹配方式菜单同第 4 节。

### 5.2 模型类型与对象差异

- 概念模型核心对象是实体；逻辑模型在实体之外还有关系（基数、可选/必须）。实体编辑器：名称、显示名、注释、属性表格（名称、逻辑类型、主键、索引、注释；添加/插入/删除/上下移）和关系列表。关系在画布上画成连接两个实体的连线，连线两端标注基数（1、0..1、1..N、0..N 等，具体符号样式与图例按 Navicat 并排实测后定，暂定使用 crow's foot 等价文字标注）。
- 物理模型·关系型：表、视图、函数/过程。表的编辑器复用 M4 表设计器的信息结构（字段网格、索引、外键、检查、注释；纯离线草稿，不做迁移预览/执行，改为实时更新模型的 CREATE 预览），字段/约束/索引的解析和编辑调用 `naviduck_schema::table_design`（`TableDesign`、`column_properties`、`edit_column`、`split_field_list`），不另写 SQL 扫描器。视图/函数编辑器用名称 + 定义 SQL 的编辑器（复用查询编辑器的 SQL 高亮/补全组件与 `naviduck_sql::definition` 的分类），保存时只做括号/引号闭合检查，不执行。
- 物理模型·维度：表新增角色子类型：事实（Fact）、维度（Dimension）、桥接（Bridge）、外展（Outrigger）。「新建表」按钮带下拉菜单选择类型，创建后属性里可改。角色影响画布标题的图标/徽标、模型窗格图标、右键「新建表 ▸」子菜单和导出脚本时的注释头（`-- Fact table` 等，暂定英文注释）。
- 物理模型·数据仓库：角色为 中心（Hub）、链接（Link）、附属（Satellite）、时间点（Point-in-time）、参考（Reference）。其余行为同上。
- 表/实体/视图的名称、字段名用方言标识符规则做「警告」而非硬拒绝（离线模型允许草拟暂不合法的名字），保存到数据库前在工程向导中再做错误提示。

### 5.3 模型转换（`ModelConvertGeneralModule`，1020×615pt 模块，窗口壳暂定）

- 入口：工作区「工具 > 转换模型」。内容：源（源工作区/模型信息，只读）→ 目标（目标工作区弹窗、模型名称输入），「Information」说明区，选项区：模型类型（概念/逻辑/物理单选）、建模方法、目标数据库、版本，「转换相关图表」开关。转换按钮（nib 的箭头/确认按钮）生成新模型并打开其选项卡；可转换到当前或其它已打开的工作区。
- 转换规则照帮助页：数据类型自动换算（见下表）；数据库类型之间转换时视图/函数/过程的定义文本不重写；物理模型转逻辑/概念时视图全部转换为实体、函数/过程移除；源数据库为 SQLite 时函数/过程移除；目标数据库为 SQLite 时函数/过程移除。移除的对象在结果提示里列出原因。
- 逻辑类型集合（实体属性和跨库类型换算的中间层）：Integer、BigInt、Decimal(p,s)、Float、Double、Boolean、Char(n)、VarChar(n)、Text、Date、Time、DateTime、Timestamp、Binary、Blob、Json、Other(原名)。物理↔逻辑换算表按方言类型名的规范化结果匹配（`int/integer/smallint/tinyint/bigint` 等按位宽归类，`numeric/decimal`、`real/double precision/float`、`varchar/character varying/text`、`timestamp/datetime`、`bytea/blob`、`json/jsonb` 等）；匹配不到的归为 Other 并保留原类型名，不猜测。
- 转换相关图表：开启时把源图表复制到目标工作区并重映射到新对象（保持位置和样式）；关闭时不复制图表。

## 6. 图表画布（F-MDL-002）

- 图表编辑器布局（`ModelWorkspaceDiagramDesignViewController`）：左对象窗格 163pt（nib，列出本图表用到的对象，底部模型搜索栏；空时显示 `No Items`）；中间画布和顶部工具栏 66pt（nib）；右栏宽 289pt（nib），上半属性（`VFPropertyViewer`），下半概览/导航（`VFNavigationTools`，244pt）。
- 画布顶部工具栏：添加对象的按钮组按模型类型和数据库显示——表/视图/函数、实体；形状面板（`ModelWorkspaceDiagramDesignViewController` 的两个 palette）：对象按钮 32×32、形状面板 142×271、对象面板 134×92，形状共 17 个：线段、箭头、曲线、折线连接件、曲线连接件、矩形、椭圆、用户、数据库、云、触发器、服务器、台式机、笔记本电脑、移动设备、男、女（图标自绘，不用 Navicat 资源）。从工具栏点选图元后点击画布放置；或从左侧对象窗格/模型窗格拖入。自动布局按钮、网格/页面边框/对齐网格开关在「查看」菜单。
- 画布属性（图表自身，右侧属性窗格「常规」）：默认模型；图表符号样式；数据库对象字体；黑白；显示数据库对象注释；显示表字段注释；显示数据库名称；纸张大小（A4/Letter/A3/A5 等，默认 A4 纵向 595×842pt，暂定）；页（横向/纵向页数或页面宽高）。「查看」菜单开关显示网格、显示页面边框、对齐网格（默认网格显示、页面边框显示、对齐网格开，暂定）。
- 画布交互（`naviduck-ui::diagram` 提供，业务侧只接回调）：
  - 缩放：⌘滚轮上/下放大缩小，⌘0 重置 100%；概览窗格有缩放滑块；缩放范围 25%~400%（暂定）。缩放不影响对象坐标，只影响视口变换。
  - 平移：手型工具拖动，或按住空格临时切换手型后再拖动。
  - 选择：单击选中，⇧/⌘ 点击增减选择，空白处拖动框选；选中后显示缩放手柄；方向键微移 1pt（⇧ 方向键 10pt，暂定）；Delete 从图表中移除，⇧Delete 从图表和模型中删除（帮助页快捷键）；双击对象打开其设计器，双击文字进入就地编辑。
  - 对齐与分布：多选时右键「对齐 ▸ 左对齐/居中/右对齐/顶部对齐/居中对齐/向下对齐」；≥3 个对象「分布 ▸ 水平/垂直」；位置计算在 `naviduck-util::diagram`。
  - 自动布局：`ModelAutoLayoutPanel`（500×220pt）：质量滑块 1~5（默认 3）、对象距离滑块 1~7（默认 3）、「Auto diagram dimension」开关、「Auto size tables to fit」开关（默认开），按钮 Default（恢复默认值）/Cancel/OK。「图表 > 自动布局」应用到整个图表或选中对象/图层；对象不重叠，跨连通分量不相交。
  - 层级与组合：置于顶层/置于底层；组合/取消组合（组的边框与整体拖动）；锁定/解锁（锁定对象不能选中拖动但可被点选查看属性）；图层（见下）。
  - 剪贴板：剪切/复制/粘贴（⌘X/C/V），应用内剪贴板保存图元及其模型引用；粘贴在鼠标位置，保持相对布局；从画布复制的表/对象粘贴到文本编辑器给出其 DDL（帮助页提示），纯文本剪贴板写 CREATE 语句。
  - 网格、页面边框与对齐：网格步长 `diagram.grid_size`=10pt（暂定）；对齐网格打开时拖动/缩放/连线路由吸附到网格。
- 图元类型：
  - 表 / 视图 / 实体卡片：标题栏（对象名、颜色、粗体边框开关、样式自动/标准/紧凑——紧凑只显示图标和名称）；标准样式列出字段/属性（主键标记、索引标记、外键标记；注释列按图表属性显示；长列表在卡片内滚动或省略，截断用 `skin::truncated`）。大小可调，可保持纵横比（约束比例）；自动调整大小以适应内容。
  - 外键连线：连接两张表的对应字段，线型（直线/折线/曲线）、宽度、颜色、起止偏移、显示名称/字体/粗体/斜体/基数、虚线/端点样式（与形状共用线型属性）；悬停高亮引用的字段；双击打开外键设计（模型表的外键约束编辑）；右键「前往」（选择被引用表）、「重路由连接组件」（重新选最近锚点）、「选择所有已连接对象」、「选择所有关系」、「从图表中删除/从图表和模型中删除」等（帮助页列表）。跨图表同一外键只画在两端都存在的图表里。
  - 笔记：多行文字、字体/粗体/斜体、颜色、大小、URL（有 URL 时文字变链接样式，点击用 `cx.open_url` 打开，暂定）；标签：单行文字，属性同笔记去掉标题栏内容。
  - 图像：BMP/JPG/JPEG/PNG；插入时用系统文件选择框，或从剪贴板粘贴图像（若平台剪贴板提供图像数据）；显示不透明度、原始大小、约束比例、URL；图像以字节内嵌进 `.nmodel`（单张上限 10 MiB，超出提示，暂定）。
  - 形状：17 种预定义形状（见上）；线条/箭头/曲线可勾选「作为连接组件」：拖动端点靠近对象时吸附（蓝色轮廓高亮），端点绑定到对象后随对象移动重路由；⇧ 点击线条增删顶点；「作为连接组件」的线在对象删除时一并移除。矩形等形状可设边框颜色/宽度、填充样式、大小、约束比例。
  - 图层：`图层` 图元作为容器，容纳的对象随图层移动/缩放/导出；右键菜单按帮助页（剪切/复制/粘贴/保存为图像/选择所有图层/从图表中删除/颜色/调整适合大小/置于顶层/置于底层/组合/锁定/属性）。属性：名称、位置、大小、约束比例、字体、标题位置、颜色。
- 就地编辑字段（帮助页「模型提示和技巧」）：选中表卡或实体卡后单击对象标题进入名称编辑；按 ↓ 进入字段编辑行，输入字段名并按帮助页规则推断类型（`INTEGER` 用于后缀 id/no/num 或含 qty/number/age/count；`DECIMAL(10,2)` 用于 price/cost/salary；`FLOAT` 用于 size/height/width/length/weight/speed/distance；`DATE` 用于含 date/time；其余 `VARCHAR(255)`）；`*` 前缀表示主键（如 `*itemNo:int`）；`:type` 自定义类型（如 `itemName:varchar(255)`）；⇧ 拖动字段重排，⇧ 拖出对象删除字段。类型推断规则集中在 `naviduck-er` 的纯函数里并用表格驱动单测（不按 `Dialect::id()` 分支；按 `Dialect` 的类型方法或能力字段取当前方言的对应类型拼写，现有方法不足以表达长度/精度时在实施切片里补到 `Dialect`）。

## 7. 逆向工程（F-MDL-005）

- 入口：工作区「工具 > 逆向工程 > 逆向数据库到模型」；主窗口导航树已打开的关系型连接/数据库/模式节点右键「逆向数据库到模型…」（自动预选源连接/数据库/模式和「新建模型」），打开向导。
- 向导窗口（`ModelImportWindowController`，800×600pt，标题 `Reverse Database to Model`）：顶部标题栏 72pt，左右为 Source Database 与 Target Database 图标和名称；底部按钮「管理连接」「上一步」「下一步」；末步「开始/关闭」。
- 步骤 1「选择源与目标」（`ModelImportGeneralModule`）：
  - Source：连接下拉（已打开和未打开的关系型连接；未打开时先打开只读连接并加载目录，加载中显示进度，失败显示错误且不可下一步）、数据库下拉、模式下拉（仅 PostgreSQL 等有模式概念的方言显示，按方言能力判断）。Information 区显示连接类型和服务器版本。
  - Target：选择「新建模型」（模型类型、建模方法、数据库类型/版本，字段同第 4 节）或「现有模型」（从已打开的工作区/模型选择；若当前没有工作区则只提供新建模型）。目标的数据库/模式下拉：选择把源对象映射到新模型的哪个数据库/模式；新建模型默认与源数据库同名。
  - 校验：源连接/数据库/目标模型和数据库必填。
- 步骤 2「选择对象」（`ModelImportObjectSelectionModule`）：树表（列：`Name`、`Conflict`；表头 28pt，行高 18pt，底部搜索框），按表、视图、函数/过程分组，支持全选/全不选和展开到字段；`Conflict` 列标出与目标模型已有对象同名的冲突（新建模型无冲突）。下方「Import To Diagram」开关和图表下拉（现有图表或「新建图表」）；开启时导入后把对象加入所选图表或自动建立新图表并自动布局。加载源对象元数据通过 `Sessions::run_rel` 的目录接口：
  - 表：用 `object_ddl` + `naviduck_schema::table_design::parse`/加载路径得到 `TableDesign`（字段、主键、索引、外键、检查、表选项、注释）；无法无损解析的对象列入冲突/消息并默认不勾选，不导入残缺结构。
  - 视图/函数：`object_ddl` 存入对象定义文本，并记录种类。
  - 外键关系从表定义解析结果与原 `foreign_keys` 元数据核对；如果表没有显式外键但类型解析失败，不猜关系。
- 步骤 3「导入」：逐对象写入目标模型（本地操作，不改数据库；对象少，不需要取消按钮，但关闭窗口前需确认）。`ModelImportMessageModule` 的 Message Log：每对象一行（已导入/已跳过及原因/失败及错误）；同名冲突按「覆盖」处理（在步骤 2 以 Conflict 标出，默认勾选冲突对象表示覆盖；不勾选则保留目标已有对象）。完成后打开目标模型/图表选项卡，工作区标记未保存。
- 逆向工程不读取表数据，只读结构元数据；需要连接时用只读元数据会话（`Sessions::run_rel`/`run_on`），不执行任何写 SQL。

## 8. 正向工程（F-MDL-006）

### 8.1 导出模型到 SQL/Script 文件（`ModelExportWindowController`，579×453pt，标题 `Export Model to SQL/Script File`）

- 入口：工作区「工具 > 正向工程 > 导出模型到 SQL 或脚本文件」。两步模块 General + Advanced，底部按钮「打开（导出后打开文件菜单）/取消/确定」。
- General（`ModelExportGeneralModule`）：文件路径输入框 +「…」文件选择（默认扩展名 `.sql`，不存在目录时报错）；模型下拉、Catalog（数据库）下拉、Schema 下拉；对象树勾选列表（Select All / Deselect All；按表/视图/函数分组，默认全选）。
- Advanced（`ModelExportAdvancedModule`）：Server Version 下拉（目标方言版本）；开关：Include schema name（默认关）、Include Drop SQL（默认关）及其子项 Drop with CASCADE（默认关、随父项启用）；Include primary keys、indexes、foreign keys、uniques、checks、triggers、character set、auto increment（默认开）；Include excludes、rules、validators 按方言能力显示（当前三库不支持的一律不显示或禁用，不猜测）。
- 生成规则：按方言能力用 `TableDesign` 的 CREATE 生成（`create_sql`）与视图/函数定义原文；外键按依赖顺序输出（表按外键拓扑序，或用 ALTER TABLE 后置；含循环时拆成后置约束）；勾选 Drop SQL 时按逆序输出 DROP（CASCADE 仅方言支持时输出，`DROP ... CASCADE` 能力由方言方法提供）；schema 名按 `Dialect::qualified` 与 Include schema name 决定。文件 UTF-8、无 BOM；目标存在时询问覆盖；写入用原子替换；成功后状态提示，错误显示原始错误并保留文件不变。生成不连接数据库。

### 8.2 同步模型到数据库（`ModelSynchronizationWindowController`，816×690pt，最小 655×593pt）

- 入口：工作区「工具 > 正向工程 > 同步模型到数据库…」。同一窗口框架复用于同步数据库到模型（第 9 节）和比较模型工作区（第 10 节）：底部 Back / Recompare / Compare / Next / Start（按步骤启用）。
- 步骤 1「选择连接与比较选项」（`ModelSynchronizationGeneralModule`）：源模型/数据库/模式（当前工作区里选择）→ 目标连接/数据库/模式（已打开的关系型连接；未打开时按需打开）。「选项」打开比较选项对话框，选项名照帮助页（比较自动递增值、字符集、检查、排序规则、定义者、排除、外键、函数、标识最后值、索引、所有者、分区、主键、规则、序列、序列最后值、存储、表选项、表、触发器、唯一键、视图；用级联删除；标识符大小写相关：忽略/考虑/服务器默认）。默认全部比较项勾选，「用级联删除」关，「标识符大小写相关」服务器默认（暂定，待并排实测）；当前方言不支持的比较项禁用。
- 步骤 2「比较」：后台读取目标数据库快照（复用逆向工程的加载方式和 `TableDesign` / `DefinitionDraft`），与模型对象按 (数据库/模式, 种类, 名称) 匹配，产生四种操作：修改（两边都有但定义不同）、创建（仅模型有）、删除（仅数据库有）、相同（不动作）。比较期间显示进度，可取消；取消或失败不进入下一步。目标连接断开/目录加载失败按错误显示，可 Recompare 重试。
- 步骤 3「查看比较结果」（`ModelSynchronizationCompareModule`）：上表（列 `Referenced Objects`、差异、`Current Objects`，行高 32pt；源=模型，当前=数据库）按对象类型分组或按操作分组（底部下拉：按对象类型分组/按操作分组）；每行有勾选框（默认勾选修改/创建/删除，相同项不可勾）；展开表可看表内字段差异。下表两个页签「DDL Comparison」与「Deployment Script」：选中对象时左右并排显示模型生成 DDL 与数据库当前 DDL（差异字段/段落高亮）；Deployment Script 显示将要执行的语句。底部下拉过滤：All Objects / Objects with Difference / Objects To Be Added / Objects To Be Updated / Objects To Be Deleted（本窗口为按操作筛选）。
- 步骤 4「部署脚本与执行」：列出按依赖排序的语句（可在「编辑脚本」窗口用上下按钮调整顺序；「复制脚本到剪贴板」；「在查询编辑器中打开脚本」新建一个查询编辑器写入该脚本，不自动运行；「部署选项」菜单：遇到错误时继续、在消息日志包含部署查询）。点击「开始」前重新读取目标数据库结构并和比较时的基线比对：有并发变化则列出变化并要求 Recompare，不执行；基线一致后通过独占操作会话执行（每条/每组语句完成后记录耗时、成功/失败；支持事务的方言把单表的结构变更放在同一事务，失败回滚；MySQL 等 DDL 隐式提交的方言失败后停止并提示重新比较，不盲目重试）。「遇到错误时继续」只跳过语句错误并在日志中标红，不撤销已提交事务。完成后刷新导航目录/已打开的查看器和设计器（`WorkspaceEvent::DatabaseChanged` 等价机制），并保持结果页可关闭。

## 9. 同步数据库到模型（F-MDL-007）

- 入口：工作区「工具 > 逆向工程 > 同步数据库到模型…」。窗口、步骤与 8.2 相同，源/目标对调：源为已打开的数据库连接/数据库/模式，目标为当前工作区的模型/数据库/模式；按钮为 Back / Recompare / Compare / Apply（无部署脚本执行）。
- 比较选项列表同 8.2（辅助函数共用）；比较结果树列变为 `Referenced Objects`（数据库侧）与 `Current Objects`（模型侧），分组和过滤同 8.2；DDL Comparison 左为数据库当前 DDL、右为模型生成 DDL；Deployment Script 页签显示将写入模型的变更脚本（供查看，不执行）。
- 应用（Apply）：勾选的创建/修改/删除写入目标模型文档（表仍存 `TableDesign`，视图/函数更新定义文本；删除模型对象时同步移除图表引用并记录到日志），不发送任何写 SQL 到数据库。解析失败的对象跳过并在结果日志中指出，不写入半成品。应用后工作区标记未保存，模型窗格与打开的图表/编辑器刷新。

## 10. 比较模型工作区（F-MDL-008）

- 入口：工作区「工具 > 比较模型工作区…」。第一步（`ModelSynchronizationGeneralModule` 的说明文案）：单选「现有工作区」（下拉列出内部工作区）或「外部工作区」（路径输入 + 浏览），作为参照（source）；当前工作区是 target。点击「Compare」进入结果。
- 比较范围：按模型名称匹配两个工作区的模型；同名模型内按 (数据库/模式, 种类, 名称) 比较对象（与 8.2 同一差异引擎，含字段/约束/索引差异）。只在参照工作区出现的模型按对象添加处理；图表和数据字典不参与比较（偏差，后续再做）。
- 结果视图复用 8.2 的结果模块：过滤下拉为 All Objects / Objects with Difference / Objects To Be Added / Objects To Be Updated / Objects To Be Deleted；选中对象时 DDL Comparison 左右显示参照与当前工作区的 DDL，「引用脚本」页签显示按参照对象生成的模型 SQL（复用 8.1 生成器）。勾选要应用的对象后点击「应用更改」→ 显示变更数量确认 → 应用到当前工作区（内存文档 + 标记未保存；对象 ID 重映射到当前工作区，引用这些对象的新建图表项保持有效；不修改参照工作区）。应用失败（例如当前工作区该模型类型/数据库不受支持）时整项放弃并在日志说明。

## 11. 图表导出、预览与打印（F-MDL-009）

- 导出入口：工作区「文件 > 导出到 ▸ PNG / SVG / JPG / PDF」（在图表编辑器内激活），系统保存对话框（按格式补扩展名，如 `图表名.png`）。导出使用画布场景的同一份几何描述，在后台线程生成，不阻塞界面；大图导出显示进度并可取消。
  - PNG/JPG：按 2× 像素密度（暂定）光栅化整张图表内容范围（含全部页面边界之外的图元），白底或主题画布底色（浅色/深色外观下导出始终白底，帮助页未说明，暂定）；JPG 质量 90（暂定）。
  - SVG：输出矢量矩形/路径/文本（`<text>` 含字体族和字号，中文按系统字体族名）与 base64 内嵌图像；文本裁剪/省略按屏幕渲染结果一致。
  - PDF：按图表的纸张大小和页数分页，每页渲染为 2× 位图嵌入 PDF（首版不嵌入矢量中文字体，保证屏幕一致的字体外观；页面边界与帮助页纸张设置一致）。
  - 导出失败或路径不可写时提示错误、不保留半截文件（先写临时文件再原子替换）。依赖选型在切片 4 的 PR 里核对许可证（禁止 GPL）并加入 `deny.toml`/审计。
- 全屏预览：图表编辑器工具栏的预览按钮进入全屏预览（`NAVDiagramPresentationView`）：隐藏标题栏、工具栏、选项卡栏、对象窗格和属性窗格，只显示画布并可缩放/平移；Esc 退出并恢复进入前的界面状态。
- 打印（macOS）：工作区「文件 > 打印…」（⌘P）使用 PDF 导出的分页结果打开系统打印面板（实现方式：导出临时 PDF 后 `NSPrintOperation`/系统打印服务；不新增 Linux/Windows 入口）。打印失败或取消不留下临时文件。

## 12. 模型数据字典（F-MDL-010）

- 入口：工作区工具栏「新建数据字典」→ 名称小窗 → 工作区内打开数据字典编辑器（`ModelWorkspaceDataDictionaryDesignViewController` 616×699pt 模块；顶部 34pt 工具条上有「Generate」按钮）。数据字典属于工作区文档，随 `.nmodel` 保存其配置。
- 编辑器布局：顶部 Generate 按钮 + 选项卡栏（`NAVFormModuleTabBarView`）下的配置页：
  - 「模板」：从内置模板中选择（4 套，来自 `DataDictionaryLayoutTemplateModule` 的 4 个预览根；名字暂定：标准、简洁、现代、详细，具体样式在切片 4 按帮助页与 nib 预览目测确定），选择后显示预览缩略图。选中的模板决定初始版式，下面各页可再改。
  - 「封面」：包含封面开关；页眉标志图像；页眉、标题（默认数据字典名）、副标题、备注文本；背景图片（默认/自定义/无）；页脚文本。
  - 「目录」：包含目录开关。
  - 「页眉/页脚」：包含面包屑标题开关；标题/副标题字体（复用 `NAVPropertyFontControl`：字体、字号、颜色、粗体、斜体）；包含左侧页脚；在右侧页脚中包含页码；页脚字体。
  - 「正文」：包含引言开关；内容区块勾选（表示/数据库/模式、表注释、字段/列、索引、外键、检查、视图、函数/过程；每张表/视图/函数一节，字段按模型顺序，索引/外键列出定义）；正文对象范围：本模型全部对象或子集（按对象勾选）；字体设置。
  - 「纸张」：纸张大小（A4/Letter/A3/A5 等）、方向、页边距、背景（`NAVPropertyPaperSizeControl` 的宽/高预设）。
- Generate：按当前配置询问输出文件（默认文件名 `DataDictionary_YYYYMMDDHHMMSS.html`，扩展名 `.html`；可勾选「追加时间戳到文件名」「覆盖现有文件」「遇到错误时继续」，来自 `DataDictionaryFileModule` 字段语义）。后台生成自包含 HTML 文档：单文件、内联 CSS、图像 base64 内嵌、按纸张大小写 `@page` 打印样式；封面/目录（可点击锚点）/页眉页脚/正文按设置生成，中文与英文按当前界面语言和对象名称原样输出（不翻译对象名）。等待时显示生成进度可取消（`DataDictionaryResultModule` 的 Generating 状态）；成功显示文件路径和「打开」按钮（打开默认浏览器/访达），失败保留配置并显示错误日志；取消不留下半截文件。
- 输出格式为自包含 HTML（首版锁定，见第 18 节第 4 条）；M8 的 F-TOOL-004 五步数据字典工具复用同一模板与生成引擎（不在 M7 实现）。

## 13. 对象选项卡 ER 图表视图（F-OBJ-003）

- 对象选项卡工具栏右侧的三段视图切换加入第三个按钮「ER 图表」（Lucide 图标加入 `ExtraIcons`），与「列表」「详细信息」互斥；对象选项卡当前上下文的连接是关系型且能确定数据库/模式时可用，否则按钮禁用并在悬停提示原因（非关系型、未打开连接、没有当前数据库/模式）。
- 数据：从当前连接目录缓存读取当前数据库/模式下的表（`Catalog`/`Sessions::run_rel` 的 `table_columns`、`foreign_keys`）；切换视图时异步加载，显示加载态和失败重试；按 Catalog 修订号和 `WorkspaceEvent::DatabaseChanged` 刷新。仅显示表及其外键，不显示视图/函数（Navicat ER 图表视图的字段级外键图和本规格一致）。
- 画布：复用 `naviduck-util::diagram`/`naviduck-ui::diagram`。每张表为卡片（表名 + 字段，标主键/外键图标，字段类型/注释按视图属性显示），外键为跨表连线；首次加载或点击自动布局时运行自动布局；同一对象选项卡面板存活期间保留用户拖动的位置，刷新时已有表保持位置、新表参与增量放置。交互：缩放（⌘滚轮、工具栏按钮、⌘0）、手型平移（手型工具或空格）、拖动表卡、点击选择、自动布局按钮、纸张大小设置（工具栏菜单，默认 A4 纵向，影响页面边框；导出 PNG 使用该纸张与内容范围）、导出 PNG（保存对话框，复用 11 节的导出渲染）、双击表/字段打开表查看器/设计器（沿用现有对象打开动作）。
- 拖放字段新建外键：从字段行拖到另一张表的字段上，吸附高亮后松开；弹出确认对话框显示将执行的 SQL（`ALTER TABLE 子表 ADD CONSTRAINT ... FOREIGN KEY (字段) REFERENCES 父表(字段)`，名称按 `fk_子表_字段` 规则去重并满足方言标识符长度），默认不勾选「在确认后继续创建下一个」；确定后在独占操作会话执行，成功后刷新目录缓存与 ER 图（新连线出现，位置保持），失败显示原始数据库错误并保持原图不变。SQL 生成复用表设计器的外键计划（加载 `TableDesign`、加入外键后用 `naviduck_schema::table_design::plan` 得到语句，不改写现有表结构）；目标字段类型/索引兼容性由数据库判定，错误原样展示。SQLite 首版禁用拖放新建外键（重建表风险，提示原因；仍显示外键连线）——偏差见第 18 节。外键悬停高亮对应字段和被引用字段；右键连线可删除外键（同样先确认 SQL，SQLite 禁用）。

## 14. 自动恢复与偏好设置（F-PREF-008）

- 偏好设置「自动恢复」页在现有查询间隔下新增「模型工作区」单选组，选项与查询一致（每 15 秒、30 秒、1 分钟、2 分钟、5 分钟、永不；默认 30 秒，与查询一致）。设置字段 `model_autosave_secs: Option<u32>` 写入 `settings.json`，切换语言/外观后即时生效（每轮自动恢复读取最新设置，与查询恢复一致）。
- 自动恢复循环沿用查询恢复的做法：按间隔把已修改的工作区（含打开的项目选项卡和当前选择）原子写入 `config_dir()/autosave/models/<workspace_id>.nmodel`；正常退出时 flush 一次；启动时发现比工作区文件新的自动恢复快照，按查询恢复的入口提示恢复（恢复为可编辑状态，标记未保存；用户确认保存后才覆盖原 `.nmodel`）；对应设置「永不」时不写自动恢复文件。自动恢复文件在保存成功后清除。
- 偏好设置页布局沿用现有 RadioGroup 组件；文案补 `preferences_auto_recovery` 页的模型条目（设计器/查询已有条目的风格）。

## 15. 菜单、命令与快捷键

- 主窗口：主工具栏「模型」按钮启用（命令目录 `objects.models`，`CommandTarget::Workspace`）；「文件 > 新建 > 模型工作区…」；「文件 > 打开外部文件 > 模型…」；「文件 > 保存」「另存为…」「另存为外部文件…」在模型面板激活时启用。菜单项继续由 `crates/naviduck/src/menus.rs` 手写组装并登记到 `CommandRegistry`（影子目录），保持快捷键绑定 `cx.set_menus` 先于菜单设置；Linux/Windows 的 `AppMenuBar` 同步。
- 模型工作区选项卡激活时的菜单集合：文件、编辑、查看、图表、模型、工具、窗口、帮助（按 10-shell 的菜单随活动表面切换的机制）。主要条目：
  - 查看：显示网格、显示页面边框、对齐网格、显示属性、重置缩放（⌘0）、放大、缩小；只读时禁用的编辑项。
  - 图表：自动布局、自动布局选项…、从图表导出到 ▸（PNG/SVG/JPG/PDF）、打印…（⌘P，macOS）。
  - 模型：新建模型、新建图表、新建数据字典、重命名、删除。
  - 工具：逆向工程 ▸（逆向数据库到模型…、同步数据库到模型…）；正向工程 ▸（导出模型到 SQL 或脚本文件…、同步模型到数据库…）；比较模型工作区…；转换模型…。
  - 文件：保存（⌘S）、另存为…、另存为外部文件…、关闭选项卡（⌘W）。
- 导航树数据库/模式节点右键：「逆向数据库到模型…」。对象选项卡工具栏：ER 图表视图按钮（第 13 节）。
- 画布/模型编辑器快捷键：⌘0 重置缩放、⌘S 保存、⌘W 关闭、⌘X/C/V 编辑、Delete/⇧Delete、空格平移、方向键微移、⇧+点击增删线顶点。这些快捷键在模型编辑器的 key context 中绑定，不覆盖文本输入和编辑器自带的键；菜单快捷键经 `validate` 与 `bind_keys` 注册。
- 命令目录与快捷键投影（阶段 3~5）不在 M7 改造范围内；M7 只把自己的命令按现有方式登记，后续阶段 4/5 从同一目录投影。

## 16. Token、图标与 i18n

以下 token 在实现切片写入 `crates/naviduck-ui/src/tokens.rs` 并登记到 [02-design-tokens.md](02-design-tokens.md)，来源为本地 nib 的只记 nib 路径，未实测的标「暂定」：

| token | 值（pt） | 来源 |
| --- | --- | --- |
| `model.workspace.topbar_height` | 32 | nib:ModelWorkspaceDesignViewController/NAVBaseView（855×32） |
| `model.workspace.search_width` | 200 | nib:ModelWorkspaceDesignViewController/NSSearchField（200×24） |
| `model.workspace.tool_button` | 20 | 同 nib 右侧按钮（20×20） |
| `model.workspace.list_header_height` | 28 | nib:ModelWorkspaceDesignViewController/NSScrollView 表头（高 28） |
| `model.workspace.list_row_height` | 19 | 同 nib/NAVTableView（rowHeight 19） |
| `model.model_pane.width` | 150 | nib:ModelWorkspaceModelDesignViewController/NSSplitView 第 1 栏 |
| `model.property_pane.width` | 213 | 同 nib 第 3 栏 |
| `model.search_bar.height` | 28 | nib:ModelAdvancedSearchBar（235×28）、ModelSearchBar（235×28） |
| `model.search_field.height` | 24 | nib:ModelAdvancedSearchBar/NSSearchField（高 24）；ModelSearchBar 字段高 19 |
| `model.diagram.sidebar_width` | 163 | nib:ModelWorkspaceDiagramDesignViewController/NSSplitView 第 1 栏 |
| `model.diagram.property_width` | 289 | 同 nib 第 3 栏 |
| `model.diagram.overview_height` | 244 | 同 nib/VFNavigationTools（高 244） |
| `model.diagram.toolbar_height` | 66 | 同 nib/NSClassSwapper #58（835×66） |
| `model.diagram.object_palette` | 134 × 92 | 同 nib/对象 palette（按钮 32×32） |
| `model.diagram.shape_palette` | 142 × 271 | 同 nib/形状 palette（17 个按钮） |
| `model.auto_layout.window` | 500 × 220 | nib:ModelAutoLayoutPanel/NSWindowRect |
| `model.new.window` | 659 × 483 | nib:ModelLevelSelectScreen/NSWindowRect |
| `model.new.database_window` | 415 × 240 | nib:ModelDatabaseSelectScreen/NSWindowRect |
| `model.convert.window` | 1020 × 615 | nib:ModelConvertGeneralModule 根视图（窗口壳暂定） |
| `model.import.window` | 800 × 600 | nib:ModelImportWindowController/NSWindowRect（最小 800×632） |
| `model.export.window` | 579 × 453 | nib:ModelExportWindowController/NSWindowRect |
| `model.sync.window` | 816 × 690 | nib:ModelSynchronizationWindowController/NSWindowRect（最小 655×593） |
| `model.wizard.header_height` | 72 | nib:ModelImportWindowController/header（800×72） |
| `model.wizard.footer_height` | 63 | nib:ModelSynchronizationWindowController 内容起点（y=63） |
| `model.compare.row_height` | 32 | nib:ModelSynchronizationCompareModule/NAVOutlineView（rowH 32） |
| `dictionary.design.width` | 616 | nib:ModelWorkspaceDataDictionaryDesignViewController 根视图（616×699） |
| `dictionary.design.height` | 699 | 同上 |
| `dictionary.topbar_height` | 34 | 同 nib/NAVBaseView（614×34） |
| `dictionary.generate_button` | 78 × 16 | 同 nib/NSButton（“Generate”，x=30） |
| `er.toolbar_height` | 32 | nib:ERDiagramViewController/NSClassSwapper（738×32） |
| `er.window` | 738 × 436 | nib:ERDiagramViewController 根视图（暂定） |
| `diagram.grid_size` | 10 | 暂定 |
| `diagram.page.a4` | 595 × 842 | 通用 A4 纵向纸张（pt）；Letter 612×792、A3 842×1191、A5 420×595 |
| `diagram.node.width` | 180 | 暂定 |
| `diagram.node.header_height` | 24 | 暂定 |
| `diagram.node.row_height` | 18 | 暂定 |
| `diagram.connector.width` | 1 | 暂定 |

- 颜色复用 `palette(cx)`：选中/悬停用 `color.selection`/`color.accent`，网格与页面边框用 `color.grid`/`color.separator`，连线默认 `color.label_secondary`，对象标题颜色取用户所选色板（默认色板复用连接色板 `CONNECTION_COLORS`）；导出始终白底、黑字默认配色（第 11 节）。
- 图标：新增的 Lucide 图标（如 `workflow`、`layout-dashboard`、`shapes`、`image`、`file-json` 等实现时实际用到的名字）先加入 `crates/naviduck-ui/src/assets.rs` 的 `ExtraIcons`，保证 `every_icon_used_in_the_sources_loads` 通过；形状面板的 17 个图形和数据库/对象图标由 naviduck 自绘 SVG（`icons/er/*.svg`），不提取 Navicat 图标资源。
- i18n：`crates/naviduck-er/locales/er.yml`（`_version: 2`，en 与 zh-CN 成对）以及 `crates/naviduck/locales/app.yml` 的菜单/工具栏条目；生产代码不出现中文注释和字面量；动态 key 登记到 `scripts/i18n-dynamic-keys.txt`。跨 crate 文案（如对象名、错误文本）走 `naviduck_ui::db_error_text` 等显式 helper 或调用方传字符串。
- 依赖：`naviduck-er` 加入 workspace；`scripts/check-deps.sh` 的 GPUI 禁止清单不含它（它是 GPUI feature crate）；`naviduck-util::diagram` 保持无 GPUI；`Cargo.lock` 提交；新增的导出/图论依赖（如有）核对许可证并过 `cargo deny`/`cargo audit`。

## 17. 测试与验收清单

| 类型 | 覆盖 |
| --- | --- |
| 单元测试 | `naviduck-util::diagram` 的坐标换算、吸附、对齐/分布、走线、自动布局不重叠；`.nmodel` 序列化/反序列化往返、版本与损坏文件拒绝、原子写；模型转换类型映射表；表/视图/函数 DDL 生成与选项开关；差异引擎（创建/修改/删除/相同、拓扑排序、并发基线比对）；新建模型校验与名称去重；数据字典模板渲染（快照/单元）；导出渲染（SVG 文本内容、PNG 尺寸、PDF 页数） |
| Headless UI（`#[gpui_kit::test]`） | 工作区面板新建/切换视图/搜索/属性；新建模型窗口校验；图表画布放置、拖动、框选、吸附、对齐、自动布局面板、图层/锁定/剪贴板、字段就地编辑类型推断；模型编辑器树与对象编辑器；逆向向导步骤、冲突、导入到图表；导出向导与同步向导（比较→选择→脚本→执行反馈）；比较工作区应用；数据字典生成流程；ER 图表视图切换、加载、拖放新建外键确认。等待数据库结果的测试开头 `cx.executor().allow_parking()`，打开对话框的测试 `cx.set_reduce_motion(true)`；定时/自动恢复测试推进时钟 |
| 实库（`NAVIDUCK_LIVE=1`，MySQL 8 / MariaDB 11 / PG 16 / SQLite） | 逆向三库（表/视图/外键）、模型 SQL 在空库执行成功、同步模型到数据库（创建/修改/删除与并发变更拒绝）、同步数据库到模型、发布脚本语句顺序、ER 图表视图的外键读取与创建（MySQL/PG）、SQLite 禁止拖放创建 |
| 截图（浅色/深色，`cargo test -p naviduck --test snapshot`） | 模型工作区空态/列表/图标视图、模型编辑器、图表编辑器（含图元/连线/属性/概览）、自动布局面板、逆向向导关键步骤、同步比较结果、数据字典编辑器、ER 图表视图；导出 PNG/SVG/PDF 目测与并排 |
| 静态检查 | fmt、clippy `-D warnings`、`check-raw-px.sh`、`check-i18n.sh`、`check-dialect-branches.sh`（类型推断/同步/导出不比较 `Dialect::id()`）、`check-deps.sh`、审计 |

**验收清单（按切片勾选）**

- [x] 切片 0：画布技术验证的绘制方式、依赖与许可证、200 节点基准、中文测量与离屏导出结论写回第 2 节；验证代码与结论有可复跑测试或基准（[验收记录](../pr/acceptance-m7-slice-0.md)）。
- [x] `F-MDL-001`：模型列表、新建工作区、新建模型（三种类型/建模方法/目标数据库版本）、工作区详细信息与图标视图、类别筛选、搜索过滤、属性窗格、内部项目选项卡、关闭守卫与外部 `.nmodel` 打开/另存（验证：`headless UI` + `单测` + `浅深色截图`，[验收记录](../pr/acceptance-m7-slice-1.md)）。
- [x] `F-MDL-002`：画布缩放/平移/选择/对齐分布/网格吸附/自动布局面板/图层/组合/锁定/层叠/剪贴板/右键菜单；表、视图、实体、笔记、标签、图像、17 种形状、外键连线与连接件；字段就地编辑类型推断；概览与缩放条（验证：`headless UI` + `单测` + `浅深色截图`，[验收记录](../pr/acceptance-m7-slice-1.md)）。
- [x] `F-MDL-003`、`F-MDL-004`：概念/逻辑模型实体属性与关系；物理关系型表/视图/函数编辑器；维度与数据仓库表角色与菜单（以上切片 1 已落地，见 [验收记录](../pr/acceptance-m7-slice-1.md)）；转换模型向导、类型映射、视图转实体/函数移除与相关图表复制已完成并验证（[验收记录](../pr/acceptance-m7-slice-3.md)，验证：`单测` + `headless UI` + `浅深色截图`）。
- [x] `F-MDL-005`：逆向数据库到模型（三步向导、表/字段/约束/外键/视图/函数/存储过程、冲突与不可解析处理、导入图表与自动布局、`Message Log`）（[验收记录](../pr/acceptance-m7-slice-2.md)、[切片 3 补测](../pr/acceptance-m7-slice-3.md)，验证：`单测` + `headless UI` + `浅深色截图` + `三库实测`）。
- [x] `F-MDL-006`：导出 SQL/Script 的选项、FK 拓扑排序及三库与 SQLite 回放/同步执行成功；同步模型到数据库比较/选项/DDL 对比/部署脚本/编辑排序/并发基线保护/执行反馈与目录刷新（[验收记录](../pr/acceptance-m7-slice-3.md)，验证：`三库实测` + `SQLite 实库` + `单测` + `headless UI` + `浅深色截图`）。
- [x] `F-MDL-007`：同步数据库到模型比较与应用（创建/修改/删除、图表引用清理、日志）（[验收记录](../pr/acceptance-m7-slice-3.md)，验证：`三库实测` + `单测` + `headless UI` + `浅深色截图`）。
- [x] `F-MDL-008`：比较两个模型工作区（已有/外部、过滤、DDL 对比、引用脚本、应用更改确认、不修改参照）（[验收记录](../pr/acceptance-m7-slice-3.md)，验证：`单测` + `headless UI` + `浅深色截图`）。
- [x] `F-MDL-009`：导出 PNG/SVG/JPG/PDF、全屏预览 Esc 退出、打印入口（macOS）；导出文件目测（[验收记录](../pr/acceptance-m7-slice-4.md)，验证：`单测` + `headless UI` + `浅深色截图` + `目测`）。
- [x] `F-MDL-010`：模型数据字典模板/版式/Generate 输出 HTML、覆盖/时间戳选项、进度与结果；M8 复用边界在 60/后续规格中引用本节（[验收记录](../pr/acceptance-m7-slice-4.md)，验证：`单测` + `headless UI` + `浅深色截图` + `目测`）。
- [x] `F-OBJ-003`：对象选项卡 ER 图表视图（视图切换启用守卫与提示、缩放/手型/自动布局/纸张大小/导出 PNG、位置会话内保留与增量放置、拖放新建与右键删除外键确认与执行、SQLite 禁用提示、目录刷新）（[验收记录](../pr/acceptance-m7-slice-2.md)、[切片 3 补测](../pr/acceptance-m7-slice-3.md)，验证：`单测` + `headless UI` + `浅深色截图` + `三库实测`）。
- [x] `F-PREF-008`（模型部分）：偏好设置模型工作区间隔保存；定时自动恢复、退出 flush、启动恢复提示、保存后清理（[验收记录](../pr/acceptance-m7-slice-4.md)，验证：`单测` + `headless UI` + `定时测试（推进时钟）` + `浅深色截图`）。
- [x] 菜单/命令/图标/i18n/静态检查全部通过；`progress.md` 与 02 token 表同步更新（[验收记录](../pr/acceptance-m7-slice-4.md)）。

## 18. 已定偏差与后续项

本节记录首版锁定的取舍（评审确认，按此实现）；标「视觉验收」的数值在对应切片用并排目测校准并登记 02 token 表，不改变功能约定。

1. **工作区承载方式**：Navicat 的模型工作区是独立窗口；naviduck 统一作为对象窗格的编辑器选项卡（可弹出为新窗口），内部保留工作区自己的项目选项卡栏。不改独立窗口。
2. **画布分层**：通用画布基元放 `naviduck-ui::diagram` + `naviduck-util::diagram`，`naviduck-query`、`naviduck-navigator` 直接复用，不依赖 `naviduck-er`，不新增 feature→feature 依赖。切片 0 若发现抽象泄漏模型语义，优先收紧接口；只有确认无法承载时才回到 00-overview 重新评审分层。
3. **SQLite 外键新建**：ER 图表视图的拖放新建外键和右键删除外键在 SQLite 上禁用（需要整表重建，提示原因）；只读外键连线保留。模型内的外键编辑不受影响。
4. **数据字典输出格式**：首版输出自包含 HTML（单文件，可经浏览器打印为 PDF）；PDF/Word 输出不进入 M7。Navicat 成品格式待并排实测，只用于后续扩展评估，不阻塞 M7。
5. **打印**：仅 macOS 提供「文件 > 打印…」，基于 PDF 导出结果交给系统打印面板；Linux/Windows 不显示打印入口。
6. **PDF 字体**：首版 PDF 为页面位图嵌入（不嵌入矢量中文）；后续引入可嵌入的开源中文字体时再改为矢量文本，不作为 M7 验收项。
7. **模型工作区存储路径与格式**：`config_dir()/models/<id>.nmodel`（JSON，`version: 1`，原子写）；Navicat 的 `.nmodel` 专有格式不兼容，外部文件仅限 naviduck 自己的格式。M12 同步直接同步这个目录和文件。
8. **自动恢复范围**：自动恢复快照包含已打开工作区的全部文档与编辑草稿，按模型工作区间隔定时写、退出时 flush、启动时提示恢复；未打开的工作区文件不自动保存，「保存」仍由用户触发或关闭确认执行。
9. **首版默认值**（视觉验收时可按并排实测微调，调整记录到 02 token 表）：网格步长 10pt、默认纸张 A4 纵向、缩放范围 25%~400%、初始缩放 100%、导出 2× 白底、JPG 质量 90、自动布局默认质量 3 / 对象距离 3 / 两个开关开、比较选项默认除「用级联删除」关和「标识符大小写相关」服务器默认外全选、数据字典 4 套内置模板名为「标准/简洁/现代/详细」、默认文件名 `DataDictionary_YYYYMMDDHHMMSS.html`、单张图像内嵌上限 10 MiB。
10. **M8 数据字典工具复用**：`DataDictionary*WindowController` 五步向导 nib 属 M8 的 F-TOOL-004；M7 只实现模型工作区内的数据字典对象和生成引擎，M8 规格引用本节的模板与渲染规则，不另建一套。
11. **M12 同步**：模型工作区的同步在 M12 按其规格接入 `.nmodel` 和设置目录，M7 不预留额外接口。
