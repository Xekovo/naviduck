//! Isolated QuickJS (`gpui-shell`) runtime wrapper and `HostModule("naviduck")` bridge.

use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{AnyWindowHandle, App, Entity, Window};
use gpui_shell::policy::{self, Policy};
use gpui_shell::{
    HostError, HostModule, HostObject, HostValue, ScriptView, ShellRuntime, with_current_app,
};
use naviduck_app_state::registry::HostUiHooks;
use naviduck_app_state::store::ConnectionStore;
use naviduck_db::log::Tag;
use naviduck_db::{Family, ResultSet, runtime as db_runtime};
use naviduck_model::connection::driver_defaults;
use naviduck_model::plugins::{GrantedCapabilities, PluginPermission, SUPPORTED_PLUGIN_API};
use naviduck_model::transfer::{ExportColumnKind, ExportValue};
use naviduck_session::DriverRegistry;
use naviduck_session::sessions::Sessions;
use tokio::sync::watch;

use crate::bridge::{PluginBridge, obj_get, parse_stream_chunks};
use crate::formats::export_value_to_host_value;
use crate::manifest::{RequestedCapabilities, ValidatedPlugin};

type HostFuture =
    Pin<Box<dyn Future<Output = std::result::Result<HostValue, HostError>> + Send + 'static>>;

fn boxed_host<F>(fut: F) -> std::result::Result<HostFuture, HostError>
where
    F: Future<Output = std::result::Result<HostValue, HostError>> + Send + 'static,
{
    Ok(Box::pin(fut))
}

const DEFAULT_EXECUTE_TIMEOUT_MS: u64 = 30_000;
const MAX_EXECUTE_TIMEOUT_MS: u64 = 30_000;
const MAX_GRID_READ_ROWS: usize = 10_000;
const MAX_GRID_READ_BYTES: usize = 16 * 1024 * 1024;

const CANCEL_REASON_NONE: u8 = 0;
const CANCEL_REASON_TIMEOUT: u8 = 1;
const CANCEL_REASON_PLUGIN_UNLOAD: u8 = 2;

/// Notification emitted by a plugin via `import { notify } from "naviduck"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginNotification {
    pub plugin_id: String,
    pub level: String,
    pub message: String,
}

/// Response sent by a plugin via `import { respond } from "naviduck"`.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginResponse {
    pub plugin_id: String,
    pub request_id: String,
    pub payload: HostValue,
}

/// Shared host-side log captured from JS `HostModule("naviduck")` calls for diagnostics and tests.
#[derive(Default)]
pub struct HostBridgeLog {
    pub notifications: Vec<PluginNotification>,
    pub responses: Vec<PluginResponse>,
}

/// Resets `gpui-shell::policy::default()` when leaving scope so one plugin's policy never leaks
/// into another plugin or host call.
struct PolicyGuard;

impl Drop for PolicyGuard {
    fn drop(&mut self) {
        policy::set_default(Policy::new());
    }
}

/// Live JS runtime and mounted `ScriptView` for one active plugin.
pub struct PluginInstance {
    pub plugin_id: String,
    pub window_handle: AnyWindowHandle,
    bridge: PluginBridge,
    plugin_dir: PathBuf,
    data_dir: PathBuf,
    requested_capabilities: RequestedCapabilities,
    granted: GrantedCapabilities,
    frozen_perms: BTreeSet<PluginPermission>,
    bridge_log: Arc<Mutex<HostBridgeLog>>,
    // Drop view before runtime so JS objects tear down while the QuickJS VM is still alive.
    view: Option<Entity<ScriptView>>,
    runtime: Rc<ShellRuntime>,
}

