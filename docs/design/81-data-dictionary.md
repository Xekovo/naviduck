# M8 规格：数据字典（五步向导）与共享字典渲染引擎

覆盖功能：`F-TOOL-004`（数据字典）。本文与 [80-data-transfer-sync.md](80-data-transfer-sync.md)（公共窗口壳、独立窗口生命周期、端点连接处理、配置文件底座 `profile.rs`/`TransferProfile` 扩展、i18n/Token/测试坑规则）配套使用；本文不重复展开已在 80 规格定义过的通用规则。

行为参考（仅本地核对，不复制原文）：`data_dictionary.html`、`data_dictionary_1.html` ~ `data_dictionary_5.html`、`model_data_dictionary.html`、`model_data_dictionary_create.html`。

尺寸与文案参考（本地 `reference/nib/*.json` 与 `cargo xtask nib-tree`）：`DataDictionaryWindowController`、`DataDictionaryServerSelectionModule`、`DataDictionaryObjectSelectionModule`、`DataDictionaryLayoutSelectionModule`、`DataDictionaryLayoutTemplateModule`、`DataDictionaryFileModule`、`DataDictionaryResultModule`。中文文案核对自 `DataDictionary*.strings`、`Localizable.strings`、`Localizable_Misc.strings`（`Localizable_Misc` 中包含完整封面/目录/页眉页脚/正文/纸张标签，如 `包含封面`、`页眉标志`、`页眉`、`标题`、`副标题`、`备注`、`背景图片`、`页脚`、`包含目录`、`包含面包屑标题`、`标题字体`、`副标题字体`、`包含左侧页脚`、`在右侧页脚中包含页码`、`页脚字体`、`包含引言`、`引言`、`字体`、`纸张`、`方向`、`纵向`、`横向`、`边距`、`边距（CM）` 等）。

已核对的关键 nib 事实：

- `DataDictionaryWindowController`：`NSWindowRect = {816, 690}`，`NSMinSize = {655, 492}`，标题 `Data Dictionary` → `数据字典`。顶部横幅为 `NSCustomView {0,618},{816,72}`，内部单个 `13pt` Heavy 字重标签 `{28,28},{790,16}`（默认 nib 占位 `--`）；底部操作栏含 `Back`/`Next`（`{90,32}`）、`Load Profile`（`{96,24}`）与左侧 `NSSegmentedControl`。
- 五个步骤模块与帮助页一一对应（注意后两个模块名容易望文生义，已按内部视图类型核实）：
  1. 步骤一「选择数据库」→ `DataDictionaryServerSelectionModule`：`569×367` 的 `NSSplitView`（左栏 `286` 宽 + `NSBox`，右栏 `282` 宽 + `NSBox`），配合 `Localizable` 实测引导句 `选择你希望用于生成数据字典的数据库或模式` 与 `Localizable_Misc` 的 `在此数据字典中，选择以下服务器进行文档记录`。
  2. 步骤二「选择对象 & 更改顺序」→ `DataDictionaryObjectSelectionModule`：内部 `845×634` `NSSplitView`（左 `425`、右 `419`），左下有一条 `32pt` 高工具栏：`16×16` 小按钮两个（`{8,8}`、`{31,8}`）、竖分隔 `NSBox`（`{53,8},{5,16}`）与 `NSSearchField {64,5},{351,22}`；左栏是 `NAVOutlineView`/`NSTableView` 对象树，右栏为已选对象列表。对应引导句 `选择对象，更改数据字典中服务器、数据库或模式的顺序`。
  3. 步骤三「选择模板」→ `DataDictionaryLayoutSelectionModule`：`666×292` 的 `NSScrollView` 包 `NSCollectionView`（模板缩略卡片网格；`02-design-tokens.md` 已从 `NSCollectionViewFlowLayout` 登记卡片宽 `165pt`）。对应 `Localizable` 引导句 `选择一个模板`。
  4. 步骤四「调整布局设置」→ `DataDictionaryLayoutTemplateModule`：根视图 `879×567`；顶部 `48pt` 高分段栏含 5 个精确 label（`.strings` 实测）：`封面`、`目录`、`页眉或页脚`、`正文`、`纸张`（英文 `Cover`、`Table of Contents`、`Header/Footer`、`Main Content`、`Paper`）；下方 `NSSplitView` 左侧预览栏（宽 `397`）+ 右侧设置栏（宽 `481`，`NSTabView`/滚动容器，底部有 `+`（`29×20`）、`-`（`27×20`）与预览下拉 `NSPopUpButton`（`120×24`））。对应 `Localizable` 标题 `布局设置` 与 `预览`。
  5. 步骤五「设置文件路径 & 开始生成」→ 配置态用 `DataDictionaryFileModule`（`导出到文件:`、`将时间戳追加到文件名称`、提示标签 `(DataDictionary_00000000)`、`覆盖现有文件`、`遇到错误时继续`），执行与结果态用 `DataDictionaryResultModule`（生成中显示 `正在生成` + `(0.0s)` + `取消`；成功显示粗体 `已成功生成数据字典`、`文件路径:`、`path`、分段按钮/打开与 `打开所在的文件夹...`，底部 `NSScrollView` 包 `NSTextView` 日志区 `{20,38},{742,478}`；失败文案在 `Localizable`：`生成数据字典报错` 与 `无法生成数据字典`）。

---

## 1. 范围与目标

- 交付 `F-TOOL-004` 五步数据库数据字典独立窗口（`816×690`，最小 `655×492`），在主菜单「工具 > 数据字典…」打开，支持把设置保存/加载为版本化配置文件（可被未来 M9 自动运行复用）。
- 生成自包含 HTML 文档（`.html`）：内联 CSS、`@page` 打印纸张样式、封面/目录（可点击锚点）/页眉页脚/正文表格与约束列表/视图与例程定义、图像 base64 内嵌，中文对象名与注释原样输出。
- **复用 M7 模型数据字典的模板与渲染规则，不另建一套**（`70-models-er.md` §12 与 §18 第 10 条明确要求）：将 `naviduck-er` 中纯配置的序列化结构与 HTML 渲染核心下沉到无 GPUI 的 `naviduck-schema::dictionary`，`naviduck-er` 与 `naviduck-transfer` 分别通过适配器把模型对象和实时数据库元数据转成同一个中性渲染模型后调用同一渲染函数。

非目标（本批不做）：
- PDF / Word（`.docx`）直出文件格式（M7 已锁定自包含 HTML 输出，见 `70-models-er.md` §18 第 4 条；本向导沿用，用户可在浏览器里打印另存为 PDF）。
- 内嵌 Chromium/WebView 实时 HTML 渲染预览（见 §6.4 纯 GPUI 版式样张偏差）。
- MongoDB 集合/Redis 键空间的数据字典专项（Navicat 数据字典帮助列了 MongoDB，但 M8 按用户确认的数据库矩阵只做 `Family::Relational`；NoSQL 文档模型字典留后续专项）。Redis/MongoDB 连接不出现在第 1 步可选列表。
- 随 `.nmodel` 保存的数据字典编辑器（那是 M7 已完成的 `F-MDL-010`，本批只做**共享引擎重构适配**，不改变 M7 编辑器交互和文件格式）。

---

## 2. 共享字典引擎下沉方案（`naviduck-er` → `naviduck-schema`）

### 2.1 为什么放在 `naviduck-schema` 以及依赖方向

- `naviduck-transfer`（feature crate）不能依赖 `naviduck-er`（feature crate）；`naviduck-util` 按 `00-overview.md` 规则只依赖 `naviduck-sql`，不能引用 `naviduck-schema::table_design`。
- `naviduck-schema` 已经依赖 `naviduck-db`（`Relational`/`ColumnInfo` 等）、`naviduck-model`、`naviduck-sql`（`Dialect`），且自身拥有 `table_design`（字典字段表/索引/外键/检查渲染直接消费 `TableDesign` 与 `parse_entry`）。模板配置中的纸张类型 `PaperSize`/`PaperOrientation`/`PaperSpec` 在 `naviduck-util::diagram`（`naviduck-util` 只依赖 `naviduck-sql`，因此 `naviduck-schema → naviduck-util` 无环且不违反任何既有依赖方向规则）。
- `scripts/check-deps.sh` 已对 `naviduck-schema` 跑 `cargo tree -e normal` 禁止出现 `gpui`，并在白名单 manifest 中检查无 `gpui` 字样；新增下列纯依赖后依然满足检查。

### 2.2 移动与保留的代码边界

目标布局：

```text
crates/naviduck-schema/src/dictionary/
  mod.rs        // pub mod config; pub mod model; pub mod render; pub use ...
  config.rs     // 从 naviduck-er/src/dictionary/config.rs 原样迁移纯 serde 结构与默认值/模板预设
  model.rs      // 新增：中性 DictionaryRenderModel / Section / Block 结构（无 WorkspaceDoc 依赖）
  render.rs     // 从 naviduck-er/src/dictionary/render.rs 迁移 CSS、@page、封面、目录、页眉页脚、字段表/约束/区块 HTML 构建与原子写文件逻辑，改为消费 model.rs + labels.rs
  labels.rs     // 新增：DictionaryLabels 纯字符串结构（调用方用各自 crate 的 t! 填充，naviduck-schema 不依赖 rust-i18n）

crates/naviduck-er/src/dictionary/
  mod.rs        // 改为 re-export naviduck_schema::dictionary 的配置类型与函数，保持外部路径不破
  adapter.rs    // 新增：WorkspaceDoc + DictionaryConfig -> DictionaryRenderModel；labels() 用 er.t! 填充
  editor.rs     // 保持现有编辑器与 Generate 弹窗交互（改调 adapter 渲染入口）
  (config.rs / render.rs 原文件删除或改为 pub use 薄转发，避免两份类型并存)
```

