//! Streaming HTTP / SSE client for OpenAI-compatible, Anthropic, and Google Gemini APIs.

use std::time::{Duration, Instant};

use naviduck_model::ai::{AiProviderKind, AiWireProtocol};
use reqwest::Url;
use rust_i18n::t;
use serde_json::{Value, json};
use tokio::sync::oneshot;

const ANTHROPIC_VERSION: &str = "2023-06-01";
const DEFAULT_ANTHROPIC_MAX_TOKENS: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessagePayload {
    pub role: ChatRole,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessagePayload>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestConnectionOutcome {
    pub elapsed_ms: u64,
    pub models_count: Option<usize>,
    pub model_listed: Option<bool>,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum AiClientError {
    #[error("invalid API host: {0}")]
    InvalidHost(String),
    #[error("missing model")]
    MissingModel,
    #[error("missing API key")]
    MissingApiKey,
    #[error("HTTP {status}: {body}")]
    Http { status: u16, body: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("response parse error: {0}")]
    Parse(String),
    #[error("cancelled")]
    Cancelled,
}

impl AiClientError {
    pub fn localized_message(&self) -> String {
        match self {
            Self::InvalidHost(detail) => t!("ai.error.invalid_host", detail = detail).to_string(),
            Self::MissingModel => t!("ai.error.missing_model").to_string(),
            Self::MissingApiKey => t!("ai.error.missing_api_key").to_string(),
            Self::Http { status, body } => {
                t!("ai.error.http_status", status = status, detail = body).to_string()
            }
            Self::Network(detail) => t!("ai.error.network", detail = detail).to_string(),
            Self::Parse(detail) => t!("ai.error.parse", detail = detail).to_string(),
            Self::Cancelled => t!("ai.error.cancelled").to_string(),
        }
    }
}

/// Normalizes a user-supplied or preset API host into a validated base URL without a trailing slash.
pub fn normalize_api_host(
    provider: AiProviderKind,
    raw_host: &str,
) -> Result<String, AiClientError> {
    let candidate = raw_host.trim();
    let candidate = if candidate.is_empty() {
        provider.default_host()
    } else {
        candidate
    };
    if candidate.is_empty() {
        return Err(AiClientError::InvalidHost(
            "API host cannot be empty".to_string(),
        ));
    }

    let with_scheme = if candidate.contains("://") {
        candidate.to_string()
    } else if is_local_host(candidate) {
        format!("http://{candidate}")
    } else {
        format!("https://{candidate}")
    };

    let parsed = Url::parse(&with_scheme).map_err(|e| AiClientError::InvalidHost(e.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AiClientError::InvalidHost(format!(
            "unsupported URL scheme `{}`",
            parsed.scheme()
        )));
    }
    if parsed.host_str().is_none() {
        return Err(AiClientError::InvalidHost("missing hostname".to_string()));
    }
    Ok(with_scheme.trim_end_matches('/').to_string())
}

fn is_local_host(raw: &str) -> bool {
    let host_part = raw.split('/').next().unwrap_or(raw);
    let lower = host_part.to_ascii_lowercase();
    lower == "localhost"
        || lower.starts_with("localhost:")
        || lower == "127.0.0.1"
        || lower.starts_with("127.0.0.1:")
        || lower == "[::1]"
        || lower.starts_with("[::1]:")
        || lower == "0.0.0.0"
        || lower.starts_with("0.0.0.0:")
}

fn build_http_client(base_url: &str) -> Result<reqwest::Client, AiClientError> {
    naviduck_db::runtime::init_tls_provider();
    let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(15));
    if let Ok(parsed) = Url::parse(base_url)
        && parsed.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1" || h == "[::1]"
        })
    {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| AiClientError::Network(e.to_string()))
}

fn validate_api_key<'a>(
    provider: AiProviderKind,
    raw_host: &str,
    api_key: Option<&'a str>,
) -> Result<Option<&'a str>, AiClientError> {
    let key = api_key.map(str::trim).filter(|s| !s.is_empty());
    if key.is_none() && provider.requires_api_key() && raw_host.trim().is_empty() {
        return Err(AiClientError::MissingApiKey);
    }
    Ok(key)
}

