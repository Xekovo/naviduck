//! JS database driver bridge (`03-plugin-api.md` §9, M5 Slice 4).
//!
//! Translates `naviduck_db::{Driver, Session, Relational}` calls from Tokio background tasks
//! into `driver.request` events consumed by an active plugin's `next_event()` loop.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use futures::FutureExt as _;
use gpui_shell::{HostObject, HostValue};
use naviduck_db::driver::{
    CancelHandle, Column, ColumnInfo, DbError, DbResult, Driver, DriverInfo, ForeignKey,
    ObjectInfo, Relational, ResultSet, Session, TableChildren, export_column_from_sql_type,
};
use naviduck_db::log::Tag;
use naviduck_db::outline::{Outline, OutlineTable};
use naviduck_db::{BoxFuture, ConnectParams};
use naviduck_model::object::{ObjectKind, Scope};
use naviduck_model::plugins::PluginDriverDecl;
use naviduck_model::transfer::{ExportQueryPage, ExportValue};
use naviduck_sql::dialect::{
    ContextSelection, Dialect, DialectFeatures, ExplainStyle, TableOptionStyle,
};
use naviduck_sql::span::Lex;
use naviduck_util::sql_type::{TypeKind, type_kind};
use tokio::sync::watch;

use crate::bridge::{PluginBridge, StreamChunk, host_value_as_str, obj_get};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

/// Minimal SQL dialect for phase-1 JS relational drivers.
///
/// Table designer DDL generation is intentionally disabled (`table_designer: false`,
/// `definition_family: None`) per `03-plugin-api.md` §9.2 / §12.3.
#[derive(Debug)]
pub struct JsDialect {
    has_schemas: bool,
    prompt_prefix: String,
}

impl JsDialect {
    pub fn new(has_schemas: bool, prompt_prefix: impl Into<String>) -> Self {
        Self {
            has_schemas,
            prompt_prefix: prompt_prefix.into(),
        }
    }
}

impl Dialect for JsDialect {
    fn id(&self) -> &'static str {
        "plugin"
    }

    fn lex(&self) -> Lex {
        Lex::GENERIC
    }

    fn quote_ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn string_literal(&self, value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }

    fn qualify_prefix<'a>(&self, scope: &'a Scope) -> Option<&'a str> {
        if self.has_schemas {
            scope.schema.as_deref()
        } else {
            (!scope.database.is_empty()).then_some(scope.database.as_str())
        }
    }

    fn object_kinds(&self) -> &'static [ObjectKind] {
        &[ObjectKind::Table, ObjectKind::View]
    }

    fn begin_transaction(&self) -> &'static str {
        "BEGIN"
    }

    fn is_system_database(&self, _: &str) -> bool {
        false
    }

    fn is_system_schema(&self, _: &str) -> bool {
        false
    }

    fn extra_keywords(&self) -> &'static [&'static str] {
        &[]
    }

    fn extra_functions(&self) -> &'static [&'static str] {
        &[]
    }

    fn rename_object(
        &self,
        scope: &Scope,
        kind: ObjectKind,
        old: &str,
        new: &str,
    ) -> Option<String> {
        (kind == ObjectKind::Table).then(|| {
            format!(
                "ALTER TABLE {} RENAME TO {}",
                self.qualified(scope, old),
                self.quote_ident(new)
            )
        })
    }

    fn duplicate_table(
        &self,
        _: &Scope,
        _: &str,
        _: &str,
        _: bool,
        _: Option<&str>,
    ) -> Option<Vec<String>> {
        None
    }

    fn console_prompt(&self, _: &str, _: bool, continuation: bool) -> String {
        if continuation {
            "   ...>".into()
        } else {
            format!("{}>", self.prompt_prefix)
        }
    }

    fn context_selection(&self) -> ContextSelection {
        if self.has_schemas {
            ContextSelection::Schema
        } else {
            ContextSelection::Database
        }
    }

    fn features(&self) -> DialectFeatures {
        DialectFeatures {
            has_schemas: self.has_schemas,
            table_designer: false,
            ..DialectFeatures::default()
        }
    }

    fn table_option_style(&self) -> TableOptionStyle {
        TableOptionStyle::Clauses
    }

    fn explain_style(&self) -> ExplainStyle {
        ExplainStyle::TableAndJson
    }
}

/// Relational `Driver` implementation backed by an active QuickJS plugin.
pub struct JsDriver {
    local_id: String,
    info: DriverInfo,
    dialect: Arc<dyn Dialect>,
    bridge: PluginBridge,
}

