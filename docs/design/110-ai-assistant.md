# M11 规格：AI 助手

> **编号说明**：遵循 `<里程碑号>0-<名称>.md` 惯例（`60`、`70`、`80`、`90`），M11 模块规格编号为 `110`。

覆盖功能：`F-AI-001`（AI 助手配置）、`F-AI-002`（与 AI 聊天）、`F-AI-003` / `F-QRY-018`（询问 AI 与 AI 修复查询）。

行为参考（仅本地核对，不复制原文）：`ai.html`、`ai_chat.html`、`query_ask_ai.html`、`query_fix_ai.html`。

尺寸与文案参考（本地 `reference/nib/*.json`、`cargo xtask nib-tree`、`reference/ax/*-menubar.json`、`reference/ax/*-已编辑.json`）：`AIAssistantModule`、`AIAssistantManageChatViewController`、`AIAssistantAttachSchemaWindowController`、`AIAssistantAttachSchemaGeneralModule`、`AIAssistantAttachSchemaAdvancedModule`、`AIAssistantQueryManagerViewController`、`AIAssistantQueryDesignConvertSQLModule`、`AIAssistantQueryDesignCustomModule`、`AIAssistantViewInstructionsWindowController`、`PreferencesAIModule`、`PreferencesAIModuleModelChooserWindowController`。

已核对的关键 nib / AX 事实：

1. **信息窗格入口（`ax:1796113966-0-… — 已编辑.json`）**：右侧信息窗格顶部页签栏顺序为「常规」「代码段」「标识符」「AI 助手」（在查询编辑器外则与「常规」「DDL」「字段」「使用与被使用」并列，位于最末；`AXCheckBox/AXToggle`，图标按钮 `18×18` / `16×16`）。
2. **`AIAssistantModule`**：顶部会话栏高 `51pt`（包含会话操作行 `21pt`：历史对话 `{20,20}`、助手下拉 `{106,21}`、指令查看 `{16,16}`、新建对话 `{16,16}`、更多操作 `{16,16}`；以及可切换的对话内搜索栏 `22pt`：`NSSearchField` + `NSSegmentedControl {65,22}` 上/下一处 + 关闭）；底部输入盒默认高 `101pt`（多行输入区 + 上下文附件芯片栏 `26pt` + 控制栏 `24pt`：上下文压缩图标、附加选项卡/文件菜单、附加模式、助手选择、发送/停止）；空态/未配置提示含 `65×65` 图标、文案与「设置」按钮（`{75,20}`）。
3. **`AIAssistantManageChatViewController`**：AI 窗格内切换为历史对话管理视图（顶部 `56pt` 含返回按钮、搜索框、新建对话与批量编辑工具条 `编辑`/`完成`/`全选`/`取消全选`/`删除`；列表行高 `24pt`，空态 `找不到项目`）。
4. **`AIAssistantAttachSchemaWindowController`**：`NSWindowRect = {400, 600}`，`NSMinSize = {400, 632}`（内容区最小 `{400, 600}`），标题「附加模式」；包含「常规」（搜索框 `h=22` + 连接/库/模式/对象勾选树，行高 `24pt`）与「高级」（`包含字段类型`、`包含外键`、`包含主键`、`附加前分离所有模式`），底部提示行 +「取消」（`{66,20}`）/「附加」（`{64,20}`）。
5. **`AIAssistantViewInstructionsWindowController`**：`NSWindowRect = {480, 270}`，标题「查看指令」，只读多行文本框 + 居中「好」（`{80,20}`）。
6. **`PreferencesAIModule`**：在偏好设置窗口（`640×480`）作为「AI」页展示，含 `显示 AI 功能`、`启用 AI 助手`、多助手列表（`+`/`-`）与详情表单（`AI 助手名称`、`AI 提供商`、`API 主机`、`API 密钥`、`模型` + `…` 拉取模型、`最大词元数`、`温度` 开关与 `0.0–2.0` 滑块、`指令` 多行框、`测试连接`），以及「AI 对话用户界面」（`按下回车键时执行的操作`：`发送消息` / `另起一行`；`与其他助手比较`）和「询问 AI」（`语言`）。
7. **`PreferencesAIModuleModelChooserWindowController`**：`NSWindowRect = {480, 360}`，标题「选择模型」，模型列表（`250pt` 高）+ 搜索框（`h=24`）+ 加载态 + 「取消」（`{66,24}`）/「好」（`{43,24}`）。
8. **菜单栏与查询集成（`ax:menubar.json`）**：在查询编辑器激活时的「查询」菜单下提供「询问 AI」「更换 AI 助手」子菜单与「AI 处理」子菜单（`解释 SQL`、`美化 SQL`、`优化 SQL`、`转换 SQL 为另一种数据库类型`）；查询结果「摘要」页失败行提供「通过 AI 修复」（`查询`列）与「询问 AI」（`消息`列）。

---

## 1. 范围、边界与非目标