fn summarize_error_body(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Empty error body".to_string();
    }
    if let Ok(json) = serde_json::from_str::<Value>(trimmed)
        && let Some(msg) = json
            .pointer("/error/message")
            .or_else(|| json.get("message"))
            .or_else(|| json.get("detail"))
            .and_then(|v| v.as_str())
    {
        return truncate_chars(msg.trim(), 240);
    }
    truncate_chars(trimmed, 240)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Fetches available model IDs from `{host}/models`.
pub async fn fetch_models(
    provider: AiProviderKind,
    raw_host: &str,
    api_key: Option<&str>,
) -> Result<Vec<String>, AiClientError> {
    let base = normalize_api_host(provider, raw_host)?;
    let key = validate_api_key(provider, raw_host, api_key)?;
    let client = build_http_client(&base)?;
    let url = format!("{base}/models");

    let mut req = client.get(&url).timeout(Duration::from_secs(20));
    req = apply_auth_headers(req, provider.wire_protocol(), key);

    let resp = req
        .send()
        .await
        .map_err(|e| AiClientError::Network(e.to_string()))?;
    let status = resp.status().as_u16();
    let body = resp
        .text()
        .await
        .map_err(|e| AiClientError::Network(e.to_string()))?;
    if !(200..300).contains(&status) {
        return Err(AiClientError::Http {
            status,
            body: summarize_error_body(&body),
        });
    }

    parse_models_response(provider.wire_protocol(), &body)
}

fn apply_auth_headers(
    mut req: reqwest::RequestBuilder,
    protocol: AiWireProtocol,
    api_key: Option<&str>,
) -> reqwest::RequestBuilder {
    match protocol {
        AiWireProtocol::OpenAiCompatible => {
            if let Some(key) = api_key {
                req = req.bearer_auth(key);
            }
        }
        AiWireProtocol::Anthropic => {
            req = req.header("anthropic-version", ANTHROPIC_VERSION);
            if let Some(key) = api_key {
                req = req.header("x-api-key", key);
            }
        }
        AiWireProtocol::GoogleGemini => {
            if let Some(key) = api_key {
                req = req.header("x-goog-api-key", key);
            }
        }
    }
    req
}

fn parse_models_response(
    protocol: AiWireProtocol,
    body: &str,
) -> Result<Vec<String>, AiClientError> {
    let val: Value = serde_json::from_str(body).map_err(|e| AiClientError::Parse(e.to_string()))?;
    let mut models = Vec::new();
    match protocol {
        AiWireProtocol::OpenAiCompatible | AiWireProtocol::Anthropic => {
            let arr = val
                .get("data")
                .and_then(|v| v.as_array())
                .or_else(|| val.as_array())
                .ok_or_else(|| AiClientError::Parse("missing `data` array".to_string()))?;
            for item in arr {
                if let Some(id) = item
                    .get("id")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                {
                    models.push(id.to_string());
                }
            }
        }
        AiWireProtocol::GoogleGemini => {
            let arr = val
                .get("models")
                .and_then(|v| v.as_array())
                .ok_or_else(|| AiClientError::Parse("missing `models` array".to_string()))?;
            for item in arr {
                if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    models.push(name.strip_prefix("models/").unwrap_or(name).to_string());
                }
            }
        }
    }
    models.sort();
    models.dedup();
    Ok(models)
}

