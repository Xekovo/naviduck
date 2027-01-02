//! Commands shared across features. Feature crates do not depend on each other and cooperate
//! through these actions: the sender only dispatches, the handler binds them on the window root
//! or its own panel. Unless they carry parameters, commands act on the workspace selection.

use gpui_kit::{Action, SharedString};

use naviduck_model::object::ObjectRef;

gpui_kit::actions!(
    connection,
    [
        NewConnection,
        EditConnection,
        DuplicateConnection,
        DeleteConnection,
        OpenConnection,
        CloseConnection,
        NewGroup,
        RenameGroup,
        DeleteGroup,
        Refresh,
        OpenDatabase,
        CloseDatabase,
        ToggleStar,
        ToggleHidden,
        ManageConnections,
        ReloadConnection,
        NewProfile,
        DeleteProfile,
    ]
);

// Hides everything but the active editor and enters full screen (F-APP-008); editors show the toggle
gpui_kit::actions!(naviduck, [ToggleFocusMode]);

// Query editor, history log and console (30-query-editor.md, 31-query-results.md). New queries
// take their connection, database and schema from the workspace selection.
gpui_kit::actions!(
    query,
    [
        NewQuery,
        OpenHistoryLog,
        OpenConsole,
        ShowSnippets,
        // File > Open External File > Query…
        OpenExternalQuery,
        // Saved queries selected in the navigator or objects tab
        DuplicateQuery,
        OpenQueryExternally,
        RevealQuery,
    ]
);

/// "Open Query": opens a saved query and runs it.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct RunQuery {
    pub object: ObjectRef,
}

/// "Query Table": a new query holding `sql`, aimed at this connection, then run.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct NewQueryText {
    pub connection: SharedString,
    pub database: SharedString,
    pub schema: Option<SharedString>,
    pub sql: SharedString,
}

/// Opens a new query editor pre-filled with `sql` without running it immediately.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct OpenQueryDraft {
    pub connection: SharedString,
    pub database: SharedString,
    pub schema: Option<SharedString>,
    pub sql: SharedString,
}

/// A saved query file was renamed; open editors follow it.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct QueryRenamed {
    pub from: ObjectRef,
    pub to: ObjectRef,
}

/// Opens a connection by ID, asking for its password if needed (a query editor picking a closed
/// connection).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = connection, no_json)]
pub struct OpenConnectionId {
    pub id: SharedString,
}

/// Explicit recovery after a lost session; confirmation belongs to the connection feature.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = connection, no_json)]
#[non_exhaustive]
pub struct ReopenConnectionId {
    pub id: SharedString,
}

impl ReopenConnectionId {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into() }
    }
}

/// Inserts text at the caret of the active query editor (info pane identifiers and snippets).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct InsertText {
    pub text: SharedString,
    /// The text is a snippet: `${…}` marks placeholders to tab through
    pub snippet: bool,
}

/// Opens the snippet editor with `code` filled in ("Create Snippet…" in the query editor).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct CreateSnippet {
    pub code: SharedString,
}

// View > Navigation Pane options; the shell persists them and passes them to the navigator
gpui_kit::actions!(
    navigator,
    [
        ToggleOnlyActive,
        ToggleShowHidden,
        ToggleHideObjectGroups,
        ToggleShowTableProfile
    ]
);

// Operations on the selected objects (navigator tree, objects tab, menu bar)
gpui_kit::actions!(
    objects,
    [
        DeleteObjects,
        EmptyTables,
        TruncateTables,
        RenameObject,
        NewVirtualGroup,
        RemoveFromVirtualGroup
    ]
);

/// Duplicates the selected table, structure only or with its data.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = objects, no_json)]
pub struct DuplicateTable {
    pub with_data: bool,
}

/// Moves the selected objects into a virtual group.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = objects, no_json)]
pub struct AddToVirtualGroup {
    pub group: SharedString,
}

/// Create a connection of a specific database type directly (toolbar dropdown, menu bar submenu).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = connection, no_json)]
pub struct NewConnectionOf {
    pub driver: SharedString,
}