### 1.1 M11 纳入范围

| 功能编号 | 功能 | 核心交付 | 归属批次 |
| --- | --- | --- | --- |
| `F-AI-001` | AI 助手配置 | 纯数据模型与持久化（`ai.json` v1、`ai_actions.json` v1、`ai_chats/` v1、`Settings.ai`）、API 密钥复用本机密钥/主密码信封加密、OpenAI 兼容 + Anthropic + Gemini 流式 HTTP/SSE 客户端、偏好设置「AI」页与「选择模型」窗口、主密码重加密联动 | 批次 A |
| `F-AI-002` | 与 AI 聊天 | 右侧信息窗格「AI 助手」页、多会话管理（新建/搜索/重命名/批量删除）、流式输出与取消、Markdown 与 SQL 代码块工具栏（复制/新建查询/插入编辑器/创建新模型）、上下文附件（附加模式含字段/主键/外键选项、附加打开中的选项卡）、切换助手、多助手回复对比、分叉对话与对话压缩 | 批次 B |
| `F-AI-003` / `F-QRY-018` | 询问 AI 与 AI 修复查询 | 查询编辑器工具栏与「查询」菜单接入（`解释 SQL`、`优化 SQL`、`美化 SQL`、`转换 SQL 为另一种数据库类型`）、结果「摘要」页报错行「通过 AI 修复」/「询问 AI」、行级差异高亮（可切换关闭）与四类写回操作（光标插入/追加/全替换/选区替换，一步撤销）、自定义 AI 处理管理与固定、自然语言回复「在新聊天中继续」 | 批次 C |

### 1.2 明确非目标（不得提前混入 M11）

- **AI 自动填充表数据（`data_fill_ai.html`）**：`01-feature-inventory.md` 未将其列入 M11，且 M9 刚交付确定性数据生成（`F-TOOL-006`）；AI 自动填充列值留待后续独立增强，不在 M11 混入。
- **内置大模型权重或云端代理服务**：不绑定任何内置 API Key、不提供账号体系或遥测，仅直连用户自己配置的本地/远程提供商接口（参见 `00-overview.md` §3.13）。
- **无人工确认直接执行写库 SQL**：AI 生成或修复的 SQL 只能插入/替换编辑器文本或新建查询草稿，**绝不自动对数据库执行**。
- **M10 BI / M12 同步 / M13 HTTP 隧道**：不提前接入 BI 数据源或未完成的同步/隧道功能。

### 1.3 支持的 AI 提供商协议族

不硬编码供应商专有 SDK，统一基于工作区既有的 `reqwest`（`rustls` TLS，无 OpenSSL/GPL）+ `tokio` 实现三个线协议适配器，覆盖 Navicat 帮助页列出的全部 11 类提供商：

| 线协议适配器 | 覆盖的预设提供商 | 默认 API Host | 模型列表端点 | 对话端点 |
| --- | --- | --- | --- | --- |
| `OpenAiCompatible` | OpenAI、DeepSeek、Ollama、LM Studio、xAI Grok、Alibaba Qwen、ByteDance Doubao、Moonshot Kimi、Custom OpenAI-Compatible | 各预设官方地址（Ollama `http://localhost:11434/v1`、LM Studio `http://localhost:1234/v1` 等） | `GET {host}/models` | `POST {host}/chat/completions`（SSE `stream: true`） |
| `Anthropic` | Anthropic Claude | `https://api.anthropic.com/v1` | `GET {host}/models`（回退常用模型列表） | `POST {host}/messages`（`x-api-key`、`anthropic-version: 2023-06-01`、SSE 流） |
| `GoogleGemini` | Google Gemini | `https://generativelanguage.googleapis.com/v1beta` | `GET {host}/models` | `POST {host}/models/{model}:streamGenerateContent?alt=sse`（`x-goog-api-key`） |

**API Host 覆盖规则**（对齐 `PreferencesAIModule` 提示「指定 `http://` 或 `https://` 以进行覆盖」）：
- 若用户留空，使用所选提供商的默认 Host；
- 若填写了主机或完整基址：若无协议前缀（如 `api.example.com/v1`），默认补 `https://`（`localhost` / `127.0.0.1` 默认补 `http://`）；若以完整路径结尾或已包含 `/v1` 则保留；尾部多余 `/` 归一化去除。
- 模型拉取、Test Connection 与对话请求均在异步任务中执行并带超时与取消句柄（`CancellationToken` / `tokio::sync::oneshot`），不阻塞 GPUI 前台线程。

---

## 2. 架构、依赖方向与加密边界

### 2.1 Crate 划分与零横向依赖设计

严格遵守 [00-overview.md](00-overview.md) §4.1「feature crate 之间不互相依赖」与 `scripts/check-deps.sh`「非 UI crate 不链接 GPUI」：

