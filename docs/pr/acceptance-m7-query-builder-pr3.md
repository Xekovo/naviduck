# M7 查询创建工具 PR3 验收记录：准则页签、SQL 窗格与实库收尾

分支：`m7-query-builder-pr3`（基于已合入 PR2 的 `main`，合并提交 `6640826`）
规格：[71-query-builder.md](../design/71-query-builder.md)（§1、§4、§5、§8、§9）
功能：`F-QRY-013`（PR1、PR2、PR3 三片收口）

## 1. 实现范围

1. **七个可编辑准则页签（`builder_criteria.rs`、`builder_criteria_rows.rs`）**
   - 替换 PR2 底部只读联接摘要条，恢复 180pt `CRITERIA_HEIGHT` 区域；顶部七个真实页签按钮 `FROM`/`SELECT`/`WHERE`/`GROUP BY`/`HAVING`/`ORDER BY`/`LIMIT`（`TAB_HEIGHT` 26pt，激活态高亮）。
   - **输入缓存与焦点稳定**：所有行内文本输入按语义 slot（如 `sel_alias:{ix}`、`cond_val:{tab}:{ix}`、`limit_val`）复用 `Entity<InputState>`；文本输入每次 `InputEvent::Change` 直接写入模型并一步同步 SQL 与画布，**不清输入缓存**，保证光标与焦点不被重建丢失；结构变更（增删行、上下移、切页签、切运算符/聚合、菜单改表等）统一走 `finish_structural_edit` 清空缓存并从新模型重建输入。条件行括号在增删/移动后自动 `rebalance_conditions_parens`。
   - **FROM**：列出本层对象（表名选择按钮弹出本库对象菜单切换表/视图；别名输入；`ON/USING` 摘要与互切按钮；联线类型菜单与移除联线；移除对象级联）。支持「插入表/视图」（本库对象菜单）、「插入表达式」（行内可编辑 SQL 与别名）、「插入子查询」（按当前首表生成内嵌 SELECT 并自动别名）以及行上「编辑 SQL」（展开内联 SQL 输入+应用按钮，解析失败红字提示不提交）与「转换为子查询」（`Layer::convert_to_subquery` 包裹 `SELECT *` 并保留外层有效名使引用不断）。点击表名切换其他表（`Layer::replace_table`）：保留别名，异步取新表列后删除新表中不存在的已选字段并在状态栏提示移除数量，级联更新引用表名。
   - **SELECT**：`DISTINCT` 复选框、`*` 按钮（添加全局 `*`）与「全部字段(*)」按钮（为每个表对象添加 `别名.*`）、每行别名输入（`<别名>` 占位）、聚合菜单（无/COUNT/SUM/AVG/MIN/MAX；`*` 行仅提供无/COUNT）、上移/下移与移除按钮，与卡片复选框共用同一模型源双向同步。
   - **WHERE / HAVING**：行按钮「添加条件」「自定义条件」「取消括号」；每行两行紧凑布局：第一行含 `AND`/`OR` 连接词切换（首行不显示连接词）、`NOT` 切换按钮、左值输入（支持列/表达式/`COUNT(*)` 文本解析回类型化 `ExprRef`）+ 字段下拉选择菜单、运算符菜单（`=`、`<>`、`<`、`<=`、`>`、`>=`、`LIKE`、`NOT LIKE`、`IN`、`NOT IN`、`BETWEEN`、`IS NULL`、`IS NOT NULL` 与 `Custom…`）及 `Custom` 运算符文本输入；第二行按运算符类型渲染右值输入（`IN` 逗号列表、`BETWEEN` 双区间输入、`IS NULL` 无右值、其余单值 `<值>` 占位，字符串引号由用户输入或参数 `?`/`$1`/`:name` 原样透传）。切换运算符通过 `Condition::set_operator` 自动转换右值形状（`Text`↔`List`↔`Range`/`None`）。未完成行（空值、非法自定义运算符、非法表达式、括号不配对）显示红色「未完成」标记，不写入 SQL，并按模型 `problems` 禁用运行按钮；`(` / `)` 括号按钮调整括号层级，「取消括号」一键清空全部括号恢复平衡。行支持上移、下移、移除。
   - **GROUP BY / ORDER BY**：字段选择菜单添加字段（`expr-add` 动作），行展示方言引用名并支持上移、下移、移除；`ORDER BY` 行提供 `ASC`/`DESC` 切换按钮。
   - **LIMIT**：`限制行数` 与 `偏移量` 两个输入，纯函数 `parse_limit_inputs` 校验：两者皆空不写 `LIMIT`；只填限制输出 `LIMIT n`；两者都填输出 `LIMIT n OFFSET m`；非数字/负数/溢出或只填偏移量返回无效并返回 `None` 模型（不写入 SQL），同时本地输入框边框标红并显示原因提示，运行按钮不被残留的非法模型状态卡住。方言 `supports_limit_offset() == false` 时 `LIMIT` 页签按钮禁用并在页签栏下常显「当前数据库方言不支持 LIMIT/OFFSET 分页」原因。
   - **字段右键「添加字段到」带运算符**：PR2 的字段右键子菜单扩展为 `WHERE =`/`WHERE <>`/`WHERE <`/`WHERE LIKE`/`WHERE IN`/`HAVING =` 以及 `GROUP BY`/`ORDER BY ASC`/`ORDER BY DESC`；默认空值行按未完成规则处理。