/// Set the connection color; `None` clears it.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = connection, no_json)]
pub struct SetColor {
    pub color: Option<SharedString>,
}

/// Move the connection to a group; `None` means the top level.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = connection, no_json)]
pub struct MoveToGroup {
    pub group: Option<SharedString>,
}

/// Switch the selected connection to another profile (F-CONN-021); "" is the default profile.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = connection, no_json)]
pub struct SwitchProfile {
    pub name: SharedString,
}

/// Open an object in the object pane: tables open in the table viewer; other objects open as
/// read-only DDL until M4.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = objects, no_json)]
pub struct OpenObject {
    pub object: ObjectRef,
}

// Table design commands use the selected database or a named table.
gpui_kit::actions!(designer, [NewTable]);
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct DesignTable {
    /// None resolves the current table viewer; Some names a table from the navigator.
    pub object: Option<ObjectRef>,
}

/// Open the shared definition designer. `kind` is a definition key
/// (`view`, `database`, `attach`, …). `name` is `None` when creating.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct OpenDefinition {
    pub scope: naviduck_model::object::Scope,
    pub kind: SharedString,
    pub name: Option<SharedString>,
}

/// Open the table designer with a field selected.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct DesignField {
    pub object: ObjectRef,
    pub column: SharedString,
}

/// Rename a table column in place in the navigator.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct RenameColumn {
    pub object: ObjectRef,
    pub column: SharedString,
}

/// `REFRESH MATERIALIZED VIEW`.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct RefreshMaterializedView {
    pub object: ObjectRef,
    pub with_data: bool,
}

/// A table was saved; the shell refreshes catalog and completion caches.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct TableStructureChanged {
    pub scope: naviduck_model::object::Scope,
}

/// Open a user, privilege, monitor, or find panel.
/// `tool` is `users`, `privileges`, `monitor`, or `find`.
/// An empty scope is resolved from the current selection.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = designer, no_json)]
pub struct OpenTool {
    pub scope: Option<naviduck_model::object::Scope>,
    pub tool: SharedString,
    pub target: Option<SharedString>,
}

/// Run one maintenance statement and show the server's rows.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = navigator, no_json)]
pub struct RunMaintenance {
    pub connection: SharedString,
    pub database: SharedString,
    pub sql: SharedString,
}

// Key-value databases (Redis). The scope's database is the numeric index.

/// Opens one key in the key data editor.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = keyval, no_json)]
pub struct OpenKey {
    pub scope: naviduck_model::object::Scope,
    pub key: SharedString,
}

// Deletes the selected keys, after confirming.
gpui_kit::actions!(keyval, [DeleteKeys, NewKey, RenameKey]);

/// Opens the command console of a key-value connection.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = keyval, no_json)]
pub struct KeyConsole {
    pub connection: SharedString,
}

/// Creates a key in the selected database; the name is asked in a prompt dialog.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = keyval, no_json)]
pub struct CreateKey {
    pub scope: naviduck_model::object::Scope,
    pub name: SharedString,
}

// Document databases (MongoDB).

/// Opens one collection in the document data viewer/editor.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = doc, no_json)]
pub struct OpenCollection {
    pub scope: naviduck_model::object::Scope,
    pub collection: SharedString,
}

// Collection actions in the navigator (confirm delete, prompt new collection, inline rename).
gpui_kit::actions!(doc, [DeleteCollections, NewCollection, RenameCollection]);

/// Opens the command console of a document connection.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = doc, no_json)]
pub struct DocConsole {
    pub connection: SharedString,
    pub database: Option<SharedString>,
}

/// Creates a collection in the selected database.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = doc, no_json)]
pub struct CreateCollection {
    pub scope: naviduck_model::object::Scope,
    pub name: SharedString,
}

// Import, export and SQL script execution (M6).