```text
零 GPUI 纯数据模型层（naviduck-model）：
  naviduck-model::ai          AiConfigFile (ai.json v1)、AiAssistantProfile、AiProviderKind、
                              AiChatThread / AiMessage / AttachedSchemaRef / AttachedTabRef、
                              CustomAiAction (ai_actions.json v1)；
                              api_key 使用 naviduck_model::crypto::Secret 加密信封

GPUI 应用状态与跨特性桥接层（naviduck-app-state）：
  naviduck-app-state::settings   Settings 新增 ai: AiPreferences（show_ai_features、enable_ai_assistant、
                                 enter_action、enable_compare、ask_ai_language、context_window_limit、auto_compact_ratio）
  naviduck-app-state::actions    跨 feature typed Action（AskAiPreset、FixQueryWithAi、ExplainErrorWithAi、
                                 OpenCustomAiManager、SwitchAiAssistant、OpenAiAssistantChat、
                                 CreateModelFromSql、ApplyQueryAiEdit）
  naviduck-app-state::ai_bridge  轻量槽位/注册表（无具体 AI 实现）：
                                 - AiPaneSlot：注册 AI 面板视图构造器，供 naviduck-navigator::InfoPanel 嵌入，
                                   使 naviduck-navigator 不依赖 naviduck-ai
                                 - AiStore：管理内存态 ai.json/chats/actions，并联动 ConnectionStore 的加解密密钥

Feature Crate（crates/naviduck-ai）：
  naviduck-ai                 依赖 naviduck-ui、naviduck-app-state、naviduck-model、naviduck-db、
                              naviduck-sql、naviduck-session、naviduck-util（不依赖 navigator/query/er）
                              - client：OpenAI/Anthropic/Gemini HTTP + SSE 流式解析与错误分类
                              - context：连接/模式/对象结构序列化（字段名、类型、PK/FK）与上下文裁剪
                              - diff：行级 SQL Diff 计算（供 Ask AI / Fix AI 差异视图使用）
                              - chat：InfoPanel AI 助手视图、会话管理、分叉、压缩、对比、Attach Schema/Tab 对话框
                              - ask：Ask AI / Fix AI 结果浮层/面板、Convert SQL 面板、自定义 AI 处理管理器
                              - prefs：Preferences > AI 页与 Select Model 模型选择窗口
```

**跨 Feature 解耦闭环**：
1. **`naviduck-navigator` ↔ `naviduck-ai`**：`InfoPanel` 在「AI 助手」页签激活时，若 `Settings::global(cx).ai.show_ai_features` 为 `true`，通过 `naviduck_app_state::ai_bridge::AiPaneSlot` 延迟构建并缓存 `AnyView`（未启用 AI 功能或停用时渲染与 `AIAssistantModule` 一致的引导/禁用占位视图与「设置」按钮）；当用户在「偏好设置」关闭 `show_ai_features` 时，隐藏信息窗格的 AI 图标和菜单入口。
2. **`naviduck-query` ↔ `naviduck-ai`**：
   - `QueryEditor` 工具栏与「摘要」页只读取 `Settings::global(cx).ai.show_ai_features` 决定是否显示「询问 AI」按钮及报错行「通过 AI 修复」/「询问 AI」按钮，点击后派发 `naviduck_app_state::actions` 中的 typed Action（携带连接/库/模式、方言名称、服务器版本、完整 SQL、选中文本、选区字节区间或报错信息）。
   - `QueryEditor` 在编辑器上监听 `ApplyQueryAiEdit { mode, text, selection_range }`，执行带单步撤销的文本写入（光标插入/追加/全替换/选区替换）。
3. **`naviduck-ai` ↔ `naviduck-er`**：AI 代码块上的「创建新模型」按钮派发 `CreateModelFromSql { sql, driver }`，`naviduck-er`（或外壳路由）负责解析 DDL 创建物理模型工作区并打开，两者无编译期依赖。

### 2.2 API Key 加密与主密码联动（对齐 `12-secrets.md`）

- 配置文件 `<config_dir>/ai.json`（`version: 1`）存储所有助手配置，其中 `api_key` 字段为 `Option<naviduck_model::crypto::Secret>`，关联数据（AAD）固定为 `ai/{assistant_id}/api_key`，防止密文跨助手或与 `connections.json` 密文互换。
- 密钥来源与 `ConnectionStore` 完全共享同一套 `CryptoMode`（本机密钥或主密码）：
  - **本机密钥模式**：首次读写 API Key 时使用 `ConnectionStore` 相同的 `Key`（macOS 登录钥匙串 / Windows 凭据管理器 / Linux `machine-key`）；未配置 AI 助手时**不主动读取钥匙串**。
  - **主密码模式**：若处于锁定态，用户打开 `Preferences > AI` 编辑/测试连接或首次发送 AI 消息时触发既有的解锁框（`request_unlock`），连续失败上限共享 3 次规则；在 `Preferences > 高级` **设置、修改或清除主密码** 时，`ConnectionStore` 与 `AiStore` 事务性同步重加密（先写入临时文件并全部落盘校验后再提交状态；解不开的旧密文置空并给出通知）。
