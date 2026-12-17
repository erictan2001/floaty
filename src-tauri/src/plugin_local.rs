//! Plugin local services: loopback-only (`127.0.0.1:<port>`) HTTP and SSE proxy for
//! services a plugin declares under `localServices` in `plugin.json` (Plugin API v5).
//!
//! This keeps Floaty's webview CSP completely closed (zero `http://127.0.0.1:*` in
//! `connect-src`) while letting approved plugins talk to local companion daemons.
//! The page names a declared service; Rust owns the loopback authority, enforces
//! strict path/header/body bounds, refuses redirects and system proxies, and streams
//! SSE frames over `"floaty-local-stream"` events.

use crate::*;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Total timeout for one loopback HTTP request/response round trip.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Connect timeout for loopback HTTP and SSE streams.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum request or response body size for `floaty_local_request` (2 MiB).
const MAX_BODY: usize = 2 * 1024 * 1024;

/// Maximum buffered bytes for a single in-progress SSE line or frame (4 MiB).
const MAX_SSE_BUFFER: usize = 4 * 1024 * 1024;

/// Maximum request path length.
const MAX_PATH_LEN: usize = 2048;

/// Maximum number of forwarded request headers.
const MAX_HEADERS: usize = 32;

/// Maximum length of a single forwarded request header value.
const MAX_HEADER_VALUE_LEN: usize = 8192;

/// Maximum concurrent active SSE streams per plugin.
const MAX_STREAMS_PER_PLUGIN: usize = 16;

/// Event emitted to windows for active local SSE streams.
pub(crate) const LOCAL_STREAM_EVENT: &str = "floaty-local-stream";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalHttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalStreamPayload {
    stream_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    closed: Option<bool>,
}

impl LocalStreamPayload {
    fn frame(stream_id: &str, frame: SseFrame) -> Self {
        Self {
            stream_id: stream_id.to_string(),
            event: Some(frame.event),
            data: Some(frame.data),
            id: frame.id,
            error: None,
            status: None,
            closed: None,
        }
    }

    fn error(stream_id: &str, message: String, status: Option<u16>) -> Self {
        Self {
            stream_id: stream_id.to_string(),
            event: None,
            data: None,
            id: None,
            error: Some(message),
            status,
            closed: None,
        }
    }

    fn closed(stream_id: &str) -> Self {
        Self {
            stream_id: stream_id.to_string(),
            event: None,
            data: None,
            id: None,
            error: None,
            status: None,
            closed: Some(true),
        }
    }
}

struct ActiveStream {
    kind: String,
    handle: tauri::async_runtime::JoinHandle<()>,
    app: AppHandle,
}

static STREAM_SEQ: AtomicU64 = AtomicU64::new(1);
static ACTIVE_STREAMS: LazyLock<Mutex<HashMap<String, ActiveStream>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cancel and remove every active local stream opened by one plugin.
pub(crate) fn close_for_plugin(kind: &str) {
    let removed: Vec<(String, ActiveStream)> = {
        let mut map = ACTIVE_STREAMS.lock().unwrap_or_else(|e| e.into_inner());
        let ids: Vec<String> = map
            .iter()
            .filter(|(_, s)| s.kind == kind)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| map.remove(&id).map(|entry| (id, entry)))
            .collect()
    };
    for (stream_id, entry) in removed {
        entry.handle.abort();
        let _ = entry
            .app
            .emit(LOCAL_STREAM_EVENT, LocalStreamPayload::closed(&stream_id));
    }
}

/// Cancel and remove every active local stream across all plugins.
pub(crate) fn close_all() {
    let removed: Vec<(String, ActiveStream)> = {
        let mut map = ACTIVE_STREAMS.lock().unwrap_or_else(|e| e.into_inner());
        map.drain().collect()
    };
    for (stream_id, entry) in removed {
        entry.handle.abort();
        let _ = entry
            .app
            .emit(LOCAL_STREAM_EVENT, LocalStreamPayload::closed(&stream_id));
    }
}

