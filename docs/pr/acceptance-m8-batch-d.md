# 验收记录：M8 批次 D — 数据字典（`F-TOOL-004`）与共享渲染引擎下沉

- **分支**：`m8-batch-d-data-dictionary`（基于 `main` `68c96cb`）
- **对应规格**：[81-data-dictionary.md](../design/81-data-dictionary.md)（§7.2 清单全部勾选）、[80-data-transfer-sync.md](../design/80-data-transfer-sync.md)

## 1. 交付摘要

1. **共享渲染引擎下沉（`naviduck-schema::dictionary`）与 M7 兼容**：
   - 将纯 Rust 配置结构 `DataDictionaryConfig`（含 `CoverConfig`、`HeaderFooterConfig`、`BodyConfig`、`PaperConfig`、`DictFontStyle`、`EmbeddedImageConfig`）、模板预设 `DictionaryTemplate`、`DictionaryLabels`、`DictionaryRenderModel`、`table_section_from_design`、`render_html`、`write_html_atomic`、`resolve_output_path`、`default_dictionary_filename`、`escape_html` 与 `stable_fnv1a64` 下沉至 `naviduck-schema::dictionary`。
   - `naviduck-schema` 不引入 `gpui` 与 `rust-i18n`，所有展示标签通过 `DictionaryLabels` 注入；`naviduck-transfer` 不依赖 `naviduck-er`。
   - `naviduck-er::dictionary` 改为薄兼容层与 `WorkspaceDoc` 适配器（`config_from_doc` / `write_config_to_doc`），`.nmodel` JSON 字段与渲染输出保持兼容。
2. **工具函数与资产扩展**：
   - `naviduck-util::format::file_url_from_path` 正确对空格、`#`、`%`、中文 UTF-8 字节编码输出 `file://` URL。
   - `naviduck-ui::assets` 补齐 `decode_base64_image` 与 `square-check` 图标。
3. **实时装配流水线与 5 步独立窗口（`naviduck-transfer`）**：
   - `pipeline::dictionary` 实现多连接/库/模式范围合并、对象候选加载、步骤 2 有序列表调整与失配保留、`table_design::load` + `table_columns`（针对 `table_designer=false` 方言）回退、单对象错误按 `continue_on_error` 隔离、原子写文件与取消保护。
   - `ui::data_dictionary` 提供 `816×690`（最小 `655×492`）五步独立窗口：范围选择、对象筛选与排序、四模板卡片预设、五段布局设置与纯 GPUI 样张预览（含封面/目录/页眉页脚/正文/纸张与 CM↔mm 换算、十六进制字体色编辑）、文件输出与生成进度/日志结果页；接通 ProfileBar（`TransferProfile::DataDictionary` v1，`.transfer/data-dictionary/`）。
4. **入口、菜单与双语文案**：
   - 注册 `OpenDataDictionary { scope }` 动作，接入工具菜单（位于「数据传输…」与「数据同步…」之间）、命令目录 `tools.data_dictionary` 与导航树数据库/模式右键菜单；`naviduck-transfer`、`naviduck`、`naviduck-navigator` 均补全中英文文案。

## 2. 验证结果

### 2.1 静态检查与代码规范（最终代码改动后执行）

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式检查 | `cargo fmt --all -- --check` | 通过（退出码 0） |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | 通过（退出码 0） |
| 裸像素检查 | `bash scripts/check-raw-px.sh` | 通过（`raw-value check passed`） |
| i18n 检查 | `bash scripts/check-i18n.sh` | 通过（退出码 0） |
| 方言分支检查 | `bash scripts/check-dialect-branches.sh` | 通过（退出码 0） |
| 依赖方向检查 | `bash scripts/check-deps.sh` | 通过（`dependency check passed`） |

### 2.2 单元、UI、实时与性能基准测试（最终代码改动后执行）

> 说明：沙箱无外网、无本地端口绑定与钥匙串访问权限，因此联网/钥匙串/Metal 截图三项在沙箱外执行，其余全工作区测试在沙箱内执行。

