//! Shared M8 Source / Target Endpoint Picker cards (`SynchronizationGeneralModule` &
//! `DataTransferGeneralModule` layout, 80-data-transfer-sync.md §4.2).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, img,
};
use naviduck_app_state::actions::OpenConnectionId;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::Family;
use naviduck_model::connection::Connection;
use naviduck_model::object::Scope;
use naviduck_model::transfer::{DialectChoice, EndpointProfileRef, TransferTargetConfig};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::{ConnState, Sessions, SessionsEvent};
use naviduck_sql::dialect::Dialect;
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::FormRow;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

use crate::encoding::TextEncoding;
use crate::ui::bridge::default_export_dir;
use crate::ui::encoding_display_name;
use crate::ui::xfer_window::dispatch_in_main_window;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndpointSide {
    Source,
    Target,
}

impl EndpointSide {
    fn id_prefix(self) -> &'static str {
        match self {
            Self::Source => "ep-src",
            Self::Target => "ep-dst",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndpointMode {
    Connection,
    SqlFile,
}

#[derive(Clone)]
struct ConnChoice {
    id: String,
    label: String,
    is_deleted_placeholder: bool,
}

#[derive(Clone)]
pub(crate) struct SqlFormatChoice {
    pub label: String,
    pub dialect_key: Option<String>,
    pub dialect: Option<Arc<dyn Dialect>>,
}

/// Self-contained retained endpoint card (Source or Target), owning its `Select`/`Input` entities
/// and async database/schema discovery.
pub(crate) struct EndpointCard {
    side: EndpointSide,
    allow_file: bool,
    mode: EndpointMode,
    choices: Vec<ConnChoice>,
    connection_id: Option<String>,
    deleted_name_snapshot: Option<String>,
    deleted_id_snapshot: Option<String>,
    database: String,
    schema: Option<String>,
    databases: Vec<String>,
    schemas: Vec<String>,
    loading_dbs: bool,
    loading_schemas: bool,
    pending_auto_open: bool,
    meta_error: Option<String>,
    load_gen: u64,

    conn_select: Entity<SelectState<Vec<SharedString>>>,
    db_select: Entity<SelectState<Vec<SharedString>>>,
    schema_select: Entity<SelectState<Vec<SharedString>>>,

    // Target SqlFile controls
    file_path_input: Entity<InputState>,
    encoding_select: Entity<SelectState<Vec<SharedString>>>,
    dialect_choices: Vec<SqlFormatChoice>,
    dialect_select: Entity<SelectState<Vec<SharedString>>>,

    _subs: Vec<Subscription>,
}

impl EndpointCard {
    pub fn new(
        side: EndpointSide,
        allow_file: bool,
        prefill: Option<Scope>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let conn_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let db_select = cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let schema_select =
            cx.new(|cx| SelectState::new(Vec::<SharedString>::new(), None, window, cx));
        let file_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("transfer.xfer.endpoint.sql_path_placeholder").to_string())
        });
        let enc_labels: Vec<SharedString> = TextEncoding::EXPORT_CHOICES
            .iter()
            .copied()
            .map(encoding_display_name)
            .collect();
        let encoding_select = cx
            .new(|cx| SelectState::new(enc_labels, Some(IndexPath::default().row(0)), window, cx));

        let mut dialect_choices = vec![SqlFormatChoice {
            label: t!("transfer.xfer.endpoint.same_server_dialect").to_string(),
            dialect_key: None,
            dialect: None,
        }];
        if let Some(reg) = cx.try_global::<DriverRegistry>() {
            let mut seen_ids = std::collections::BTreeSet::new();
            for (_, _, drv) in reg.0.iter() {
                let info = drv.info();
                if info.family == Family::Relational
                    && let Some(d) = info.dialect.clone()
                {
                    let did = d.id().to_string();
                    if seen_ids.insert(did.clone()) {
                        dialect_choices.push(SqlFormatChoice {
                            label: info.name.clone(),
                            dialect_key: Some(did),
                            dialect: Some(d),
                        });
                    }
                }
            }
        }
        let d_labels: Vec<SharedString> = dialect_choices
            .iter()
            .map(|c| SharedString::from(c.label.clone()))
            .collect();
        let dialect_select =
            cx.new(|cx| SelectState::new(d_labels, Some(IndexPath::default().row(0)), window, cx));

