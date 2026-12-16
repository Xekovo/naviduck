//! Cross-thread bounded channel bridge between background workers (`naviduck-transfer`,
//! `naviduck-db`) and the main-thread QuickJS (`PluginInstance`) event loop.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use gpui_shell::{HostObject, HostValue};
use naviduck_db::DbError;
use naviduck_model::transfer::{CancelFlag, TransferError};
use tokio::sync::{Notify, watch};

pub const BRIDGE_STREAM_BUFFER: usize = 32;
pub const BRIDGE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_BRIDGE_CHUNK_BYTES: usize = 16 * 1024 * 1024;
const CANCEL_POLL_STEP: Duration = Duration::from_millis(50);

/// Column metadata emitted by JS driver `respond_chunk` (`03-plugin-api.md` §9.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverColumnChunk {
    pub name: String,
    pub type_name: String,
}

/// One message emitted by JS via `respond_chunk(requestId, chunk)` or final `respond`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamChunk {
    Bytes(Vec<u8>),
    Columns(Vec<DriverColumnChunk>),
    Rows(Vec<Vec<Option<String>>>),
    ResultMeta {
        affected_rows: Option<u64>,
        notices: Vec<String>,
    },
    End {
        rows: u64,
        summary: Option<String>,
    },
    Error {
        code: Option<String>,
        message: String,
        disconnected: bool,
        outcome_unknown: bool,
    },
}

struct QueueState {
    items: VecDeque<StreamChunk>,
    closed: bool,
    capacity: usize,
}

struct BoundedStreamInner {
    state: Mutex<QueueState>,
    not_empty: Condvar,
    not_empty_async: Notify,
    not_full: Notify,
}

#[derive(Clone)]
pub struct StreamSender {
    inner: Arc<BoundedStreamInner>,
}

pub struct StreamReceiver {
    inner: Arc<BoundedStreamInner>,
    request_id: String,
    bridge: PluginBridge,
}

fn bounded_stream(
    capacity: usize,
    request_id: String,
    bridge: PluginBridge,
) -> (StreamSender, StreamReceiver) {
    let inner = Arc::new(BoundedStreamInner {
        state: Mutex::new(QueueState {
            items: VecDeque::with_capacity(capacity.min(64)),
            closed: false,
            capacity,
        }),
        not_empty: Condvar::new(),
        not_empty_async: Notify::new(),
        not_full: Notify::new(),
    });
    (
        StreamSender {
            inner: inner.clone(),
        },
        StreamReceiver {
            inner,
            request_id,
            bridge,
        },
    )
}

impl StreamSender {
    pub fn try_send_all(&self, chunks: &[StreamChunk], close_after: bool) -> Result<(), bool> {
        let mut guard = self.inner.state.lock().map_err(|_| false)?;
        if guard.closed {
            return Err(false);
        }
        if guard.items.len() + chunks.len() > guard.capacity {
            return Err(true);
        }
        guard.items.extend(chunks.iter().cloned());
        if close_after {
            guard.closed = true;
        }
        drop(guard);
        self.inner.not_empty.notify_one();
        self.inner.not_empty_async.notify_one();
        Ok(())
    }

    /// Sends final completion/error chunks when `respond()` closes a stream so the terminal
    /// status is never dropped even if the bounded chunk queue is momentarily full.
    pub fn force_send_close(&self, chunks: &[StreamChunk]) {
        if let Ok(mut guard) = self.inner.state.lock()
            && !guard.closed
        {
            guard.items.extend(chunks.iter().cloned());
            guard.closed = true;
        }
        self.inner.not_empty.notify_all();
        self.inner.not_empty_async.notify_waiters();
    }

    pub async fn send_all(&self, chunks: Vec<StreamChunk>, close_after: bool) -> bool {
        loop {
            match self.try_send_all(&chunks, close_after) {
                Ok(()) => return true,
                Err(false) => return false,
                Err(true) => {
                    self.inner.not_full.notified().await;
                }
            }
        }
    }