2. **右侧只读 SQL 窗格（`builder_ui.rs`）**
   - 保留标题、复制按钮（无预览时禁用）和只读可滚动等宽 SQL 文本。
   - 新增子查询层「仅显示当前层」开关（`builder-only-current-layer` 复选框，行高 token `builder.preview_switch_height` 14pt），只改变预览文本为 `preview_sql(layer_path, d, true)` 的当前层 SQL 片段，**不改动编辑器缓冲区的完整生成 SQL**（切换开关后编辑器文本逐字不变，headless 测试断言）。
   - 当前层无对象或无方言时显示规格指定的 nib 同文案字面量 `No preview available.`（i18n `en`/`zh-CN` 均为该字面量），`builder_preview_text` 返回 `(no_preview, text)` 作为 UI 与测试共用的单一数据源。
3. **目录刷新、缺失表与持久化恢复（§5、§8）**
   - 手动「刷新」按钮强制重新拉取列表与卡片详情（`force_details = true`），旧字段缓存在刷新期间继续显示避免闪空，详情返回后覆盖并重新生成 SQL；原有卡片位置不丢。
   - 新增 `WorkspaceEvent::DatabaseChanged` 订阅（查询执行后自动联动刷新发布的正是该事件），当连接与当前目标一致时自动重载目录。`builder._subscriptions` 统一随关闭工具释放。
   - **缺失表不参与生成 SQL**：`BuilderSession::sql_query()` 基于 `catalog_loaded` 与最新 `objects` 递归遍历层树，把缺失表用 `Layer::remove_item` 级联（同步清理其联接、字段、条件、分组、排序并重平衡括号）剔除；编辑器缓冲区 SQL、`builder_run_blocked`（可运行判定）和右侧预览均基于 `sql_query()`，而内存模型 `query` 保留缺失卡片（红标题/「缺失」徽标）供用户查看或移除。目录刷新/详情返回后自动把更新后的 SQL 写回缓冲区（未变化时 `write_builder_text` 提前返回，不弄脏文件）。
   - **纯 SQL 持久化与恢复**：`DumpedQuery` 仍只存 `{id, source, target}` 纯查询描述不写结构化状态；关闭重开查询后重新打开工具由 `SelectQuery::parse` 从纯 SQL 恢复（测试断言重开编辑器模型 SQL 与源模型 SQL 完全一致）。弹出窗口 `pop_out` 复用同一面板实体且 `QueryEditor::on_removed` 在 `tabs::removed` 为真时提前返回（不关闭会话、不清 `builder`/`builder_ui`），构建器状态直接随实体保留，切换激活时 `set_query_builder_menu` 同步菜单勾选。
4. **实库执行测试（`builder/live_tests.rs`）**
   - 自建仓表/自插种子/测完清理（`qb_pr3_cat_<label>`、`qb_pr3_item_<label>` 外键两表）：
     - `builder_generated_sql_executes_on_sqlite`（**无环境门禁，本地直接执行**）：生成的 JOIN + WHERE + SUM/COUNT 聚合 + GROUP BY + HAVING + ORDER BY DESC + `LIMIT/OFFSET` SQL 在真实 SQLite 上执行并核对精确结果行；子查询 FROM 生成的 SQL 与 `preview_sql` 仅当前层预览文本也实际执行并核对行数/结果。
     - `builder_generated_sql_executes_on_mysql_mariadb_postgres`（`NAVIDUCK_LIVE=1` 门禁，CI `Integration` 工作流 `--lib` 直接包含运行）：MySQL 8（`127.0.0.1:13306`）、MariaDB 11（`13307`）、PostgreSQL 16（`15432`）各自用对应 `Dialect` 生成 SQL 建种子执行并核对行集、子查询与当前层预览片段。
   - 本机未安装 Docker Desktop/守护进程，故本地实跑 SQLite 实库测试与全量非实库测试；MySQL/MariaDB/PostgreSQL 实库执行交由 PR 的 GitHub `Integration`（`mysql mariadb postgres`）CI job 实测验证（推送后跟踪结果并在验收记录中补记 CI 结果链接）。

## 2. 偏差与说明（71 §9 已定取舍下的边界）