/// Verify plugin trust, enabled state, API v5 declaration, and resolve the declared service.
fn resolve_local_service(
    app: &AppHandle,
    kind: &str,
    service: &str,
) -> Result<plugins::PluginLocalService, String> {
    if !plugins::is_plugin_folder_name(kind) {
        return Err(format!("'{kind}' is not a plugin"));
    }
    let dir = plugins_dir(app).join(kind);
    let settings = load_settings(app);
    if settings.disabled.iter().any(|d| d == kind) {
        return Err(format!("{kind} is turned off"));
    }
    if !plugin_approved(&settings, &dir, kind) {
        return Err(format!("{kind} is not approved"));
    }
    let manifest = plugins::read_plugin(&dir)?;
    if manifest.id != kind {
        return Err(format!(
            "{kind}: folder name does not match manifest id {}",
            manifest.id
        ));
    }
    if manifest.api_version < 5 {
        return Err("api.localService needs \"apiVersion\": 5 in plugin.json".into());
    }
    manifest
        .local_services
        .into_iter()
        .find(|s| s.name == service)
        .ok_or_else(|| format!("{kind} declares no local service named {service}"))
}

fn parse_http_method(method: &str) -> Result<reqwest::Method, String> {
    match method.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(reqwest::Method::GET),
        "POST" => Ok(reqwest::Method::POST),
        "PUT" => Ok(reqwest::Method::PUT),
        "PATCH" => Ok(reqwest::Method::PATCH),
        "DELETE" => Ok(reqwest::Method::DELETE),
        _ => Err(format!(
            "method {method:?} is not allowed (use GET, POST, PUT, PATCH or DELETE)"
        )),
    }
}

fn parse_stream_method(method: Option<&str>) -> Result<reqwest::Method, String> {
    match method.unwrap_or("GET").trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(reqwest::Method::GET),
        "POST" => Ok(reqwest::Method::POST),
        other => Err(format!(
            "stream method {other:?} is not allowed (use GET or POST)"
        )),
    }
}

/// Build and strictly verify a loopback-only `http://127.0.0.1:<port><path>` URL.
pub(crate) fn build_loopback_url(port: u16, path: &str) -> Result<reqwest::Url, String> {
    if port < 1024 {
        return Err(format!("local service port {port} must be in 1024..=65535"));
    }
    if !path.starts_with('/') {
        return Err("local service path must start with '/'".into());
    }
    if path.len() > MAX_PATH_LEN {
        return Err(format!(
            "local service path exceeds {MAX_PATH_LEN} characters"
        ));
    }
    if path.chars().any(|c| c.is_control()) {
        return Err("local service path must not contain control characters".into());
    }
    let before_query = path.split('?').next().unwrap_or(path);
    if before_query.contains("//") || before_query.contains('\\') {
        return Err("local service path must not contain '//' or '\\'".into());
    }
    if before_query.contains('@') {
        return Err("local service path must not contain '@' before '?'".into());
    }
    let raw = format!("http://127.0.0.1:{port}{path}");
    let url = reqwest::Url::parse(&raw).map_err(|e| format!("invalid local service URL: {e}"))?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str() != Some("127.0.0.1")
        || url.port() != Some(port)
    {
        return Err("local service URL must remain on http://127.0.0.1:<port>".into());
    }
    Ok(url)
}