        let subs = vec![
            cx.subscribe_in(
                &conn_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    this.on_conn_picked(window, cx);
                },
            ),
            cx.subscribe_in(
                &db_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    this.on_db_picked(window, cx);
                },
            ),
            cx.subscribe_in(
                &schema_select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, _window, cx| {
                    let SelectEvent::Confirm(_) = ev;
                    this.on_schema_picked(cx);
                },
            ),
            cx.subscribe(&file_path_input, |_, _, ev: &InputEvent, cx| {
                if matches!(
                    ev,
                    InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. }
                ) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &Sessions::global(cx),
                window,
                |this, _, ev: &SessionsEvent, window, cx| {
                    this.on_session_event(ev, window, cx);
                },
            ),
            cx.observe(&ConnectionStore::global(cx), |_, _, cx| {
                cx.notify();
            }),
        ];

        let mut card = Self {
            side,
            allow_file,
            mode: EndpointMode::Connection,
            choices: Vec::new(),
            connection_id: None,
            deleted_name_snapshot: None,
            deleted_id_snapshot: None,
            database: String::new(),
            schema: None,
            databases: Vec::new(),
            schemas: Vec::new(),
            loading_dbs: false,
            loading_schemas: false,
            pending_auto_open: false,
            meta_error: None,
            load_gen: 0,
            conn_select,
            db_select,
            schema_select,
            file_path_input,
            encoding_select,
            dialect_choices,
            dialect_select,
            _subs: subs,
        };
        card.rebuild_connection_choices(None, window, cx);
        if let Some(scope) = prefill {
            card.apply_scope(scope, window, cx);
        }
        card
    }

    pub fn mode(&self) -> EndpointMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: EndpointMode, cx: &mut Context<Self>) {
        if !self.allow_file && mode == EndpointMode::SqlFile {
            return;
        }
        self.mode = mode;
        cx.notify();
    }

    pub fn connection_id(&self) -> Option<&str> {
        self.connection_id.as_deref()
    }

    pub fn scope(&self) -> Option<Scope> {
        let cid = self.connection_id.as_ref()?.clone();
        if self.database.is_empty() {
            return None;
        }
        Some(Scope::new(cid, self.database.clone(), self.schema.clone()))
    }

    pub fn has_deleted_placeholder(&self) -> bool {
        self.deleted_name_snapshot.is_some()
    }

    pub fn is_loading(&self) -> bool {
        self.loading_dbs || self.loading_schemas
    }

    pub fn file_path(&self, cx: &App) -> String {
        self.file_path_input.read(cx).value().trim().to_string()
    }

    pub fn selected_encoding(&self, cx: &App) -> TextEncoding {
        let idx = self
            .encoding_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        TextEncoding::EXPORT_CHOICES
            .get(idx)
            .copied()
            .unwrap_or(TextEncoding::Utf8)
    }

    pub fn selected_dialect_choice(&self, cx: &App) -> DialectChoice {
        let idx = self
            .dialect_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        match self
            .dialect_choices
            .get(idx)
            .and_then(|c| c.dialect_key.clone())
        {
            None => DialectChoice::SameAsSource,
            Some(key) => DialectChoice::Custom { dialect_key: key },
        }
    }

    pub fn resolved_file_dialect(
        &self,
        src_dialect: Option<Arc<dyn Dialect>>,
        cx: &App,
    ) -> Option<Arc<dyn Dialect>> {
        let idx = self
            .dialect_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
            .unwrap_or(0);
        match self
            .dialect_choices
            .get(idx)
            .and_then(|c| c.dialect.clone())
        {
            Some(d) => Some(d),
            None => src_dialect,
        }
    }

    pub fn active_dialect(&self, cx: &App) -> Option<Arc<dyn Dialect>> {
        let cid = self.connection_id.as_deref()?;
        Sessions::global(cx).read(cx).dialect(cid).or_else(|| {
            ConnectionStore::global(cx)
                .read(cx)
                .get(cid)
                .and_then(|c| DriverRegistry::dialect(cx, &c.driver))
        })
    }

    pub fn driver_and_version(&self, cx: &App) -> (String, String) {
        let Some(cid) = self.connection_id.as_deref() else {
            return (String::new(), String::new());
        };
        let driver = ConnectionStore::global(cx)
            .read(cx)
            .get(cid)
            .map(|c| c.driver.clone())
            .unwrap_or_default();
        let version = match Sessions::global(cx).read(cx).state(cid) {
            ConnState::Open { version, .. } => version.clone(),
            _ => String::new(),
        };
        (driver, version)
    }

    pub fn to_profile_ref(&self, cx: &App) -> EndpointProfileRef {
        let Some(cid) = self.connection_id.as_ref() else {
            return EndpointProfileRef {
                connection_id: self.deleted_id_snapshot.clone().unwrap_or_default(),
                connection_name_snapshot: self.deleted_name_snapshot.clone().unwrap_or_default(),
                database: self.database.clone(),
                schema: self.schema.clone(),
            };
        };
        let conn_name = ConnectionStore::global(cx)
            .read(cx)
            .get(cid)
            .map(|c| c.name.clone())
            .or_else(|| self.deleted_name_snapshot.clone())
            .unwrap_or_default();
        EndpointProfileRef {
            connection_id: cid.clone(),
            connection_name_snapshot: conn_name,
            database: self.database.clone(),
            schema: self.schema.clone(),
        }
    }

    pub fn to_target_config(&self, cx: &App) -> TransferTargetConfig {
        match self.mode {
            EndpointMode::Connection => TransferTargetConfig::Connection(self.to_profile_ref(cx)),
            EndpointMode::SqlFile => TransferTargetConfig::SqlFile {
                path: self.file_path(cx),
                encoding: self.selected_encoding(cx).label().to_string(),
                dialect_choice: self.selected_dialect_choice(cx),
            },
        }
    }

    pub fn apply_profile_ref(
        &mut self,
        ep: &EndpointProfileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mode = EndpointMode::Connection;
        if ep.connection_id.is_empty() {
            self.load_gen += 1;
            self.connection_id = None;
            self.deleted_name_snapshot = None;
            self.deleted_id_snapshot = None;
            self.database.clear();
            self.schema = None;
            self.databases.clear();
            self.schemas.clear();
            self.rebuild_connection_choices(None, window, cx);
            self.sync_db_select(window, cx);
            self.sync_schema_select(window, cx);
            cx.notify();
            return;
        }
        let exists = ConnectionStore::global(cx)
            .read(cx)
            .get(&ep.connection_id)
            .is_some();
        if exists {
            self.apply_scope(
                Scope::new(
                    ep.connection_id.clone(),
                    ep.database.clone(),
                    ep.schema.clone(),
                ),
                window,
                cx,
            );
        } else {
            self.load_gen += 1;
            self.connection_id = None;
            self.deleted_name_snapshot = Some(ep.connection_name_snapshot.clone());
            self.deleted_id_snapshot = Some(ep.connection_id.clone());
            self.database = ep.database.clone();
            self.schema = ep.schema.clone();
            self.databases.clear();
            self.schemas.clear();
            self.rebuild_connection_choices(
                Some((
                    ep.connection_id.clone(),
                    ep.connection_name_snapshot.clone(),
                )),
                window,
                cx,
            );
            self.sync_db_select(window, cx);
            self.sync_schema_select(window, cx);
            cx.notify();
        }
    }

    pub fn apply_target_config(
        &mut self,
        cfg: &TransferTargetConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cfg {
            TransferTargetConfig::Connection(endpoint) => {
                self.apply_profile_ref(endpoint, window, cx);
            }
            TransferTargetConfig::SqlFile {
                path,
                encoding,
                dialect_choice,
            } => {
                self.mode = EndpointMode::SqlFile;
                let path_s = path.clone();
                self.file_path_input
                    .update(cx, |s, cx| s.set_value(path_s, window, cx));
                if let Some(enc_idx) = TextEncoding::EXPORT_CHOICES
                    .iter()
                    .position(|e| e.label().eq_ignore_ascii_case(encoding))
                {
                    self.encoding_select.update(cx, |sel, cx| {
                        sel.set_selected_index(Some(IndexPath::default().row(enc_idx)), window, cx);
                    });
                }
                let d_idx = match dialect_choice {
                    DialectChoice::SameAsSource => 0,
                    DialectChoice::Custom { dialect_key } => self
                        .dialect_choices
                        .iter()
                        .position(|c| c.dialect_key.as_deref() == Some(dialect_key.as_str()))
                        .unwrap_or(0),
                };
                self.dialect_select.update(cx, |sel, cx| {
                    sel.set_selected_index(Some(IndexPath::default().row(d_idx)), window, cx);
                });
                cx.notify();
            }
        }
    }

    pub fn apply_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        self.load_gen += 1;
        self.deleted_name_snapshot = None;
        self.deleted_id_snapshot = None;
        self.connection_id = Some(scope.connection.clone());
        self.database = scope.database;
        self.schema = scope.schema;
        self.meta_error = None;
        self.rebuild_connection_choices(None, window, cx);
        self.ensure_open_or_load_dbs(window, cx);
        cx.notify();
    }

    fn rebuild_connection_choices(
        &mut self,
        deleted_entry: Option<(String, String)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let store = ConnectionStore::global(cx).read(cx);
        let sessions = Sessions::global(cx).read(cx);
        let mut conns: Vec<&Connection> = store
            .connections()
            .iter()
            .filter(|c| is_relational_conn(c, cx))
            .collect();
        conns.sort_by_key(|a| a.name.to_lowercase());

        self.choices.clear();
        if let Some((did, _dname)) = deleted_entry {
            self.choices.push(ConnChoice {
                id: did,
                label: t!("transfer.xfer.endpoint.deleted_placeholder").to_string(),
                is_deleted_placeholder: true,
            });
        }
        for c in conns {
            let state = sessions.state(&c.id);
            let label = if state.is_open() {
                c.name.clone()
            } else {
                t!("transfer.xfer.endpoint.not_open_suffix", name = c.name).to_string()
            };
            self.choices.push(ConnChoice {
                id: c.id.clone(),
                label,
                is_deleted_placeholder: false,
            });
        }

        let labels: Vec<SharedString> = self
            .choices
            .iter()
            .map(|c| SharedString::from(c.label.clone()))
            .collect();
        let selected = if self.deleted_id_snapshot.is_some() {
            Some(IndexPath::default().row(0))
        } else {
            self.connection_id
                .as_deref()
                .and_then(|cid| {
                    self.choices
                        .iter()
                        .position(|c| !c.is_deleted_placeholder && c.id == cid)
                })
                .map(|idx| IndexPath::default().row(idx))
        };
        self.conn_select.update(cx, |sel, cx| {
            sel.set_items(labels, window, cx);
            sel.set_selected_index(selected, window, cx);
        });
    }

    fn on_conn_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.conn_select.read(cx).selected_index(cx).map(|i| i.row) else {
            return;
        };
        let Some(choice) = self.choices.get(idx).cloned() else {
            return;
        };
        if choice.is_deleted_placeholder {
            return;
        }
        self.load_gen += 1;
        self.deleted_name_snapshot = None;
        self.deleted_id_snapshot = None;
        self.connection_id = Some(choice.id.clone());
        self.database = ConnectionStore::global(cx)
            .read(cx)
            .get(&choice.id)
            .and_then(|c| c.general.database.clone())
            .unwrap_or_default();
        self.schema = None;
        self.databases.clear();
        self.schemas.clear();
        self.meta_error = None;
        self.ensure_open_or_load_dbs(window, cx);
        cx.notify();
    }

    fn ensure_open_or_load_dbs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cid) = self.connection_id.clone() else {
            return;
        };
        let state = Sessions::global(cx).read(cx).state(&cid);
        match state {
            ConnState::Open { .. } => {
                self.pending_auto_open = false;
                self.load_databases(window, cx);
            }
            ConnState::Opening => {
                self.pending_auto_open = true;
            }
            ConnState::Closed | ConnState::Failed(_) => {
                self.pending_auto_open = true;
                dispatch_in_main_window(Box::new(OpenConnectionId { id: cid.into() }), cx);
            }
        }
    }

    fn retry_connect(&mut self, cx: &mut Context<Self>) {
        let Some(cid) = self.connection_id.clone() else {
            return;
        };
        self.meta_error = None;
        self.pending_auto_open = true;
        dispatch_in_main_window(Box::new(OpenConnectionId { id: cid.into() }), cx);
        cx.notify();
    }

    fn on_session_event(
        &mut self,
        ev: &SessionsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rebuild_connection_choices(
            self.deleted_id_snapshot
                .clone()
                .zip(self.deleted_name_snapshot.clone()),
            window,
            cx,
        );
        let Some(cid) = self.connection_id.as_deref() else {
            return;
        };
        match ev {
            SessionsEvent::Opened(id) if id == cid => {
                self.pending_auto_open = false;
                self.meta_error = None;
                self.load_databases(window, cx);
                cx.notify();
            }
            SessionsEvent::Failed(id, msg) if id == cid => {
                self.pending_auto_open = false;
                self.meta_error = Some(msg.clone());
                cx.notify();
            }
            SessionsEvent::Closed(id) | SessionsEvent::Reopening(id) if id == cid => {
                self.loading_dbs = false;
                self.loading_schemas = false;
                cx.notify();
            }
            _ => {}
        }
    }

    fn load_databases(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cid) = self.connection_id.clone() else {
            return;
        };
        let Some(dialect) = Sessions::global(cx).read(cx).dialect(&cid) else {
            return;
        };
        let Some(task) = Sessions::global(cx).read(cx).new_session(&cid, None) else {
            return;
        };
        self.loading_dbs = true;
        self.meta_error = None;
        let generation = self.load_gen;
        cx.spawn_in(window, async move |this, cx| {
            let res: Result<Vec<String>, String> = naviduck_db::runtime::spawn(async move {
                let mut res: Result<Vec<String>, String> = match task.await {
                    Ok(Ok(mut sess)) => {
                        let list = if let Some(rel) = sess.relational() {
                            rel.list_databases().await.map_err(|e| e.to_string())
                        } else {
                            Err("Not a relational session".into())
                        };
                        let _ = sess.close().await;
                        list
                    }
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(err) => Err(err.to_string()),
                };
                if let Ok(ref mut list) = res {
                    list.retain(|db| !dialect.is_system_database(db));
                }
                res
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update_in(cx, |card, window, cx| {
                if card.load_gen != generation {
                    return;
                }
                card.loading_dbs = false;
                match res {
                    Ok(dbs) => {
                        card.databases = dbs;
                        if card.database.is_empty()
                            || !card
                                .databases
                                .iter()
                                .any(|d| d.eq_ignore_ascii_case(&card.database))
                        {
                            card.database = card.databases.first().cloned().unwrap_or_default();
                        }
                        card.sync_db_select(window, cx);
                        card.load_schemas(window, cx);
                    }
                    Err(err) => {
                        card.meta_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_db_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.db_select.read(cx).selected_index(cx).map(|i| i.row) else {
            return;
        };
        let Some(db) = self.databases.get(idx).cloned() else {
            return;
        };
        self.database = db;
        self.load_schemas(window, cx);
        cx.notify();
    }

    fn load_schemas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cid) = self.connection_id.clone() else {
            return;
        };
        let Some(dialect) = Sessions::global(cx).read(cx).dialect(&cid) else {
            return;
        };
        if !dialect.features().has_schemas || self.database.is_empty() {
            self.schemas.clear();
            self.schema = None;
            self.sync_schema_select(window, cx);
            return;
        }
        let Some(task) = Sessions::global(cx)
            .read(cx)
            .new_session(&cid, Some(&self.database))
        else {
            return;
        };
        self.loading_schemas = true;
        let generation = self.load_gen;
        let db = self.database.clone();
        let dialect_bg = Arc::clone(&dialect);
        cx.spawn_in(window, async move |this, cx| {
            let res: Result<Vec<String>, String> = naviduck_db::runtime::spawn(async move {
                match task.await {
                    Ok(Ok(mut sess)) => {
                        let list = if let Some(rel) = sess.relational() {
                            let _ = naviduck_session::sessions::prepare_database(
                                rel,
                                dialect_bg.as_ref(),
                                &db,
                            )
                            .await;
                            rel.list_schemas()
                                .await
                                .map(|v| {
                                    v.into_iter()
                                        .filter(|s| !dialect_bg.is_system_schema(s))
                                        .collect()
                                })
                                .map_err(|e| e.to_string())
                        } else {
                            Ok(Vec::new())
                        };
                        let _ = sess.close().await;
                        list
                    }
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let _ =
                this.update_in(cx, |card, window, cx| {
                    if card.load_gen != generation {
                        return;
                    }
                    card.loading_schemas = false;
                    if let Ok(schemas) = res {
                        card.schemas = schemas;
                        if card.schema.as_deref().is_none_or(|cur| {
                            !card.schemas.iter().any(|s| s.eq_ignore_ascii_case(cur))
                        }) {
                            let def = dialect.default_schema();
                            card.schema = def
                                .and_then(|d| {
                                    card.schemas
                                        .iter()
                                        .find(|s| s.eq_ignore_ascii_case(d))
                                        .cloned()
                                })
                                .or_else(|| card.schemas.first().cloned());
                        }
                        card.sync_schema_select(window, cx);
                    }
                    cx.notify();
                });
        })
        .detach();
    }

    fn on_schema_picked(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self
            .schema_select
            .read(cx)
            .selected_index(cx)
            .map(|i| i.row)
        else {
            return;
        };
        if let Some(s) = self.schemas.get(idx).cloned() {
            self.schema = Some(s);
            cx.notify();
        }
    }

    fn sync_db_select(&mut self, window: &mut Window, cx: &mut App) {
        let labels: Vec<SharedString> = self
            .databases
            .iter()
            .map(|d| SharedString::from(d.clone()))
            .collect();
        let selected = self
            .databases
            .iter()
            .position(|d| d.eq_ignore_ascii_case(&self.database))
            .map(|idx| IndexPath::default().row(idx));
        self.db_select.update(cx, |sel, cx| {
            sel.set_items(labels, window, cx);
            sel.set_selected_index(selected, window, cx);
        });
    }

    fn sync_schema_select(&mut self, window: &mut Window, cx: &mut App) {
        let labels: Vec<SharedString> = self
            .schemas
            .iter()
            .map(|s| SharedString::from(s.clone()))
            .collect();
        let selected = self
            .schema
            .as_deref()
            .and_then(|cur| {
                self.schemas
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(cur))
            })
            .map(|idx| IndexPath::default().row(idx));
        self.schema_select.update(cx, |sel, cx| {
            sel.set_items(labels, window, cx);
            sel.set_selected_index(selected, window, cx);
        });
    }

    fn browse_sql_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.file_path(cx));
        let dir = current
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_export_dir);
        let suggested = current
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("transfer.sql")
            .to_string();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let input = self.file_path_input.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let txt = path.to_string_lossy().into_owned();
                let _ = input.update_in(cx, |s, window, cx| s.set_value(txt, window, cx));
            }
        })
        .detach();
    }

    fn info_summary(&self, cx: &App) -> String {
        if self.mode == EndpointMode::SqlFile {
            let d_idx = self
                .dialect_select
                .read(cx)
                .selected_index(cx)
                .map(|i| i.row)
                .unwrap_or(0);
            let d_label = self
                .dialect_choices
                .get(d_idx)
                .map(|c| c.label.as_str())
                .unwrap_or("-");
            return t!(
                "transfer.xfer.endpoint.info_file",
                path = self.file_path(cx),
                encoding = encoding_display_name(self.selected_encoding(cx)),
                dialect = d_label
            )
            .to_string();
        }
        if let (Some(dname), Some(did)) = (&self.deleted_name_snapshot, &self.deleted_id_snapshot) {
            return t!(
                "transfer.xfer.endpoint.deleted_info",
                name = dname,
                id = did
            )
            .to_string();
        }
        let Some(cid) = &self.connection_id else {
            return String::new();
        };
        let store = ConnectionStore::global(cx).read(cx);
        let Some(conn) = store.get(cid) else {
            return String::new();
        };
        let sessions = Sessions::global(cx).read(cx);
        let (version, status) = match sessions.state(cid) {
            ConnState::Open { version, .. } => (
                version.clone(),
                t!("transfer.xfer.endpoint.status_connected").to_string(),
            ),
            ConnState::Opening | ConnState::Closed => (
                "-".to_string(),
                t!("transfer.xfer.endpoint.status_closed").to_string(),
            ),
            ConnState::Failed(err) => (
                "-".to_string(),
                t!("transfer.xfer.endpoint.status_failed", err = err).to_string(),
            ),
        };
        let host = if let Some(f) = conn.general.file.as_ref().filter(|s| !s.is_empty()) {
            f.clone()
        } else {
            match conn.general.port {
                Some(port) => format!("{}:{port}", conn.general.host),
                None => conn.general.host.clone(),
            }
        };
        let profile = conn.active().name.clone();
        let profile = if profile.is_empty() {
            "-".to_string()
        } else {
            profile
        };
        let schema_part = match self.schema.as_deref().filter(|s| !s.is_empty()) {
            Some(s) => t!("transfer.xfer.endpoint.info_schema_part", schema = s).to_string(),
            None => String::new(),
        };
        t!(
            "transfer.xfer.endpoint.info_lines",
            conn = conn.name,
            driver = DriverRegistry::name(cx, &conn.driver),
            version = version,
            host = host,
            profile = profile,
            database = if self.database.is_empty() {
                "-"
            } else {
                &self.database
            },
            schema = schema_part,
            status = status
        )
        .to_string()
    }
}

