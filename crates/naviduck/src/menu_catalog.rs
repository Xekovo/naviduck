//! Metadata for static built-in menu commands. Feature behavior stays in the feature crates;
//! menus, key bindings and window handlers still provide execution. The command palette and
//! settings UI will consume this inventory.

use crate::actions::{
    About, AddActiveToFavorites, BringAllToFront, CheckForUpdates, ClearFavorites, ClearRecent,
    CloseWindow, Hide, HideOthers, Minimize, OpenHelp, OpenUri, Preferences, Quit, ReportIssue,
    ResetLayout, ShowAll, ShowMainWindow, ToggleFilterOnTop, ToggleFullScreen, ToggleHideGroups,
    ToggleInfoPane, ToggleNavigator, ToggleStatusBar, ToggleToolbar, Zoom,
};
use gpui_kit::{Action, App, SharedString};
use naviduck_app_state::actions::{
    CompareModelWorkspaces, ConvertModel, DumpSqlFile, ExportModelSql, ManageConnections,
    NewBatchJob, NewGroup, NewModelWorkspace, NewQuery, OpenBackupWindow, OpenBatchJobList,
    OpenConsole, OpenDataDictionary, OpenDataGeneration, OpenDataSync, OpenDataTransfer,
    OpenExportWizard, OpenExternalModel, OpenExternalQuery, OpenExtractSqlDialog, OpenHistoryLog,
    OpenImportWizard, OpenModelList, OpenRestoreWindow, OpenStructureSync, OpenTool,
    ReverseDatabaseToModel, RunSqlFile, SyncDatabaseToModel, SyncModelToDatabase, ToggleFocusMode,
    ToggleHideObjectGroups, ToggleOnlyActive, ToggleShowHidden, ToggleShowTableProfile,
};
use naviduck_app_state::registry::{
    CommandGroup, CommandInfo, CommandRegistry, CommandTarget, CommandTitle, Source,
};
use rust_i18n::t;

type MakeAction = fn() -> Box<dyn Action>;

struct Spec {
    id: &'static str,
    group: CommandGroup,
    title: &'static str,
    action: MakeAction,
    icon: Option<&'static str>,
    shortcut: Option<&'static str>,
    target: CommandTarget,
    keywords: &'static [&'static str],
}

impl Spec {
    fn new(id: &'static str, group: CommandGroup, title: &'static str, action: MakeAction) -> Self {
        Self {
            id,
            group,
            title,
            action,
            icon: None,
            shortcut: None,
            target: CommandTarget::None,
            keywords: &[],
        }
    }

    fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    fn target(mut self, target: CommandTarget) -> Self {
        self.target = target;
        self
    }

    fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }
}

fn translated_title(key: &str) -> SharedString {
    t!(key).to_string().into()
}

fn tool(tool: &'static str) -> MakeAction {
    match tool {
        "users" => || {
            Box::new(OpenTool {
                scope: None,
                tool: "users".into(),
                target: None,
            })
        },
        "privileges" => || {
            Box::new(OpenTool {
                scope: None,
                tool: "privileges".into(),
                target: None,
            })
        },
        "monitor" => || {
            Box::new(OpenTool {
                scope: None,
                tool: "monitor".into(),
                target: None,
            })
        },
        "find" => || {
            Box::new(OpenTool {
                scope: None,
                tool: "find".into(),
                target: None,
            })
        },
        _ => unreachable!("unknown built-in tool"),
    }
}

