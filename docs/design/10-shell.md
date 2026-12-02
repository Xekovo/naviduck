# M1 规格：应用外壳

覆盖功能：F-APP-001 ~ F-APP-007、F-APP-009、F-APP-010、F-APP-017（应用日志）、F-APP-018、F-APP-019、F-PREF-001、F-PREF-002、F-PREF-010、F-NAV-001（到数据库层级）、F-NAV-003（搜索）、F-NAV-006（连接与组的右键菜单）、F-NAV-008、F-REL-004。

行为来源：`main_window.html`、`navigation_pane.html`、`object_pane.html`、`information_pane.html`、`hot_keys.html`、`preferences_gen.html`。尺寸来源见 [02-design-tokens.md](02-design-tokens.md)。

## 1. 启动流程

外壳 `naviduck` 的 `main` 依次执行：

1. 在读取配置初始化各存储前，对配置目录执行版本检查与自动迁移（见第 11.1 节），收集迁移报告（成功项与失败项）。
2. 从 `settings.json` 读取日志目录与诊断开关，初始化 `tracing`（日志写入 `~/Library/Logs/naviduck/naviduck.log`，按天滚动），并把第 1 步的迁移摘要与失败详情写入日志。
3. 调用 `rust_i18n::extend!(gpui_component)`，从偏好设置中读取语言（默认跟随系统，`zh-*` 用简体中文，其余用英文）。
4. `application().with_assets(NaviduckAssets)`，其中 `NaviduckAssets` 先查找 naviduck 自有的图标，找不到再回退 gpui-kit 的 `Assets`。
5. 在 `run` 回调中依次执行：
   1. `gpui_kit::init(cx)`；
   2. `cx.set_app_identity(...)`，Bundle ID 为 `com.ekovovo.naviduck`。Dock 图标用 `crates/naviduck/resources/naviduck.png`。本地 `scripts/bundle-macos.sh` 把 `crates/naviduck/icons/naviduck.icns` 做进应用包。GitHub Actions 的 `cargo bundle` 在仓库根目录解析图标路径，使用 `crates/naviduck/icons/naviduck.icns`；打包后检查 `Contents/Resources/naviduck.icns` 存在，且 `CFBundleIconFile` 为 `naviduck.icns`。`cargo run` 启动时用同一张 PNG 调用 `setApplicationIconImage`（gpui 在 macOS 上忽略窗口的 `icon`）；
   3. 加载主题（默认 gpui-kit 的 Default；偏好设置可选 Navicat），`font_size` 设为 13，外观跟随系统或使用偏好设置中固定的外观；
   4. 初始化各 crate：`naviduck_app_state::init`、`naviduck_db::init`（启动 tokio 运行时）、`naviduck_connection::init`；
   5. 先 `cx.bind_keys(...)`，再 `cx.set_menus(...)`；
   6. 打开主窗口；若第 1 步有迁移失败，在主窗口打开后向用户弹出错误提示（说明受影响文件、原文件已保留及备份目录位置）。
6. 主窗口打开后，自动打开设置了“自动连接”的连接（F-CONN-012）。

## 2. 主窗口

```
┌──────────────────────────────────────────────────────────────┐
│ ● ● ●                      naviduck                          │ 标题栏（红绿灯 + 居中标题）
│ [连接▾] [新建查询] │ [表] [视图] [函数] [用户] [其它▾] [查询] ... │ 主工具栏（Expanded）
├────────────┬───────────────────────────────────┬─────────────┤
│ 导航窗格   │ [对象] [tab2] [tab3]               │ 信息窗格    │
│ 240        │ 对象窗格 734                        │ 264         │
│ (筛选栏)   │                                   │             │
├────────────┴───────────────────────────────────┴─────────────┤
│ 状态栏 24                                                    │
└──────────────────────────────────────────────────────────────┘
```

- 窗口选项来自 `TitleBar::window_options()`，并设置 `app_owns_titlebar_drag: true`。默认内容尺寸为 `window.default_size`（1240 × 800），最小尺寸 800 × 500（暂定，待 AX）。
- 标题栏：macOS 原生红绿灯，标题居中显示“naviduck”。标题栏和主工具栏共用 `color.window_bg` 背景，两者之间没有分隔线；工具栏下方有一条 `color.separator` 分隔线。
- 窗口位置和尺寸在关闭时用 `window.window_bounds()` 读取，写入 `state.json`；下次启动时作为 `WindowOptions.window_bounds` 恢复。
- 关闭主窗口时，如果有未保存的编辑器选项卡，逐个询问是否保存。退出应用（⌘Q）同样处理。
- 关闭最后一个窗口后进程仍留在程序坞。点程序坞图标，或选「窗口 > 显示主窗口」，会把仍在的主窗口（含最小化）带到前面；主窗口已经关掉时，按关闭前写入 `state.json` 的布局再开一个，不再做启动时的更新检查、自动连接、启动选项卡和崩溃恢复。