impl JsDriver {
    pub fn from_decl(
        plugin_id: &str,
        decl: &PluginDriverDecl,
        icon_uri: Cow<'static, str>,
        bridge: PluginBridge,
    ) -> Self {
        let full_id = format!("{plugin_id}/{}", decl.id);
        let dialect: Arc<dyn Dialect> = Arc::new(JsDialect::new(decl.has_schemas, &decl.id));
        let supports_network = decl.supports_network.unwrap_or(!decl.file_based);
        let initial_database =
            decl.default_database.is_some() || decl.fields.iter().any(|f| f == "database");
        let default_host = decl.default_host.clone().unwrap_or_else(|| {
            if supports_network {
                "localhost".to_owned()
            } else {
                String::new()
            }
        });
        let default_user = decl.default_user.clone().unwrap_or_default();

        let info = DriverInfo {
            default_port: decl.default_port,
            icon: icon_uri,
            default_host: Some(Cow::Owned(default_host)),
            default_user: Some(Cow::Owned(default_user)),
            default_database: decl.default_database.clone().map(Cow::Owned),
            visible_fields: (!decl.fields.is_empty()).then(|| decl.fields.clone()),
            file_based: decl.file_based,
            supports_network,
            supports_ssl: decl.supports_ssl,
            supports_ssh: decl.supports_ssh,
            per_database_sessions: decl.per_database_sessions,
            initial_database,
            ..DriverInfo::relational(full_id, decl.name.clone(), dialect.clone())
        };

        Self {
            local_id: decl.id.clone(),
            info,
            dialect,
            bridge,
        }
    }
}

impl Driver for JsDriver {
    fn info(&self) -> &DriverInfo {
        &self.info
    }

    fn connect(&self, params: ConnectParams) -> BoxFuture<'static, DbResult<Box<dyn Session>>> {
        let bridge = self.bridge.clone();
        let local_id = self.local_id.clone();
        let driver_display_name = self.info.name.clone();
        let dialect = self.dialect.clone();
        async move {
            let op_timeout = params.timeout();
            let read_timeout = params.read_timeout.unwrap_or(DEFAULT_REQUEST_TIMEOUT);
            let conn_name = params.name.clone();
            let current_database = params.database.clone();

            // Security contract (03-plugin-api.md §4.4): credentials (`password`, `ssh.password`,
            // `ssh.passphrase`) are serialized ONLY here in `driver.connect` for the owning driver
            // plugin, and never logged to tracing or QueryExec.log.
            let conn_payload = connect_params_to_host_value(&params);
            let req_params = HostValue::from(HostObject::new().field("connection", conn_payload));
            let reply =
                send_driver_unary(&bridge, &local_id, "connect", req_params, op_timeout, false)
                    .await?;

            let data = extract_reply_data(&reply);
            let session_id = obj_str(data, "session_id")
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    DbError::msg("JS driver `connect` reply is missing non-empty `session_id`")
                })?
                .to_owned();

            let mut server_version = obj_str(data, "server_version")
                .or_else(|| obj_str(data, "version"))
                .map(str::to_owned);

            if server_version.is_none() {
                let ver_params =
                    HostValue::from(HostObject::new().field("session_id", session_id.as_str()));
                let ver_reply = match send_driver_unary(
                    &bridge,
                    &local_id,
                    "server_version",
                    ver_params,
                    op_timeout,
                    false,
                )
                .await
                {
                    Ok(reply) => reply,
                    Err(err) => {
                        let drop_params = HostValue::from(
                            HostObject::new().field("session_id", session_id.as_str()),
                        );
                        let _ = send_driver_unary(
                            &bridge,
                            &local_id,
                            "disconnect",
                            drop_params,
                            DISCONNECT_TIMEOUT,
                            false,
                        )
                        .await;
                        return Err(err);
                    }
                };
                let ver_data = extract_reply_data(&ver_reply);
                server_version = obj_str(ver_data, "version")
                    .or_else(|| obj_str(ver_data, "server_version"))
                    .map(str::to_owned);
            }

            Ok(Box::new(JsSession {
                local_driver_id: local_id,
                session_id,
                server_version: server_version.unwrap_or_default(),
                current_database,
                read_timeout,
                dialect,
                bridge,
                tag: Tag::new(&conn_name, &driver_display_name),
                active_exec: Arc::new(Mutex::new(None)),
                closed: false,
            }) as Box<dyn Session>)
        }
        .boxed()
    }
}

