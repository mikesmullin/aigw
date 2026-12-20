//! Forwarding a granted request to a local preset or an upstream provider.
//!
//! PLAN Phase 1: routing by explicit reference, central key injection,
//! compat merge (provider + model, model wins), SSE `model`-field rewrite
//! parity with the bun gateway, and finish_reason capture for the Hub's
//! retention tracking (Phase 3.14).
//!
//! URL convention matches agl-rs: trailing `/v1` is stripped from the base,
//! then `/v1/chat/completions`, `/v1/embeddings`, `/v1/systemone` are
//! appended.

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::config::ResolvedRef;
use crate::err::ApiError;
use crate::hub::{Granted, Hub};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireKind {
    Local,
    Remote,
}

#[derive(Debug, Clone)]
pub struct Wire {
    pub kind: WireKind,
    /// Normalized base URL (no trailing `/v1`, no trailing slash).
    pub base: String,
    /// Verbatim wire model string for the request body.
    pub wire_id: String,
    pub api_key: Option<String>,
    pub compat: Option<Value>,
    pub strip_images: bool,
}

impl Wire {
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }
}

/// agl-rs parity: strip trailing slashes and a trailing `/v1`.
pub fn normalize_base(url: &str) -> String {
    let mut u = url.trim().trim_end_matches('/').to_string();
    if u.ends_with("/v1") {
        u.truncate(u.len() - 3);
    }
    u
}

pub fn wire_for(hub: &Hub, reference: &str) -> Result<Wire, ApiError> {
    let cfg = hub.cfg.load_full();
    match cfg.resolve_ref(reference) {
        Err(e) => Err(ApiError::new(400, "unknown_model", e.to_string())),
        Ok(ResolvedRef::Local(p)) => Ok(Wire {
            kind: WireKind::Local,
            base: format!(
                "http://{}:{}",
                if p.host == "0.0.0.0" {
                    "127.0.0.1"
                } else {
                    p.host.as_str()
                },
                p.port
            ),
            wire_id: p.id.clone(),
            api_key: None,
            compat: None,
            strip_images: p.image == Some(false),
        }),
        Ok(ResolvedRef::Remote(m)) => {
            let compat = cfg
                .remote
                .get(&m.provider)
                .and_then(|pv| merge_json(pv.compat.as_ref(), m.compat.as_ref()));
            Ok(Wire {
                kind: WireKind::Remote,
                base: normalize_base(&m.base_url),
                wire_id: m.id.clone(),
                api_key: m.api_key.clone(),
                compat,
                strip_images: false,
            })
        }
    }
}

/// Deep-merge two JSON objects; `over` wins per key (agl-rs merge_compat
/// semantics).
pub fn merge_json(base: Option<&Value>, over: Option<&Value>) -> Option<Value> {
    match (base, over) {
        (None, None) => None,
        (Some(b), None) => Some(b.clone()),
        (None, Some(o)) => Some(o.clone()),
        (Some(Value::Object(b)), Some(Value::Object(o))) => {
            let mut out = b.clone();
            for (k, v) in o {
                let merged = merge_json(out.get(k), Some(v));
                out.insert(k.clone(), merged.unwrap_or_else(|| v.clone()));
            }
            Some(Value::Object(out))
        }
        (_, Some(o)) => Some(o.clone()),
    }
}

fn apply_wire(body: &mut Value, wire: &Wire) -> bool {
    let Some(obj) = body.as_object_mut() else {
        return false;
    };
    obj.insert("model".into(), json!(wire.wire_id));
    if let Some(compat) = wire.compat.as_ref() {
        for (k, v) in compat.as_object().into_iter().flatten() {
            obj.insert(k.clone(), v.clone());
        }
    }
    if wire.strip_images {
        strip_image_parts(body);
    }
    true
}

fn strip_image_parts(body: &mut Value) {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    for msg in messages.iter_mut() {
        let Some(content) = msg.get_mut("content") else {
            continue;
        };
        let Value::Array(parts) = content else {
            continue;
        };
        parts.retain(|part| !is_image_part(part));
        if parts.is_empty() {
            *content = Value::String(String::new());
        }
    }
}

fn is_image_part(part: &Value) -> bool {
    let Some(obj) = part.as_object() else {
        return false;
    };
    if obj.contains_key("image_url") || obj.contains_key("input_image") {
        return true;
    }
    matches!(
        obj.get("type").and_then(Value::as_str),
        Some("image_url" | "input_image" | "image")
    )
}

fn send_request(
    client: &reqwest::Client,
    wire: &Wire,
    url: &str,
    body: &Value,
) -> reqwest::RequestBuilder {
    let mut req = client.post(url).json(body);
    if let Some(k) = wire.api_key.as_deref().filter(|k| !k.is_empty()) {
        req = req.bearer_auth(k);
    }
    req
}

// ---------------------------------------------------------------------------
// chat completions
// ---------------------------------------------------------------------------