impl PluginInstance {
    /// Mounts `plugin` in a fresh isolated `ShellRuntime` with capabilities and permissions frozen.
    pub fn start(
        plugin: &ValidatedPlugin,
        granted: &GrantedCapabilities,
        granted_permissions: &[PluginPermission],
        data_dir: &Path,
        window: &mut Window,
        cx: &mut App,
        bridge_log: Arc<Mutex<HostBridgeLog>>,
    ) -> Result<Self, String> {
        let caps =
            plugin
                .requested_capabilities
                .build_shell_capabilities(granted, &plugin.dir, data_dir);

        if granted.storage
            && plugin.requested_capabilities.storage
            && let Err(err) = std::fs::create_dir_all(data_dir)
        {
            return Err(format!("failed to prepare plugin data dir: {err}"));
        }

        // Freeze domain permissions to the exact intersection of requested & user-approved grants.
        let frozen_perms: BTreeSet<PluginPermission> = plugin
            .requested_permissions
            .iter()
            .copied()
            .filter(|perm| granted_permissions.contains(perm))
            .collect();

        let (event_tx, event_rx) = async_channel::unbounded::<HostValue>();
        let bridge = PluginBridge::new(plugin.id.clone(), event_tx);
        let window_handle = window.window_handle();
        let naviduck_module = build_naviduck_module(
            &plugin.id,
            window_handle,
            Some(event_rx),
            bridge.clone(),
            frozen_perms.clone(),
            bridge_log.clone(),
        );

        let policy = Policy::new()
            .with_application(&plugin.id)
            .with_capabilities(caps)
            .with_data_dir(data_dir)
            .with_storage_path(data_dir.join("storage.json"))
            .with_host_module(naviduck_module)
            .map_err(|err| format!("failed to register host module: {err}"))?;

        let runtime = gpui_shell::components::new_isolated_runtime()
            .map_err(|err| format!("failed to create QuickJS runtime: {err}"))?;

        policy::set_default(policy);
        let _guard = PolicyGuard;

        let loaded = runtime
            .load_application(&plugin.dir, &plugin.entry)
            .map_err(|err| format!("script load failed: {err}"))?;

        let view = runtime
            .mount_application(&loaded, window, cx)
            .map_err(|err| format!("script init failed: {err}"))?;

        if let Some(build_err) = view.read(cx).build_error() {
            let msg = build_err.to_owned();
            drop(view);
            return Err(format!("script build failed: {msg}"));
        }

        Ok(Self {
            plugin_id: plugin.id.clone(),
            window_handle,
            bridge,
            plugin_dir: plugin.dir.clone(),
            data_dir: data_dir.to_path_buf(),
            requested_capabilities: plugin.requested_capabilities.clone(),
            granted: granted.clone(),
            frozen_perms,
            bridge_log,
            view: Some(view),
            runtime,
        })
    }