fn commands() -> Vec<Spec> {
    use CommandGroup as G;
    use CommandTarget as Target;

    vec![
        // Application
        Spec::new("app.about", G::App, "menu.about", || Box::new(About)),
        Spec::new("app.preferences", G::App, "menu.preferences", || {
            Box::new(Preferences)
        })
        .shortcut(crate::menus::PREFERENCES_SHORTCUT),
        Spec::new("app.check_updates", G::App, "menu.check_updates", || {
            Box::new(CheckForUpdates)
        }),
        Spec::new("app.hide", G::App, "menu.hide", || Box::new(Hide)).shortcut("cmd-h"),
        Spec::new("app.hide_others", G::App, "menu.hide_others", || {
            Box::new(HideOthers)
        })
        .shortcut("alt-cmd-h"),
        Spec::new("app.show_all", G::App, "menu.show_all", || {
            Box::new(ShowAll)
        }),
        Spec::new("app.quit", G::App, "menu.quit", || Box::new(Quit)).shortcut("cmd-q"),
        // File and tabs
        Spec::new("query.new", G::Query, "toolbar.new_query", || {
            Box::new(NewQuery)
        })
        .icon("icons/square-terminal.svg")
        .shortcut("cmd-y")
        .target(Target::Workspace)
        .keywords(&["sql", "editor", "tab"]),
        Spec::new("file.save_query", G::File, "menu.save", || {
            Box::new(naviduck_query::SaveQuery)
        })
        .shortcut("cmd-s")
        .target(Target::Panel),
        Spec::new("file.save_query_as", G::File, "menu.save_as", || {
            Box::new(naviduck_query::SaveQueryAs)
        })
        .shortcut("shift-cmd-s")
        .target(Target::Panel),
        Spec::new(
            "file.save_query_as_external",
            G::File,
            "menu.save_as_external",
            || Box::new(naviduck_query::SaveAsExternal),
        )
        .target(Target::Panel),
        Spec::new(
            "file.save_query_as_navicat",
            G::File,
            "menu.save_as_navicat",
            || Box::new(naviduck_query::SaveAsNavicat),
        )
        .target(Target::Panel),
        Spec::new("file.new_group", G::File, "menu.group", || {
            Box::new(NewGroup)
        })
        .target(Target::Workspace),
        Spec::new(
            "file.open_external_query",
            G::File,
            "menu.open_external_query",
            || Box::new(OpenExternalQuery),
        ),
        Spec::new("file.new_backup", G::File, "menu.new_backup", || {
            Box::new(OpenBackupWindow::default())
        })
        .icon("icons/database-backup.svg")
        .target(Target::Workspace)
        .keywords(&["backup", "ndbak", "snapshot"]),
        Spec::new("file.new_batch_job", G::File, "menu.new_batch_job", || {
            Box::new(NewBatchJob)
        })
        .icon("icons/calendar-clock.svg")
        .keywords(&["automation", "batch", "schedule", "job"]),
        Spec::new(
            "file.new_model_workspace",
            G::File,
            "menu.new_model_workspace",
            || Box::new(NewModelWorkspace),
        ),
        Spec::new(
            "file.open_external_model",
            G::File,
            "menu.open_external_model",
            || Box::new(OpenExternalModel),
        ),
        Spec::new("objects.automation", G::Tools, "toolbar.automation", || {
            Box::new(OpenBatchJobList)
        })
        .icon("icons/calendar-clock.svg")
        .keywords(&["automation", "batch", "schedule", "cron", "job"]),
        Spec::new("objects.models", G::Tools, "toolbar.model", || {
            Box::new(OpenModelList)
        })
        .icon("icons/workflow.svg")
        .keywords(&["model", "er", "diagram", "workspace"]),
        Spec::new("model.save", G::File, "menu.save", || {
            Box::new(naviduck_er::actions::SaveWorkspace)
        })
        .target(Target::Panel),
        Spec::new("model.save_as", G::File, "menu.save_as", || {
            Box::new(naviduck_er::actions::SaveWorkspaceAs)
        })
        .target(Target::Panel),
        Spec::new(
            "model.save_as_external",
            G::File,
            "menu.save_as_external",
            || Box::new(naviduck_er::actions::SaveWorkspaceAsExternal),
        )
        .target(Target::Panel),
        Spec::new("model.new_model", G::Tools, "menu.new_model", || {
            Box::new(naviduck_er::actions::NewModelItem)
        })
        .target(Target::Panel),
        Spec::new("model.new_diagram", G::Tools, "menu.new_diagram", || {
            Box::new(naviduck_er::actions::NewDiagramItem)
        })
        .target(Target::Panel),
        Spec::new(
            "model.new_dictionary",
            G::Tools,
            "menu.new_dictionary",
            || Box::new(naviduck_er::actions::NewDictionaryItem),
        )
        .target(Target::Panel),
        Spec::new(
            "model.show_properties",
            G::View,
            "menu.show_properties",
            || Box::new(naviduck_er::actions::ToggleProperties),
        )
        .target(Target::Panel),
        Spec::new("diagram.auto_layout", G::Tools, "menu.auto_layout", || {
            Box::new(naviduck_er::actions::AutoLayout)
        })
        .target(Target::Panel),
        Spec::new(
            "diagram.auto_layout_options",
            G::Tools,
            "menu.auto_layout_options",
            || Box::new(naviduck_er::actions::AutoLayoutOptionsDialog),
        )
        .target(Target::Panel),
        Spec::new("diagram.toggle_grid", G::View, "menu.show_grid", || {
            Box::new(naviduck_er::actions::ToggleGrid)
        })
        .target(Target::Panel),
        Spec::new(
            "diagram.toggle_page_borders",
            G::View,
            "menu.show_page_borders",
            || Box::new(naviduck_er::actions::TogglePageBorders),
        )
        .target(Target::Panel),
        Spec::new(
            "diagram.toggle_snap_grid",
            G::View,
            "menu.snap_to_grid",
            || Box::new(naviduck_er::actions::ToggleSnapGrid),
        )
        .target(Target::Panel),
        Spec::new("diagram.zoom_in", G::View, "menu.zoom_in", || {
            Box::new(naviduck_er::actions::ZoomIn)
        })
        .target(Target::Panel),
        Spec::new("diagram.zoom_out", G::View, "menu.zoom_out", || {
            Box::new(naviduck_er::actions::ZoomOut)
        })
        .target(Target::Panel),
        Spec::new("diagram.reset_zoom", G::View, "menu.actual_size", || {
            Box::new(naviduck_er::actions::ResetZoom)
        })
        .target(Target::Panel),
        Spec::new("diagram.export_png", G::Tools, "menu.export_png", || {
            Box::new(naviduck_er::actions::ExportDiagramPng)
        })
        .target(Target::Panel),
        Spec::new("diagram.export_svg", G::Tools, "menu.export_svg", || {
            Box::new(naviduck_er::actions::ExportDiagramSvg)
        })
        .target(Target::Panel),
        Spec::new("diagram.export_jpg", G::Tools, "menu.export_jpg", || {
            Box::new(naviduck_er::actions::ExportDiagramJpg)
        })
        .target(Target::Panel),
        Spec::new("diagram.export_pdf", G::Tools, "menu.export_pdf", || {
            Box::new(naviduck_er::actions::ExportDiagramPdf)
        })
        .target(Target::Panel),
        Spec::new(
            "diagram.fullscreen_preview",
            G::View,
            "menu.fullscreen_preview",
            || Box::new(naviduck_er::actions::ToggleDiagramPresentation),
        )
        .target(Target::Panel),
        #[cfg(target_os = "macos")]
        Spec::new("diagram.print", G::File, "menu.print", || {
            Box::new(naviduck_er::actions::PrintDiagram)
        })
        .shortcut("cmd-p")
        .target(Target::Panel),
        Spec::new("file.open_uri", G::File, "menu.open_uri", || {
            Box::new(OpenUri)
        })
        .shortcut("cmd-u"),
        Spec::new("file.run_sql_file", G::File, "menu.run_sql_file", || {
            Box::new(RunSqlFile::default())
        })
        .target(Target::Workspace)
        .keywords(&["sql", "run", "execute", "script", "migrate"]),
        Spec::new("file.import_wizard", G::File, "menu.import_wizard", || {
            Box::new(OpenImportWizard::default())
        })
        .target(Target::Workspace)
        .keywords(&["import", "csv", "xlsx", "json", "migrate"]),
        Spec::new("file.export_wizard", G::File, "menu.export_wizard", || {
            Box::new(OpenExportWizard::default())
        })
        .target(Target::Workspace)
        .keywords(&["export", "csv", "xlsx", "json", "migrate"]),
        Spec::new(
            "file.manage_connections",
            G::File,
            "menu.manage_connections",
            || Box::new(ManageConnections),
        ),
        Spec::new("file.close_tab", G::Tabs, "menu.close_tab", || {
            Box::new(naviduck_ui::tabs::CloseTab)
        })
        .shortcut("cmd-w")
        .target(Target::Tab),
        Spec::new("file.close_window", G::File, "menu.close_window", || {
            Box::new(CloseWindow)
        })
        .shortcut("shift-cmd-w"),
        Spec::new("tab.next", G::Tabs, "menu.next_tab", || {
            Box::new(naviduck_ui::tabs::NextTab)
        })
        .shortcut("cmd-}")
        .target(Target::Tab),
        Spec::new("tab.previous", G::Tabs, "menu.previous_tab", || {
            Box::new(naviduck_ui::tabs::PrevTab)
        })
        .shortcut("cmd-{")
        .target(Target::Tab),
        // Favorites and recent objects
        Spec::new("favorites.add_active", G::File, "menu.add_favorite", || {
            Box::new(AddActiveToFavorites)
        })
        .target(Target::Tab),
        Spec::new("favorites.clear", G::File, "menu.clear_favorites", || {
            Box::new(ClearFavorites)
        }),
        Spec::new(
            "favorites.clear_recent",
            G::File,
            "menu.clear_recent",
            || Box::new(ClearRecent),
        ),
        // Edit and find
        Spec::new(
            "edit.paste_from_stack",
            G::Edit,
            "menu.paste_from_stack",
            || Box::new(naviduck_query::PasteFromStack),
        )
        .target(Target::Panel),
        Spec::new("edit.find", G::Edit, "menu.find_find", || {
            Box::new(naviduck_grid::ShowFind)
        })
        .shortcut("cmd-f")
        .target(Target::Panel),
        Spec::new("edit.replace", G::Edit, "menu.find_replace", || {
            Box::new(naviduck_grid::ShowReplace)
        })
        .shortcut("alt-cmd-f")
        .target(Target::Panel),
        Spec::new("edit.find_next", G::Edit, "menu.find_next", || {
            Box::new(naviduck_grid::FindNext)
        })
        .shortcut("cmd-g")
        .target(Target::Panel),
        Spec::new("edit.find_previous", G::Edit, "menu.find_previous", || {
            Box::new(naviduck_query::FindPrevious)
        })
        .shortcut("shift-cmd-g")
        .target(Target::Panel),
        Spec::new(
            "edit.update_outline",
            G::Edit,
            "menu.update_outline",
            || Box::new(naviduck_query::UpdateOutline),
        )
        .target(Target::Panel),
        // View
        Spec::new(
            "view.navigation_pane",
            G::View,
            "menu.show_navigation_pane",
            || Box::new(ToggleNavigator),
        )
        .shortcut("cmd-1"),
        Spec::new("view.info_pane", G::View, "menu.show_info_pane", || {
            Box::new(ToggleInfoPane)
        })
        .shortcut("cmd-2"),
        Spec::new("view.hide_groups", G::View, "menu.hide_groups", || {
            Box::new(ToggleHideGroups)
        }),
        Spec::new("view.filter_on_top", G::View, "menu.filter_on_top", || {
            Box::new(ToggleFilterOnTop)
        }),
        Spec::new("view.only_active", G::View, "menu.only_active", || {
            Box::new(ToggleOnlyActive)
        }),
        Spec::new("view.show_hidden", G::View, "menu.show_hidden", || {
            Box::new(ToggleShowHidden)
        }),
        Spec::new(
            "view.hide_object_groups",
            G::View,
            "menu.hide_object_groups",
            || Box::new(ToggleHideObjectGroups),
        ),
        Spec::new(
            "view.show_table_profile",
            G::View,
            "menu.show_table_profile",
            || Box::new(ToggleShowTableProfile),
        ),
        Spec::new("view.raw_data", G::View, "menu.raw_data", || {
            Box::new(naviduck_grid::ToggleRawData)
        })
        .target(Target::Panel),
        Spec::new("view.word_wrap", G::View, "menu.word_wrap", || {
            Box::new(naviduck_query::ToggleWordWrap)
        })
        .target(Target::Panel),
        Spec::new("view.zoom_in", G::View, "menu.zoom_in", || {
            Box::new(naviduck_query::ZoomIn)
        })
        .shortcut("cmd-=")
        .target(Target::Panel),
        Spec::new("view.zoom_out", G::View, "menu.zoom_out", || {
            Box::new(naviduck_query::ZoomOut)
        })
        .shortcut("cmd--")
        .target(Target::Panel),
        Spec::new("view.actual_size", G::View, "menu.actual_size", || {
            Box::new(naviduck_query::ActualSize)
        })
        .shortcut("cmd-0")
        .target(Target::Panel),
        Spec::new("view.results_below", G::View, "menu.results_below", || {
            Box::new(naviduck_query::ResultsBelow)
        })
        .target(Target::Panel),
        Spec::new(
            "view.results_beside",
            G::View,
            "menu.results_beside",
            || Box::new(naviduck_query::ResultsBeside),
        )
        .target(Target::Panel),
        Spec::new(
            "view.results_new_page",
            G::View,
            "menu.results_new_page",
            || Box::new(naviduck_query::ResultsNewPage),
        )
        .target(Target::Panel),
        Spec::new(
            "view.show_result_after_run",
            G::View,
            "menu.show_result_tab",
            || Box::new(naviduck_query::ShowResultAfterRun),
        )
        .target(Target::Panel),
        Spec::new(
            "view.show_messages_after_run",
            G::View,
            "menu.show_messages_tab",
            || Box::new(naviduck_query::ShowMessagesAfterRun),
        )
        .target(Target::Panel),
        Spec::new(
            "view.show_summary_after_run",
            G::View,
            "menu.show_summary_tab",
            || Box::new(naviduck_query::ShowSummaryAfterRun),
        )
        .target(Target::Panel),
        Spec::new("view.query_profile", G::View, "menu.show_profile", || {
            Box::new(naviduck_query::ToggleProfile)
        })
        .target(Target::Panel),
        Spec::new("view.history_date", G::View, "menu.history_date", || {
            Box::new(naviduck_query::ToggleHistoryDate)
        })
        .target(Target::Panel),
        Spec::new("view.history_time", G::View, "menu.history_time", || {
            Box::new(naviduck_query::ToggleHistoryTime)
        })
        .target(Target::Panel),
        Spec::new(
            "view.history_server",
            G::View,
            "menu.history_server",
            || Box::new(naviduck_query::ToggleHistoryServer),
        )
        .target(Target::Panel),
        Spec::new(
            "view.history_session",
            G::View,
            "menu.history_session",
            || Box::new(naviduck_query::ToggleHistorySession),
        )
        .target(Target::Panel),
        Spec::new("view.history_kind", G::View, "menu.history_kind", || {
            Box::new(naviduck_query::ToggleHistoryKind)
        })
        .target(Target::Panel),
        Spec::new(
            "view.history_elapsed",
            G::View,
            "menu.history_elapsed",
            || Box::new(naviduck_query::ToggleHistoryElapsed),
        )
        .target(Target::Panel),
        Spec::new("view.status_bar", G::View, "menu.show_status_bar", || {
            Box::new(ToggleStatusBar)
        }),
        Spec::new("view.toolbar", G::View, "menu.show_toolbar", || {
            Box::new(ToggleToolbar)
        })
        .shortcut("alt-cmd-t"),
        Spec::new("view.focus_mode", G::View, "menu.focus_mode", || {
            Box::new(ToggleFocusMode)
        }),
        Spec::new("view.full_screen", G::View, "menu.full_screen", || {
            Box::new(ToggleFullScreen)
        })
        .shortcut("ctrl-cmd-f"),
        // Query
        Spec::new("query.run", G::Query, "menu.run", || {
            Box::new(naviduck_query::Run)
        })
        .shortcut("cmd-r")
        .target(Target::Panel)
        .keywords(&["execute", "sql"]),
        Spec::new("query.run_current", G::Query, "menu.run_current", || {
            Box::new(naviduck_query::RunCurrent)
        })
        .shortcut("shift-cmd-r")
        .target(Target::Panel)
        .keywords(&["execute", "statement", "sql"]),
        Spec::new("query.stop", G::Query, "menu.stop", || {
            Box::new(naviduck_query::Stop)
        })
        .shortcut("cmd-.")
        .target(Target::Panel)
        .keywords(&["cancel", "sql"]),
        Spec::new("query.explain", G::Query, "menu.explain", || {
            Box::new(naviduck_query::Explain)
        })
        .target(Target::Panel)
        .keywords(&["plan", "sql"]),
        Spec::new(
            "query.continue_on_error",
            G::Query,
            "menu.continue_on_error",
            || Box::new(naviduck_query::ToggleContinueOnError),
        )
        .target(Target::Panel),
        Spec::new("query.keep_results", G::Query, "menu.keep_results", || {
            Box::new(naviduck_query::ToggleKeepResults)
        })
        .target(Target::Panel),
        Spec::new("query.builder", G::Query, "menu.query_builder", || {
            Box::new(naviduck_query::ToggleBuilder)
        })
        .shortcut("alt-cmd-b")
        .target(Target::Panel)
        .keywords(&["query builder", "visual", "select"]),
        // Format
        Spec::new(
            "format.comment_lines",
            G::Edit,
            "menu.comment_lines",
            || Box::new(naviduck_query::CommentLines),
        )
        .target(Target::Panel),
        Spec::new(
            "format.uncomment_lines",
            G::Edit,
            "menu.uncomment_lines",
            || Box::new(naviduck_query::UncommentLines),
        )
        .target(Target::Panel),
        Spec::new(
            "format.toggle_comment",
            G::Edit,
            "menu.toggle_comment",
            || Box::new(naviduck_query::ToggleComment),
        )
        .shortcut("cmd-/")
        .target(Target::Panel),
        Spec::new("format.upper_case", G::Edit, "menu.upper_case", || {
            Box::new(naviduck_query::UpperCase)
        })
        .target(Target::Panel),
        Spec::new("format.lower_case", G::Edit, "menu.lower_case", || {
            Box::new(naviduck_query::LowerCase)
        })
        .target(Target::Panel),
        Spec::new("format.beautify", G::Edit, "menu.beautify", || {
            Box::new(naviduck_query::Beautify)
        })
        .target(Target::Panel)
        .keywords(&["format", "sql"]),
        Spec::new(
            "format.beautify_options",
            G::Edit,
            "menu.beautify_options",
            || Box::new(naviduck_query::BeautifyOptionsDialog),
        )
        .target(Target::Panel),
        Spec::new("format.minify", G::Edit, "menu.minify", || {
            Box::new(naviduck_query::Minify)
        })
        .target(Target::Panel),
        // Table
        Spec::new(
            "table.begin_transaction",
            G::Table,
            "menu.begin_transaction",
            || Box::new(naviduck_grid::BeginTransaction),
        )
        .target(Target::Panel),
        Spec::new("table.commit_transaction", G::Table, "menu.commit", || {
            Box::new(naviduck_grid::CommitTransaction)
        })
        .target(Target::Panel),
        Spec::new(
            "table.rollback_transaction",
            G::Table,
            "menu.rollback",
            || Box::new(naviduck_grid::RollbackTransaction),
        )
        .target(Target::Panel),
        Spec::new("table.design", G::Table, "menu.design_table", || {
            Box::new(naviduck_app_state::actions::DesignTable { object: None })
        })
        .target(Target::Panel),
        Spec::new("table.query", G::Table, "menu.query_table", || {
            Box::new(naviduck_grid::QueryTable)
        })
        .shortcut("shift-cmd-y")
        .target(Target::Panel),
        Spec::new("table.toggle_filter", G::Table, "menu.show_filter", || {
            Box::new(naviduck_grid::ToggleFilter)
        })
        .shortcut("cmd-shift-f")
        .target(Target::Panel),
        Spec::new("table.sort_ascending", G::Table, "menu.sort_asc", || {
            Box::new(naviduck_grid::SortAscending)
        })
        .target(Target::Panel),
        Spec::new("table.sort_descending", G::Table, "menu.sort_desc", || {
            Box::new(naviduck_grid::SortDescending)
        })
        .target(Target::Panel),
        Spec::new("table.sort_none", G::Table, "menu.sort_none", || {
            Box::new(naviduck_grid::SortNone)
        })
        .target(Target::Panel),
        Spec::new("table.apply_filter", G::Table, "menu.apply_filter", || {
            Box::new(naviduck_grid::ApplyFilterSort)
        })
        .shortcut("ctrl-r")
        .target(Target::Panel),
        Spec::new("table.clear_filter", G::Table, "menu.clear_filter", || {
            Box::new(naviduck_grid::ClearFilterSort)
        })
        .target(Target::Panel),
        Spec::new("table.refresh", G::Table, "menu.refresh", || {
            Box::new(naviduck_grid::RefreshTable)
        })
        .shortcut("cmd-r")
        .target(Target::Panel),
        Spec::new("table.stop_loading", G::Table, "menu.stop", || {
            Box::new(naviduck_grid::StopLoad)
        })
        .shortcut("cmd-.")
        .target(Target::Panel),
        // Tools
        Spec::new(
            "tools.data_transfer",
            G::Tools,
            "menu.data_transfer",
            || Box::new(OpenDataTransfer::default()),
        )
        .icon("icons/arrow-left-right.svg")
        .shortcut("shift-cmd-t")
        .target(Target::Workspace)
        .keywords(&["transfer", "data", "migrate", "copy"]),
        Spec::new(
            "tools.data_generation",
            G::Tools,
            "menu.data_generation",
            || Box::new(OpenDataGeneration::default()),
        )
        .icon("icons/wand-sparkles.svg")
        .target(Target::Workspace)
        .keywords(&["data", "generation", "generate", "seed", "mock", "test"]),
        Spec::new(
            "tools.data_dictionary",
            G::Tools,
            "menu.data_dictionary",
            || Box::new(OpenDataDictionary::default()),
        )
        .icon("icons/book-open.svg")
        .target(Target::Workspace)
        .keywords(&["dictionary", "documentation", "html", "schema", "report"]),
        Spec::new("tools.data_sync", G::Tools, "menu.data_sync", || {
            Box::new(OpenDataSync::default())
        })
        .icon("icons/arrow-left-right.svg")
        .target(Target::Workspace)
        .keywords(&["sync", "synchronize", "data", "compare"]),
        Spec::new(
            "tools.structure_sync",
            G::Tools,
            "menu.structure_sync",
            || Box::new(OpenStructureSync::default()),
        )
        .icon("icons/arrow-left-right.svg")
        .target(Target::Workspace)
        .keywords(&["structure", "schema", "sync", "ddl", "compare", "migrate"]),
        Spec::new(
            "tools.dump_sql_file",
            G::Tools,
            "menu.dump_sql_file",
            || Box::new(DumpSqlFile::default()),
        )
        .target(Target::Workspace)
        .keywords(&["dump", "sql", "backup", "export", "migrate"]),
        Spec::new(
            "tools.restore_backup",
            G::Tools,
            "menu.restore_backup",
            || Box::new(OpenRestoreWindow::default()),
        )
        .target(Target::Workspace)
        .keywords(&["restore", "backup", "ndbak"]),
        Spec::new("tools.extract_sql", G::Tools, "menu.extract_sql", || {
            Box::new(OpenExtractSqlDialog::default())
        })
        .target(Target::Workspace)
        .keywords(&["extract", "sql", "backup", "ndbak"]),
        Spec::new("tools.console", G::Tools, "menu.console", || {
            Box::new(OpenConsole)
        })
        .shortcut("shift-cmd-c")
        .target(Target::Workspace),
        Spec::new("tools.history_log", G::Tools, "menu.history_log", || {
            Box::new(OpenHistoryLog)
        })
        .shortcut("shift-cmd-h")
        .target(Target::Workspace),
        Spec::new("tools.users", G::Tools, "menu.users", tool("users")).target(Target::Workspace),
        Spec::new(
            "tools.privileges",
            G::Tools,
            "menu.privileges",
            tool("privileges"),
        )
        .target(Target::Workspace),
        Spec::new(
            "tools.server_monitor",
            G::Tools,
            "menu.server_monitor",
            tool("monitor"),
        )
        .target(Target::Workspace),
        Spec::new(
            "tools.find_in_database",
            G::Tools,
            "menu.find_in_database",
            tool("find"),
        )
        .target(Target::Workspace),
        Spec::new(
            "er.reverse_database",
            G::Tools,
            "menu.reverse_database",
            || Box::new(ReverseDatabaseToModel::default()),
        )
        .icon("icons/arrow-left-right.svg")
        .target(Target::Workspace)
        .keywords(&["reverse", "engineering", "model", "database", "er"]),
        Spec::new("er.export_sql", G::Tools, "menu.export_model_sql", || {
            Box::new(ExportModelSql)
        })
        .icon("icons/file-code.svg")
        .target(Target::Panel)
        .keywords(&["forward", "export", "sql", "script", "model"]),
        Spec::new(
            "er.sync_model_to_db",
            G::Tools,
            "menu.sync_model_to_db",
            || Box::new(SyncModelToDatabase),
        )
        .icon("icons/arrow-left-right.svg")
        .target(Target::Panel)
        .keywords(&["sync", "forward", "model", "database"]),
        Spec::new(
            "er.sync_db_to_model",
            G::Tools,
            "menu.sync_db_to_model",
            || Box::new(SyncDatabaseToModel),
        )
        .icon("icons/arrow-left-right.svg")
        .target(Target::Panel)
        .keywords(&["sync", "reverse", "database", "model"]),
        Spec::new(
            "er.compare_workspaces",
            G::Tools,
            "menu.compare_model_workspaces",
            || Box::new(CompareModelWorkspaces),
        )
        .icon("icons/arrow-left-right.svg")
        .target(Target::Panel)
        .keywords(&["compare", "diff", "workspace", "model"]),
        Spec::new("er.convert_model", G::Tools, "menu.convert_model", || {
            Box::new(ConvertModel)
        })
        .icon("icons/workflow.svg")
        .target(Target::Panel)
        .keywords(&["convert", "model", "conceptual", "logical", "physical"]),
        // Window
        Spec::new("window.minimize", G::Window, "menu.minimize", || {
            Box::new(Minimize)
        })
        .shortcut("cmd-m"),
        Spec::new("window.zoom", G::Window, "menu.zoom", || Box::new(Zoom)),
        Spec::new(
            "window.reset_layout",
            G::Window,
            "menu.reset_layout",
            || Box::new(ResetLayout),
        ),
        Spec::new(
            "window.show_main",
            G::Window,
            "menu.show_main_window",
            || Box::new(ShowMainWindow),
        ),
        Spec::new(
            "window.bring_all_to_front",
            G::Window,
            "menu.bring_all_to_front",
            || Box::new(BringAllToFront),
        ),
        // Help
        Spec::new("help.open", G::Help, "menu.naviduck_help", || {
            Box::new(OpenHelp)
        }),
        Spec::new("help.report_issue", G::Help, "menu.report_issue", || {
            Box::new(ReportIssue)
        }),
    ]
}