1. **`config.rs` 原样迁移（serde 格式一字不改）**：
   - 迁移类型：`DictionaryTemplate`、`CoverBackgroundMode`、`EmbeddedImageConfig`、`DictFontStyle`、`CoverConfig`、`HeaderFooterConfig`、`BodyConfig`、`PaperConfig`、`DataDictionaryConfig`，以及 `DictionaryTemplate::ALL`/`key`/`from_key`/`accent_hex`/`header_bg_hex` 等既有方法、`apply_template_presets`、`css_page_size` 等既有方法。
   - **serde 兼容硬要求**：`model_id: Option<Uuid>`、`BodyConfig.selected_object_ids: Vec<Uuid>`、`DataDictionaryConfig` 上的 `#[serde(default)]`、所有字段名、枚举 `snake_case` 值保持不变；`.nmodel` 的 `config: serde_json::Value` 与 `template` 字符串往返完全不变。原 `DataDictionaryConfig::from_doc(&DataDictionaryDoc)` / `write_to_doc(&mut DataDictionaryDoc)` 接收 `naviduck-er` 的 `DataDictionaryDoc`，迁移后在 `naviduck-schema` 改为纯数据接口：
     - `from_json_value(value: &serde_json::Value, fallback_template: &str) -> Self`（空对象/null 用默认；无 `template` 字段时用 `fallback_template`）。
     - `apply_to_json_value(&self) -> serde_json::Value`（序列化为 JSON，模板 key 由调用方写入 `doc.template`）。
     `naviduck-er` 保留 `pub use` 迁移后的类型，并在 `naviduck-er` 提供薄包装 `config_from_doc(doc: &DataDictionaryDoc)` / `write_config_to_doc(cfg, doc)`；批次 D 实施时用 `rg "from_doc|write_to_doc" crates/` 一次性替换 M7 内部调用点（`editor.rs` 等），M7 全部测试断言不变。新增单元测试：用迁移前固定的一份 `.nmodel` 内嵌 JSON fixture 反序列化再序列化，断言字段集合与值逐项相等。
   - `naviduck-schema/Cargo.toml` 新增普通依赖：`naviduck-util.workspace = true`、`uuid.workspace = true`、`base64 = "0.22"`（与 workspace/er 版本一致）。检查 `Cargo.lock` 后 `cargo deny --all-features check` 无新许可证（MIT/Apache-2.0）问题。
2. **中性渲染输入 `model.rs`**：
   - `DictionaryRenderModel { pub dictionary_title: String, pub sections: Vec<DictionarySection> }`
   - `DictionarySection { pub anchor_id: String, pub server_label: String, pub database_label: String, pub schema_label: String, pub kind_label: String, pub title: String, pub badges: Vec<String>, pub comment: String, pub summary_line: Option<String>, pub blocks: Vec<DictionaryBlock> }`
     - `anchor_id` 由调用方给稳定 ASCII 字符串（M7 用 `format!("obj-{}", id.simple())` 保持现有锚点不变；M8 实时字典用稳定哈希编码的 scope+kind+name，例如 `format!("obj-{:016x}", stable_fnv1a64(key.as_bytes()))`——纯手写 FNV-1a 5 行无依赖，同库同对象跨运行锚点稳定，不依赖随机 UUID）。
     - `summary_line`：用于模型摘要或服务器/模式简介行；`badges`：用于维度角色或对象类型标签；`blocks` 为有序内容块：
       - `DictionaryBlock::FieldTable { heading: String, headers: Vec<String>, rows: Vec<Vec<String>> }`（表/实体的字段表；`rows` 单元格原始文本由 renderer 统一 `escape_html`，调用方不预先转义）
       - `DictionaryBlock::KeyValueTable { heading: String, headers: Vec<String>, rows: Vec<Vec<String>> }`（概念/逻辑模型的属性、关系对照表；可与 `FieldTable` 共用结构 `GridTable { heading, headers, rows }`——规格简化：只用一个变体 `Table { heading: String, headers: Vec<String>, rows: Vec<Vec<String>> }`，样式按表格渲染）
       - `DictionaryBlock::Bullets { heading: String, items: Vec<String> }`（索引、检查列表）
       - `DictionaryBlock::DefinitionRows { heading: String, headers: Vec<String>, rows: Vec<Vec<String>> }`（外键字段→引用列/定义对照，或并入 `Table`——合并进 `Table` 减少变体，样式相同即可，表头由调用方按 M7 原表头字符串传入）
       - `DictionaryBlock::CodeBlock { heading: Option<String>, text: String }`（视图/函数/过程的定义 SQL 文本，`escape_html` 后放 `<pre>`）
     - 精简后 `DictionaryBlock` 只有两个变体：`Table { heading: String, headers: Vec<String>, rows: Vec<Vec<String>> }` 与 `CodeBlock { heading: Option<String>, text: String }`（索引/检查原本 M7 用 `<ul>` 列表，为保持 M7 HTML 结构尽量不变，保留第三个变体 `Bullets { heading: String, items: Vec<String> }`，共 3 个变体）。
   - `DictionaryLabels`（`labels.rs`）：包含渲染器用到的全部固定文案字符串（如 `kind_table`、`kind_view`、`kind_function`、`kind_procedure`、`kind_entity`、`kind_relationships`、`sec_attributes`、`fields`、`col_field_name`、`col_field_type`、`col_not_null`、`col_default`、`col_comment`、`col_indexed`、`indexes`、`foreign_keys`、`col_from`、`col_to`、`col_cardinality`、`checks`、`col_references`、`col_definition`、`model_summary`、`tab_toc`、`generated_by` 等，批次 D 实施时从 `render.rs` 现有全部 `t!("er.dictionary.*")` / `t!("er.model.*")` 调用点逐项收齐，保证渲染器内部零 `t!`）。调用方传入 `DictionaryLabels`，因此 `naviduck-schema` **不需要 `rust-i18n` 依赖**，也不存在跨 crate locale 加载问题。
3. **`render.rs` 迁移规则**：
   - 保留 M7 的 4 套模板（Standard/Simple/Modern/Detailed）的 CSS、`accent_hex`/`header_bg_hex`、封面背景模式（默认/自定义/无 + base64 data URI）、面包屑页眉、页脚左右与页码 CSS、`@page`（`css_page_size`、方向、边距 mm）、目录生成（按服务器/数据库/模式分组的锚点链接）、章节标题、字段表格列（字段名/类型/不是 Null/默认值/注释/索引）、索引列表、外键表、检查列表、视图与例程区块、错误/警告收集（`continue_on_error`）。
   - 渲染签名（纯同步函数）：
     `pub fn render_html(model: &DictionaryRenderModel, cfg: &DataDictionaryConfig, labels: &DictionaryLabels, continue_on_error: bool, generated_at: &str) -> Result<(String, usize, Vec<String>), String>`（返回 `(html, section_count, warnings)`，与 M7 原返回三元组形状一致；`generated_at` 由调用方传入格式化好的时间字符串便于测试确定性断言，不让纯函数内部读系统时钟——M7 `default_dictionary_filename()` 读系统时钟的部分保留为独立 helper `default_dictionary_filename()` 迁移到 `naviduck-schema` 即可）。
   - 文件写出与取消：提供 `write_html_atomic(path: &Path, html: &str) -> Result<(), String>`（内部调用 `naviduck_model::paths::write_atomic`，先确保父目录存在，已存在目标按调用方覆盖策略处理）。生成流程在后台先检查 `cancel` → 拉取元数据 → 检查 `cancel` → 渲染 HTML → 检查 `cancel` → `write_html_atomic` 一次性原子替换。取消或失败时**绝不留下半截 HTML、不改动已存在的目标文件**。
4. **M7 适配器（`naviduck-er/src/dictionary/adapter.rs`）与回归门槛**：
   - `workspace_to_render_model(ws: &WorkspaceDoc, dict_name: &str, cfg: &DataDictionaryConfig, dialect: Option<&dyn Dialect>, labels: &DictionaryLabels) -> Result<DictionaryRenderModel, String>` 把 M7 现在 `render.rs` 开头的对象遍历逻辑（物理模型 database/schema/table/view/routine、概念/逻辑实体/属性/关系）原样搬入适配器，按 M7 原来的顺序、标题、`badges`、`blocks` 表头与行内容构建 sections（字段表行字符串完全用 M7 原来的取值表达式，确保生成 HTML 中表格文本一致）。
   - `GenerateDictionaryDialog` 和 `render_dictionary_html` 对外签名在 `naviduck-er::dictionary` 保持兼容（`render_dictionary_html(workspace, dictionary_name, cfg, dialect, continue_on_error) -> Result<(String, usize, Vec<String>), String>` 作为薄包装内部调 adapter + `schema::dictionary::render_html`，使 `naviduck-er` 外部与测试代码无需改调用）。
   - **M7 回归验收（硬指标）**：批次 D 代码合入前必须通过：M7 原 `dictionary` 模块全部单测（含 config、render 测试）断言不删不改、`er_ui` 中字典测试不改断言通过、`m7-dictionary-editor-*`、`m7-dictionary-generate-dialog-*` 浅深色截图重新生成并逐张与 main 上原图目测对比一致（若有非功能性空白差异必须记录原因），以及新增一项 `.nmodel` 固定 JSON 配置 fixture 反序列化兼容单测。

---

## 3. 实时数据库字典元数据装配（`naviduck-transfer::pipeline::dictionary`）

纯逻辑模块（无 `gpui_kit`、无 `naviduck_app_state`），输入一组选中的有序对象列表与 `SharedSession`/`&mut dyn Relational` 会话访问，产出 `DictionaryRenderModel`。

### 3.1 输入与对象粒度