struct ActiveExec {
    request_id: String,
    cancel_tx: watch::Sender<bool>,
}

struct ActiveExecGuard {
    slot: Arc<Mutex<Option<ActiveExec>>>,
}

impl Drop for ActiveExecGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }
}

/// Live relational session backed by an active QuickJS plugin.
pub struct JsSession {
    local_driver_id: String,
    session_id: String,
    server_version: String,
    current_database: Option<String>,
    read_timeout: Duration,
    dialect: Arc<dyn Dialect>,
    bridge: PluginBridge,
    tag: Tag,
    active_exec: Arc<Mutex<Option<ActiveExec>>>,
    closed: bool,
}

impl JsSession {
    async fn call_unary(&self, op: &str, params: HostObject) -> DbResult<HostValue> {
        if self.closed || self.bridge.is_shutdown() {
            return Err(DbError::coded(
                "naviduck.session_closed",
                "The database session is closed.",
            )
            .with_session_loss(false));
        }
        send_driver_unary(
            &self.bridge,
            &self.local_driver_id,
            op,
            HostValue::from(params),
            DEFAULT_REQUEST_TIMEOUT,
            false,
        )
        .await
    }

    async fn execute_raw(&mut self, sql: &str) -> DbResult<RawExecuteOutput> {
        if self.closed || self.bridge.is_shutdown() {
            return Err(DbError::coded(
                "naviduck.session_closed",
                "The database session is closed.",
            )
            .with_session_loss(false));
        }

        let (req_id, rx) = self.bridge.open_stream("drv");
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        if let Ok(mut guard) = self.active_exec.lock() {
            *guard = Some(ActiveExec {
                request_id: req_id.clone(),
                cancel_tx,
            });
        }
        let _guard = ActiveExecGuard {
            slot: self.active_exec.clone(),
        };

        let params = HostObject::new()
            .field("session_id", self.session_id.as_str())
            .field("sql", sql);
        let ev = build_driver_event(
            &req_id,
            &self.local_driver_id,
            "execute",
            HostValue::from(params),
        );
        self.bridge.push_event(ev).map_err(|err| {
            DbError::coded("naviduck.session_closed", err).with_session_loss(true)
        })?;

        let mut columns: Vec<Column> = Vec::new();
        let mut rows: Vec<Vec<Option<String>>> = Vec::new();
        let mut affected_rows: Option<u64> = None;
        let mut notices: Vec<String> = Vec::new();

        loop {
            match rx
                .recv_chunk_async(self.read_timeout, &mut cancel_rx)
                .await?
            {
                Some(StreamChunk::Columns(cols)) => {
                    columns = cols
                        .into_iter()
                        .map(|c| Column {
                            name: c.name,
                            type_name: c.type_name,
                            origin: None,
                        })
                        .collect();
                }
                Some(StreamChunk::Rows(batch)) => {
                    rows.extend(batch);
                }
                Some(StreamChunk::ResultMeta {
                    affected_rows: aff,
                    notices: notes,
                }) => {
                    if aff.is_some() {
                        affected_rows = aff;
                    }
                    notices.extend(notes);
                }
                Some(StreamChunk::End { .. }) => break,
                Some(StreamChunk::Error {
                    code,
                    message,
                    disconnected,
                    outcome_unknown,
                }) => {
                    let mut err = match code {
                        Some(c) => DbError::coded(c, message),
                        None => DbError::msg(message),
                    };
                    if disconnected || outcome_unknown {
                        err = err.with_session_loss(outcome_unknown);
                    }
                    return Err(err);
                }
                Some(StreamChunk::Bytes(_)) => {}
                None => break,
            }
        }

        if self.bridge.is_shutdown() {
            return Err(DbError::coded(
                "naviduck.session_closed",
                "Plugin runtime unloaded while executing SQL.",
            )
            .with_session_loss(true));
        }

        Ok(RawExecuteOutput {
            columns,
            rows,
            affected_rows,
            notices,
        })
    }
}

struct RawExecuteOutput {
    columns: Vec<Column>,
    rows: Vec<Vec<Option<String>>>,
    affected_rows: Option<u64>,
    notices: Vec<String>,
}

impl Session for JsSession {
    fn server_version(&self) -> &str {
        &self.server_version
    }

