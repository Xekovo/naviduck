# M2 并排目测与数据走查验收记录

日期：2026-12-01。分支：`m2-visual-acceptance`。对照基线：本机 Navicat Premium 17（PostgreSQL `localhost_5432`）。

## 1. Navicat 并排目测与 AX 实测修正

通过 `tools/ax-dump.swift`、`tools/colors-dump.swift` 与 `screencapture` 导出 Navicat 17 主窗口、对象选项卡（详细信息视图）及表查看器（`mk_user_load_point`）的几何与界面，并与 `cargo test -p naviduck --test snapshot` 生成的浅色/深色截图（含新增的 `objects-list.png`、`objects-dark.png`）并排核对。

### 确认更新的实测 Token

变更仅写入 [tokens.rs](../../crates/naviduck-ui/src/tokens.rs)，来源均已在 [02-design-tokens.md](../design/02-design-tokens.md) 登记：

| Token | 原值 | 实测值 | 来源 |
| --- | --- | --- | --- |
| `toolbar.height` | `52`（暂定） | `55` | `ax:主窗口/AXToolbar` |
| `navigator.row.height` | `22`（暂定） | `22` | `ax:主窗口/AXOutline/AXRow`（核对一致，来源转正） |
| `list.header.height` | `23`（旧 nib） | `28` | `ax:主窗口/对象选项卡/详细信息表头` |
| `grid.row.height` | `20`（暂定） | `22` | `ax:主窗口/表查看器/AXRow` |
| `grid.type_header.height` | `34`（暂定） | `48` | `ax:主窗口/表查看器/列头` |

### 并排目测结论

- **对象选项卡（[20-objects.md](../design/20-objects.md) §8）**：
  - 列表视图（`target/snapshots/objects-list.png`）与详细信息视图（`target/snapshots/objects.png`、`target/snapshots/objects-dark.png`）三栏比例、对象工具栏、列头高度及行高与 Navicat 一致。
  - 详细信息视图排序与列选择开关已由 `crates/naviduck-navigator/src/objects.rs` 实现并在截图及 `objects` 逻辑中验证。
- **表查看器（[21-table-viewer.md](../design/21-table-viewer.md)）**：
  - `target/snapshots/viewer.png` 与 Navicat 表查看器（`reference/navicat-table-viewer-light.png`）的工具栏、双行类型表头（48pt）、数据行高（22pt）及底栏分页/记录数布局一致。

## 2. 21-table-viewer 数据走查与性能验证

| 验收项 | 证据 / 实测结果 |
| --- | --- |
| 打开 `sakila.actor`、`pagila.public.actor`、SQLite 测试表，分页、总行数、筛选、排序 | `NAVIDUCK_LIVE=1 cargo test -p naviduck-db --test live` 中 `table_viewer_sql_on_mysql_and_postgres` 通过（MySQL 8.4 `sakila.actor`、PostgreSQL 16 `pagila.public.actor` 分页/计数/筛选/排序）；`naviduck-grid --test viewer` 中 `paging_commits_first_and_auto_transaction_still_loads` 通过（SQLite 分页与 `auto_begin_transaction`） |
| 编辑、新增、删除后提交；提交失败显示原始错误并保留修改 | `naviduck-db::live::table_viewer_sql_on_mysql_and_postgres`（MySQL/PostgreSQL 更新、插入与回滚）、`naviduck-grid::grid::leaving_a_modified_row_requests_a_commit`、`naviduck-grid::viewer::paging_commits_first_and_auto_transaction_still_loads`；`naviduck-grid` 47 项单元测试 + 8 项网格测试 + 1 项查看器测试全部通过 |
| 开启事务后提交和回滚；关闭选项卡提示未结束的事务 | `naviduck-grid::viewer::tests`（`begin_transaction` 与 `ROLLBACK` 隔离）及 `naviduck::close_prompt::closing_a_tab_with_an_edit_asks_and_commits` |
| 区域选择后复制粘贴，以及“复制为 INSERT/UPDATE”格式 | `naviduck-grid::model::tests::rectangle_selection_copy_and_paste`、`naviduck-grid::grid::select_copy_and_edit`、`naviduck-postgres::dialect::tests::copy_as_insert_and_update_statements_format` |
| 10 万行数据滚动流畅 | `cargo run --release -p naviduck-grid --example spike`（100,000 行 × 20 列，加载 `165.78ms`）：逐行滚动平均 `3.87ms`、p95 `4.71ms`、max `5.37ms`（`0/300` 帧超过 `8.3ms`）；跳跃滚动平均 `5.17ms`、p95 `6.04ms`、max `6.63ms`（`0/300` 帧超过 `8.3ms`） |

## 3. 检查汇总

- `cargo fmt --all --check`：通过
- `cargo clippy --workspace --all-targets -- -D warnings`：通过
- `scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh`：全部通过
- `NAVIDUCK_LIVE=1 cargo test -p naviduck-db --test live --locked`：15/15 通过（含 `ssh_tunnel_to_mysql_and_postgres`）
- `cargo test --workspace --locked`：全工作区通过
- `cargo test -p naviduck --test snapshot`：全部截图（含浅色/深色与 `objects-list.png`、`objects-dark.png`）生成并逐张查看通过