    pub fn close(&self) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.closed = true;
        }
        self.inner.not_empty.notify_all();
        self.inner.not_empty_async.notify_waiters();
        // Wake producers waiting for queue capacity so they observe the closed state.
        self.inner.not_full.notify_waiters();
    }
}

impl StreamReceiver {
    /// Pops an already-buffered chunk without closing or cancelling the stream if empty.
    pub fn try_recv_chunk(&self) -> Result<Option<StreamChunk>, TransferError> {
        let mut guard =
            self.inner.state.lock().map_err(|_| {
                TransferError::Io(std::io::Error::other("plugin stream lock poisoned"))
            })?;
        if let Some(chunk) = guard.items.pop_front() {
            drop(guard);
            self.inner.not_full.notify_one();
            return Ok(Some(chunk));
        }
        Ok(None)
    }

    /// Waits for the next chunk, returning `Err(Cancelled)` on cancel, `Err(Other)` on idle
    /// timeout or JS error, or `Ok(None)` cleanly on stream end.
    pub fn recv_chunk(
        &self,
        cancel: &CancelFlag,
        idle_timeout: Duration,
    ) -> Result<Option<StreamChunk>, TransferError> {
        let mut last_activity = Instant::now();
        let mut guard =
            self.inner.state.lock().map_err(|_| {
                TransferError::Io(std::io::Error::other("plugin stream lock poisoned"))
            })?;

        loop {
            if let Some(chunk) = guard.items.pop_front() {
                drop(guard);
                self.inner.not_full.notify_one();
                return Ok(Some(chunk));
            }
            if guard.closed {
                return Ok(None);
            }
            if cancel.load(Ordering::Relaxed) {
                guard.closed = true;
                drop(guard);
                self.inner.not_full.notify_waiters();
                self.bridge.push_cancel(&self.request_id);
                return Err(TransferError::Cancelled);
            }
            let elapsed = last_activity.elapsed();
            if elapsed >= idle_timeout {
                guard.closed = true;
                drop(guard);
                self.inner.not_full.notify_waiters();
                self.bridge.push_cancel(&self.request_id);
                return Err(TransferError::Io(std::io::Error::other(format!(
                    "plugin timed out waiting for `{}` after {}s",
                    self.request_id,
                    idle_timeout.as_secs()
                ))));
            }
            let wait_for = (idle_timeout - elapsed).min(CANCEL_POLL_STEP);
            let (next_guard, _) =
                self.inner
                    .not_empty
                    .wait_timeout(guard, wait_for)
                    .map_err(|_| {
                        TransferError::Io(std::io::Error::other("plugin stream wait poisoned"))
                    })?;
            guard = next_guard;
            if !guard.items.is_empty() {
                last_activity = Instant::now();
            }
        }
    }