    fn ping(&mut self) -> BoxFuture<'_, DbResult<()>> {
        async move {
            let params = HostObject::new().field("session_id", self.session_id.as_str());
            self.call_unary("ping", params).await?;
            Ok(())
        }
        .boxed()
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let bridge = self.bridge.clone();
        let local_id = self.local_driver_id.clone();
        let session_id = self.session_id.clone();
        let active_exec = self.active_exec.clone();
        Some(Arc::new(move || {
            let bridge = bridge.clone();
            let local_id = local_id.clone();
            let session_id = session_id.clone();
            let active_exec = active_exec.clone();
            async move {
                if bridge.is_shutdown() {
                    return Err(DbError::coded(
                        "naviduck.session_closed",
                        "The database session is no longer available.",
                    )
                    .with_session_loss(false));
                }

                let mut cancel_params = HostObject::new().field("session_id", session_id.as_str());
                let active_req_id = if let Ok(guard) = active_exec.lock()
                    && let Some(active) = guard.as_ref()
                {
                    bridge.push_cancel(&active.request_id);
                    active.cancel_tx.send_replace(true);
                    Some(active.request_id.clone())
                } else {
                    None
                };
                if let Some(req_id) = active_req_id.as_deref() {
                    cancel_params = cancel_params.field("request_id", req_id);
                }

                send_driver_unary(
                    &bridge,
                    &local_id,
                    "cancel",
                    HostValue::from(cancel_params),
                    CANCEL_TIMEOUT,
                    false,
                )
                .await
                .map(|_| ())
            }
            .boxed()
        }))
    }

    fn session_id(&self) -> Option<u64> {
        None
    }

    fn close(mut self: Box<Self>) -> BoxFuture<'static, DbResult<()>> {
        self.closed = true;
        async move {
            if self.bridge.is_shutdown() {
                return Ok(());
            }
            let params = HostObject::new().field("session_id", self.session_id.as_str());
            let _ = send_driver_unary(
                &self.bridge,
                &self.local_driver_id,
                "disconnect",
                HostValue::from(params),
                DISCONNECT_TIMEOUT,
                false,
            )
            .await;
            Ok(())
        }
        .boxed()
    }

    fn relational(&mut self) -> Option<&mut dyn Relational> {
        Some(self)
    }
}

impl Relational for JsSession {
    fn dialect(&self) -> Arc<dyn Dialect> {
        self.dialect.clone()
    }