- 纳入 `naviduck_model::migration`：在 `ConfigKind` 新增 `AiConfig`（`ai.json`）与 `AiActions`（`ai_actions.json`），随启动配置迁移自动升级并保留备份。

---

## 3. 配置与偏好设置规格（`F-AI-001`）

### 3.1 偏好设置「AI」页（`PreferencesAIModule`）

在 `Preferences` 窗口（`640×480`，右侧滚动内容区可用宽度 `440pt`）左侧分类栏「插件」与「环境」之间（或按 Navicat 置于「自动恢复」附近）新增 **AI** 页，垂直滚动展示三组：

1. **顶部开关**：
   - `[x] 显示 AI 功能`（`show_ai_features`，默认 `true`）：关闭时隐藏信息窗格 AI 页签、查询编辑器「询问 AI」按钮、「查询」菜单 AI 项与「摘要」报错 AI 按钮；不删除已保存的助手配置与历史记录。
   - `[x] 启用 AI 助手`（`enable_ai_assistant`，默认 `true`）：关闭后保留入口可见，但信息窗格与 Ask AI 提示前往偏好设置启用，不发起任何外部 HTTP 请求。
2. **分组一：AI 助手**（多助手主从列表）：
   - 适配 `640×480` 偏好设置窗体：左侧助手列表宽 `150pt`（最小高 `260pt`，含名称与预设提供商图标/标签），底部 `+`（弹出预设提供商菜单选择或直接新建后选提供商）/ `-`（删除前确认）按钮；右侧详情表单在未选中时显示引导文案「点击左侧的“+”按钮添加助手。」。
   - 详情字段（每行遵守 `form::ROW_HEIGHT` 与 `min_w_0`）：
     - **AI 助手名称**（必填，去重或允许同名但以内部 `uuid` 标识）。
     - **AI 提供商**（下拉选择 11 种预设 + 自定义 OpenAI 兼容；切换提供商时若 Host 未手动改过则更新默认 Host，已手改则询问或保留）。
     - **API 主机**（输入框，占位提示「指定 http:// 或 https:// 以进行覆盖」）。
     - **API 密钥**（`masked(true)` 密码输入框，失焦或保存时加密落盘；本地模型如 Ollama/LM Studio 允许留空）。
     - **模型**（文本输入 + 右侧 `…` 按钮 `21×23`，点击打开「选择模型」弹窗）。
     - **最大词元数**（数字输入宽 `100pt`，可选留空由服务端决定；非法非正整数回滚）。
     - **温度**（前置启用复选框 + 滑块/步进控制 `0.0` ~ `2.0` + 两位小数显示，未勾选时不随请求发送 `temperature`）。
     - **指令**（多行 System Prompt 文本框，高 `71pt`）。
     - **测试连接** 按钮：调用模型列表或最小化探测请求，状态区展示成功（含延迟与可用状态）或本地化错误信息（401 密钥无效、404 地址错误、超时、TLS 错误等）。
3. **分组二：AI 对话用户界面**：
   - **按下回车键时执行的操作**：`发送消息`（`Shift+Enter` 换行）/ `另起一行`（`Cmd+Enter` 或 `Ctrl+Enter` 发送）。
   - `[ ] 与其他助手比较`（`enable_compare`，开启后 AI 回复底部提供「与其他助手比较」入口）。
   - **上下文压缩设置**：最大上下文词元阈值（默认 `16000`）与自动压缩阈值（默认关，或达到 80% 提示/手动点击压缩）。
4. **分组三：询问 AI**：
   - **语言**：`跟随界面语言`、`简体中文`、`English`、`繁體中文`、`日本語` 等常用语言选项，注入「询问 AI」与「AI 修复查询」的系统提示词。

### 3.2 「选择模型」弹窗（`PreferencesAIModuleModelChooserWindowController`）

- 窗口/模态框尺寸 `480 × 360 pt`，标题「选择模型」。
- 打开时异步请求当前助手的 `GET {host}/models`（使用当前表单中的 Host 与 API Key，无需先关闭偏好设置），展示居中加载提示；加载完成后展示可搜索列表（`NSSearchField` 高 `24pt` + 滚动列表高 `250pt`），支持双击或点「好」（`OK`）回填模型名，或点「取消」关闭。请求失败时在列表区明确显示 HTTP 状态码与原因，允许用户关闭后手工填写模型名。

---

## 4. 与 AI 聊天规格（`F-AI-002`）

### 4.1 信息窗格「AI 助手」页布局（`AIAssistantModule`）