/// Tests connectivity to the configured provider. Probes `/models` first and falls back to a
/// 1-token chat completion when a proxy returns 404/405 for `/models` and a model is specified.
pub async fn test_connection(
    provider: AiProviderKind,
    raw_host: &str,
    api_key: Option<&str>,
    model: &str,
) -> Result<TestConnectionOutcome, AiClientError> {
    let started = Instant::now();
    match fetch_models(provider, raw_host, api_key).await {
        Ok(models) => {
            let model_trimmed = model.trim();
            let model_listed =
                (!model_trimmed.is_empty()).then(|| models.iter().any(|m| m == model_trimmed));
            Ok(TestConnectionOutcome {
                elapsed_ms: started.elapsed().as_millis() as u64,
                models_count: Some(models.len()),
                model_listed,
            })
        }
        Err(AiClientError::Http { status, .. })
            if matches!(status, 404 | 405) && !model.trim().is_empty() =>
        {
            let req = AiChatRequest {
                model: model.trim().to_string(),
                messages: vec![ChatMessagePayload {
                    role: ChatRole::User,
                    content: "ping".to_string(),
                }],
                max_tokens: Some(1),
                temperature: None,
            };
            let (_tx, rx) = oneshot::channel();
            stream_chat(provider, raw_host, api_key, req, rx, |_| true).await?;
            Ok(TestConnectionOutcome {
                elapsed_ms: started.elapsed().as_millis() as u64,
                models_count: None,
                model_listed: None,
            })
        }
        Err(err) => Err(err),
    }
}

/// Executes a streaming chat completion over SSE, invoking `on_delta` for each incremental chunk.
/// Dropping or firing `cancel_rx` aborts the active HTTP stream immediately.
pub async fn stream_chat(
    provider: AiProviderKind,
    raw_host: &str,
    api_key: Option<&str>,
    req: AiChatRequest,
    mut cancel_rx: oneshot::Receiver<()>,
    mut on_delta: impl FnMut(&str) -> bool,
) -> Result<String, AiClientError> {
    if req.model.trim().is_empty() {
        return Err(AiClientError::MissingModel);
    }
    let base = normalize_api_host(provider, raw_host)?;
    let key = validate_api_key(provider, raw_host, api_key)?;
    let protocol = provider.wire_protocol();
    let client = build_http_client(&base)?;

    let (url, body) = build_chat_payload(protocol, &base, &req);
    let mut builder = client
        .post(&url)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream, application/json")
        .body(serde_json::to_vec(&body).map_err(|e| AiClientError::Parse(e.to_string()))?);
    builder = apply_auth_headers(builder, protocol, key);

    let mut resp = tokio::select! {
        _ = &mut cancel_rx => return Err(AiClientError::Cancelled),
        res = builder.send() => res.map_err(|e| AiClientError::Network(e.to_string()))?,
    };

    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let err_text = resp
            .text()
            .await
            .map_err(|e| AiClientError::Network(e.to_string()))?;
        return Err(AiClientError::Http {
            status,
            body: summarize_error_body(&err_text),
        });
    }

    let is_json = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("application/json") && !ct.contains("text/event-stream"));

    if is_json {
        let raw = tokio::select! {
            _ = &mut cancel_rx => return Err(AiClientError::Cancelled),
            res = resp.text() => res.map_err(|e| AiClientError::Network(e.to_string()))?,
        };
        let text = parse_non_streaming_reply(protocol, &raw)?;
        if !text.is_empty() && !on_delta(&text) {
            return Err(AiClientError::Cancelled);
        }
        return Ok(text);
    }

    let mut full = String::new();
    let mut sse = SseLineParser::default();
    loop {
        let chunk = tokio::select! {
            _ = &mut cancel_rx => return Err(AiClientError::Cancelled),
            res = resp.chunk() => res.map_err(|e| AiClientError::Network(e.to_string()))?,
        };
        let Some(bytes) = chunk else {
            break;
        };
        for event_data in sse.push_bytes(&bytes) {
            if event_data == "[DONE]" {
                return Ok(full);
            }
            if let Some(delta) = parse_sse_delta(protocol, &event_data)?
                && !delta.is_empty()
            {
                full.push_str(&delta);
                if !on_delta(&delta) {
                    return Err(AiClientError::Cancelled);
                }
            }
        }
    }
    for event_data in sse.finish() {
        if event_data == "[DONE]" {
            break;
        }
        if let Some(delta) = parse_sse_delta(protocol, &event_data)?
            && !delta.is_empty()
        {
            full.push_str(&delta);
            if !on_delta(&delta) {
                return Err(AiClientError::Cancelled);
            }
        }
    }
    Ok(full)
}