## 3. 主工具栏（F-APP-002）

- 按钮为“大图标加文字”：图标 `toolbar.item_icon`，文字使用 `font.size.small`，文字在图标下方；按钮之间的间距为 `toolbar.item_gap`。
- 按钮及其行为：

| 按钮 | 行为 | 适用 | M1 |
| --- | --- | --- | --- |
| 连接 ▾ | 点击打开新建连接的类型选择；下拉列出数据库类型，选中后直接进入对应表单 | 全部 | 实现 |
| 新建查询 | 在当前连接的当前数据库中新建查询（⌘Y） | 选中了已打开的连接时启用 | 禁用，M3 实现 |
| 表、视图、函数、用户 | 把对象选项卡切换到对应分类 | 选中了已打开的连接时启用 | 禁用，M2 实现 |
| 其它 ▾ | 下拉列出其余对象分类：事件 [My]、实体化视图 [PG]、索引和触发器 [Lite] 等 | 同上 | 禁用，M2 实现 |
| 查询、备份、自动运行、模型、BI | 切换到对应分类或工作区 | 同上 | 禁用，在对应里程碑实现 |

- 未实现的按钮显示为禁用状态，而不是隐藏，以保持布局与基线一致。实际按钮集合和顺序要在 AX 实测后核对。
- 每个按钮对应一个 Action，与菜单项共用（例如“连接”对应 `NewConnection`）。
- “查看 > 显示工具栏”（⌥⌘T）切换工具栏的显示，状态持久化。
- 实现：使用 `gpui-component` 的 `Toolbar`；按钮外观由 `naviduck-ui` 的 `ToolbarItem` 皮肤提供，因为 `Toolbar` 默认的 Small 尺寸不支持“图标在上、文字在下”。

## 4. Dock 布局（F-APP-001、F-APP-006、F-APP-007）

- 使用 `gpui-component` 的 `DockArea`。默认布局：
  - 左侧 dock：`NavigatorPanel`，宽 `pane.navigator.width`；
  - 中央：`ObjectPane`，由一个 `TabPanel` 承载对象选项卡和编辑器选项卡；
  - 右侧 dock：`InfoPanel`，宽 `pane.info.width`；
  - 底部 dock：默认为空、折叠。
- 分隔线宽 `pane.divider`，颜色为 `color.separator`。
- ⌘1 和 ⌘2 分别折叠或展开左侧和右侧 dock。
- 布局在退出时通过 `DockArea::dump` 写入 `state.json`，启动时通过 `DockArea::load` 恢复；如果版本不兼容或恢复失败，回退到默认布局。
- **偏差**：Navicat 的窗格位置是固定的，naviduck 允许把面板拖到其他停靠位置。这是立项时确认的有意偏差。“窗口 > 重置布局”恢复默认布局。

## 5. 对象窗格（M1 部分）

- 第一个选项卡固定为“对象”选项卡，不能关闭。M1 中它显示：
  - 没有任何连接时，显示居中的空状态：图标，加上文字“点击工具栏中的‘连接’开始”；
  - 选中一个连接时，显示该连接已打开的数据库列表（列表视图），未打开时显示“未连接”状态；
  - 选中一个组时，列出组内的连接。
