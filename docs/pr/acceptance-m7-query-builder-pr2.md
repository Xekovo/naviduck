# M7 查询创建工具 PR2 验收记录：三栏布局、对象窗格与图表窗格

分支：`m7-query-builder-pr2`
规格：[71-query-builder.md](../design/71-query-builder.md)（§1、§3、§5、§7）
功能：`F-QRY-013`（整体仍为 `进行中`，本 PR 交付第 2/3 切片）

## 1. 实现范围

1. **三栏可拖动分隔条布局（`builder_ui.rs`）**
   - 使用 `h_resizable` + `resizable_panel`（两侧按官方惯例 `.size(token).flex_none()`、中间自适应 flex）实现对象窗格 /（图表区 + 底部准则摘要区）/ 右侧 SQL 预览窗格，宽度 token `builder.object_pane.width`（220）、`builder.sql_pane.width`（300）按 71 §7 落地并登记到 `02-design-tokens.md`。
   - 右侧 SQL 预览窗格展示当前方言生成并经美化的 SQL（子查询层时预览对应层 SQL），带「拷贝」按钮复制预览文本；完整「仅显示当前层」开关和独立只读 SQL 组件留 PR3。底部准则摘要条使用 `CRITERIA_HEIGHT/2`（90pt）显示页签预览条、当前层联接列表和状态消息，完整七个可编辑准则页签在 PR3 替换（180pt `CRITERIA_HEIGHT` 保留给 PR3）。
2. **纯会话状态与纯模型编辑操作（无 GPUI，TDD 单测覆盖）**
   - `crates/naviduck-query/src/builder/session.rs`：`BuilderSession` 持有模型 `query`、`layer_path` 子查询层路径、对象列表缓存 `objects`、表/视图字段与外键详情缓存 `detail`、`catalog_loaded`/`loading`/`load_error` 状态、请求代号 `generation`（用于丢弃过期异步响应）与按层隔离的卡片位置 `positions`。包含大小写不敏感搜索过滤 `filter_object_indices`、复合外键配对 `fk_pairs_to`、子查询输出列推导、面包屑路径 `breadcrumb`、层进出与深度截断（`enter_subquery` / `go_to_layer_depth` / `clamp_layer_path`）、闭包式当前层修改 `with_current_layer_mut`、默认网格/自定义位置记忆与画布视图 ID 映射（卡片 ID 从 1 起、联接 ID 从 `1_000_000` 起，互不冲突）。
   - `model.rs` 新增纯编辑方法并带单测：`unique_alias` / `add_table`（自连接或重名自动分配 `_2`、`_3` 后缀别名）、`set_item_alias`（忽略大小写查重；冲突不提交；改名级联更新联接两端、输出字段、条件左值、分组与排序引用；空别名对表恢复原名）、字段勾选与 `*` 勾选切换（`toggle_table_star` 勾选时清理同表单字段冗余避免 `t.*, t.col` 重复）、`connect_columns` / `add_pair_join` / `has_join_between`（跨表字段相等联接按 FROM 项顺序决定 `JOIN` 挂载在 `right` 项、`ON` 左侧引用已加入表；已有右侧项的联接合并 `ON` 条件而不产生重复 `right` 项）、`remove_join` 与 `prune_unqualified_refs`（清理已删卡片对应的不带表前缀的手写字段引用并重平衡括号）。
3. **对象窗格（`builder_objects.rs`）**
   - 通过 `Sessions::run_rel` 在元数据会话上按 `Relational::list_objects` 加载当前 `Scope` 下表与视图（按 `object_kinds` 支持情况与 `dialect().is_system_object` 过滤系统对象），加载过程不阻塞前台 UI。
   - 支持搜索输入即过滤（`InputState` + `InputEvent::Change`）、刷新按钮、加载中提示、失败错误与「重试」按钮、空表提示、无目标/非关系型目标提示「请先在工具栏选择连接、数据库和模式」。
   - 行显示表/视图图标（`table` / `eye`，按 `tokens::icon_color` 着色）与 `truncated` 单行截断（父容器 `min_w_0`）；双击行或拖到中间图表窗格（`on_drag` 带拖动标签预览、画布 `drag_over` 高亮与 `on_drop` 接收）加入 `FromItem`。
   - 字段与外键详情按卡片按需加载（`table_columns` + `foreign_keys`，避免对象窗格列表阶段对整个库做 N+1 详情请求）；新表加入后从详情缓存双向查找外键（新表引用已有表、已有表引用新表），按 `fk_pairs_to` 分组复合列对调用纯模型生成默认 `INNER JOIN`（不重复建立已存在的对象对联接、不重排已有联接）；写回编辑器文本为一步原子 SQL 编辑并同步右侧预览。所有任务与订阅存于 `BuilderUiHandles`（`tasks` / `_subscriptions`），关闭工具或切换目标即取消任务并递增 `generation` 丢弃迟到响应。