fn build_chat_payload(
    protocol: AiWireProtocol,
    base: &str,
    req: &AiChatRequest,
) -> (String, Value) {
    match protocol {
        AiWireProtocol::OpenAiCompatible => {
            let msgs: Vec<Value> = req
                .messages
                .iter()
                .map(|m| {
                    let role = match m.role {
                        ChatRole::System => "system",
                        ChatRole::User => "user",
                        ChatRole::Assistant => "assistant",
                    };
                    json!({ "role": role, "content": m.content })
                })
                .collect();
            let mut body = json!({
                "model": req.model,
                "messages": msgs,
                "stream": true,
            });
            if let Some(max_tokens) = req.max_tokens {
                body["max_tokens"] = json!(max_tokens);
            }
            if let Some(temp) = req.temperature {
                body["temperature"] = json!(temp);
            }
            (format!("{base}/chat/completions"), body)
        }
        AiWireProtocol::Anthropic => {
            let system_parts: Vec<&str> = req
                .messages
                .iter()
                .filter(|m| m.role == ChatRole::System && !m.content.trim().is_empty())
                .map(|m| m.content.as_str())
                .collect();
            let msgs: Vec<Value> = req
                .messages
                .iter()
                .filter(|m| m.role != ChatRole::System)
                .map(|m| {
                    let role = match m.role {
                        ChatRole::Assistant => "assistant",
                        ChatRole::User | ChatRole::System => "user",
                    };
                    json!({ "role": role, "content": m.content })
                })
                .collect();
            let mut body = json!({
                "model": req.model,
                "max_tokens": req.max_tokens.unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS),
                "messages": msgs,
                "stream": true,
            });
            if !system_parts.is_empty() {
                body["system"] = json!(system_parts.join("\n\n"));
            }
            if let Some(temp) = req.temperature {
                body["temperature"] = json!(temp);
            }
            (format!("{base}/messages"), body)
        }
        AiWireProtocol::GoogleGemini => {
            let system_parts: Vec<&str> = req
                .messages
                .iter()
                .filter(|m| m.role == ChatRole::System && !m.content.trim().is_empty())
                .map(|m| m.content.as_str())
                .collect();
            let contents: Vec<Value> = req
                .messages
                .iter()
                .filter(|m| m.role != ChatRole::System)
                .map(|m| {
                    let role = match m.role {
                        ChatRole::Assistant => "model",
                        ChatRole::User | ChatRole::System => "user",
                    };
                    json!({ "role": role, "parts": [{ "text": m.content }] })
                })
                .collect();
            let mut body = json!({ "contents": contents });
            if !system_parts.is_empty() {
                body["system_instruction"] = json!({
                    "parts": [{ "text": system_parts.join("\n\n") }]
                });
            }
            let mut gen_cfg = serde_json::Map::new();
            if let Some(max_tokens) = req.max_tokens {
                gen_cfg.insert("maxOutputTokens".into(), json!(max_tokens));
            }
            if let Some(temp) = req.temperature {
                gen_cfg.insert("temperature".into(), json!(temp));
            }
            if !gen_cfg.is_empty() {
                body["generationConfig"] = Value::Object(gen_cfg);
            }
            let model_seg = req.model.strip_prefix("models/").unwrap_or(&req.model);
            (
                format!("{base}/models/{model_seg}:streamGenerateContent?alt=sse"),
                body,
            )
        }
    }
}

fn parse_non_streaming_reply(protocol: AiWireProtocol, raw: &str) -> Result<String, AiClientError> {
    let val: Value = serde_json::from_str(raw).map_err(|e| AiClientError::Parse(e.to_string()))?;
    match protocol {
        AiWireProtocol::OpenAiCompatible => Ok(val
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()),
        AiWireProtocol::Anthropic => {
            let mut out = String::new();
            if let Some(arr) = val.get("content").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                        out.push_str(text);
                    }
                }
            }
            Ok(out)
        }
        AiWireProtocol::GoogleGemini => {
            let mut out = String::new();
            if let Some(arr) = val
                .pointer("/candidates/0/content/parts")
                .and_then(|v| v.as_array())
            {
                for item in arr {
                    if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                        out.push_str(text);
                    }
                }
            }
            Ok(out)
        }
    }
}