pub(crate) fn init(cx: &mut App) {
    let commands = commands();
    let registry = &mut cx.global_mut::<CommandRegistry>().0;
    for spec in commands {
        let info = CommandInfo::new(
            spec.group,
            CommandTitle::localized(spec.title, translated_title),
            spec.action,
        )
        .target(spec.target)
        .keywords(spec.keywords);
        let info = match spec.shortcut {
            Some(shortcut) => info.shortcut(shortcut),
            None => info,
        };
        let info = match spec.icon {
            Some(icon) => info.icon(icon),
            None => info,
        };
        registry
            .register(spec.id, Source::Builtin, info)
            .unwrap_or_else(|error| panic!("built-in command catalogue: {error}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_ids_and_shortcuts_are_well_formed() {
        let commands = commands();
        assert_eq!(
            commands
                .iter()
                .map(|command| command.id)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            commands.len(),
            "command ids must be unique"
        );
        for command in commands {
            assert!(!command.id.is_empty());
            assert!(
                command.id.contains('.'),
                "{} must use a namespace",
                command.id
            );
            assert!(
                !command.title.is_empty(),
                "{} must have a title",
                command.id
            );
            if let Some(shortcut) = command.shortcut {
                gpui_kit::Keystroke::parse_with_os(shortcut, gpui_kit::OperatingSystem::Mac)
                    .unwrap_or_else(|error| {
                        panic!("{} has an invalid shortcut: {error}", command.id)
                    });
            }
            assert!(
                !(command.action)().name().is_empty(),
                "{} must build an action",
                command.id
            );
        }
    }
}