4. **图表窗格（`builder_canvas.rs`，复用 `naviduck-ui::diagram::DiagramView`）**
   - 卡片展示标题（表名 `(别名)`，子查询别名，表达式文本/别名）、视图/子查询/缺失徽标与缺失表红头（按 71 §5 对加载目录后消失的表标记缺失；`ColumnInfo` 只含主键标记，非主键索引列目录未提供列级清单，本期字段行标记 PK 与外键，索引列级标记记为遗留）。
   - 给 `naviduck-ui` 的 `DiagramCardRow` 新增可选 `checkbox: Option<bool>`（默认其他调用方传 `None`）与专用事件 `DiagramViewEvent::CardRowCheckboxClicked { item_id, row_ix }`：行首绘制边框+对勾图标的复选框，点击复选框只发出该专用事件并 `stop_propagation`，不触发卡片选中/拖动；其他行区域保持原有 `CardRowClicked` 与字段行拖出连线（`row_drag_connect`）行为。已在 `naviduck-ui/tests/diagram.rs` 用 `click_at` 验证点击复选框发专用事件且不选中卡片，并在 `naviduck-er` 的事件匹配中显式忽略该新变体（er 卡片不开启复选框）。
   - 首行 `*` 复选框切换 `别名.*`，字段行复选框切换对应 `Column` 输出，勾选状态用 `highlighted` 同步高亮并写回 SQL 文本。PK 用现有钥匙前缀、FK 用 `↗` 前缀；字段名与类型由 `DiagramCard` 行 `text`/`detail` 排版。
   - 工具栏：面包屑（根节点显示 `(主查询)`，进入子查询层追加别名；点击上层按钮返回对应层，`Button` 禁用态标识当前层）、「字段关系」/「表关系」切换（字段关系按首条件列位置计算联线端点偏移，表关系落在卡片边缘）、自动布局按钮（调用 `naviduck_util::diagram::auto_layout` Sugiyama 布局并写回位置缓存）。
   - 子查询卡片双击进入子查询层（`enter_subquery`），标题单击或普通卡片双击/右键「编辑别名」进入标题内联编辑 overlay（`Input` 小输入框，Enter / `PressEnter` 提交、Esc 取消，别名冲突保留输入框并提示「该别名在当前层中已存在」）。
   - 字段行拖到另一卡片字段行（`RowDragConnected`，画布基元内建禁止同卡连接）生成或合并 `=` 条件；Delete/Backspace（`DeleteRequested`，焦点在画布且无输入编辑时）与右键「移除」移除卡片并级联清理关联联接、输出字段（含手写的无前缀列引用）、条件、分组和排序，在状态栏提示已移除并说明清理。
   - 右键菜单：卡片右键（含字段行上的「添加字段到 ▸ WHERE / HAVING / GROUP BY / ORDER BY ASC / ORDER BY DESC」子菜单，字段加到 GROUP BY/ORDER BY 立即可运行，WHERE/HAVING 默认空值行按模型规则标未完成并禁用运行、不进 SQL）与卡片级菜单（编辑别名、选择/取消全选、移除、在对象窗格中定位高亮）；联接线右键提供 INNER/LEFT/RIGHT/FULL OUTER/CROSS 勾选菜单与「移除联接」（用参数化 GPUI Action 在根编辑器 `on_action` 分发处理）。

## 2. 测试与验证