    /// Async counterpart to [`Self::recv_chunk`] for Tokio-driven JS driver streams.
    pub async fn recv_chunk_async(
        &self,
        idle_timeout: Duration,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<Option<StreamChunk>, DbError> {
        let mut last_activity = Instant::now();
        loop {
            let notified = self.inner.not_empty_async.notified();
            {
                let mut guard = self
                    .inner
                    .state
                    .lock()
                    .map_err(|_| DbError::msg("plugin stream lock poisoned"))?;
                if let Some(chunk) = guard.items.pop_front() {
                    drop(guard);
                    self.inner.not_full.notify_one();
                    return Ok(Some(chunk));
                }
                if guard.closed {
                    return Ok(None);
                }
                if *cancel_rx.borrow() {
                    guard.closed = true;
                    drop(guard);
                    self.inner.not_full.notify_waiters();
                    self.bridge.push_cancel(&self.request_id);
                    return Err(DbError::coded("cancelled", "Query cancelled."));
                }
            }
            let elapsed = last_activity.elapsed();
            if elapsed >= idle_timeout {
                if let Ok(mut guard) = self.inner.state.lock() {
                    guard.closed = true;
                }
                self.inner.not_full.notify_waiters();
                self.bridge.push_cancel(&self.request_id);
                return Err(DbError::coded(
                    "naviduck.read_timeout",
                    format!(
                        "plugin timed out waiting for `{}` after {}s",
                        self.request_id,
                        idle_timeout.as_secs()
                    ),
                ));
            }
            let remaining = idle_timeout - elapsed;
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        if let Ok(mut guard) = self.inner.state.lock() {
                            guard.closed = true;
                        }
                        self.inner.not_full.notify_waiters();
                        self.bridge.push_cancel(&self.request_id);
                        return Err(DbError::coded("cancelled", "Query cancelled."));
                    }
                }
                _ = tokio::time::sleep(remaining) => {
                    if let Ok(mut guard) = self.inner.state.lock() {
                        guard.closed = true;
                    }
                    self.inner.not_full.notify_waiters();
                    self.bridge.push_cancel(&self.request_id);
                    return Err(DbError::coded(
                        "naviduck.read_timeout",
                        format!(
                            "plugin timed out waiting for `{}` after {}s",
                            self.request_id,
                            idle_timeout.as_secs()
                        ),
                    ));
                }
                _ = notified => {
                    if let Ok(guard) = self.inner.state.lock()
                        && !guard.items.is_empty()
                    {
                        last_activity = Instant::now();
                    }
                }
            }
        }
    }
}

impl Drop for StreamReceiver {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.closed = true;
        }
        self.inner.not_full.notify_waiters();
        self.bridge.remove_waiter(&self.request_id);
    }
}

struct UnaryInner {
    result: Mutex<Option<HostValue>>,
    closed: Mutex<bool>,
    ready: Condvar,
    ready_async: Notify,
}

pub struct UnaryReceiver {
    inner: Arc<UnaryInner>,
    request_id: String,
    bridge: PluginBridge,
}

impl UnaryReceiver {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<HostValue, TransferError> {
        let start = Instant::now();
        let mut guard = self
            .inner
            .result
            .lock()
            .map_err(|_| TransferError::Io(std::io::Error::other("unary lock poisoned")))?;
        loop {
            if let Some(val) = guard.take() {
                return Ok(val);
            }
            if *self.inner.closed.lock().unwrap_or_else(|e| e.into_inner()) {
                return Err(TransferError::Io(std::io::Error::other(
                    "plugin unloaded before replying",
                )));
            }
            let elapsed = start.elapsed();
            if elapsed >= timeout {
                self.bridge.push_cancel(&self.request_id);
                return Err(TransferError::Io(std::io::Error::other(format!(
                    "plugin timed out waiting for `{}` after {}s",
                    self.request_id,
                    timeout.as_secs()
                ))));
            }
            let wait_for = (timeout - elapsed).min(CANCEL_POLL_STEP);
            let (next_guard, _) = self
                .inner
                .ready
                .wait_timeout(guard, wait_for)
                .map_err(|_| TransferError::Io(std::io::Error::other("unary wait poisoned")))?;
            guard = next_guard;
        }
    }

    /// Async counterpart to [`Self::recv_timeout`] for Tokio-driven JS driver calls.
    pub async fn recv_timeout_async(&self, timeout: Duration) -> Result<HostValue, DbError> {
        let start = Instant::now();
        loop {
            let notified = self.inner.ready_async.notified();
            {
                let mut guard = self
                    .inner
                    .result
                    .lock()
                    .map_err(|_| DbError::msg("unary lock poisoned"))?;
                if let Some(val) = guard.take() {
                    return Ok(val);
                }
                if *self.inner.closed.lock().unwrap_or_else(|e| e.into_inner()) {
                    return Err(DbError::coded(
                        "naviduck.session_closed",
                        "plugin unloaded before replying",
                    )
                    .with_session_loss(false));
                }
            }
            let elapsed = start.elapsed();
            if elapsed >= timeout {
                self.bridge.push_cancel(&self.request_id);
                return Err(DbError::coded(
                    "naviduck.timeout",
                    format!(
                        "plugin timed out waiting for `{}` after {}s",
                        self.request_id,
                        timeout.as_secs()
                    ),
                ));
            }
            let remaining = timeout - elapsed;
            tokio::select! {
                _ = tokio::time::sleep(remaining) => {
                    self.bridge.push_cancel(&self.request_id);
                    return Err(DbError::coded(
                        "naviduck.timeout",
                        format!(
                            "plugin timed out waiting for `{}` after {}s",
                            self.request_id,
                            timeout.as_secs()
                        ),
                    ));
                }
                _ = notified => {}
            }
        }
    }
}