1. **顶部栏（总高 `51pt`，搜索关闭时可紧凑为 `28pt`）**：
   - 主行：历史对话管理按钮（切换至历史视图）、当前助手切换下拉（显示提供商/助手名，带绿色/灰色可用指示）、查看系统指令按钮（弹窗 `480×270` 显示当前助手 `Instructions`）、新建对话按钮（`+`）、更多操作菜单（重命名当前对话、导出为 Markdown、清空当前对话、压缩对话、打开偏好设置）。
   - 搜索行（按 `⌘F` 或点击搜索按钮展开）：搜索框 + 匹配计数（`x / y`）+ 上一个/下一个分段按钮 + 关闭。
2. **对话主区**：
   - **空态 / 未配置态**：未启用或无任何助手时显示提示与「设置」按钮直达 `Preferences > AI`；已配置但未新建对话时显示欢迎语（`欢迎来到 AI 助手！点击上方的“新建对话”开始提问。`）和几个可点击的快速示例问题芯片（如「解释当前表结构」「生成查询模板 SQL」）。
   - **消息流**：区分用户消息与助手消息气泡/卡片；助手消息支持分段渲染普通文本与 SQL/代码围栏块（复用/对齐 `EditorState` 只读高亮或语法着色）：
     - 每个代码块右上角/工具条提供 4 个操作：**复制**、**在新建查询中打开**（`OpenQueryDraft`，目标取自当前活动查询或导航器选中的连接/库/模式）、**插入到当前编辑器**（`InsertText`，仅当存在活动查询编辑器时可用）、**创建新模型**（仅当代码块包含 `CREATE TABLE` 等 DDL 时高亮或提供 `CreateModelFromSql`）。
     - 每条助手回复底部工具条（hover 或常驻小图标）：**重新生成**、**分叉对话**（复制自对话首条至该消息的所有历史，创建一条新会话并切换过去）、**与其他助手比较**（当配置了 ≥2 个助手且开启对比开关时显示，弹窗/下拉选择另一助手对同一提问并发起请求并在消息下并排或切换标签对比两份回复）。
3. **底部输入盒（初始高 `101pt`，随输入自动增高并设最大高度）**：
   - 多行输入框（遵循 `Action for Enter Key` 设置）；输入中若正在流式生成，发送按钮切换为「停止」按钮以中止当前 HTTP 流。
   - **已附加上下文芯片条（`26pt`）**：展示当前会话附加的模式（带库/模式图标与移除 `×` 按钮）和附加选项卡（带标签名与移除 `×`），点击芯片可预览将发送给模型的摘要大小（字符/估算 token 数）。
   - **底部控制栏（`24pt`）**：
     - 上下文指示与压缩按钮：显示估算上下文占用，点击弹出菜单含「压缩对话」（调用当前助手将早期轮次摘要为一条系统摘要消息，释放上下文空间，保留最近 2 轮原文与所有当前附件引用）。
     - **附加选项卡**：下拉列出当前打开的编辑器选项卡（查询编辑器 SQL、表查看器表名/筛选条件、对象 DDL 面板），勾选后将该选项卡的当前内容作为上下文片段附带在下次提问中。
     - **附加模式**：点击打开 `400×600`「附加模式」弹窗。
     - **助手快速切换下拉** 与 **发送/停止按钮**。

### 4.2 「附加模式」弹窗（`AIAssistantAttachSchemaWindowController`）

- 尺寸 `400 × 600 pt`（最小 `400 × 600`），分为「常规」与「高级」两页：
  - **常规**：搜索框（`h=22`）+ 可勾选树（已打开的连接 → 数据库 → 模式 → 表/视图/函数分类与对象，行高 `24pt`），支持懒加载/复用 `Catalog` 缓存；若目标连接未打开，提示先打开连接。
  - **高级**：四个复选框——`包含字段类型`（默认开）、`包含外键`（默认开）、`包含主键`（默认开）、`附加前分离所有模式`（默认关）。
- 底部显示已选对象计数提示（超过预设上下文阈值如 `12000` 字符时提示可能截断或建议精简勾选表），点击「附加」生成紧凑 DDL/Schema 摘要（例如 `CREATE TABLE` 精简列与主外键签名）写入会话附件。

### 4.3 对话持久化与管理（`AIAssistantManageChatViewController`）

- 每条对话存为 `<config_dir>/ai_chats/<chat_id>.json`（`version: 1`），保存标题、创建时间、更新时间、最后使用的 `assistant_id`、附加元信息、消息列表（含压缩摘要标记与对比分支回复）及关联的数据库作用域快照；**不保存任何 API Key**。
- 对话管理视图支持实时搜索标题/内容、单击切换、右键重命名、以及「编辑」模式批量勾选删除。

---

## 5. 询问 AI 与 AI 修复查询规格（`F-AI-003` / `F-QRY-018`）

### 5.1 触发入口