- 选项卡栏高 `tabbar.height`，下方是 1pt 分隔线。⌘} 和 ⌘{ 切换选项卡，⌘W 关闭当前选项卡（“对象”选项卡除外）。
- 右键选项卡出现“弹出为新窗口”。M1 中“对象”选项卡是唯一的选项卡且不可弹出，这个功能随 M2 的编辑器选项卡一起实现。

## 6. 导航窗格（M1 部分）

### 6.1 树结构

```
组 A
└── 连接 1（MySQL）
    ├── 数据库 a
    └── 数据库 b
连接 2（PostgreSQL）
└── 数据库 c
```

- 顶层直接是组和连接，没有“我的连接”根节点。按 `navigation_pane.html`，Navicat 只在登录 Navicat Cloud 之后才显示“我的连接”分区；naviduck 在 M12 加入同步目录后，再以同样的方式分区显示。
- M1 的树到数据库为止；PostgreSQL 的模式和各类对象在 M2 加入。
- 行高 `navigator.row.height`，每级缩进 `navigator.row.indent`，图标 `navigator.row.icon`。
- 连接图标按数据库类型区分，未打开的连接图标为灰色。设置了连接颜色时，在行尾显示色块（行尾还是图标着色，待 AX 实测核对）。
- 选中状态：窗口激活时为 `color.selection` 背景加 `color.selection_text` 文字，失去焦点时为 `color.selection_inactive` 背景。
- 双击连接：未打开时打开连接，已打开时展开或折叠。双击数据库：打开该数据库（M1 中只是展开，没有子节点）。
- 实现：先用 `gpui-component` 的 `Tree`（基于 `uniform_list` 虚拟化）。M1 只需要单选，多选和拖放放到 M2 技术验证。连接组之间的拖放移动在 M1 中改用右键菜单“移动到组”实现（**临时偏差**，M2 补齐拖放）。

### 6.2 筛选栏

- 默认在窗格底部，“查看 > 导航窗格 > 在顶部显示筛选”可以移到顶部。高 `navigator.filter.height`，左右留 `navigator.filter.inset_x`。
- 搜索框高 `navigator.filter.search_height`，输入时实时筛选（不区分大小写，匹配名称），匹配项的上级自动展开。
- 三个快速筛选图标（连接类型、活动对象、标星）M1 显示为禁用，M2 实现。

### 6.3 右键菜单（`NativeMenu`）

| 节点 | 菜单项（M1） |
| --- | --- |
| 空白处或“我的连接” | 新建连接 ▸（数据库类型列表）、新建组、刷新 |
| 组 | 新建连接 ▸、新建组、重命名、删除组 |
| 已关闭的连接 | 打开连接、编辑连接…、新建连接 ▸、复制连接、删除连接…、颜色 ▸、移动到组 ▸、刷新 |
| 已打开的连接 | 关闭连接、编辑连接…、新建数据库…（M4，禁用）、新建查询（M3，禁用）、命令列界面（M3，禁用）、颜色 ▸、刷新 |
| 数据库 | 打开数据库、关闭数据库、刷新 |

菜单项名称以 `MainMenu.strings` 和 `Localizable.strings` 中的术语为准，写进 `locales/`。

**临时偏差**：Navicat 在树中原地编辑组名，M1 的“新建组”和“重命名”用一个输入组名的小对话框代替，M2 改为原地编辑。

### 6.4 键盘操作

上下方向键移动选中项；左右方向键折叠或展开；回车相当于双击；Delete 删除连接或组（需要确认）；⌘R 刷新。

## 7. 信息窗格（M1 部分）

- 顶部标题栏高 `info.header.height`，右上角是最大化按钮（`info.header.button`），点击后最大化宽度，再点还原（F-INFO-010）。
- M1 只有“常规”页：
  - 选中连接时显示：连接名称、类型、主机、端口、用户名、服务器版本（已打开时）、会话数；
  - 选中组时显示：组名称、连接数量；
  - 什么都没选中时显示：“没有选择对象”。

## 8. 状态栏（F-APP-004）

- 高 `statusbar.height`，文字使用 `font.size.small`、`color.label_secondary`，左边距 `statusbar.text_inset_x`。
- 显示当前活动面板提供的状态文本。M1 中，对象选项卡显示“N 个项目”或“N 个项目（已选择 1 个）”，导航窗格获得焦点时显示所选连接的类型和主机。
- “查看 > 显示状态栏”切换显示，状态持久化。

## 9. 菜单栏（F-APP-003）

M1 实现以下菜单。各菜单的完整结构参考 `reference/tree/MainMenu.txt` 和 AX 导出的菜单栏；后续里程碑的菜单项在实现时加入（**临时偏差**：M1 不显示尚未实现的菜单项）。

| 菜单 | 菜单项 |
| --- | --- |
| naviduck | 关于 naviduck、偏好设置…（⌘,）、检查更新…、服务、隐藏 naviduck（⌘H）、隐藏其他（⌥⌘H）、全部显示、退出 naviduck（⌘Q） |
| 文件 | 新建 ▸ 连接 ▸（数据库类型）、新建组；导入连接…（M6，暂不显示）；关闭选项卡（⌘W）；关闭窗口（⇧⌘W） |
| 编辑 | 撤销、重做、剪切、拷贝、粘贴、删除、全选（系统标准，用于输入框） |
| 查看 | 导航窗格 ▸（显示导航窗格 ⌘1、隐藏连接组、在顶部显示筛选）；信息窗格 ▸（显示信息窗格 ⌘2）；显示状态栏；显示工具栏（⌥⌘T）；进入全屏（⌃⌘F） |
| 窗口 | 最小化（⌘M）、缩放、重置布局、显示主窗口、全部置于顶层 |
| 帮助 | naviduck 帮助（打开项目主页）、反馈问题 |

所有菜单项都是 Action，菜单栏调用 `cx.set_menus` 之前必须先调用 `cx.bind_keys`，否则菜单里不会显示快捷键。

### 9.1 Linux 与 Windows 的菜单入口

- macOS 继续使用系统菜单栏；Linux 与 Windows 在主窗口标题栏下方、主工具栏上方显示 `AppMenuBar`，高 `menubar.height`（28pt，暂定的平台适配值）。隐藏主工具栏后菜单栏仍然可见；窗口变窄时由组件横向滚动，不挤压窗口控制按钮。
- 窗口内菜单与系统菜单共用第 9 节的菜单构建和同一组 Action，不另建设置入口或设置状态。`Naviduck > 偏好设置…` 在未连接数据库时也能打开现有单例窗口。
- 应用菜单中的「服务」「隐藏」「隐藏其他」「全部显示」只出现在 macOS；关于、偏好设置、检查更新和退出保留在所有平台。
- 菜单数据重建后同步到 `AppMenuBar`：切换语言、活动选项卡、收藏夹及查看选项时，标题、动态菜单和勾选状态一起刷新；不监听组件库中与菜单无关的全局交互状态，避免点击菜单时重建并关闭弹出层。
- 偏好设置快捷键为 macOS 的 `⌘,`、Linux/Windows 的 `Ctrl+,`，命令目录与实际绑定保持一致。此项仅适配偏好设置，不扩大为全部快捷键的跨平台迁移。
- **平台偏差**：macOS 基线没有窗口内菜单栏；Linux/Windows 为保证菜单命令可发现、可操作而增加此栏。尺寸采用命名 token，浅色/深色下使用现有窗口背景与分隔线颜色。

Linux 菜单与偏好设置的交互回归、浅深色截图和平台验证边界见 [验收记录](../pr/acceptance-cross-platform-settings.md)。Windows 与 macOS 的原生运行态仍待对应平台验证。

内置菜单命令同时在 `naviduck::menu_catalog` 登记到 `CommandRegistry`。这一层当前是影子目录：标题、分组、快捷键文本、搜索词和目标先统一，菜单与快捷键的实际执行仍由 `set_menus`、`bind_keys` 和窗口根上的 `on_action` 负责；业务回调仍属于各 feature crate。后续命令面板、Quick Open 和快捷键设置都从这份目录取数据，不再另建命令清单。动态收藏夹、最近对象、数据库类型子菜单和 checked 状态仍由菜单代码生成。

「检查更新」和「关于」在菜单回调里可能没有活动窗口（macOS 的 `mainWindow` 为空），这时用最前面的窗口。手动检查有新版本时打开对话框；已是最新、还没有发布版本、检查失败各显示一条通知。启动时的自动检查不提示后两种。

「关于 naviduck」显示版本和一句说明。nightly 构建显示 `nightly (YYYY-MM-DD HH:MM UTC)`，时间是编译时写入的 `NAVIDUCK_BUILD_TIMESTAMP`，和 GitHub nightly 发布说明里的构建时间是同一次时钟，不显示 Cargo.toml 里的 `0.0.1`。稳定构建显示编译进二进制的版本号。打 `v*` tag 时，CI 在编译前把 workspace 版本改成去掉 `v` 的 tag（不提交），关于页、更新比较和安装包元数据都跟这个 tag 走；仓库里的 Cargo.toml 可以停在 `0.0.1`。本地构建显示 Cargo.toml 的版本。

包含预发布时，nightly 用 `latest.json` 里该条的 `built_at` 和本构建的 `NAVIDUCK_BUILD_TIMESTAMP` 比较，严格晚于本构建才提供；不看 GitHub 的发布时间。`built_at` 就是这次发布写进二进制的那一个时间，缺失或无法解析则不把这条 nightly 当作新版本。打 tag 重建清单时，nightly 那一行的 `built_at` 从已发布的 nightly 清单抄来，不用这次 tag 的构建时间。

点「更新」后，对话框里的按钮换成进度条，旁边可以暂停和取消。下载流式写入临时目录 `naviduck-update/` 下的 `<文件名>.part`，并通过原子替换同目录 `<文件名>.part.json` 持久化匹配信息（`tag`、`built_at`、可选 `asset_id`/`updated_at`、原始 `url`、`size`、小写 `sha256`、`etag` 与 `last_modified`），**不持久化重定向后的临时 CDN 地址**。重新打开更新对话框或点击「继续更新」时，若 `.part` 与 `.part.json` 和当前候选包一致，进度条直接从 `.part` 实际字节位置显示并发送 `Range`（与强 ETag / Last-Modified 的 `If-Range`）从原始地址发起续传请求：`206` 校验 `Content-Range` 起点后追加写入；`200` 降级为截断重下；`416` 先校验 `.part` 的 SHA-256，通过则直接完成，否则丢弃重下；遇到 `401`/`403`/`410`/`429`/`5xx` 或断流时按退避次数重新从原始地址解析并续传。写入过程每 1 MiB 同步落盘；若文件已完整且 SHA-256 匹配（如安装被中断），下次直接复用并进入安装；发现磁盘空间不足或同一目标已有下载锁时拒绝重复写入。**暂停**、关闭对话框或应用退出/异常中断会保留 `.part` 与元数据；用户主动点击**取消**或最终 SHA-256 校验失败时会清理 `.part` 与元数据。有总大小时显示百分比和已下载 / 总大小：总量优先用响应的 `Content-Length`（`206` 时取 `Content-Range` 总量），否则用 `latest.json` 的 `size`；两者都没有时显示不定进度。安装已经开始后不再提供暂停和取消，进度条改为不定进度，文案按当前步骤切换：挂载磁盘映像、复制应用、验证签名、替换应用。就地替换失败而交给系统打开安装包时，以及 Windows 和 Linux，显示正在打开安装包。这一段不显示下载百分比。没有读到本机安装包时说明原因，按钮是「打开发布页」。下载失败、校验失败和交给系统安装仍用通知（安装失败保留已校验包以便重试）；macOS 就地替换成功后仍是重新启动对话框。

应用菜单（naviduck）始终在最左。其余菜单随对象窗格里激活的选项卡变化，由该选项卡在 `set_active` 时记下表面，外壳据此重建菜单栏：

| 激活的选项卡 | 从左到右 |
| --- | --- |
| 查询编辑器 | 文件、编辑、查看、查询、格式、收藏夹、工具、窗口、帮助 |
| 表查看器 | 文件、编辑、查看、表、收藏夹、工具、窗口、帮助 |
| 其他（对象、DDL、命令列界面、历史日志） | 文件、编辑、查看、收藏夹、工具、窗口、帮助 |

“查询”“格式”只在查询编辑器激活时出现，“表”只在表查看器激活时出现。查询菜单和表菜单的项见 31 第 8 节、21 第 6 节。

## 10. 偏好设置窗口（F-PREF-001、F-PREF-002、F-PREF-010）

- 从「Naviduck > 偏好设置…」或快捷键（macOS：⌘,；Linux/Windows：Ctrl+,）打开独立窗口（单例，640 × 480），左侧是分类列表，右侧是设置页。主题是标签加下拉（Naviduck、Default）。外观和语言各占一行（标签加横向选项，对应 Navicat 的弹出菜单）。主窗口等是小节标题，下面是左对齐的复选框，不再套用连接表单的标签列。记录页的“限制记录”和每页条数在同一行。
- M1 包含两个分类：
  - **常规**：主题（Naviduck、Default；Default 是 gpui-kit 自带的 shadcn 主题，与外观独立；缺省是 Default，已经写进 `settings.json` 的 `naviduck` 不会被改掉）、外观（跟随系统、浅色、深色）、语言（跟随系统、简体中文、English）、启动时自动打开“自动连接”的连接、显示系统对象（默认开，与查看菜单的「显示隐藏项目」是同一项，见 20-objects）。检查更新一节有两个复选框：自动检查更新（默认开，启动时最多每两天一次）；包含预发布版本（同时提供预发布版本和 `main` 上的 nightly，nightly 构建默认开，可手动关掉）；
  - **高级**：设置位置（只读显示配置目录，带“在 Finder 中显示”按钮）、主密码（设置、修改、清除）。
- 修改立即生效：切换主题时换上对应的浅色/深色主题对，再调用 `Theme::change`；Default 把 `font_size` 钉在 13、等宽字号钉在 12。切换外观时调用 `Theme::change`；切换语言时调用 `set_locale` 和 `cx.refresh_windows()`。设置保存在 `settings.json`（`theme` 为 `naviduck` 或 `default`）。

## 11. 配置文件

所有文件都在 `~/Library/Application Support/naviduck/` 下（`NAVIDUCK_HOME` 可覆盖）。不打开某个连接也要读的留在顶层；只有用到该连接时才读写的放进 `profiles/<连接 ID>/`。

顶层：

| 文件 | 内容 | 所属 |
| --- | --- | --- |
| `settings.json` | 偏好设置（主题、外观、语言、记录、编辑器、启动画面、对象列表隐藏列等）。不含某一个连接的列宽 | `naviduck-app-state` |
| `state.json` | 窗口位置尺寸、Dock 布局、各窗格显示状态 | `naviduck` |
| `connections.json` | 全部连接和连接组（密码字段加密），见 [11-connection.md](11-connection.md)。组不属于某一个连接 | `naviduck-app-state`（数据在 `naviduck-model`） |
| `favorites.json` | 收藏夹和最近打开。菜单直接读，不打开连接 | `naviduck-app-state` |
| `snippets.json` | 自定义代码段，按数据库类型，不按连接 | `naviduck-app-state` |
| `autosave/` | 未保存查询的自动恢复。启动时读，不打开连接 | `naviduck-query` |
| `backups/` | 升级迁移触发时的迁移前原文件备份（按次分目录保存） | `naviduck-model` |
| `plugins/` | 插件目录（M5） | `naviduck-plugin` |

`profiles/<连接 ID>/`（连接表单里的设置位置；删除连接时整个目录删掉）：

| 文件 | 内容 |
| --- | --- |
| `<数据库>[/<模式>]/<名称>.sql` | 已保存查询 |
| `.column-widths.json` | 拖过的列宽。键是 `数据库\u001f模式\u001f表`（没有模式时中间为空），值是列名到像素，只含拖过的列 |
| `.outline/<数据库>[/<模式>].json` | 代码补全信息（表、视图、字段、函数） |
| `.vgroups.json` | 这个连接的虚拟组。scope 不重复连接 ID |

以 `.` 开头的是本程序的元数据。数据库目录名会把开头的 `.` 编成 `%2E`，所以不会和这些文件或 `.outline` 目录撞名。

JSON 写入时先写到临时文件，再原子替换，避免崩溃时损坏配置。纳入版本化的配置文件都在顶层带 `"version": 1` 字段，具体规则见第 11.1 节。

### 11.1 配置版本与迁移（F-REL-004）

#### 版本标记与当前版本

- **每文件自带版本标记**：所有纳入版本化的 JSON 配置文件均在顶层对象自带整型字段 `"version"`（`u32`），**不另设全局版本文件**作为唯一真相来源。理由：`settings.json`、`state.json`、`connections.json`、`.column-widths.json`、`.vgroups.json` 已经自带 `"version": 1`；各文件以及每个连接的 `profiles/<连接 ID>/` 目录独立创建、复制与演进，单文件自描述可避免局部拷贝或单文件升级时与全局标记脱节。
- **当前格式版本**：统一规定为 **`v1`**（`"version": 1`）。本轮不改变各配置文件既有字段含义与数据结构语义，仅统一版本标记并建立可演进的迁移框架。
- **无版本旧文件与边界版本规则**：
  - 缺失 `"version"` 字段的旧 JSON 对象文件（例如早期的 `favorites.json`，或未写 `"version"` 的早期 `settings.json`/`state.json`/`connections.json`/`.column-widths.json`/`.vgroups.json`）一律按 **旧版 v1** 处理：迁移器在保留全部已有字段与未知键的前提下补写 `"version": 1`。
  - 早期 `snippets.json` 直接序列化为顶层 JSON 数组 `[...]`，同样按 **旧版 v1** 处理：迁移器将其包装为 `{"version": 1, "snippets": [...]}`；`Snippets::load` 继续兼容读取顶层数组与带 `"version"` 的对象两种形式。
  - `"version": 0` 或非正整数类型视为非法版本号：拒绝迁移、保留原文件不动并记录失败。
  - `"version"` 已等于当前支持版本（`1` 且结构符合当前格式，如 `snippets.json` 为对象而非数组）时：**原样跳过（零写入、不创建备份）**，保证重复运行严格幂等。
  - `"version"` 严格大于当前软件支持的最高版本（`version > 1`）时：视为高版本应用写入的配置文件，**拒绝降级与改写**，保留原文件不动并向用户报告不兼容错误，不静默丢弃数据。

#### 纳入范围与排除边界

| 路径 | 纳入本轮版本化 | 当前写格式与迁移处理 | 理由 |
| --- | --- | --- | --- |
| `settings.json` | 是 | 对象顶层带 `"version": 1`；缺 `"version"` 时补齐，保留已知设置及 `extra` 未知字段 | 核心应用偏好，需跨版本演进 |
| `state.json` | 是 | 对象顶层带 `"version": 1`；缺 `"version"` 时补齐，保留窗口/Dock/视图状态及未知字段 | 窗口与布局状态长期保留 |
| `connections.json` | 是 | 对象顶层带 `"version": 1`；缺 `"version"` 时仅在根对象补齐，其余原样保留 | 核心连接与加密配置，见下文兼容性约束 |
| `favorites.json` | 是 | 由 `{ favorites, recent }` 补齐为 `{ "version": 1, "favorites": ..., "recent": ... }`；缺 `"version"` 兼容读取 | 用户长期维护的收藏夹与最近列表 |
| `snippets.json` | 是 | 由顶层数组 `[...]` 规范化为 `{ "version": 1, "snippets": [...] }`；读取同时兼容数组与对象 | 用户自定义代码段长期保留 |
| `profiles/<连接 ID>/.vgroups.json` | 是 | 对象顶层带 `"version": 1`；缺 `"version"` 时补齐 | 随连接目录长期保存的对象虚拟分组 |
| `profiles/<连接 ID>/.column-widths.json` | 是 | 对象顶层带 `"version": 1`；缺 `"version"` 时补齐 | 随连接目录长期保存的表格列宽设置 |
| `autosave/<editor id>.json` | 否（暂不纳入） | 保持现有瞬态结构 | 属于未保存查询的易失恢复草稿，正常保存或关闭即删除；读取失败跳过即可，不承诺跨版本迁移 |
| `profiles/<连接 ID>/.outline/<数据库>[/<模式>].json` | 否（暂不纳入） | 保持现有结构 | 纯派生补全缓存，可随时清除并从数据库重新拉取；结构变动时直接淘汰缓存即可 |
| `profiles/<连接 ID>/<数据库>[/<模式>]/<名称>.sql` | 否（暂不纳入） | 纯文本 `.sql` | 用户 SQL 源码文件，不得改写内容或注入元数据 |
| `machine-key`（Linux/BSD） | 否（暂不纳入） | `0600` 权限原始密钥文件 | 本机加密密钥材料，迁移流程不得读取、重写或生成明文副本 |
| `plugins/` | 否（暂不纳入） | 由插件 manifest 自定 | M5 插件体系尚未实现，插件清单独立管理 |

与 `connections.json` 现有兼容路径的关系：
- `Connection` 保留 [11-connection.md](11-connection.md) 第 6 节的**双布局兼容反序列化**（同时接受激活配置在顶层的旧布局和 `profiles + active` 新布局，写回仍保持旧布局）及 `extra` 未知字段透传，不推翻现有读取逻辑。
- 当前 v1 迁移对已带 `"version": 1` 的 `connections.json` 原样放行；对缺 `"version"` 的旧文件仅在 JSON 根对象补齐 `"version": 1`，**不触碰、不重新序列化 `crypto` 字段与 `connections[*]` 及其 `profiles[*]` 每一项中的秘密信封 `{ nonce, ct }`（`general.password`、`ssh.password`、`ssh.passphrase`）**，也不在迁移阶段访问系统钥匙串或请求主密码。
- 因此迁移前后连接 ID、关联数据（`{连接 ID}/general.password` 等）、主密码 Argon2 盐值及所有配置文件（`profiles` 每一项）的密文保持完整，迁移后仍可按 [12-secrets.md](12-secrets.md) 正常解锁、复制和执行全 `profiles` 的 `reencrypt` / `rekey`。未来若设计 `v1 -> v2` 迁移且涉及连接结构或加密信封调整，必须遍历 `profiles` 每一项并禁止静默丢弃无法解密的字段。

#### 迁移框架设计

- **依赖边界**：纯迁移逻辑置于不依赖 GPUI 的 `naviduck-model`（`naviduck_model::migration`），直接操作配置根目录路径与 JSON DOM（`serde_json::Value`），接受 `scripts/check-deps.sh` 检查并可由 `naviduck-headless` 直接运行。应用外壳 `naviduck` 只在启动时调用迁移器并处理 `MigrationReport`（写日志、在主窗口就绪后提示失败）。
- **顺序迁移器（Sequential Migrator）**：
  - 每类受管文件声明自己的目标版本（当前统一为 `CURRENT_VERSION = 1`）与单步递增迁移器表（先将无版本/旧形态规范化为 `v1`，未来依次经过 `v1 -> v2 -> v3 ...`，严禁跨版本跳步）。
  - 扫描顺序：先检查顶层 5 个配置文件，再遍历 `profiles/` 下各连接子目录的 `.vgroups.json` 与 `.column-widths.json`。文件或目录不存在时跳过，首次使用时由对应模块以 `v1` 默认写入。
  - 在 JSON DOM 上执行单步变换，保留未涉及的字段与未知键，避免通过强类型结构体往返时意外丢弃新/旧扩展字段。
- **迁移前备份**：
  - 仅当存在至少一个需要升级或规范化的文件时，创建本次迁移备份目录 `<config_dir>/backups/migration-<YYYYMMDDTHHMMSSZ>-<序号>/`（已是 `v1` 的文件不触发写入，也不创建空的 `backups/` 目录）。
  - 写入新文件前，先将该文件原始字节按相同相对路径（如 `connections.json`、`profiles/c-1/.vgroups.json`）原子写入该备份目录；**若备份写入失败，立即中止该文件迁移并保留原文件不动**。
  - 该备份目录独立于 `JsonStore` 遇到损坏 JSON 时在同目录留下的 `*.json.bak`，迁移成功后保留供用户回退，不自动静默删除。
- **原子替换与失败隔离**：
  - 所有迁移步骤成功且备份落盘后，通过 `paths::write_atomic`（同目录临时文件 + `sync_all` + 原子替换）更新目标文件。
  - 若单个文件发生读取失败、JSON 解析错误、非法或过高版本号（`0` 或 `> 1`）、备份失败、步骤转换错误或写回失败：
    1. **保留磁盘原文件字节不变**，不截断、不覆盖为默认值、不静默丢数据；
    2. **记录到 `MigrationReport::failures`**（包含文件相对路径、检测到的版本、失败原因），并继续处理其余相互独立的文件；
    3. 外壳在日志初始化后以 `tracing::error!` 记录全部失败项，并在主窗口打开后弹出本地化错误提示，列出受影响文件、说明原文件未修改及备份目录位置。
  - 为避免后续模块加载时覆盖刚保留下来的高版本或不可迁移文件，各 store 在读写策略上不得因为配置迁移失败而把高版本原文件直接覆写成空默认值。

#### 测试策略

- **v1 原样通过**：构造均带 `"version": 1` 的全部 7 类文件，执行迁移后断言文件内容与字节完全一致、报告变更数为 0、未生成 `backups/` 目录、无失败项。
- **旧格式 fixture → 迁移后断言**：为缺 `"version"` 的 `settings.json`、`state.json`、`connections.json`（覆盖旧布局、新 `profiles + active` 布局、未知字段 `extra`、`machine` 与 `master` 模式）、`favorites.json`、`.vgroups.json`、`.column-widths.json` 及顶层数组形式 `snippets.json` 建立旧格式 fixture，运行迁移后断言：均包含 `"version": 1`（`snippets.json` 转为 `{"version": 1, "snippets": [...]}`），原有数据与未知字段完整保留，且备份目录内保存了与迁移前完全一致的原文件内容。
- **幂等性验证**：对迁移后的目录重复执行迁移，断言第二次变更数为 0、不再写入目标文件也不新增备份。
- **失败注入验证**：覆盖损坏 JSON、`"version": 0`、高版本 `"version": 99`、只读文件/目录禁止写入、备份目标不可写（如预先在备份路径放置冲突文件或只读目录）等用例，断言迁移器返回对应失败项且原文件字节在失败后原封不动，同时同目录其他正常文件可独立完成迁移。
- **含秘密字段文件的端到端兼容性**：构造含多配置文件（`profiles` 数组中多个 profile）密码密文的无版本旧 `connections.json`（分别覆盖本机密钥与主密码模式），经迁移后由 `ConnectionStore` 加载，验证可直接用原密钥/主密码解锁读取所有 profile 密码，且执行 `set_master_password` / `rekey` 重加密后全部 `profiles` 密文仍可正常解密。

## 12. 验收清单

- [ ] 首次启动显示 1240 × 800 的主窗口：左 240、中 734、右 264，状态栏 24。
- [ ] 浅色和深色外观下，标题栏、工具栏、窗格、分隔线、选中态的颜色与 token 表一致；切换系统外观时即时跟随。
- [ ] 主工具栏的按钮、顺序、图标尺寸与基线并排目测一致；未实现的按钮显示为禁用。
- [ ] ⌘1、⌘2、⌥⌘T、⌘W、⌘,、⌘Q 行为正确，菜单中显示对应快捷键。
- [x] Linux 的窗口内菜单可从「Naviduck > 偏好设置…」打开单例设置窗口，隐藏工具栏后入口仍可用；Ctrl+, 与菜单打开同一个窗口。
- [ ] Windows 的窗口内菜单与 Ctrl+, 在原生运行态下完成同样的设置入口验收。
- [ ] 窗口内菜单随语言、活动选项卡和勾选选项刷新，窄窗口下不遮挡窗口控制按钮；macOS 保留系统菜单栏。
- [ ] 拖动调整窗格宽度后退出，重启后宽度和窗口位置都恢复。
- [ ] 导航树显示连接组和连接，可以打开连接并列出数据库；筛选框能实时筛选。
- [ ] 右键菜单是原生 `NSMenu`，菜单项与本规格一致。
- [ ] 切换语言后所有窗口立即刷新为对应语言。
- [x] 更新下载支持断点续传：暂停或中断保留 `.part` 与 `.part.json`，取消与校验失败清理，302 重定向/`206`/`200`/`416`/`403` 与包变更判断正确；见 [验收记录](../pr/acceptance-resumable-update.md)。
- [x] 配置目录版本化与迁移（F-REL-004）：7 类版本化文件统一带 `"version": 1`，缺版本号旧文件与旧数组 `snippets.json` 迁移前先备份并保留字段、重复运行幂等、失败与高版本原文件不动并报告、含 `profiles` 秘密字段的 `connections.json` 迁移后可正常解锁与重加密；见 [验收记录](../pr/acceptance-config-migration.md)。
- [ ] `scripts/check-raw-px.sh` 通过。
