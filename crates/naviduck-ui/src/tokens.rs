//! Design tokens. Every value and its source is registered in docs/design/02-design-tokens.md.
//! This is the only place where measured Navicat values may appear (the gpui-kit guidelines allow
//! pixel values in the token definitions themselves).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, Pixels, Rems, Size, rgba, size};

/// rem base: the default macOS control font size, matching `theme.font_size`.
pub const BASE_PT: f32 = 13.;

/// A size recorded in macOS pt; the UI uses it via [`Pt::rems`] so it scales with the app zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt(pub f32);

impl Pt {
    pub const fn rems(self) -> Rems {
        Rems(self.0 / BASE_PT)
    }

    /// For APIs that only accept `Pixels` (window size, Dock size); converts with the current rem.
    pub fn to_pixels(self, rem_size: Pixels) -> Pixels {
        self.rems().to_pixels(rem_size)
    }

    pub fn value(self) -> f32 {
        self.0
    }
}

pub mod font {
    use super::Pt;
    pub const SIZE_BODY: Pt = Pt(13.);
    pub const SIZE_SMALL: Pt = Pt(11.);
    pub const LINE_BODY: Pt = Pt(16.);
    pub const LINE_SMALL: Pt = Pt(14.);
}

/// Built-in backup, restore, extract SQL, automation & data generation windows (90 §7.1).
pub mod automation {
    use super::Pt;
    // nib:BackupWindowController / RestoreWindowController
    pub const BACKUP_WIDTH: Pt = Pt(754.);
    pub const BACKUP_HEIGHT: Pt = Pt(561.);
    // Provisional minimum keeping bottom bar buttons unobscured
    pub const BACKUP_MIN_WIDTH: Pt = Pt(600.);
    pub const BACKUP_MIN_HEIGHT: Pt = Pt(460.);
    pub const BACKUP_FOOTER_HEIGHT: Pt = Pt(64.);
    // Provisional compact modal aligned with IMPORT_CONN_WIDTH style
    pub const EXTRACT_WIDTH: Pt = Pt(560.);
    pub const EXTRACT_HEIGHT: Pt = Pt(440.);
    pub const EXTRACT_MIN_WIDTH: Pt = Pt(480.);
    pub const EXTRACT_MIN_HEIGHT: Pt = Pt(380.);
    // Provisional form control sizing inside Backup / Restore modals
    pub const COMMENT_HEIGHT: Pt = Pt(140.);
    pub const PROFILE_LIST_MAX_HEIGHT: Pt = Pt(240.);
    // Data Generation (91-data-generation.md / 90-backup-automation.md §7.1)
    // nib:DataGenerationWindowController/NSMinSize
    pub const DATAGEN_MIN_WIDTH: Pt = Pt(655.);
    pub const DATAGEN_MIN_HEIGHT: Pt = Pt(532.);
    // nib:DataGenerationOptionModule/NSWindowRect
    pub const DATAGEN_OPTION_WIDTH: Pt = Pt(590.);
    pub const DATAGEN_OPTION_HEIGHT: Pt = Pt(600.);
    // nib:DataGenerationTableGenerateOrderModule/NSWindowRect
    pub const DATAGEN_ORDER_WIDTH: Pt = Pt(480.);
    pub const DATAGEN_ORDER_HEIGHT: Pt = Pt(270.);
    // Provisional object tree column width in Data Generation Step 2
    pub const DATAGEN_OBJECT_TREE_WIDTH: Pt = Pt(320.);
    // Batch Job Designer, Parameters & Email, and Schedule Setup (90-backup-automation.md §7.1)
    // nib:AutomationParamWindowController/NSWindowRect
    pub const PARAM_WIDTH: Pt = Pt(662.);
    pub const PARAM_HEIGHT: Pt = Pt(455.);
    pub const PARAM_FOOTER_HEIGHT: Pt = Pt(56.);
    // nib:ScheduleSetupWindowController/NSWindowRect & NSMinSize
    pub const SCHEDULE_WIDTH: Pt = Pt(297.);
    pub const SCHEDULE_HEIGHT: Pt = Pt(244.);
    pub const SCHEDULE_MIN_WIDTH: Pt = Pt(213.);
    pub const SCHEDULE_MIN_HEIGHT: Pt = Pt(139.);
    // nib:AutomationDesignGeneralModule
    pub const DESIGN_TOP_HEIGHT: Pt = Pt(224.);
    pub const DESIGN_CAT_WIDTH: Pt = Pt(175.);
    pub const DESIGN_DETAIL_WIDTH: Pt = Pt(264.);
}

/// AI Assistant pane, dialogs, and Preferences > AI layout (110-ai-assistant.md §7.1).
pub mod ai {
    use super::Pt;
    // nib:AIAssistantModule
    pub const HEADER_HEIGHT: Pt = Pt(51.);
    pub const HEADER_ROW_HEIGHT: Pt = Pt(21.);
    pub const ASSISTANT_PICKER_WIDTH: Pt = Pt(106.);
    pub const SEARCH_SEGMENT_WIDTH: Pt = Pt(65.);
    pub const EMPTY_ICON_SIZE: Pt = Pt(65.);
    pub const COMPOSER_HEIGHT: Pt = Pt(101.);
    // Provisional cap so multiline input leaves space for message history
    pub const COMPOSER_MAX_HEIGHT: Pt = Pt(200.);
    pub const ATTACHMENT_BAR_HEIGHT: Pt = Pt(26.);
    pub const COMPOSER_CONTROLS_HEIGHT: Pt = Pt(24.);
    // nib:AIAssistantManageChatViewController
    pub const MANAGE_HEADER_HEIGHT: Pt = Pt(56.);
    pub const MANAGE_ROW_HEIGHT: Pt = Pt(24.);
    // nib:AIAssistantAttachSchemaWindowController & GeneralModule
    pub const ATTACH_SCHEMA_WIDTH: Pt = Pt(400.);
    pub const ATTACH_SCHEMA_HEIGHT: Pt = Pt(600.);
    pub const ATTACH_SCHEMA_ROW_HEIGHT: Pt = Pt(24.);
    // nib:AIAssistantViewInstructionsWindowController
    pub const INSTRUCTIONS_WIDTH: Pt = Pt(480.);
    pub const INSTRUCTIONS_HEIGHT: Pt = Pt(270.);
    // nib:PreferencesAIModuleModelChooserWindowController
    pub const MODEL_CHOOSER_WIDTH: Pt = Pt(480.);
    pub const MODEL_CHOOSER_HEIGHT: Pt = Pt(360.);
    pub const MODEL_CHOOSER_LIST_HEIGHT: Pt = Pt(250.);
    // Provisional adaptation for Preferences 640x480 right scroll pane (440pt usable width)
    pub const PREFS_LIST_WIDTH: Pt = Pt(150.);
    pub const PREFS_LIST_MIN_HEIGHT: Pt = Pt(240.);
    // nib:PreferencesAIModule
    pub const PREFS_MAX_TOKENS_WIDTH: Pt = Pt(100.);
    pub const PREFS_INSTRUCTIONS_HEIGHT: Pt = Pt(71.);
    // Provisional Ask AI / Fix AI / Convert SQL modal sizing
    pub const ASK_DIALOG_WIDTH: Pt = Pt(640.);
    pub const ASK_DIALOG_HEIGHT: Pt = Pt(480.);
}