- **纯单测**：`model.rs` 新增别名自动去重与复合外键、别名级联与冲突拒绝、跨表连线归向与合并、级联清理不配对括号外泄测试；`session.rs` 新增子查询层导航/面包屑/子查询输出列、搜索过滤/复合 FK 分组/缺失标记/位置记忆/ID 映射、双向自动外键与幂等不重复、`mark_fk_flags` 测试。
- **Headless UI（真实本地 SQLite 文件目录，不依赖 Docker 实库）** `builder_pr2_tests.rs` 3 项：
  1. 对象窗格真实加载表与视图、搜索输入过滤、添加 `parent`/`child` 后自动按外键生成 `INNER JOIN` 并写入 SQL 文本、PK 标记、跨方言往返可解析与运行态校验通过。
  2. 画布真实鼠标 `click_at` 点击字段复选框切换输出字段并同步 SQL；字段行连接合并 `ON`；内联别名修改提交与冲突拒绝；通过 `window.dispatch_action` 派发联接类型动作切换为 `LEFT OUTER JOIN`。
  3. 含子查询的手写 SQL 打开工具后双击子查询卡进入子查询层、点击根面包屑按钮返回；「表关系」切换与自动布局按钮可用；通过窗口动作派发移除卡片后模型与编辑器文本同步清空。
- `naviduck-ui` 新增 `card_row_checkbox_click_emits_dedicated_event_without_card_drag` headless 测试，验证复选框点击命中与事件。

| 检查项 | 命令 | 退出码与结果 |
| --- | --- | --- |
| 格式与全工作区 clippy | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` | `FMT` 0 / `CLIPPY_EXIT=0`（0 警告） |
| 四项脚本静态检查 | `scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | `RAW_EXIT=0`、`I18N_EXIT=0`、`DIALECT_EXIT=0`、`DEPS_EXIT=0` |
| `naviduck-query` 全量单元/headless 测试 | `cargo test -p naviduck-query --lib` | `TEST_EXIT=0`（56 passed, 0 failed, 1 ignored；含 22 项 builder 纯模型/session 单测与 4 项 PR1 + 3 项 PR2 headless UI 测试） |
| SQL 解析 crate | `cargo test -p naviduck-sql` | `SQL_EXIT=0`（25 passed） |
| UI 基件与复选框测试 | `cargo test -p naviduck-ui` | `UI_EXIT=0`（含 `card_row_checkbox_click_emits_dedicated_event_without_card_drag` 与 `every_icon_used_in_the_sources_loads`） |
| 外壳单元与菜单/目录测试 | `cargo test -p naviduck --lib --test app_menu --test command_catalog --test command_palette --test tabs` | `SHELL_TESTS_EXIT=0` |
| 全量浅深色截图与目测 | `cargo test -p naviduck --test snapshot` | `SNAP_EXIT=0`；`query-builder.png` / `query-builder-dark.png` 已逐张查看：三栏分隔不重叠、左侧对象/视图图标与搜索框正常、两张卡片带复选框与 PK 图标、勾选行高亮并显示对勾、联线带箭头与 `INNER` 标签不压字段文字、底部联接摘要与右侧 SQL 预览及「拷贝」按钮均正常（截图未提交进 git） |

## 3. 偏差与遗留（交 PR3）

- **PR2 过渡期保留项**：底部准则区为只读摘要条（页签预览 + 当前层联接列表 + 状态提示），未做可编辑的七页签条件表；右侧 SQL 预览为本期提前提供的只读文本预览+拷贝按钮，「仅显示当前层」开关（14pt `builder.preview_switch_height`）与 `No preview available.` 空态留 PR3 完整 SQL 窗格收尾。
- **缺失表仅标记未从 SQL 排除**：71 §5 提到消失的表「不参与 SQL」，PR2 先在卡片上以红色标题和「缺失」徽标标出（由 `catalog_loaded` 判定），未改模型 SQL 生成去剔除缺失项（避免改变模型纯函数的输入语义）；目录刷新监听（`DatabaseChanged` 自动重载）、缺失表不参与 SQL 或移除引导放 PR3 收尾。
- **非主键索引列标记**：`Relational` 的 `table_columns`（`ColumnInfo`）不提供索引列归属，`table_children` 只返回索引名字符串；为避免为每张表拉取 DDL 解析，PR2 行标记覆盖 PK 与外键，普通索引标记位保留在 `DiagramCardRow.is_index` 默认 false，PR3 视需要补齐。
- **拖放落点**：对象窗格拖到画布时落在可见视口中心（按世界坐标换算并减半个卡片宽高），双击落在默认网格位；卡片添加后可自由拖动并记忆位置（点击「自动布局」可重排）。
- **实库验证**：PR2 目录加载与卡片字段/外键通过本地 SQLite 文件真实目录测试覆盖；MySQL/MariaDB/PostgreSQL 生成 SQL 的 `NAVIDUCK_LIVE=1` 实库执行验证统一在 PR3 与完整准则编辑一起做。