    /// Mounts a dock panel entry script into `self.runtime` with the plugin's frozen policy.
    ///
    /// Each panel receives its own `ApplicationGeneration` inside `self.runtime`, so closing the
    /// panel drops only that panel's `ScriptView` without disturbing the background `main.js` loop.
    pub fn mount_panel(
        &self,
        entry: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Entity<ScriptView>, String> {
        let caps = self.requested_capabilities.build_shell_capabilities(
            &self.granted,
            &self.plugin_dir,
            &self.data_dir,
        );
        let naviduck_module = build_naviduck_module(
            &self.plugin_id,
            window.window_handle(),
            None,
            self.bridge.clone(),
            self.frozen_perms.clone(),
            self.bridge_log.clone(),
        );
        let policy = Policy::new()
            .with_application(&self.plugin_id)
            .with_capabilities(caps)
            .with_data_dir(&self.data_dir)
            .with_storage_path(self.data_dir.join("storage.json"))
            .with_host_module(naviduck_module)
            .map_err(|err| format!("failed to register host module for panel: {err}"))?;

        policy::set_default(policy);
        let _guard = PolicyGuard;

        let loaded = self
            .runtime
            .load_application(&self.plugin_dir, entry)
            .map_err(|err| format!("panel script load failed: {err}"))?;

        let view = self
            .runtime
            .mount_application(&loaded, window, cx)
            .map_err(|err| format!("panel script init failed: {err}"))?;

        if let Some(build_err) = view.read(cx).build_error() {
            let msg = build_err.to_owned();
            drop(view);
            return Err(format!("panel script build failed: {msg}"));
        }

        Ok(view)
    }

    pub fn bridge(&self) -> PluginBridge {
        self.bridge.clone()
    }

    /// Sends a command execution event to the plugin's `next_event()` loop.
    pub fn send_command(&mut self, command_id: &str) -> Result<String, String> {
        let req_id = self.bridge.next_request_id("cmd");
        let event = HostValue::from(
            HostObject::new()
                .field("id", req_id.as_str())
                .field("type", "command")
                .field("command", command_id),
        );
        self.bridge.push_event(event)?;
        Ok(req_id)
    }

    /// Returns any synchronous/async view build failure surfaced on `ScriptView`.
    pub fn current_error(&self, cx: &App) -> Option<String> {
        self.view
            .as_ref()
            .and_then(|v| v.read(cx).build_error().map(str::to_owned))
    }

    /// Closes the event/stream bridge so active format & DB tasks cancel cleanly, then drops
    /// `ScriptView` cleanly before dropping the VM.
    pub fn shutdown(mut self) {
        self.bridge.shutdown();
        drop(self.view.take());
    }
}

impl Drop for PluginInstance {
    fn drop(&mut self) {
        self.bridge.shutdown();
        drop(self.view.take());
    }
}

fn build_naviduck_module(
    plugin_id: &str,
    window_handle: AnyWindowHandle,
    event_rx: Option<async_channel::Receiver<HostValue>>,
    bridge: PluginBridge,
    frozen_perms: BTreeSet<PluginPermission>,
    bridge_log: Arc<Mutex<HostBridgeLog>>,
) -> HostModule {
    let pid_notify = plugin_id.to_owned();
    let log_notify = bridge_log.clone();

    let pid_respond = plugin_id.to_owned();
    let log_respond = bridge_log;
    let bridge_respond = bridge.clone();

    let bridge_chunk = bridge.clone();

    let perms_conns = frozen_perms.clone();
    let perms_exec = frozen_perms.clone();
    let pid_exec = plugin_id.to_owned();
    let bridge_exec = bridge;

    let perms_grid = frozen_perms.clone();
    let perms_editor = frozen_perms;

    HostModule::new("naviduck")
        .declarations(
            "export function api_version(): number;\n\
             export function locale(): string;\n\
             export function notify(levelOrMessage: string, message?: string): boolean;\n\
             export function respond(requestId: string | number, payload?: unknown): boolean;\n\
             export function respond_chunk(requestId: string | number, chunk: Record<string, unknown>): Promise<boolean>;\n\
             export function next_event(): Promise<Record<string, unknown> | null>;\n\
             export function list_connections(): Record<string, unknown>[];\n\
             export function execute(connectionId: string, database: string | null | undefined, sql: string, options?: { timeout_ms?: number }): Promise<Record<string, unknown>>;\n\
             export function grid_selection(): Record<string, unknown> | null;\n\
             export function insert_text(text: string): boolean;\n",
        )
        .function("api_version", |_| Ok(HostValue::from(SUPPORTED_PLUGIN_API)))
        .function("locale", |_| {
            Ok(HostValue::from(rust_i18n::locale().to_string()))
        })
        .function("notify", move |args| {
            let (level, message) = if args.len() >= 2 {
                (args.string(0)?.to_owned(), args.string(1)?.to_owned())
            } else {
                ("info".to_owned(), args.string(0)?.to_owned())
            };

            if !matches!(level.as_str(), "info" | "success" | "warning" | "error") {
                return Err(HostError::new(format!(
                    "unknown notification level `{level}`"
                )));
            }

            if let Ok(mut guard) = log_notify.lock() {
                guard.notifications.push(PluginNotification {
                    plugin_id: pid_notify.clone(),
                    level: level.clone(),
                    message: message.clone(),
                });
            }

            let level_for_ui = level.clone();
            let message_for_ui = message.clone();
            with_current_app(|cx| {
                cx.defer(move |cx| {
                    let _ = window_handle.update(cx, |_, window, cx| {
                        let note = match level_for_ui.as_str() {
                            "success" => Notification::success(message_for_ui.clone()),
                            "warning" => Notification::warning(message_for_ui.clone()),
                            "error" => Notification::error(message_for_ui.clone()),
                            _ => Notification::info(message_for_ui.clone()),
                        };
                        window.push_notification(note, cx);
                    });
                });
            });

            Ok(HostValue::from(true))
        })
        .function("respond", move |args| {
            let request_id = parse_request_id(args.value(0)?)?;
            let payload = args.get(1).cloned().unwrap_or(HostValue::Null);
            if let Ok(mut guard) = log_respond.lock() {
                guard.responses.push(PluginResponse {
                    plugin_id: pid_respond.clone(),
                    request_id: request_id.clone(),
                    payload: payload.clone(),
                });
            }
            bridge_respond.resolve_response(&request_id, &payload);
            Ok(HostValue::from(true))
        })
        .async_function("respond_chunk", move |args| {
            let request_id = parse_request_id(args.value(0)?)?;
            let payload = args.value(1)?.clone();
            let (chunks, done) = parse_stream_chunks(&payload).map_err(HostError::new)?;
            let Some(sender) = bridge_chunk.stream_sender(&request_id) else {
                return boxed_host(async { Ok(HostValue::from(false)) });
            };

            match sender.try_send_all(&chunks, done) {
                Ok(()) => boxed_host(async { Ok(HostValue::from(true)) }),
                Err(false) => boxed_host(async { Ok(HostValue::from(false)) }),
                Err(true) => {
                    boxed_host(async move { Ok(HostValue::from(sender.send_all(chunks, done).await)) })
                }
            }
        })
        .async_function("next_event", move |_| {
            let Some(rx) = event_rx.clone() else {
                return boxed_host(async {
                    Err(HostError::new(
                        "next_event() is only available in the plugin's main entry script",
                    ))
                });
            };
            boxed_host(async move {
                match rx.recv().await {
                    Ok(event) => Ok(event),
                    Err(_) => Ok(HostValue::Null),
                }
            })
        })
        .function("list_connections", move |_| {
            if !perms_conns.contains(&PluginPermission::ConnectionsRead) {
                return Err(HostError::new(
                    "permission_denied: `connections.read` permission is required",
                ));
            }
            let items = with_current_app(|cx| collect_sanitized_connections(cx))
                .ok_or_else(|| HostError::new("application context is unavailable"))?;
            Ok(HostValue::Array(items))
        })
        .async_function("execute", move |args| {
            let connection_id = args.string(0)?.to_owned();
            let database = match args.get(1) {
                None | Some(HostValue::Null) => None,
                Some(HostValue::Str(s)) => {
                    let trimmed = s.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_owned())
                }
                Some(other) => {
                    return Err(HostError::new(format!(
                        "argument 2 (`database`) must be string or null, got {}",
                        other.describe()
                    )));
                }
            };
            let sql = args.string(2)?.to_owned();
            let timeout_ms = match args.get(3) {
                None | Some(HostValue::Null) => DEFAULT_EXECUTE_TIMEOUT_MS,
                Some(HostValue::Object(obj)) => match obj_get(obj, "timeout_ms") {
                    None | Some(HostValue::Null) => DEFAULT_EXECUTE_TIMEOUT_MS,
                    Some(HostValue::Number(n)) if *n > 0.0 => {
                        (*n as u64).min(MAX_EXECUTE_TIMEOUT_MS)
                    }
                    Some(other) => {
                        return Err(HostError::new(format!(
                            "`options.timeout_ms` must be a positive number, got {}",
                            other.describe()
                        )));
                    }
                },
                Some(other) => {
                    return Err(HostError::new(format!(
                        "argument 4 (`options`) must be an object, got {}",
                        other.describe()
                    )));
                }
            };

            if !perms_exec.contains(&PluginPermission::QueryExecute) {
                return boxed_host(async {
                    Ok(execute_error_value(
                        "permission_denied",
                        false,
                        false,
                        "`query.execute` permission is required",
                    ))
                });
            }

            let plugin_source = format!("plugin:{pid_exec}");
            let cancel_reason = Arc::new(AtomicU8::new(CANCEL_REASON_NONE));
            let (ext_cancel_tx, ext_cancel_rx) = watch::channel(false);

            let setup = with_current_app(|cx| {
                prepare_execute_job(
                    cx,
                    &connection_id,
                    database.as_deref(),
                    sql.clone(),
                    plugin_source,
                    ext_cancel_rx,
                )
            })
            .ok_or_else(|| HostError::new("application context is unavailable"))?;

            let (op_handle, mut shut_rx) = match setup {
                Ok(handle) => (handle, bridge_exec.shutdown_receiver()),
                Err(early_err) => return boxed_host(async move { Ok(early_err) }),
            };

            let (done_tx, done_rx) = async_channel::bounded::<HostValue>(1);
            let reason_flag = cancel_reason.clone();
            db_runtime::spawn(async move {
                let outcome = drive_execute_with_cancel(
                    op_handle,
                    ext_cancel_tx,
                    &mut shut_rx,
                    reason_flag,
                    Duration::from_millis(timeout_ms),
                )
                .await;
                let _ = done_tx.send(outcome).await;
            });

            boxed_host(async move {
                Ok(done_rx.recv().await.unwrap_or_else(|_| {
                    execute_error_value(
                        "cancelled",
                        false,
                        false,
                        "plugin execution supervisor stopped",
                    )
                }))
            })
        })
        .function("grid_selection", move |_| {
            if !perms_grid.contains(&PluginPermission::GridRead) {
                return Err(HostError::new(
                    "permission_denied: `grid.read` permission is required",
                ));
            }
            let snapshot = with_current_app(|cx| {
                cx.try_global::<HostUiHooks>()
                    .and_then(|hooks| (hooks.read_grid_selection)(cx))
            })
            .ok_or_else(|| HostError::new("application context is unavailable"))?;
            Ok(match snapshot {
                Some(snap) => grid_selection_to_host_value(snap),
                None => HostValue::Null,
            })
        })
        .function("insert_text", move |args| {
            if !perms_editor.contains(&PluginPermission::EditorWrite) {
                return Err(HostError::new(
                    "permission_denied: `editor.write` permission is required",
                ));
            }
            let text = args.string(0)?.to_owned();
            let result = with_current_app(|cx| {
                let Some(hooks) = cx.try_global::<HostUiHooks>() else {
                    return Err("host UI hooks are unavailable".to_owned());
                };
                let insert = hooks.insert_editor_text.clone();
                insert(&text, cx)
            })
            .ok_or_else(|| HostError::new("application context is unavailable"))?;
            match result {
                Ok(()) => Ok(HostValue::from(true)),
                Err(err) => Err(HostError::new(err)),
            }
        })
}