pub mod window {
    use super::Pt;
    pub const DEFAULT_WIDTH: Pt = Pt(1240.);
    pub const DEFAULT_HEIGHT: Pt = Pt(800.);
    // Provisional until measured with AX
    pub const MIN_WIDTH: Pt = Pt(800.);
    pub const MIN_HEIGHT: Pt = Pt(500.);
    /// Traffic-light area height, matching gpui-component `TitleBar`
    pub const TITLE_HEIGHT: Pt = Pt(28.);
}

pub mod menubar {
    use super::Pt;
    // Provisional platform adaptation: fits the Small AppMenuBar buttons.
    pub const HEIGHT: Pt = Pt(28.);
}

pub mod toolbar {
    use super::Pt;
    // ax: main window / AXToolbar (height 55)
    pub const HEIGHT: Pt = Pt(55.);
    pub const ITEM_ICON: Pt = Pt(24.);
    pub const ITEM_MIN_WIDTH: Pt = Pt(52.);
    pub const ITEM_GAP: Pt = Pt(8.);
    pub const INSET_X: Pt = Pt(12.);
}

pub mod pane {
    use super::Pt;
    pub const NAVIGATOR_WIDTH: Pt = Pt(240.);
    pub const OBJECT_WIDTH: Pt = Pt(734.);
    pub const INFO_WIDTH: Pt = Pt(264.);
    pub const DIVIDER: Pt = Pt(1.);
}

pub mod statusbar {
    use super::Pt;
    pub const HEIGHT: Pt = Pt(24.);
    pub const TEXT_INSET_X: Pt = Pt(18.);
}

pub mod navigator {
    use super::Pt;
    pub const FILTER_HEIGHT: Pt = Pt(34.);
    pub const FILTER_INSET_X: Pt = Pt(10.);
    pub const FILTER_SEARCH_HEIGHT: Pt = Pt(24.);
    pub const FILTER_ICON: Pt = Pt(16.);
    pub const FILTER_ICON_GAP: Pt = Pt(8.);
    // ax: main window / AXOutline / AXRow (height 22)
    pub const ROW_HEIGHT: Pt = Pt(22.);
    pub const ROW_INDENT: Pt = Pt(16.);
    pub const ROW_ICON: Pt = Pt(16.);
    pub const ROW_INSET_X: Pt = Pt(8.);
}

pub mod tabbar {
    use super::Pt;
    pub const HEIGHT: Pt = Pt(37.);
    pub const SEPARATOR: Pt = Pt(1.);
    // Provisional until measured with AX
    pub const TAB_MIN_WIDTH: Pt = Pt(120.);
}

pub mod list {
    use super::Pt;
    // ax: main window / objects tab / detail header (height 28)
    pub const HEADER_HEIGHT: Pt = Pt(28.);
    // Provisional until measured with AX
    pub const ROW_HEIGHT: Pt = Pt(22.);
    pub const NAME_COLUMN_WIDTH: Pt = Pt(220.);
    pub const DETAIL_COLUMN_WIDTH: Pt = Pt(130.);
}

pub mod object_toolbar {
    use super::Pt;
    // Provisional until measured with AX
    pub const HEIGHT: Pt = Pt(36.);
}

pub mod editor_tab {
    use super::Pt;
    // Provisional until measured with AX
    pub const TITLE_MAX_WIDTH: Pt = Pt(160.);
}

/// Table designer: nib header measurement; remaining geometry is provisional until AX comparison.
pub mod designer {
    use super::Pt;
    pub const HEADER_HEIGHT: Pt = Pt(23.);
    pub const ROW_HEIGHT: Pt = Pt(24.);
    pub const NAME_WIDTH: Pt = Pt(160.);
    pub const TYPE_WIDTH: Pt = Pt(130.);
    pub const ARG_WIDTH: Pt = Pt(80.);
    pub const FLAG_WIDTH: Pt = Pt(75.);
    pub const COMMENT_WIDTH: Pt = Pt(220.);
    pub const PROPERTY_HEIGHT: Pt = Pt(200.);
    pub const PROPERTY_MIN_HEIGHT: Pt = Pt(110.);
    pub const GRID_MIN_HEIGHT: Pt = Pt(100.);
}

pub mod grid {
    use super::Pt;
    pub const HEADER_HEIGHT: Pt = Pt(28.);
    /// Header height while the type line is shown (ax: main window / table viewer / header height 48).
    /// Body rows stay at `ROW_HEIGHT`.
    pub const TYPE_HEADER_HEIGHT: Pt = Pt(48.);
    /// Provisional. Line heights of the two header lines (name, then type) and the gap between
    /// the type glyph and its label; together they fit `TYPE_HEADER_HEIGHT`.
    pub const HEADER_NAME_LINE: Pt = Pt(15.);
    pub const HEADER_TYPE_LINE: Pt = Pt(13.);
    pub const HEADER_TYPE_GAP: Pt = Pt(3.);
    pub const ROW_NUMBER_WIDTH: Pt = Pt(20.);
    // ax: main window / table viewer / AXRow (height 22)
    pub const ROW_HEIGHT: Pt = Pt(22.);
    pub const COLUMN_WIDTH: Pt = Pt(140.);
    // nib:NAVDateTimePicker/NSWindowRect (317 × 247)
    pub const DATE_PICKER_WIDTH: Pt = Pt(317.);
}