fn is_allowed_header_name(lower: &str) -> bool {
    if matches!(
        lower,
        "authorization" | "content-type" | "accept" | "last-event-id"
    ) {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("x-") {
        return !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    }
    false
}

/// Filter and construct safe request headers for a local service call.
fn build_safe_headers(raw: Option<&HashMap<String, String>>) -> Result<HeaderMap, String> {
    let mut out = HeaderMap::new();
    let Some(map) = raw else {
        return Ok(out);
    };
    if map.len() > MAX_HEADERS {
        return Err(format!("at most {MAX_HEADERS} request headers are allowed"));
    }
    for (key, value) in map {
        let lower = key.trim().to_ascii_lowercase();
        if !is_allowed_header_name(&lower) {
            return Err(format!(
                "header {key:?} is not allowed for local service requests"
            ));
        }
        if value.len() > MAX_HEADER_VALUE_LEN {
            return Err(format!(
                "header {lower:?} exceeds {MAX_HEADER_VALUE_LEN} bytes"
            ));
        }
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(format!("header {lower:?} contains control characters"));
        }
        let header_name = HeaderName::from_bytes(lower.as_bytes())
            .map_err(|e| format!("invalid header name {key:?}: {e}"))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|e| format!("invalid header value for {lower:?}: {e}"))?;
        out.insert(header_name, header_value);
    }
    Ok(out)
}

fn validate_body(body: Option<&str>) -> Result<(), String> {
    if let Some(text) = body {
        if text.len() > MAX_BODY {
            return Err(format!(
                "request body exceeds {} MiB limit",
                MAX_BODY / (1024 * 1024)
            ));
        }
    }
    Ok(())
}

fn push_capped(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), String> {
    if body.len() + chunk.len() > MAX_BODY {
        return Err(format!(
            "local service response exceeds {} MiB limit",
            MAX_BODY / (1024 * 1024)
        ));
    }
    body.extend_from_slice(chunk);
    Ok(())
}

static HTTP_CLIENT: LazyLock<Result<reqwest::Client, String>> =
    LazyLock::new(|| build_client(Some(REQUEST_TIMEOUT)));
static SSE_CLIENT: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| build_client(None));

fn shared_http_client() -> Result<reqwest::Client, String> {
    HTTP_CLIENT.as_ref().cloned().map_err(Clone::clone)
}

fn shared_sse_client() -> Result<reqwest::Client, String> {
    SSE_CLIENT.as_ref().cloned().map_err(Clone::clone)
}

fn build_client(total_timeout: Option<Duration>) -> Result<reqwest::Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(concat!("Floaty/", env!("CARGO_PKG_VERSION")));
    if let Some(timeout) = total_timeout {
        builder = builder.timeout(timeout);
    }
    builder.build().map_err(|e| e.to_string())
}

fn collect_response_headers(headers: &HeaderMap) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (name, value) in headers {
        let key = name.as_str().to_ascii_lowercase();
        let text = value.to_str().unwrap_or_default().to_string();
        out.entry(key)
            .and_modify(|existing: &mut String| {
                existing.push_str(", ");
                existing.push_str(&text);
            })
            .or_insert(text);
    }
    out
}

/// Make one loopback HTTP request to a plugin's declared local service.
#[tauri::command]
pub(crate) async fn floaty_local_request(
    kind: String,
    service: String,
    method: String,
    path: String,
    headers: Option<HashMap<String, String>>,
    body: Option<String>,
    app: AppHandle,
) -> Result<LocalHttpResponse, String> {
    let svc = resolve_local_service(&app, &kind, &service)?;
    let method = parse_http_method(&method)?;
    let url = build_loopback_url(svc.port, &path)?;
    let header_map = build_safe_headers(headers.as_ref())?;
    validate_body(body.as_deref())?;

    log_line(
        &app,
        &format!("[local] {kind} {service} {method} {}", url.path()),
    );

    let client = shared_http_client()?;
    let mut req = client.request(method, url).headers(header_map);
    if let Some(text) = body {
        req = req.body(text);
    }
    let mut resp = req
        .send()
        .await
        .map_err(|e| format!("local service request failed: {e}"))?;

    let status = resp.status().as_u16();
    let resp_headers = collect_response_headers(resp.headers());
    let mut resp_body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("reading local service response failed: {e}"))?
    {
        push_capped(&mut resp_body, &chunk)?;
    }

    Ok(LocalHttpResponse {
        status,
        headers: resp_headers,
        body: String::from_utf8_lossy(&resp_body).into_owned(),
    })
}

