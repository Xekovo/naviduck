# M7 切片 0 验收记录：画布技术验证

- 分支：`m7-slice-0-canvas`
- 规格：[docs/design/70-models-er.md](../design/70-models-er.md) 第 2 节
- 覆盖：切片 0 画布技术验证（绘制方式、200 节点基准、中文测量/截断与缓存、离屏导出、headless 交互可测性）；不含功能编号
- 结论已写回 [70-models-er.md 第 2 节](../design/70-models-er.md#2-架构与共享画布切片-0-结论写回本节)

## 1. 交付范围

1. **`naviduck-util::diagram`（纯几何，无 GPUI）**
   - `Point` / `Size` / `Rect`（包含、相交、合并、平移、角点构造）、`Viewport`（世界↔屏幕、缩放锚点保持不变、25%~400% 夹取、平移、重置、`from_parts`）、`snap_to_grid` / `snap_point_to_grid`、`hit_test`（后绘制者优先）、`align`（六个方向）、`distribute`（水平/垂直等间距）。
   - 7 项单元测试：坐标往返、缩放锚点与夹取、网格吸附、命中顺序、矩形运算、对齐、分布。

2. **`naviduck-ui::diagram`（共享画布基元原型）**
   - `scene`：与屏幕绘制、导出共用的 `Scene` / `SceneItem`（`Rect`、`Ellipse`、`Text`、`Path`、`Image`），颜色以 `Rgba` 描述，可转 GPUI `Hsla`，场景坐标与世界单位 pt 一致。
   - `measure`：`DiagramTextCache` 用 GPUI 文本系统做单行测量与按字符截断（`…`），缓存键 `TextKey` 包含文本、字号、最大宽度、`window.rem_size()` 与 zoom 的浮点位模式，验证了 rem 或 zoom 变化时会重新测量。
   - `export`：同一份 `Scene` 直接生成 SVG（`<text>` 带字体族列表与字号、图像 base64 data URI）；PNG/JPEG 用 resvg（usvg + fontdb 系统字体）以 2× 光栅化；PDF 按纸张大小分页，每页嵌入 JPEG 位图（最小 PDF 写出器，无额外依赖）。
   - `sample`：`SampleDiagram` 原型视图。场景由 200 张表卡（标题 + 4 行字段，含中文供测量）、200 条正交连线、18 个形状与 2 张图像组成；提供两种渲染模式用于基准对比，以及点击命中、拖动吸附、方向键微移、Delete、⌘C/⌘V 剪贴板验证所需的交互。
   - `tokens::diagram`：登记 `GRID_SIZE`、`NODE_WIDTH`、`NODE_HEADER_HEIGHT`、`NODE_ROW_HEIGHT`、`CONNECTOR_WIDTH`、`PAGE_A4_WIDTH/HEIGHT`（暂定值，同步登记 02-design-tokens.md）。

3. **基准与测试**
   - `crates/naviduck-ui/examples/diagram_spike.rs`：release 下分别以混合模式与纯 canvas 模式逐帧计时拖动/缩放/平移，测量真实文本系统下 25%~400% 缩放的中文宽度与截断结果，输出截图与 SVG/PNG/JPG/PDF 样例到 `target/diagram-spike/`。
   - `crates/naviduck-ui/tests/diagram.rs`：4 项测试（文本测量/截断/缓存键、SVG/PNG/JPEG/PDF 导出、headless 点击/拖动/键盘/剪贴板交互、样例场景与双模式渲染）。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 几何单元测试 | `cargo test -p naviduck-util --lib diagram` | 7/7 通过 |
| 画布集成测试 | `cargo test -p naviduck-ui --test diagram` | 4/4 通过（导出测试在 macOS 实测中文有墨迹且不同汉字像素不同；无 CJK 字体的系统跳过墨迹断言） |
| release 基准与样例导出 | `env -u CARGO_TARGET_DIR cargo run --release -p naviduck-ui --example diagram_spike` | 见第 3 节实测数据 |
| 格式与静态检查 | `cargo fmt --all --check`、`cargo clippy -p naviduck-ui -p naviduck-util --all-targets -- -D warnings`、`scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 全部通过（0 warnings / 0 errors） |
| 应用外壳编译 | `cargo check -p naviduck --lib` | 通过（确认 `naviduck-ui` 新增依赖不影响现有界面 crate） |
| 会话竞态修复回归 | `cargo test -p naviduck-session --locked`、`cargo clippy -p naviduck-session --all-targets -- -D warnings` | 10/10 通过（含新增确定性回归测试）；clippy 通过；fmt 通过 |
| 依赖与许可证 | 对照 `Cargo.lock` 与 `deny.toml` | 未新增 crate；resvg/usvg（Apache-2.0 OR MIT）、tiny-skia（BSD-3-Clause）、fontdb（MIT）、image（MIT OR Apache-2.0）、base64（MIT OR Apache-2.0）均在 allow 列表；无 GPL。本机未安装 `cargo-deny`/`cargo-audit`，未在本地执行审计命令 |

## 3. 实测数据

环境：macOS（arm64），`--release`（opt-level=s / lto=fat），headless Metal 窗口 1440×900、zoom 0.75，每帧 `window.draw(cx).clear(cx)` 计时（不含 GPU present）；场景 200 表卡（每张标题 + 4 行字段）、200 条正交连线、18 个形状 + 2 张 PNG 图像；每项 120 帧。

| 模式 | 操作 | 平均 | p95 | 最大 | 超过 16.6 ms |
| --- | --- | --- | --- | --- | --- |
| Hybrid（子元素 + 背景 canvas） | 拖动 | 588.6 µs | 643.4 µs | 785.9 µs | 0/120 |
| Hybrid | 缩放 | 624.7 µs | 670.5 µs | 803.8 µs | 0/120 |
| Hybrid | 平移 | 568.8 µs | 632.5 µs | 709.7 µs | 0/120 |
| CanvasOnly（单 canvas） | 拖动 | 511.6 µs | 546.1 µs | 617.3 µs | 0/120 |
| CanvasOnly | 缩放 | 548.1 µs | 590.2 µs | 742.9 µs | 0/120 |
| CanvasOnly | 平移 | 490.3 µs | 551.5 µs | 591.2 µs | 0/120 |

中文测量（真实文本系统 macOS PingFang SC，13 pt，最大宽度 60 pt）：

| zoom | 整行宽 | 截断结果 | 截断后宽 |
| --- | --- | --- | --- |
| 25% | 48.47 px | `客户订…` | 12.44 px |
| 50% | 96.93 px | `客户订…` | 24.85 px |
| 100% | 193.48 px | `客户订…` | 49.08 px |
| 200% | 371.31 px | `客户订单…` | 115.12 px |
| 400% | 736.02 px | `客户订单…` | 227.35 px |

高缩放下可容纳字数略有变化（子像素取整），因此截断与测量缓存必须按 rem/zoom 失效并重测；各缩放级别宽度均不超过可用宽度。

导出样例（480×242 pt 小场景，含中文文本、折线、形状与内嵌 PNG）：

| 格式 | 大小 | 耗时 |
| --- | --- | --- |
| SVG | 1,744 B | 0.23 ms |
| PNG（2×，960×484） | 35,014 B | 37.4 ms |
| JPG（2×，质量 90） | 36,300 B | 20.1 ms |
| PDF（A4，2× 单页位图） | 79,118 B | 47.1 ms |

截图 `target/diagram-spike/diagram-spike-hybrid.png` 与 `diagram-spike-canvas-only.png` 已逐张目测：卡片、标题、字段、连线、网格与 A4 页面边框一致，两种模式渲染结果一致。导出 PNG 目测中文与图像正确嵌入、白底黑字。

## 4. 选型结论

- **绘制方式**：选混合方案。纯 canvas 每帧只快约 50–80 µs，两者都远低于 16 ms；混合方案复用 GPUI 的文本 shaping、截断、焦点与无障碍，只把网格、连线、矢量形状交给 `canvas` 路径（与 `explain_visual.rs` 一致）。
- **文本**：测量与截断走 GPUI 文本系统；`DiagramTextCache` / `TextKey` 键包含 rem、zoom、字号、最大宽度与样式位模式。屏幕渲染直接使用已拟合好的文本，导出复用同一 `Scene`，避免两套截断逻辑。
- **导出路径**：SVG 直接序列化场景；PNG/JPEG/PDF 用 resvg 光栅化同一 SVG（系统字体 + 内嵌图像），导出模块无 GPUI 依赖，可后台执行；PDF 首版每页嵌入 2× JPEG 位图。
- **依赖与许可证**：resvg / usvg（Apache-2.0 OR MIT）、tiny-skia（BSD-3-Clause）、fontdb（MIT）、image（MIT OR Apache-2.0）、base64（MIT OR Apache-2.0）均已在 `Cargo.lock` 中且符合 `deny.toml`，无新增包、无 GPL。
- **已知限制**：① 帧耗时不含 GPU present；② 样例未做视口裁剪，切片 1 的 `DiagramView` 需按可见区域裁剪；③ 导出文本基线暂按 `origin.y + 0.8 × 字号` 估算；④ PDF 暂整图光栅化后分页裁剪；⑤ canvas 模式下图像仍用 `img` 子元素；⑥ 导出依赖系统中文字体。
- 后续切片按规格继续：切片 1 将此原型收敛为 `naviduck-util::diagram` + `naviduck-ui::diagram::DiagramView` 与 `naviduck-er` 工作区。

## 5. 变更文件

- 新增 `crates/naviduck-util/src/diagram.rs`
- 新增 `crates/naviduck-ui/src/diagram/{mod,scene,measure,export,sample}.rs`
- 新增 `crates/naviduck-ui/examples/diagram_spike.rs`
- 新增 `crates/naviduck-ui/tests/diagram.rs`
- 修复 `crates/naviduck-session/src/sessions/{operation.rs,tests.rs}`（见第 6 节）
- 修改 `crates/naviduck-util/src/lib.rs`、`crates/naviduck-ui/src/{lib.rs,tokens.rs}`、`crates/naviduck-ui/Cargo.toml`、`Cargo.lock`
- 更新 `docs/design/70-models-er.md`（第 2 节结论与验收清单）、`docs/design/02-design-tokens.md`、`docs/progress.md`
- 本记录 `docs/pr/acceptance-m7-slice-0.md`

## 6. CI 附带修复：会话撤销与连接完成竞争

PR 的 `linux-x86_64` 作业在 `naviduck-session` 原有测试 `retired_connect_waits_for_initialization_cleanup_before_reopen` 失败（`error.is_outcome_unknown()` 为 false）。根因是 `OperationScope::run_with_cancel` 的竞态：撤销与驱动连接完成发生在同一轮 poll 内时，`select!` 已先轮询 `until_revoked`（当时为 pending），随后 `poll_fn` 里的连接就绪并赢得该轮 select；进入业务闭包前的第二次 select 观察到撤销并返回 `interrupted(started=false)`，丢失了初始化 SQL 可能已写入的「结果未知」标记。

修复：未执行业务闭包而中断时，把 `initialization_may_write` 也计入未知结果（`interrupted(started || initialization_may_write)`）。新增确定性回归测试 `revocation_racing_connect_completion_keeps_unknown_initialization_outcome`：在驱动 connect 的同一轮 poll 内撤销 scope，不修复时该测试在 `assert!(error.is_outcome_unknown())` 处失败，修复后通过；`naviduck-session` 全部 10 项测试通过。