pub mod viewer {
    use super::Pt;
    pub const BOTTOM_BAR_HEIGHT: Pt = Pt(28.);
    pub const BOTTOM_BUTTON_WIDTH: Pt = Pt(20.);
    pub const BOTTOM_BUTTON_HEIGHT: Pt = Pt(16.);
    pub const LIMIT_WIDTH: Pt = Pt(212.);
    pub const PAGER_WIDTH: Pt = Pt(86.);
    // Provisional until measured with AX
    pub const FILTER_HEIGHT: Pt = Pt(28.);
    pub const CELL_EDITOR_HEIGHT: Pt = Pt(120.);
}

/// Filter and sort pane (FilterAndSortManager.nib).
pub mod filter {
    use super::Pt;
    pub const SEGMENTED_WIDTH: Pt = Pt(115.);
    /// Provisional until measured with AX. Keeps a long rule list from covering the grid.
    pub const BUILDER_MAX_HEIGHT: Pt = Pt(160.);
}

pub mod info {
    use super::Pt;
    pub const HEADER_HEIGHT: Pt = Pt(30.);
    pub const HEADER_BUTTON: Pt = Pt(16.);
    pub const HEADER_BUTTON_INSET: Pt = Pt(8.);
    // Provisional until measured with AX
    pub const ROW_GAP: Pt = Pt(6.);
    pub const INSET: Pt = Pt(12.);
    /// Identifiers page search bar and field (SQLEditorModule_ObjectList)
    pub const SEARCH_BAR_HEIGHT: Pt = Pt(30.);
    pub const SEARCH_FIELD_HEIGHT: Pt = Pt(22.);
}

/// Find bar shared by the table viewer and the query editor.
pub mod find {
    use super::Pt;
    /// Mode chip. `Input::small` is `h_6` (1.5rem), which is 1.5 × `BASE_PT`.
    pub const CONTROL_HEIGHT: Pt = Pt(super::BASE_PT * 1.5);
}

/// Query editor (30-query-editor.md §12).
pub mod query {
    use super::Pt;
    pub const TOOLBAR_HEIGHT: Pt = Pt(30.);
    /// Provisional until compared side by side
    pub const EDITOR_FONT_SIZE: Pt = Pt(12.);
    pub const EDITOR_FONT_MIN: f32 = 8.;
    pub const EDITOR_FONT_MAX: f32 = 72.;
    /// Provisional: width of the connection, database and schema pickers
    pub const PICKER_WIDTH: Pt = Pt(120.);
    pub const BEAUTIFY_WIDTH: Pt = Pt(356.);
    pub const BEAUTIFY_HEIGHT: Pt = Pt(143.);
    pub const RECOVERY_WIDTH: Pt = Pt(870.);
    pub const RECOVERY_HEIGHT: Pt = Pt(600.);
    pub const PARAMS_WIDTH: Pt = Pt(400.);
    pub const PARAMS_HEIGHT: Pt = Pt(300.);
}

/// Query results (31-query-results.md §9).
pub mod builder {
    use super::Pt;
    pub const OBJECT_PANE_WIDTH: Pt = Pt(220.);
    pub const SQL_PANE_WIDTH: Pt = Pt(300.);
    pub const CRITERIA_HEIGHT: Pt = Pt(180.);
    pub const PANE_HEADER_HEIGHT: Pt = super::query::TOOLBAR_HEIGHT;
    pub const TAB_HEIGHT: Pt = super::result::TAB_HEIGHT;
    pub const CARD_WIDTH: Pt = super::diagram::NODE_WIDTH;
    pub const PREVIEW_SWITCH_HEIGHT: Pt = Pt(14.);
    pub const CRITERIA_ROW_HEIGHT: Pt = Pt(22.);
}

pub mod result {
    use super::Pt;
    pub const BOTTOM_BAR_HEIGHT: Pt = Pt(28.);
    pub const BOTTOM_BUTTON: Pt = Pt(20.);
    pub const SUMMARY_HEIGHT: Pt = Pt(96.);
    /// Provisional: result tab strip
    pub const TAB_HEIGHT: Pt = Pt(26.);
}

pub mod snippet {
    use super::Pt;
    pub const FILTER_HEIGHT: Pt = Pt(25.);
    pub const ROW_HEIGHT: Pt = Pt(37.);
    pub const ROW_ICON: Pt = Pt(32.);
    pub const POPOVER_WIDTH: Pt = Pt(360.);
    pub const CODE_HEIGHT: Pt = Pt(180.);
}

/// Diagram canvas (70-models-er.md §16).
pub mod diagram {
    use super::Pt;
    // Provisional until compared side by side
    pub const GRID_SIZE: Pt = Pt(10.);
    pub const NODE_WIDTH: Pt = Pt(180.);
    pub const NODE_MIN_WIDTH: Pt = Pt(100.);
    pub const NODE_MIN_HEIGHT: Pt = Pt(42.);
    pub const NODE_HEADER_HEIGHT: Pt = Pt(24.);
    pub const NODE_ROW_HEIGHT: Pt = Pt(18.);
    pub const CONNECTOR_WIDTH: Pt = Pt(1.);
    pub const HANDLE_SIZE: Pt = Pt(6.);
    pub const OVERVIEW_ZOOM_BAR_HEIGHT: Pt = Pt(28.);
    // Common A4 portrait page (pt); Letter 612×792, A3 842×1191, A5 420×595
    pub const PAGE_A4_WIDTH: Pt = Pt(595.);
    pub const PAGE_A4_HEIGHT: Pt = Pt(842.);
    pub const PAGE_LETTER_WIDTH: Pt = Pt(612.);
    pub const PAGE_LETTER_HEIGHT: Pt = Pt(792.);
    pub const PAGE_A3_WIDTH: Pt = Pt(842.);
    pub const PAGE_A3_HEIGHT: Pt = Pt(1191.);
    pub const PAGE_A5_WIDTH: Pt = Pt(420.);
    pub const PAGE_A5_HEIGHT: Pt = Pt(595.);
}