1. **查询编辑器工具栏**：在「查询创建工具」与弹性空白之间（或工具栏右侧控制组前）新增「询问 AI」组合按钮（主按钮打开自定义/默认询问面板，下拉箭头展开内置 4 项 + 已固定的自定义处理 +「管理自定义 AI 处理…」）。
2. **「查询」主菜单**（仅查询编辑器激活时显示，与 `ax:menubar.json` 一致）：
   - `询问 AI`
   - `更换 AI 助手`（子菜单列出已启用的助手并勾选当前默认）
   - `AI 处理`（子菜单：`解释 SQL`、`美化 SQL`、`优化 SQL`、`转换 SQL 为另一种数据库类型`、分隔线、已固定的自定义处理、`自定义 AI 处理…`）
3. **查询结果「摘要」选项卡**：
   - 当某条语句 `row.error == true` 且 `show_ai_features` 开启时：
     - `查询` 列末尾提供轻按钮 **通过 AI 修复**（`FixQueryWithAi`，传入出错 SQL、数据库方言、服务器版本、错误文本与原语句在编辑器中的字节区间 `range`）；
     - `消息` 列末尾提供轻按钮 **询问 AI**（`ExplainErrorWithAi`，解释该错误原因与排查方向）。

### 5.2 内置处理与交互流程

| 处理类型 | 发送上下文 | 返回展示形态 | 可执行写回操作 |
| --- | --- | --- | --- |
| **解释 SQL** / **解释报错** | 选中文本（无选区则全文）+ 方言 + 版本 + 可选错误消息 | 自然语言 Markdown 面板（支持流式与停止） | 复制文本、「在新聊天中继续」 |
| **优化 SQL** | 选中文本（无选区则全文）+ 方言 + 版本 + 当前库/模式可用表摘要（可选） | 原 SQL 与建议 SQL 的**行级差异高亮视图** + 简短优化说明（右键菜单可切换勾选「显示差异」） | 追加到编辑器、在编辑器中全部替换、在编辑器中替换选中内容、新建查询 |
| **美化 SQL** | 选中文本（无选区则全文）+ 方言 | 行级差异高亮视图（右键可关「显示差异」） | 同上 |
| **转换 SQL 为另一种数据库类型** | 源 SQL + 源方言；弹窗选择目标数据库类型（MySQL/MariaDB/PostgreSQL/SQLite/Oracle/MSSQL/Dameng 等）与目标版本号，点「转换」 | 行级差异高亮视图 | 同上 + 新建查询 |
| **通过 AI 修复** | 出错语句原文 + 错误码/报错消息 + 方言 + 版本 | 行级差异高亮视图 + 修复说明 | 替换原语句区间（当 `range` 仍匹配原文本时优先精准替换）、在编辑器中全部替换、追加、新建查询 |

- **写回撤销保障**：所有写回动作经 `QueryEditor` 的编辑接口注入 `EditorState`，**单步 ⌘Z 即可完整撤销**回写前内容。
- **自定义 AI 处理（`AIAssistantQueryDesignCustomModule`）**：
  - 支持新增、编辑、删除与「固定（Pin）」操作（固定后直接出现在下拉菜单与「查询 > AI 处理」子菜单中），持久化至 `<config_dir>/ai_actions.json`（`version: 1`）。
  - 可配置输出格式（`代码` 仅返回 SQL / `自然语言` 对话解释）与默认附带上下文复选框（`已选文本`、`所有文本`、`当前模式`、`服务器版本`）。
  - 当选择「自然语言」格式得到回复后，底部提供「在新聊天中继续」，点击后将本次提问上下文与 AI 回复直接写入一条新聊天会话并自动切换到信息窗格「AI 助手」页。

---

## 6. 分批交付计划（规格 PR 合入后执行）

| 批次 | 分支建议 | 交付内容 |
| --- | --- | --- |
| **批次 A** | `m11-batch-a-config-client` | 在 `naviduck-model` 落地 `ai` 纯数据结构与 `ConfigKind::AiConfig`/`AiActions` 迁移支持；在 `naviduck-app-state` 落地 `AiPreferences`、跨 feature `actions`、`ai_bridge` 及 `ConnectionStore` 主密码联动重加密；新建 `crates/naviduck-ai`（HTTP/SSE 流式客户端覆盖 OpenAI/Anthropic/Gemini、Test Connection、Model Chooser 弹窗与 `Preferences > AI`）；全量静态检查、Mock HTTP 服务器端到端测试、headless UI 与浅深色截图 |
| **批次 B** | `m11-batch-b-chat-pane` | 落地信息窗格「AI 助手」页（`InfoPanel` 经 `ai_bridge` 嵌入）、多会话管理与 `ai_chats/*.json` 持久化、流式气泡与 SQL 代码块四动作（含 `CreateModelFromSql` 接线）、`Attach Schemas`（`400×600`）与 `Attach Tab`、对比回复/分叉对话/对话压缩；Mock SSE + headless UI + 浅深色截图 |
| **批次 C** | `m11-batch-c-ask-fix-ai` | 落地查询编辑器工具栏「询问 AI」、菜单栏「查询 > 询问 AI / 更换 AI 助手 / AI 处理」、结果「摘要」页出错行「通过 AI 修复」与「询问 AI」、行级 Diff 视图（含「显示差异」开关与单步撤销写回）、「转换 SQL 为另一种数据库类型」、自定义 AI 处理管理器与「在新聊天中继续」；全量静态检查、headless UI、浅深色截图与 M11 验收收口 |