    fn execute<'a>(&'a mut self, sql: &'a str) -> BoxFuture<'a, DbResult<Vec<ResultSet>>> {
        let tag = self.tag.clone();
        async move {
            naviduck_db::log::logged(&tag, sql, async {
                let raw = self.execute_raw(sql).await?;
                if raw.columns.is_empty()
                    && raw.rows.is_empty()
                    && raw.affected_rows.is_none()
                    && raw.notices.is_empty()
                {
                    return Ok(Vec::new());
                }
                let binary_cols: Vec<bool> = raw
                    .columns
                    .iter()
                    .map(|c| type_kind(&c.type_name) == TypeKind::Binary)
                    .collect();
                let formatted_rows = raw
                    .rows
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .enumerate()
                            .map(|(ix, cell)| match cell {
                                Some(s) if binary_cols.get(ix).copied().unwrap_or(false) => {
                                    match base64::engine::general_purpose::STANDARD.decode(&s) {
                                        Ok(bytes) => Some(format!("(BLOB) {} bytes", bytes.len())),
                                        Err(_) => Some(s),
                                    }
                                }
                                other => other,
                            })
                            .collect()
                    })
                    .collect();
                Ok(vec![ResultSet {
                    columns: raw.columns,
                    rows: formatted_rows,
                    affected_rows: raw.affected_rows,
                    notices: raw.notices,
                }])
            })
            .await
        }
        .boxed()
    }

    fn list_databases(&mut self) -> BoxFuture<'_, DbResult<Vec<String>>> {
        async move {
            let params = HostObject::new().field("session_id", self.session_id.as_str());
            let reply = self.call_unary("list_databases", params).await?;
            let data = extract_reply_data(&reply);
            Ok(obj_string_list(data, "databases").unwrap_or_default())
        }
        .boxed()
    }

    fn list_schemas(&mut self) -> BoxFuture<'_, DbResult<Vec<String>>> {
        async move {
            let mut params = HostObject::new().field("session_id", self.session_id.as_str());
            params = match self.current_database.as_deref() {
                Some(db) => params.field("database", db),
                None => params.field("database", HostValue::Null),
            };
            let reply = self.call_unary("list_schemas", params).await?;
            let data = extract_reply_data(&reply);
            Ok(obj_string_list(data, "schemas").unwrap_or_default())
        }
        .boxed()
    }

    fn list_objects<'a>(
        &'a mut self,
        scope: &'a Scope,
        kind: ObjectKind,
    ) -> BoxFuture<'a, DbResult<Vec<ObjectInfo>>> {
        async move {
            let params = scope_params(&self.session_id, scope).field("kind", kind.key());
            let reply = self.call_unary("list_objects", params).await?;
            let data = extract_reply_data(&reply);
            let Some(items) = obj_array(data, "objects") else {
                return Ok(Vec::new());
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let HostValue::Object(obj) = item else {
                    continue;
                };
                let Some(name) = obj_str(obj, "name").map(str::to_owned) else {
                    continue;
                };
                let item_kind = obj_str(obj, "kind")
                    .and_then(ObjectKind::from_key)
                    .unwrap_or(kind);
                let comment = obj_str(obj, "comment").map(str::to_owned);
                let properties = parse_object_properties(obj_get(obj, "properties"));
                out.push(ObjectInfo {
                    name,
                    kind: item_kind,
                    comment,
                    properties,
                });
            }
            Ok(out)
        }
        .boxed()
    }

    fn object_ddl<'a>(
        &'a mut self,
        scope: &'a Scope,
        kind: ObjectKind,
        name: &'a str,
    ) -> BoxFuture<'a, DbResult<String>> {
        async move {
            let params = scope_params(&self.session_id, scope)
                .field("kind", kind.key())
                .field("name", name);
            let reply = self.call_unary("object_ddl", params).await?;
            let data = extract_reply_data(&reply);
            Ok(obj_str(data, "ddl")
                .or(match data {
                    [(_, HostValue::Str(s))] => Some(s.as_str()),
                    _ => None,
                })
                .or_else(|| {
                    let HostValue::Object(top) = &reply else {
                        return None;
                    };
                    obj_get(top, "data").and_then(host_value_as_str)
                })
                .unwrap_or_default()
                .to_owned())
        }
        .boxed()
    }

    fn table_columns<'a>(
        &'a mut self,
        scope: &'a Scope,
        table: &'a str,
    ) -> BoxFuture<'a, DbResult<Vec<ColumnInfo>>> {
        async move {
            let params = scope_params(&self.session_id, scope).field("table", table);
            let reply = self.call_unary("table_columns", params).await?;
            let data = extract_reply_data(&reply);
            let Some(items) = obj_array(data, "columns") else {
                return Ok(Vec::new());
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let HostValue::Object(obj) = item else {
                    continue;
                };
                let Some(name) = obj_str(obj, "name").map(str::to_owned) else {
                    continue;
                };
                let type_name = obj_str(obj, "type_name")
                    .or_else(|| obj_str(obj, "type"))
                    .unwrap_or_default()
                    .to_owned();
                let nullable = obj_bool(obj, "nullable").unwrap_or(true);
                let primary_key = obj_bool(obj, "primary_key").unwrap_or(false);
                let default = obj_str(obj, "default").map(str::to_owned);
                let comment = obj_str(obj, "comment").map(str::to_owned);
                out.push(ColumnInfo {
                    name,
                    type_name,
                    nullable,
                    primary_key,
                    default,
                    comment,
                });
            }
            Ok(out)
        }
        .boxed()
    }

    fn table_children<'a>(
        &'a mut self,
        scope: &'a Scope,
        table: &'a str,
    ) -> BoxFuture<'a, DbResult<TableChildren>> {
        async move {
            let params = scope_params(&self.session_id, scope).field("table", table);
            let reply = self.call_unary("table_children", params).await?;
            let data = extract_reply_data(&reply);
            Ok(TableChildren {
                indexes: obj_string_list(data, "indexes").unwrap_or_default(),
                foreign_keys: obj_string_list(data, "foreign_keys").unwrap_or_default(),
                triggers: obj_string_list(data, "triggers").unwrap_or_default(),
            })
        }
        .boxed()
    }

    fn foreign_keys<'a>(
        &'a mut self,
        scope: &'a Scope,
        table: &'a str,
    ) -> BoxFuture<'a, DbResult<Vec<ForeignKey>>> {
        async move {
            let params = scope_params(&self.session_id, scope).field("table", table);
            let reply = self.call_unary("foreign_keys", params).await?;
            let data = extract_reply_data(&reply);
            let Some(items) = obj_array(data, "foreign_keys") else {
                return Ok(Vec::new());
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let HostValue::Object(obj) = item else {
                    continue;
                };
                let (Some(column), Some(ref_table), Some(referenced)) = (
                    obj_str(obj, "column"),
                    obj_str(obj, "table"),
                    obj_str(obj, "referenced"),
                ) else {
                    continue;
                };
                out.push(ForeignKey {
                    column: column.to_owned(),
                    schema: obj_str(obj, "schema").unwrap_or_default().to_owned(),
                    table: ref_table.to_owned(),
                    referenced: referenced.to_owned(),
                });
            }
            Ok(out)
        }
        .boxed()
    }

    fn outline<'a>(
        &'a mut self,
        scope: &'a Scope,
        system: bool,
    ) -> BoxFuture<'a, DbResult<Outline>> {
        async move {
            let params = scope_params(&self.session_id, scope).field("system", system);
            let reply = self.call_unary("outline", params).await?;
            let data = extract_reply_data(&reply);
            let schemas = obj_string_list(data, "schemas").unwrap_or_default();
            let functions = obj_string_list(data, "functions").unwrap_or_default();
            let mut tables = Vec::new();
            if let Some(raw_tables) = obj_array(data, "tables") {
                for item in raw_tables {
                    let HostValue::Object(obj) = item else {
                        continue;
                    };
                    let Some(name) = obj_str(obj, "name").map(str::to_owned) else {
                        continue;
                    };
                    let view = obj_bool(obj, "view").unwrap_or(false);
                    let columns = obj_array(obj, "columns")
                        .map(|cols| {
                            cols.iter()
                                .filter_map(|c| {
                                    let HostValue::Object(cobj) = c else {
                                        return None;
                                    };
                                    let cname = obj_str(cobj, "name")?.to_owned();
                                    let ctype = obj_str(cobj, "type_name")
                                        .or_else(|| obj_str(cobj, "type"))
                                        .unwrap_or_default()
                                        .to_owned();
                                    Some((cname, ctype))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    tables.push(OutlineTable {
                        name,
                        view,
                        columns,
                    });
                }
            }
            Ok(Outline {
                schemas,
                tables,
                functions,
            })
        }
        .boxed()
    }

    fn read_export_batch<'a>(
        &'a mut self,
        scope: &'a Scope,
        table: &'a str,
        order_by: &'a str,
        limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, DbResult<Vec<Vec<ExportValue>>>> {
        async move {
            let sql =
                self.dialect()
                    .select_page(scope, table, "", order_by, Some(limit), offset, false);
            let page = self.read_export_query(&sql).await?;
            Ok(page.rows)
        }
        .boxed()
    }

    fn read_export_query<'a>(
        &'a mut self,
        sql: &'a str,
    ) -> BoxFuture<'a, DbResult<ExportQueryPage>> {
        async move {
            let raw = self.execute_raw(sql).await?;
            let columns = raw
                .columns
                .iter()
                .map(|c| {
                    let ty = (!c.type_name.is_empty()).then_some(c.type_name.as_str());
                    export_column_from_sql_type(&c.name, ty)
                })
                .collect();
            let kinds: Vec<TypeKind> = raw
                .columns
                .iter()
                .map(|c| type_kind(&c.type_name))
                .collect();
            let rows = raw
                .rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .enumerate()
                        .map(|(ix, cell)| {
                            let Some(s) = cell else {
                                return ExportValue::Null;
                            };
                            match kinds.get(ix).copied().unwrap_or(TypeKind::Text) {
                                TypeKind::Bool => match s.to_ascii_lowercase().as_str() {
                                    "true" | "1" | "t" => ExportValue::Bool(true),
                                    "false" | "0" | "f" => ExportValue::Bool(false),
                                    _ => ExportValue::Text(s),
                                },
                                TypeKind::Number => {
                                    if let Ok(n) = s.parse::<i64>() {
                                        ExportValue::Int(n)
                                    } else {
                                        ExportValue::Numeric(s)
                                    }
                                }
                                TypeKind::Binary => {
                                    match base64::engine::general_purpose::STANDARD.decode(&s) {
                                        Ok(bytes) => ExportValue::Bytes(bytes),
                                        Err(_) => ExportValue::Text(s),
                                    }
                                }
                                _ => ExportValue::Text(s),
                            }
                        })
                        .collect()
                })
                .collect();
            Ok(ExportQueryPage { columns, rows })
        }
        .boxed()
    }
}