/// Model workspace, model editor, diagram editor and dialogs (70-models-er.md §16).
pub mod model {
    use super::Pt;
    // nib:ModelWorkspaceDesignViewController/NAVBaseView (855×32)
    pub const WORKSPACE_TOPBAR_HEIGHT: Pt = Pt(32.);
    // nib:ModelWorkspaceDesignViewController/NSSearchField (200×24)
    pub const WORKSPACE_SEARCH_WIDTH: Pt = Pt(200.);
    // nib:ModelWorkspaceDesignViewController right tool button (20×20)
    pub const WORKSPACE_TOOL_BUTTON: Pt = Pt(20.);
    // nib:ModelWorkspaceDesignViewController/NSScrollView header (28)
    pub const WORKSPACE_LIST_HEADER_HEIGHT: Pt = Pt(28.);
    // nib:ModelWorkspaceDesignViewController/NAVTableView rowHeight (19)
    pub const WORKSPACE_LIST_ROW_HEIGHT: Pt = Pt(19.);
    // Provisional until compared side by side: workspace icon view tile size
    pub const WORKSPACE_ICON_TILE_WIDTH: Pt = Pt(128.);
    pub const WORKSPACE_ICON_TILE_HEIGHT: Pt = Pt(96.);
    // nib:ModelWorkspaceModelDesignViewController/NSSplitView col 1 & col 3
    pub const MODEL_PANE_WIDTH: Pt = Pt(150.);
    pub const PROPERTY_PANE_WIDTH: Pt = Pt(213.);
    // nib:ModelAdvancedSearchBar (235×28) / NSSearchField (24)
    pub const SEARCH_BAR_HEIGHT: Pt = Pt(28.);
    pub const SEARCH_FIELD_HEIGHT: Pt = Pt(24.);
    // nib:ModelWorkspaceDiagramDesignViewController/NSSplitView col 1 & col 3
    pub const DIAGRAM_SIDEBAR_WIDTH: Pt = Pt(163.);
    pub const DIAGRAM_PROPERTY_WIDTH: Pt = Pt(289.);
    // nib:ModelWorkspaceDiagramDesignViewController/VFNavigationTools (244)
    pub const DIAGRAM_OVERVIEW_HEIGHT: Pt = Pt(244.);
    // nib:ModelWorkspaceDiagramDesignViewController/NSClassSwapper #58 (835×66)
    pub const DIAGRAM_TOOLBAR_HEIGHT: Pt = Pt(66.);
    // nib:ModelWorkspaceDiagramDesignViewController palettes
    pub const DIAGRAM_OBJECT_PALETTE_WIDTH: Pt = Pt(134.);
    pub const DIAGRAM_OBJECT_PALETTE_HEIGHT: Pt = Pt(92.);
    pub const DIAGRAM_PALETTE_BUTTON: Pt = Pt(32.);
    pub const DIAGRAM_SHAPE_PALETTE_WIDTH: Pt = Pt(142.);
    pub const DIAGRAM_SHAPE_PALETTE_HEIGHT: Pt = Pt(271.);
    // nib:ModelAutoLayoutPanel/NSWindowRect (500×220)
    pub const AUTO_LAYOUT_WIDTH: Pt = Pt(500.);
    pub const AUTO_LAYOUT_HEIGHT: Pt = Pt(220.);
    // nib:ModelLevelSelectScreen/NSWindowRect (659×483)
    pub const NEW_MODEL_WIDTH: Pt = Pt(659.);
    pub const NEW_MODEL_HEIGHT: Pt = Pt(483.);
    // nib:ModelDatabaseSelectScreen/NSWindowRect (415×240)
    pub const NEW_DATABASE_MODEL_WIDTH: Pt = Pt(415.);
    pub const NEW_DATABASE_MODEL_HEIGHT: Pt = Pt(240.);
    // nib:ModelImportWindowController/NSWindowRect (800×600)
    pub const IMPORT_WIDTH: Pt = Pt(800.);
    pub const IMPORT_HEIGHT: Pt = Pt(600.);
    // nib:ModelImportWindowController/header (800×72)
    pub const WIZARD_HEADER_HEIGHT: Pt = Pt(72.);
    // nib:ModelSynchronizationWindowController footer start (63)
    pub const WIZARD_FOOTER_HEIGHT: Pt = Pt(63.);
    // nib:ModelImportObjectSelectionModule/NAVOutlineView (header 28, rowHeight 18)
    pub const IMPORT_TREE_HEADER_HEIGHT: Pt = Pt(28.);
    pub const IMPORT_TREE_ROW_HEIGHT: Pt = Pt(18.);
    // Provisional scrollable body/tree/log height inside reverse-engineering wizard
    pub const IMPORT_BODY_HEIGHT: Pt = Pt(360.);
    pub const IMPORT_TREE_HEIGHT: Pt = Pt(280.);
    // nib:ModelConvertGeneralModule root (1020×615)
    pub const CONVERT_WIDTH: Pt = Pt(1020.);
    pub const CONVERT_HEIGHT: Pt = Pt(615.);
    // nib:ModelExportWindowController/NSWindowRect (579×453)
    pub const EXPORT_WIDTH: Pt = Pt(579.);
    pub const EXPORT_HEIGHT: Pt = Pt(453.);
    // nib:ModelSynchronizationWindowController/NSWindowRect (816×690)
    pub const SYNC_WIDTH: Pt = Pt(816.);
    pub const SYNC_HEIGHT: Pt = Pt(690.);
    // nib:ModelSynchronizationCompareModule/NAVOutlineView (rowH 32)
    pub const COMPARE_ROW_HEIGHT: Pt = Pt(32.);
    // Provisional dialog scroll/preview heights for Slice 3 engineering & compare wizards
    pub const CONVERT_BODY_HEIGHT: Pt = Pt(420.);
    pub const EXPORT_BODY_HEIGHT: Pt = Pt(290.);
    pub const SYNC_BODY_HEIGHT: Pt = Pt(460.);
    pub const SYNC_DDL_HEIGHT: Pt = Pt(170.);
    pub const SYNC_OPTIONS_WIDTH: Pt = Pt(520.);
    // Provisional diagram export progress dialog and fullscreen presentation floating bar inset
    pub const EXPORT_PROGRESS_WIDTH: Pt = Pt(420.);
    pub const PRESENTATION_BAR_INSET: Pt = Pt(16.);
}