- 第 2 步右侧已选列表的顺序就是文档章节顺序（帮助页 `data_dictionary_2.html`：「Navicat 将根据列表中对象的顺序生成数据字典内容」），**渲染器不得擅自按名称重新排序打乱用户顺序**：按 `DictionaryRenderModel.sections` 给定顺序逐节输出；目录按同一顺序生成带序号的可点击锚点条目，标签为 `<对象标题>（<数据库>.<模式>）`（当 `cfg.body.show_database_schema` 为 true 时带层级前缀），不合并分组以免用户插入不同库对象时打乱顺序。
- 支持的对象类型（`DictionaryObjectKind` 字符串枚举存配置文件）：
  - `Table`（表，核心）：用 `naviduck_schema::table_design::load(rel, scope, name)` 读取 `TableSnapshot.design` 与列、约束、索引、注释；若读取失败但 `table_columns` 可读则用 `ColumnInfo` 组装字段行并在 warnings 记录降级原因；`object_ddl` 原文可选放 `CodeBlock`？Navicat 帮助描述（`Localizable_Misc`）：「数据元素的详细属性（数据类型、大小、可空性、可选性、索引、外键、约束）以表格形式组织」，即正文以结构化属性表格为主，不默认把整段 `CREATE TABLE` DDL 贴进每个表节（可在 `body.show_...` 受控下展示约束/索引/FK 列表；M8 首版按 M7 表节结构：字段表 + 索引 Bullets + 外键 Table + 检查 Bullets + 表注释，不附完整 DDL 块）。
  - `View`（视图）：读取 `table_columns`（列名/类型/可空）渲染字段表 + 视图定义文本（`object_ddl(scope, View, name)`）放 `CodeBlock`（标题 `定义`）。
  - `MaterializedView`（物化视图，仅当 `dialect.object_kinds()` 含 `MaterializedView` 时在第 2 步列出）：同 View 处理，定义用 `object_ddl(scope, MaterializedView, name)`。
  - `Function`（例程：函数与过程）：目录来源 `list_objects(scope, ObjectKind::Function)`（仅当 `object_kinds()` 含 `Function`）；用 `naviduck_sql::definition::routine_definition_kind`（批次 A 新增，见 80 规格 §3.1）区分函数与过程并显示对应类型标签，定义 SQL 从 `object_ddl` 读取放 `CodeBlock`；若 `object_ddl` 为空或失败按 `continue_on_error` 决定记录警告跳过正文定义还是中止生成。
- 对象唯一 ID（配置文件与去重用）：`DictionaryObjectRef { connection_id, database, schema: Option<String>, kind: String, name: String }`，`key()` 生成规范字符串（含 `connection_id` 与 `scope` 避免跨连接同名混淆）。

### 3.2 元数据加载并发与取消

- 步骤 2 加载可选对象列表：对每个第 1 步选定的范围项（连接/库/模式），在该连接的只读元数据会话上 `list_objects`（表、视图、以及能力允许的物化视图、例程），过滤 `dialect.is_system_object` 与非系统库/模式；加载结果缓存在窗口内存，第 2 步「刷新」按钮手动重载。
- 第 5 步生成：为读取最新结构（不用旧缓存），流水线针对每个选中对象所属连接获取（或复用任务内按连接缓存的）**专用只读 `SharedSession`**（`Sessions::new_session(conn_id, database_opt)`），调用 `sessions::run_on` 在 tokio 运行时逐对象或按连接顺序拉取 `table_design::load`/`object_ddl`；每完成一个对象更新进度事件 `DictionaryProgressEvent::ObjectLoaded { done, total, current_label }`，随后发送 `DictionaryProgressEvent::RenderStarted`（组装 HTML 与原子写盘阶段），最后发 `Finished(DictionaryReport)` 或错误事件。
- 所有异步等待在外层 GPUI `cx.spawn` 中完成，结果回主线程时检查 `run_id`；取消时置 `cancel: Arc<AtomicBool>`，并调用当前会话的 `cancel_handle`（若有）；正在执行的单个只读查询结束后检查 `cancel` 退出，不写输出文件。

---

## 4. 窗口框架、步骤与配置文件

### 4.1 独立窗口与底栏

- 由批次 A 的 `xfer_window.rs` 打开器打开：默认尺寸 `tokens::transfer::SYNC_WINDOW_WIDTH × SYNC_WINDOW_HEIGHT`（`816×690`），最小尺寸 `transfer::TRANSFER_MIN_WIDTH × TRANSFER_MIN_HEIGHT`（`655×492`），标题 `数据字典` / `Data Dictionary`（`window.set_window_title` + `TitleBar` 自绘标题同步）。防重入、忙碌关闭确认、会话释放、`dispatch_in_main_window` 规则全部沿用 80 规格 §4.1。
- **顶部 `72pt` 粗体横幅**（字号 13pt，`font_weight` 800/Heavy 对应 `FontWeight::EXTRA_BOLD` 或 BOLD，以 gpui-kit 可用枚举为准）：
  - 步骤 1：`选择你希望用于生成数据字典的数据库或模式`（`Choose databases/schemas you want to generate data dictionary`）
  - 步骤 2：`选择对象，更改数据字典中服务器、数据库或模式的顺序`（`Choose objects and reorder the servers/databases/schemas for your data dictionary`）
  - 步骤 3：`选择一个模板`（`Choose a template`）
  - 步骤 4：`布局设置`（`Layout Settings`）
  - 步骤 5 配置态：`导出到文件:`（`Export to File:`）或完整说明 `设置文件路径并开始生成`（en `Set the output file path and generate`；规格采用 `导出到文件:` 原句，步骤条同时标明「5 文件与生成」）；生成中与结果态横幅显示当前状态（`正在生成` 或结果标题 `已成功生成数据字典` / `生成数据字典报错`）。
- **底部 `64pt` 操作栏**：
  - 左侧（步骤 5 执行/完成态隐藏或禁用）：`加载配置文件` 下拉菜单（跨连接聚合列出 `.transfer/data-dictionary/` 下全部已存配置 + 分隔线 + `从文件打开…`）+ `保存配置文件` 下拉菜单（`保存`、`另存为…`、`另存到文件…`，行为同 80 规格 §3.6）。左侧剩余空间显示步骤进度文字 `步骤 i / 5`（`Step i of 5`，`label_secondary`）。
  - 右侧按钮（高 `32pt`，宽基准 `90pt`，按文本加宽不挤压，全部放一行内）：
    - 步骤 1：`下一步`（`上一步` 禁用或隐藏，规格显示禁用态 `上一步` 保持位置一致）。
    - 步骤 2/3/4：`上一步` + `下一步`（步骤 4 点 `下一步` 进入步骤 5 配置态）。
    - 步骤 5 配置态：`上一步` + 主按钮 `开始`（`Start`，帮助页原文「点击“开始”按钮」）。
    - 步骤 5 生成中：禁用 `上一步`，显示 `取消` 按钮（nib `Cancel` 在结果视图中，放在底部右侧与视图内取消入口一致——规格**只放在视图生成状态卡片内的 `取消` 按钮**以保持与 nib `DataDictionaryResultModule` 位置一致，底部 `上一步` 禁用；两种位置任选其一固定，本规格选定视图内 `取消`）。
    - 步骤 5 结果态（成功/部分成功/失败）：`上一步`（文案改为 `返回修改` 或保留 `上一步`？规格按钮文案用 `上一步` 回到步骤 5 配置态，另在结果视图卡片内放 `打开` / `打开所在的文件夹...` 两个 nib 按钮，与 nib 结果页按钮位置对应；不额外放重复的开始按钮，用户改好配置后再点底部 `开始` 重新生成）。

### 4.2 配置文件（`DataDictionaryWizardProfileData`）

在 `naviduck-model/src/transfer.rs` 定义纯数据（`Serialize`/`Deserialize`/`PartialEq`）：

```rust
pub struct DictionaryScopeSelection {
    pub connection_id: String,
    pub database: String,              // empty when selecting a whole connection/server
    pub schema: Option<String>,        // Some for schema-level selection on has_schemas dialects
}

pub struct DictionaryObjectSelection {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub kind: String,                  // "table" | "view" | "materialized_view" | "function" | "procedure"
    pub name: String,
}

pub struct DataDictionaryWizardProfileData {
    pub scopes: Vec<DictionaryScopeSelection>,
    pub objects: Vec<DictionaryObjectSelection>,   // exact Step 2 ordered list
    pub config: serde_json::Value,                 // DataDictionaryConfig JSON (model_id = null)
    pub output_path: String,
    pub append_timestamp: bool,
    pub overwrite_existing: bool,
    pub continue_on_error: bool,
}
```

- 存入 `TransferProfile::DataDictionary { version: 1, data }`（`kind = "data_dictionary"`），目录子文件夹 `data-dictionary`，路径 `<config_dir>/profiles/<首个 scope 的 connection_id>/.transfer/data-dictionary/<名称>.json`（复用 `write_atomic` 与 `encode_segment`）。
- `config` JSON 序列化前强制把 `cfg.model_id = None`、`cfg.body.all_objects = true`、`cfg.body.selected_object_ids.clear()`（M8 对象范围完全由 `objects` 列表决定，不带 M7 模型 UUID）。加载时 `DataDictionaryConfig::from_json_value(&data.config, ...)` 反序列化，失败回退默认并给出非阻塞警告提示（不静默改原文件）。
- 加载后若某 `objects` 项在当前目录查询中已不存在于源库（表已删），保留该项在第 2 步右侧列表中并标红/加「（已不存在）」后缀、默认在生成时跳过并计入警告日志；若它对应的连接已删除，该行显示 `连接已删除` 且步骤 5「开始」在校验提示中列出这些失效项，提供「一键移除失效对象」按钮（点击后才移除，不静默改配置）。校验至少剩 1 个有效可选对象才能开始生成。

---

## 5. 五步界面与默认值

### 5.1 步骤一：选择数据库 / 模式（`DataDictionaryServerSelectionModule`）