fn build_driver_event(
    request_id: &str,
    local_driver_id: &str,
    op: &str,
    params: HostValue,
) -> HostValue {
    HostValue::from(
        HostObject::new()
            .field("id", request_id)
            .field("request_id", request_id)
            .field("type", "driver.request")
            .field("kind", "driver.request")
            .field("driver_id", local_driver_id)
            .field("op", op)
            .field("params", params),
    )
}

async fn send_driver_unary(
    bridge: &PluginBridge,
    local_driver_id: &str,
    op: &str,
    params: HostValue,
    timeout: Duration,
    default_outcome_unknown_on_disconnect: bool,
) -> DbResult<HostValue> {
    let ev_obj = HostObject::new()
        .field("type", "driver.request")
        .field("kind", "driver.request")
        .field("driver_id", local_driver_id)
        .field("op", op)
        .field("params", params);
    let (req_id, rx) = bridge
        .send_unary("drv", ev_obj)
        .map_err(|err| DbError::coded("naviduck.session_closed", err).with_session_loss(false))?;
    // Ensure `request_id` is also present alongside `id` (set by `send_unary`).
    let _ = req_id;
    let reply = rx.recv_timeout_async(timeout).await?;
    check_unary_reply_error(&reply, default_outcome_unknown_on_disconnect)?;
    Ok(reply)
}