/// Model data dictionary editor and generator (70-models-er.md §12, §16) and database data
/// dictionary wizard (81-data-dictionary.md §6.2).
pub mod dictionary {
    use super::Pt;
    // nib:ModelWorkspaceDataDictionaryDesignViewController (616×699)
    pub const DESIGN_WIDTH: Pt = Pt(616.);
    pub const DESIGN_HEIGHT: Pt = Pt(699.);
    // nib:ModelWorkspaceDataDictionaryDesignViewController/NAVBaseView (614×34)
    pub const TOPBAR_HEIGHT: Pt = Pt(34.);
    // nib:ModelWorkspaceDataDictionaryDesignViewController/NSButton ("Generate", 78×16)
    pub const GENERATE_WIDTH: Pt = Pt(78.);
    // nib:DataDictionaryLayoutSelectionModule/NSCollectionViewFlowLayout item width (165)
    pub const TEMPLATE_CARD_WIDTH: Pt = Pt(165.);
    // Provisional template card & miniature preview heights, generator dialog width, and object list height
    pub const TEMPLATE_CARD_HEIGHT: Pt = Pt(210.);
    pub const PREVIEW_HEIGHT: Pt = Pt(128.);
    pub const DIALOG_WIDTH: Pt = Pt(560.);
    pub const OBJECT_LIST_HEIGHT: Pt = Pt(240.);
    // nib:DataDictionaryLayoutTemplateModule top segmented bar (48) & preview pane width (397)
    pub const LAYOUT_NAV_HEIGHT: Pt = Pt(48.);
    pub const LAYOUT_PREVIEW_WIDTH: Pt = Pt(397.);
    // nib:DataDictionaryObjectSelectionModule search toolbar (32) & NSSearchField (22)
    pub const OBJECT_SEARCH_BAR_HEIGHT: Pt = Pt(32.);
    pub const SEARCH_INPUT_HEIGHT: Pt = Pt(22.);
    // Provisional paper preview min width and running status card width (81-data-dictionary.md §6.2)
    pub const PREVIEW_MIN_WIDTH: Pt = Pt(280.);
    pub const RESULT_STATUS_CARD_WIDTH: Pt = Pt(280.);
}

/// Objects tab ER diagram view (70-models-er.md §13, §16).
pub mod er {
    use super::Pt;
    // nib:ERDiagramViewController/NSClassSwapper (738×32)
    pub const TOOLBAR_HEIGHT: Pt = Pt(32.);
    // Provisional until measured with AX: minimum height for confirmation SQL preview
    pub const SQL_PREVIEW_HEIGHT: Pt = Pt(120.);
}

pub mod explain {
    use super::Pt;
    pub const VIEW_SWITCH_HEIGHT: Pt = Pt(36.);
    pub const TOOLBAR_HEIGHT: Pt = Pt(32.);
    pub const THRESHOLD_WIDTH: Pt = Pt(45.);
    pub const SEARCH_WIDTH: Pt = Pt(150.);
    pub const NODE_INFO_WIDTH: Pt = Pt(171.);
    pub const NODE_INFO_HEIGHT: Pt = Pt(212.);
    /// Provisional until compared side by side
    pub const NODE_WIDTH: Pt = Pt(160.);
    pub const NODE_HEIGHT: Pt = Pt(56.);
    pub const NODE_GAP_X: Pt = Pt(40.);
    pub const NODE_GAP_Y: Pt = Pt(16.);
}

pub mod form {
    use super::Pt;
    pub const MARGIN: Pt = Pt(20.);
    pub const ROW_HEIGHT: Pt = Pt(24.);
    pub const ROW_GAP: Pt = Pt(8.);
    pub const COMPACT_ROW_HEIGHT: Pt = Pt(22.);
    pub const COMPACT_ROW_GAP: Pt = Pt(8.);
    pub const LABEL_HEIGHT: Pt = Pt(16.);
    pub const LABEL_GAP: Pt = Pt(6.);
    pub const FIELD_WIDTH: Pt = Pt(300.);
    pub const FIELD_WIDTH_SHORT: Pt = Pt(80.);
    pub const FIELD_WIDTH_WIDE: Pt = Pt(692.);
    pub const POPUP_HEIGHT: Pt = Pt(20.);
    pub const POPUP_WIDTH: Pt = Pt(300.);
    pub const POPUP_WIDTH_MEDIUM: Pt = Pt(280.);
    pub const POPUP_WIDTH_SHORT: Pt = Pt(196.);
    pub const CHECKBOX_HEIGHT: Pt = Pt(16.);
    pub const NOTE_HEIGHT: Pt = Pt(14.);
    pub const LIST_HEADER_HEIGHT: Pt = Pt(23.);
    pub const LIST_ROW_HEIGHT: Pt = Pt(17.);
    pub const LIST_WIDTH: Pt = Pt(500.);
    pub const LIST_HEIGHT: Pt = Pt(300.);
    pub const LIST_BUTTON_WIDTH: Pt = Pt(24.);
    pub const LIST_BUTTON_HEIGHT: Pt = Pt(22.);
    /// Label column width: the nib aligns it to the longest label on each page; this is the largest
    /// value across the three connection forms
    pub const LABEL_COLUMN: Pt = Pt(150.);
}

pub mod button {
    use super::Pt;
    // Bordered button frame height from the source nib; to be measured with AX on macOS 26
    pub const HEIGHT: Pt = Pt(24.);
    pub const MIN_WIDTH: Pt = Pt(80.);
}

pub mod conn_type {
    use super::Pt;
    pub const WIDTH: Pt = Pt(925.);
    pub const HEIGHT: Pt = Pt(365.);
    pub const SIDEBAR_WIDTH: Pt = Pt(317.);
    pub const HEADER_HEIGHT: Pt = Pt(40.);
    pub const SEARCH_ROW_HEIGHT: Pt = Pt(36.);
    pub const SEARCH_WIDTH: Pt = Pt(200.);
    pub const FOOTER_HEIGHT: Pt = Pt(45.);
    // Provisional until measured with AX
    pub const TILE_SIZE: Pt = Pt(96.);
    pub const TILE_ICON: Pt = Pt(48.);
}

pub mod conn_form {
    use super::Pt;
    // The connection form window is built in code, not in a nib; provisional until measured with AX
    pub const WIDTH: Pt = Pt(560.);
    pub const BODY_HEIGHT: Pt = Pt(420.);
}

pub mod dialog {
    use super::Pt;
    // Provisional until measured with AX (small dialogs such as the password prompt and master
    // password unlock)
    pub const SMALL_WIDTH: Pt = Pt(460.);
}

pub mod preferences {
    use super::Pt;
    // nib:PreferencesWindowController/NSWindowRect
    pub const WIDTH: Pt = Pt(640.);
    pub const HEIGHT: Pt = Pt(480.);
    // Provisional until measured with AX (the category list; the nib uses autolayout)
    pub const NAV_WIDTH: Pt = Pt(160.);
}

/// Manage connections window (ManageConnectionViewController.nib).
pub mod manage_conn {
    use super::Pt;
    pub const WIDTH: Pt = Pt(800.);
    pub const HEIGHT: Pt = Pt(600.);
    pub const BAR_HEIGHT: Pt = Pt(28.);
    pub const COLUMN_WIDTH: Pt = Pt(150.);
    pub const SEARCH_WIDTH: Pt = Pt(200.);
}