- 内容区为左右分栏（`flex`：左 `46%`、右 `54%`，各自 `min_w_0`，参考 nib 286:282 近似等宽；左侧盒标题/顶部说明标签 `在此数据字典中，选择以下服务器进行文档记录`（`Localizable_Misc` 原文；en `Select the servers for which you want to generate documentation in this data dictionary`），右侧标题 `已选择` / `Selected`）。
- **左栏可用范围树**：列出 `ConnectionStore` 中全部 `Family::Relational` 连接（带驱动图标、连接名、`未打开` 灰标）；展开连接时若未打开自动经 `dispatch_in_main_window(OpenConnectionId)` 请求打开，打开后异步加载数据库列表（非系统库 `!dialect.is_system_database`）；数据库节点下若 `has_schemas` 则懒加载非系统模式列表（`!dialect.is_system_schema`）。支持服务器（连接）节点、数据库节点、模式节点三种层级被选中。
- 左栏底部或工具行按钮：`添加 →`（把当前选中节点加入右侧；也可双击树节点或拖放到右栏直接添加）、`选择所有数据库`（按钮或菜单项，`Localizable` 原句 `Select All Databases` → `选择所有数据库`：把当前所有已打开或可列出的连接中的全部非系统数据库（MySQL 等无模式库）加入右侧——不展开隐藏的子模式逐一铺行，整库项本身就代表该库全部非系统模式；对 `has_schemas` 的 PG 可加 `选择所有模式` 或直接加入数据库级项（`schema: None` 表示整库），规格规定 `选择所有数据库` 对 PG 加入各非系统数据库的**整库项**（`database` 名，`schema = None`），范围解析时展开为该库全部非系统模式）。默认初始右侧为空还是预填？
  - 主菜单直接打开（无预填 `scope`）时：若 `Workspace` 当前选中了一个已打开关系型连接/库/模式，预填该 `scope` 到右侧已选列表；否则右侧初始为空（或预填空，提示用户从左侧添加——为减少空态卡顿与意外拉库，无当前选区时右侧初始为空并显示空态提示 `请从左侧选择数据库或模式并点击“添加”`）。
  - 带 `OpenDataDictionary { scope: Some(s) }` 预填打开时（如未来导航器入口）：把 `s` 转换为对应层级项加入右侧（`s.schema` 为 `Some` 加模式级，否则加数据库级）。
- **右栏已选列表**（表格/行列表）：列 `服务器`（连接名）、`数据库`（整服务器项显示 `（全部数据库）`）、`模式`（整库或未含模式层显示 `—`）、操作列或工具行按钮 `移除` / `移除全部`。底部提供 `↑` / `↓` 或拖动调整**范围项本身**的顺序（范围顺序影响首次展开对象时的默认顺序）。
- 去重与范围包含规则（纯函数 `add_scope_selection(list, item) -> ScopeAddResult` 单测覆盖）：
  - 完全相同的 `(connection_id, database, schema)` 重复添加：不重复插入并 toast 提示已存在。
  - 若列表中已存在**覆盖新项的祖先范围**（如已有整库项再添加该库下某模式项；或已有整服务器项再添加该连接下数据库项）：忽略添加并提示「该范围已包含在已选父级中」。
  - 若新添加的项是**已有若干子项的祖先**（如已有 `public` 模式项，现在添加整个数据库项）：移除被包含的子项，替换为祖先项并提示已合并。
- `下一步` 启用条件：右侧已选列表非空。点击 `下一步` 进入步骤 2 时，把第 1 步范围列表解析成有序候选对象并初始化步骤 2 已选列表（见 §5.2）；若从步骤 2 返回步骤 1 后**未修改**第 1 步范围，回步骤 2 保留用户已做的勾选与排序；若修改了范围（增/删/移/合并），重新解析可用对象：新出现的候选对象按默认规则加入，已不在范围内（或源库已不存在）的右侧已选项保留但标为「超出当前范围/已不存在」不勾选并提示（或直接移除？规则：未勾选行保留会让用户困惑；规定范围变更后保留仍在新范围内对象的勾选、顺序和已删除标记，移除不在新范围内的对象并在步骤 2 顶部显示一次性提示 `已按新的数据库/模式范围更新对象列表`）。

### 5.2 步骤二：选择对象 & 更改顺序（`DataDictionaryObjectSelectionModule`）

- 左右分栏（约 `425 : 419` ≈ `50% : 50%`）：
  - **左栏：可选对象区**
    - 上部对象树/列表（`flex_1().min_h_0()`）：按第 1 步范围顺序列出候选对象，分组显示 `<连接 / 库 / 模式>` 标题行 → 对象行（类型图标 + 对象名称 + 灰色类型标签/注释摘要）。非系统对象，类型包含：表（默认全选）、视图（默认全选）、物化视图（若 `object_kinds` 支持，默认全选）、函数与过程（若 `object_kinds` 含 `Function`，默认**勾选**还是未勾选？Navicat 对象树全选默认——规格默认**表与视图默认勾选，函数/过程与物化视图默认不勾选**？帮助 `data_dictionary_2.html` 只说「在列表中，选择要包含在数据字典中的对象」没写默认勾选；为开箱即用生成一份表结构文档，**默认勾选所有表与视图，函数/过程默认不勾选**（函数体常很大，默认只出表/视图文档更符合数据字典用途；左下角全选按钮可一键全选），写明默认规则）。
    - 底部 `32pt` 工具栏（严格对应 nib）：左起两个 `16×16` 图标按钮（tooltip 分别为 `全选`（勾选当前筛选可见的全部候选对象）与 `取消全选`（取消当前筛选可见项的勾选）——用 `check-square`/`square` 或 `list-checks` 等已在 `ExtraIcons` 的图标，缺则加入 `assets.rs`），竖分隔条，`搜索` 输入框（`Input` 带 `magnifying-glass`/`search` 图标，占位 `搜索` / `Search`）。搜索文本不区分大小写子串匹配对象名、注释或所属库/模式名，只过滤左侧候选显示，不改变右侧已选列表。搜索框右侧或右键菜单提供 `添加所选 →`（也可双击左侧对象直接添加到右侧末尾；左侧已存在于右侧且未被排除的对象显示勾选态/对勾标记，避免重复添加）。
  - **右栏：已选对象（生成顺序）区**
    - 顶部工具行：`共 N 个对象` 计数 + 排序按钮 `上移`、`下移`（或图标按钮 `arrow-up`/`arrow-down`）+ 移除按钮（`-` / `移除`）+ 清空按钮（`清空`）。
    - 已选列表（按顺序逐行渲染，支持点击选中与多选，行首显示序号 `1.`、`2.`… 或独立序号窄列）：列 `序号`、`对象名称`（含类型图标与注释 tooltip）、`类型`（表/视图/函数/过程）、`数据库/模式`（`label_secondary` 小字，`truncated` + `min_w_0`）。支持拖动行重新排序（若 gpui-kit 行拖动复杂，至少完整支持 ↑/↓ 按钮、右键 `上移`/`下移`/`置顶`/`置底` 与键盘 `⌘↑`/`⌘↓` 移动选中行——规格要求 ↑/↓ 按钮与右键菜单必做，拖动作为有则支持项；纯函数 `reorder_selected_objects(list, indices, MoveDir) -> Vec<...>` 写单元测试覆盖边界（首行上移不动、末行下移不动、多选块移动不重叠丢项））。
  - 失效对象显示：若某已选项在源库候选列表里找不到（如第 1 步改范围或刷新后对象被删），在右栏名称后追加警告标记和 `（不存在）` 标签，行不可拖至正常位置也无所谓但生成时默认跳过并在 Step 5 校验警告里列出（提供右栏一键 `移除失效项` 按钮）。
- `下一步` 启用条件：右栏至少存在 1 个有效（非失效）已选对象；否则禁用并在栏上方显示提示 `请至少添加一个有效对象`。

### 5.3 步骤三：选择模板（`DataDictionaryLayoutSelectionModule`）

- 引导标题在顶部横幅（`选择一个模板`），内容区为居中网格/横向排列的 **4 张模板卡片**（使用 M7 已登记的 `tokens::dictionary::TEMPLATE_CARD_WIDTH` = `165pt`、`TEMPLATE_CARD_HEIGHT` = `210pt`；卡片横向排列 `165*4 + 间距` 约 `750pt`，在 `816` 窗口内宽（扣除边距约 `776`）刚好放下，窄窗口下自动折成 2×2 网格）。
- 4 套模板复用 `DictionaryTemplate::ALL`（`Standard`、`Simple`、`Modern`、`Detailed`），名称与描述文案在 `naviduck-transfer` 自己的 `locales/transfer.yml` 定义（**不引用 `er.dictionary.*` key**）：
  - `标准`（`Standard`），描述 `清晰的页眉栏与均衡排版`
  - `简洁`（`Simple`），描述 `紧凑黑白表格，便于快速查阅`
  - `现代`（`Modern`），描述 `强调色侧栏横幅与卡片式标题`
  - `详细`（`Detailed`），描述与 M7 `tpl_detailed_desc` 中文含义一致（实施时读 `er.yml` `tpl_detailed_desc` 值，在 `transfer.yml` 写自己的对应中英文文案）
- 卡片内部预览缩略：复用 §6.4 的纯 GPUI 版式样张组件的缩略模式（白底纸张 + 模板 `accent_hex`/`header_bg_hex` 经 `naviduck_ui::theme::parse_hex` 转成 `Hsla` 上色 + 模拟封面色块或正文表头色条与 4~5 行示例字段条）。选中卡片外框 `2pt` `palette(cx).accent` 边框 + 底部/右上角选中勾图标，未选中卡片 `1pt` `separator` 边框。
- 默认值：`cfg.template`（首次默认 `DictionaryTemplate::Standard`）。点击某模板卡片时：`cfg.template = chosen; cfg.apply_template_presets(chosen);`（应用 M7 既有模板预设到封面/字体等配置，之后用户可在第 4 步继续微调；若用户已在第 4 步自定义了字体等设置后回到第 3 步换模板，`apply_template_presets` 覆盖预设属于预期换模板行为，toast 提示 `已应用模板预设，可在“布局设置”中继续调整`）。
- `下一步` 始终可用（默认已选中 Standard）。

### 5.4 步骤四：调整布局设置（`DataDictionaryLayoutTemplateModule`）