fn parse_request_id(val: &HostValue) -> Result<String, HostError> {
    match val {
        HostValue::Str(s) => Ok(s.clone()),
        HostValue::Number(n) => Ok(format!("{}", *n as i64)),
        other => Err(HostError::new(format!(
            "argument 1 must be a string or number, got {}",
            other.describe()
        ))),
    }
}

fn collect_sanitized_connections(cx: &App) -> Vec<HostValue> {
    let Some(store) = ConnectionStore::try_global(cx) else {
        return Vec::new();
    };
    let sessions = Sessions::try_global(cx).map(|s| s.read(cx));
    let drivers = cx.try_global::<DriverRegistry>();
    let store_ref = store.read(cx);

    store_ref
        .connections()
        .iter()
        .map(|conn| {
            let driver_info = drivers.and_then(|reg| reg.0.get(&conn.driver));
            let family = match driver_info.as_ref().map(|d| d.info().family) {
                Some(Family::Document) => "document",
                Some(Family::KeyValue) => "key_value",
                Some(Family::Relational) => "relational",
                None => match conn.driver.as_str() {
                    "mongodb" => "document",
                    "redis" => "key_value",
                    _ => "relational",
                },
            };
            let is_file_based = driver_info
                .as_ref()
                .map(|d| d.info().file_based)
                .unwrap_or_else(|| driver_defaults(&conn.driver).file_based);

            let is_open = sessions
                .as_ref()
                .is_some_and(|s| s.state(&conn.id).is_open());

            let mut obj = HostObject::new()
                .field("id", conn.id.as_str())
                .field("name", conn.name.as_str())
                .field("driver", conn.driver.as_str())
                .field("family", family)
                .field("is_open", is_open)
                .field("starred", conn.starred)
                .field("remark", conn.remark.as_str());

            obj = match conn.group.as_deref() {
                Some(g) => obj.field("group", g),
                None => obj.field("group", HostValue::Null),
            };
            obj = match conn.color.as_deref() {
                Some(c) => obj.field("color", c),
                None => obj.field("color", HostValue::Null),
            };
            if is_file_based {
                obj = obj
                    .field("host", HostValue::Null)
                    .field("port", HostValue::Null);
            } else {
                obj = if conn.general.host.is_empty() {
                    obj.field("host", HostValue::Null)
                } else {
                    obj.field("host", conn.general.host.as_str())
                };
                obj = match conn.general.port {
                    Some(p) => obj.field("port", p as f64),
                    None => obj.field("port", HostValue::Null),
                };
            }
            obj = if conn.general.user.is_empty() {
                obj.field("user", HostValue::Null)
            } else {
                obj.field("user", conn.general.user.as_str())
            };
            obj = match conn.general.database.as_deref().filter(|d| !d.is_empty()) {
                Some(db) => obj.field("database", db),
                None => obj.field("database", HostValue::Null),
            };

            HostValue::from(obj)
        })
        .collect()
}