/// Command palette modal (03-plugin-api.md §2.2).
pub mod command_palette {
    use super::Pt;
    pub const WIDTH: Pt = Pt(560.);
    pub const MAX_LIST_HEIGHT: Pt = Pt(320.);
    pub const ID_MAX_WIDTH: Pt = Pt(170.);
}

/// Plugin authorization dialog and manager layout sizing (03-plugin-api.md §4.1, §5.2).
pub mod plugin {
    use super::Pt;
    pub const AUTH_DIALOG_WIDTH: Pt = Pt(500.);
    pub const AUTH_LIST_MAX_HEIGHT: Pt = Pt(280.);
}

/// Import, export and SQL script runner dialogs (60-import-export.md §5.3).
pub mod transfer {
    use super::Pt;
    // nib:ExecuteSQLFileWindowController/NSWindowRect
    pub const RUN_SQL_WIDTH: Pt = Pt(640.);
    pub const RUN_SQL_HEIGHT: Pt = Pt(480.);
    // nib:DumpSQLFileWindowController/NSWindowRect
    pub const DUMP_SQL_WIDTH: Pt = Pt(655.);
    pub const DUMP_SQL_HEIGHT: Pt = Pt(480.);
    // nib:ExportConnectionWindowController/NSWindowRect
    pub const EXPORT_CONN_WIDTH: Pt = Pt(480.);
    pub const EXPORT_CONN_HEIGHT: Pt = Pt(422.);
    // Provisional import preview dialog sizing until measured with AX
    pub const IMPORT_CONN_WIDTH: Pt = Pt(540.);
    pub const IMPORT_CONN_HEIGHT: Pt = Pt(440.);
    // nib:ImportConnectionAskReplaceWindowController/NSWindowRect (480x117 content area)
    pub const IMPORT_CONFLICT_WIDTH: Pt = Pt(480.);
    pub const IMPORT_CONFLICT_HEIGHT: Pt = Pt(117.);
    // Provisional compact dialog sizing until measured with AX
    pub const EXPORT_RESULT_WIDTH: Pt = Pt(540.);
    pub const EXPORT_RESULT_HEIGHT: Pt = Pt(430.);
    // nib:ExportWizardExecuteLogModule / ImportWizardStartImportModule
    pub const LOG_VIEW_HEIGHT: Pt = Pt(240.);
    // Provisional scrollable connection selection list height
    pub const LIST_BOX_HEIGHT: Pt = Pt(210.);
    // Matches wizard footer strip height (provisional until measured with AX)
    pub const FOOTER_HEIGHT: Pt = Pt(52.);
    // nib:ExportWizardWindowController/NSWindowRect
    pub const EXPORT_WIZARD_WIDTH: Pt = Pt(720.);
    pub const EXPORT_WIZARD_HEIGHT: Pt = Pt(620.);
    // nib:ImportWizardWindowController/NSWindowRect
    pub const IMPORT_WIZARD_WIDTH: Pt = Pt(754.);
    pub const IMPORT_WIZARD_HEIGHT: Pt = Pt(506.);
    // nib:ImportWizardImportModeModule/NSWindowRect
    pub const IMPORT_MODE_ADV_WIDTH: Pt = Pt(441.);
    pub const IMPORT_MODE_ADV_HEIGHT: Pt = Pt(222.);
    // Viewport clamping margin and wizard layout sizing (provisional until measured with AX)
    pub const WIZARD_MARGIN: Pt = Pt(48.);
    pub const WIZARD_STEP_NAV_WIDTH: Pt = Pt(180.);
    pub const EXPORT_WIZARD_BODY_HEIGHT: Pt = Pt(430.);
    pub const IMPORT_WIZARD_BODY_HEIGHT: Pt = Pt(340.);
    pub const PREVIEW_HEIGHT: Pt = Pt(150.);
    pub const RULER_HEIGHT: Pt = Pt(54.);
    pub const MAPPING_TABLE_HEIGHT: Pt = Pt(190.);
    // M8 Data Transfer, Data Synchronization, Structure Synchronization (80-data-transfer-sync.md §8.1)
    // nib:*WindowController/NSWindowRect (816×690)
    pub const SYNC_WINDOW_WIDTH: Pt = Pt(816.);
    pub const SYNC_WINDOW_HEIGHT: Pt = Pt(690.);
    // nib:DataTransferWindowController/NSMinSize (655×492)
    pub const TRANSFER_MIN_WIDTH: Pt = Pt(655.);
    pub const TRANSFER_MIN_HEIGHT: Pt = Pt(492.);
    // nib:DataSynchronizationWindowController/NSMinSize (700×632)
    pub const DATA_SYNC_MIN_WIDTH: Pt = Pt(700.);
    pub const DATA_SYNC_MIN_HEIGHT: Pt = Pt(632.);
    // nib:StructureSynchronizationWindowController/NSMinSize (655×593)
    pub const STRUCTURE_SYNC_MIN_WIDTH: Pt = Pt(655.);
    pub const STRUCTURE_SYNC_MIN_HEIGHT: Pt = Pt(593.);
    // nib:*WindowController top summary banner (72) & bottom action strip (64)
    pub const WINDOW_HEADER_HEIGHT: Pt = Pt(72.);
    pub const WINDOW_FOOTER_HEIGHT: Pt = Pt(64.);
    // nib:DataTransferWindowController Back/Next (90×32), Options (72) & Swap (36×36)
    pub const NAV_BUTTON_WIDTH: Pt = Pt(90.);
    pub const NAV_BUTTON_HEIGHT: Pt = Pt(32.);
    pub const OPTION_BUTTON_WIDTH: Pt = Pt(72.);
    pub const SWAP_BUTTON_SIZE: Pt = Pt(36.);
    // nib:DataTransferOptionModule / DataSynchronizationOptionModule / StructureSynchronizationOptionModule
    pub const TRANSFER_OPTION_WIDTH: Pt = Pt(600.);
    pub const TRANSFER_OPTION_HEIGHT: Pt = Pt(600.);
    pub const DATA_SYNC_OPTION_WIDTH: Pt = Pt(544.);
    pub const DATA_SYNC_OPTION_HEIGHT: Pt = Pt(165.);
    pub const STRUCTURE_OPTION_WIDTH: Pt = Pt(660.);
    pub const STRUCTURE_OPTION_HEIGHT: Pt = Pt(590.);
    // nib:DataSynchronizationDeploymentOptionModule / StructureSynchronizationDeploymentOptionModule
    pub const DATA_SYNC_DEPLOY_OPTION_WIDTH: Pt = Pt(544.);
    pub const DATA_SYNC_DEPLOY_OPTION_HEIGHT: Pt = Pt(181.);
    pub const STRUCTURE_DEPLOY_OPTION_WIDTH: Pt = Pt(544.);
    pub const STRUCTURE_DEPLOY_OPTION_HEIGHT: Pt = Pt(145.);
    // nib:DataTransferRecordsetGenerator / DataTransferSQLPreviewDialog / SynchronizationSQLEditingPanel
    pub const RECORDSET_GEN_WIDTH: Pt = Pt(474.);
    pub const RECORDSET_GEN_HEIGHT: Pt = Pt(211.);
    pub const SQL_PREVIEW_DIALOG_WIDTH: Pt = Pt(600.);
    pub const SQL_PREVIEW_DIALOG_HEIGHT: Pt = Pt(400.);
    pub const SCRIPT_EDIT_WIDTH: Pt = Pt(754.);
    pub const SCRIPT_EDIT_HEIGHT: Pt = Pt(561.);
    // nib:SynchronizationCompareProgressWindowController / SynchronizationDeploymentScriptModule
    pub const COMPARE_PROGRESS_WIDTH: Pt = Pt(480.);
    pub const COMPARE_PROGRESS_HEIGHT: Pt = Pt(177.);
    pub const COMPARE_PROGRESS_BAR_HEIGHT: Pt = Pt(20.);
    pub const DEPLOY_PANEL_BAR_HEIGHT: Pt = Pt(39.);
    // Provisional sub-dialogs and diff layout until compared side by side
    pub const MAPPING_EDIT_WIDTH: Pt = Pt(560.);
    pub const MAPPING_EDIT_HEIGHT: Pt = Pt(420.);
    pub const FIELD_MAPPING_WIDTH: Pt = Pt(560.);
    pub const FIELD_MAPPING_HEIGHT: Pt = Pt(480.);
    pub const ASSISTANT_VIEWER_WIDTH: Pt = Pt(640.);
    pub const ASSISTANT_VIEWER_HEIGHT: Pt = Pt(480.);
    pub const DDL_DIFF_HEIGHT: Pt = Pt(200.);
    pub const DIFF_LINE_NUMBER_WIDTH: Pt = Pt(40.);
    // nib:StructureSynchronizationOptionModule table sub-item indent (188 - 168 = 20)
    pub const TREE_SUB_INDENT: Pt = Pt(20.);
}