impl Render for EndpointCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let prefix = self.side.id_prefix();
        let title = match self.side {
            EndpointSide::Source => t!("transfer.xfer.endpoint.source").to_string(),
            EndpointSide::Target => t!("transfer.xfer.endpoint.target").to_string(),
        };
        let has_schemas = self
            .active_dialect(cx)
            .is_some_and(|d| d.features().has_schemas);
        let conn_icon = self
            .connection_id
            .as_deref()
            .and_then(|cid| ConnectionStore::global(cx).read(cx).get(cid))
            .map(|c| DriverRegistry::icon(cx, &c.driver));
        let failed = self.connection_id.as_deref().is_some_and(|cid| {
            matches!(
                Sessions::global(cx).read(cx).state(cid),
                ConnState::Failed(_)
            )
        }) || self.meta_error.is_some();

        v_flex()
            .flex_1()
            .min_w_0()
            .p(tokens::form::MARGIN.rems())
            .gap(tokens::form::ROW_GAP.rems())
            .border_1()
            .border_color(p.separator)
            .rounded_md()
            .bg(p.window_bg)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap(tokens::form::ROW_GAP.rems())
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(p.label)
                            .child(title),
                    )
                    .when(self.allow_file, |row| {
                        let mode_idx = match self.mode {
                            EndpointMode::Connection => 0,
                            EndpointMode::SqlFile => 1,
                        };
                        row.child(
                            RadioGroup::horizontal(SharedString::from(format!("{prefix}-mode")))
                                .selected_index(Some(mode_idx))
                                .child(
                                    Radio::new(SharedString::from(format!("{prefix}-mode-conn")))
                                        .label(t!("transfer.xfer.endpoint.connection").to_string()),
                                )
                                .child(
                                    Radio::new(SharedString::from(format!("{prefix}-mode-file")))
                                        .label(t!("transfer.xfer.endpoint.file").to_string()),
                                )
                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                    let m = if *ix == 1 {
                                        EndpointMode::SqlFile
                                    } else {
                                        EndpointMode::Connection
                                    };
                                    this.set_mode(m, cx);
                                })),
                        )
                    }),
            )
            .when(self.mode == EndpointMode::Connection, |col| {
                col.child(
                    FormRow::new(
                        t!("transfer.xfer.endpoint.connection").to_string(),
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .items_center()
                            .when_some(conn_icon, |r, icon| {
                                r.child(
                                    img(naviduck_ui::assets::embedded_image(icon))
                                        .size(tokens::navigator::ROW_ICON.rems())
                                        .flex_shrink_0(),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Select::new(&self.conn_select).small()),
                            )
                            .when(self.is_loading() || self.pending_auto_open, |r| {
                                r.child(Spinner::new().small())
                            }),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("transfer.xfer.endpoint.database").to_string(),
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .items_center()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Select::new(&self.db_select)
                                        .small()
                                        .disabled(self.connection_id.is_none()),
                                ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("{prefix}-refresh-meta")))
                                    .ghost()
                                    .small()
                                    .icon(lucide("refresh-cw"))
                                    .disabled(self.connection_id.is_none())
                                    .tooltip(t!("transfer.xfer.endpoint.refresh_meta").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.load_databases(window, cx);
                                    })),
                            ),
                    )
                    .hug_label(),
                )
                .when(has_schemas, |inner| {
                    inner.child(
                        FormRow::new(
                            t!("transfer.xfer.endpoint.schema").to_string(),
                            Select::new(&self.schema_select)
                                .small()
                                .disabled(self.schemas.is_empty()),
                        )
                        .hug_label(),
                    )
                })
                .when(failed, |inner| {
                    inner.child(
                        h_flex().justify_end().child(
                            Button::new(SharedString::from(format!("{prefix}-retry-connect")))
                                .small()
                                .icon(lucide("rotate-ccw"))
                                .label(t!("transfer.xfer.endpoint.retry_connect").to_string())
                                .on_click(cx.listener(|this, _, _, cx| this.retry_connect(cx))),
                        ),
                    )
                })
            })
            .when(self.mode == EndpointMode::SqlFile, |col| {
                col.child(
                    FormRow::new(
                        t!("transfer.xfer.endpoint.sql_path_label").to_string(),
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.file_path_input).small()),
                            )
                            .child(
                                Button::new(SharedString::from(format!("{prefix}-browse-sql")))
                                    .small()
                                    .label(t!("transfer.xfer.endpoint.browse").to_string())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.browse_sql_file(window, cx);
                                    })),
                            ),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("transfer.xfer.endpoint.encoding_label").to_string(),
                        Select::new(&self.encoding_select).small(),
                    )
                    .hug_label(),
                )
                .child(
                    FormRow::new(
                        t!("transfer.xfer.endpoint.sql_format_label").to_string(),
                        Select::new(&self.dialect_select).small(),
                    )
                    .hug_label(),
                )
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(p.label)
                            .child(t!("transfer.xfer.endpoint.information").to_string()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{prefix}-info-scroll")))
                            .flex_1()
                            .min_h(tokens::transfer::PREVIEW_HEIGHT.rems())
                            .p(tokens::form::ROW_GAP.rems())
                            .border_1()
                            .border_color(p.separator)
                            .rounded_sm()
                            .bg(p.fill_tertiary)
                            .overflow_y_scrollbar()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(self.info_summary(cx)),
                    ),
            )
    }
}