- 布局：顶部 `48pt` 高（`dictionary::LAYOUT_NAV_HEIGHT`）5 段分段选择器（或 `TabBar`/`SegmentedControl`）：`封面`、`目录`、`页眉或页脚`、`正文`、`纸张`（中文 label 严格取 `DataDictionaryLayoutTemplateModule.strings` 实测五词，英文 `Cover` / `Table of Contents` / `Header/Footer` / `Main Content` / `Paper`）。注意 M7 `er.dictionary.tab_body` 中文叫 `主体内容`、`tab_header_footer` 叫 `页眉与页脚`，而本向导 nib label 是 `正文`、`页眉或页脚`——本五步向导使用 `transfer.dd.tab_*` 自己的 key 写 `封面`、`目录`、`页眉或页脚`、`正文`、`纸张`。
- 下方 `flex_1().min_h_0()` 左右分栏：左预览栏基准宽 `dictionary::LAYOUT_PREVIEW_WIDTH`（`397pt`，flex 可收缩 `min_w_0`）、右设置栏 `flex_1`（滚动区域，底部固定 `确定/下一步` 由窗口底栏负责，不重复放按钮）。
- **左栏预览（纯 GPUI 版式样张组件 `DictionarySamplePreview`）**：
  - 上半部分为等比纸张样张画布（居中白底卡片，宽度取左栏可用宽，高度按当前 `PaperConfig` 纸张宽高比和方向换算，最大不超过预览区可用高度；画纸上画外层浅灰边距框对应 `margin_*_mm` 按比例缩放的边距，让用户改「纸张/方向/边距（CM）」时边距框实时变化）。
  - 根据当前选中的顶部分段自动展示对应预览页（底部下拉也可手动选）：
    - `封面`：画页眉标志图片（若已选 `EmbeddedImageConfig` 则显示图像或占位框——图像渲染见下方注）、`cover_header` 顶行文字、`cover_title`（空时回退字典标题）大字标题（用 `title_font` 的 size_pt 按比例缩小、粗体/斜体、`parse_hex(color_hex)` 颜色、`css_font_family` 对应字重/字体族映射 GPUI 字体名）、`cover_subtitle`、`cover_notes`（截断行数）、`cover_footer` 底部文字，背景按 `background_mode`（默认渐变/纯色或自定义背景色、无背景纯白——模板默认 CSS 背景色提取复用渲染器语义色常量或 `parse_hex`，不裸写 hex）。
    - `目录`：画出可点击目录样式的列表样例（取当前步骤 2 已选前 8 个对象的真实名称组成目录条目 + 引导点线 + 页码样例 `1`、`2`），直观反映对象选择结果。
    - `页眉或页脚`：画正文页框，顶部画面包屑标题样例（如 `<库名> › <表名>`，开关控制是否显示）+ 页眉分隔线；底部左侧画 `left_footer_text`（受 `include_left_footer` 控制），右侧画页码 `1`（受 `include_page_number_right_footer` 控制）；用 `footer_font` 样式渲染。
    - `正文`：画引言段（若 `include_introduction`，`introduction_text` 为空时画 placeholder 默认引言句）+ 前 2 个已选对象的节标题（用 `heading_font`）和字段表样张（表头 `字段`/`类型`/`不是 Null`/`默认值`/`注释` + 每个对象前 3 个字段名占位或已在第 2 步缓存的列名——第 2 步列表候选可顺带缓存列名摘要，没缓存就用通用样例行显示对象名），套用 `body_font` 与模板配色表头背景。
    - `纸张`：画该纸张规格示意 + 边距标注数字（上/下/左/右 cm 数值标注在纸边）和方向图标，突出显示页面尺寸文字（如 `A4 · 210 × 297 mm`）。
  - 左栏底部控制行（严格对应 nib `+`、`-`、`NSPopUpButton`）：`+` 按钮（放大预览缩放，`1.0` → `1.25` → `1.5` 上限 `1.5` 或步进 `+0.25`）、`-` 按钮（缩小，`0.75` ~ `1.5` 范围，禁用越界按钮）+ 下拉选择预览部分（5 个部分 + `自动跟随分段` 默认项）。缩放倍数用普通浮点状态，尺寸计算经 token rem 缩放（`.scale()` 或按倍数算 rem 宽高，不写裸 `px`）。
  - 图像预览注：嵌入的页眉标志/背景图片解码渲染若复用 `naviduck-ui` 现有 base64 图像渲染 helper（M7 ER 画布图像节点已有 base64 → GPUI Image 解码渲染实现，批次 D 时把该纯解码 helper 提到 `naviduck-ui` 公共函数复用）则显示真实缩略图；否则在样张中画带图像文件名的相框占位框（HTML 输出里始终内嵌真实 base64 图像，不受预览占位影响）。规格优先复用解码 helper 显示真实缩略图，并把相框占位列为解码失败时的兜底。
- **右侧 5 段配置控件（全部绑定同一个 `DataDictionaryConfig` 实例，实时更新并刷新左预览）**：

1. **`封面`（`cfg.cover: CoverConfig`）**
   | 控件标签（zh / en） | 绑定字段 | 默认值 | 说明 |
   | --- | --- | --- | --- |
   | 包含封面 / Include cover | `include_cover` | `true` | 关闭时其余封面控件禁用，左预览切到封面时提示封面未包含 |
   | 页眉标志 / Header logo | `header_logo: Option<EmbeddedImageConfig>` | `None` | `选择图片…` 按钮（`cx.prompt_for_paths` 选 PNG/JPEG）+ `清除` 按钮；限制 ≤ `10 MiB`（超限报错不嵌入），校验 MIME `image/png` 或 `image/jpeg`；显示缩略或文件名 |
   | 页眉 / Header | `cover_header` | 初始化按语言：zh `数据字典`，en `Data Dictionary`（不修改 M7 结构体 `Default`） | 单行输入 |
   | 标题 / Title | `cover_title` | `""`（渲染回退为字典标题） | 单行输入，placeholder 显示当前字典标题（默认取第一个范围数据库名或 `数据字典`） |
   | 副标题 / Subtitle | `cover_subtitle` | 初始化按语言：zh `数据库文档`，en `Database Documentation` | 单行输入（M8 初始化覆盖 M7 `Default` 的英文 `"Database Model Documentation"`，使面向数据库的字典默认文案贴切） |
   | 备注 / Notes | `cover_notes` | `""` | 多行输入 |
   | 背景图片 / Background image | `background_mode` + `background_image` | `CoverBackgroundMode::Default`（`默认`） | 三选一 radio/下拉：`默认` / `自定义` / `无`；选 `自定义` 时出现图片选择按钮与缩略信息，若尚未选文件显示提示并在渲染时回退默认背景（不报错中断） |
   | 页脚 / Footer | `cover_footer` | `""` | 单行输入 |

2. **`目录`（`cfg.include_toc`）**
   - `包含目录` checkbox（`include_toc`，默认 `true`）。
   - 下方只读说明文本：目录按第 2 步对象顺序生成、包含可点击跳转链接；若关闭封面或目录时左侧预览对应分段自动给出关闭提示。

3. **`页眉或页脚`（`cfg.header_footer: HeaderFooterConfig`）**
   | 控件标签 | 字段 | 默认值 | 说明 |
   | --- | --- | --- | --- |
   | 包含面包屑标题 / Include breadcrumb heading | `include_breadcrumb_header` | `true` | checkbox |
   | 标题字体 / Title font | `title_font: DictFontStyle` | `DictFontStyle::title_default()`（`28pt`、粗体、颜色 `#111827`） | 紧凑字体编辑器（见下方统一定义） |
   | 副标题字体 / Subtitle font | `subtitle_font` | `DictFontStyle::subtitle_default()`（`14pt`、非粗体、`#4b5563`） | 紧凑字体编辑器 |
   | 包含左侧页脚 / Include left footer | `include_left_footer` | `true` | checkbox；下方 `左侧页脚文本` 输入框绑 `left_footer_text`（默认 `"Generated by Naviduck"`，与 M7 一致） |
   | 在右侧页脚中包含页码 / Include page number in right footer | `include_page_number_right_footer` | `true` | checkbox |
   | 页脚字体 / Footer font | `footer_font` | `DictFontStyle::footer_default()`（`9.5pt`、`#6b7280`） | 紧凑字体编辑器 |

   **紧凑字体编辑器 `FontStyleEditor`（与 M7 `editor.rs` 同一 `DictFontStyle` 模型，避免引系统字体面板）**：
   - 行 1：`字体` 下拉三档（值 `"sans-serif"` / `"serif"` / `"mono"`，中文标签 `无衬线` / `衬线` / `等宽`，英文 `Sans-serif` / `Serif` / `Monospace`）+ 字号数字输入 `size_pt`（范围 `6 ~ 72`pt，整数或一位小数）。
   - 行 2：颜色输入框（hex `#RRGGBB`，`to_hex`/`parse_hex` 校验与互转，输入非法 hex 时保留原文不更新颜色并提示格式错误）+ 色块按钮（`parse_hex` 显示当前颜色，点击或弹预设色板选 6~8 个常用预设色——预设色 hex 常量定义在组件内字符串，经 `parse_hex` 转 `Hsla` 不使用 `rgb(` 字面量）+ `粗体` checkbox + `斜体` checkbox。

4. **`正文`（`cfg.body: BodyConfig` 相关子集）**
   - `包含引言` checkbox（`include_introduction`，默认 `true`）+ `引言` 多行输入（`introduction_text`，默认空，placeholder 显示 `对于每个服务器，都会按顺序列出表、视图和函数的定义。`（`Localizable_Misc` 原句）；留空且勾选包含引言时渲染器/适配器用该默认引言句作为正文首段）。
   - 内容区块显示开关（小字分组标题 `包含内容区块` / `Content sections`，全部复用 `BodyConfig` 现有字段，使 M7/M8 配置模型完全共享）：
     - `显示数据库与模式`（`show_database_schema` 默认 `true`）
     - `显示表注释`（`show_table_comments` 默认 `true`）
     - `显示字段`（`show_columns` 默认 `true`）
     - `显示索引`（`show_indexes` 默认 `true`）
     - `显示外键`（`show_foreign_keys` 默认 `true`）
     - `显示检查`（`show_checks` 默认 `true`）
     - `显示视图`（`show_views` 默认 `true`；若第 2 步选了视图但此处取消勾选，则生成时不输出视图节并在生成警告/摘要里提示「已隐藏 N 个视图对象（受正文开关控制）」，或允许导出 0 视图仍正常出表节）
     - `显示函数与过程`（`show_routines` 默认 `true`；同理控制例程节是否输出）
   - 字体：`标题字体`（`heading_font`，`heading_default()` `15pt` 粗体）与 `正文字体`（`body_font`，默认 `11pt`）两个 `FontStyleEditor`。
   - M8 下 `cfg.body.all_objects = true` 固定，`selected_object_ids` 恒空（对象范围由第 2 步决定，本段不重复显示 M7 的模型子集 UUID 选择器）。