/// Open an SSE stream (GET or POST) against a plugin's declared local service.
/// Frames are emitted on `"floaty-local-stream"` tagged with the returned `stream_id`.
#[tauri::command]
pub(crate) async fn floaty_local_stream_open(
    kind: String,
    service: String,
    method: Option<String>,
    path: String,
    headers: Option<HashMap<String, String>>,
    body: Option<String>,
    app: AppHandle,
) -> Result<String, String> {
    let svc = resolve_local_service(&app, &kind, &service)?;
    let method = parse_stream_method(method.as_deref())?;
    let url = build_loopback_url(svc.port, &path)?;
    let mut header_map = build_safe_headers(headers.as_ref())?;
    if !header_map.contains_key(ACCEPT) {
        header_map.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    }
    validate_body(body.as_deref())?;

    let stream_id = format!(
        "local-stream-{}",
        STREAM_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let client = shared_sse_client()?;

    log_line(
        &app,
        &format!(
            "[local] {kind} {service} STREAM {method} {} ({stream_id})",
            url.path()
        ),
    );

    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
    let task_stream_id = stream_id.clone();
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        if ready_rx.await.is_err() {
            return;
        }
        run_sse_stream(
            task_app,
            task_stream_id,
            client,
            method,
            url,
            header_map,
            body,
        )
        .await;
    });

    {
        let mut map = ACTIVE_STREAMS.lock().unwrap_or_else(|e| e.into_inner());
        let plugin_count = map.values().filter(|s| s.kind == kind).count();
        if plugin_count >= MAX_STREAMS_PER_PLUGIN {
            handle.abort();
            return Err(format!(
                "{kind} already has {MAX_STREAMS_PER_PLUGIN} active local streams"
            ));
        }
        map.insert(stream_id.clone(), ActiveStream { kind, handle, app });
    }
    let _ = ready_tx.send(());
    Ok(stream_id)
}

async fn run_sse_stream(
    app: AppHandle,
    stream_id: String,
    client: reqwest::Client,
    method: reqwest::Method,
    url: reqwest::Url,
    header_map: HeaderMap,
    body: Option<String>,
) {
    let mut req = client.request(method, url).headers(header_map);
    if let Some(text) = body {
        req = req.body(text);
    }
    let mut resp = match req.send().await {
        Ok(resp) => resp,
        Err(err) => {
            finish_stream_with_error(
                &app,
                &stream_id,
                format!("local stream failed: {err}"),
                None,
            );
            return;
        }
    };
    let status = resp.status();
    if !status.is_success() {
        let code = status.as_u16();
        finish_stream_with_error(
            &app,
            &stream_id,
            format!("local stream answered HTTP {code}"),
            Some(code),
        );
        return;
    }

    let mut parser = SseParser::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => match parser.push(&chunk) {
                Ok(frames) => {
                    for frame in frames {
                        let _ = app.emit(
                            LOCAL_STREAM_EVENT,
                            LocalStreamPayload::frame(&stream_id, frame),
                        );
                    }
                }
                Err(err) => {
                    finish_stream_with_error(&app, &stream_id, err, None);
                    return;
                }
            },
            Ok(None) => {
                for frame in parser.finish() {
                    let _ = app.emit(
                        LOCAL_STREAM_EVENT,
                        LocalStreamPayload::frame(&stream_id, frame),
                    );
                }
                finish_stream_closed(&app, &stream_id);
                return;
            }
            Err(err) => {
                finish_stream_with_error(
                    &app,
                    &stream_id,
                    format!("local stream read failed: {err}"),
                    None,
                );
                return;
            }
        }
    }
}

fn take_active_stream(stream_id: &str) -> Option<ActiveStream> {
    ACTIVE_STREAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(stream_id)
}

fn finish_stream_with_error(
    app: &AppHandle,
    stream_id: &str,
    message: String,
    status: Option<u16>,
) {
    if take_active_stream(stream_id).is_some() {
        let _ = app.emit(
            LOCAL_STREAM_EVENT,
            LocalStreamPayload::error(stream_id, message, status),
        );
    }
}