fn prepare_execute_job(
    cx: &App,
    connection_id: &str,
    database: Option<&str>,
    sql: String,
    plugin_source: String,
    ext_cancel_rx: watch::Receiver<bool>,
) -> Result<tokio::task::JoinHandle<naviduck_db::DbResult<Vec<ResultSet>>>, HostValue> {
    let Some(store) = ConnectionStore::try_global(cx) else {
        return Err(execute_error_value(
            "store_unavailable",
            false,
            false,
            "connection store is unavailable",
        ));
    };
    let Some(conn) = store.read(cx).get(connection_id).cloned() else {
        return Err(execute_error_value(
            "connection_not_found",
            false,
            false,
            format!("unknown connection `{connection_id}`"),
        ));
    };

    if let Some(drivers) = cx.try_global::<DriverRegistry>()
        && let Some(driver) = drivers.0.get(&conn.driver)
        && driver.info().family != Family::Relational
    {
        return Err(execute_error_value(
            "unsupported_family",
            false,
            false,
            format!("driver `{}` does not support SQL execute", conn.driver),
        ));
    }

    let Some(sessions_entity) = Sessions::try_global(cx) else {
        return Err(execute_error_value(
            "connection_not_open",
            false,
            false,
            "session manager is unavailable",
        ));
    };
    let sessions = sessions_entity.read(cx);
    if !sessions.state(connection_id).is_open() {
        return Err(execute_error_value(
            "connection_not_open",
            false,
            false,
            format!("connection `{connection_id}` is not open"),
        ));
    }

    let conn_name = conn.name;
    let conn_driver = conn.driver;
    let Some(handle) = sessions.run_cancellable_operation_rel(
        connection_id,
        database,
        ext_cancel_rx,
        move |rel| {
            Box::pin(async move {
                let tag = Tag::new(&conn_name, &conn_driver).with_source(plugin_source);
                naviduck_db::log::logged(&tag, &sql, rel.execute(&sql)).await
            })
        },
    ) else {
        return Err(execute_error_value(
            "connection_not_open",
            false,
            false,
            format!("connection `{connection_id}` is not open"),
        ));
    };

    Ok(handle)
}