fn parse_sse_delta(protocol: AiWireProtocol, data: &str) -> Result<Option<String>, AiClientError> {
    let val: Value = serde_json::from_str(data).map_err(|e| AiClientError::Parse(e.to_string()))?;
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("stream error");
        return Err(AiClientError::Http {
            status: 500,
            body: msg.to_string(),
        });
    }
    let delta = match protocol {
        AiWireProtocol::OpenAiCompatible => val
            .pointer("/choices/0/delta/content")
            .or_else(|| val.pointer("/choices/0/message/content"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string),
        AiWireProtocol::Anthropic => {
            let event_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if event_type == "content_block_delta"
                && val.pointer("/delta/type").and_then(|v| v.as_str()) == Some("text_delta")
            {
                val.pointer("/delta/text")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
            } else {
                None
            }
        }
        AiWireProtocol::GoogleGemini => {
            let mut text = String::new();
            if let Some(parts) = val
                .pointer("/candidates/0/content/parts")
                .and_then(|v| v.as_array())
            {
                for part in parts {
                    if let Some(piece) = part.get("text").and_then(|v| v.as_str()) {
                        text.push_str(piece);
                    }
                }
            }
            (!text.is_empty()).then_some(text)
        }
    };
    Ok(delta)
}

#[derive(Default)]
struct SseLineParser {
    buf: Vec<u8>,
    data_lines: Vec<String>,
}