fn finish_stream_closed(app: &AppHandle, stream_id: &str) {
    if take_active_stream(stream_id).is_some() {
        let _ = app.emit(LOCAL_STREAM_EVENT, LocalStreamPayload::closed(stream_id));
    }
}

/// Cancel an active local SSE stream by id. Idempotent if already closed.
#[tauri::command]
pub(crate) fn floaty_local_stream_close(stream_id: String) -> Result<(), String> {
    if let Some(entry) = take_active_stream(&stream_id) {
        entry.handle.abort();
        let _ = entry
            .app
            .emit(LOCAL_STREAM_EVENT, LocalStreamPayload::closed(&stream_id));
    }
    Ok(())
}

/// Open a plugin's declared local service in the user's default browser.
#[tauri::command]
pub(crate) async fn floaty_open_local_service(
    kind: String,
    service: String,
    path: Option<String>,
    app: AppHandle,
) -> Result<(), String> {
    let svc = resolve_local_service(&app, &kind, &service)?;
    let raw_path = match path.as_deref() {
        Some("") | None => "/",
        Some(p) => p,
    };
    let url = build_loopback_url(svc.port, raw_path)?;
    log_line(
        &app,
        &format!("[local] {kind} {service} OPEN {}", url.path()),
    );
    let target = url.as_str().to_string();
    tauri::async_runtime::spawn_blocking(move || shell_ops::open_default(&target))
        .await
        .map_err(|e| e.to_string())?
}

// ---------- incremental SSE parser ----------

#[derive(Debug, Clone, PartialEq, Eq)]
struct SseFrame {
    event: String,
    data: String,
    id: Option<String>,
}

struct SseParser {
    pending: Vec<u8>,
    bom_checked: bool,
    event_name: Option<String>,
    data_lines: Vec<String>,
    frame_id: Option<String>,
    frame_bytes: usize,
}

impl SseParser {
    fn new() -> Self {
        Self {
            pending: Vec::new(),
            bom_checked: false,
            event_name: None,
            data_lines: Vec::new(),
            frame_id: None,
            frame_bytes: 0,
        }
    }

    fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseFrame>, String> {
        if self.pending.len().saturating_add(chunk.len()) > MAX_SSE_BUFFER {
            return Err(format!(
                "local stream buffer exceeded {} MiB",
                MAX_SSE_BUFFER / (1024 * 1024)
            ));
        }
        self.pending.extend_from_slice(chunk);

        let mut frames = Vec::new();
        let mut cursor = 0usize;
        while cursor < self.pending.len() {
            let slice = &self.pending[cursor..];
            let Some(rel) = slice.iter().position(|&b| b == b'\n' || b == b'\r') else {
                break;
            };
            let line_end = cursor + rel;
            let delim = self.pending[line_end];
            let next_cursor = if delim == b'\n' {
                line_end + 1
            } else if line_end + 1 < self.pending.len() {
                if self.pending[line_end + 1] == b'\n' {
                    line_end + 2
                } else {
                    line_end + 1
                }
            } else {
                // Trailing '\r' at chunk end: wait to see if the next chunk starts with '\n'.
                break;
            };
            let line = String::from_utf8_lossy(&self.pending[cursor..line_end]).into_owned();
            cursor = next_cursor;
            if let Some(frame) = self.feed_line(&line)? {
                frames.push(frame);
            }
        }
        if cursor > 0 {
            self.pending.drain(..cursor);
        }
        Ok(frames)
    }

    fn finish(&mut self) -> Vec<SseFrame> {
        let mut frames = Vec::new();
        if self.pending.last() == Some(&b'\r') {
            let line_end = self.pending.len() - 1;
            let line = String::from_utf8_lossy(&self.pending[..line_end]).into_owned();
            self.pending.clear();
            if let Ok(Some(frame)) = self.feed_line(&line) {
                frames.push(frame);
            }
        }
        frames
    }