5. **`纸张`（`cfg.paper: PaperConfig`）**
   | 控件标签 | 字段 | 默认值 | 说明 |
   | --- | --- | --- | --- |
   | 纸张 / Paper size | `size` | `PaperSize::A4`（`A4`） | 下拉选项：`A4`、`A3`、`A5`、`信纸`（`Letter`）、`自定义`（`Custom`）；选 `自定义` 时显示宽 `custom_width_pt` 与高 `custom_height_pt`（默认 `595`/`842`pt，范围 `100~5000`）数值输入 |
   | 方向 / Orientation | `orientation` | `PaperOrientation::Portrait`（`纵向`） | 下拉 `纵向` / `横向`（`Portrait` / `Landscape`） |
   | 边距（CM） / Margins (CM) | 四个 `margin_*_mm`（`margin_top_mm`、`margin_bottom_mm`、`margin_left_mm`、`margin_right_mm`） | 默认均 `16.0 mm` = UI 显示 `1.6 cm` | 标签行写 `边距（CM）`，下方两行 2×2 网格输入框分别配 `上`/`下` 与 `左`/`右` 小标签；UI 输入厘米（步进 `0.1`，范围 `0.0 ~ 10.0 cm`），读写转换 `mm = cm * 10`、`cm = mm / 10`，序列化仍存 mm 与 M7 完全兼容 |
   - `background_color_hex` / `background_image` 纸张背景在 M8 右侧不额外暴露（M7 模型编辑器可继续编辑；默认 None，HTML 白底）。

### 5.5 步骤五：设置文件路径、开始生成与结果（`DataDictionaryFileModule` + `DataDictionaryResultModule`）

#### A. 配置态（`DataDictionaryFileModule`）

表单垂直排列（标签列宽 `120~130pt`，输入行右对齐）：
1. `导出到文件:`（`Export to File:`）：路径输入框（绑定 `output_path` 字符串）+ 右侧 `浏览…`（`Browse`）按钮：
   - 点击 `浏览…` 调 `cx.prompt_for_new_path(&dir, Some(&suggested))`（M6 `dump_sql.rs` 同款 API，`dir` 为当前路径父目录或桌面，`suggested` 为文件名），用户确认后写回 `output_path`（不立即写盘）。
   - 默认 `output_path`：`<default_export_dir()>/DataDictionary.html`（`default_export_dir` 复用 M6 桌面/HOME helper，将它从 `pub(crate)` 改为 `pub` 供 M8 用）。当用户只输入不带扩展名的路径时，`resolve_output_path` 自动补 `.html`（M7 已有该函数行为）。
2. `将时间戳追加到文件名称`（`Append timestamp to file name`）复选框：默认 `true`（保证多次生成不互相覆盖，配合默认基名 `DataDictionary.html`）；右侧紧跟提示预览标签（nib `(DataDictionary_00000000)` 位）：显示**实时解析后的文件名样例**——用 `resolve_output_path(Path::new(&output_path), append_timestamp)` 计算，若 `append_timestamp` 为 true 在标签旁显示形如 `（示例：DataDictionary_YYYYMMDDHHMMSS.html）` 的格式说明（防止显示一个刚生成又马上过期的具体时间误导，或者直接显示当前时刻格式化文件名前缀 + `...`；规格：显示当前时刻调用 `resolve_output_path` 得到的真实文件名预览，每次 render 重算仅作预览，最终生成时刻重新解析一次时间戳）。渲染逻辑复用 M7 `resolve_output_path(&path, append_timestamp)`（迁移到 `naviduck-schema` 后 `pub use`），它会避免文件名末尾已等于当前时间戳时重复追加。
3. `覆盖现有文件`（`Overwrite existing file`）复选框：默认 `false`。当最终解析出的目标路径已存在且此项未勾选时，点 `开始` 不启动，在表单下方红色提示行显示 `目标文件已存在。请勾选“覆盖现有文件”或更改文件路径。`（en 对应文案），同时把「浏览…」旁的「打开所在目录」不需要——保持错误提示简洁明确。勾选后点 `开始` 直接覆盖（原子替换保护失败时旧文件不损）。
4. `遇到错误时继续`（`Continue on error`）复选框：默认 `true`（单个对象字段/约束解析异常或单个非关键对象读取失败时记入警告并跳过异常部分继续生成文档；若设为 `false` 则遇第一个对象元数据读取/渲染错误立即中止生成并报错）。注意：无论是否勾选，**输出路径无法写入/磁盘错误**属于致命错误必定中止，不会被「遇到错误时继续」吞掉。
5. 校验摘要行：显示将生成的范围数（第 1 步）与有效对象数（第 2 步）、输出文件最终完整路径预览（`truncated` + `min_w_0` 悬停全文）。`开始` 按钮启用条件：有效对象数 ≥ 1、且未被正文开关全数过滤（若第 2 步选了对象但全部被 `show_views`/`show_routines` 等开关排除导致有效可渲染节为 0，点开始时在结果页报 `无法生成数据字典` 错误说明原因或前置禁用并提示——规格前置校验：进入步骤 5 时计算有效可渲染对象数，为 0 时 `开始` 禁用并在页面顶部黄色 Alert 提示「正文内容区块开关排除了所有已选对象，请返回调整」）。

#### B. 生成中视图（`DataDictionaryResultModule` 上半部）

- 居中状态卡片（参考 nib `{560,372},{240,80}` 的紧凑居中块，宽度取 `dictionary::RESULT_STATUS_CARD_WIDTH` 基准，最小宽取 `dictionary::PREVIEW_MIN_WIDTH` token）：
  - 旋转图标（`loader-circle`/`loader` 等 Lucide 加载图标，先核对 `ExtraIcons`）+ 文本 `正在生成` + 耗时 `(0.0s)`（`(0.0s)` 格式原样，单位秒一位小数；用 GPUI 定时器每 `100ms` tick 刷新一次，任务完成或取消时停止定时器；headless 测试推进 `advance_clock` 断言时间数字增长）。
  - 下方显示当前正在处理的对象名或阶段标签（`正在获取表的信息`/`正在生成文档`/`正在写入文件`，走 `transfer.yml` 文案）与 `已完成 k / n 个对象` 进度条（`Progress` 组件或自绘进度条，高度 `8~20pt` 用具名 token 或 `rem`）。
  - `取消` 按钮（`66×24` 尺寸基准）：点击置 `cancel` 并触发 `cancel_handle` 取消当前读查询，按钮立即变禁用并显示 `正在取消...`（`Localizable_Misc` 原句 `正在取消...`）。
  - 取消完成后回到步骤 5 配置态，保留全部配置、对象选择与文件路径，并显示黄色通知 `已取消生成，未写入目标文件`；若目标文件之前就存在，保持原内容不变。

#### C. 成功 / 部分成功 / 失败结果视图（`DataDictionaryResultModule` 下半部）

- 成功视图（`ok && warnings.is_empty()`）：
  - 粗体标题（Bold 13pt）：`已成功生成数据字典`（`Your data dictionary is generated successfully` → 实测 `.strings`）。
  - `文件路径:` + 路径值文本（`truncated` + `min_w_0`，悬停显示完整路径——此处非密集网格可用 tooltip）。
  - 按钮行：`打开`（`Open`）与 `打开所在的文件夹...`（`Open Containing Folder...`，精确含三个点 `...` 来自 `.strings`）：
    - `打开`：用文件 URL 打开默认浏览器——**不能直接拼接 `format!("file://{}", path.display())`**（空格、`#`、中文、`%` 会导致 URL 错误）。在 `naviduck-util`（或 `naviduck-ui` 纯函数模块）新增公共纯函数 `file_url_from_path(path: &Path) -> String`（按平台把路径转绝对路径、逐字节对非 URL 安全字符做 percent-encode，保留 `/` 分隔符与前导 `/`，单测覆盖含空格/中文/`#`/`%` 路径），调 `cx.open_url(&file_url_from_path(&path))`（顺带检查 M7 `editor.rs:1905` 的旧拼接，若在改动同一文件附近可顺手换用该函数并回归 M7 测试）。
    - `打开所在的文件夹...`：`cx.reveal_path(&path)`（M7 已用 API）。
  - 下方日志文本区（`flex_1` 最小高 `transfer::LOG_VIEW_HEIGHT` = `240pt`，等宽只读滚动）：列出输出文件完整路径、章节数、生成耗时、文件大小与成功/警告统计。
- 部分成功视图（`ok && !warnings.is_empty()`）：
  - 标题同为 `已成功生成数据字典`，上方/下方加一个黄色警告 `Alert` 显示 `文档已生成，但有 N 条警告（部分对象被跳过或降级），详情见下方日志`；下方日志区完整列出每条警告对象名与原因（用户可确认缺了哪些内容），底部同样提供 `打开` 与 `打开所在的文件夹...`。
- 失败视图（`Err(err)`）：
  - 标题粗体：`生成数据字典报错`（`Localizable` 原句）；若失败原因是路径为空/对象集为空/无法生成则标题用 `无法生成数据字典`（`Localizable` 原句），两种分别用于「运行后生成失败」与「开始前参数/输入不可生成」。
  - 显示原始错误详情文本（`DbError` 原文 / IO 错误原文，不吞掉数据库错误码与消息）与警告/已处理对象日志区。
  - 底部 `上一步` 可用（回到步骤 5 配置态修改路径/选项后重试）；不留下半截文件、不改写原本存在的旧目标文件（原子写保证）。