| 范围 | 命令 | 结果 |
| --- | --- | --- |
| 非网络工作区全部 crate | `cargo test --workspace --exclude naviduck --exclude naviduck-plugin --exclude naviduck-redis --locked` | 通过（包含 `naviduck-util` 49 项、`naviduck-ui` 22 项、`naviduck-schema` 53 项、`naviduck-er` 23 项 + `er_ui`、`naviduck-transfer` 57 项 lib + `data_dictionary_ui` + `live` 8 项 SQLite 等） |
| 插件非联网测试 + 联网测试 | `cargo test -p naviduck-plugin --lib --test coexistence_verify --test slice2_apis --test slice3_panels --locked` + 沙箱外 `env -u CARGO_TARGET_DIR cargo test -p naviduck-plugin --test slice4_drivers --locked` | 全部通过（`slice4_drivers` 2 passed） |
| Redis 全量测试 | 沙箱外 `env -u CARGO_TARGET_DIR cargo test -p naviduck-redis --locked` | 通过（15 unit + 10 live passed） |
| 外壳单测 + 非截图集成测试 | `cargo test -p naviduck --lib --locked -- --skip update::tests` + 沙箱外 `env -u CARGO_TARGET_DIR cargo test -p naviduck --lib --locked update::tests` + `naviduck` 14 个集成测试二进制（`app_menu`、`command_catalog` 等） | 全部通过（`lib`: 13 + 23 passed；14 个集成测试均 passed） |
| Metal 截图测试 | 沙箱外 `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --locked` | 通过（退出码 0，生成全部基准与 M7/M8 截图） |
| 200×30 数据字典性能基准 | `NAVIDUCK_M8_SPIKE=1 cargo test -p naviduck-transfer --test m8_spike spike_200_tables_30_columns_data_dictionary --locked -- --nocapture` | 通过（`elapsed: 806.097166ms, html=866860 bytes`） |

### 2.3 截图目测与回归修复

已通过图片读取工具逐张核对 `target/snapshots/` 下 M8 字典与 M7 字典回归截图：
- `m8-dictionary-step1-{light,dark}.png`
- `m8-dictionary-step2-{light,dark}.png`
- `m8-dictionary-step3-{light,dark}.png`
- `m8-dictionary-step4-cover-light.png`、`m8-dictionary-step4-body-dark.png`、`m8-dictionary-step4-paper-light.png`
- `m8-dictionary-step5-config-{light,dark}.png`
- `m8-dictionary-step5-result-{light,dark}.png`
- `m8-dictionary-step5-error-{light,dark}.png`
- `m7-dictionary-editor-{light,dark}.png`、`m7-dictionary-generate-dialog-{light,dark}.png`

首轮目测发现三项问题并已修复复测：
1. 步骤 3 点击模板卡片弹出右上角 Toast 遮挡后续步骤徽章栏：移除持久 Toast，改为卡片边框高亮与对勾反馈；
2. 步骤 5 `transfer.dd.export_to_file` 文案尾部多余冒号与 `FormRow` 拼接产生 `导出到文件::`：已去掉文案尾部冒号；
3. 步骤 4 正文页字体编辑器在右侧窄栏内出现 `I` 按钮与色块换行：收紧选择器与输入框宽度，重跑截图后两行均单行对齐。
（生成中瞬态 `GeneratePhase::Running` 进度条、`advance_clock` 计时与取消按钮逻辑由 `data_dictionary_ui` 与 `live::data_dictionary` 覆盖。）

### 2.4 CI 留待项

- **三库 `NAVIDUCK_LIVE=1` 实库测试**：本机无运行中 Docker 守护进程；`crates/naviduck-transfer/tests/live/data_dictionary.rs` 中的 `data_dictionary_round_trip` 已接入 `mysql`/`mariadb`/`postgres` `suite(db)`，交由 CI `Integration` 工作流执行。
- **依赖安全与许可审计**：`cargo deny --all-features check` 与 `cargo audit` 本机未安装，交由 CI `security-audit` 工作流执行。
