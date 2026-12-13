# M5 规格：插件体系（`03-plugin-api`）

覆盖功能：`F-PLUG-001` ~ `F-PLUG-008`、`F-IO-004`（JS 插件格式部分）。

naviduck 的插件是 [gpui-shell](https://gpui-kit.com/zh-CN/shell) 应用：一个目录，里面有 JavaScript 源码、`gpui-shell.json` 和 naviduck 自己的 `naviduck.json`。本文在 M0 初版框架的基础上，结合 M1 ~ M4、M6、M14、M15 的真实代码实现与 `gpui-shell` 最新公开文档进行复核，定义插件生命周期、安全边界、扩展点接入规范、垂直切片交付计划与待拍板问题。

---

## 1. 设计约束与 M0 差异复核

### 1.1 来自 `gpui-shell` 的核心约束

| 约束 | 实际 API / 机制（已按 `gpui-shell 0.8.1` 源码核对） | 对 naviduck 的约束 |
| --- | --- | --- |
| 脚本默认零系统权限，文件、网络、剪贴板、存储均由宿主显式授予，加载时冻结 | `Capabilities`（私有字段 + builder 配置，默认全空）；`Policy` 在构建 `ScriptView` 时冻结 `Capabilities` | 系统能力授权必须在创建插件运行实例前按用户批准逐项构造成 `Capabilities` 并冻结；修改任何授权后必须安全停用并重载插件才能生效 |
| `gpui-shell.json` 出现未知字段时整个 manifest 判无效 | `gpui_shell::plugin::PluginManifest::read` / `parse` 严格校验 8 个已知字段与 `shell-version` | naviduck 扩展声明独立存放在 `naviduck.json`，禁止写进 `gpui-shell.json`；发现阶段直接复用 `PluginManifest::read` 做权威校验 |
| HostModule 边界只能传纯数据（`HostValue`：null/布尔/数字/字符串/数组/对象） | `gpui_shell::host_modules`（`HostModule`、`HostValue`、`HostArguments`、`HostResult`） | 宿主不持有 JS 回调句柄，插件不能直接向宿主注册 Rust 闭包/回调函数 |
| host function 禁止直接回调进脚本引擎 | 事件队列 + 插件主动拉取（`HostModule::async_function` 返回 `Send` future） | 宿主要驱动插件响应命令、格式导入导出或驱动请求，统一由插件调用 `await next_event()` 拉取并经 `respond()` / `respond_chunk()` 回传 |
| `ShellRuntime` 是 `!Send + !Sync` 的主线程状态，且 `new_isolated` 支持多隔离 VM | `ShellRuntime::new(cx)` / `ShellRuntime::new_isolated()` | JS 执行必须在 GPUI 主线程调度；后台线程（`naviduck-db`、`naviduck-transfer`）必须经跨线程 channel 与主线程 `PluginHost` 通信，严禁阻塞主线程 |
| `ShellRoot` 是窗口级 overlay host，管理脚本 dialog/sheet/toast/focus | `ShellRoot`（`gpui_shell::root`）与 `ScriptView`（`gpui_shell::view`）、`gpui_shell::dock` | 宿主主窗口已挂载 `gpui_component::Root`，面板集成必须验证共存策略，禁止不经验证直接在 Dock 面板内嵌套第二个窗口级 `ShellRoot` |

### 1.2 M0 规格与当前代码 / 依赖不一致之处

对比 M0 初版与当前仓库（`gpui-kit = "0.8.0"`、M1 ~ M4、M6、M14、M15 已落地）逐项核对，发现以下 8 处必须修正的差异：

1. **`gpui-shell` 依赖版本与 `naviduck-plugin` crate 接入**：
   - 根 `Cargo.toml` 保持 `gpui-kit = "0.8"` 主线，并引入配套的 `gpui-shell = { version = "0.8.1", default-features = false, features = ["quickjs", "components", "gpui-fast"] }`（`gpui-kit` 同步解析至 `0.8.1`，共用 `gpui-pre =0.3.10` / `gpui-base 0.8.1` / `gpui-component 0.8.1`，不单独覆盖 `gpui-pre-*`，也不启用 `webview` 特性以控制依赖体积与跨平台打包）。
   - 新建 `crates/naviduck-plugin` 作为插件宿主 crate。

2. **`ShellRoot` 与宿主 `gpui_component::Root` 共存风险**：
   - 当前所有窗口均经 `gpui_kit::open_window` 打开，窗口顶层已挂载 `gpui_component::Root`（负责全局 `Dialog`、`AlertDialog`、`Notification`、`AppMenuBar` 与 `DockArea`）。
   - `gpui-shell` 的 `ShellRoot` 同样是窗口级 overlay host（等价于 `Root`）。若直接把 `ShellRoot` 塞进 `DockArea` 的单个 `Panel` 内部（M0 §1/§10 原设想），可能与外层 `Root` 在焦点链、`Escape`/`Tab` 键拦截、弹窗遮罩范围及 `pop_out` 弹出新窗口时产生冲突。
   - **修正方案**：面板 UI 默认仅包装 `ScriptView`（结合 `gpui_shell::dock`）进入 `PluginPanel`，通知和提示经 HostModule `naviduck.notify` 桥接到外层 `Root`；独立弹出窗口需要完整脚本覆盖层时才使用 `ShellRoot`。是否允许 Dock 面板内嵌 `ShellRoot` 作为独立切片 3 的前置技术验证，未验证通过前不允许脚本视图在 Dock 面板内直接调起原生 `ShellRoot` 弹窗。

3. **`HostModule` 纯数据边界与实例级 `Policy::with_host_module`**：
   - 核对 `gpui-shell 0.8.1` 源码确认：`Policy::with_host_module` 已存在，且可通过 `ShellRuntime::new_isolated` + `Policy` 为每个插件单独绑定独立的 `HostModule::new("naviduck")` 实例（各插件闭包直接绑定所属 `plugin_id` 与隔离事件队列）。
   - **纵深防御要求**：仍不在 Rust 侧仅靠“按权限隐藏 JS 导出名”作为唯一防线，**Rust 侧每一个 `naviduck` HostFunction 内部都必须再次校验调用所属插件 ID 的冻结授权快照**，未获授权的调用立即返回结构化 `PermissionDenied` 错误。

4. **`next_event()` 拉取模型、跨线程死锁风险与服务生命周期**：
   - **线程模型冲突**：M6 已落地的 `TransferFormat`（`naviduck-app-state/src/registry.rs`）和 `naviduck-db` 的 `Driver`/`Relational` 在 `tokio` 后台工作线程执行，而 `ShellRuntime` 是主线程 `!Send` 对象。如果直接让后台代码在主线程同步等 JS，会立即死锁；反之也不能在后台线程触碰 QuickJS。必须由 `naviduck-plugin` 建立 `tokio::sync::mpsc` + `oneshot` 跨线程桥接。
   - **主窗口绑定与无窗口暂停策略**：核对 `gpui-shell 0.8.1` 源码（`scheduler::resume` 与 `load_view_with_policy`）确认：`ScriptView` 实例化以及 `HostModule::async_function` / `cx.spawn` 恢复均依赖一个活的 `Window` 句柄（`host.window.update(...)`）。按 `10-shell.md §2` 与 `main_window.rs`，macOS 关闭最后一个主窗口后进程仍留在程序坞，且之后 `present_main_window` 会新建 `MainWindow`。因此采用**全局 `PluginHost` + 主窗口挂接/暂停恢复（方案 A）**：`PluginHost` 作为 `App` 全局实体持有发现清单与 `plugins.json` 状态（不绑定偏好设置窗口），将运行中插件的 `ScriptView` 挂接到活跃 `MainWindow`；当最后一个主窗口关闭时自动安全排空并暂停活跃插件运行时（保留 `plugins.json` 启用开关与授权），当主窗口重新打开时自动恢复已启用插件。
   - **超时机制**：M0 §5.1 一刀切“默认 30 秒超时”不适用于大数据集导入导出（10 万行以上可能耗时数分钟）。应区分“轻量请求固定超时”与“流式分块（`respond_chunk`）活动空闲超时 + 背压队列上限”。

5. **授权冻结与热重载的排空闭环缺失**：
   - M0 只写了“修改授权后要重新加载插件”，但目前连接、会话和导出任务都有严格生命周期管理（`Sessions::generation`、`OperationScope`、`CancelFlag`、`tabs::removed`）。
   - 修改授权、停用或开发模式热重载前，必须先按依赖逆序**安全排空**：中止进行中的插件命令/导入导出任务 → 关闭该插件驱动已打开的数据库连接（触发 `Sessions::close`）→ 将 Dock / 弹出窗口中的插件面板退化为占位面板 → 批量 `unregister_source` 清理注册表并刷新菜单 → 结束事件队列并销毁旧 VM → 最后再按新冻结授权重建运行实例。

6. **五大注册表与当前实现存在结构性缺口**：
   - **`CommandRegistry`**（`crates/naviduck-app-state/src/registry.rs`）：已完成阶段 1–2，但 `CommandInfo` 当前字段为 `keywords: &'static [&'static str]`、`action: fn() -> Box<dyn Action>`、`enabled: Option<fn(&App) -> bool>`——全是无捕获静态函数指针或 `'static` 引用，**无法容纳运行时解析的插件命令列表、不能在 `action` 中捕获 `plugin_id`/`command_id`**。M5 切片 1 扩展 `CommandInfo`（保留内置零分配静态构造的同时支持运行时插件数据与闭包/上下文谓词）以打通最小 JS 命令闭环。
   - **`FormatRegistry`**（`crates/naviduck-app-state/src/registry.rs`、`crates/naviduck-model/src/transfer.rs`）：M6 已落地，但实际签名与 `60-import-export.md §3.3` 原设想有两处差异：
     1. `TransferFormat` 的 `export_result_set`、`begin_export_file`（返回 `Box<dyn StreamExporter>`）、`inspect_import_path`、`stream_import_source` 全部是**同步阻塞方法**（在后台线程运行），而非 `BoxFuture`；
     2. `FormatMeta` 目前没有 `api_version` 字段；`naviduck-model/src/transfer.rs` 注释中的 ID 示例 `"plugin/foo"` 也应统一修正为 `"<plugin_id>/<format_id>"`。
   - **`DriverRegistry`**（`crates/naviduck-session/src/registry.rs`、`crates/naviduck-db/src/driver.rs`）：M1/M14 已落地并扩展了 `Family`（`Relational`/`Document`/`KeyValue`）和 12 个能力标志。但 `DriverInfo.icon` 当前为 `&'static str`，`naviduck_model::connection::driver_defaults` 为硬编码 `match`，无法直接承载来自插件目录的本地图标路径（如 `icons/ch.svg`）和动态默认连接参数。
   - **`CellFormatterRegistry` 与 `PanelRegistry`**：当前代码库中**尚不存在**，需在 M5 切片 3 新建。

7. **菜单、快捷键与右键菜单的当前机制**：
   - `CommandRegistry` 尚停留在**阶段 2**（阶段 3 Quick Open、阶段 4 快捷键投影、阶段 5 静态菜单投影均未开始）。
   - 当前主菜单由 `crates/naviduck/src/menus.rs::set_menus` 手写组装（macOS 走 `cx.set_menus`，Linux/Windows 走 `GlobalState::set_app_menus` + `MenusChanged` + `AppMenuBar`），快捷键由 `menus::bind_keys` 与 8 个 feature crate 各自调用 `cx.bind_keys` 注册，右键菜单由各视图直接组装 `NativeMenu`。插件接入必须兼容当前手写阶段，同时为阶段 4/5 平滑过渡。

8. **插件目录路径、配置迁移与日志审计**：
   - **目录路径**：M0 写死 macOS `~/Library/Application Support/naviduck/plugins/`；实际应统一复用 `naviduck_model::paths::config_dir().join("plugins")`（自动兼容 `NAVIDUCK_HOME` 测试隔离及 Linux/Windows）。
   - **`plugins.json` 版本化**：M15（`F-REL-004`）已确立所有受管配置文件顶层带 `"version": 1` 与 `paths::write_atomic` 原子落盘规则；M5 新增 `<config_dir>/plugins.json` 必须遵守同一规范。
   - **`query.execute` 日志与安全**：M3 与架构基础优化已建立 `naviduck_db::log::logged`、`naviduck_sql_log::LogEntry`、`Sessions::run_operation_rel` 与 `outcome_unknown` 不重放机制。当前 `LogEntry` 只有 `connection`/`session`/`kind` 等字段，无插件来源标注字段；插件 SQL 不得复用共享元数据会话 `run_rel`，必须走独立受控操作会话并在日志中标明 `plugin:<plugin_id>`。

---

## 2. 注册表与命令目录（`naviduck-app-state` / `naviduck-session`）

内置功能和插件功能都通过同一套注册表注册。每个条目都带有 `source` 字段，取值为 `Builtin` 或 `Plugin(PluginId)`；停用或重载插件时，按 `source` 批量移除它注册的条目。

```rust
pub enum Source {
    Builtin,
    Plugin(PluginId),
}

pub struct Registry<V> { /* 按条目键索引，保持注册顺序 */ }

impl<V> Registry<V> {
    pub fn register(&mut self, key: impl Into<CommandId>, source: Source, value: V) -> Result<(), RegistryError>;
    pub fn unregister_source(&mut self, source: &Source);
    pub fn get(&self, key: &str) -> Option<&V>;
    pub fn iter(&self) -> impl Iterator<Item = (&CommandId, &Source, &V)>;
}
```

| 注册表 | 所属 crate | 现状 | 键 | 值 |
| --- | --- | --- | --- | --- |
| `CommandRegistry` | `naviduck-app-state` | **已实现（阶段 1–2）**；M5 切片 2 扩展动态字段与闭包工厂 | `CommandId`（内置 `connection.new`；插件 `<plugin_id>/<cmd_id>`） | 标题（i18n 或插件多语言文本）、图标、默认快捷键、搜索词、目标、可用条件、菜单挂载点、Action 构造器 |
| `FormatRegistry` | `naviduck-app-state` | **已实现（M6）**；M5 切片 2 补 `api_version` 校验与异步桥接适配器 | `FormatId`（内置 `csv`/`sql`…；插件 `<plugin_id>/<fmt_id>`） | `FormatEntry(Arc<dyn TransferFormat>)` |
| `DriverRegistry` | `naviduck-session` | **已实现（M1/M14）**；M5 切片 4 扩展插件图标与默认值支持 | `DriverId`（内置 `mysql`…；插件 `<plugin_id>/<drv_id>`） | `Arc<dyn Driver>`（`DriverInfo` + `connect`） |
| `CellFormatterRegistry` | `naviduck-app-state` | **已实现（M5 切片 3）** | `FormatterId`（`<plugin_id>/<fmt_id>`） | 预编译声明式匹配与展示规则 |
| `PanelRegistry` | `naviduck-app-state` | **已实现（M5 切片 3）** | `PanelId`（`plugin:<plugin_id>/<panel_id>`） | 面板元数据（标题、默认停靠位置、尺寸、入口脚本、插件 ID） |

注：修改注册表后按受影响范围调用 `cx.refresh_windows()`，菜单栏通过 `menus::set_menus(cx)` 重建（macOS 刷新 `cx.set_menus`，Linux/Windows 更新 `GlobalState` 并触发 `MenusChanged`）。

### 2.1 命令目录的落地顺序

M1 建立了 `CommandRegistry`，但现有代码是先有菜单、快捷键和 `on_action`。为了不一次性改动 100 多个菜单表达式，按下面的阶段改造：

| 阶段 | 状态 | 内容 |
| --- | --- | --- |
| 0 边界 | 完成 | 借鉴 Herdr 的单一命令表（菜单、快捷键、命令面板和文档共享）与可搜索入口；保留 typed GPUI Action，不引入字符串 dispatcher、QuickJS 受信 mod、可变 JSON 布局或独立 core daemon |
| 1 影子目录 | 完成 | 静态内置菜单命令写入 `CommandRegistry`，补齐标题、分组、默认快捷键、搜索词、目标和执行条件。菜单仍由 `set_menus` 生成，快捷键仍由 `bind_keys` 绑定，执行仍走现有 typed GPUI `Action` |
| 2 命令面板 | 完成 | 新面板只读取 `CommandRegistry`，按标题、ID、关键词和目标过滤；选中后 dispatch 现有 Action。菜单和快捷键不动（交互细节见第 2.2 节） |
| 3 Quick Open | 未开始 | 对象 URI 与命令共享一个输入框时，用 `CommandTarget` 决定是否需要先选择连接、数据库或对象；补上命令参数 schema 和校验，由 Quick Open 解析后构造带参数的 typed Action，不进入普通命令列表 |
| 4 快捷键目录 | 未开始 | 用一个可检查的快捷键投影替换手写 `bind_keys`，保留上下文谓词和同一 Action 的多个绑定；菜单只显示实际生效的绑定 |
| 5 菜单投影 | 未开始 | 静态菜单项从目录投影；动态收藏夹、最近对象、checked 项和数据库类型子菜单继续手写，直到它们有明确的数据提供者 |

阶段 1 的元数据模型（当前已实现）：

```rust
pub struct CommandInfo {
    pub group: CommandGroup,
    pub title: CommandTitle,       // i18n 键加注册 crate 的 translator，语言切换后重新解析
    pub icon: Option<SharedString>,
    pub shortcut: Option<SharedString>,
    pub keywords: &'static [&'static str],
    pub target: CommandTarget,     // None / Workspace / Connection / Database / Object / Panel / Tab
    pub show_in_palette: bool,
    pub action: fn() -> Box<dyn Action>,
    pub enabled: Option<fn(&App) -> bool>,
}
```

`CommandInfo.action` 只构造已有的 Action，不执行命令；这样工具栏、菜单栏、命令面板和以后的 Quick Open 不会各自复制一遍业务回调。

动态收藏夹、最近对象、数据库类型子菜单、带参数的上下文菜单项，以及 GPUI 自带的撤销、剪切、拷贝、粘贴和选择全部不在这份静态目录里。命令面板要等对应阶段具备目标解析或改为由输入框自身处理系统编辑命令后，再把它们显示出来。

### 2.2 阶段 2：命令面板交互规格

面板 UI 由应用外壳 `crates/naviduck` 组合，只读访问 `CommandRegistry`，不修改菜单栏、既有快捷键或业务 `on_action` 执行路径，也不引入 feature crate 之间的依赖。

- **打开快捷键与生命周期**：
  - 使用 `secondary-shift-p`（macOS 为 `⇧⌘P`，Linux/Windows 为 `Ctrl+Shift+P`）全局绑定到外壳动作 `OpenCommandPalette`，与现有 `bind_keys` 不冲突。`OpenCommandPalette` 自身不加入静态菜单目录，也不在命令面板中列出。
  - 打开后以无遮罩滑入延迟的模态对话框呈现并自动聚焦搜索框；面板已打开时再次按下快捷键关闭面板。若当前已有其他模态对话框打开，不叠加弹出命令面板。
  - 搜索框非空时按 `Escape` 先清空搜索内容并保持面板打开；搜索框为空时按 `Escape` 或点击遮罩关闭面板，并将焦点恢复到打开前记录的焦点元素。
- **目标过滤**：
  - 本阶段暂不提供阶段 3 的连接/数据库/对象选择器，列表展示全部 `show_in_palette == true` 的已注册命令（不含明确排除项）；各命令是否可执行仍只由 `CommandInfo::is_enabled(cx)` 决定。
  - 支持两种目标过滤方式：
    1. 面板底栏提供目标筛选按钮（`全部` / `All` 及当前目录中实际出现的 `CommandTarget`：`全局` / `Global`、`工作区` / `Workspace`、`连接` / `Connection`、`数据库` / `Database`、`对象` / `Object`、`面板` / `Panel`、`选项卡` / `Tab`），点击切换后保持搜索框焦点。
    2. 搜索框内输入空白分隔的多个词（全部词均须命中，大小写不敏感），每个普通词同时匹配命令的本地化标题、`CommandId`、`keywords` 与目标名称（英文标准名与当前语言标签）；此外支持显式前缀 `target:<目标>` 或 `@<目标>` 仅过滤对应 `CommandTarget`。
- **排序规则**：
  - **无搜索词**（可带目标筛选）：按 `CommandGroup` 分组展示（目录既定分组顺序，无命中项的分组不显示）；同组内 `enabled == true` 排在 `enabled == false` 之前，同状态内保持注册顺序。
  - **有搜索词**：扁平按相关度排序，不再按分组拆散，确保最佳命中固定在最上方：
    1. `enabled == true` 优先于 `enabled == false`；
    2. 全词/连续查询优先于分散词命中，且命中字段优先级为：标题精确匹配 > ID 精确匹配 > 标题前缀匹配 > 标题包含子串 > ID 前缀匹配 > ID 或关键词包含子串 > 目标名称包含子串；
    3. 同等级按注册顺序稳定排序。
  - 打开后与每次查询变化后默认高亮第一条可用命令（`enabled == true`）；`Up`/`Down` 移动高亮并自动跳过 `enabled == false` 的条目（到头/到尾回绕）。
- **`enabled = false` 的呈现与行为**：
  - 不可用命令保留在列表中（排在可用命令之后），使用 `palette(cx).disabled_text` 绘制图标、标题、ID/目标次要信息与快捷键提示，不加主题强调色。
  - 不可选、不可悬停高亮、键盘上下移动自动跳过；单击或按回车不关闭面板、不派发 `Action`。当所有匹配项都不可用时，没有高亮项，回车无响应。
- **空态**：
  - 无搜索词但当前目标筛选下没有可显示命令：显示双语提示（`No commands available` / `没有可用的命令`）；若目标筛选非 `All`，提供重置为 `All` 的操作按钮。
  - 有搜索词但无匹配结果：显示双语提示（`No commands match “%{query}”` / `没有与“%{query}”匹配的命令`）与操作提示（`Press Esc to clear search` / `按 Esc 清空搜索`）；若同时启用了非 `All` 目标筛选，同样提供重置入口。
  - 空态下按回车不关闭面板、不派发 `Action`。
- **选中执行与语言切换**：
  - 确认选中命令时先再次校验 `info.is_enabled(cx)`，通过 `(info.action)()` 构造已有 typed `Action`，随后关闭面板、恢复打开前的焦点（若已失效则回退主窗口），并在恢复后的焦点路径上 `dispatch_action`，保证窗口级与面板级命令均走原有 `on_action` 路径。
  - 命令标题、分组名、目标标签与面板提示文案不在打开期之外跨语言切换缓存，每次打开或语言设置变更时通过 `CommandInfo::label()`（`CommandTitle::resolve`）与当前 locale 重新解析。

### 2.3 插件命令、菜单与快捷键接入（M5 切片 1 基础闭环 + 切片 2 菜单扩展）

M5 在不阻塞阶段 3–5 的前提下，分两步把插件命令接入 `CommandRegistry`、命令面板、菜单栏与右键菜单（切片 1 交付第 1–3 项与命令面板，切片 2 交付第 4 项菜单投影）：

1. **扩展 `CommandInfo` 以容纳运行时插件命令**：
   - 将 `keywords` 从 `&'static [&'static str]` 调整为兼顾内置静态零分配与插件动态列表的表示（如 `Cow<'static, [SharedString]>` 或 `Vec<SharedString>`），`title` 支持多语言映射解析（`CommandTitle::LocalizedMap` 或回调），`action` 与 `enabled` 支持上下文闭合（如 `Arc<dyn Fn() -> Box<dyn Action> + Send + Sync>`、`Option<Arc<dyn Fn(&App) -> bool + Send + Sync>>`），同时保持内置 `CommandInfo::new` 与 `command_catalog` 测试现有调用兼容。
   - 新增通用宿主 action：`naviduck_app_state::actions::RunPluginCommand { pub plugin_id: SharedString, pub command_id: SharedString }`（带 `no_json`），由 `crates/naviduck` 的根窗口路由转发给 `naviduck-plugin` 向对应插件队列投递 `{ kind: "command", command_id, context }` 事件。
   - **禁止插件接管系统敏感命令**：命令 ID 必须以 `<plugin_id>/<local_id>` 注册，`CommandRegistry::register` 拒绝与任何内置 ID 或其他插件重名。

2. **上下文谓词（`when`）与可用性**：
   - `naviduck.json` 中每条命令可声明 `menu` 挂载点与可选 `when` 枚举（`"always"` | `"connection.open"` | `"grid.active"` | `"grid.selection"` | `"editor.active"` | `"navigator.selection"`），由 Rust 侧 `enabled` 谓词按当前工作区/焦点表面直接求值，**不在菜单构建或命令面板过滤时调用 JS**。
   - 插件若未处于 `Active` 状态（停用、失败或重载中），已按 `unregister_source` 移除条目；在移除前的瞬间并发触发命令时，`RunPluginCommand` 安全忽略并提示插件不可用。

3. **快捷键冲突检测与拒绝（兼容阶段 4 过渡期）**：
   - 由于阶段 4（统一快捷键投影）尚未实施，M5 在 `crates/naviduck` 初始化完内置绑定后，维护一张**内置保留快捷键索引表**（涵盖 `menus::bind_keys`、各 feature crate `bind_keys` 以及 `secondary-shift-p` 等全局系统快捷键）。
   - 插件启用时，对声明了 `shortcut` 的命令执行三步校验：
     1. **格式解析**：通过 `gpui_kit::Keystroke::parse(&shortcut)` 校验；无法解析则拒绝绑定快捷键。
     2. **上下文归一化与冲突检查**：同一上下文（如全局 `None` 或对应面板 context）下，若已被内置绑定或先前启用的插件占用，**判定冲突并拒绝注册该快捷键**，绝不覆盖内置热键（如 `cmd-w`、`cmd-r`、`cmd-s`、`secondary-shift-p`）或已加载插件的快捷键。
     3. **降级与可见提示**：快捷键被拒绝时，命令本身**仍正常注册**到命令面板和目标菜单（仅不显示快捷键也不调用 `cx.bind_keys`），同时在插件状态与偏好设置插件页展示非阻塞警告（`Shortcut "<key>" conflicts with "<existing>" and was disabled`）。
   - 插件停用或重载时，由于 GPUI `cx.bind_keys` 追加式绑定在未重构到阶段 4 前无法细粒度解绑，M5 切片 2 为插件快捷键绑定记录关联插件状态句柄并在 `on_action` 入口检查该插件仍为 `Active`（停用后热键命中无操作）；待阶段 4 统一快捷键表落地后，直接从表投影并支持彻底重建绑定。

4. **动态菜单与静态菜单投影的关系**：
   - **主菜单栏（阶段 5 落地前）**：`crates/naviduck/src/menus.rs::set_menus` 保持内置静态菜单生成逻辑；在主菜单「工具（Tools）」菜单末尾新增动态锚点（分隔线 + 「插件（Plugins）」子菜单，或直挂声明了 `menu: "tools"` / `"file"` / `"edit"` / `"view"` 顶层锚点的插件全局命令），从 `CommandRegistry` 中过滤 `Source::Plugin(_)` 且挂载点为主菜单的条目动态投影；插件启停时触发 `menus::set_menus(cx)` 同步更新 macOS 系统菜单及 Linux/Windows `AppMenuBar`。
   - **右键菜单（动态 `NativeMenu`）**：表结果网格（`grid.context`）、查询编辑器（`query.context`）、导航器节点（`navigator.connection` / `navigator.database` / `navigator.table`）本就是每次右键弹出时动态构建 `NativeMenu`。`naviduck-app-state` 提供只读辅助查询 `plugin_menu_items(menu_slot, cx)`，各右键菜单构造处按 `when` 条件附加可用插件项（不传敏感数据，点击后通过 `window.dispatch_action(Box::new(RunPluginCommand { ... }), cx)` 派发）。
   - **阶段 5 落地后演进**：一旦阶段 5 实现静态菜单从 `CommandRegistry` 全量投影，主菜单中的内置项与 `Source::Plugin(_)` 项共享同一投影规则（收藏夹、最近对象、checked 状态与数据库类型子菜单继续保留动态生成）。

---

## 3. 插件目录与 Manifest 契约

插件统一放置在跨平台配置目录下的 `plugins/` 子目录（复用 `naviduck_model::paths::config_dir().join("plugins")`，受 `NAVIDUCK_HOME` 环境变量覆盖；macOS 默认为 `~/Library/Application Support/naviduck/plugins/`）：

```
<config_dir>/plugins/
  com.example.clickhouse/
    gpui-shell.json       # gpui-shell 的 manifest：id、name、version、shell-version、entry、dependencies、capabilities
    naviduck.json         # naviduck 专属扩展声明（见 3.2）
    main.js               # 后台服务入口：init 中拉取 next_event()
    panels/explorer.js    # 可选面板入口，default 导出脚本 View
    icons/ch.svg          # 可选本地图标资产（仅限插件目录内相对路径）
```

路径安全规则：发现与加载阶段对 manifest 中的所有相对路径（`entry`、`panels[*].entry`、`drivers[*].icon`）执行规范化校验（`canonicalize` 或组件检查），**拒绝 `..`、绝对路径及指向插件目录外部的符号链接**。

### 3.1 `gpui-shell.json`

格式完全由 `gpui-shell` 定义，通常包含 `id`（反向域名，如 `com.example.clickhouse`）、`name`、`version`、`shell-version`、`entry`、`dependencies`、`capabilities`。因为 `gpui-shell` 对未知字段严格拒收，naviduck 不得向其中写入任何自定义键。

### 3.2 `naviduck.json`

```json
{
  "api": 1,
  "permissions": ["connections.read", "query.execute"],
  "commands": [
    {
      "id": "copy-as-markdown",
      "title": "Copy as Markdown",
      "titles": { "en": "Copy as Markdown", "zh-CN": "复制为 Markdown" },
      "group": "Tools",
      "menu": "grid.context",
      "when": "grid.selection",
      "target": "Tab",
      "keywords": ["markdown", "copy", "table"],
      "shortcut": null
    }
  ],
  "formats": [
    {
      "id": "parquet",
      "name": "Parquet",
      "titles": { "en": "Parquet", "zh-CN": "Parquet" },
      "extensions": ["parquet"],
      "import": false,
      "export": true,
      "result_set_export": true,
      "requires_dialect": false,
      "supports_encoding": false,
      "multi_object_same_file": false,
      "supports_append": false,
      "options_schema": []
    }
  ],
  "cell_formatters": [
    {
      "id": "unix-ts",
      "match": { "types": ["int", "bigint"], "column": "(?i)_at$" },
      "display": { "kind": "unix_timestamp", "unit": "s", "format": "%Y-%m-%d %H:%M:%S" }
    }
  ],
  "drivers": [
    {
      "id": "clickhouse",
      "name": "ClickHouse",
      "family": "relational",
      "icon": "icons/ch.svg",
      "default_port": 8123,
      "supports_network": true,
      "supports_ssl": true,
      "supports_ssh": false,
      "per_database_sessions": false,
      "fields": ["host", "port", "user", "password", "database"]
    }
  ],
  "panels": [
    {
      "id": "explorer",
      "title": "Explorer",
      "titles": { "en": "Explorer", "zh-CN": "浏览器" },
      "entry": "panels/explorer.js",
      "placement": "right",
      "size": 280,
      "closable": true
    }
  ]
}
```

- **`api`**：插件 API 主版本（当前支持 `SUPPORTED_PLUGIN_API = 1`）。宿主仅接受 `api == 1`；高于或低于支持版本时，插件在校验阶段即被标记为不兼容并禁止加载（见第 10 节）。
- **`permissions`**：naviduck 领域权限列表（见第 4 节）。系统能力（文件、网络、剪贴板、存储）保留在 `gpui-shell.json` 的 `capabilities`。
- **命名空间前缀**：所有扩展点局部 `id` 只要求在插件内唯一；注册进宿主全局注册表时一律加上插件 ID 前缀：`<plugin_id>/<local_id>`（面板为 `plugin:<plugin_id>/<panel_id>`）。
- **双语/本地化字段**：同时兼容 `title` / `title_zh` 与通用 `titles: { "en": "...", "zh-CN": "..." }` 映射；语言切换时重新解析显示文本。

---

## 4. 安全边界与授权模型

### 4.1 权限持久化与双层分别授权

所有插件的启用开关与授权状态存储在 `<config_dir>/plugins.json`（自带顶层 `"version": 1`，经 `naviduck_model::paths::write_atomic` 原子替换；损坏时保留原文件 `.bak` 并默认所有插件禁用，不静默放权）：

```json
{
  "version": 1,
  "plugins": {
    "com.example.clickhouse": {
      "enabled": true,
      "manifest_hash": "sha256:...",
      "granted_capabilities": {
        "storage": true,
        "clipboard_read": false,
        "clipboard_write": false,
        "read_roots": ["${pluginDir}"],
        "write_roots": ["${dataDir}"],
        "network_hosts": [],
        "http_requests": ["GET https://api.example.com/*"],
        "execute": [],
        "exit": false,
        "env_variables": []
      },
      "granted_permissions": ["connections.read", "query.execute"],
      "last_error": null
    }
  }
}
```

首次启用插件时弹出**能力授权对话框**，严格区分并分别列出两类授权，**用户可逐项取消勾选**（`storage` / `read_roots` / `write_roots` / `http` / `clipboard` / naviduck 领域权限）：

1. **系统能力（来自 `gpui-shell.json` 的 `capabilities`）**：文件读写目录（将 `${pluginDir}`、`${dataDir}` 展开为实际绝对路径展示，禁止隐蔽通配）、HTTP/网络主机规则、剪贴板、隔离本地存储。该部分映射并冻结为 `gpui-shell` 的 `Capabilities`。
2. **naviduck 领域能力（来自 `naviduck.json` 的 `permissions`）**：

| 权限 | 风险等级 | 允许做什么 | 强制禁止与限制 |
| --- | --- | --- | --- |
| `connections.read` | 中 | 读取连接元数据列表 | **绝不包含密码**、`ssh.password`、`ssh.passphrase`、私钥文件正文或含凭据连接参数 |
| `query.execute` | 高 | 在用户**已打开**的连接上执行 SQL | 禁止私自打开连接或绕过密码解锁；禁止污染共享元数据会话；必须写日志并标明插件 ID；`outcome_unknown` 绝不重放 |
| `grid.read` | 中 | 读取当前结果网格可见选区/当前页行数据 | 遵守隐藏列投影（不泄露隐藏列）；受最大行数/字节数上限约束 |
| `editor.write` | 低 | 向当前活动查询编辑器插入文本 | 仅通过 `InsertText` 插入（可撤销），禁止静默替用户触发运行 |

**授权冻结与变更规则**：
- 插件实例启动时锁定 `granted_capabilities` 与 `granted_permissions` 快照，运行期间绝不热升级权限；
- 插件版本更新或文件热重载时，若 manifest 新增了此前未批准的 `capabilities` 或 `permissions`，**必须先暂停自动启用并弹出增量授权确认**，不可沿用旧批准自动放行新增能力；
- 用户在「偏好设置 > 插件」修改授权后，宿主先执行安全停用排空，再以新授权快照重载插件。

### 4.2 `connections.read` 脱敏边界

`list_connections()` 返回给 JS 的 `ConnectionInfo` 仅包含以下只读脱敏字段（来自 `naviduck-model::connection::Connection` 的非秘密字段）：

```ts
export interface ConnectionInfo {
  id: string;
  name: string;
  driver: string;
  family: "relational" | "document" | "key_value";
  group: string | null;
  color: string | null;
  host: string | null;       // 文件型数据库为 null（不暴露系统无关敏感路径，仅保留展示用文件名/标识或按需配置）
  port: number | null;
  user: string | null;
  database: string | null;
  is_open: boolean;
  starred: boolean;
  remark: string;
}
```

- 严格过滤所有 `Secret` 密文、解密密码、`ssh` 认证凭据以及 `advanced.params` 中可能含 `password=` / `pwd=` 的参数；
- 不提供任何按 `connection_id` 读取 `Secrets` 或导出明文连接 URI 的宿主函数。

### 4.3 `query.execute` 安全契约（日志、取消、断连与 `outcome_unknown`）

1. **前置门禁**：
   - 检查调用插件的冻结授权包含 `query.execute`；否则返回 `{ ok: false, code: "permission_denied" }`。
   - 检查 `Sessions::state(&connection_id).is_open()`；未打开、正在打开或处于 `Reopening` 的连接一律拒绝，**插件不能触发现有密码解锁弹窗或自动连接**。
2. **独立操作会话与防污染**：
   - `execute` 必须通过 `Sessions::run_operation_rel`（或同等带 `OperationScope` 代际管控的独立短期会话）执行，**严禁复用连接树/目录正在使用的共享元数据会话 `Sessions::run_rel`**，防止插件 SQL 开启未提交事务、创建临时对象或修改会话变量污染导航树与元数据 `RecoveryState`。
   - 仅支持面向 `Family::Relational` 的 SQL 执行（非关系型连接返回 `unsupported_family`）。
3. **强制 SQL 审计日志**：
   - 在 `naviduck-sql-log` 的 `LogEntry`（及 `naviduck_db::log::Tag`）增加可选来源字段（例如 `source: Option<String>`），插件发起的所有执行经 `naviduck_db::log::logged` 记录到内存历史ring 与 `QueryExec.log`，标明 `plugin:<plugin_id>`（与人工查询区分），可被历史日志查看器过滤与审计。
4. **超时、取消与连接代际**：
   - 绑定三重取消条件：① 请求超时（优先取插件调用参数与系统上限的较小值，默认 30 秒，硬上限可配）；② 用户在插件管理停用/重载插件或显式取消；③ 监听 `Sessions::generation(&connection_id)` 与 `SessionsEvent::Closed`/`Reopening`。
   - 任一条件触发时，立即通过 `session.cancel_handle()` 发送数据库取消指令并终止等待。
5. **断连与 `outcome_unknown` 绝不重放**：
   - 底层严格调用 `Relational::execute`（单次提交）。一旦发生物理断连：
     - 若 `err.is_session_lost() && err.is_outcome_unknown()`，**绝不自动重连重放**，向插件返回结构化错误：
       `{ ok: false, code: "outcome_unknown", session_lost: true, outcome_unknown: true, message: "..." }`；
     - 同样在 `QueryExec.log` 中保留失败记录。

### 4.4 `grid.read`、`editor.write` 与 JS 驱动凭据隔离

- **`grid.read`**：`grid_selection()` 只返回当前活动网格已加载并经过隐藏列投影的选中区域（无选区返回 `null`）；受单次最大行数/字节数上限（如 10,000 行 / 16 MiB）限制，超限时返回显式截断标记或拒绝，避免拖垮主线程序列化与 QuickJS 堆。
- **`editor.write`**：`insert_text(text)` 构造 `naviduck_app_state::actions::InsertText { text, snippet: false }` 派发给当前活动查询编辑器，走编辑器原生撤回栈；若当前没有活动查询编辑器则返回 `false` / 错误，不新建标签也不自动执行。
- **JS 驱动凭据隔离**：
  - 数据库密码、SSH 密码及私钥通行短语（`ConnectParams` 中的 `password`、`ssh.password`、`ssh.passphrase`）**仅在 `driver.connect` 事件的请求载荷中下发，且仅发送给声明并拥有该 `driver` ID 的那一个插件**；
  - 其他插件（即使拥有 `connections.read`）以及非 `driver.connect` 操作（`execute`、`list_*` 等）**永远拿不到任何凭据**；
  - 宿主侧 `tracing` 与 `QueryExec.log` 禁止记录 `driver.connect` 载荷中的凭据字段；
  - 若用户在授权框关闭了该插件对应的网络能力（`gpui-shell` `capabilities`），JS 驱动运行 `connect` 时网络请求由沙箱直接拦截失败。

---

## 5. `HostModule naviduck` 与事件拉取模型

### 5.1 Rust-JS 边界与并发架构

```mermaid
sequenceDiagram
  participant Worker as "后台任务 (naviduck-db / naviduck-transfer)"
  participant Bridge as "naviduck-plugin 跨线程桥 (mpsc + oneshot)"
  participant Host as "PluginHost (GPUI 主线程)"
  participant JS as "QuickJS 插件循环 (next_event)"

  Worker->>Bridge: 发送请求 (如 export / driver.request) + CancelFlag
  Bridge->>Host: 唤醒主线程事件投递
  Host->>JS: resolve pending next_event() (仅传 HostValue 纯数据)
  JS->>Host: respond_chunk(req_id, chunk) / respond(req_id, reply)
  Host->>Bridge: 回填 channel (若未超时/未取消)
  Bridge-->>Worker: 返回数据块或结果 (背压/流式消费)
```

- **Rust 侧双重校验**：`HostModule::new("naviduck")` 暴露的每个函数都遵循 `HostValue` 纯数据序列化；在进入具体业务前，Rust 侧依据调用方插件 ID 检查冻结的 `granted_permissions`，未授权直接拒绝并返回结构化错误。
- **主线程非阻塞**：后台 `naviduck-db`（`tokio`）与 `naviduck-transfer`（同步流式管道）绝不在 GPUI 主线程等待 JS；主线程 `PluginHost` 负责把请求排队推送给对应插件的 `next_event()` 挂起 Promise，并把 `respond` / `respond_chunk` 写回对应请求的有界 channel。
- **分类型超时与流式续期**：
  - `driver.request`（`execute`）超时遵循连接配置 `read_timeout`（无配置时默认 30 秒）；轻量控制操作（`ping`、`disconnect`、`list_*`）固定 30 秒；
  - `export` / `import` 流式任务按**单次空闲超时（默认 30 秒）**计算——每次插件通过 `respond_chunk` 回传有效分块或确认消费下一批导出数据时自动重置计时器，单通道设最大缓冲批数实现背压；
  - 超时、用户中止或插件停用时，宿主先给调用方返回超时/取消错误，并向插件队列推入 `{ kind: "cancel", request_id }`，同时清理等待中的 `respond` 句柄。

### 5.2 TypeScript 声明契约

```ts
// 始终可用
export function api_version(): number;
export function locale(): string; // "zh-CN" | "en"
export function next_event(): Promise<NaviduckEvent>;
export function respond(request_id: string, result: Reply): void;
export function respond_chunk(request_id: string, chunk: ResultChunk): void;
export function notify(level: "info" | "success" | "warning" | "error", message: string): void;

// connections.read（Rust 侧强制鉴权，不含密码）
export function list_connections(): ConnectionInfo[];

// query.execute（Rust 侧强制鉴权，独立会话 + 审计日志 + 不重放）
export function execute(
  connection_id: string,
  database: string | null,
  sql: string,
  options?: { timeout_ms?: number }
): Promise<ExecuteReply>;

// grid.read（Rust 侧强制鉴权，受选区投影与大小上限限制）
export function grid_selection(): GridSelection | null;

// editor.write（Rust 侧强制鉴权）
export function insert_text(text: string): boolean;
```

事件类型：

| `event.kind` | 载荷关键字段 | 需要回复 | 超时/背压 |
| --- | --- | --- | --- |
| `command` | `command_id`, `context`（当前选区/连接元数据，无凭据） | 否 | 异常不影响后续事件拉取 |
| `driver.request` | `request_id`, `op`, `params`（仅 `connect` 含该驱动凭据） | 是（`execute` 先 `respond_chunk` 后 `respond`） | `read_timeout` 或 30s |
| `export.begin` / `export.chunk` / `export.finish` | `request_id`, `format_id`, `target_kind`, `columns`, `rows`, `options` | 是（回传字节/base64 块或完成确认） | 单批 30s 空闲续期 + 有界队列 |
| `import.inspect` / `import.stream` | `request_id`, `format_id`, `path`, `source_id`, `chunk_size`, `options` | 是（`respond_chunk` 回传行批，`respond` 收尾） | 单批 30s 空闲续期 + 有界队列 |
| `cancel` | `request_id` | 否 | 通知插件清理局部状态 |

### 5.3 服务入口生命周期

```js
import { View } from "gpui-kit";
import { next_event, respond } from "naviduck";

export default class Service extends View {
  init(_props, cx) {
    cx.spawn(async () => {
      for (;;) {
        const event = await next_event();
        if (!event || event.kind === "shutdown") break;
        // ...
      }
    });
  }

  render() {
    return null;
  }
}
```

按 `gpui-shell 0.8.1` 源码核对结果：入口脚本必须 `export default` 一个继承 `View` 的类，宿主 `mount_application` 时构造 `ScriptView` 并自动调用 `init(props, cx)`（传入异步 `cx`）；所有 `HostModule::async_function` 与 `cx.spawn` 续体通过创建时捕获的 `AnyWindowHandle` 回到主线程。`PluginHost` 作为 `App` 全局状态托管插件生命周期，在主窗口打开时挂接并在最后一个主窗口关闭时暂停/释放运行时，在重开主窗口时自动恢复。

---

## 6. 格式插件接入 M6 `FormatRegistry` 与版本不匹配禁用

M6 已在 `naviduck-model/src/transfer.rs` 与 `naviduck-app-state/src/registry.rs` 落地 `FormatMeta`、`FormatCapabilities`、`FormatOptions::CustomJson(String)`、`StreamExporter`、`TransferFormat` 与 `FormatRegistry`，并在 `naviduck-transfer` 中全部消费该注册表。M5 对齐与接入规则如下：

1. **对齐 `FormatMeta` 与 ID 规范**：
   - 在 `naviduck-model/src/transfer.rs` 的 `FormatMeta` 补齐 `pub api_version: u32`（内置格式为 `1`，现有构造处用默认值或显式 `1`），并将注释中 `"plugin/foo"` 示例更正为 `"<plugin_id>/<format_id>"`。
   - `naviduck.json` 中每个格式条目映射为 `FormatMeta` 与 `FormatCapabilities`（含 `import`、`export`、`result_set_export`、`requires_dialect`、`multi_object_same_file`、`supports_append`、`supports_encoding`、`supports_fixed_width`、`supports_tagged_records`、`supports_sheet_selection`）。
2. **`PluginTransferFormat` 同步到事件队列桥接**：
   - `naviduck-plugin` 实现 `TransferFormat` 与 `StreamExporter`，运行在 `naviduck-transfer` 后台线程池的同步调用经跨线程有界 channel 驱动主线程 JS 事件循环：
     - **结果集导出（`export_result_set`）**：分批把 `ExportDataset` 转为纯数据块发送给插件，插件通过 `respond_chunk` 返回输出字节（UTF-8 文本或 Base64 编码二进制块），由 Rust 侧写入 `ByteSink`（保证 `naviduck-transfer` 的 `AtomicFileWriter` 原子临时文件替换与覆盖确认语义不变，插件不直接操作目标路径覆盖）。
     - **向导流式导出（`begin_export_file`）**：返回 `PluginStreamExporter`（实现 `StreamExporter`），在 `begin_object` / `write_rows` / `end_object` / `finish` 中分别对应发送 `export.begin` / `export.chunk` / `export.finish`，每步检查 `CancelFlag`。
     - **向导探测与导入（`inspect_import_path`、`stream_import_source`）**：Rust 侧先校验文件可读且用户已对插件授予文件读权限或通过宿主代理流式喂入分片（首选由 Rust 读取或授权只读临时路径，避免为了导入让所有格式插件都要申请全盘 `fs.read`），再经 `import.inspect` / `import.stream` 拉取 `ImportInspection` 与行分块回调 `on_chunk`。
   - 附加选项支持：插件在 `naviduck.json` 可声明简单键值型 `options_schema`（checkbox/select/text/number），序列化为 `FormatOptions::CustomJson(String)` 传给插件；未声明 schema 时直接按默认 `"{}"` 运行。
3. **API 版本不匹配时的禁用规则**：
   - 在插件**发现/校验阶段**检查 `naviduck.json` 的 `api`（及格式可选 `api_version`）：若不等于当前宿主支持的 `SUPPORTED_PLUGIN_API`（当前为 `1`），**整个插件判定为 `Incompatible` 禁止加载，或者对应不兼容格式条目被强制屏蔽，绝不向 `FormatRegistry` 注册**。
   - 因此，版本不匹配的格式**不会出现在** M6 的「导出结果」「导出向导」「导入向导」格式选择器中。
   - **已保存向导配置文件保护**：若用户此前保存的 `.transfer/export/<name>.json` 或 `.transfer/import/<name>.json` 引用了该插件格式 ID，向导加载配置时通过 `FormatRegistry::get(&profile.format_id)` 发现返回 `None`，必须**显式提示“格式 `<id>` 当前不可用（对应插件未启用或 API 版本不兼容）”**并禁用「开始」按钮，绝不静默切换回 CSV 或覆盖原配置文件。
   - 若向导打开期间该插件被停用或重载，`FormatRegistry` 移除条目后 UI 刷新并阻止启动执行。

---

## 7. 单元格格式化器（`CellFormatterRegistry`）

网格渲染帧（`GridDelegate::render_td`）运行在严格热路径（目标 120 FPS / ≤8.3ms），渲染期间**严禁调用 JS**。单元格格式化器采用纯声明式规则，在插件启用时解析并预编译进 `naviduck-app-state` 的 `CellFormatterRegistry`：

- **匹配规则（`match`）**：
  - `types`：SQL 类型名或 `TypeKind` 列表（大小写不敏感匹配）；
  - `column`：列名正则（启用时预编译 `regex::Regex`，禁止回溯爆炸或非法语法；非法正则在校验阶段报错并跳过该条规则）；
  - `value`：单元格文本正则（同样加载时预编译）；
  - 已声明条件之间为“且（AND）”关系。
- **展示规则（`display.kind`）**：
  - `unix_timestamp`（`unit`: `"s"` / `"ms"`，`format`  strftime 格式，使用 `jiff` 格式化）；
  - `json_pretty`（单行/缩略预览）；
  - `enum_map`（值到展示文本映射）；
  - `number`（小数位、千分位分隔）；
  - `template`（`{value}` 安全纯文本替换）；
  - `color`（按值着色，**只能引用 `naviduck-ui` 主题语义 token 名**，禁止任意裸色值；未知 token 名在校验阶段拒绝）。
- **与 `Raw Data` 原始数据模式的交互**：当表查看器或结果网格开启「原始数据模式（`Raw Data`）」时，强制旁路所有 `CellFormatterRegistry` 规则，保持 SQL 原始字面量展示与编辑语义；格式化仅作用于显示层，双击单元格进入编辑与复制 SQL 语句仍基于真实底层值。

---

## 8. 插件面板（Dock Panels）与 `ShellRoot` 共存

- **注册与生命周期**：
  - M5 切片 3 在 `naviduck-app-state` 建立 `PanelRegistry`，由 `naviduck-plugin` 注册已启用插件的面板描述符（标识 `plugin:<plugin_id>/<panel_id>`），并在外壳或 `naviduck-plugin` 向 `gpui_kit::component::dock::register_panel` 注册构造函数。
  - `PluginPanel` 包装 `ScriptView`，实现 `gpui_kit::component::dock::Panel`，并在 `on_added_to`、`set_active`、`on_removed` 中严格调用 `naviduck_ui::tabs` 的同名生命周期函数，`title()` 返回 `tabs::title(...)`（`tab_name` 保持 `None`），确保 ⌘W、右键菜单（关闭/关闭其他/弹出新窗口）正常工作。
  - 若 `tabs::removed` 返回 `true`（面板正在移到独立弹出窗口），**不得终止该面板对应的脚本状态或插件服务**。
- **`ShellRoot` 与宿主 `Root` 共存**：
  - 面板内容区默认由 `ScriptView` 直接作为 `PluginPanel` 子视图渲染，不嵌套第二层 `ShellRoot`；Toast/提示通过 `naviduck.notify` 路由到外层 `gpui_component::Root`；
  - 切片 3 开工前必须运行共存验证：确认 `ScriptView` 在 `DockArea` 拖拽停靠、弹出独立窗口（`popout`）、暗/亮外观切换、`cx.refresh_windows()` 刷新及主窗口关闭时的焦点与内存释放行为正确。仅当 `ShellRoot` 验证可作为局部容器且不劫持外层 `Root` 快捷键/弹窗栈时，才开放脚本在面板内使用 `ShellRoot` 覆盖层。
- **占位面板**：Dock 布局持久化中若存在 `plugin:<plugin_id>/<panel_id>`，而下次启动时该插件被禁用、未安装或加载失败，注册的占位面板工厂渲染清晰的双语占位说明（显示插件与面板 ID 及“插件未启用/未加载，可关闭此选项卡或前往偏好设置 > 插件启用”），避免 `DockArea::load` 因未知面板报错丢弃整个工作区布局。

---

## 9. JS 驱动协议

JS 驱动使插件能够接入 `DriverRegistry`（`naviduck-session`），在「新建连接」选择框与常规连接流程中作为一类数据库驱动使用：

1. **前提扩展（切片 4）**：
   - 将 `naviduck_db::DriverInfo::icon` 由 `&'static str` 升级为 `Cow<'static, str>`（或 `SharedString`），并扩展 `NaviduckAssets` / Picker / 导航树图标解析器支持来自插件目录内的已校验相对路径图标（如 `plugin-asset://<plugin_id>/icons/ch.svg` 或内存缓存字节）；
   - 使连接表单与新建连接默认端口/用户名读取 `DriverInfo` 中的插件声明，而不再仅依赖 `naviduck_model::connection::driver_defaults` 的硬编码 `match`。
2. **`JsDriver` 与 `JsSession`**：
   - `JsDriver` 实现 `naviduck_db::Driver`，将 `naviduck.json` 的 `drivers[*]` 映射为 `DriverInfo`（一期仅支持 `Family::Relational`，能力标志由 manifest 显式声明：`supports_network`、`supports_ssl`、`supports_ssh`、`per_database_sessions` 等）；
   - `JsSession` 实现 `naviduck_db::Session` 与 `naviduck_db::Relational`（使用 `naviduck_db::Execution`/`Cancellation` 语义与 `naviduck_db::log::logged` 记录），把连接、目录查询与 SQL 执行转换成主线程 `driver.request` 事件。
   - **驱动能力矩阵**：一期 JS 驱动接入连接测试、导航树目录浏览、表查看器只读/基础编辑、查询编辑器执行与历史日志；不接入 M4 表设计器结构迁移生成器，表设计器按方言/能力开关禁用。

| `op` | 请求载荷 | 插件回复 | 备注 |
| --- | --- | --- | --- |
| `connect` | `connection`（`ConnectParams`，**仅此请求含该驱动凭据**） | `{ session_id }` | `Sessions` 仅发给声明该驱动的插件 |
| `disconnect` | `session_id` | `{}` | 插件停用/关闭连接时调用 |
| `ping` | `session_id` | `{}` | 保活与测试连接 |
| `server_version` | `session_id` | `{ version }` | |
| `list_databases` | `session_id` | `{ databases: string[] }` | |
| `list_schemas` | `session_id, database` | `{ schemas: string[] }` | |
| `list_objects` | `session_id, database, schema, kind` | `{ objects: ObjectInfo[] }` | |
| `execute` | `session_id, sql` | 先 `respond_chunk` 回传分块，最后 `respond` 收尾 | 超时按连接 `read_timeout`；断连后不重放报 `outcome_unknown` |
| `cancel` | `session_id` | `{}` | 触发驱动侧取消（若插件支持） |

结果数据格式：

```ts
type ResultChunk = {
  columns?: { name: string; type: string; nullable?: boolean }[]; // 仅首个 chunk 携带
  rows: (null | boolean | number | string)[][];                    // 二进制以 base64 字符串传输
};
type Reply =
  | { ok: true; data?: unknown }
  | { ok: false; error: string; code?: string; disconnected?: boolean; outcome_unknown?: boolean };
```

超出 JS 安全整数范围（`Number.MAX_SAFE_INTEGER`）的大整数或高精度小数必须以字符串传输，宿主按列类型解析为网格单元格或 `ExportValue`。

---

## 10. 插件生命周期、失败隔离与版本不兼容处理

### 10.1 状态机

```mermaid
stateDiagram-v2
  [*] --> Discovered: 扫描 plugins/* 读取双 manifest (零 JS 执行)
  Discovered --> Invalid: JSON 解析失败 / gpui-shell 未知字段 / 路径逃逸 / id 冲突
  Discovered --> Incompatible: api != 1 或 shell-version 不兼容
  Discovered --> Disabled: 校验通过，plugins.json 标记未启用
  Discovered --> Authorizing: 首次启用或新增未批权限
  Discovered --> Starting: 已有全部批准权限且 enabled=true
  Authorizing --> Disabled: 用户拒绝或取消
  Authorizing --> Starting: 用户确认并写入 plugins.json (v1 原子写)
  Disabled --> Authorizing: 用户在偏好设置点击启用（缺权限或权限变更）
  Disabled --> Starting: 用户点击启用（权限哈希未变且已全部批准）
  Starting --> Active: 冻结 Capabilities/Permissions + 注册扩展点 + 服务循环就绪
  Starting --> Failed: 入口加载失败 / 初始化异常 / 超过启动超时
  Active --> Stopping: 用户停用 / 修改授权重载 / 开发热重载 / 应用退出
  Active --> Failed: 服务循环崩溃 / 未捕获致命异常 / 协议严重违例
  Stopping --> Disabled: 排空清理完成
  Stopping --> Starting: 重载流程（重新读取并校验 manifest）
  Failed --> Stopping: 执行强制清理（确保无残留注册表与会话）
```

### 10.2 各阶段契约

1. **发现（零执行）**：启动或用户点击「刷新列表」时遍历 `<config_dir>/plugins/*/`，只读解析 `gpui-shell.json` 与 `naviduck.json`，计算 manifest 摘要，**绝不启动 JS VM 或执行入口脚本**。
2. **校验与版本不兼容处理**：
   - 检查 `gpui-shell.json` 合法性（`id` 反向域名、`entry` 相对路径无逃逸、`shell-version` 与宿主嵌入版本匹配）及 `naviduck.json` schema（`api == 1`、正则可编译、颜色 token 存在、快捷键语法合法、驱动/格式字段合法）。
   - 版本不兼容（`api != 1` 或 `shell-version` 超出/低于宿主）或 schema 错误时：状态置为 `Incompatible` / `Invalid`，**不加载 JS、不向任何注册表写入条目**，并在「偏好设置 > 插件」明确显示版本要求与失败原因。
3. **启用**：读取 `plugins.json`，比对 `manifest_hash` 与已批权限；缺失或新增权限时进入 `Authorizing` 弹窗。全部批准后冻结 `Capabilities` 与 `granted_permissions` 创建隔离运行实例，按事务化方式注册命令、格式、格式化器、驱动、面板（若中间任一步注册冲突或入口加载失败，回滚已注册项并进入 `Failed`）。
4. **停用（安全排空）**：
   1. 标记插件状态为 `Stopping`（阻断新事件投递，插件快捷键不再触发）；
   2. 触发关联进行中请求取消（`CancelFlag` 置位 + 发 `cancel` 事件 + 唤醒阻塞在 channel 上的后台 `TransferFormat`/`JsDriver` 返回取消错误）；
   3. 关闭由该插件 JS 驱动打开的所有数据库连接（遍历 `ConnectionStore` 匹配 `<plugin_id>/` 驱动触发 `Sessions::close`）；
   4. 在五大注册表执行 `unregister_source(&Source::Plugin(id))`；刷新 Dock 面板（替换为占位面板或按用户关闭处理）与菜单栏；
   5. 结束该插件事件队列（未决 `next_event()` 以取消错误结束）并销毁其 `ShellRuntime` / `ScriptView` 实例。
5. **重载**：先完整走完停用排空，再重新从磁盘读取 manifest 与源码、执行校验与权限 diff（若有新增权限重新询问），通过后重新启用。debug 构建可对 `Active` 插件目录开启 `runtime.watch`（防抖 200ms 后触发完整重载）。
6. **失败隔离**：任意插件在加载、事件循环或请求响应中抛出未捕获异常、返回非法数据结构或超时卡死，只将该插件切到 `Failed`，立即执行清理排空并通知用户（Toast + 插件页错误详情），**宿主窗口与其余插件不受影响**。

---

## 11. 垂直切片交付计划与验收标准

M5 拆分为 **4 个可独立合入 `main`、独立验证的垂直切片**：

### 切片 1：最小加载、管理、授权与 JS 命令闭环（`F-PLUG-001`、`F-PLUG-002`、`F-PLUG-008`、`F-PLUG-003` 命令面板部分）—— 已完成

验收记录见 [../pr/acceptance-m5-slice-1.md](../pr/acceptance-m5-slice-1.md)。

- **交付内容**：
  - 依赖接入：在 `Cargo.toml` 引入 `gpui-shell = { version = "0.8.1", default-features = false, features = ["quickjs", "components", "gpui-fast"] }`（匹配 `gpui-kit 0.8.x`）；新建 `crates/naviduck-plugin` 并接入 `scripts/check-deps.sh`、`scripts/check-i18n.sh`；
  - 目录发现与双 manifest 严格校验：扫描 `<config_dir>/plugins/*/`，复用 `PluginManifest::read` 校验 `gpui-shell.json`（未知字段、`id`、`entry`、`shell-version`）并额外解析细粒度 `capabilities`；校验 `naviduck.json`（`api == 1`、路径防逃逸与符号链接越界检查）；校验失败仅隔离单个插件，不阻塞应用启动；
  - 持久化与迁移：`plugins.json` 顶层带 `"version": 1`，从第一版纳入 `naviduck_model::migration` 与原子写（`write_atomic`），保存启用状态、逐项授权结果、`manifest_hash` 与最近一次加载错误，不保存秘密；
  - 授权对话框与插件管理 UI：首次启用（或授权变更/升级）弹窗分别展示 `gpui-shell` 系统能力与 `naviduck` 领域权限并允许逐项取消勾选（附本地未签名插件风险提示）；「偏好设置 > 插件」页展示名称、版本、启用状态、授权摘要、快捷键/加载错误，支持启用、停用、重载、查看/撤销授权；
  - 最小 JS 命令闭环与生命周期隔离：扩展 `CommandRegistry`（`CommandInfo`）与 `RunPluginCommand`，实现内置保留快捷键索引与插件快捷键冲突拒绝；实现基础 `HostModule "naviduck"`（`api_version`、`locale`、`next_event`、`respond`、`notify`）；提供测试用示例插件将命令注册至 `CommandRegistry`（`source = Source::Plugin(id)`、`id = <plugin_id>/<cmd_id>`），在命令面板可执行并经 `RunPluginCommand` 投递事件；停用/重载安全排空并立即移除命令、释放 `ScriptView`/运行时，应用退出取消任务，重复打开偏好设置不重复加载。
- **验收标准**：
  - [x] 未启用、损坏或不兼容插件绝不执行任何 JS 代码；
  - [x] 首次启用弹出双层授权框，拒绝或取消不启用；撤销或修改任意权限保存后自动重载并按新冻结授权生效；
  - [x] 示例插件命令出现在命令面板并可执行，快捷键冲突不覆盖内置命令，停用后命令立即消失、重新启用恢复；
  - [x] 损坏 manifest、未捕获 JS 异常、版本不兼容插件被严格隔离，偏好设置页清晰展示英文/中文原因。
- **测试策略**：
  - 单元测试：目录发现、manifest 严格校验（未知字段、路径 `..` 逃逸、符号链接越界、`api != 1`、`shell-version` 不兼容）、`plugins.json` v1 读写与版本迁移、授权持久化与权限 diff、停用清理、快捷键冲突拒绝；
  - Headless UI 测试：首次启用授权、逐项取消授权、启用/停用/重载、示例命令出现在命令面板并可执行、停用后消失、损坏插件不阻塞启动、偏好设置重开不重复加载；
  - 浅/深色截图目测（偏好设置插件页、授权弹窗、命令面板中的插件命令）+ `cargo test --workspace` + 全套静态检查。

### 切片 2：菜单、导入导出格式与领域业务 API（`F-PLUG-003` 菜单部分、`F-PLUG-004`、`F-IO-004`）—— 已完成

验收记录见 [../pr/acceptance-m5-slice-2.md](../pr/acceptance-m5-slice-2.md)。

- **交付内容**：
  - 将插件命令接入主菜单插件锚点与右键菜单（`grid.context`、`query.context`、`navigator.*`），完善 `when` 上下文谓词求值；
  - 实现 `naviduck` 授权业务函数：`connections.read`（严格脱敏）、`query.execute`（独立操作会话、`LogEntry` 标明 `plugin:<plugin_id>`、取消/代际校验、`outcome_unknown` 不重放）、`grid.read`、`editor.write`；
  - 在 `naviduck-model` 为 `FormatMeta` 增加 `api_version` 字段并修正注释；在 `naviduck-plugin` 实现 `PluginTransferFormat` 与 `StreamExporter` 跨线程桥接接入 M6 `FormatRegistry`（结果集导出 + 导出向导 + 导入向导），实现版本不匹配禁用与失效配置提示。
- **验收标准**：
  - [x] 插件命令出现在指定右键菜单和主菜单锚点，语言切换后标题实时更新；
  - [x] `connections.read` 实测返回结果绝对不含密码字段；未授权插件调 `execute`/`grid_selection`/`insert_text` 被 Rust 侧拒绝；
  - [x] `query.execute` 写入 `QueryExec.log` 并标明插件 ID；模拟网络断连 `outcome_unknown` 时返回结构化错误且驱动只调用一次（不重放）；
  - [x] 插件格式可在 M6「导出结果」与向导中流式导出/导入并支持中途取消；版本不兼容或停用后从 `FormatRegistry` 移除，旧向导配置文件打开时报错禁用开始而非静默降级。
- **测试策略**：
  - 集成测试（真实 QuickJS 运行时 + 测试 SQLite 连接）：验证 `connections.read` 脱敏断言、`query.execute` 审计日志与 `outcome_unknown` 不重放、权限越界拒绝；
  - M6 桥接测试：插件格式注册/停用 `unregister_source`、分块导出/导入往返、中途 `CancelFlag` 取消、超时与版本不匹配配置报错；
  - Headless UI 测试：网格右键弹出插件命令、导出向导失效插件格式提示。

### 切片 3：Dock 面板与声明式单元格格式化器（`F-PLUG-005`、`F-PLUG-007`）—— 已完成（[验收记录](../pr/acceptance-m5-slice-3.md)）

- **交付内容**：
  - [x] 前置技术验证：`ShellRoot` 与宿主 `gpui_component::Root` 共存及 `ScriptView` 在 `DockArea` 停靠/popout 行为（`coexistence_verify`）；
  - [x] 在 `naviduck-app-state` 建立 `PanelRegistry` 与 `CellFormatterRegistry`；
  - [x] 实现 `PluginPanel`（包装 `ScriptView`、实现 `Panel` 与 `naviduck_ui::tabs` 生命周期、支持布局持久化与未加载占位面板、响应主题/语言/工作区变更通知刷新）；
  - [x] 在 `naviduck-grid`（`GridDelegate::render_td`）接入声明式 `cell_formatters`（预编译正则/类型匹配、`unix_timestamp` / `json_pretty` / `enum_map` / `number` / `template` / `color` token、遵循 `Raw Data` 原始模式旁路规则）。
- **验收标准**：
  - [x] 插件面板可正常停靠左/右/下/中区，支持弹出为独立窗口与重启后恢复；插件停用或缺失时显示占位面板不破坏 Dock 布局；
  - [x] 单元格格式化器只消费 Rust 预编译规则、零 JS 调用，在 `Raw Data` 开启时自动旁路，非法正则或非法颜色 token 在加载期被安全跳过；
  - [x] 10 万行网格滚动性能与既有 `naviduck-grid` spike 基准无明显退化。
- **测试策略**：
  - [x] Headless UI 测试：`PluginPanel` 停靠/切换/popout/关闭、插件停用后占位恢复、焦点与弹窗不穿透/不卡死（`naviduck-plugin` `slice3_panels` 与 `naviduck` `plugins_slice3`）；
  - [x] 单元测试：`cell_formatters` 规则匹配矩阵、无效正则/token 拒收、`Raw Data` 旁路断言（`naviduck-app-state`、`naviduck-grid` `grid`）；
  - [x] `naviduck-grid` 性能 spike 回归与浅/深色面板/网格截图目测（`m5-cell-formatters-*`、`m5-plugin-panel-*`、`m5-plugin-panel-placeholder-*`）。

### 切片 4：JS 数据库驱动（`F-PLUG-006`）—— 已完成（[验收记录](../pr/acceptance-m5-slice-4.md)）

- **交付内容**：
  - [x] 扩展 `naviduck_db::DriverInfo`（非 `'static` 图标路径与默认连接属性支持）及连接表单/Picker/导航树对插件本地图标资产的加载与权限校验；
  - [x] 实现 `JsDriver` 与 `JsSession`（实现 `Driver`、`Session`、`Relational`、连接与操作日志脱敏、取消手柄与 `outcome_unknown` 语义），注册进 `naviduck-session::DriverRegistry`；
  - [x] 实现凭据隔离（密码/SSH 短语仅在 `driver.connect` 下发给所属驱动插件）及插件停用/重载时自动关闭所有对应连接会话。
- **验收标准**：
  - [x] JS 驱动出现在「新建连接」选择窗口与表单，支持测试连接、打开连接、导航树浏览库/表/列、表查看器查询及查询编辑器执行与取消；
  - [x] 凭据隔离严格成立：非驱动插件及跨驱动查询均无法读取目标连接密码；日志中不落明文密码；
  - [x] 插件停用或重载时所有使用该 JS 驱动的活动会话立即安全关闭，相关编辑器按现有断连流程清理。
- **测试策略**：
  - [x] 端到端集成测试（Mock HTTP SQL 服务端 + 真实 QuickJS JS 驱动插件）：覆盖连接成功/错误密码、目录八方法、结果分块、大整数字符串保真、取消、断连 `outcome_unknown` 不重放、停用插件自动关闭连接；
  - [x] 凭据隔离专项测试（尝试从其他插件读取连接密码失败）；
  - [x] Headless UI 测试（Picker 显示插件驱动与本地图标、新建连接表单字段渲染）。

---

## 12. 已拍板决策（M5 切片 1 起执行）

以下 4 项在切片 1 开工前已确认并定案：

1. **`gpui-shell` 依赖版本与升级范围**：
   - 采用 **`gpui-shell = "0.8.1"`**（`default-features = false`，启用 `quickjs`、`components`、`gpui-fast`，不引入 `webview`），并将工作区 `gpui-kit` 对齐到同代 `0.8.1`（避免将整个工作区跨大版本升级至 `0.12` 带来无关 UI 回归风险）。
   - `gpui-shell 0.8.1` 已提供 `PluginManifest`、`Capabilities`、`Policy::with_host_module`、`ShellRuntime::new_isolated`、`HostModule::async_function` 与 `ScriptView`/`dock`。
2. **macOS 关闭全部主窗口时的后台 `Service` 策略**：
   - 经 `gpui-shell 0.8.1` 源码核对，`ScriptView` 构造与异步任务恢复（`scheduler::resume`）必须依托活的 `Window` 句柄。
   - 采用 **方案 A（随主窗口挂接、关闭暂停、重开恢复）**：`PluginHost` 作为 `App` 全局服务持有插件发现、启用与授权状态；当最后一个主窗口关闭时安全排空并暂停活跃插件运行时（保留 `plugins.json` 配置），不创建不可见后台窗口；当主窗口打开/重开时自动恢复已启用插件，应用退出时统一取消全部插件任务。
3. **JS 驱动一期范围边界（切片 4）**：
   - 一期 JS 驱动明确限定为 **`Family::Relational`**（SQL 驱动，且不接入 M4 表设计器 DDL 迁移生成器），暂不开放 `Document` 与 `KeyValue` 的 JS 驱动协议。
4. **本地插件信任提示门禁**：
   - 不额外增加隐藏的“开发者模式”总开关；所有新发现的本地插件默认处于禁用状态（发现期零 JS 执行），以**每插件首次启用双层授权弹窗（`F-PLUG-002`）**作为唯一且强制的安全门禁，并在「偏好设置 > 插件」页顶部与授权弹窗中展示清晰的本地未签名插件风险提示横幅；manifest 哈希或申请权限扩展时强制重新询问授权。