fn check_unary_reply_error(
    reply: &HostValue,
    default_outcome_unknown_on_disconnect: bool,
) -> DbResult<()> {
    let HostValue::Object(obj) = reply else {
        return Err(DbError::msg(format!(
            "JS driver reply must be an object, got {}",
            reply.describe()
        )));
    };
    let failed = matches!(obj_get(obj, "ok"), Some(HostValue::Bool(false)))
        || matches!(obj_get(obj, "error"), Some(v) if !matches!(v, HostValue::Null));
    if !failed {
        return Ok(());
    }
    let code = obj_str(obj, "code").map(str::to_owned);
    let message = obj_str(obj, "error")
        .or_else(|| obj_str(obj, "message"))
        .unwrap_or("JS driver reported error")
        .to_owned();
    let disconnected = obj_bool(obj, "disconnected").unwrap_or(false);
    let outcome_unknown = obj_bool(obj, "outcome_unknown")
        .unwrap_or(disconnected && default_outcome_unknown_on_disconnect);

    let mut err = match code {
        Some(c) => DbError::coded(c, message),
        None => DbError::msg(message),
    };
    if disconnected || outcome_unknown {
        err = err.with_session_loss(outcome_unknown);
    }
    Err(err)
}

fn extract_reply_data(reply: &HostValue) -> &[(String, HostValue)] {
    let HostValue::Object(obj) = reply else {
        return &[];
    };
    if let Some(HostValue::Object(data)) = obj_get(obj, "data") {
        return data.as_slice();
    }
    obj.as_slice()
}

fn scope_params(session_id: &str, scope: &Scope) -> HostObject {
    let obj = HostObject::new()
        .field("session_id", session_id)
        .field("database", scope.database.as_str());
    match scope.schema.as_deref() {
        Some(schema) => obj.field("schema", schema),
        None => obj.field("schema", HostValue::Null),
    }
}