async fn drive_execute_with_cancel(
    mut op_handle: tokio::task::JoinHandle<naviduck_db::DbResult<Vec<ResultSet>>>,
    ext_cancel_tx: watch::Sender<bool>,
    shut_rx: &mut watch::Receiver<bool>,
    reason_flag: Arc<AtomicU8>,
    timeout: Duration,
) -> HostValue {
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    let join_res = tokio::select! {
        biased;
        _ = until_shutdown(shut_rx) => {
            reason_flag.store(CANCEL_REASON_PLUGIN_UNLOAD, Ordering::Release);
            ext_cancel_tx.send_replace(true);
            op_handle.await
        }
        _ = &mut deadline => {
            reason_flag.store(CANCEL_REASON_TIMEOUT, Ordering::Release);
            ext_cancel_tx.send_replace(true);
            op_handle.await
        }
        res = &mut op_handle => res,
    };

    let reason = reason_flag.load(Ordering::Acquire);
    match join_res {
        Ok(Ok(result_sets)) => HostValue::from(
            HostObject::new()
                .field("ok", true)
                .field("result_sets", result_sets_to_host_value(&result_sets)),
        ),
        Ok(Err(db_err)) => {
            if reason == CANCEL_REASON_TIMEOUT {
                execute_error_value(
                    "timeout",
                    db_err.is_session_lost(),
                    db_err.is_outcome_unknown(),
                    format!("query timed out after {}ms: {db_err}", timeout.as_millis()),
                )
            } else if reason == CANCEL_REASON_PLUGIN_UNLOAD {
                execute_error_value(
                    "cancelled",
                    db_err.is_session_lost(),
                    db_err.is_outcome_unknown(),
                    format!("query cancelled because plugin stopped: {db_err}"),
                )
            } else if db_err.is_session_lost() && db_err.is_outcome_unknown() {
                execute_error_value("outcome_unknown", true, true, db_err.to_string())
            } else {
                let code = db_err.code.as_deref().unwrap_or("query_error");
                execute_error_value(
                    code,
                    db_err.is_session_lost(),
                    db_err.is_outcome_unknown(),
                    db_err.to_string(),
                )
            }
        }
        Err(join_err) => execute_error_value(
            "internal_error",
            false,
            false,
            format!("execution task failed: {join_err}"),
        ),
    }
}

