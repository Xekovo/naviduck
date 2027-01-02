//! Context menus of the tree's rows and of its blank area.

use super::*;

impl NavigatorPanel {
    pub(crate) fn context_menu(node: Option<&Node>, cx: &App) -> NativeMenu {
        let new_conn = naviduck_session::DriverRegistry::all(cx).into_iter().fold(
            NativeMenu::new(),
            |m, d| {
                let info = d.info();
                m.menu(
                    gpui_kit::SharedString::from(info.name.clone()),
                    Box::new(NewConnectionOf {
                        driver: info.id.clone().into(),
                    }),
                )
            },
        );
        let refresh = |m: NativeMenu| {
            m.separator()
                .menu(t!("nav.refresh").to_string(), Box::new(Refresh))
        };
        let colors = naviduck_ui::tokens::CONNECTION_COLORS.iter().fold(
            NativeMenu::new()
                .menu(
                    t!("nav.color_none").to_string(),
                    Box::new(SetColor { color: None }),
                )
                .separator(),
            |m, c| {
                m.menu(
                    t!(format!("nav.color_{c}")).to_string(),
                    Box::new(SetColor {
                        color: Some((*c).into()),
                    }),
                )
            },
        );
        match node {
            None => refresh(
                NativeMenu::new()
                    .submenu(t!("nav.new_connection").to_string(), new_conn)
                    .menu(t!("nav.new_group").to_string(), Box::new(NewGroup))
                    .separator()
                    .menu(
                        t!("nav.import_connections").to_string(),
                        Box::new(ImportConnections),
                    ),
            ),
            Some(Node::Group(_)) => refresh(
                NativeMenu::new()
                    .submenu(t!("nav.new_connection").to_string(), new_conn)
                    .menu(t!("nav.new_group").to_string(), Box::new(NewGroup))
                    .menu(t!("nav.rename_group").to_string(), Box::new(RenameGroup))
                    .menu(t!("nav.delete_group").to_string(), Box::new(DeleteGroup)),
            ),
            Some(Node::Connection(id)) => {
                let open = Sessions::global(cx).read(cx).state(id).is_open();
                let groups = ConnectionStore::global(cx).read(cx).groups().to_vec();
                let move_menu = groups.iter().fold(
                    NativeMenu::new()
                        .menu(
                            t!("nav.top_level").to_string(),
                            Box::new(MoveToGroup { group: None }),
                        )
                        .separator(),
                    |m, g| {
                        m.menu(
                            g.name.clone(),
                            Box::new(MoveToGroup {
                                group: Some(g.id.clone().into()),
                            }),
                        )
                    },
                );
                let menu = if open {
                    NativeMenu::new()
                        .menu(
                            t!("nav.close_connection").to_string(),
                            Box::new(CloseConnection),
                        )
                        .menu(
                            t!("nav.reopen_connection").to_string(),
                            Box::new(ReopenConnectionId::new(id.clone())),
                        )
                } else {
                    NativeMenu::new().menu(
                        t!("nav.open_connection").to_string(),
                        Box::new(OpenConnection),
                    )
                };
                let menu = menu.separator().menu(
                    t!("nav.edit_connection").to_string(),
                    Box::new(EditConnection),
                );
                let mysql = Sessions::global(cx)
                    .read(cx)
                    .dialect(id)
                    .is_some_and(|d| d.features().switches_database);
                let menu = if open && mysql {
                    menu.menu(t!("nav.reload").to_string(), Box::new(ReloadConnection))
                } else {
                    menu
                };
                let menu = if open {
                    let menu = menu.menu_with_disabled(
                        t!("nav.new_database").to_string(),
                        true,
                        Box::new(Refresh),
                    );
                    if super::is_key_value(id, cx) {
                        // Redis has no SQL query editor; the command console replaces both entries.
                        menu.menu(
                            t!("nav.console").to_string(),
                            Box::new(KeyConsole {
                                connection: id.clone().into(),
                            }),
                        )
                    } else if super::is_document(id, cx) {
                        // Document connections use the MongoDB command console.
                        menu.menu(
                            t!("nav.console").to_string(),
                            Box::new(DocConsole {
                                connection: id.clone().into(),
                                database: None,
                            }),
                        )
                    } else {
                        menu.menu(t!("nav.new_query").to_string(), Box::new(NewQuery))
                            .menu(t!("nav.console").to_string(), Box::new(OpenConsole))
                            .separator()
                            .menu(
                                t!("nav.run_sql_file").to_string(),
                                Box::new(RunSqlFile {
                                    scope: Some(Scope::new(id.clone(), String::new(), None)),
                                    path: None,
                                }),
                            )
                            .menu(
                                t!("nav.reverse_database").to_string(),
                                Box::new(ReverseDatabaseToModel {
                                    scope: Some(Scope::new(id.clone(), String::new(), None)),
                                }),
                            )
                    }
                } else {
                    menu.submenu(t!("nav.new_connection").to_string(), new_conn)
                        .menu(
                            t!("nav.duplicate_connection").to_string(),
                            Box::new(DuplicateConnection),
                        )
                        .menu(
                            t!("nav.delete_connection").to_string(),
                            Box::new(DeleteConnection),
                        )
                };
                let conn = ConnectionStore::global(cx).read(cx).get(id);
                let starred = conn.is_some_and(|c| c.starred);
                let star = if starred {
                    t!("nav.unstar")
                } else {
                    t!("nav.star")
                };
                // F-CONN-021
                let profiles = conn.map_or(NativeMenu::new(), |c| {
                    c.profile_names()
                        .fold(NativeMenu::new(), |m, n| {
                            let label = if n.is_empty() {
                                t!("nav.profile_default").to_string()
                            } else {
                                n.to_string()
                            };
                            m.menu_with_check(
                                label,
                                n == c.active_profile_name(),
                                Box::new(SwitchProfile {
                                    name: n.to_string().into(),
                                }),
                            )
                        })
                        .separator()
                        .menu(t!("nav.new_profile").to_string(), Box::new(NewProfile))
                        .menu_with_disabled(
                            t!("nav.delete_profile").to_string(),
                            c.profiles.len() <= 1,
                            Box::new(DeleteProfile),
                        )
                });
                let mut menu = menu
                    .separator()
                    .submenu(t!("nav.color").to_string(), colors)
                    .menu(star.to_string(), Box::new(ToggleStar))
                    .submenu(t!("nav.switch_profile").to_string(), profiles);
                if !open {
                    menu = menu.submenu(t!("nav.move_to_group").to_string(), move_menu);
                }
                refresh(append_plugin_menus(menu, "navigator.connection", cx))
            }
            // Items of later milestones (designers M4, queries M3, SQL files M6) are disabled
            Some(Node::Database(conn, db)) if super::is_key_value(conn, cx) => {
                refresh(append_plugin_menus(
                    NativeMenu::new()
                        .menu(t!("nav.open_database").to_string(), Box::new(OpenDatabase))
                        .menu(
                            t!("nav.close_database").to_string(),
                            Box::new(CloseDatabase),
                        )
                        .separator()
                        .menu(t!("nav.new_key").to_string(), Box::new(NewKey)),
                    "navigator.database",
                    cx,
                ))
            }
            Some(Node::Database(conn, db)) if super::is_document(conn, cx) => {
                refresh(append_plugin_menus(
                    NativeMenu::new()
                        .menu(t!("nav.open_database").to_string(), Box::new(OpenDatabase))
                        .menu(
                            t!("nav.close_database").to_string(),
                            Box::new(CloseDatabase),
                        )
                        .separator()
                        .menu(
                            t!("nav.new_collection").to_string(),
                            Box::new(NewCollection),
                        )
                        .menu(
                            t!("nav.console").to_string(),
                            Box::new(DocConsole {
                                connection: conn.clone().into(),
                                database: Some(db.clone().into()),
                            }),
                        ),
                    "navigator.database",
                    cx,
                ))
            }
            Some(Node::Database(conn, db)) => {
                let dialect = Sessions::global(cx).read(cx).dialect(conn);
                let features = dialect.as_ref().map(|d| d.features());
                let mysql = features.is_some_and(|f| f.inline_table_options);
                let postgres = features.is_some_and(|f| f.has_schemas);
                let sqlite = features.is_some_and(|f| f.rebuilds_tables);
                let definitions = dialect
                    .as_ref()
                    .is_some_and(|d| d.definition_family().is_some());
                let scope = Scope::new(conn.clone(), db.clone(), None);
                let mut menu = NativeMenu::new()
                    .menu(t!("nav.open_database").to_string(), Box::new(OpenDatabase))
                    .menu(
                        t!("nav.close_database").to_string(),
                        Box::new(CloseDatabase),
                    )
                    .separator()
                    .menu_with_disabled(
                        t!("nav.new_database").to_string(),
                        !(definitions && (mysql || postgres)),
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: "database".into(),
                            name: None,
                        }),
                    )
                    .menu_with_disabled(
                        t!("nav.edit_database").to_string(),
                        !(definitions && (mysql || postgres)),
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: "database".into(),
                            name: Some(db.clone().into()),
                        }),
                    )
                    .menu_with_disabled(
                        t!("nav.attach_database").to_string(),
                        !sqlite,
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: "attach".into(),
                            name: None,
                        }),
                    )
                    .menu_with_disabled(
                        t!("nav.detach_database").to_string(),
                        !sqlite || db.eq_ignore_ascii_case("main"),
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: "detach".into(),
                            name: Some(db.clone().into()),
                        }),
                    );
                if let Some(sql) = dialect.as_ref().and_then(|d| d.master_table_sql(db)) {
                    menu = menu.menu(
                        t!("nav.view_master").to_string(),
                        Box::new(NewQueryText {
                            connection: conn.clone().into(),
                            database: db.clone().into(),
                            schema: None,
                            sql: sql.into(),
                        }),
                    );
                }
                if let Some(d) = dialect.as_ref() {
                    menu = with_maintain(menu, d.as_ref(), &scope, None);
                }
                let menu = menu
                    .menu_with_disabled(
                        t!("nav.delete_database").to_string(),
                        true,
                        Box::new(Refresh),
                    )
                    .separator()
                    .menu(t!("nav.new_query").to_string(), Box::new(NewQuery))
                    .menu_with_disabled(
                        t!("nav.run_sql_file").to_string(),
                        dialect.is_none(),
                        Box::new(RunSqlFile {
                            scope: Some(scope.clone()),
                            path: None,
                        }),
                    );
                let menu = with_dump_sql(menu, &scope, Vec::new(), dialect.is_some());
                let menu = with_transfer_wizards(
                    menu,
                    &scope,
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    dialect.is_some(),
                    dialect.is_some(),
                    dialect.is_some(),
                )
                .menu_with_disabled(
                    t!("nav.data_generation").to_string(),
                    dialect.is_none(),
                    Box::new(OpenDataGeneration {
                        scope: Some(scope.clone()),
                        tables: Vec::new(),
                    }),
                )
                .menu_with_disabled(
                    t!("nav.data_dictionary").to_string(),
                    dialect.is_none(),
                    Box::new(OpenDataDictionary {
                        scope: Some(scope.clone()),
                    }),
                )
                .menu_with_disabled(
                    t!("nav.data_sync").to_string(),
                    dialect.is_none(),
                    Box::new(OpenDataSync {
                        source: Some(scope.clone()),
                        target: None,
                    }),
                )
                .menu_with_disabled(
                    t!("nav.structure_sync").to_string(),
                    !dialect
                        .as_ref()
                        .is_some_and(|d| d.features().table_designer),
                    Box::new(OpenStructureSync {
                        source: Some(scope.clone()),
                        target: None,
                    }),
                );
                let menu = if dialect.is_some() {
                    menu.separator().menu(
                        t!("nav.reverse_database").to_string(),
                        Box::new(ReverseDatabaseToModel {
                            scope: Some(scope.clone()),
                        }),
                    )
                } else {
                    menu
                };
                refresh(append_plugin_menus(menu, "navigator.database", cx))
            }
            Some(Node::Schema(scope)) => {
                let dialect = Sessions::global(cx).read(cx).dialect(&scope.connection);
                let menu = NativeMenu::new()
                    .menu_with_disabled(
                        t!("nav.new_schema").to_string(),
                        !dialect
                            .as_ref()
                            .is_some_and(|d| d.definition_family().is_some()),
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: "schema".into(),
                            name: None,
                        }),
                    )
                    .menu_with_disabled(
                        t!("nav.edit_schema").to_string(),
                        !dialect
                            .as_ref()
                            .is_some_and(|d| d.definition_family().is_some()),
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: "schema".into(),
                            name: scope.schema.clone().map(Into::into),
                        }),
                    )
                    .menu(t!("nav.new_query").to_string(), Box::new(NewQuery))
                    .separator()
                    .menu_with_disabled(
                        t!("nav.run_sql_file").to_string(),
                        dialect.is_none(),
                        Box::new(RunSqlFile {
                            scope: Some(scope.clone()),
                            path: None,
                        }),
                    );
                let menu = with_dump_sql(menu, scope, Vec::new(), dialect.is_some());
                let menu = with_transfer_wizards(
                    menu,
                    scope,
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    dialect.is_some(),
                    dialect.is_some(),
                    dialect.is_some(),
                )
                .menu_with_disabled(
                    t!("nav.data_generation").to_string(),
                    dialect.is_none(),
                    Box::new(OpenDataGeneration {
                        scope: Some(scope.clone()),
                        tables: Vec::new(),
                    }),
                )
                .menu_with_disabled(
                    t!("nav.data_dictionary").to_string(),
                    dialect.is_none(),
                    Box::new(OpenDataDictionary {
                        scope: Some(scope.clone()),
                    }),
                )
                .menu_with_disabled(
                    t!("nav.data_sync").to_string(),
                    dialect.is_none(),
                    Box::new(OpenDataSync {
                        source: Some(scope.clone()),
                        target: None,
                    }),
                )
                .menu_with_disabled(
                    t!("nav.structure_sync").to_string(),
                    !dialect
                        .as_ref()
                        .is_some_and(|d| d.features().table_designer),
                    Box::new(OpenStructureSync {
                        source: Some(scope.clone()),
                        target: None,
                    }),
                );
                let menu = if dialect.is_some() {
                    menu.separator().menu(
                        t!("nav.reverse_database").to_string(),
                        Box::new(ReverseDatabaseToModel {
                            scope: Some(scope.clone()),
                        }),
                    )
                } else {
                    menu
                };
                refresh(menu)
            }
            Some(Node::Category(scope, k)) if *k == ObjectKind::Backup => refresh(
                NativeMenu::new()
                    .menu(
                        t!("nav.new_backup").to_string(),
                        Box::new(OpenBackupWindow {
                            scope: Some(scope.clone()),
                        }),
                    )
                    .menu(
                        t!("nav.restore_backup_from").to_string(),
                        Box::new(OpenRestoreWindow {
                            scope: Some(scope.clone()),
                            path: None,
                            name: None,
                        }),
                    )
                    .menu(
                        t!("nav.extract_sql_from").to_string(),
                        Box::new(OpenExtractSqlDialog {
                            scope: Some(scope.clone()),
                            path: None,
                            name: None,
                        }),
                    )
                    .separator()
                    .menu(t!("nav.refresh").to_string(), Box::new(Refresh))
                    .separator()
                    .submenu(
                        t!("obj.manage_groups").to_string(),
                        NativeMenu::new()
                            .menu(t!("obj.new_vgroup").to_string(), Box::new(NewVirtualGroup)),
                    ),
            ),
            Some(Node::Category(scope, k)) => {
                let is_rel = Sessions::global(cx)
                    .read(cx)
                    .dialect(&scope.connection)
                    .is_some();
                let mut menu = NativeMenu::new().menu_with_disabled(
                    t!("obj.new_object", kind = kind_label(*k)).to_string(),
                    *k != ObjectKind::Query
                        && !Sessions::global(cx)
                            .read(cx)
                            .dialect(&scope.connection)
                            .is_some_and(|d| d.designs_object(*k)),
                    if *k == ObjectKind::Query {
                        Box::new(NewQuery)
                    } else if *k == ObjectKind::Table {
                        Box::new(NewTable)
                    } else {
                        Box::new(OpenDefinition {
                            scope: scope.clone(),
                            kind: k.key().into(),
                            name: None,
                        })
                    },
                );
                if matches!(*k, ObjectKind::Table | ObjectKind::View | ObjectKind::Query) {
                    menu = with_transfer_wizards(
                        menu.separator(),
                        scope,
                        None,
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        is_rel && *k == ObjectKind::Table,
                        is_rel,
                        is_rel && matches!(*k, ObjectKind::Table | ObjectKind::View),
                    );
                    if *k == ObjectKind::Table {
                        menu = menu.menu_with_disabled(
                            t!("nav.data_generation").to_string(),
                            !is_rel,
                            Box::new(OpenDataGeneration {
                                scope: Some(scope.clone()),
                                tables: Vec::new(),
                            }),
                        );
                    }
                }
                refresh(
                    menu.separator().submenu(
                        t!("obj.manage_groups").to_string(),
                        NativeMenu::new()
                            .menu(t!("obj.new_vgroup").to_string(), Box::new(NewVirtualGroup)),
                    ),
                )
            }
            Some(Node::VGroup(_, _, g)) => refresh(
                NativeMenu::new()
                    .menu(
                        t!("obj.rename").to_string(),
                        Box::new(RenameVirtualGroup {
                            group: g.clone().into(),
                        }),
                    )
                    .menu(
                        t!("nav.delete_group").to_string(),
                        Box::new(DeleteVirtualGroup {
                            group: g.clone().into(),
                        }),
                    ),
            ),
            Some(Node::Object(o)) => refresh(Self::object_menu(o, cx)),
            Some(Node::Key(scope, name)) => refresh(
                NativeMenu::new()
                    .menu(
                        t!("obj.open_kind", kind = t!("kind.key").to_string()).to_string(),
                        Box::new(OpenKey {
                            scope: scope.clone(),
                            key: name.clone().into(),
                        }),
                    )
                    .menu(t!("nav.new_key").to_string(), Box::new(NewKey))
                    .menu(t!("obj.rename").to_string(), Box::new(RenameKey))
                    .menu(
                        t!("obj.delete_kind", kind = t!("kind.key").to_string()).to_string(),
                        Box::new(DeleteKeys),
                    )
                    .menu(t!("obj.copy_name").to_string(), Box::new(CopyObjectNames)),
            ),
            Some(Node::Collection(scope, name)) => refresh(
                NativeMenu::new()
                    .menu(
                        t!("obj.open_kind", kind = t!("kind.collection").to_string()).to_string(),
                        Box::new(OpenCollection {
                            scope: scope.clone(),
                            collection: name.clone().into(),
                        }),
                    )
                    .menu(
                        t!("nav.new_collection").to_string(),
                        Box::new(NewCollection),
                    )
                    .menu(t!("obj.rename").to_string(), Box::new(RenameCollection))
                    .menu(
                        t!("obj.delete_kind", kind = t!("kind.collection").to_string()).to_string(),
                        Box::new(DeleteCollections),
                    )
                    .menu(t!("obj.copy_name").to_string(), Box::new(CopyObjectNames)),
            ),
            Some(Node::TableItem(table, Child::Fields, name)) => refresh(
                NativeMenu::new()
                    .menu_with_disabled(
                        t!("obj.design").to_string(),
                        !Sessions::global(cx)
                            .read(cx)
                            .dialect(&table.scope.connection)
                            .is_some_and(|d| d.features().table_designer),
                        Box::new(DesignField {
                            object: table.clone(),
                            column: name.clone().into(),
                        }),
                    )
                    .menu(
                        t!("obj.rename").to_string(),
                        Box::new(RenameColumn {
                            object: table.clone(),
                            column: name.clone().into(),
                        }),
                    ),
            ),
            Some(_) => NativeMenu::new().menu(t!("nav.refresh").to_string(), Box::new(Refresh)),
        }
    }

    /// Context menu of a saved query (30 §7).
    fn query_menu(o: &ObjectRef) -> NativeMenu {
        let kind = kind_label(o.kind);
        NativeMenu::new()
            .menu(
                t!("obj.open_kind", kind = kind).to_string(),
                Box::new(RunQuery { object: o.clone() }),
            )
            .menu(
                t!("obj.design_kind", kind = kind).to_string(),
                Box::new(OpenObject { object: o.clone() }),
            )
            .menu(
                t!("obj.new_object", kind = kind).to_string(),
                Box::new(NewQuery),
            )
            .menu(
                t!("obj.delete_kind", kind = kind).to_string(),
                Box::new(DeleteObjects),
            )
            .menu(t!("obj.rename").to_string(), Box::new(RenameObject))
            .menu(
                t!("obj.duplicate_query").to_string(),
                Box::new(DuplicateQuery),
            )
            .separator()
            .menu(
                t!("obj.open_external").to_string(),
                Box::new(OpenQueryExternally),
            )
            .menu(t!("obj.reveal").to_string(), Box::new(RevealQuery))
            .separator()
            .menu(
                t!("nav.export_wizard").to_string(),
                Box::new(OpenExportWizard {
                    scope: Some(o.scope.clone()),
                    tables: Vec::new(),
                    views: Vec::new(),
                    queries: vec![o.name.clone().into()],
                }),
            )
            .separator()
            .menu(t!("obj.copy_name").to_string(), Box::new(CopyObjectNames))
    }

    /// Context menu of a built-in `.ndbak` backup archive (90 §3.1).
    fn backup_menu(o: &ObjectRef) -> NativeMenu {
        let archive_path = naviduck_model::backups::path(&o.scope, &o.name);
        NativeMenu::new()
            .menu(
                t!("nav.restore_backup").to_string(),
                Box::new(OpenRestoreWindow {
                    scope: Some(o.scope.clone()),
                    path: Some(archive_path.clone()),
                    name: Some(o.name.clone()),
                }),
            )
            .menu(
                t!("nav.extract_sql").to_string(),
                Box::new(OpenExtractSqlDialog {
                    scope: Some(o.scope.clone()),
                    path: Some(archive_path),
                    name: Some(o.name.clone()),
                }),
            )
            .menu(
                t!("nav.new_backup").to_string(),
                Box::new(OpenBackupWindow {
                    scope: Some(o.scope.clone()),
                }),
            )
            .separator()
            .menu(t!("obj.rename").to_string(), Box::new(RenameObject))
            .menu(
                t!("obj.delete_kind", kind = kind_label(o.kind)).to_string(),
                Box::new(DeleteObjects),
            )
            .menu(t!("obj.reveal").to_string(), Box::new(RevealBackup))
            .separator()
            .menu(t!("obj.copy_name").to_string(), Box::new(CopyObjectNames))
    }

    /// Context menu of an object, shared with the objects tab.
    pub(crate) fn object_menu(o: &ObjectRef, cx: &App) -> NativeMenu {
        if o.kind == ObjectKind::Query {
            return Self::query_menu(o);
        }
        if o.kind == ObjectKind::Backup {
            return Self::backup_menu(o);
        }
        let d = Sessions::global(cx).read(cx).dialect(&o.scope.connection);
        let d = d.as_ref();
        let kind = kind_label(o.kind);
        let droppable = d.and_then(|d| d.drop_keyword(o.kind)).is_some();
        let renamable = d
            .and_then(|d| d.rename_object(&o.scope, o.kind, &o.name, &o.name))
            .is_some();
        let designable = d.is_some_and(|d| d.designs_object(o.kind));
        let mut menu = NativeMenu::new()
            .menu(
                t!("obj.open_kind", kind = kind).to_string(),
                Box::new(OpenObject { object: o.clone() }),
            )
            .menu_with_disabled(
                t!("obj.design_kind", kind = kind).to_string(),
                !designable,
                if o.kind == ObjectKind::Table {
                    Box::new(DesignTable {
                        object: Some(o.clone()),
                    })
                } else {
                    Box::new(OpenObject { object: o.clone() })
                },
            )
            .menu_with_disabled(
                t!("obj.new_object", kind = kind).to_string(),
                !designable,
                if o.kind == ObjectKind::Table {
                    Box::new(NewTable)
                } else {
                    Box::new(OpenDefinition {
                        scope: o.scope.clone(),
                        kind: o.kind.key().into(),
                        name: None,
                    })
                },
            )
            .menu_with_disabled(
                t!("obj.delete_kind", kind = kind).to_string(),
                !droppable,
                Box::new(DeleteObjects),
            );
        if d.as_ref()
            .and_then(|d| d.refresh_materialized_view(&o.scope, &o.name, true))
            .is_some()
        {
            menu = menu
                .menu(
                    t!("obj.refresh_mview").to_string(),
                    Box::new(RefreshMaterializedView {
                        object: o.clone(),
                        with_data: true,
                    }),
                )
                .menu(
                    t!("obj.refresh_mview_empty").to_string(),
                    Box::new(RefreshMaterializedView {
                        object: o.clone(),
                        with_data: false,
                    }),
                );
        }
        if o.kind == ObjectKind::Table {
            if let Some(d) = d {
                menu = with_maintain(menu, d.as_ref(), &o.scope, Some(&o.name));
            }
            menu = menu.menu(t!("obj.empty_table").to_string(), Box::new(EmptyTables));
            if d.as_ref().is_none_or(|d| !d.features().exposes_rowid) {
                menu = menu.menu(
                    t!("obj.truncate_table").to_string(),
                    Box::new(TruncateTables),
                );
            }
            menu = menu.submenu(
                t!("obj.duplicate").to_string(),
                NativeMenu::new()
                    .menu(
                        t!("obj.duplicate_data").to_string(),
                        Box::new(DuplicateTable { with_data: true }),
                    )
                    .menu(
                        t!("obj.duplicate_structure").to_string(),
                        Box::new(DuplicateTable { with_data: false }),
                    ),
            );
            let mut dump_tables: Vec<SharedString> = crate::ops::selected_objects(cx)
                .into_iter()
                .filter(|item| item.kind == ObjectKind::Table && item.scope == o.scope)
                .map(|item| SharedString::from(item.name))
                .collect();
            if !dump_tables.iter().any(|name| name.as_ref() == o.name) {
                dump_tables = vec![o.name.clone().into()];
            }
            let transfer_tables: Vec<String> = dump_tables.iter().map(|s| s.to_string()).collect();
            menu = with_transfer_wizards(
                menu,
                &o.scope,
                Some(o.name.clone().into()),
                dump_tables.clone(),
                Vec::new(),
                Vec::new(),
                transfer_tables.clone(),
                d.is_some(),
                d.is_some(),
                d.is_some(),
            );
            menu = menu.menu_with_disabled(
                t!("nav.data_generation").to_string(),
                d.is_none(),
                Box::new(OpenDataGeneration {
                    scope: Some(o.scope.clone()),
                    tables: transfer_tables,
                }),
            );
            menu = with_dump_sql(menu, &o.scope, dump_tables, d.is_some());
        } else if matches!(o.kind, ObjectKind::View | ObjectKind::MaterializedView) {
            let mut export_views: Vec<SharedString> = crate::ops::selected_objects(cx)
                .into_iter()
                .filter(|item| item.kind == o.kind && item.scope == o.scope)
                .map(|item| SharedString::from(item.name))
                .collect();
            if !export_views.iter().any(|name| name.as_ref() == o.name) {
                export_views = vec![o.name.clone().into()];
            }
            let transfer_views: Vec<String> = export_views.iter().map(|s| s.to_string()).collect();
            menu = with_transfer_wizards(
                menu,
                &o.scope,
                None,
                Vec::new(),
                export_views,
                Vec::new(),
                transfer_views,
                d.is_some(),
                d.is_some(),
                d.is_some(),
            );
        }
        let vgroups = VirtualGroups::global(cx).read(cx);
        let add = vgroups
            .groups_for(&o.scope, o.kind)
            .fold(NativeMenu::new(), |m, g| {
                m.menu(
                    g.name.clone(),
                    Box::new(AddToVirtualGroup {
                        group: g.id.clone().into(),
                    }),
                )
            });
        let has_groups = vgroups.groups_for(&o.scope, o.kind).next().is_some();
        let mut groups =
            NativeMenu::new().menu(t!("obj.new_vgroup").to_string(), Box::new(NewVirtualGroup));
        groups = if has_groups {
            groups.submenu(t!("obj.add_to_vgroup").to_string(), add)
        } else {
            groups.menu_with_disabled(t!("obj.add_to_vgroup").to_string(), true, Box::new(Refresh))
        };
        let grouped = vgroups.group_of(o).is_some();
        let menu = menu
            .menu_with_disabled(
                t!("obj.rename").to_string(),
                !renamable,
                Box::new(RenameObject),
            )
            .separator()
            .submenu(
                t!("obj.manage_groups").to_string(),
                groups.menu_with_disabled(
                    t!("obj.remove_from_vgroup").to_string(),
                    !grouped,
                    Box::new(RemoveFromVirtualGroup),
                ),
            )
            .menu(t!("obj.copy_name").to_string(), Box::new(CopyObjectNames));
        if o.kind == ObjectKind::Table {
            append_plugin_menus(menu, "navigator.table", cx)
        } else {
            menu
        }
    }
}