/// Preferences window size (no rem exists yet when the window is created, so convert 1:1).
pub fn preferences_window_size() -> Size<Pixels> {
    window_size(preferences::WIDTH, preferences::HEIGHT)
}

/// Size of a window opened before any rem exists (converted 1:1).
pub fn window_size(w: Pt, h: Pt) -> Size<Pixels> {
    size(gpui_kit::px(w.0), gpui_kit::px(h.0))
}

/// Default window size (no rem exists yet when the window is created, so convert 1:1).
pub fn default_window_size() -> Size<Pixels> {
    size(
        gpui_kit::px(window::DEFAULT_WIDTH.0),
        gpui_kit::px(window::DEFAULT_HEIGHT.0),
    )
}

pub fn min_window_size() -> Size<Pixels> {
    size(
        gpui_kit::px(window::MIN_WIDTH.0),
        gpui_kit::px(window::MIN_HEIGHT.0),
    )
}

/// AppKit semantic colors outside the gpui-component theme; values are listed in §8 of the token table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub window_bg: Hsla,
    pub control_bg: Hsla,
    pub label: Hsla,
    pub label_secondary: Hsla,
    pub label_tertiary: Hsla,
    pub separator: Hsla,
    pub grid: Hsla,
    pub row_alt: Hsla,
    /// The row that contains the selection, while the pointer is not hovering (provisional).
    pub row_selected: Hsla,
    pub accent: Hsla,
    pub selection: Hsla,
    pub selection_inactive: Hsla,
    pub selection_text: Hsla,
    pub disabled_text: Hsla,
    pub fill: Hsla,
    pub fill_tertiary: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    /// Modified, uncommitted cells in the grid (provisional until measured in Navicat)
    pub grid_edited: Hsla,
    /// Rows pending deletion in the grid (provisional until measured in Navicat)
    pub grid_deleted: Hsla,
    /// A newly inserted row (sampled from a Navicat dark screenshot, provisional)
    pub grid_inserted: Hsla,
    /// Vertical rules between grid columns (provisional; matches `table.row.border`)
    pub grid_line: Hsla,
    /// Selected tab and selected viewer-toolbar button (provisional)
    pub chrome_active: Hsla,
    /// Search matches (NSColor.findHighlightColor = systemYellow), drawn under black text
    pub find_highlight: Hsla,
    pub icon_blue: Hsla,
    pub icon_green: Hsla,
    pub icon_orange: Hsla,
    pub icon_purple: Hsla,
    pub icon_yellow: Hsla,
    pub icon_teal: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgba(hex).into()
}

pub fn light_palette() -> Palette {
    Palette {
        window_bg: c(0xffffffff),
        control_bg: c(0xffffffff),
        label: c(0x000000d8),
        label_secondary: c(0x0000007f),
        label_tertiary: c(0x00000042),
        separator: c(0x00000019),
        grid: c(0xe6e6e6ff),
        row_alt: c(0xf4f5f5ff),
        row_selected: c(0xd4e4f7ff),
        accent: c(0x007affff),
        selection: c(0x0064e1ff),
        selection_inactive: c(0xdcdcdcff),
        selection_text: c(0xffffffff),
        disabled_text: c(0x0000003f),
        fill: c(0x00000019),
        fill_tertiary: c(0x0000000c),
        danger: c(0xff383cff),
        success: c(0x34c759ff),
        grid_edited: c(0xfff3c4ff),
        grid_deleted: c(0xffd9d9ff),
        grid_inserted: c(0xf0ddf6ff),
        grid_line: c(0xc8c8c8ff),
        chrome_active: c(0xd5e0eeff),
        find_highlight: c(0xffcc00ff),
        icon_blue: c(0x007affff),
        icon_green: c(0x248a3dff),
        icon_orange: c(0xe07a00ff),
        icon_purple: c(0x8944abff),
        icon_yellow: c(0xc4920aff),
        icon_teal: c(0x0e8a80ff),
    }
}