impl Drop for UnaryReceiver {
    fn drop(&mut self) {
        self.bridge.remove_waiter(&self.request_id);
    }
}

enum Waiter {
    Unary(Arc<UnaryInner>),
    Stream(StreamSender),
}

struct BridgeInner {
    plugin_id: String,
    event_tx: async_channel::Sender<HostValue>,
    next_seq: AtomicU64,
    shutdown: watch::Sender<bool>,
    waiters: Mutex<HashMap<String, Waiter>>,
}

/// Shared request/stream coordinator between `PluginInstance` (main thread) and worker callers.
#[derive(Clone)]
pub struct PluginBridge {
    inner: Arc<BridgeInner>,
}

impl PluginBridge {
    pub fn new(plugin_id: String, event_tx: async_channel::Sender<HostValue>) -> Self {
        let (shutdown, _) = watch::channel(false);
        Self {
            inner: Arc::new(BridgeInner {
                plugin_id,
                event_tx,
                next_seq: AtomicU64::new(1),
                shutdown,
                waiters: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn plugin_id(&self) -> &str {
        &self.inner.plugin_id
    }

    pub fn next_request_id(&self, prefix: &str) -> String {
        let seq = self.inner.next_seq.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}-{seq}")
    }

    pub fn shutdown_receiver(&self) -> watch::Receiver<bool> {
        self.inner.shutdown.subscribe()
    }

    pub fn is_shutdown(&self) -> bool {
        *self.inner.shutdown.borrow()
    }

    pub fn push_event(&self, event: HostValue) -> Result<(), String> {
        if self.is_shutdown() {
            return Err("plugin runtime has been unloaded".to_owned());
        }
        self.inner
            .event_tx
            .try_send(event)
            .map_err(|err| format!("plugin runtime is not accepting events: {err}"))
    }

    pub fn push_cancel(&self, request_id: &str) {
        self.remove_waiter(request_id);
        let cancel_ev = HostValue::from(
            HostObject::new()
                .field("id", request_id)
                .field("type", "cancel")
                .field("kind", "cancel")
                .field("request_id", request_id),
        );
        let _ = self.inner.event_tx.try_send(cancel_ev);
    }

    pub fn send_unary(
        &self,
        prefix: &str,
        mut event_obj: HostObject,
    ) -> Result<(String, UnaryReceiver), String> {
        let req_id = self.next_request_id(prefix);
        event_obj = event_obj
            .field("id", req_id.as_str())
            .field("request_id", req_id.as_str());
        let inner = Arc::new(UnaryInner {
            result: Mutex::new(None),
            closed: Mutex::new(false),
            ready: Condvar::new(),
            ready_async: Notify::new(),
        });
        {
            let mut waiters = self
                .inner
                .waiters
                .lock()
                .map_err(|_| "bridge lock poisoned".to_owned())?;
            waiters.insert(req_id.clone(), Waiter::Unary(inner.clone()));
        }
        if let Err(err) = self.push_event(HostValue::from(event_obj)) {
            self.remove_waiter(&req_id);
            return Err(err);
        }
        Ok((
            req_id.clone(),
            UnaryReceiver {
                inner,
                request_id: req_id,
                bridge: self.clone(),
            },
        ))
    }

    pub fn open_stream(&self, prefix: &str) -> (String, StreamReceiver) {
        let req_id = self.next_request_id(prefix);
        let (tx, rx) = bounded_stream(BRIDGE_STREAM_BUFFER, req_id.clone(), self.clone());
        if let Ok(mut waiters) = self.inner.waiters.lock() {
            waiters.insert(req_id.clone(), Waiter::Stream(tx));
        }
        (req_id, rx)
    }

    pub fn remove_waiter(&self, request_id: &str) {
        if let Ok(mut waiters) = self.inner.waiters.lock() {
            waiters.remove(request_id);
        }
    }

    /// Resolves a unary `respond(id, payload)` or terminates/errors a matching stream.
    pub fn resolve_response(&self, request_id: &str, payload: &HostValue) {
        let waiter = {
            let Ok(mut waiters) = self.inner.waiters.lock() else {
                return;
            };
            waiters.remove(request_id)
        };
        match waiter {
            Some(Waiter::Unary(unary)) => {
                if let Ok(mut guard) = unary.result.lock() {
                    *guard = Some(payload.clone());
                }
                unary.ready.notify_all();
                unary.ready_async.notify_waiters();
            }
            Some(Waiter::Stream(tx)) => {
                let parsed = parse_stream_chunks(payload);
                match parsed {
                    Ok((mut chunks, done)) => {
                        if !done {
                            chunks.push(StreamChunk::End {
                                rows: 0,
                                summary: None,
                            });
                        }
                        tx.force_send_close(&chunks);
                    }
                    Err(err) => {
                        tx.force_send_close(&[StreamChunk::Error {
                            code: None,
                            message: err,
                            disconnected: false,
                            outcome_unknown: false,
                        }]);
                    }
                }
            }
            None => {}
        }
    }

    /// Looks up a stream sender for `respond_chunk(request_id, chunk)`.
    pub fn stream_sender(&self, request_id: &str) -> Option<StreamSender> {
        let waiters = self.inner.waiters.lock().ok()?;
        match waiters.get(request_id) {
            Some(Waiter::Stream(tx)) => Some(tx.clone()),
            _ => None,
        }
    }

    pub fn shutdown(&self) {
        self.inner.shutdown.send_replace(true);
        self.inner.event_tx.close();
        if let Ok(mut waiters) = self.inner.waiters.lock() {
            for (_, waiter) in waiters.drain() {
                match waiter {
                    Waiter::Unary(unary) => {
                        if let Ok(mut closed) = unary.closed.lock() {
                            *closed = true;
                        }
                        unary.ready.notify_all();
                        unary.ready_async.notify_waiters();
                    }
                    Waiter::Stream(tx) => tx.close(),
                }
            }
        }
    }
}

/// Looks up a field on a `HostValue::Object` slice.
pub fn obj_get<'a>(obj: &'a [(String, HostValue)], key: &str) -> Option<&'a HostValue> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Parses one `respond_chunk(id, payload)` or final `respond(id, payload)` object into stream
/// chunks plus `done` flag.
pub fn parse_stream_chunks(payload: &HostValue) -> Result<(Vec<StreamChunk>, bool), String> {
    let HostValue::Object(top_obj) = payload else {
        return Err(format!(
            "chunk payload must be an object, got {}",
            payload.describe()
        ));
    };

    if matches!(obj_get(top_obj, "ok"), Some(HostValue::Bool(false)))
        || matches!(obj_get(top_obj, "error"), Some(v) if !matches!(v, HostValue::Null))
    {
        let code = obj_get(top_obj, "code")
            .and_then(host_value_as_str)
            .map(str::to_owned);
        let message = obj_get(top_obj, "error")
            .and_then(host_value_as_str)
            .or_else(|| obj_get(top_obj, "message").and_then(host_value_as_str))
            .unwrap_or("plugin reported error")
            .to_owned();
        let disconnected = matches!(
            obj_get(top_obj, "disconnected"),
            Some(HostValue::Bool(true))
        );
        let outcome_unknown = match obj_get(top_obj, "outcome_unknown") {
            Some(HostValue::Bool(explicit)) => *explicit,
            _ => disconnected,
        };
        return Ok((
            vec![StreamChunk::Error {
                code,
                message,
                disconnected,
                outcome_unknown,
            }],
            true,
        ));
    }

    let obj = match obj_get(top_obj, "data") {
        Some(HostValue::Object(inner)) => inner.as_slice(),
        _ => top_obj.as_slice(),
    };

    let mut chunks = Vec::new();

    if let Some(val) = obj_get(obj, "bytes_base64")
        && !matches!(val, HostValue::Null)
    {
        let b64 = host_value_as_str(val)
            .ok_or_else(|| "`bytes_base64` must be a base64 string".to_owned())?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|err| format!("invalid `bytes_base64` payload: {err}"))?;
        if bytes.len() > MAX_BRIDGE_CHUNK_BYTES {
            return Err(format!(
                "chunk size {} bytes exceeds limit of {} bytes",
                bytes.len(),
                MAX_BRIDGE_CHUNK_BYTES
            ));
        }
        chunks.push(StreamChunk::Bytes(bytes));
    } else if let Some(val) = obj_get(obj, "text")
        && !matches!(val, HostValue::Null)
    {
        let text = host_value_as_str(val).ok_or_else(|| "`text` must be a string".to_owned())?;
        if text.len() > MAX_BRIDGE_CHUNK_BYTES {
            return Err(format!(
                "chunk size {} bytes exceeds limit of {} bytes",
                text.len(),
                MAX_BRIDGE_CHUNK_BYTES
            ));
        }
        chunks.push(StreamChunk::Bytes(text.as_bytes().to_vec()));
    }

    if let Some(val) = obj_get(obj, "columns")
        && !matches!(val, HostValue::Null)
    {
        let HostValue::Array(raw_cols) = val else {
            return Err("`columns` must be an array of column objects".to_owned());
        };
        let mut parsed_cols = Vec::with_capacity(raw_cols.len());
        for col_val in raw_cols {
            let HostValue::Object(col_obj) = col_val else {
                return Err("each entry in `columns` must be an object".to_owned());
            };
            let name = obj_get(col_obj, "name")
                .and_then(host_value_as_str)
                .ok_or_else(|| "column object missing string `name`".to_owned())?
                .to_owned();
            let type_name = obj_get(col_obj, "type")
                .or_else(|| obj_get(col_obj, "type_name"))
                .and_then(host_value_as_str)
                .unwrap_or("")
                .to_owned();
            parsed_cols.push(DriverColumnChunk { name, type_name });
        }
        chunks.push(StreamChunk::Columns(parsed_cols));
    }

    if let Some(val) = obj_get(obj, "rows")
        && !matches!(val, HostValue::Null)
    {
        let HostValue::Array(raw_rows) = val else {
            return Err("`rows` must be an array of row arrays".to_owned());
        };
        let mut parsed_rows = Vec::with_capacity(raw_rows.len());
        let mut approx_bytes = 0usize;
        for row_val in raw_rows {
            let HostValue::Array(cells) = row_val else {
                return Err("each entry in `rows` must be an array".to_owned());
            };
            let mut row = Vec::with_capacity(cells.len());
            for cell in cells {
                let text = host_cell_to_option_string(cell);
                if let Some(s) = &text {
                    approx_bytes = approx_bytes.saturating_add(s.len());
                }
                row.push(text);
            }
            if approx_bytes > MAX_BRIDGE_CHUNK_BYTES {
                return Err(format!(
                    "row chunk size exceeds limit of {} bytes",
                    MAX_BRIDGE_CHUNK_BYTES
                ));
            }
            parsed_rows.push(row);
        }
        chunks.push(StreamChunk::Rows(parsed_rows));
    }

    let affected_rows = match obj_get(obj, "affected_rows") {
        Some(HostValue::Number(n)) if n.is_finite() && *n >= 0.0 => Some(*n as u64),
        _ => None,
    };
    let notices = match obj_get(obj, "notices") {
        Some(HostValue::Array(items)) => items
            .iter()
            .filter_map(host_value_as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    if affected_rows.is_some() || !notices.is_empty() {
        chunks.push(StreamChunk::ResultMeta {
            affected_rows,
            notices,
        });
    }

    let done = matches!(obj_get(obj, "done"), Some(HostValue::Bool(true)))
        || matches!(obj_get(top_obj, "done"), Some(HostValue::Bool(true)));
    if done {
        let rows = match obj_get(obj, "rows_total").or_else(|| obj_get(obj, "row_count")) {
            Some(HostValue::Number(n)) => n.max(0.0) as u64,
            _ => 0,
        };
        let summary = obj_get(obj, "summary")
            .and_then(host_value_as_str)
            .map(str::to_owned);
        chunks.push(StreamChunk::End { rows, summary });
    }

    Ok((chunks, done))
}

pub fn host_value_as_str(val: &HostValue) -> Option<&str> {
    match val {
        HostValue::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn host_cell_to_option_string(val: &HostValue) -> Option<String> {
    match val {
        HostValue::Null => None,
        HostValue::Bool(b) => Some(b.to_string()),
        HostValue::Number(n) => Some(
            if n.fract() == 0.0 && *n >= i64::MIN as f64 && *n <= i64::MAX as f64 {
                (*n as i64).to_string()
            } else {
                n.to_string()
            },
        ),
        HostValue::Str(s) => Some(s.clone()),
        other => Some(serde_json::to_string(&host_value_to_json(other)).unwrap_or_default()),
    }
}

pub fn json_to_host_value(val: &serde_json::Value) -> HostValue {
    match val {
        serde_json::Value::Null => HostValue::Null,
        serde_json::Value::Bool(b) => HostValue::Bool(*b),
        serde_json::Value::Number(n) => HostValue::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => HostValue::Str(s.clone()),
        serde_json::Value::Array(items) => {
            HostValue::Array(items.iter().map(json_to_host_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = Vec::with_capacity(map.len());
            for (k, v) in map {
                out.push((k.clone(), json_to_host_value(v)));
            }
            HostValue::Object(out)
        }
    }
}

pub fn host_value_to_json(val: &HostValue) -> serde_json::Value {
    match val {
        HostValue::Null => serde_json::Value::Null,
        HostValue::Bool(b) => serde_json::Value::Bool(*b),
        HostValue::Number(n) => {
            if n.is_finite() && n.fract() == 0.0 && *n >= i64::MIN as f64 && *n <= i64::MAX as f64 {
                serde_json::Value::Number((*n as i64).into())
            } else {
                serde_json::Number::from_f64(*n)
                    .map(serde_json::Value::Number)
                    .unwrap_or(serde_json::Value::Null)
            }
        }
        HostValue::Str(s) => serde_json::Value::String(s.clone()),
        HostValue::Array(items) => {
            serde_json::Value::Array(items.iter().map(host_value_to_json).collect())
        }
        HostValue::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), host_value_to_json(v));
            }
            serde_json::Value::Object(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_disconnect_error_respects_explicit_outcome_unknown_false() {
        for (extra, expected) in [
            (None, true),
            (Some((true, true)), true),
            (Some((false, false)), false),
        ] {
            let mut obj = HostObject::new()
                .field("ok", false)
                .field("error", "connection lost")
                .field("disconnected", true);
            if let Some((_, value)) = extra {
                obj = obj.field("outcome_unknown", value);
            }
            let (chunks, done) = parse_stream_chunks(&HostValue::from(obj)).unwrap();
            assert!(done);
            match &chunks[0] {
                StreamChunk::Error {
                    outcome_unknown, ..
                } => assert_eq!(*outcome_unknown, expected),
                other => panic!("expected error chunk, got {other:?}"),
            }
        }
    }
}