/// Opens the "Run SQL File" dialog (`F-QRY-015`). When `scope` is `None`, the window falls
/// back to the current workspace selection; when `path` is `Some`, it pre-fills the script.
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = transfer, no_json)]
pub struct RunSqlFile {
    pub scope: Option<naviduck_model::object::Scope>,
    pub path: Option<std::path::PathBuf>,
}

/// Opens the "Export Result Set" dialog (`F-IO-003`) for a query result or table viewer page.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = transfer, no_json)]
pub struct ExportResultSet {
    pub title: SharedString,
    pub dataset: std::sync::Arc<naviduck_model::transfer::ExportDataset>,
    pub scope: Option<naviduck_model::object::Scope>,
    pub table_name: Option<SharedString>,
}

/// Opens the "Dump SQL File" dialog (`F-QRY-016`).
/// When `tables` is empty, dumps the entire database/schema scope; otherwise dumps those tables.
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = transfer, no_json)]
pub struct DumpSqlFile {
    pub scope: Option<naviduck_model::object::Scope>,
    pub tables: Vec<SharedString>,
    pub include_data: bool,
}

// Connection export/import dialogs (`F-CONN-017`, `F-CONN-018`).
gpui_kit::actions!(transfer, [ExportConnections, ImportConnections]);

/// Opens the 5-step Export Wizard (`F-IO-002`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = transfer, no_json)]
pub struct OpenExportWizard {
    pub scope: Option<naviduck_model::object::Scope>,
    pub tables: Vec<SharedString>,
    pub views: Vec<SharedString>,
    pub queries: Vec<SharedString>,
}

/// Opens the 8-step Import Wizard (`F-IO-001`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = transfer, no_json)]
pub struct OpenImportWizard {
    pub scope: Option<naviduck_model::object::Scope>,
    pub table: Option<SharedString>,
    pub paths: Vec<std::path::PathBuf>,
}

// Data Transfer, Synchronization, and Data Dictionary (M8).

/// Opens the 3-step Data Transfer window (`F-XFER-001`, `⇧⌘T`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = naviduck, no_json)]
pub struct OpenDataTransfer {
    pub source: Option<naviduck_model::object::Scope>,
    pub target: Option<naviduck_model::object::Scope>,
    /// Pre-checked source table/view names (from table context menu or drag-drop).
    pub objects: Vec<String>,
}

/// Opens the 4-step Data Synchronization window (`F-XFER-002`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = naviduck, no_json)]
pub struct OpenDataSync {
    pub source: Option<naviduck_model::object::Scope>,
    pub target: Option<naviduck_model::object::Scope>,
}

/// Opens the 3-step Structure Synchronization window (`F-XFER-003`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = naviduck, no_json)]
pub struct OpenStructureSync {
    pub source: Option<naviduck_model::object::Scope>,
    pub target: Option<naviduck_model::object::Scope>,
}

/// Opens the 5-step Data Dictionary window (`F-TOOL-004`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = naviduck, no_json)]
pub struct OpenDataDictionary {
    pub scope: Option<naviduck_model::object::Scope>,
}

/// Opens a specific external `.sql` file directly in a new query editor tab.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = query, no_json)]
pub struct OpenExternalQueryPath {
    pub path: std::path::PathBuf,
}

/// Dispatches a command registered by an active plugin (`03-plugin-api.md` §2.3).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = naviduck, no_json)]
pub struct RunPluginCommand {
    pub plugin_id: SharedString,
    pub command_id: SharedString,
}

/// Opens or focuses a panel registered by an active plugin (`03-plugin-api.md` §7).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = naviduck, no_json)]
pub struct OpenPluginPanel {
    pub panel_key: SharedString,
}

/// Opens the Preferences window directly on the Plugins page.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = naviduck, no_json)]
pub struct OpenPluginsPreferences;

// Model workspaces and ER diagrams (M7).
gpui_kit::actions!(
    er,
    [
        OpenModelList,
        NewModelWorkspace,
        OpenExternalModel,
        ConvertModel,
        ExportModelSql,
        SyncModelToDatabase,
        SyncDatabaseToModel,
        CompareModelWorkspaces,
    ]
);