async fn until_shutdown(shut_rx: &mut watch::Receiver<bool>) {
    if !*shut_rx.borrow() {
        let _ = shut_rx.changed().await;
    }
}

fn execute_error_value(
    code: &str,
    session_lost: bool,
    outcome_unknown: bool,
    message: impl Into<String>,
) -> HostValue {
    HostValue::from(
        HostObject::new()
            .field("ok", false)
            .field("code", code)
            .field("session_lost", session_lost)
            .field("outcome_unknown", outcome_unknown)
            .field("message", message.into()),
    )
}

fn result_sets_to_host_value(sets: &[ResultSet]) -> HostValue {
    HostValue::Array(
        sets.iter()
            .map(|set| {
                let cols = HostValue::Array(
                    set.columns
                        .iter()
                        .map(|c| {
                            HostValue::from(
                                HostObject::new()
                                    .field("name", c.name.as_str())
                                    .field("type_name", c.type_name.as_str()),
                            )
                        })
                        .collect(),
                );
                let rows = HostValue::Array(
                    set.rows
                        .iter()
                        .map(|row| {
                            HostValue::Array(
                                row.iter()
                                    .map(|cell| match cell {
                                        Some(s) => HostValue::Str(s.clone()),
                                        None => HostValue::Null,
                                    })
                                    .collect(),
                            )
                        })
                        .collect(),
                );
                let mut obj = HostObject::new().field("columns", cols).field("rows", rows);
                obj = match set.affected_rows {
                    Some(n) => obj.field("affected_rows", n as f64),
                    None => obj.field("affected_rows", HostValue::Null),
                };
                if !set.notices.is_empty() {
                    obj = obj.field(
                        "notices",
                        HostValue::Array(
                            set.notices
                                .iter()
                                .map(|n| HostValue::Str(n.clone()))
                                .collect(),
                        ),
                    );
                }
                HostValue::from(obj)
            })
            .collect(),
    )
}

fn grid_selection_to_host_value(
    snap: naviduck_app_state::registry::GridSelectionSnapshot,
) -> HostValue {
    let cols = HostValue::Array(
        snap.columns
            .iter()
            .map(|c| {
                let kind = match c.kind {
                    ExportColumnKind::Text => "text",
                    ExportColumnKind::Integer => "integer",
                    ExportColumnKind::Real => "real",
                    ExportColumnKind::Boolean => "boolean",
                    ExportColumnKind::Binary => "binary",
                    ExportColumnKind::DateTime => "datetime",
                    ExportColumnKind::Json => "json",
                    ExportColumnKind::Null => "null",
                };
                let mut obj = HostObject::new()
                    .field("name", c.name.as_str())
                    .field("kind", kind);
                obj = match &c.sql_type {
                    Some(t) => obj.field("sql_type", t.as_str()),
                    None => obj.field("sql_type", HostValue::Null),
                };
                HostValue::from(obj)
            })
            .collect(),
    );

    let mut out_rows = Vec::new();
    let mut byte_budget = 0usize;
    let mut capped = false;
    for row in &snap.rows {
        if out_rows.len() >= MAX_GRID_READ_ROWS {
            capped = true;
            break;
        }
        let row_bytes: usize = row
            .iter()
            .map(|cell| match cell {
                ExportValue::Null => 4,
                ExportValue::Bool(_) => 5,
                ExportValue::Int(_) => 8,
                ExportValue::Text(s) | ExportValue::Numeric(s) => s.len(),
                ExportValue::Bytes(b) => b.len(),
            })
            .sum();
        if !out_rows.is_empty() && byte_budget.saturating_add(row_bytes) > MAX_GRID_READ_BYTES {
            capped = true;
            break;
        }
        byte_budget = byte_budget.saturating_add(row_bytes);
        out_rows.push(HostValue::Array(
            row.iter().map(export_value_to_host_value).collect(),
        ));
    }

    let mut obj = HostObject::new()
        .field("columns", cols)
        .field("rows", HostValue::Array(out_rows))
        .field("total_selected_rows", snap.total_selected_rows as f64)
        .field("truncated", snap.truncated || capped);
    obj = match snap.connection_id.as_deref() {
        Some(c) => obj.field("connection_id", c),
        None => obj.field("connection_id", HostValue::Null),
    };
    obj = match snap.database.as_deref() {
        Some(db) => obj.field("database", db),
        None => obj.field("database", HostValue::Null),
    };
    HostValue::from(obj)
}