---

## 7. Token、图标与工程约束

### 7.1 新增 Token（代码批次写入 `tokens::ai` 并已预登记在 [02-design-tokens.md](02-design-tokens.md)）

| token（`tokens::ai`） | 值（pt） | 来源 |
| --- | --- | --- |
| `ai::HEADER_HEIGHT` | `51` | `nib:AIAssistantModule` 顶部会话与搜索容器总高（收起搜索时复用 `info::HEADER_HEIGHT = 30`） |
| `ai::HEADER_ROW_HEIGHT` | `21` | `nib:AIAssistantModule` 顶部主操作行 `{772, 21}` |
| `ai::ASSISTANT_PICKER_WIDTH` | `106` | `nib:AIAssistantModule` 助手下拉 `{106, 21}` |
| `ai::SEARCH_SEGMENT_WIDTH` | `65` | `nib:AIAssistantModule` 搜索上下切换分段 `{65, 22}` |
| `ai::EMPTY_ICON_SIZE` | `65` | `nib:AIAssistantModule` `OV_NoItem_AI` `{65, 65}` |
| `ai::COMPOSER_HEIGHT` | `101` | `nib:AIAssistantModule` 底部输入盒 `NSBox {772, 101}` |
| `ai::COMPOSER_MAX_HEIGHT` | `200` | 暂定（限制多行输入撑满整个信息窗格，留出消息阅读区） |
| `ai::ATTACHMENT_BAR_HEIGHT` | `26` | `nib:AIAssistantModule` `NSCollectionView {754, 26}` |
| `ai::COMPOSER_CONTROLS_HEIGHT` | `24` | `nib:AIAssistantModule` 输入盒底栏高 `24` |
| `ai::MANAGE_HEADER_HEIGHT` | `56` | `nib:AIAssistantManageChatViewController` 顶部工具条高 `56` |
| `ai::MANAGE_ROW_HEIGHT` | `24` | `nib:AIAssistantManageChatViewController` `NSTableCellView` 行高 `24` |
| `ai::ATTACH_SCHEMA_WIDTH` / `ATTACH_SCHEMA_HEIGHT` | `400` / `600` | `nib:AIAssistantAttachSchemaWindowController/NSWindowRect` |
| `ai::ATTACH_SCHEMA_ROW_HEIGHT` | `24` | `nib:AIAssistantAttachSchemaGeneralModule/NSTableCellView` 行高 `24` |
| `ai::INSTRUCTIONS_WIDTH` / `INSTRUCTIONS_HEIGHT` | `480` / `270` | `nib:AIAssistantViewInstructionsWindowController/NSWindowRect` |
| `ai::MODEL_CHOOSER_WIDTH` / `MODEL_CHOOSER_HEIGHT` | `480` / `360` | `nib:PreferencesAIModuleModelChooserWindowController/NSWindowRect` |
| `ai::MODEL_CHOOSER_LIST_HEIGHT` | `250` | `nib:PreferencesAIModuleModelChooserWindowController` 模型列表高度 `250` |
| `ai::PREFS_LIST_WIDTH` | `150` | 暂定（`Preferences` 窗口 `640×480` 右侧可用宽 `440` 内左助手列表与右表单适配；原 nib 滚动视图宽 `200` 适配大屏） |
| `ai::PREFS_LIST_MIN_HEIGHT` | `240` | 暂定（助手列表最小滚动高度） |
| `ai::PREFS_MAX_TOKENS_WIDTH` | `100` | `nib:PreferencesAIModule` `Max Tokens:` 输入框宽 `100` |
| `ai::PREFS_INSTRUCTIONS_HEIGHT` | `71` | `nib:PreferencesAIModule` `Instructions:` 多行文本框高 `71` |
| `ai::ASK_DIALOG_WIDTH` / `ASK_DIALOG_HEIGHT` | `640` / `480` | 暂定（Ask AI / Fix AI / Convert SQL 对比与自定义处理浮窗，参考 `Preferences` / `assistant_viewer` 紧凑尺寸，待并排目测） |

- 复用既有 token：`info::HEADER_HEIGHT`、`info::SEARCH_FIELD_HEIGHT`、`form::*`、`palette(cx)` 语义色（如 `grid_inserted` / `grid_deleted` 用于 SQL Diff 行级增删高亮）。

### 7.2 图标与 i18n

