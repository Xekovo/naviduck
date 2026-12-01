# M3 并排目测验收记录

日期：2026-12-01。分支：`m3-visual-acceptance`。对照基线：本机 Navicat Premium 17（PostgreSQL `localhost_5432`）。前置功能与实库行为验收见 [M3 本机验收记录](acceptance-m3.md)。

## 1. 查询编辑器语法配色并排对照（30-query-editor.md §13）

通过 `screencapture` 截取 Navicat 17 查询编辑器（`reference/navicat-query-sql-light.png`），并与 `target/snapshots/query.png` / `query-dark.png` 并排核对后，更新 [navicat.json](../../crates/naviduck-ui/themes/navicat.json) 两套主题的 `highlight.syntax`（两套均保留完整 `editor.*` 与 `syntax` 键，并在 [02-design-tokens.md](../design/02-design-tokens.md) 登记来源）：

| 词法类别 | Navicat 浅色实测 | `Navicat Light` 更新值 | `Navicat Dark` 同步值 |
| --- | --- | --- | --- |
| `comment` / `comment.doc` | 灰色 | `#808080` | `#9D9D9D` |
| `string` / `string.escape` | 红色 | `#C41A16` | `#F28B82` / `#EA7B71` |
| `number` | 绿色 | `#1C7D43` | `#81C995` |
| `keyword` / `function` | 蓝色 | `#0433ff` / `#0000A2` | `#87B1F6` / `#B3C5F3` |

- 行号、代码折叠、括号高亮、自动换行、缩放已在 `naviduck-query` 实现并由 `query.png` / `query-dark.png` 与 `editor_spike` 验证。

## 2. 解释视图与消息页措辞对照（31-query-results.md §11）

- **消息页措辞**：对照 Navicat 消息页截图（`reference/navicat-query-messages-light.png`），Navicat 输出格式为：
  ```text
  > OK
  > 查询时间: 0.008s
  ```
  已将 [tabs.rs](../../crates/naviduck-query/src/results/tabs.rs) 中的 `t!("query.time")` 更新为 `t!("query.info_query_time")`（`查询时间` / `Query Time`），并同步更新 `naviduck_query::results::tests::messages_follow_navicat`。
- **解释视图与阈值**：
  - `NAVIDUCK_LIVE=1 cargo test -p naviduck-query live_plans` 通过，覆盖 MySQL 8.4、MariaDB 11、PostgreSQL 16 服务端计划解析。
  - `naviduck-util::explain::tests::postgres_costs_add_up_to_the_root` 验证统计信息成本合计等于根节点成本。
  - `crates/naviduck-query/src/explain_visual.rs` 默认阈值 `50%`，`share >= threshold` 节点数字标红，与 `reference/navicat-explain-light.png`（阈值 `50` 标红）一致；`target/snapshots/query-explain.png` 目测通过。

## 3. 检查汇总

- `cargo fmt --all --check`：通过
- `cargo clippy --workspace --all-targets --locked -- -D warnings`：通过
- `scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh`：全部通过
- `NAVIDUCK_LIVE=1 cargo test -p naviduck-query live_plans --locked`：通过
- `cargo test --workspace --locked`：全工作区通过
- `cargo test -p naviduck --test snapshot`：重新生成并目测确认 `query.png` / `query-dark.png`
