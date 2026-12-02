# 命令目录阶段 2：命令面板验收

日期：2026-12-02。分支：`feat/command-palette`。对应规格：[03-plugin-api.md 第 2.1–2.2 节](../design/03-plugin-api.md#21-命令目录的落地顺序)、[02-design-tokens.md 第 7.2 节](../design/02-design-tokens.md)。

## 实现摘要

- **规格补全与令牌登记**：
  - 在 [03-plugin-api.md](../design/03-plugin-api.md#22-阶段-2命令面板交互规格) 补齐阶段 2 交互规格：打开快捷键与单对话框生命周期、两级 `Escape`（先清非空查询再关闭并恢复焦点）、页脚 `CommandTarget` 筛选与 `@<target>` / `target:<target>` 内联前缀、空查询分组与非空查询相关度排序、`enabled == false` 条目的视觉与交互降级、双语空态、以及选中执行后恢复焦点再 `dispatch_action` 的契约。
  - 在 [tokens.rs](../../crates/naviduck-ui/src/tokens.rs) 新增 `command_palette::{WIDTH, MAX_LIST_HEIGHT, ID_MAX_WIDTH}`，并在 [02-design-tokens.md](../design/02-design-tokens.md) 登记。
- **外壳命令面板（`crates/naviduck`）**：
  - 在 [actions.rs](../../crates/naviduck/src/actions.rs) 与 [menus.rs](../../crates/naviduck/src/menus.rs) 新增全局快捷键 `secondary-shift-p`（`COMMAND_PALETTE_SHORTCUT`）绑定到 `OpenCommandPalette`，不改动既有菜单、`bind_keys` 或业务 `on_action` 路径，也不把 `OpenCommandPalette` 写入 `CommandRegistry`。
  - 在 [command_palette.rs](../../crates/naviduck/src/command_palette.rs) 与 [main_window.rs](../../crates/naviduck/src/main_window.rs) 组合只读 `CommandPalette`：读取 `CommandRegistry` 中全部 `show_in_palette == true` 的命令，通过 `CommandInfo::is_enabled(cx)` 实时判定可用性；使用 `gpui_kit::component::command::Command`（关闭内置 `.filterable(false)`，由外层实现多词/`@<target>` 过滤、相关度排序、`enabled` 优先与首选可用行同步）。
  - 严格使用具名 token 与 `palette(cx)` 配色；单行标题与 ID 使用 `naviduck_ui::skin::truncated` 放在 `min_w_0` 容器中；禁用项以 `p.disabled_text` 渲染且不可选中、不可回车/点击触发；`app.yml` 增加 `en` / `zh-CN` 双语 `palette.*` 文案，标题、分组与目标标签在打开和 `Settings` 语言切换时实时按当前 locale 解析。
  - 选中确认时再次校验 `is_enabled(cx)`，构造 `(info.action)()`，关闭对话框并将焦点恢复到打开前记录的 `FocusHandle` 后调用 `window.dispatch_action`，确保窗口级和面板级（如 `QueryEditor`）`on_action` 处理器均按原链路执行。

## 本机验证

环境：macOS（arm64）。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `scripts/check-i18n.sh` | 通过 |
| `scripts/check-dialect-branches.sh` | 通过 |
| `scripts/check-deps.sh` | 通过 |
| `scripts/check-raw-px.sh` | 通过 |
| `env -u CARGO_TARGET_DIR cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test -p naviduck --test command_catalog` | 1 项通过（验证全部 113 条内置命令在 `en`/`zh-CN` 下标题完整、无排除项混入、`objects.tables` 禁用态及 `secondary-shift-p` 可解析） |
| `cargo test -p naviduck --test command_palette` | 1 项通过（覆盖 `secondary-shift-p` 打开/切换与焦点恢复、`show_in_palette=false` 排除与空态提示、两步 `Escape`、`enabled=false` 行不可确认、页脚目标筛选 + 空态重置按钮 + `@workspace editor` 过滤并回车 `dispatch_action` 打开 `QueryEditor`、`QueryEditor` 焦点恢复后执行 `format.upper_case`、切换 `zh-CN` 后标题重解析） |
| `env -u CARGO_TARGET_DIR cargo test --workspace` | 通过（退出码 0；包含 `naviduck` 库测试 36 项含 `command_palette::tests` 3 项，与全工作区测试及 doc-tests） |
| `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot` | 通过（生成并逐张目测 `command-palette-light.png`、`command-palette-dark.png`、`command-palette-filtered-light.png`、`command-palette-filtered-dark.png` 浅深色与过滤/禁用态外观） |

## 验证边界

- 本地未安装 `cargo-deny` 与 `cargo-audit`（本次未新增外部依赖），待 CI 的 `Security Audit` 工作流复验。
- 本次改动不涉及数据库驱动与原生交互，未重跑实库 Docker 测试或渲染性能 spike。
