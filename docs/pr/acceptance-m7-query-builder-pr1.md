# M7 查询创建工具 PR1 验收记录：模型、SQL 生成、子集解析与编辑器同步

分支：`m7-query-builder`
规格：[71-query-builder.md](../design/71-query-builder.md)（§1、§2、§8、§9）
功能：`F-QRY-013`（整体仍为 `进行中`，本 PR 交付第 1/3 切片）

## 1. 实现范围

1. **纯逻辑 `SelectQuery` 模型与 SQL 生成（`crates/naviduck-query/src/builder/model.rs`）**
   - 模型：`SelectQuery` / `Layer`（`distinct`、`items`、`joins`、`select`、`where_conditions`、`group_by`、`having`、`order_by`、`limit`）、`FromItem`（表、子查询、表达式）、`TableRef`、`Join` / `JoinKind` / `JoinCondition`（`ON` / `USING`）、`SelectItem` / `Aggregate`、`Condition`（`NOT`、运算符、`ConditionValue`、连接词、`open`/`close` 括号层级）与 `BuilderProblem` 校验项。不依赖 GPUI，不读写界面状态。
   - SQL 生成只用 `Dialect` 能力方法（`quote_ident`、`qualified`、`lex` 以及新增的 `supports_limit_offset` / `limit_offset_sql`），不比较 `Dialect::id()`。生成后经 `naviduck_util::sql_format::beautify` 美化；`preview_sql` 支持子查询层路径与「仅显示当前层」片段（供 PR2/PR3 SQL 窗格调用）。
   - 校验：层内别名唯一（忽略大小写）、空表名、子查询缺别名或不完整、非法表达式片段（经 `span::check` 单语句与括号闭合检查）、无效/重复联接目标、自定义联接类型白名单（仅限 `… JOIN` 关键字序列，防注入）、非交叉联接缺 `ON`/`USING`、条件右值缺失或非法、括号不配对、`LIMIT`/`OFFSET` 不支持或仅给 `offset`。
   - 级联清理：`Layer::remove_item` 删除 FROM 项时同步清理引用其有效名称的联接、输出字段、条件、分组与排序，并重新平衡括号范围。
2. **SELECT 子集解析器（`crates/naviduck-query/src/builder/parse.rs`）**
   - 基于 `naviduck_sql::span` 的 `spans` / `check` 切分 token，不另写引号/注释扫描器；忽略注释与 `DELIMITER` 行，允许末尾单个分号，拒绝空语句以外多语句（非空 SQL 解析失败分类为 `BuilderParseError`：词法错误、非 SELECT、多语句、意外 token、不支持语法）。
   - 支持限定表名（1/2/3 段按方言 `has_schemas` 映射到 `database`/`schema`）、别名（`AS` 或空白分隔）、自连接别名、DISTINCT、五种联接与自定义 `NATURAL JOIN` 等白名单联接、`ON`/`USING`、聚合（COUNT/SUM/AVG/MIN/MAX）、表达式原样保留、`WHERE`/`HAVING` 的 `AND`/`OR`/`NOT`/括号与常用运算符（含 `ILIKE`、`BETWEEN`、`IS [NOT] NULL`、`IN` 列表）、`GROUP BY`/`ORDER BY`/`LIMIT [OFFSET]` 与子查询层。
   - 往返保证：`parse(to_sql(q))` 得到等价模型；对无法确定归属的语法保守报错，不猜测。
3. **编辑器接线与双向同步（`crates/naviduck-query/src/editor/{builder_ui.rs,toolbar.rs,session.rs,editing.rs,mod.rs}`）**
   - 启用工具栏第一行「查询创建工具」按钮（`query-builder`），激活时显示高亮底色；接入 `Query > 查询创建工具` 菜单项勾选状态（`naviduck-ui::tabs::ActiveMenu::query_builder` 与 `set_query_builder_menu`）、默认快捷键 `⌥⌘B`（`alt-cmd-b`）与 `CommandRegistry` 条目 `query.builder`（支持命令面板检索）。
   - 打开工具：空白缓冲区从空模型开始；可解析的单 SELECT 直接载入模型且**不弄脏缓冲区、不改写原文**；不可解析非空 SQL 弹出警示对话框「当前 SQL 无法在查询创建工具中编辑」，仅「取消」「替换为空查询」两个按钮（`skin::two_choice_footer`）。确认替换以一次原子编辑清空文本，保留撤销栈（⌘Z 一步恢复原 SQL），并打开空构建器。
   - 结构化写回：`set_builder_query`（供 PR2/PR3 UI 调用）更新模型并把生成的 SQL 以一步撤销写回编辑器文本，同步 `dirty` 标记与结果预览；`builder_echo` 防止模型刚写出的文本被 `on_text_changed` 立刻重解析而丢失尚未填入右值的编辑行。用户手动改文本或撤销/重做编辑器缓冲区时，`sync_builder_from_text` 在文本可解析时回同步模型，不可解析时保留模型和文本由用户继续编辑。
   - 关闭工具：清空结构化状态回到文本视图，保留最后生成的 SQL；`DumpedQuery` 格式未改动（符合 §9.1 纯 SQL 持久化）。
   - 目标切换守卫：`pick_connection` / `pick_database` / `pick_schema` 切换到不同目标且构建器已有 FROM 对象时，弹出「更换目标将清除查询创建工具中的对象」确认框；取消保持原目标与模型不变，确认清空模型与生成 SQL 后执行目标切换。无 FROM 对象或选择同一目标不打扰。
   - 运行守卫：构建器激活且模型不可运行（`!q.is_runnable(d)` 或无方言）时第二行工具栏「运行」按钮禁用，`Run`（`RunKind::All`）入口同样拦截；停止、解释、运行当前/选中语句、保存、美化与结果区保持原有行为。