pub fn dark_palette() -> Palette {
    Palette {
        window_bg: c(0x1e1e1eff),
        control_bg: c(0x1e1e1eff),
        label: c(0xffffffd8),
        label_secondary: c(0xffffff8c),
        label_tertiary: c(0xffffff3f),
        separator: c(0xffffff19),
        grid: c(0x1a1a1aff),
        row_alt: c(0xffffff0c),
        row_selected: c(0x243e5cff),
        accent: c(0x007affff),
        selection: c(0x0059d1ff),
        selection_inactive: c(0x464646ff),
        selection_text: c(0xffffffff),
        disabled_text: c(0xffffff3f),
        fill: c(0xffffff19),
        fill_tertiary: c(0xffffff0c),
        danger: c(0xff4245ff),
        success: c(0x30d158ff),
        grid_edited: c(0x5c4b1aff),
        grid_deleted: c(0x5c2424ff),
        grid_inserted: c(0x4a2960ff),
        grid_line: c(0x3a3a3aff),
        chrome_active: c(0x546886ff),
        find_highlight: c(0xffd60aff),
        icon_blue: c(0x5eb0f6ff),
        icon_green: c(0x62c07aff),
        icon_orange: c(0xf0a04bff),
        icon_purple: c(0xc792eaff),
        icon_yellow: c(0xe6c15aff),
        icon_teal: c(0x4ecdc4ff),
    }
}

/// Tint for a Lucide icon, or `None` when the icon stays the label color.
/// Provisional, matched against a Navicat dark screenshot.
pub fn icon_color(icon: &str, cx: &App) -> Option<Hsla> {
    let p = palette(cx);
    Some(match icon {
        "plug" | "table" | "workflow" | "search" | "list-ordered" | "columns-3" | "database" => {
            p.icon_blue
        }
        "square-terminal" | "database-backup" | "arrow-up-down" | "check" | "braces" => {
            p.icon_green
        }
        "funnel" | "square-function" | "file-code" | "key-round" | "rotate-ccw" => p.icon_orange,
        "eye" | "layers" | "git-commit-horizontal" => p.icon_teal,
        "user" | "zap" | "folder" | "folder-open" | "key" => p.icon_yellow,
        "shapes" | "calendar-clock" | "chart-pie" => p.icon_purple,
        _ => return None,
    })
}

/// The palette for the current appearance.
///
/// Naviduck keeps the measured Navicat colors. Any other theme (gpui-kit Default) takes its chrome
/// from `cx.theme()`, so custom skins follow the same colors as gpui components. Icon tints, grid
/// row states and the find highlight stay on the light/dark constants: they are categorical, not chrome.
pub fn palette(cx: &App) -> Palette {
    let mut p = if cx.theme().is_dark() {
        dark_palette()
    } else {
        light_palette()
    };
    if cx.theme().theme_name().starts_with("Navicat") {
        return p;
    }
    let t = cx.theme();
    p.window_bg = t.background;
    p.control_bg = t.background;
    p.label = t.foreground;
    p.label_secondary = t.muted_foreground;
    p.label_tertiary = t.muted_foreground;
    p.separator = t.border;
    p.grid = t.background;
    p.row_alt = t.list_even;
    // Washes under the normal foreground. Solid `primary` is near-white in dark mode, so light
    // text disappears; Tree also replaces a row background with `list_active` and keeps this text.
    // Same fill the tree's selected row uses, so a hand-painted row and `.selected()` match.
    p.row_selected = t.list_active;
    p.accent = t.primary;
    p.selection = t.list_active;
    p.selection_text = t.foreground;
    p.selection_inactive = t.muted;
    p.disabled_text = t.muted_foreground;
    p.danger = t.danger;
    p.success = t.success;
    p.grid_line = t.table_row_border;
    p.chrome_active = t.accent;
    p
}

/// Connection colors (F-CONN-014), taken from the AppKit system colors.
pub fn connection_color(name: &str, cx: &App) -> Option<Hsla> {
    let dark = cx.theme().is_dark();
    let hex = match (name, dark) {
        ("red", false) => 0xff383cff,
        ("red", true) => 0xff4245ff,
        ("orange", false) => 0xff8d28ff,
        ("orange", true) => 0xff9230ff,
        ("yellow", false) => 0xffcc00ff,
        ("yellow", true) => 0xffd600ff,
        ("green", false) => 0x34c759ff,
        ("green", true) => 0x30d158ff,
        ("blue", false) => 0x0088ffff,
        ("blue", true) => 0x0091ffff,
        ("purple", false) => 0xcb30e0ff,
        ("purple", true) => 0xdb34f2ff,
        ("gray", false) => 0x8e8e93ff,
        ("gray", true) => 0x98989dff,
        _ => return None,
    };
    Some(c(hex))
}

pub const CONNECTION_COLORS: &[&str] =
    &["red", "orange", "yellow", "green", "blue", "purple", "gray"];

/// Resolves a validated [`naviduck_model::plugins::SemanticColorToken`] to the active theme palette.
pub fn semantic_color(token: naviduck_model::plugins::SemanticColorToken, cx: &App) -> Hsla {
    use naviduck_model::plugins::SemanticColorToken as Tok;
    let p = palette(cx);
    match token {
        Tok::Label => p.label,
        Tok::LabelSecondary => p.label_secondary,
        Tok::LabelTertiary => p.label_tertiary,
        Tok::DisabledText => p.disabled_text,
        Tok::Accent | Tok::Primary => p.accent,
        Tok::Danger => p.danger,
        Tok::Success => p.success,
        Tok::Warning => p.icon_orange,
        Tok::Info => p.icon_blue,
        Tok::IconBlue => p.icon_blue,
        Tok::IconGreen => p.icon_green,
        Tok::IconOrange => p.icon_orange,
        Tok::IconPurple => p.icon_purple,
        Tok::IconYellow => p.icon_yellow,
        Tok::IconTeal => p.icon_teal,
        Tok::GridEdited => p.grid_edited,
        Tok::GridDeleted => p.grid_deleted,
        Tok::GridInserted => p.grid_inserted,
        Tok::FindHighlight => p.find_highlight,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pt_converts_to_rem_on_13pt_base() {
        assert_eq!(Pt(13.).rems().0, 1.);
        assert_eq!(Pt(26.).rems().0, 2.);
        assert_eq!(Pt(24.).to_pixels(gpui_kit::px(13.)), gpui_kit::px(24.));
        // Scales up proportionally at a 16pt rem
        assert_eq!(Pt(26.).to_pixels(gpui_kit::px(16.)), gpui_kit::px(32.));
    }
}