- **FROM 页签高级菜单项精简**：71 §4 中 FROM 页签列出的部分右键菜单别名项（如「插入括号」「使用括号组合」「清除并转换」）通过本层 `ON/USING` 互切按钮、联线删除/类型菜单、表达式/子查询插入与表替换覆盖了核心用途，未逐字复刻全部弹出菜单条目；括号组合集中在 `WHERE`/`HAVING` 条件页签提供。
- **FROM 自定义联接类型文本编辑**：联线类型菜单提供标准五种类型（INNER/LEFT/RIGHT/FULL OUTER/CROSS）切换；自定义联接字符串模型已支持 `Operator`/`JoinKind::Custom` 与校验，标准菜单之外的高级自定义文本主要经 SQL 解析载入或后续增强。
- **聚合函数范围**：模型按规格核心五种 `COUNT`/`SUM`/`AVG`/`MIN`/`MAX` 提供选择（帮助页「聚合」菜单更全的长尾函数可经 SELECT 表达式/自定义输入补充）。
- **SELECT 空列表默认 `*`**：沿用模型 `raw_sql` 行为（`select` 为空时输出 `*`）；清空全部勾选输出后查询回到 `SELECT *` 默认语义。

## 3. 代码审查修正记录（PR3 双轴审查后修复）

- 表切换异步回填原先捕获旧行下标 `ix` 和当前层：改为捕获 `layer_path` 与原行稳定 `item_key`，回填用 `BuilderSession::with_layer_mut_at` 定位原层并按 `item_key` 重查当前位置，等待期间删行/移动/进出子查询层都不会替换错行（行已不存在则不改动）。
- 输入缓存清理补齐：面包屑切层、画布 Delete/右键移除、根 `star-on/off` 与联接类型/移除动作、外部文本/撤销回灌模型（`sync_builder_from_text`）均清理准则输入缓存，避免旧 `InputState` 文本串到另一层/行。
- 详情强制刷新批次改为单表容错：某张表 `table_columns` 失败（如刚被 DROP 的表）跳过该表继续返回其余表的新字段，`foreign_keys` 失败用空列表；整批不再因单表失败丢弃。
- 右侧「仅显示当前层」预览改为从规范模型取当前层 `BuilderSession::current_layer_preview_sql`（`layer_path` 对规范模型索引，不受缺失表剔除压缩下标影响）；空态判断基于剔除缺失表后当前层是否还有有效对象，全缺失时正确显示 `No preview available.` 并禁用复制。
- 补齐 `builder_clear_parens`（`Ungroup` / `取消括号`）i18n 键，并在 `WHERE`/`HAVING` 工具栏增加「插入括号」按钮；自定义联线类型支持菜单「自定义…」与行内自定义联线文本输入（模型白名单校验，注入词直接禁用运行并提示）。

## 4. 验证结果

| 检查项 | 命令 | 退出码与结果 |
| --- | --- | --- |
| 格式与全工作区 clippy | `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` | 通过 / `CLIPPY_EXIT=0`（0 警告） |
| 静态脚本 | `scripts/check-raw-px.sh`、`check-i18n.sh`、`check-dialect-branches.sh`、`check-deps.sh` | `RAW_EXIT=0`、`I18N_EXIT=0`、`DIALECT_EXIT=0`、`DEPS_EXIT=0` |
| 查询 crate 全量单测与 headless UI | `cargo test -p naviduck-query --lib` | `TEST_EXIT=0`（70 passed, 0 failed, 1 ignored；含新增 5 项 PR3 headless 测试与自定义联线白名单测试） |
| 本地实库生成 SQL 执行（无门禁） | `builder::live_tests::builder_generated_sql_executes_on_sqlite`（含在上述 `--lib` 中） | 通过：生成的联表/聚合/GROUP BY/HAVING/ORDER BY/LIMIT SQL、子查询 SQL 与 `preview_sql` 当前层片段在真实 SQLite 上执行并核对精确行 |
| SQL 解析 crate | `cargo test -p naviduck-sql` | `SQL_EXIT=0` |
| UI 基件 | `cargo test -p naviduck-ui` | `UI_EXIT=0` |
| 外壳测试 | `cargo test -p naviduck --lib --test app_menu --test close_prompt --test command_catalog --test command_palette --test preferences_entry --test tabs` | `SHELL_EXIT=0` |
| 全量浅深色截图与目测 | `cargo test -p naviduck --test snapshot` | `SNAP_EXIT=0`；已查看 `query-builder.png`、`query-builder-dark.png`、`query-builder-select-tab.png`、`query-builder-select-tab-dark.png`（结果位置临时设 `NewPage` 拍摄后还原，画面展示完整画布双卡片+`INNER` 连线、七个页签条、FROM/SELECT 可编辑行与右侧 SQL 预览，浅深色排版均正常；截图未提交） |
| 多库实库执行（MySQL 8 / MariaDB 11 / PostgreSQL 16） | `builder::live_tests::builder_generated_sql_executes_on_mysql_mariadb_postgres`（`NAVIDUCK_LIVE=1` 门禁，`--lib` 由 CI `Integration` 工作流执行） | 测试已编写完成（自建外键两表与种子、生成 SQL 与预览片段执行后核对行、测完 DROP 清理）；本机未安装 Docker 守护进程未本地执行，**待 PR 的 CI `mysql mariadb postgres` job 通过后 `F-QRY-013` 在 `progress.md` 转为 `完成`** |