fn append_plugin_menus(menu: NativeMenu, slot: &str, cx: &App) -> NativeMenu {
    let items = naviduck_app_state::registry::plugin_menu_items(slot, cx);
    if items.is_empty() {
        return menu;
    }
    let mut menu = menu.separator();
    for item in items {
        menu = menu.menu_with_disabled(item.label.to_string(), !item.enabled, item.build_action());
    }
    menu
}

#[allow(clippy::too_many_arguments)]
fn with_transfer_wizards(
    menu: NativeMenu,
    scope: &Scope,
    import_table: Option<SharedString>,
    export_tables: Vec<SharedString>,
    export_views: Vec<SharedString>,
    export_queries: Vec<SharedString>,
    data_transfer_objects: Vec<String>,
    import_enabled: bool,
    export_enabled: bool,
    data_transfer_enabled: bool,
) -> NativeMenu {
    menu.menu_with_disabled(
        t!("nav.import_wizard").to_string(),
        !import_enabled,
        Box::new(OpenImportWizard {
            scope: Some(scope.clone()),
            table: import_table,
            paths: Vec::new(),
        }),
    )
    .menu_with_disabled(
        t!("nav.export_wizard").to_string(),
        !export_enabled,
        Box::new(OpenExportWizard {
            scope: Some(scope.clone()),
            tables: export_tables,
            views: export_views,
            queries: export_queries,
        }),
    )
    .menu_with_disabled(
        t!("nav.data_transfer").to_string(),
        !data_transfer_enabled,
        Box::new(OpenDataTransfer {
            source: Some(scope.clone()),
            target: None,
            objects: data_transfer_objects,
        }),
    )
}