    fn feed_line(&mut self, raw_line: &str) -> Result<Option<SseFrame>, String> {
        let line = if !self.bom_checked {
            self.bom_checked = true;
            raw_line.strip_prefix('\u{FEFF}').unwrap_or(raw_line)
        } else {
            raw_line
        };
        if line.is_empty() {
            return Ok(self.dispatch());
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = match line.split_once(':') {
            Some((f, rest)) => (f, rest.strip_prefix(' ').unwrap_or(rest)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.frame_bytes = self.frame_bytes.saturating_add(value.len());
                if self.frame_bytes > MAX_SSE_BUFFER {
                    return Err(format!(
                        "local stream frame exceeded {} MiB",
                        MAX_SSE_BUFFER / (1024 * 1024)
                    ));
                }
                self.event_name = Some(value.to_string());
            }
            "data" => {
                self.frame_bytes = self.frame_bytes.saturating_add(value.len() + 1);
                if self.frame_bytes > MAX_SSE_BUFFER {
                    return Err(format!(
                        "local stream frame exceeded {} MiB",
                        MAX_SSE_BUFFER / (1024 * 1024)
                    ));
                }
                self.data_lines.push(value.to_string());
            }
            "id" if !value.contains('\0') => {
                self.frame_id = Some(value.to_string());
            }
            _ => {}
        }
        Ok(None)
    }

    fn dispatch(&mut self) -> Option<SseFrame> {
        let event = self
            .event_name
            .take()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "message".to_string());
        let id = self.frame_id.take();
        self.frame_bytes = 0;
        if self.data_lines.is_empty() {
            return None;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        Some(SseFrame { event, data, id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_url_accepts_clean_paths_and_pins_authority() {
        let url = build_loopback_url(7432, "/api/threads?limit=20&q=a@b.com").unwrap();
        assert_eq!(url.scheme(), "http");
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        assert_eq!(url.port(), Some(7432));
        assert_eq!(url.path(), "/api/threads");
        assert_eq!(url.query(), Some("limit=20&q=a@b.com"));

        let root = build_loopback_url(1024, "/").unwrap();
        assert_eq!(root.as_str(), "http://127.0.0.1:1024/");

        let query_with_url = build_loopback_url(65535, "/open?next=http://example.com").unwrap();
        assert_eq!(query_with_url.host_str(), Some("127.0.0.1"));
        assert_eq!(query_with_url.port(), Some(65535));
    }

    #[test]
    fn loopback_url_rejects_host_overrides_control_chars_and_bad_ports() {
        assert!(build_loopback_url(0, "/").is_err());
        assert!(build_loopback_url(80, "/").is_err());
        assert!(build_loopback_url(1023, "/").is_err());

        for bad in [
            "",
            "api/threads",
            "http://evil.com/x",
            "//evil.com/x",
            "/\\evil.com/x",
            "/foo//bar",
            "/@evil.com/x",
            "/user@evil.com?x=1",
            "/api\r\nHost: evil.com",
            "/api\nX-Injected: 1",
            "/api\0null",
        ] {
            assert!(
                build_loopback_url(7432, bad).is_err(),
                "{bad:?} should be rejected"
            );
        }

        let too_long = format!("/{}", "a".repeat(MAX_PATH_LEN));
        assert!(build_loopback_url(7432, &too_long).is_err());
    }

    #[test]
    fn methods_are_allowlisted() {
        for m in ["GET", "POST", "PUT", "PATCH", "DELETE", "get", " post "] {
            assert!(parse_http_method(m).is_ok(), "{m:?} should be allowed");
        }
        for bad in ["", "HEAD", "OPTIONS", "CONNECT", "TRACE", "BREW"] {
            assert!(parse_http_method(bad).is_err(), "{bad:?} should be refused");
        }
        assert_eq!(parse_stream_method(None).unwrap(), reqwest::Method::GET);
        assert_eq!(
            parse_stream_method(Some("post")).unwrap(),
            reqwest::Method::POST
        );
        assert!(parse_stream_method(Some("DELETE")).is_err());
    }

    #[test]
    fn safe_headers_allow_safe_names_and_reject_host_overrides() {
        let mut ok = HashMap::new();
        ok.insert("Authorization".into(), "Bearer secret".into());
        ok.insert("Content-Type".into(), "application/json".into());
        ok.insert("Accept".into(), "text/event-stream".into());
        ok.insert("Last-Event-ID".into(), "42".into());
        ok.insert("X-Client-Id".into(), "floaty".into());
        let built = build_safe_headers(Some(&ok)).unwrap();
        assert_eq!(built.len(), 5);
        assert_eq!(built.get("authorization").unwrap(), "Bearer secret");
        assert_eq!(built.get("x-client-id").unwrap(), "floaty");

        for forbidden in [
            "Host",
            "host",
            "Cookie",
            "Origin",
            "Referer",
            "Content-Length",
            "Proxy-Authorization",
            "X-",
            "X-Bad Space",
        ] {
            let mut bad = HashMap::new();
            bad.insert(forbidden.into(), "val".into());
            assert!(
                build_safe_headers(Some(&bad)).is_err(),
                "header {forbidden:?} should be refused"
            );
        }

        let mut crlf = HashMap::new();
        crlf.insert("X-Test".into(), "ok\r\nHost: evil.com".into());
        assert!(build_safe_headers(Some(&crlf)).is_err());
    }

    #[test]
    fn client_builds_with_no_proxy_and_no_redirects() {
        assert!(build_client(Some(REQUEST_TIMEOUT)).is_ok());
        assert!(build_client(None).is_ok());
    }

    #[test]
    fn body_cap_stops_at_two_mib() {
        let mut body = Vec::new();
        push_capped(&mut body, &vec![0u8; MAX_BODY]).unwrap();
        assert!(push_capped(&mut body, &[1u8]).is_err());
        assert!(validate_body(Some(&"a".repeat(MAX_BODY))).is_ok());
        assert!(validate_body(Some(&"a".repeat(MAX_BODY + 1))).is_err());
    }

    #[test]
    fn sse_parser_handles_lf_crlf_multiline_comments_and_split_utf8() {
        let mut parser = SseParser::new();

        // BOM + comment heartbeat + default message event + custom event with id and multiline data.
        let stream = concat!(
            "\u{FEFF}: heartbeat\n",
            "data: hello\n\n",
            "id: 7\r\n",
            "event: token\r\n",
            "data: line 1\r\n",
            "data: line 2\r\n\r\n",
        );
        let frames = parser.push(stream.as_bytes()).unwrap();
        assert_eq!(
            frames,
            vec![
                SseFrame {
                    event: "message".into(),
                    data: "hello".into(),
                    id: None,
                },
                SseFrame {
                    event: "token".into(),
                    data: "line 1\nline 2".into(),
                    id: Some("7".into()),
                },
            ]
        );

        // Split multi-byte UTF-8 ("你好🚀") and split \r\n\r\n across tiny byte chunks.
        let utf8_frame = "event: delta\r\nid: 8\r\ndata: 你好🚀\r\n\r\n".as_bytes();
        let mut collected = Vec::new();
        for piece in utf8_frame.chunks(2) {
            collected.extend(parser.push(piece).unwrap());
        }
        collected.extend(parser.finish());
        assert_eq!(
            collected,
            vec![SseFrame {
                event: "delta".into(),
                data: "你好🚀".into(),
                id: Some("8".into()),
            }]
        );
    }

    #[test]
    fn sse_parser_ignores_empty_frames_and_flushes_trailing_cr_on_eof() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"\n\n: keepalive\n\n").unwrap().is_empty());

        // Frame ending with \r\n\r right at EOF.
        assert!(parser.push(b"data: final\r\n\r").unwrap().is_empty());
        assert_eq!(
            parser.finish(),
            vec![SseFrame {
                event: "message".into(),
                data: "final".into(),
                id: None,
            }]
        );
    }
}