impl SseLineParser {
    fn push_bytes(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line = self.buf.drain(..=pos).collect::<Vec<u8>>();
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line);
            self.process_line(&text, &mut events);
        }
        events
    }

    fn finish(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        if !self.buf.is_empty() {
            let remaining = std::mem::take(&mut self.buf);
            let text = String::from_utf8_lossy(&remaining);
            self.process_line(&text, &mut events);
        }
        if !self.data_lines.is_empty() {
            events.push(std::mem::take(&mut self.data_lines).join("\n"));
        }
        events
    }

    fn process_line(&mut self, line: &str, events: &mut Vec<String>) {
        if line.is_empty() {
            if !self.data_lines.is_empty() {
                events.push(std::mem::take(&mut self.data_lines).join("\n"));
            }
            return;
        }
        if line.starts_with(':') {
            return;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            self.data_lines.push(rest.trim_start().to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    async fn spawn_mock_server(
        handler: impl Fn(String) -> Vec<Vec<u8>> + Send + Sync + 'static,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}/v1", addr.port());
        let handle = naviduck_db::runtime::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = vec![0u8; 16384];
                let n = stream.read(&mut req_buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]).to_string();
                let chunks = handler(req_str);
                for chunk in chunks {
                    if stream.write_all(&chunk).await.is_err() {
                        break;
                    }
                    let _ = stream.flush().await;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        });
        (base, handle)
    }

    #[test]
    fn host_normalization_applies_schemes_and_rejects_bad_urls() {
        assert_eq!(
            normalize_api_host(AiProviderKind::OpenAi, "").unwrap(),
            "https://api.openai.com/v1"
        );
        assert_eq!(
            normalize_api_host(AiProviderKind::Ollama, "localhost:11434/v1/").unwrap(),
            "http://localhost:11434/v1"
        );
        assert_eq!(
            normalize_api_host(AiProviderKind::CustomOpenAi, "proxy.internal/v1/").unwrap(),
            "https://proxy.internal/v1"
        );
        assert!(normalize_api_host(AiProviderKind::CustomOpenAi, "").is_err());
        assert!(normalize_api_host(AiProviderKind::OpenAi, "ftp://example.com").is_err());
    }

    #[test]
    fn sse_parser_reassembles_split_chunks_across_crlf() {
        let mut parser = SseLineParser::default();
        assert!(parser.push_bytes(b"data: {\"a\":").is_empty());
        assert!(parser.push_bytes(b"1}\r\n").is_empty());
        let ev = parser.push_bytes(b"\r\ndata: [DONE]\n\n");
        assert_eq!(ev, vec!["{\"a\":1}", "[DONE]"]);
    }

    #[test]
    fn openai_anthropic_and_gemini_mock_http_end_to_end() {
        naviduck_db::runtime::runtime().block_on(async {
            // 1. OpenAI-compatible models + split-chunk SSE + 401 handling
            let (base, h1) = spawn_mock_server(|req| {
                if req.starts_with("GET /v1/models") {
                    let body = r#"{"data":[{"id":"gpt-4o"},{"id":"gpt-4.1"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    vec![resp.into_bytes()]
                } else {
                    vec![
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"SELECT \"}}]}\n\n".to_vec(),
                        b"data: {\"choices\":[{\"delta\":{\"content\":\"1;\"}}]}\n\ndata: [DONE]\n\n".to_vec(),
                    ]
                }
            })
            .await;

            let models = fetch_models(AiProviderKind::OpenAi, &base, Some("sk-test"))
                .await
                .unwrap();
            assert_eq!(models, vec!["gpt-4.1", "gpt-4o"]);

            let outcome = test_connection(AiProviderKind::OpenAi, &base, Some("sk-test"), "gpt-4o")
                .await
                .unwrap();
            assert_eq!(outcome.models_count, Some(2));
            assert_eq!(outcome.model_listed, Some(true));

            let mut pieces = Vec::new();
            let (_tx, rx) = oneshot::channel();
            let full = stream_chat(
                AiProviderKind::OpenAi,
                &base,
                Some("sk-test"),
                AiChatRequest {
                    model: "gpt-4o".into(),
                    messages: vec![ChatMessagePayload {
                        role: ChatRole::User,
                        content: "select 1".into(),
                    }],
                    max_tokens: Some(64),
                    temperature: Some(0.2),
                },
                rx,
                |d| {
                    pieces.push(d.to_string());
                    true
                },
            )
            .await
            .unwrap();
            assert_eq!(full, "SELECT 1;");
            assert_eq!(pieces, vec!["SELECT ", "1;"]);
            h1.abort();

            // 2. Anthropic SSE + headers check
            let (anth_base, h2) = spawn_mock_server(|req| {
                assert!(req.contains("x-api-key: ant-key"));
                assert!(req.contains("anthropic-version: 2023-06-01"));
                vec![
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello Anthropic\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_vec(),
                ]
            })
            .await;
            let (_tx, rx) = oneshot::channel();
            let ant_full = stream_chat(
                AiProviderKind::Anthropic,
                &anth_base,
                Some("ant-key"),
                AiChatRequest {
                    model: "claude-sonnet-4-20250514".into(),
                    messages: vec![
                        ChatMessagePayload {
                            role: ChatRole::System,
                            content: "Be terse".into(),
                        },
                        ChatMessagePayload {
                            role: ChatRole::User,
                            content: "hi".into(),
                        },
                    ],
                    max_tokens: None,
                    temperature: None,
                },
                rx,
                |_| true,
            )
            .await
            .unwrap();
            assert_eq!(ant_full, "Hello Anthropic");
            h2.abort();

            // 3. Google Gemini SSE + HTTP 401
            let (gem_base, h3) = spawn_mock_server(|req| {
                if !req.contains("x-goog-api-key: gem-key") {
                    let body = r#"{"error":{"message":"Invalid API key"}}"#;
                    let resp = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    vec![resp.into_bytes()]
                } else {
                    vec![
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Gemini OK\"}]}}]}\n\n".to_vec(),
                    ]
                }
            })
            .await;

            let err = fetch_models(AiProviderKind::Gemini, &gem_base, Some("bad"))
                .await
                .unwrap_err();
            assert_eq!(
                err,
                AiClientError::Http {
                    status: 401,
                    body: "Invalid API key".into()
                }
            );

            let (_tx, rx) = oneshot::channel();
            let gem_full = stream_chat(
                AiProviderKind::Gemini,
                &gem_base,
                Some("gem-key"),
                AiChatRequest {
                    model: "gemini-2.5-flash".into(),
                    messages: vec![ChatMessagePayload {
                        role: ChatRole::User,
                        content: "hi".into(),
                    }],
                    max_tokens: Some(32),
                    temperature: Some(0.5),
                },
                rx,
                |_| true,
            )
            .await
            .unwrap();
            assert_eq!(gem_full, "Gemini OK");
            h3.abort();
        });
    }
}