fn with_dump_sql(
    menu: NativeMenu,
    scope: &Scope,
    tables: Vec<SharedString>,
    enabled: bool,
) -> NativeMenu {
    if !enabled {
        return menu.menu_with_disabled(
            t!("nav.dump_sql_file").to_string(),
            true,
            Box::new(Refresh),
        );
    }
    menu.submenu(
        t!("nav.dump_sql_file").to_string(),
        NativeMenu::new()
            .menu(
                t!("nav.dump_structure_and_data").to_string(),
                Box::new(DumpSqlFile {
                    scope: Some(scope.clone()),
                    tables: tables.clone(),
                    include_data: true,
                }),
            )
            .menu(
                t!("nav.dump_structure_only").to_string(),
                Box::new(DumpSqlFile {
                    scope: Some(scope.clone()),
                    tables,
                    include_data: false,
                }),
            ),
    )
}

fn with_maintain(
    menu: NativeMenu,
    dialect: &dyn Dialect,
    scope: &Scope,
    target: Option<&str>,
) -> NativeMenu {
    let jobs =
        naviduck_sql::security::maintenance(dialect, dialect.definition_family(), scope, target);
    if jobs.is_empty() {
        return menu;
    }
    let sub = jobs.into_iter().fold(NativeMenu::new(), |menu, job| {
        menu.menu(
            maintain_label(job.key),
            Box::new(RunMaintenance {
                connection: scope.connection.clone().into(),
                database: scope.database.clone().into(),
                sql: job.sql.into(),
            }),
        )
    });
    menu.submenu(t!("nav.maintain").to_string(), sub)
}

fn maintain_label(key: &str) -> String {
    match key {
        "analyze" => t!("nav.maintain_analyze").to_string(),
        "check" => t!("nav.maintain_check").to_string(),
        "optimize" => t!("nav.maintain_optimize").to_string(),
        "repair" => t!("nav.maintain_repair").to_string(),
        "vacuum" => t!("nav.maintain_vacuum").to_string(),
        "reindex" => t!("nav.maintain_reindex").to_string(),
        "integrity" => t!("nav.maintain_integrity").to_string(),
        _ => key.to_string(),
    }
}