pub async fn forward_chat(
    hub: Arc<Hub>,
    slot: Granted,
    mut body: Value,
    display: &str,
    session: Option<String>,
    turn: Option<String>,
) -> Response {
    let reference = slot.reference.as_str();
    let wire = match wire_for(&hub, reference) {
        Ok(w) => w,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return e.into_response();
        }
    };
    if !apply_wire(&mut body, &wire) {
        hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
            .await;
        return ApiError::new(
            400,
            "invalid_json",
            "request body must be a JSON object",
        )
        .into_response();
    }
    let stream_wanted = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let url = wire.url("/v1/chat/completions");
    let client = hub.http();
    let resp = match send_request(&client, &wire, &url, &body).send().await {
        Ok(r) => r,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return ApiError::new(
                502,
                "upstream_connect",
                format!("cannot reach {url}: {e}"),
            )
            .into_response();
        }
    };
    let status = resp.status();
    if !status.is_success() {
        let ct = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .cloned()
            .unwrap_or_else(|| HeaderValue::from_static("application/json"));
        let bytes = resp.bytes().await.unwrap_or_else(|_| Bytes::new());
        hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
            .await;
        return (
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            [(header::CONTENT_TYPE, ct)],
            Body::from(bytes),
        )
            .into_response();
    }
    if stream_wanted {
        forward_sse(hub, resp, slot, display.to_string(), session, turn).await
    } else {
        forward_json(hub, resp, slot, display.to_string(), session, turn).await
    }
}

async fn forward_json(
    hub: Arc<Hub>,
    resp: reqwest::Response,
    slot: Granted,
    display: String,
    session: Option<String>,
    turn: Option<String>,
) -> Response {
    let reference = slot.reference.as_str();
    let status = resp.status();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| HeaderValue::from_static("application/json"));
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return ApiError::new(502, "upstream_read", format!("reading upstream: {e}"))
                .into_response();
        }
    };
    // parity with the bun gateway's rewriteModel: show the requested alias
    let out = match serde_json::from_slice::<Value>(&bytes) {
        Ok(mut v) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("model".into(), json!(display));
            }
            serde_json::to_vec(&v).unwrap_or_else(|_| bytes.to_vec())
        }
        Err(_) => bytes.to_vec(),
    };
    let finish = capture_finish_json(&bytes);
    hub.record_finish(session.as_deref(), turn.as_deref(), reference, finish.as_deref())
        .await;
    // Tell the client which concrete ref served the request, so a caller
    // that sent the literal `default` can record the routed model.
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, ct);
    headers.insert(
        header::HeaderName::from_static("x-aigw-route"),
        HeaderValue::from_str(reference).unwrap_or_else(|_| HeaderValue::from_static("unknown")),
    );
    (
        StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK),
        headers,
        Body::from(out),
    )
        .into_response()
}

async fn forward_sse(
    hub: Arc<Hub>,
    resp: reqwest::Response,
    slot: Granted,
    display: String,
    session: Option<String>,
    turn: Option<String>,
) -> Response {
    let reference = slot.reference.clone();
    let route = HeaderValue::from_str(&reference)
        .unwrap_or_else(|_| HeaderValue::from_static("unknown"));
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(32);
    let hub2 = hub.clone();
    tokio::spawn(async move {
        let _slot = slot;
        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut finish: Option<String> = None;
        let mut client_gone = false;
        let mut transport_err = false;
        'outer: while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(c) => {
                    buf.extend_from_slice(&c);
                    while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = buf.drain(..=pos).collect();
                        let out = transform_sse_line(&line, &display, &mut finish);
                        if tx.send(out).await.is_err() {
                            client_gone = true;
                            break 'outer;
                        }
                    }
                }
                Err(_) => {
                    transport_err = true;
                    break;
                }
            }
        }
        if !client_gone && !buf.is_empty() {
            let out = transform_sse_line(&buf, &display, &mut finish);
            let _ = tx.send(out).await;
        }
        drop(tx);
        // PLAN Phase 3.14: disconnect or transport error = finish "error";
        // otherwise the captured finish_reason (or None for a clean stream
        // that never carried one — activity was still touched).
        let fin = finish.or_else(|| {
            if client_gone || transport_err {
                Some("error".to_string())
            } else {
                None
            }
        });
        hub2.record_finish(session.as_deref(), turn.as_deref(), &reference, fin.as_deref())
            .await;
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        match rx.recv().await {
            Some(b) => Some((Ok::<Bytes, Infallible>(b), rx)),
            None => None,
        }
    });
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    headers.insert(header::HeaderName::from_static("x-aigw-route"), route);
    (StatusCode::OK, headers, Body::from_stream(stream)).into_response()
}