- 生成完成或失败后：若目标连接发生结构变化无需触发 `database_changed`（数据字典只读不改库）；释放生成专用会话。

---

## 6. 菜单、命令、Token、图标与偏差

### 6.1 菜单与命令接入

- 主菜单「工具」（`crates/naviduck/src/menus.rs`）：在「数据传输…」之后、「数据同步…」之前插入 `数据字典…` / `Data Dictionary…`（Action `OpenDataDictionary::default()`，无快捷键——`hot_keys.html` 无数据字典快捷键）。本批完成后 M8 工具菜单四项相对顺序为 `数据传输…` → `数据字典…` → `数据同步…` → `结构同步…`，随后分隔线接现有工具项，与 Navicat AX 菜单相对顺序完全一致（缺 M9 的「数据生成…」按 `F-TOOL-006` 里程碑另加）。
- `menu_catalog.rs` 命令目录注册「数据字典…」命令（与 `OpenDataDictionary::default()` 绑定，支持命令面板搜索中英文关键词），`command_catalog` 测试断言通过。
- 导航器入口（可选但推荐、低成本）：数据库/模式节点右键菜单在「数据传输…」附近增加 `数据字典…`（预填 `OpenDataDictionary { scope: Some(scope) }`），启用条件为已打开 `Family::Relational` 连接；若加此右键项，在 headless UI 测试断言其 `scope` 预填正确。

### 6.2 Token（`tokens::dictionary` 新增项 + 复用既有项）

以下新 token 在本规格同步登记到 `docs/design/02-design-tokens.md`：

| token（位于 `tokens::dictionary`） | 值（pt） | 来源 |
| --- | --- | --- |
| `LAYOUT_NAV_HEIGHT` | `48` | `nib:DataDictionaryLayoutTemplateModule` 顶部分段栏 `{0,519},{879,48}` |
| `LAYOUT_PREVIEW_WIDTH` | `397` | `nib:DataDictionaryLayoutTemplateModule` 左侧预览分栏宽 `397` |
| `OBJECT_SEARCH_BAR_HEIGHT` | `32` | `nib:DataDictionaryObjectSelectionModule` 左下搜索工具栏高 `32` |
| `SEARCH_INPUT_HEIGHT` | `22` | `nib:DataDictionaryObjectSelectionModule/NSSearchField` `{351,22}` |
| `PREVIEW_MIN_WIDTH` | `280` | 暂定（步骤 4 纯 GPUI 纸张样张与结果状态卡片最小宽度，待并排目测） |
| `RESULT_STATUS_CARD_WIDTH` | `280` | 暂定（生成中状态卡片宽度基准；nib 原始卡 `240` 在英文 `(0.0s)` 旁偏窄，暂定 `280`） |

复用既有 token 不重复新建：`transfer::SYNC_WINDOW_WIDTH/HEIGHT`（`816×690`）、`transfer::TRANSFER_MIN_WIDTH/HEIGHT`（`655×492`）、`transfer::WINDOW_HEADER_HEIGHT`（`72`）、`transfer::WINDOW_FOOTER_HEIGHT`（`64`）、`transfer::NAV_BUTTON_WIDTH/HEIGHT`（`90×32`）、`transfer::LOG_VIEW_HEIGHT`（`240`）、`dictionary::TEMPLATE_CARD_WIDTH`（`165`）与 `dictionary::TEMPLATE_CARD_HEIGHT`（`210`）及 `dictionary::PREVIEW_HEIGHT`（`128`）。

### 6.3 图标与 i18n 约束

- 图标全部用 Lucide 并经 `assets.rs` `ExtraIcons` 核对/补齐：候选 `database`、`server`、`table`、`eye`、`search`、`check`、`square-check`（或 `check-square` 按现有命名）、`plus`、`minus`、`arrow-up`、`arrow-down`、`file-text`、`folder-open`、`external-link`（打开）、`loader-circle`（或项目现有加载图标名）、`x`（取消）、`chevron-right`（面包屑）、`image`（页眉标志占位）。字面量图标名必须过 `every_icon_used_in_the_sources_loads` 测试。
- 全部 UI 字符串写入 `crates/naviduck-transfer/locales/transfer.yml` 的 `transfer.dd.*` 命名空间（`en` 与 `zh-CN` 成对）；生产 `.rs` 零中文字符；避免动态 key，模板名、步骤标题、下拉项全部用静态 `match` 分支调用 `t!("transfer.dd....")` 字面量。默认封面/引言文案随当前语言初始化（用 `rust_i18n::locale()` 或 Settings 语言判断——不直接用中文字符串比较生产代码，可用 `t!` 默认模板 key 取得对应语言的默认字符串填入输入框初始值，这样无需比较语言代码也不含中文字面量！例如 `cover_header: t!("transfer.dd.default_cover_header")`、`cover_subtitle: t!("transfer.dd.default_cover_subtitle")`、`introduction_placeholder` 同理，非常干净）。默认 `left_footer_text` 保持英文 `"Generated by Naviduck"`（纯 ASCII 不是 CJK，允许，但同样走 `t!("transfer.dd.default_left_footer")` 更统一）。

### 6.4 已定偏差与后续项

| # | 偏差/边界 | Navicat 基线 | naviduck M8 做法与理由 |
| --- | --- | --- | --- |
| D1 | 步骤 3 缩略图与步骤 4 左侧实时预览 | AppKit 富文本/HTML 打印预览视图 | 用**纯 GPUI 等比纸张版式样张**（纸张比例、边距框、模板 `accent`/`header_bg` 配色、封面文本/图像、真实已选对象名与字段样例、字体样式、页眉/页脚/页码开关实时响应）。理由：GPUI 无内建 WebView，引入 `wry`/WKWebView 桥接成本高且影响跨平台编译与依赖审计；样张覆盖全部布局参数的视觉反馈，最终精确 HTML 排版由「打开」在浏览器查看 |
| D2 | 字体设置面板 | `NAVPropertyFontControl`（macOS 系统字体面板：字体、字号、颜色、粗体、斜体） | 沿用 M7 `DictFontStyle` 的三档字体族（无衬线/衬线/等宽）+ 字号 + hex 颜色/色板 + 粗体/斜体紧凑控件，与 M7 已交付行为完全一致 |
| D3 | 边距单位 | nib/帮助写「边距（CM）」 | UI 标签与输入显示厘米（`cm`），内部存 `PaperConfig.margin_*_mm`（`1.6 cm = 16 mm`），与 M7 `.nmodel` 配置完全兼容 |
| D4 | 数据库范围中的服务器级整库与目录顺序 | 帮助页写按列表顺序生成，目录按服务器/库/模式层级组织 | 第 1 步允许选服务器/库/模式层级并做祖先去重合并；第 2 步展开为显式对象顺序列表（保存到配置文件的是显式有序列表 + 原始范围记录），文档正文与目录严格按第 2 步顺序生成（目录项带库/模式路径消歧），不擅自重排用户顺序 |
| D5 | 默认封面副标题/语言 | M7 `DataDictionaryConfig::default()` 硬编码英文 `"Database Model Documentation"` | M7 的 `Default` 不变（保护 M7 测试与文件兼容）；M8 向导首次初始化用当前语言的 `t!` 默认值（zh `数据库文档` / en `Database Documentation`），符合数据库数据字典语境 |
| D6 | 数据字典范围（对象类型与 NoSQL） | `data_dictionary.html` 列了 MongoDB；函数/实体也在模型字典出现 | M8 仅 `Family::Relational`（核心 MySQL/MariaDB/PG/SQLite 全测，DM8/MSSQL/Oracle 按 `object_ddl`/`table_columns` 能力；Oracle 表字段读取走 `table_columns` 回退，表设计不可用时降级字段表 + 警告而不整体失败）；对象类型支持表、视图、（按能力）物化视图、函数/过程；MongoDB 集合字典留后续专项 |

---

## 7. 测试与验收

### 7.1 测试设计

- **下沉回归（防 M7 破坏）**：
  - `naviduck-er` 既有字典 `config`/`render` 全部单测、`er_ui` 字典集成测试原断言通过。
  - 新增固定 `.nmodel` `DataDictionaryDoc` JSON fixture（含封面自定义图像 base64、自定义字体颜色/字号、纸张横向 Letter、正文开关子集、`template` 字段），测试 `config_from_doc`/`write_to_doc` 往返 JSON 字段与值完全相等。
  - 新增渲染等价/结构测试：对一个含物理表/视图/函数的概念+逻辑混合 `WorkspaceDoc` 调用 `naviduck_er::dictionary::render_dictionary_html`（薄包装）渲染 HTML，断言包含封面标题、目录锚点数、每个表字段名/索引/外键/检查文本、HTML 转义（对象名含 `<`、`&`、`"`）正确、模板色值与 `@page` 纸张 CSS 正确，锚点 ID 在多次渲染间稳定。
  - `m7-dictionary-editor-*` 与 `m7-dictionary-generate-dialog-*` 浅深色截图重跑并逐张与基线对比目测。
- **纯逻辑单测**（`naviduck-transfer --lib`，无 GPUI）：
  - `add_scope_selection` 去重/父子范围包含合并/逆包含移除子项；范围变更后已选对象保留勾选与剔除出界对象逻辑。
  - `reorder_selected_objects` 单行/多选块上移下移、首尾边界、置顶置底。
  - `DictionaryObjectRef` 顺序保持：装配 `DictionaryRenderModel` 后 `sections` 顺序与第 2 步 `objects` 顺序严格一致（乱序输入验证渲染器不重排）。
  - `DataDictionaryWizardProfileData` 与 `TransferProfile::DataDictionary` 序列化往返、config JSON 往返、版本 `>1` 拒绝、缺失连接/对象标失效逻辑。
  - `file_url_from_path` 对 `/tmp/a b/中文#1%.html` 类路径编码出合法 `file:///tmp/a%20b/...` URL（无裸空格/`#` 未编码）。
  - `DataDictionaryConfig` 在 UI 绑定 `边距（CM）` 换算 `1.6 cm <-> 16 mm` 无精度漂移（误差 `< 1e-4`）。
