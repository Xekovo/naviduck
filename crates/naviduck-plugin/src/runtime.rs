//! Isolated QuickJS (`gpui-shell`) runtime wrapper and `HostModule("naviduck")` bridge.

use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{AnyWindowHandle, App, Entity, Window};
use gpui_shell::policy::{self, Policy};
use gpui_shell::{HostModule, HostObject, HostValue, ScriptView, ShellRuntime, with_current_app};
use naviduck_model::plugins::{GrantedCapabilities, SUPPORTED_PLUGIN_API};

use crate::manifest::ValidatedPlugin;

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

/// Resets `gpui_shell::policy::default()` when leaving scope so one plugin's policy never leaks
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
    event_tx: async_channel::Sender<HostValue>,
    // Drop view before runtime so JS objects tear down while the QuickJS VM is still alive.
    view: Option<Entity<ScriptView>>,
    #[allow(dead_code)]
    runtime: Rc<ShellRuntime>,
    next_event_seq: u64,
}

impl PluginInstance {
    /// Mounts `plugin` in a fresh isolated `ShellRuntime` with capabilities frozen from `granted`.
    pub fn start(
        plugin: &ValidatedPlugin,
        granted: &GrantedCapabilities,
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

        let (event_tx, event_rx) = async_channel::unbounded::<HostValue>();
        let window_handle = window.window_handle();
        let naviduck_module =
            build_naviduck_module(&plugin.id, window_handle, event_rx, bridge_log);

        let policy = Policy::new()
            .with_application(&plugin.id)
            .with_capabilities(caps)
            .with_data_dir(data_dir)
            .with_storage_path(data_dir.join("storage.json"))
            .with_host_module(naviduck_module)
            .map_err(|err| format!("failed to register host module: {err}"))?;

        let runtime = ShellRuntime::new_isolated()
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
            event_tx,
            view: Some(view),
            runtime,
            next_event_seq: 1,
        })
    }

    /// Sends a command execution event to the plugin's `next_event()` loop.
    pub fn send_command(&mut self, command_id: &str) -> Result<String, String> {
        let req_id = format!("cmd-{}", self.next_event_seq);
        self.next_event_seq = self.next_event_seq.saturating_add(1);

        let event = HostValue::from(
            HostObject::new()
                .field("id", req_id.as_str())
                .field("type", "command")
                .field("command", command_id),
        );

        self.event_tx
            .try_send(event)
            .map_err(|err| format!("plugin runtime is not accepting events: {err}"))?;

        Ok(req_id)
    }

    /// Returns any synchronous/async view build failure surfaced on `ScriptView`.
    pub fn current_error(&self, cx: &App) -> Option<String> {
        self.view
            .as_ref()
            .and_then(|v| v.read(cx).build_error().map(str::to_owned))
    }

    /// Closes the event channel so any pending `next_event()` resolves to `null`, then drops
    /// `ScriptView` cleanly before dropping the VM.
    pub fn shutdown(mut self) {
        self.event_tx.close();
        drop(self.view.take());
    }
}

impl Drop for PluginInstance {
    fn drop(&mut self) {
        self.event_tx.close();
        drop(self.view.take());
    }
}

fn build_naviduck_module(
    plugin_id: &str,
    window_handle: AnyWindowHandle,
    event_rx: async_channel::Receiver<HostValue>,
    bridge_log: Arc<Mutex<HostBridgeLog>>,
) -> HostModule {
    let pid_notify = plugin_id.to_owned();
    let log_notify = bridge_log.clone();

    let pid_respond = plugin_id.to_owned();
    let log_respond = bridge_log;

    HostModule::new("naviduck")
        .declarations(
            "export function api_version(): number;\n\
             export function locale(): string;\n\
             export function notify(levelOrMessage: string, message?: string): boolean;\n\
             export function respond(requestId: string | number, payload?: unknown): boolean;\n\
             export function next_event(): Promise<Record<string, unknown> | null>;\n",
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
                return Err(gpui_shell::HostError::new(format!(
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
            let request_id = match args.value(0)? {
                HostValue::Str(s) => s.clone(),
                HostValue::Number(n) => format!("{}", *n as i64),
                other => {
                    return Err(gpui_shell::HostError::new(format!(
                        "argument 1 must be a string or number, got {}",
                        other.describe()
                    )));
                }
            };
            let payload = args.get(1).cloned().unwrap_or(HostValue::Null);
            if let Ok(mut guard) = log_respond.lock() {
                guard.responses.push(PluginResponse {
                    plugin_id: pid_respond.clone(),
                    request_id,
                    payload,
                });
            }
            Ok(HostValue::from(true))
        })
        .async_function("next_event", move |_| {
            let rx = event_rx.clone();
            Ok(Box::pin(async move {
                match rx.recv().await {
                    Ok(event) => Ok(event),
                    Err(_) => Ok(HostValue::Null),
                }
            }))
        })
}