- Lucide 图标预先核对 `crates/naviduck-ui/src/assets.rs` `ExtraIcons` 与 gpui-kit 内置列表（预计使用 `sparkles`、`bot`、`message-square`、`message-square-plus`、`paperclip`、`database`、`send`、`square`、`git-fork`、`minimize-2`、`scale`、`wand-sparkles`、`wrench`、`sliders-horizontal`、`pin`、`copy`、`check`、`x` 等；实施时必须确保 `every_icon_used_in_the_sources_loads` 全绿）。
- `naviduck-ai` 独立加载 `i18n!("locales", fallback = "en")`，`crates/naviduck-ai/locales/ai.yml` 同时写 `en` 与 `zh-CN`，动态 key 登记于 `scripts/i18n-dynamic-keys.txt` 并通过 `scripts/check-i18n.sh`。

---

## 8. 验收清单（代码批次实施时逐项核对勾选）

**批次 A：AI 配置、加密与流式客户端（`F-AI-001`）**（[验收记录](../pr/acceptance-m11-batch-a.md)）
- [x] `ai.json` v1、`ai_actions.json` v1、`ai_chats/` v1 与 `Settings.ai` 序列化、原子写及配置迁移纳入 `naviduck_model::migration`。
- [x] API Key 经 `naviduck_model::crypto::Secret`（AAD = `ai/{id}/api_key`）加密；设置/修改/清除主密码时与 `connections.json` 事务性同步重加密；未配置或未启用 AI 时不触碰系统钥匙串。
- [x] OpenAI-Compatible、Anthropic、Google Gemini 线协议与 SSE 流式解析、取消、错误码映射及 `Host` 规范化均有本地 Mock HTTP 测试覆盖（无需外网/付费 Key）。
- [x] `Preferences > AI` 与 `Select Model`（`480×360`）可通过 `preferences_entry` / `ai_prefs` headless UI 测试及浅深色截图目测。

**批次 B：信息窗格 AI 助手聊天（`F-AI-002`）**
- [ ] `naviduck-navigator` 与 `naviduck-ai` 零直接依赖，经 `ai_bridge` 在 `InfoPanel` 展示「AI 助手」页（`show_ai_features = false` 时彻底隐藏入口）。
- [ ] 多会话创建、搜索、重命名、批量删除、`ai_chats/` 持久化、流式生成与停止、分叉对话、对话压缩、多助手对比均可离线 Mock SSE 端到端验证。
- [ ] `Attach Schemas`（`400×600` 含字段/主键/外键选项与分离选项）和 `Attach Tab` 正确拼装上下文；SQL 代码块支持复制、新建查询、插入活动编辑器与 `CreateModelFromSql` 创建新模型。
- [ ] `ai_chat` headless UI 测试与浅深色截图目测通过。

**批次 C：询问 AI 与 AI 修复查询（`F-AI-003` / `F-QRY-018`）**
- [ ] `naviduck-query` 与 `naviduck-ai` 零直接依赖，工具栏「询问 AI」、菜单栏「查询 > 询问 AI / 更换 AI 助手 / AI 处理」及结果「摘要」报错行「通过 AI 修复」/「询问 AI」全路径贯通。
- [ ] 解释 SQL、优化 SQL、美化 SQL、转换 SQL 为另一种数据库类型、AI 修复、自定义 AI 处理（含固定到菜单/下拉与「在新聊天中继续」）均可运行。
- [ ] 行级 Diff 高亮（可右键关掉「显示差异」）与 4 种编辑器写回方式均支持单步 `⌘Z` 撤销。
- [ ] 全工作区 `fmt`/`clippy`/`check-deps`/`check-i18n`/`check-dialect-branches`/`check-raw-px`、`cargo test --workspace` 与 M11 浅深色截图全部通过。

---

## 9. 已定偏差记录

| # | 项目 | Navicat 基线 | naviduck M11 做法与理由 |
| --- | --- | --- | --- |
| D1 | 偏好设置「AI」页主从布局宽度 | nib `PreferencesAIModule` 左列表宽 `200pt`、右表单适配更大弹窗 | 复用既有 `PreferencesWindowController` `640×480`（右侧可用宽 `440pt`），将左列表收紧为 `150pt` 并保留纵向滚动，确保窄窗无横向裁剪 |
| D2 | 协议覆盖与模型列表回退 | 内置 11 家供应商各自私有适配 | 归并到 OpenAI 兼容、Anthropic、Google Gemini 三套标准线协议适配器；对不提供 `/models` 的兼容接口保留预设模型建议与手工输入 |
| D3 | AI 自动填充表数据（`data_fill_ai.html`） | 在表格查看器中由 AI 填充列 | 未列入 `01-feature-inventory.md` M11 范围，先保证 `F-AI-001`–`003` 与 `F-QRY-018` 完整闭环，留待后续独立迭代 |
| D4 | API Key 加密与主密码联动 | Navicat 独立账号/本地存储 | 与 `connections.json` 共享同一 `CryptoMode`（本机密钥或主密码）与 `ai/{id}/api_key` AAD 信封，一次解锁保护全部敏感凭据 |