- **实时装配与 SQLite 实库测试**（放 `crates/naviduck-transfer/tests/live/` 下新模块并在 `tests/live.rs` 挂载——SQLite 用例在无 `NAVIDUCK_LIVE` 时也运行；三库用例在 `NAVIDUCK_LIVE=1` 时由 CI `Integration` 自动跑）：
  - SQLite 内存/临时文件建多张表（含 PK/FK/CHECK/索引/注释/中文表名列名/生成列）与视图，生成 HTML 到临时目录：断言输出文件存在、以 `<!`/`html` 开头、内嵌 CSS 与 `@page`、包含表名/字段名/类型/主外键/检查与视图定义、时间戳文件名追加规则与覆盖保护生效（文件已存在且 `overwrite=false` 未勾选时不写文件并报提示；`write_html_atomic` 失败模拟不写坏原文件）、取消路径不生成新文件。
  - `NAVIDUCK_LIVE=1` MySQL 8 / MariaDB 11 / PG 16 实库读取目录生成多 schema/多库 HTML（含中文注释与表名），断言章节数、字段表与例程定义完整；Oracle/MSSQL/DM8 能力回退单测（用 mock 或能力标记验证表设计不可用时走 `table_columns` 字段表回退并记警告）。
- **Headless UI 测试**（`crates/naviduck-transfer/tests/data_dictionary_ui.rs` 或集成于 `naviduck/tests`——放在 `naviduck-transfer/tests/` 用 fake 会话/驱动 fixture 渲染独立窗口根视图）：
  - 独立窗口标题与最小尺寸、五步前进/后退、第 1 步空已选禁用下一步、双击/按钮添加与父范围合并、第 2 步搜索过滤不影响已选、↑/↓ 与右键置顶置底改变顺序、第 3 步 4 张卡片选择与 `apply_template_presets` 生效、第 4 步 5 个分段切换右侧表单与左侧样张更新（切换字段后绑定值改变）、封面/引言默认文案随语言正确、第 5 步默认路径/时间戳预览/未勾选覆盖时存在文件拒绝启动并提示、生成中 `取消` 与 `advance_clock` 后 `(Xs)` 更新、成功视图 `打开`（可注入 URL 捕获或用 `file_url_from_path` 单测 + 按钮存在性验证）与 `打开所在的文件夹...` 按钮、`返回修改/上一步` 回配置态保留设置。
  - 配置文件「保存 → 改乱界面 → 加载」完整恢复全部 5 步状态（含第 2 步对象顺序与第 4 步字体/边距配置）；「加载配置文件」菜单聚合跨连接列表。
- **浅深色截图与目测**（`crates/naviduck/tests/snapshot.rs` 新增 `m8-dictionary-*` 场景，输出 `target/snapshots/`）：
  - 至少覆盖：步骤 1 范围选择（浅/深）、步骤 2 对象选择与排序（浅/深）、步骤 3 四模板卡片（浅/深）、步骤 4 布局设置（封面/正文/纸张代表性分段 + 左侧预览，浅/深）、步骤 5 配置态（浅/深）、生成中状态（浅/深）、成功结果页与失败结果页（浅/深各一组代表性）。逐张打开检查：无文字重叠、无按钮被挤出、长文件名 `truncated`、深色下白底样张预览边界清晰、对比度可读。
- **性能与大数据量检查**：对一个含 200 张表（每张 30 列）的 SQLite 库生成 HTML，断言后台生成不阻塞 UI（模拟计时推进帧检查无长帧阻塞，HTML 文件正常产出、目录锚点 200+ 完整，HTML 体积与渲染耗时常数级记录）。

### 7.2 验收清单（批次 D 完成后勾选，规格 PR 阶段保持未勾选）

> 本机无 Docker 守护进程且未安装 `cargo-deny`/`cargo-audit`，三库 `NAVIDUCK_LIVE=1`（`crates/naviduck-transfer/tests/live/data_dictionary.rs`）与依赖审计留待 CI 执行；完整验证命令与目测记录见 [../pr/acceptance-m8-batch-d.md](../pr/acceptance-m8-batch-d.md)。

- [x] 共享引擎下沉：`DataDictionaryConfig` 等配置类型、模板预设、`resolve_output_path`、`default_dictionary_filename` 与 HTML 渲染核心迁入 `naviduck-schema::dictionary`（纯 Rust 无 GPUI，`scripts/check-deps.sh` 通过），`DictionaryLabels` 由调用方填充使 `naviduck-schema` 不依赖 `rust-i18n`；`naviduck-transfer` 不依赖 `naviduck-er`。（验证：`scripts/check-deps.sh` + `naviduck-transfer/Cargo.toml`）
- [x] M7 数据字典完全兼容：`from_doc`/`write_to_doc` JSON 字段与类型不变，`.nmodel` 旧 fixture 往返相等；M7 既有字典单测、`er_ui` 测试不改断言通过，`render_dictionary_html` 薄包装输出结构/字段/锚点一致；`m7-dictionary-*` 浅深色截图重跑目测与基线一致。（验证：`naviduck-er --lib`、`naviduck-schema --lib`、`er_ui`、`m7-dictionary-*.png` 截图目测）
- [x] 共享 HTML 生成正确：自包含单文件 HTML（内联 CSS、`@page` 纸张尺寸与方向/边距、模板 CSS、base64 内嵌页眉标志与背景图、可点击目录锚点、封面/页眉页脚/正文按配置开关输出），中文/特殊字符（`<>&"`）正确转义或按文本原样转义显示，对象名不翻译；原子写文件保证取消/失败不留半截文件且不损旧文件。（验证：单测 + `SQLite` 实库 + 生成物断言）
- [x] 独立窗口与五步框架：`816×690`（最小 `655×492`）独立窗口、`数据字典` 标题、顶部 `72pt` 粗体横幅各步文案精确、底部 `64pt` 操作栏含配置文件菜单、`上一步`/`下一步`/`开始` 状态机与生成中/结果态切换正确；二级弹窗不溢出遮罩。（验证：`data_dictionary_ui` headless UI + 浅深色截图目测）
- [x] 步骤一：列出全部 `Relational` 连接树（库/模式懒加载、非系统过滤、未打开连接自动请求打开），右栏范围添加/移除/移除全部，祖先包含去重与合并规则正确，`选择所有数据库` 工作；范围变更后回第 2 步已选列表保留有效项并提示更新。（验证：单测 + `data_dictionary_ui`）
- [x] 步骤二：左栏按范围展示候选对象（表/视图默认勾选，物化视图/函数过程按规格默认规则与能力列出）、`全选`/`取消全选` 与 `搜索` 过滤左栏（含 `32pt` 底栏）；右栏显示序号与对象顺序，支持 `上移`/`下移`/`置顶`/`置底`/移除/清空与失效对象标记/一键移除；至少 1 个有效对象才能下一步。（验证：单测 + `data_dictionary_ui` + 浅深色截图目测）
- [x] 步骤三与步骤四：4 套模板卡片（标准/简洁/现代/详细）使用 M7 既有 `TEMPLATE_CARD_WIDTH/HEIGHT` 与模板色展示缩略，切换模板应用 `apply_template_presets`；步骤四 5 段 `封面`、`目录`、`页眉或页脚`、`正文`、`纸张` label 与 nib 一致，右侧全部 §5.4 控件绑定 `DataDictionaryConfig` 对应字段（字体编辑器含 `parse_hex`/`to_hex` 颜色、边距显示 CM 内部存 mm），左侧纯 GPUI 纸张样张实时反映配置与第 2 步真实对象名，底部 `+`/`-` 缩放与预览下拉可用。（验证：单测 + `data_dictionary_ui` + 浅深色截图目测）
- [x] 步骤五与生成结果：`导出到文件:` 默认路径与 `浏览…` 工作；`将时间戳追加到文件名称` 默认开、旁边实时文件名预览正确；`覆盖现有文件` 默认关（存在文件未勾选时拒绝开始并红字提示），勾选后原子覆盖；`遇到错误时继续` 默认开控制单对象警告跳过 vs 立即中止（写入 IO 错误始终致命）；生成中 `正在生成 (0.0s)` 定时刷新、`取消` 取消且不写文件；成功显示 `已成功生成数据字典`/`文件路径:`/`打开`/`打开所在的文件夹...`（`file_url_from_path` 编码空格/中文/`#`/`%`）与日志区；有警告时显示黄色警告 Alert 与警告明细；失败显示 `生成数据字典报错`（或参数不可生成的 `无法生成数据字典`）与原始错误详情并保留配置可重试。（验证：单测 + `SQLite` 实库 + `data_dictionary_ui`（含 `advance_clock`）+ `step5-{config,result,error}` 浅深色截图目测）
- [x] 配置文件：`DataDictionaryWizardProfileData` + `TransferProfile::DataDictionary` v1 存取到 `.transfer/data-dictionary/`（不存密码，`config.model_id = null`、对象范围完全来自 `objects` 有序列表）；支持跨连接聚合「加载配置文件」、`从文件打开…`、保存/另存为/另存到文件；加载完整恢复 5 步全部状态，已删除连接/对象显式标警告不静默丢弃其余配置；高版本/损坏 JSON 拒绝且不改原文件。（验证：`naviduck-transfer --lib` + `data_dictionary_ui`）
- [x] 入口、实库与全量检查：Tools 菜单「数据字典…」顺序在「数据传输…」之后、「数据同步…」之前，命令目录注册且 `command_catalog` 测试通过，数据库/模式右键入口预填正确；SQLite 实库通过，三库 `NAVIDUCK_LIVE=1` 已挂入 `live` 套件待 CI；200 表 × 30 列生成基准通过；`fmt`/`clippy`/`check-raw-px`/`check-i18n`/`check-dialect-branches`/`check-deps` 与全 workspace 非网络/联网/Metal 截图测试全部通过，已更新 `progress.md` 与 `F-TOOL-004` 状态。（验证：各检查命令输出 + `m8_spike` + 截图目测）