4. **PR1 过渡界面（明确留待 PR2/PR3 替换）**
   - PR1 尚未实现三栏对象/图表/准则窗格与右侧独立 SQL 预览栏，而是用临时占位面板覆盖编辑器区域展示状态提示与生成 SQL 预览；`Editor` 组件保持挂载在覆盖层下方；打开工具后焦点交给构建器面板的 `QueryBuilder` 键上下文（避免盲输入改写被盖住的 SQL），该面板与根 `QueryEditor` 都注册了 `Undo`/`Redo` 转发处理，点击工具栏按钮或焦点在构建器面板上时按 ⌘Z/⇧⌘Z 都能到达编辑器缓冲区的撤销栈（PR1 调试发现直接卸载 `Editor` 或 `readonly` 都会让撤销失效/清空历史，故两者均不用）。
   - 未选连接/模式或无方言时状态提示为「请先在工具栏选择连接、数据库和模式」；有方言时按模型是否可运行显示就绪/待补全提示。

## 2. 检验结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式与 clippy | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 通过（clippy exit 0） |
| 脚本静态检查 | `scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 全部通过 |
| 纯模型与解析单测 | `cargo test -p naviduck-query --lib builder::` | 12 passed（跨 MySQL/PostgreSQL/SQLite 往返、Oracle `LimitUnsupported` 能力差异、全联接与 USING/NATURAL、子查询与 `preview_sql`、手写 SQL 别名/运算符/括号、函数来源与自定义运算符（含 `REGEXP`/`NOT ILIKE`/`IS DISTINCT FROM`/`!~*`）往返、自定义运算符白名单拒绝注入、空表名/空限定符与未完成项括号不外泄、重复别名/非法联接/注入值拒绝、移除级联大小写一致与 ON 引用清理及括号重平衡） |
| 查询 crate 全部单测 | `cargo test -p naviduck-query`（全部目标） | `--lib` 47 passed, 1 ignored；其余测试目标通过 |
| SQL crate | `cargo test -p naviduck-sql` | 25 passed |
| Headless UI | `builder_ui_tests`（含在 `--lib` 中） | 4 passed：按钮/动作开关与菜单勾选、打开不弄脏且关闭保留 SQL、解析失败取消/替换为空、焦点留在构建器面板时盲输入不改隐藏 SQL 且 ⌘Z/⇧⌘Z 一步撤销与重做恢复原文、`set_builder_query` 写回一步撤销与撤销/重做双向同步模型及运行禁用、目标切换取消/确认清空 |
| UI 基件与页签状态 | `cargo test -p naviduck-ui` | 全部通过（含新增 `set_query_builder_menu` 只跟随激活面板单测与 `every_icon_used_in_the_sources_loads`） |
| 外壳菜单、命令目录与集成测试 | `cargo test -p naviduck --lib` 及全部 14 个集成测试目标（`app_menu` / `close_prompt` / `command_catalog` / `command_palette` / `config_migration` / `plugins*` / `preferences_entry` / `present_main*` / `query_refresh` / `tabs`） | 全部通过（bin 单测 36 passed；命令目录内置项 macOS 150 / 其他平台 149） |
| 截图目测 | `cargo test -p naviduck --test snapshot` | exit 0；`query.png` / `query-dark.png` 按钮已启用；新增 `query-builder.png` / `query-builder-dark.png` 显示激活高亮、状态提示与 SQL 预览，浅深色布局正常 |

## 3. 偏差与遗留（交 PR2 / PR3）

- **PR2**：三栏布局与分隔条、对象窗格（目录加载/搜索/双击拖放/外键自动联接）、表/子查询/表达式卡片与画布交互、别名内联编辑、字段关系/表关系连线视图、子查询层进出与面包屑。替换临时占位面板并补充对象元数据加载中的 `allow_parking()` headless 测试。
- **PR3**：`FROM`/`SELECT`/`WHERE`/`GROUP BY`/`HAVING`/`ORDER BY`/`LIMIT` 准则页签、「添加字段到」右键菜单、右侧只读 SQL 窗格（复制与「仅显示当前层」开关）及无表 `No preview available.` 文案、`NAVIDUCK_LIVE=1` 多库生成 SQL 实库执行核对、关闭重开选项卡/弹出窗口经 SQL 恢复构建器打开态（视 §9.1 纯 SQL 持久化约束以 SQL 解析恢复）。
- **文案来源**：本机 `reference/help-text/` 下未找到 `query_builder.html` 导出文件，新增文案按 71 规格给定的中文标题/提示和 Navicat 简体中文习惯编写（`query.yml` 的 `en` / `zh-CN` 与外壳 `app.yml` 的 `menu.query_builder` 均成对提供）。
- **验收清单勾选**：`71-query-builder.md` §8 清单全部保持未勾选，直到 PR2/PR3 补齐完整三栏 UI、准则页签和实库验证后统一勾选。