fn connect_params_to_host_value(params: &ConnectParams) -> HostValue {
    let mut obj = HostObject::new()
        .field("name", params.name.as_str())
        .field("host", params.host.as_str())
        .field("port", params.port as f64)
        .field("user", params.user.as_str())
        .field("create_new", params.create_new)
        .field("compression", params.compression)
        .field("params", params.params.as_str())
        .field("initial_queries", params.initial_queries.as_str());

    obj = match params.password.as_deref() {
        Some(pw) => obj.field("password", pw),
        None => obj.field("password", HostValue::Null),
    };
    obj = match params.database.as_deref() {
        Some(db) => obj.field("database", db),
        None => obj.field("database", HostValue::Null),
    };
    obj = match params.file.as_ref() {
        Some(path) => obj.field("file", path.to_string_lossy().as_ref()),
        None => obj.field("file", HostValue::Null),
    };
    obj = match params.connect_timeout {
        Some(d) => obj.field("connect_timeout_ms", d.as_millis() as f64),
        None => obj.field("connect_timeout_ms", HostValue::Null),
    };
    obj = match params.read_timeout {
        Some(d) => obj.field("read_timeout_ms", d.as_millis() as f64),
        None => obj.field("read_timeout_ms", HostValue::Null),
    };
    obj = match params.socket.as_deref() {
        Some(s) => obj.field("socket", s),
        None => obj.field("socket", HostValue::Null),
    };
    obj = match params.tls_host.as_deref() {
        Some(h) => obj.field("tls_host", h),
        None => obj.field("tls_host", HostValue::Null),
    };
    obj = match params.ssl.as_ref() {
        Some(ssl) => {
            let mut s = HostObject::new()
                .field("mode", ssl.mode.as_str())
                .field("verify_server_cert", ssl.verify_server_cert);
            s = match ssl.ca_cert.as_ref() {
                Some(p) => s.field("ca_cert", p.to_string_lossy().as_ref()),
                None => s.field("ca_cert", HostValue::Null),
            };
            s = match ssl.client_cert.as_ref() {
                Some(p) => s.field("client_cert", p.to_string_lossy().as_ref()),
                None => s.field("client_cert", HostValue::Null),
            };
            s = match ssl.client_key.as_ref() {
                Some(p) => s.field("client_key", p.to_string_lossy().as_ref()),
                None => s.field("client_key", HostValue::Null),
            };
            s = match ssl.cipher.as_deref() {
                Some(c) => s.field("cipher", c),
                None => s.field("cipher", HostValue::Null),
            };
            obj.field("ssl", HostValue::from(s))
        }
        None => obj.field("ssl", HostValue::Null),
    };
    obj = match params.ssh.as_ref() {
        Some(ssh) => {
            let mut s = HostObject::new()
                .field("host", ssh.host.as_str())
                .field("port", ssh.port as f64)
                .field("user", ssh.user.as_str())
                .field("verify_host_key", ssh.verify_host_key);
            s = match ssh.password.as_deref() {
                Some(pw) => s.field("password", pw),
                None => s.field("password", HostValue::Null),
            };
            s = match ssh.private_key.as_ref() {
                Some(p) => s.field("private_key", p.to_string_lossy().as_ref()),
                None => s.field("private_key", HostValue::Null),
            };
            s = match ssh.passphrase.as_deref() {
                Some(pp) => s.field("passphrase", pp),
                None => s.field("passphrase", HostValue::Null),
            };
            obj.field("ssh", HostValue::from(s))
        }
        None => obj.field("ssh", HostValue::Null),
    };
    HostValue::from(obj)
}

fn obj_str<'a>(obj: &'a [(String, HostValue)], key: &str) -> Option<&'a str> {
    obj_get(obj, key).and_then(host_value_as_str)
}

fn obj_bool(obj: &[(String, HostValue)], key: &str) -> Option<bool> {
    match obj_get(obj, key) {
        Some(HostValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn obj_array<'a>(obj: &'a [(String, HostValue)], key: &str) -> Option<&'a [HostValue]> {
    match obj_get(obj, key) {
        Some(HostValue::Array(items)) => Some(items.as_slice()),
        _ => None,
    }
}

fn obj_string_list(obj: &[(String, HostValue)], key: &str) -> Option<Vec<String>> {
    let items = obj_array(obj, key)?;
    Some(
        items
            .iter()
            .filter_map(host_value_as_str)
            .map(str::to_owned)
            .collect(),
    )
}

fn parse_object_properties(val: Option<&HostValue>) -> Vec<(String, String)> {
    match val {
        Some(HostValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                HostValue::Array(pair) if pair.len() >= 2 => {
                    let k = host_value_as_str(&pair[0])?.to_owned();
                    let v = host_value_to_string(&pair[1]);
                    Some((k, v))
                }
                HostValue::Object(obj) => {
                    let k = obj_str(obj, "key")
                        .or_else(|| obj_str(obj, "name"))?
                        .to_owned();
                    let v = obj_get(obj, "value")
                        .map(host_value_to_string)
                        .unwrap_or_default();
                    Some((k, v))
                }
                _ => None,
            })
            .collect(),
        Some(HostValue::Object(map)) => map
            .iter()
            .map(|(k, v)| (k.clone(), host_value_to_string(v)))
            .collect(),
        _ => Vec::new(),
    }
}

fn host_value_to_string(val: &HostValue) -> String {
    match val {
        HostValue::Null => String::new(),
        HostValue::Bool(b) => b.to_string(),
        HostValue::Number(n) => {
            if n.fract() == 0.0 && *n >= i64::MIN as f64 && *n <= i64::MAX as f64 {
                (*n as i64).to_string()
            } else {
                n.to_string()
            }
        }
        HostValue::Str(s) => s.clone(),
        other => {
            serde_json::to_string(&crate::bridge::host_value_to_json(other)).unwrap_or_default()
        }
    }
}