/// Rewrite `data:` lines' `model` field to the requested alias and capture
/// non-null `finish_reason`s (bun-gateway parity). All other lines pass
/// through untouched.
fn transform_sse_line(line: &[u8], display: &str, finish: &mut Option<String>) -> Bytes {
    let mut t = line;
    if let Some(s) = t.strip_suffix(b"\n") {
        t = s;
    }
    if let Some(s) = t.strip_suffix(b"\r") {
        t = s;
    }
    if let Some(payload) = t.strip_prefix(b"data: ") {
        if payload == b"[DONE]" {
            return Bytes::from(line.to_vec());
        }
        if let Ok(mut v) = serde_json::from_slice::<Value>(payload) {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("model".into(), json!(display));
                if let Some(choices) = obj.get("choices").and_then(Value::as_array) {
                    for ch in choices {
                        if let Some(fr) = ch.get("finish_reason").and_then(Value::as_str) {
                            if !fr.is_empty() {
                                *finish = Some(fr.to_string());
                            }
                        }
                    }
                }
            }
            let mut out = Vec::with_capacity(payload.len() + 16);
            out.extend_from_slice(b"data: ");
            match serde_json::to_vec(&v) {
                Ok(j) => out.extend_from_slice(&j),
                Err(_) => out.extend_from_slice(payload),
            }
            out.push(b'\n');
            return Bytes::from(out);
        }
    }
    Bytes::from(line.to_vec())
}

fn capture_finish_json(bytes: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let choices = v.get("choices")?.as_array()?;
    let mut found = None;
    for ch in choices {
        if let Some(fr) = ch.get("finish_reason").and_then(Value::as_str) {
            if !fr.is_empty() {
                found = Some(fr.to_string());
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------
// embeddings
// ---------------------------------------------------------------------------

pub async fn forward_embeddings(
    hub: Arc<Hub>,
    slot: Granted,
    mut body: Value,
    session: Option<String>,
    turn: Option<String>,
) -> Response {
    let reference = slot.reference.as_str();
    let wire = match wire_for(&hub, reference) {
        Ok(w) => w,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return e.into_response();
        }
    };
    if !apply_wire(&mut body, &wire) {
        hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
            .await;
        return ApiError::new(
            400,
            "invalid_json",
            "request body must be a JSON object",
        )
        .into_response();
    }
    let url = wire.url("/v1/embeddings");
    let client = hub.http();
    let resp = match send_request(&client, &wire, &url, &body).send().await {
        Ok(r) => r,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return ApiError::new(
                502,
                "upstream_connect",
                format!("cannot reach {url}: {e}"),
            )
            .into_response();
        }
    };
    let status = resp.status();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| HeaderValue::from_static("application/json"));
    let bytes = resp.bytes().await.unwrap_or_else(|_| Bytes::new());
    hub.record_finish(session.as_deref(), turn.as_deref(), reference, None)
        .await;
    (
        StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK),
        [(header::CONTENT_TYPE, ct)],
        Body::from(bytes),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// passthrough (systemone wire contract, ocr/vision APIs, generic local paths)
// ---------------------------------------------------------------------------

pub async fn forward_passthrough(
    hub: Arc<Hub>,
    slot: Granted,
    method: Method,
    path: &str,
    body: Bytes,
    content_type: Option<HeaderValue>,
    session: Option<String>,
    turn: Option<String>,
) -> Response {
    let reference = slot.reference.as_str();
    let wire = match wire_for(&hub, reference) {
        Ok(w) => w,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return e.into_response();
        }
    };
    if wire.kind != WireKind::Local {
        hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
            .await;
        return ApiError::new(
            400,
            "local_only",
            format!(
                "`{reference}` is not a local preset — passthrough endpoints require local:<alias>"
            ),
        )
        .into_response();
    }
    let body = if wire.strip_images {
        match serde_json::from_slice::<Value>(&body) {
            Ok(mut v) => {
                strip_image_parts(&mut v);
                Bytes::from(serde_json::to_vec(&v).unwrap_or_else(|_| body.to_vec()))
            }
            Err(_) => body,
        }
    } else {
        body
    };
    let url = wire.url(path);
    let client = hub.http();
    let mut req = client.request(method, &url).body(body.to_vec());
    if let Some(ct) = content_type {
        req = req.header(header::CONTENT_TYPE, ct);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            hub.record_finish(session.as_deref(), turn.as_deref(), reference, Some("error"))
                .await;
            return ApiError::new(
                502,
                "preset_connect",
                format!("cannot reach {url}: {e}"),
            )
            .into_response();
        }
    };
    let status = resp.status();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| HeaderValue::from_static("application/json"));
    let bytes = resp.bytes().await.unwrap_or_else(|_| Bytes::new());
    // No finish_reason concept on these contracts — touching activity is what
    // matters for gating.
    hub.record_finish(session.as_deref(), turn.as_deref(), reference, None)
        .await;
    (
        StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
        [(header::CONTENT_TYPE, ct)],
        Body::from(bytes),
    )
        .into_response()
}