/// Swaps the Source and Target `EndpointCard` entities cleanly using full profile snapshots.
pub(crate) fn swap_endpoint_cards(
    source: &Entity<EndpointCard>,
    target: &Entity<EndpointCard>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if target.read(cx).mode() == EndpointMode::SqlFile {
        return false;
    }
    let src_ref = source.read(cx).to_profile_ref(cx);
    let dst_ref = target.read(cx).to_profile_ref(cx);
    source.update(cx, |s, cx| s.apply_profile_ref(&dst_ref, window, cx));
    target.update(cx, |t, cx| t.apply_profile_ref(&src_ref, window, cx));
    true
}

/// Renders the two endpoint cards side-by-side with the center `36 × 36 pt` swap button.
pub(crate) fn render_endpoint_pair(
    source: &Entity<EndpointCard>,
    target: &Entity<EndpointCard>,
    swap_disabled: bool,
    on_swap: impl Fn(&mut Window, &mut App) + 'static,
    _cx: &App,
) -> impl IntoElement {
    let tip = if swap_disabled {
        t!("transfer.xfer.endpoint.swap_disabled_file").to_string()
    } else {
        t!("transfer.xfer.endpoint.swap_tooltip").to_string()
    };
    h_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(tokens::form::ROW_GAP.rems())
        .items_stretch()
        .child(source.clone())
        .child(
            v_flex()
                .w(tokens::transfer::WINDOW_FOOTER_HEIGHT.rems() * 0.75)
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .child(
                    Button::new("xfer-swap-endpoints")
                        .w(tokens::transfer::SWAP_BUTTON_SIZE.rems())
                        .h(tokens::transfer::SWAP_BUTTON_SIZE.rems())
                        .icon(lucide("arrow-left-right"))
                        .disabled(swap_disabled)
                        .tooltip(tip)
                        .on_click(move |_, window, cx| on_swap(window, cx)),
                ),
        )
        .child(target.clone())
}

fn is_relational_conn(conn: &Connection, cx: &App) -> bool {
    DriverRegistry::get(cx, &conn.driver).is_some_and(|d| d.info().family == Family::Relational)
}
