# 设计 token 表

`naviduck-ui` 中的每个 token 都必须在本表登记，并写明来源。界面代码只引用 token 名，不写数值（规则见 [00-overview.md](00-overview.md#5-gpui-kit-规范在本项目中的落地)）。

## 1. 单位与换算

- 表中尺寸单位一律为 macOS 的 pt，与 nib 的 `NSFrame` 和 AX 的测量值相同，1pt 在 Retina 屏上对应 2 个物理像素。
- rem 基准是 `theme.font_size = 13`。token 定义处用 `pt(n)` 把 pt 换算成 `rems(n / 13)`，因此应用缩放时所有 token 一起等比变化。
- nib 坐标原点在左下角；表中的边距和偏移已经换算成以左上角为原点。

**来源写法**
- `nib:<文件>/<控件路径>`：取自 `cargo xtask nib-tree <文件>` 的输出。
- `ax:<窗口>/<元素>`：取自 `tools/ax-dump.swift` 的输出。
- `appkit:<颜色名>`：取自 `tools/colors-dump.swift` 的输出。
- `暂定`：还没有实测来源的估计值，必须在对应里程碑验收前用 AX 实测替换。

## 2. 字体

| token | 值 | 来源 |
| --- | --- | --- |
| `font.family` | `.SystemUIFont`（SF Pro） | nib：所有控件都用 `.AppleSystemUIFont` |
| `font.mono_family` | `Menlo` | M3 确认：Navicat 程序里只引用了 Menlo 和 Monaco（见 30-query-editor.md 第 12 节） |
| `font.size.body` | 13 | nib:ConnectionFormGeneralModule_mysql/NSTextField（13.0） |
| `font.size.small` | 11 | nib:ConnectionFormGeneralModule_mysql/备注文字（11.0）；nib:MainWindowController/状态栏文字（高 14） |
| `font.weight.heading` | Semibold | nib:ConnectionFormConnTypeSelectionModule/标题（`.AppleSystemUIFontDemi` 13） |
| `font.line.body` | 16 | nib：13pt 标签高 16 |
| `font.line.small` | 14 | nib：11pt 文字高 14 |

## 3. 主窗口

| token | 值 | 来源 |
| --- | --- | --- |
| `window.default_size` | 1240 × 800（内容区） | nib:MainWindowController/NSWindowTemplate.NSWindowRect |
| `window.toolbar_style` | Expanded（大图标加文字，位于标题下方） | nib:MainWindowController/NSWindowToolbarStyle = 1 |
| `menubar.height` | 28 | 暂定的平台适配值：Linux/Windows 的窗口内 `AppMenuBar`，容纳 Small 菜单按钮；macOS 使用系统菜单栏 |
| `toolbar.height` | 55 | `ax:主窗口/AXToolbar`（高 55） |
| `toolbar.item_icon` | 24 | 暂定，待 AX |
| `toolbar.item_min_width` | 52 | 暂定，待 AX |
| `toolbar.item_gap` | 8 | 暂定，待 AX |
| `pane.navigator.width` | 240 | nib:MainWindowController/NSSplitView/第 1 栏 |
| `pane.object.width` | 734 | nib:MainWindowController/NSSplitView/第 2 栏 |
| `pane.info.width` | 264 | nib:MainWindowController/NSSplitView/第 3 栏 |
| `pane.divider` | 1 | nib:MainWindowController/NSSplitView（栏间距 1） |
| `statusbar.height` | 24 | nib:MainWindowController/NSView（split 从 y=24 开始） |
| `statusbar.text_inset_x` | 18 | nib:MainWindowController/NSTextField（x=18，宽 1204 = 1240 − 2×18） |
| `statusbar.text_offset_y` | 5 | nib:MainWindowController/NSTextField（y=5，高 14） |

## 4. 导航窗格

| token | 值 | 来源 |
| --- | --- | --- |
| `navigator.filter.height` | 34 | nib:NAVConnectionTreeViewController/NSStackView（高 34） |
| `navigator.filter.inset_x` | 10 | nib:NAVConnectionTreeViewController/NSStackView（x=10） |
| `navigator.filter.search_height` | 24 | nib:NAVConnectionTreeViewController/NSSearchField（高 24，y=5） |
| `navigator.filter.icon` | 16 | nib:NAVConnectionTreeViewController/筛选图标（16×16） |
| `navigator.filter.icon_gap` | 8 | nib:NAVConnectionTreeViewController/筛选图标间距（x=0、24、48） |
| `navigator.filter.search_icon_gap` | 8 | nib:NAVConnectionTreeViewController（搜索框宽 490，图标组 x=498） |
| `navigator.row.height` | 22 | `ax:主窗口/AXOutline/AXRow`（高 22） |
| `navigator.row.indent` | 16 | 暂定，待 AX |
| `navigator.row.icon` | 16 | 暂定，待 AX |

## 5. 对象窗格与选项卡

| token | 值 | 来源 |
| --- | --- | --- |
| `tabbar.height` | 37 | nib:NAVContentTabBarViewController/NSStackView（高 37） |
| `tabbar.separator` | 1 | nib:NAVContentTabBarViewController/NSBox（分隔线，框高 5，线宽 1） |
| `tab.min_width` | 120 | 暂定，待 AX |
| `object_toolbar.height` | 36 | 暂定，待 AX |
| `list.header.height` | 28 | `ax:主窗口/对象选项卡/详细信息表头`（高 28；旧 nib 为 23） |
| `list.row.height` | 22 | 暂定，待 AX |
| `list.name_column_width` | 220 | 暂定，待 AX（详细信息视图的名称列） |
| `list.detail_column_width` | 130 | 暂定，待 AX（详细信息视图的属性列） |

## 5.1 表查看器与结果网格（M2）

| token | 值 | 来源 |
| --- | --- | --- |
| `grid.header.height` | 28 | nib:GridViewController/NSTableHeaderView（高 28） |
| `grid.type_header.height` | 48 | `ax:主窗口/表查看器/列头`（高 48）。显示类型时表头单独用这个高度（`DataTable::header_row_height`）；数据行仍用 `grid.row.height` |
| `grid.header.name_line` | 15 | 暂定。表头第一行（字段名）的行高 |
| `grid.header.type_line` | 13 | 暂定。表头第二行（类型图标和类型名）的行高，与上一行合起来放进 34 |
| `grid.header.type_gap` | 3 | 暂定。类型图标与类型名之间的间距 |
| `grid.row_number_width` | 20 | nib:GridViewController/行号 NSScrollView（宽 20） |
| `grid.row.height` | 22 | `ax:主窗口/表查看器/AXRow`（高 22） |
| `grid.date_picker.width` | 317 | nib:NAVDateTimePicker/NSWindowRect（317 × 247） |
| `viewer.bottom_bar.height` | 28 | nib:TableViewViewController/底部栏（1153 × 28） |
| `viewer.bottom_bar.button` | 20 × 16 | nib:TableViewViewController/NSButton |
| `viewer.limit.width` | 212 | nib:TableViewViewController/“Limit … records per page”（212 × 24，11pt） |
| `viewer.pager.width` | 86 | nib:TableViewViewController/分页按钮组（86 × 27，按钮间距 28） |
| `filter.segmented.width` | 115 | nib:FilterAndSortManager/NSSegmentedControl（115 × 24） |
| `filter.builder.max_height` | 160 | 暂定，待 AX。条件多时仍给网格留出空间 |

## 5.2 查询编辑器与结果（M3）

| token | 值 | 来源 |
| --- | --- | --- |
| `editor.font_size` | 12 | 暂定，待并排目测 |
| `query.toolbar.height` | 30 | nib:QueryDesignSQLEditorModule/顶部栏（707 × 30） |
| `result.bottom_bar.height` | 28 | nib:SQLResultDatasetModule/底部栏（811 × 28） |
| `result.bottom_bar.button` | 20 | nib:SQLResultDatasetModule/NSButton（20 × 20，间距 28） |
| `result.summary.height` | 96 | nib:SQLResultSummaryModule/概况区（663 × 96） |
| `params.window` | 400 × 300 | nib:QueryDesignParamPanel/NSWindowRect |
| `beautify.window` | 356 × 143 | nib:SQLBeautifyOptionPanel/NSWindowRect |
| `recovery.window` | 870 × 600 | nib:AutoRecoverWindowController/NSWindowRect |
| `snippet.filter.height` | 25 | nib:SQLEditorModule_Snippet/“所有标签”行（271 × 25，+ 按钮 24 × 24） |
| `snippet.row.height` | 37 | nib:SQLEditorModule_Snippet/NSTableCellView（248 × 37） |
| `snippet.row.icon` | 32 | nib:SQLEditorModule_Snippet/NSImageView（32 × 32） |
| `snippet.popover.width` | 360 | nib:SnippetViewController（编辑 360 × 507，查看 360 × 341） |
| `snippet.popover.code_height` | 180 | nib:SnippetViewController/代码区（336 × 180） |
| `explain.view_switch.height` | 36 | nib:QueryExplainModule/视图切换（247 × 36） |
| `explain.toolbar.height` | 32 | nib:QueryExplainVisualModule/工具栏（513 × 32） |
| `explain.threshold.width` | 45 | nib:QueryExplainVisualModule/NSTextField（45 × 24） |
| `explain.search.width` | 150 | nib:QueryExplainVisualModule/NSSearchField（150 × 24） |
| `explain.node_info.width` | 171 | nib:QueryExplainVisualModule/节点信息框（171 × 212，标题栏高 30） |
| `explain.node` | 160 × 56 | 暂定，待并排目测 |
| `explain.node_gap` | 40 × 16 | 暂定。横向是层与层的间距，纵向是兄弟节点的间距 |
| `explain.node_info.height` | 212 | nib:QueryExplainVisualModule/节点信息框（171 × 212） |
| `query.picker_width` | 120 | 暂定：工具栏的连接、数据库、模式选择 |
| `find.control.height` | 19.5 | 表查看器和查询编辑器共用的查找栏模式按钮，等于 `Input::small`（`h_6` = 1.5rem）。标识符搜索框仍是 `info.search_field.height`（22） |
| `editor.font_range` | 8 ~ 72 | 30-query-editor 第 9 节 |
| `result.tab_height` | 26 | 暂定：结果区选项卡条 |
| `builder.object_pane.width` | 220 | 暂定，待并排目测（71-query-builder §7，与对象窗格列表习惯一致） |
| `builder.sql_pane.width` | 300 | 暂定，待并排目测（71-query-builder §7） |
| `builder.criteria_height` | 180 | 暂定，待并排目测（71-query-builder §7） |
| `builder.pane_header_height` | 30 | 复用 `query.toolbar.height`（nib:QueryDesignSQLEditorModule 顶部栏 707×30） |
| `builder.tab_height` | 26 | 复用 `result.tab_height` |
| `builder.card.width` | 180 | 复用 `diagram.node.width`（暂定） |
| `builder.preview_switch_height` | 14 | nib:NAVQBQueryPreviewPanelViewController/“Show Current Layer Only”（173×14） |
| `builder.criteria_row_height` | 22 | 暂定（71-query-builder §7） |

## 6. 信息窗格

| token | 值 | 来源 |
| --- | --- | --- |
| `info.header.height` | 30 | nib:InformationViewViewController/NSClassSwapper（400 × 30） |
| `info.header.button` | 16 | nib:InformationViewViewController/NSButton（16×16，距右 8，y=7） |
| `info.header.button_inset` | 8 | 同上 |
| `info.search_bar.height` | 30 | nib:SQLEditorModule_ObjectList/搜索栏（251 × 30），标识符页（M3） |
| `info.search_field.height` | 22 | nib:SQLEditorModule_ObjectList/NSSearchField（235 × 22） |

## 7. 表单与对话框

| token | 值 | 来源 |
| --- | --- | --- |
| `form.margin` | 20 | nib:ConnectionFormGeneralModule_mysql/NSStackView（x=20） |
| `form.row.height` | 24 | nib:ConnectionFormGeneralModule_mysql/行（高 24） |
| `form.row.gap` | 8 | nib:ConnectionFormGeneralModule_mysql/行（相邻行 y 相差 32） |
| `form.row.compact_height` | 22 | nib:ConnectionFormAdvancedModule_mysql/行（高 22） |
| `form.row.compact_gap` | 8 | nib:ConnectionFormAdvancedModule_mysql/行（相邻行 y 相差 30） |
| `form.label.height` | 16 | nib:ConnectionFormGeneralModule_mysql/标签（高 16，y=4） |
| `form.label_gap` | 6 | nib:ConnectionFormGeneralModule_mysql（标签右边缘 610，输入框 x=616） |
| `form.field.width` | 300 | nib:ConnectionFormGeneralModule_mysql/NSTextField（宽 300） |
| `form.field.width_short` | 80 | nib:ConnectionFormGeneralModule_mysql/端口（宽 80） |
| `form.field.width_wide` | 692 | nib:ConnectionFormSSLModule/证书路径（宽 692） |
| `form.popup.height` | 20 | nib:ConnectionFormGeneralModule_mysql/NSPopUpButton（高 20，y=2） |
| `form.popup.width` | 300 | 同上 |
| `form.popup.width_medium` | 280 | nib:ConnectionFormAdvancedModule_mysql/NSPopUpButton（宽 280） |
| `form.popup.width_short` | 196 | nib:ConnectionFormSSHModule/验证方法（宽 196） |
| `form.checkbox.height` | 16 | nib:ConnectionFormAdvancedModule_mysql/NSButton（高 16） |
| `form.note.height` | 14 | nib:ConnectionFormGeneralModule_mysql/备注（11pt，高 14） |
| `form.list.header_height` | 23 | nib:ConnectionFormCustomDbListModule/NSTableHeaderView（高 23） |
| `form.list.row_height` | 17 | nib:ConnectionFormCustomDbListModule/NSTableCellView（高 17） |
| `form.list.button` | 24 × 22 | nib:ConnectionFormCustomDbListModule/加减按钮 |
| `button.height` | 24 | nib:ConnectionFormPopoverWindowController/“Copy to Clipboard”（134 × 24，含边框）；macOS 26 控件尺寸可能变化，待 AX |
| `conn_type.window` | 925 × 365 | nib:ConnectionFormConnTypeSelectionModule/NSSplitView |
| `conn_type.sidebar_width` | 317 | 同上，第 1 栏 |
| `conn_type.header_height` | 40 | nib:ConnectionFormConnTypeSelectionModule/标题行（高 40） |
| `conn_type.search_row_height` | 36 | nib:ConnectionFormConnTypeSelectionModule/搜索行（高 36） |
| `conn_type.search_width` | 200 | nib:ConnectionFormConnTypeSelectionModule/NSSearchField（200 × 22） |
| `conn_type.footer_height` | 45 | nib:ConnectionFormConnTypeSelectionModule/底部栏（高 45） |

## 7.1 偏好设置

| token | 值 | 来源 |
| --- | --- | --- |
| `preferences.width` | 640 | nib:PreferencesWindowController/NSWindowRect |
| `preferences.height` | 480 | 同上 |
| `preferences.nav_width` | 160 | 暂定，待 AX（左侧分类列表；nib 用自动布局，没有帧） |

## 7.2 命令面板

| token | 值 | 来源 |
| --- | --- | --- |
| `palette.width` | 560 | 暂定：阶段 2 命令面板模态宽度，容纳命令标题、ID、目标标签与快捷键 |
| `palette.max_list_height` | 320 | 暂定：阶段 2 命令面板列表最大高度，在最小窗口高度（500pt）内留出上下边距 |
| `palette.id_max_width` | 170 | 暂定：阶段 2 命令面板行内次要信息（命令 ID）最大宽度，超长单行省略 |

## 8. 颜色

Navicat 的 nib 中几乎所有颜色都是 AppKit 语义色。在 718 个 nib 中，`textBackgroundColor`、`controlTextColor`、`controlColor`、`labelColor` 各出现两千多次，`gridColor`、`separatorColor` 出现数百次。所以 naviduck 的颜色 token 直接对应语义色，取值为本机 macOS 26.6 上的实测结果，格式为 `#RRGGBBAA`。

| token | AppKit 来源 | 浅色 | 深色 |
| --- | --- | --- | --- |
| `color.window_bg` | appkit:windowBackgroundColor | `#ffffffff` | `#1e1e1eff` |
| `color.control_bg` | appkit:controlBackgroundColor | `#ffffffff` | `#1e1e1eff` |
| `color.text_bg` | appkit:textBackgroundColor | `#ffffffff` | `#1e1e1eff` |
| `color.under_page_bg` | appkit:underPageBackgroundColor | `#969696e5` | `#282828ff` |
| `color.control` | appkit:controlColor | `#ffffffff` | `#ffffff3f` |
| `color.label` | appkit:labelColor | `#000000d8` | `#ffffffd8` |
| `color.label_secondary` | appkit:secondaryLabelColor | `#0000007f` | `#ffffff8c` |
| `color.label_tertiary` | appkit:tertiaryLabelColor | `#00000042` | `#ffffff3f` |
| `color.label_quaternary` | appkit:quaternaryLabelColor | `#00000019` | `#ffffff19` |
| `color.text` | appkit:textColor | `#000000ff` | `#ffffffff` |
| `color.control_text` | appkit:controlTextColor | `#000000d8` | `#ffffffd8` |
| `color.disabled_text` | appkit:disabledControlTextColor | `#0000003f` | `#ffffff3f` |
| `color.placeholder` | appkit:placeholderTextColor | `#0000007f` | `#ffffff8c` |
| `color.header_text` | appkit:headerTextColor | `#000000d8` | `#ffffffff` |
| `color.separator` | appkit:separatorColor | `#00000019` | `#ffffff19` |
| `color.grid` | appkit:gridColor | `#e6e6e6ff` | `#1a1a1aff` |
| `color.row_alt` | appkit:alternatingContentBackgroundColors[1] | `#f4f5f5ff` | `#ffffff0c` |
| `color.accent` | appkit:controlAccentColor | `#007affff` | `#007affff` |
| `color.selection` | appkit:selectedContentBackgroundColor | `#0064e1ff` | `#0059d1ff` |
| `color.selection_inactive` | appkit:unemphasizedSelectedContentBackgroundColor | `#dcdcdcff` | `#464646ff` |
| `color.selection_text` | appkit:alternateSelectedControlTextColor | `#ffffffff` | `#ffffffff` |
| `color.text_selection` | 暂定。要比选中行 `#d4e4f7` / `#243e5c` 更饱和，否则编辑格里的文字选区看不清。写在 `selection.background` | `#4c8fe6ff` | `#8ebfffff` |
| `color.focus_ring` | appkit:keyboardFocusIndicatorColor | `#0067f47f` | `#1aa9ff7f` |
| `color.link` | appkit:linkColor | `#0068daff` | `#419cffff` |
| `color.find_highlight` | appkit:findHighlightColor | `#ffff00ff` | `#ffff00ff` |
| `color.fill` | appkit:systemFill | `#00000019` | `#ffffff19` |
| `color.fill_secondary` | appkit:secondarySystemFill | `#00000014` | `#ffffff14` |
| `color.fill_tertiary` | appkit:tertiarySystemFill | `#0000000c` | `#ffffff0c` |
| `color.danger` | appkit:systemRed | `#ff383cff` | `#ff4245ff` |
| `color.warning` | appkit:systemOrange | `#ff8d28ff` | `#ff9230ff` |
| `color.success` | appkit:systemGreen | `#34c759ff` | `#30d158ff` |
| `color.info` | appkit:systemBlue | `#0088ffff` | `#0091ffff` |
| `color.gray` | appkit:systemGray | `#8e8e93ff` | `#98989dff` |

结果网格的修改标记不是 AppKit 语义色，先用暂定值，待与 Navicat 并排实测后替换：

| token | 来源 | 浅色 | 深色 |
| --- | --- | --- | --- |
| `color.grid_edited` | 暂定，待实测（已修改、未提交的单元格） | `#fff3c4ff` | `#5c4b1aff` |
| `color.grid_deleted` | 暂定，待实测（待删除的行） | `#ffd9d9ff` | `#5c2424ff` |
| `color.grid_inserted` | 深色截图里的新增行，暂定 | `#f0ddf6ff` | `#4a2960ff` |
| `color.grid_line` | 深色截图里的列分割线，暂定；`themes/navicat.json` 的 `table.row.border` 用同一色 | `#c8c8c8ff` | `#3a3a3aff` |
| `table.hover.background` | 暂定。gpui-kit 默认浅色是 `#f5f5f5`，盖在它自己的隔行色 `#fafafa` 上。网格整行用这个悬停色，包括最后一列右边的空白 | `#e6e6e8ff` | `#333333ff` |
| `color.grid_row_selected` | 暂定。要比白底和交替底纹 `#f4f5f5` 都更显眼，所以用浅蓝，不用悬停灰 | `#d4e4f7ff` | `#243e5cff` |
| `color.chrome_active` | 深色截图里选中的选项卡和表查看器工具栏按钮，暂定；`tab.active.background` 用同一色。深色 `table.head.background` 为 `#2b2b2bff`，浅色为 `#f6f6f6ff` | `#d5e0eeff` | `#546886ff` |
| `color.icon_blue` | 工具栏和导航图标，暂定 | `#007affff` | `#5eb0f6ff` |
| `color.icon_green` | 同上 | `#248a3dff` | `#62c07aff` |
| `color.icon_orange` | 同上 | `#e07a00ff` | `#f0a04bff` |
| `color.icon_purple` | 同上 | `#8944abff` | `#c792eaff` |
| `color.icon_yellow` | 同上 | `#c4920aff` | `#e6c15aff` |
| `color.icon_teal` | 同上 | `#0e8a80ff` | `#4ecdc4ff` |
| `color.find_highlight` | `findHighlightColor`（即 systemYellow，管理连接窗口等处的搜索高亮，文字固定用黑色） | `#ffcc00ff` | `#ffd60aff` |

SQL 编辑器（DDL 页、DDL 选项卡，以及 M3 的查询编辑器）的底色、文字、当前行、行号分别取 `color.control_bg`、`color.label`、`color.fill_tertiary`、`color.label_tertiary`，写在 `themes/navicat.json` 的 `highlight` 中；浅深色语法配色已按 Navicat 17 并排实测对齐（注释灰 `#808080`/`#9D9D9D`、字符串红 `#C41A16`/`#F28B82`、数字绿 `#1C7D43`/`#81C995`、关键字蓝 `#0433ff`/`#87B1F6`）。

连接颜色（F-CONN-014）的候选色板使用 systemRed、systemOrange、systemYellow、systemGreen、systemBlue、systemPurple、systemGray，取值见 `reference/colors.json`，具体列表在 M1 连接规格中确认。

## 9. 待 AX 实测的项目

以下 token 目前是估计值，对应里程碑验收前必须替换成 AX 实测值。运行方法：给终端授予辅助功能权限，打开 Navicat 并把主窗口调整到 1240 × 800，然后执行 `swift tools/ax-dump.swift`。

- `toolbar.*`：主工具栏高度、图标尺寸、按钮最小宽度和间距（M1）。
- `navigator.row.*`：导航树行高、缩进、图标尺寸（M1）。
- `tab.min_width`、`object_toolbar.height`、`list.row.height`（M2）。
- `editor.font_size`、`explain.node`、`explain.node_gap`（M3）：字号和计划图节点尺寸靠截图并排目测，AX 量不到。
- `button.height`：macOS 26 上按钮的实际高度（M1）。
- 连接表单窗口的整体尺寸和标签页切换控件（M1）：这部分由代码动态生成，nib 里没有。

### M4 表设计器重新对齐

`designer::HEADER_HEIGHT` 为 Navicat `TableDesignFieldModule_mysql` / `TableDesignFieldsModule_sqlite` 的 `NSTableHeaderView` 23pt。属性区控件复用 `form` 的 300pt 宽、22pt 行高、8pt 间距。`designer` 的 24pt 编辑行高，160/130/80/75/220pt 字段列宽，200pt 属性区默认高度及 110/100pt 区域最小高度为暂定值，用于容纳输入框和可滚动布局，未标为 AX 实测。

### M6 导入导出弹窗与日志区

- `transfer::RUN_SQL_WIDTH` / `RUN_SQL_HEIGHT`：`640 × 480` pt，源自 `nib:ExecuteSQLFileWindowController/NSWindowRect`。
- `transfer::DUMP_SQL_WIDTH` / `DUMP_SQL_HEIGHT`：`655 × 480` pt，源自 `nib:DumpSQLFileWindowController/NSWindowRect`。
- `transfer::EXPORT_CONN_WIDTH` / `EXPORT_CONN_HEIGHT`：`480 × 422` pt，源自 `nib:ExportConnectionWindowController/NSWindowRect`。
- `transfer::IMPORT_CONN_WIDTH` / `IMPORT_CONN_HEIGHT`：`540 × 440` pt，暂定（连接导入预览与守卫弹窗，待并排目测 / AX 实测）。
- `transfer::IMPORT_CONFLICT_WIDTH` / `IMPORT_CONFLICT_HEIGHT`：`480 × 117` pt，源自 `nib:ImportConnectionAskReplaceWindowController/NSWindowRect`。
- `transfer::EXPORT_RESULT_WIDTH` / `EXPORT_RESULT_HEIGHT`：`540 × 430` pt，暂定（紧凑型结果集导出弹窗，待并排目测 / AX 实测）。
- `transfer::LOG_VIEW_HEIGHT`：`240` pt，源自 `nib:ExportWizardExecuteLogModule` / `ImportWizardStartImportModule`（241/242 pt）。
- `transfer::LIST_BOX_HEIGHT`：`210` pt，暂定（导出/导入连接勾选列表滚动区高度）。
- `transfer::FOOTER_HEIGHT`：`52` pt，暂定（对齐向导与执行弹窗底栏高度）。
- `transfer::EXPORT_WIZARD_WIDTH` / `EXPORT_WIZARD_HEIGHT`：`720 × 620` pt，源自 `nib:ExportWizardWindowController/NSWindowRect`。
- `transfer::IMPORT_WIZARD_WIDTH` / `IMPORT_WIZARD_HEIGHT`：`754 × 506` pt，源自 `nib:ImportWizardWindowController/NSWindowRect`。
- `transfer::IMPORT_MODE_ADV_WIDTH` / `IMPORT_MODE_ADV_HEIGHT`：`441 × 222` pt，源自 `nib:ImportWizardImportModeModule/NSWindowRect`。
- `transfer::WIZARD_MARGIN`（`48` pt）、`transfer::WIZARD_STEP_NAV_WIDTH`（`180` pt）、`transfer::EXPORT_WIZARD_BODY_HEIGHT`（`430` pt）、`transfer::IMPORT_WIZARD_BODY_HEIGHT`（`340` pt）、`transfer::PREVIEW_HEIGHT`（`150` pt）、`transfer::RULER_HEIGHT`（`54` pt）、`transfer::MAPPING_TABLE_HEIGHT`（`190` pt）：暂定（五步导出与八步导入向导表单/标尺/预览区高度及窄窗口夹紧边距，待并排目测 / AX 实测）。

### M5 插件管理与授权弹窗

- `plugin::AUTH_DIALOG_WIDTH`（`500` pt）、`plugin::AUTH_LIST_MAX_HEIGHT`（`280` pt）：暂定（插件双重能力授权对话框宽度及滚动权限列表最大高度，待并排目测 / AX 实测）。

### M7 模型与 ER 图画布（切片 0–1 登记）

`tokens::diagram` 与 `tokens::model` 的以下数值按 [70-models-er.md](70-models-er.md) 第 16 节写入；标注「暂定」的待切片 1 / 4 视觉验收并排目测后校准：

- `diagram::GRID_SIZE`（`10` pt）、`diagram::NODE_WIDTH`（`180` pt）、`diagram::NODE_MIN_WIDTH`（`100` pt）、`diagram::NODE_MIN_HEIGHT`（`42` pt）、`diagram::NODE_HEADER_HEIGHT`（`24` pt）、`diagram::NODE_ROW_HEIGHT`（`18` pt）、`diagram::CONNECTOR_WIDTH`（`1` pt）、`diagram::HANDLE_SIZE`（`6` pt）、`diagram::OVERVIEW_ZOOM_BAR_HEIGHT`（`28` pt）：暂定（表卡尺寸、手柄、行高、网格步长、缩放条与连线宽度）。
- `diagram::PAGE_A4_WIDTH` / `diagram::PAGE_A4_HEIGHT`（`595 × 842` pt）、`PAGE_LETTER_*`（`612 × 792` pt）、`PAGE_A3_*`（`842 × 1191` pt）、`PAGE_A5_*`（`420 × 595` pt）：常用纵向纸张（pt）。导出始终白底、默认黑字，不随浅深色外观变化。
- `model::WORKSPACE_TOPBAR_HEIGHT`（`32` pt）、`WORKSPACE_SEARCH_WIDTH`（`200` pt）、`WORKSPACE_TOOL_BUTTON`（`20` pt）、`WORKSPACE_LIST_HEADER_HEIGHT`（`28` pt）、`WORKSPACE_LIST_ROW_HEIGHT`（`19` pt）：源自 `nib:ModelWorkspaceDesignViewController`。
- `model::WORKSPACE_ICON_TILE_WIDTH` / `HEIGHT`（`128 × 96` pt）：暂定（工作区图标视图缩略卡片尺寸）。
- `model::MODEL_PANE_WIDTH`（`150` pt）、`PROPERTY_PANE_WIDTH`（`213` pt）：源自 `nib:ModelWorkspaceModelDesignViewController`。
- `model::SEARCH_BAR_HEIGHT`（`28` pt）、`SEARCH_FIELD_HEIGHT`（`24` pt）：源自 `nib:ModelAdvancedSearchBar`。
- `model::DIAGRAM_SIDEBAR_WIDTH`（`163` pt）、`DIAGRAM_PROPERTY_WIDTH`（`289` pt）、`DIAGRAM_OVERVIEW_HEIGHT`（`244` pt）、`DIAGRAM_TOOLBAR_HEIGHT`（`66` pt）、`DIAGRAM_OBJECT_PALETTE`（`134 × 92` pt，按钮 `32` pt）、`DIAGRAM_SHAPE_PALETTE`（`142 × 271` pt）：源自 `nib:ModelWorkspaceDiagramDesignViewController`。
- `model::AUTO_LAYOUT_WIDTH` / `HEIGHT`（`500 × 220` pt）：源自 `nib:ModelAutoLayoutPanel`。
- `model::NEW_MODEL_WIDTH` / `HEIGHT`（`659 × 483` pt）：源自 `nib:ModelLevelSelectScreen`。
- `model::NEW_DATABASE_MODEL_WIDTH` / `HEIGHT`（`415 × 240` pt）：源自 `nib:ModelDatabaseSelectScreen`。
- `model::IMPORT_WIDTH` / `HEIGHT`（`800 × 600` pt）：源自 `nib:ModelImportWindowController/NSWindowRect`。
- `model::WIZARD_HEADER_HEIGHT`（`72` pt）、`WIZARD_FOOTER_HEIGHT`（`63` pt）：源自 `nib:ModelImportWindowController/header` 与 `nib:ModelSynchronizationWindowController`。
- `model::IMPORT_TREE_HEADER_HEIGHT`（`28` pt）、`IMPORT_TREE_ROW_HEIGHT`（`18` pt）：源自 `nib:ModelImportObjectSelectionModule/NAVOutlineView`。
- `model::IMPORT_BODY_HEIGHT`（`360` pt）、`IMPORT_TREE_HEIGHT`（`280` pt）：暂定（逆向向导滚动区高度）。
- `model::CONVERT_WIDTH` / `HEIGHT`（`1020 × 615` pt）：源自 `nib:ModelConvertGeneralModule` 根视图（窗口壳暂定）。
- `model::EXPORT_WIDTH` / `HEIGHT`（`579 × 453` pt）：源自 `nib:ModelExportWindowController/NSWindowRect`。
- `model::SYNC_WIDTH` / `HEIGHT`（`816 × 690` pt）：源自 `nib:ModelSynchronizationWindowController/NSWindowRect`。
- `model::COMPARE_ROW_HEIGHT`（`32` pt）：源自 `nib:ModelSynchronizationCompareModule/NAVOutlineView`（rowH 32）。
- `model::CONVERT_BODY_HEIGHT`（`420` pt）、`EXPORT_BODY_HEIGHT`（`290` pt）、`SYNC_BODY_HEIGHT`（`460` pt）、`SYNC_DDL_HEIGHT`（`170` pt）、`SYNC_OPTIONS_WIDTH`（`520` pt）：暂定（模型转换、导出 SQL、同步/比较向导内部滚动区与比较选项弹窗尺寸）。
- `model::EXPORT_PROGRESS_WIDTH`（`420` pt）、`model::PRESENTATION_BAR_INSET`（`16` pt）：暂定（图表导出进度弹窗宽度与全屏预览浮动退出提示条边距）。
- `dictionary::DESIGN_WIDTH` / `DESIGN_HEIGHT`（`616 × 699` pt）、`dictionary::TOPBAR_HEIGHT`（`34` pt）、`dictionary::GENERATE_WIDTH`（`78` pt）：源自 `nib:ModelWorkspaceDataDictionaryDesignViewController`。
- `dictionary::TEMPLATE_CARD_WIDTH`（`165` pt）：源自 `nib:DataDictionaryLayoutSelectionModule/NSCollectionViewFlowLayout`。
- `dictionary::TEMPLATE_CARD_HEIGHT`（`210` pt）、`dictionary::PREVIEW_HEIGHT`（`128` pt）、`dictionary::DIALOG_WIDTH`（`560` pt）、`dictionary::OBJECT_LIST_HEIGHT`（`240` pt）：暂定（数据字典模板卡片高度、缩略预览区、生成弹窗宽度与对象勾选滚动区高度）。
- `er::TOOLBAR_HEIGHT`（`32` pt）：源自 `nib:ERDiagramViewController/NSClassSwapper`。
- `er::SQL_PREVIEW_HEIGHT`（`120` pt）：暂定（ER 图表新建/删除外键确认弹窗 SQL 预览高度）。

- 画布颜色取主题 `palette(cx)`（网格 `color.grid`、页面边框 `color.separator`、选中 `color.accent`、文字 `color.label` / `label_secondary`），不新增颜色 token。

### M8 数据传输、同步与数据字典（规格预登记，代码批次写入）

以下 token 按 [80-data-transfer-sync.md](80-data-transfer-sync.md) §8.1 与 [81-data-dictionary.md](81-data-dictionary.md) §6.2 在代码实施批次写入 `tokens.rs`；标注「暂定」的待对应批次并排目测 / AX 实测后校准。`Pt(n).rems()` 基准 13：

- `transfer::SYNC_WINDOW_WIDTH` / `SYNC_WINDOW_HEIGHT`（`816` / `690`）：`nib:DataTransferWindowController`、`DataSynchronizationWindowController`、`StructureSynchronizationWindowController`、`DataDictionaryWindowController` `/NSWindowRect`（四个窗口共用）。
- `transfer::TRANSFER_MIN_WIDTH` / `TRANSFER_MIN_HEIGHT`（`655` / `492`）：`nib:DataTransferWindowController/NSMinSize` `{655,492}`（数据传输与数据字典共用最小窗口尺寸）。
- `transfer::DATA_SYNC_MIN_WIDTH` / `DATA_SYNC_MIN_HEIGHT`（`700` / `632`）：`nib:DataSynchronizationWindowController/NSMinSize`。
- `transfer::STRUCTURE_SYNC_MIN_WIDTH` / `STRUCTURE_SYNC_MIN_HEIGHT`（`655` / `593`）：`nib:StructureSynchronizationWindowController/NSMinSize`。
- `transfer::WINDOW_HEADER_HEIGHT`（`72`）：`nib:*WindowController` 顶部横幅 `NSCustomView {0,618},{816,72}`。
- `transfer::WINDOW_FOOTER_HEIGHT`（`64`）：`nib:*WindowController` 底部操作栏高度（`64 + 554 + 72 = 690`，与内容区 `NSCustomView {0,64},{816,554}` 和顶部 `72` 精确吻合）。
- `transfer::NAV_BUTTON_WIDTH` / `NAV_BUTTON_HEIGHT`（`90` / `32`）：`nib:DataTransferWindowController` `Back`/`Next` `{90,32}`。
- `transfer::OPTION_BUTTON_WIDTH`（`72`）：`nib:DataSynchronizationWindowController` `Options` 按钮宽 `{72,24}`（高度随按钮 token）。
- `transfer::SWAP_BUTTON_SIZE`（`36`）：`nib:SynchronizationGeneralModule` 与 `DataTransferGeneralModule` 交换按钮 `{36,36}`。
- `transfer::TRANSFER_OPTION_WIDTH` / `TRANSFER_OPTION_HEIGHT`（`600` / `600`）：`nib:DataTransferOptionModule/NSWindowRect`。
- `transfer::DATA_SYNC_OPTION_WIDTH` / `DATA_SYNC_OPTION_HEIGHT`（`544` / `165`）：`nib:DataSynchronizationOptionModule/NSWindowRect`。
- `transfer::STRUCTURE_OPTION_WIDTH` / `STRUCTURE_OPTION_HEIGHT`（`660` / `590`）：`nib:StructureSynchronizationOptionModule/NSWindowRect`。
- `transfer::DATA_SYNC_DEPLOY_OPTION_WIDTH` / `DATA_SYNC_DEPLOY_OPTION_HEIGHT`（`544` / `181`）：`nib:DataSynchronizationDeploymentOptionModule/NSWindowRect`。
- `transfer::STRUCTURE_DEPLOY_OPTION_WIDTH` / `STRUCTURE_DEPLOY_OPTION_HEIGHT`（`544` / `145`）：`nib:StructureSynchronizationDeploymentOptionModule/NSWindowRect`。
- `transfer::RECORDSET_GEN_WIDTH` / `RECORDSET_GEN_HEIGHT`（`474` / `211`）：`nib:DataTransferRecordsetGenerator/NSWindowRect`。
- `transfer::SQL_PREVIEW_DIALOG_WIDTH` / `SQL_PREVIEW_DIALOG_HEIGHT`（`600` / `400`）：`nib:DataTransferSQLPreviewDialog/NSWindowRect`。
- `transfer::SCRIPT_EDIT_WIDTH` / `SCRIPT_EDIT_HEIGHT`（`754` / `561`）：`nib:SynchronizationSQLEditingPanel/NSWindowRect`。
- `transfer::COMPARE_PROGRESS_WIDTH` / `COMPARE_PROGRESS_HEIGHT`（`480` / `177`）：`nib:SynchronizationCompareProgressWindowController/NSWindowRect`。
- `transfer::COMPARE_PROGRESS_BAR_HEIGHT`（`20`）：`nib:SynchronizationCompareProgressWindowController/NSProgressIndicator {440,20}` 高度。
- `transfer::DEPLOY_PANEL_BAR_HEIGHT`（`39`）：`nib:SynchronizationDeploymentScriptModule` 顶部工具栏 `{0,366},{539,39}` 高度。
- `transfer::MAPPING_EDIT_WIDTH` / `MAPPING_EDIT_HEIGHT`（`560` / `420`）：暂定（数据同步键映射子弹窗尺寸，待并排目测）。
- `transfer::FIELD_MAPPING_WIDTH` / `FIELD_MAPPING_HEIGHT`（`560` / `480`）：暂定（数据同步字段映射子弹窗尺寸，待并排目测）。
- `transfer::ASSISTANT_VIEWER_WIDTH` / `ASSISTANT_VIEWER_HEIGHT`（`640` / `480`）：暂定（数据同步辅助查看器子弹窗尺寸，待并排目测）。
- `transfer::DDL_DIFF_HEIGHT`（`200`）：暂定（结构同步并排 DDL 比较区高度基准，待并排目测）。
- `transfer::DIFF_LINE_NUMBER_WIDTH`（`40`）：暂定（结构同步 DDL 比较行号列宽）。
- `transfer::TREE_SUB_INDENT`（`20`）：`nib:StructureSynchronizationOptionModule` 表子项 x=`188` 相对一级 x=`168` 缩进 `20pt`。
- `dictionary::LAYOUT_NAV_HEIGHT`（`48`）：`nib:DataDictionaryLayoutTemplateModule` 顶部分段栏 `{0,519},{879,48}` 高度。
- `dictionary::LAYOUT_PREVIEW_WIDTH`（`397`）：`nib:DataDictionaryLayoutTemplateModule` 左侧预览分栏宽度 `397`。
- `dictionary::OBJECT_SEARCH_BAR_HEIGHT`（`32`）：`nib:DataDictionaryObjectSelectionModule` 左下搜索工具栏高度 `32`。
- `dictionary::SEARCH_INPUT_HEIGHT`（`22`）：`nib:DataDictionaryObjectSelectionModule/NSSearchField` `{351,22}` 高度。
- `dictionary::PREVIEW_MIN_WIDTH`（`280`）：暂定（步骤 4 纯 GPUI 纸张样张最小宽度基准，待并排目测）。
- `dictionary::RESULT_STATUS_CARD_WIDTH`（`280`）：暂定（生成中状态卡片宽度基准，nib 卡片宽 `240`，为容纳时间文本暂定 `280`）。

M8 复用既有 token（不重复登记）：`transfer::LOG_VIEW_HEIGHT`（`240`）、`transfer::PREVIEW_HEIGHT`（`150`）、`transfer::IMPORT_CONFLICT_WIDTH`（`480`）、`list::ROW_HEIGHT`、`model::COMPARE_ROW_HEIGHT`（`32`）、`font::SIZE_SMALL`、`dictionary::TEMPLATE_CARD_WIDTH`（`165`）/`TEMPLATE_CARD_HEIGHT`（`210`）/`PREVIEW_HEIGHT`（`128`）。M8 差异高亮与状态色不新增颜色 token，统一取 `palette(cx)`（`grid_inserted`、`grid_deleted`、`grid_edited`、`danger`、`success`、`accent`、`separator`、`label` 等）。

### M9 备份、自动运行与数据生成（规格预登记，代码批次写入）

以下 token 按 [90-backup-automation.md](90-backup-automation.md) §7.1 与 [91-data-generation.md](91-data-generation.md) §4 在代码实施批次写入 `tokens.rs`；标注「暂定」的待对应批次并排目测 / AX 实测后校准。`Pt(n).rems()` 基准 13：

- `automation::BACKUP_WIDTH` / `automation::BACKUP_HEIGHT`（`754` / `561`）：`nib:BackupWindowController/NSWindowRect` 与 `RestoreWindowController/NSWindowRect`（备份窗口与还原窗口共用）。
- `automation::BACKUP_MIN_WIDTH` / `automation::BACKUP_MIN_HEIGHT`（`600` / `460`）：暂定（备份与还原窗口最小尺寸，防窄窗截断底部按钮栏）。
- `automation::BACKUP_FOOTER_HEIGHT`（`64`）：`nib:BackupWindowController` 底部操作栏高度（内容区自 `y=64` 起）。
- `automation::PARAM_WIDTH` / `automation::PARAM_HEIGHT`（`662` / `455`）：`nib:AutomationParamWindowController/NSWindowRect`（批处理参数与邮件通知弹窗）。
- `automation::PARAM_FOOTER_HEIGHT`（`56`）：`nib:AutomationParamWindowController` 底部栏高度 `{662, 56}`。
- `automation::SCHEDULE_WIDTH` / `automation::SCHEDULE_HEIGHT`（`297` / `244`）：`nib:ScheduleSetupWindowController/NSWindowRect`。
- `automation::SCHEDULE_MIN_WIDTH` / `automation::SCHEDULE_MIN_HEIGHT`（`213` / `139`）：`nib:ScheduleSetupWindowController/NSMinSize`。
- `automation::DESIGN_TOP_HEIGHT`（`224`）：`nib:AutomationDesignGeneralModule` 顶部已选任务表高度 `{826, 224}`。
- `automation::DESIGN_CAT_WIDTH`（`175`）：`nib:AutomationDesignGeneralModule` 下方左栏分类树宽度 `175`。
- `automation::DESIGN_DETAIL_WIDTH`（`264`）：`nib:AutomationDesignGeneralModule` 下方中栏摘要宽度 `264`。
- `automation::EXTRACT_WIDTH` / `automation::EXTRACT_HEIGHT`（`560` / `440`）：暂定（提取 SQL 离线对话框尺寸，待并排目测）。
- `automation::DATAGEN_MIN_WIDTH` / `automation::DATAGEN_MIN_HEIGHT`（`655` / `532`）：`nib:DataGenerationWindowController/NSMinSize`。
- `automation::DATAGEN_OPTION_WIDTH` / `automation::DATAGEN_OPTION_HEIGHT`（`590` / `600`）：`nib:DataGenerationOptionModule/NSWindowRect`。
- `automation::DATAGEN_ORDER_WIDTH` / `automation::DATAGEN_ORDER_HEIGHT`（`480` / `270`）：`nib:DataGenerationTableGenerateOrderModule/NSWindowRect`。
- `automation::DATAGEN_OBJECT_TREE_WIDTH`（`320`）：暂定（数据生成步骤 2 左侧对象树分栏宽度，待并排目测）。

M9 复用既有 token（不重复登记）：`transfer::SYNC_WINDOW_WIDTH/HEIGHT`（`816×690`，数据生成主窗口）、`transfer::WINDOW_HEADER_HEIGHT`（`72`）、`transfer::WINDOW_FOOTER_HEIGHT`（`64`）、`transfer::NAV_BUTTON_WIDTH/HEIGHT`（`90×32`）、`transfer::SQL_PREVIEW_DIALOG_WIDTH/HEIGHT`（`600×400`）、`transfer::LOG_VIEW_HEIGHT`（`240`）、`form::*`、`list::ROW_HEIGHT`、`palette(cx)` 语义色。

### M11 AI 助手（规格预登记，代码批次写入）

以下 token 按 [110-ai-assistant.md](110-ai-assistant.md) §7.1 在代码实施批次写入 `tokens.rs`；标注「暂定」的待对应批次并排目测 / AX 实测后校准。`Pt(n).rems()` 基准 13：

- `ai::HEADER_HEIGHT`（`51`）：`nib:AIAssistantModule` 顶部会话操作与搜索容器总高（收起搜索栏时复用 `info::HEADER_HEIGHT = 30`）。
- `ai::HEADER_ROW_HEIGHT`（`21`）：`nib:AIAssistantModule` 顶部主操作行 `{772, 21}`。
- `ai::ASSISTANT_PICKER_WIDTH`（`106`）：`nib:AIAssistantModule` 助手下拉 `{106, 21}`。
- `ai::SEARCH_SEGMENT_WIDTH`（`65`）：`nib:AIAssistantModule` 搜索上/下一处分段控件 `{65, 22}`。
- `ai::EMPTY_ICON_SIZE`（`65`）：`nib:AIAssistantModule` `OV_NoItem_AI` / `OV_NoItem_AI_2` `{65, 65}`。
- `ai::COMPOSER_HEIGHT`（`101`）：`nib:AIAssistantModule` 底部输入盒 `NSBox {772, 101}`。
- `ai::COMPOSER_MAX_HEIGHT`（`200`）：暂定（限制多行输入撑满信息窗格，留出消息阅读区）。
- `ai::ATTACHMENT_BAR_HEIGHT`（`26`）：`nib:AIAssistantModule` 附件芯片栏 `NSCollectionView {754, 26}`。
- `ai::COMPOSER_CONTROLS_HEIGHT`（`24`）：`nib:AIAssistantModule` 输入盒底部控制栏高 `24`。
- `ai::MANAGE_HEADER_HEIGHT`（`56`）：`nib:AIAssistantManageChatViewController` 顶部工具条高 `56`。
- `ai::MANAGE_ROW_HEIGHT`（`24`）：`nib:AIAssistantManageChatViewController` `NSTableCellView` 行高 `24`。
- `ai::ATTACH_SCHEMA_WIDTH` / `ai::ATTACH_SCHEMA_HEIGHT`（`400` / `600`）：`nib:AIAssistantAttachSchemaWindowController/NSWindowRect`（内容最小 `400×600`）。
- `ai::ATTACH_SCHEMA_ROW_HEIGHT`（`24`）：`nib:AIAssistantAttachSchemaGeneralModule/NSTableCellView` 行高 `24`。
- `ai::INSTRUCTIONS_WIDTH` / `ai::INSTRUCTIONS_HEIGHT`（`480` / `270`）：`nib:AIAssistantViewInstructionsWindowController/NSWindowRect`。
- `ai::MODEL_CHOOSER_WIDTH` / `ai::MODEL_CHOOSER_HEIGHT`（`480` / `360`）：`nib:PreferencesAIModuleModelChooserWindowController/NSWindowRect`。
- `ai::MODEL_CHOOSER_LIST_HEIGHT`（`250`）：`nib:PreferencesAIModuleModelChooserWindowController` 模型列表滚动高度 `250`。
- `ai::PREFS_LIST_WIDTH`（`150`）：暂定（在 `640×480` 偏好设置窗体右侧 `440pt` 可用宽度内布局左列表与右表单，原 nib 为 `200`）。
- `ai::PREFS_LIST_MIN_HEIGHT`（`240`）：暂定（偏好设置 AI 助手列表最小滚动高度）。
- `ai::PREFS_MAX_TOKENS_WIDTH`（`100`）：`nib:PreferencesAIModule` `Max Tokens:` 输入框宽 `100`。
- `ai::PREFS_INSTRUCTIONS_HEIGHT`（`71`）：`nib:PreferencesAIModule` `Instructions:` 多行文本框高 `71`。
- `ai::ASK_DIALOG_WIDTH` / `ai::ASK_DIALOG_HEIGHT`（`640` / `480`）：暂定（询问 AI / AI 修复查询 / SQL 转换与自定义处理面板尺寸，待并排目测）。

M11 复用既有 token（不重复登记）：`info::HEADER_HEIGHT`、`info::SEARCH_FIELD_HEIGHT`、`form::*`、`palette(cx)` 语义色。