/// Opens the "Reverse Database to Model…" wizard (`F-MDL-005`). When `scope` is `Some`,
/// pre-selects that connection/database/schema as the source and "New Model" as the target.
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = er, no_json)]
pub struct ReverseDatabaseToModel {
    pub scope: Option<naviduck_model::object::Scope>,
}

// Built-in Backup, Restore, and Extract SQL (M9).

/// Opens the built-in Backup window (`F-AUTO-001`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = automation, no_json)]
pub struct OpenBackupWindow {
    pub scope: Option<naviduck_model::object::Scope>,
}

/// Opens the Restore Backup window (`F-AUTO-002`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = automation, no_json)]
pub struct OpenRestoreWindow {
    pub scope: Option<naviduck_model::object::Scope>,
    pub path: Option<std::path::PathBuf>,
    pub name: Option<String>,
}

/// Opens the offline Extract SQL dialog (`F-QRY-017`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = automation, no_json)]
pub struct OpenExtractSqlDialog {
    pub scope: Option<naviduck_model::object::Scope>,
    pub path: Option<std::path::PathBuf>,
    pub name: Option<String>,
}

gpui_kit::actions!(automation, [RevealBackup, OpenBatchJobList, NewBatchJob]);

/// Opens a saved batch job in the Batch Job Designer (`F-AUTO-004`).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = automation, no_json)]
pub struct OpenBatchJob {
    pub id: String,
}

/// Opens the 3-step Data Generation wizard (`F-TOOL-006`, `F-DATA-015`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = automation, no_json)]
pub struct OpenDataGeneration {
    pub scope: Option<naviduck_model::object::Scope>,
    pub tables: Vec<String>,
}

// AI Assistant (M11, 110-ai-assistant.md).

gpui_kit::actions!(
    ai,
    [OpenAiPreferences, OpenAiAssistantChat, OpenCustomAiManager,]
);

/// Switches the active default AI assistant across menus and panels.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = ai, no_json)]
pub struct SwitchAiAssistant {
    pub id: SharedString,
}

/// Triggers an Ask AI preset (`explain`, `optimize`, `beautify`, `convert`, or custom action id).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = ai, no_json)]
pub struct AskAi {
    pub scope: Option<naviduck_model::object::Scope>,
    pub dialect_name: SharedString,
    pub server_version: SharedString,
    pub sql: SharedString,
    pub selected: Option<SharedString>,
    pub selection_range: Option<std::ops::Range<usize>>,
    pub preset: SharedString,
}

/// Opens AI query repair for a failed statement from the Results Summary tab (`F-QRY-018`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = ai, no_json)]
pub struct FixQueryWithAi {
    pub scope: Option<naviduck_model::object::Scope>,
    pub dialect_name: SharedString,
    pub server_version: SharedString,
    pub sql: SharedString,
    pub error: SharedString,
    pub range: std::ops::Range<usize>,
}

/// Explains a query execution error message from the Results Summary tab (`F-QRY-018`).
#[derive(Clone, PartialEq, Debug, Default, Action)]
#[action(namespace = ai, no_json)]
pub struct ExplainErrorWithAi {
    pub scope: Option<naviduck_model::object::Scope>,
    pub dialect_name: SharedString,
    pub server_version: SharedString,
    pub sql: SharedString,
    pub error: SharedString,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AiQueryApplyMode {
    InsertAtCursor,
    Append,
    ReplaceAll,
    ReplaceRange,
}

/// Applies AI-generated SQL back into the active query editor with single-step undo.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = ai, no_json)]
pub struct ApplyQueryAiEdit {
    pub mode: AiQueryApplyMode,
    pub text: SharedString,
    pub range: Option<std::ops::Range<usize>>,
}

/// Creates a new physical ER model workspace from an AI-generated SQL DDL snippet (`F-AI-002`).
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = ai, no_json)]
pub struct CreateModelFromSql {
    pub sql: SharedString,
    pub driver: Option<SharedString>,
}
