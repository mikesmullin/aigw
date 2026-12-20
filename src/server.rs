//! HTTP surface: routes, auth (parity with the bun gateway), catalog, admin,
//! error shapes, and the serve loop (plain HTTP or TLS via tokio-rustls).
//!
//! axum 0.8 notes: path params use `{name}` / `{*rest}` (matchit 0.8);
//! `Router<S>` is the *needed* state and `with_state` finalizes it;
//! `Router<()>` implements `Service<Request<B>>` directly.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use bytes::Bytes;
use serde_json::{json, Value};
use tower::Service as _;
use tower_http::cors::CorsLayer;

use crate::config::{AuthConfig, Config};
use crate::err::ApiError;
use crate::hub::{Grant, Hub, HubStart, NewWaiter};
use crate::upstream;

/// Request-body ceiling (chat bodies carry large contexts).
pub const BODY_LIMIT: usize = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// PeerAddr — real socket peer, injected per connection by `serve_conn`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct PeerAddr(pub SocketAddr);

impl<S> FromRequestParts<S> for PeerAddr
where
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<PeerAddr>()
            .copied()
            .ok_or_else(|| ApiError::new(500, "gateway", "peer address unavailable"))
    }
}

// ---------------------------------------------------------------------------
// auth (bun-gateway parity, but gated on the REAL peer address per plan)
// ---------------------------------------------------------------------------

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

fn cidr_contains(spec: &str, ip: IpAddr) -> bool {
    let s = spec.trim();
    if let Ok(net) = s.parse::<ipnet::IpNet>() {
        // ipnet implements `Contains<&IpAddr> for IpNet`
        return net.contains(&ip);
    }
    if let Ok(addr) = s.parse::<IpAddr>() {
        return normalize_ip(addr) == ip;
    }
    false
}

fn extract_api_keys(headers: &HeaderMap) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let a = auth.trim();
        let lower = a.to_ascii_lowercase();
        if let Some(b) = a
            .strip_prefix("Bearer ")
            .or_else(|| a.strip_prefix("bearer "))
        {
            keys.push(b.trim().to_string());
        } else if !lower.starts_with("basic") && !lower.starts_with("digest") {
            keys.push(a.to_string());
        }
    }
    for name in ["x-api-key", "api-key", "openai-api-key"] {
        if let Some(v) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let t = v.trim();
            if !t.is_empty() {
                keys.push(t.to_string());
            }
        }
    }
    keys.retain(|k| !k.is_empty());
    keys
}

/// Reachability gate (allowed_cidrs, real peer). Loopback always passes.
pub fn reachable(cfg: &Config, peer: SocketAddr) -> Result<(), ApiError> {
    let ip = normalize_ip(peer.ip());
    let auth: &AuthConfig = &cfg.auth;
    if !auth.allowed_cidrs.is_empty() && !ip.is_loopback() {
        let ok = auth.allowed_cidrs.iter().any(|c| cidr_contains(c, ip));
        if !ok {
            return Err(ApiError::new(
                403,
                "ip_not_allowed",
                format!("Client IP {ip} is not in allowed_cidrs."),
            ));
        }
    }
    Ok(())
}

/// Reachability (allowed_cidrs, real peer) then key gate (no_key_peers
/// exempt). Loopback always passes the CIDR gate; key exemption follows
/// `no_key_peers` (which includes loopback by default).
pub fn authorize(cfg: &Config, peer: SocketAddr, headers: &HeaderMap) -> Result<(), ApiError> {
    reachable(cfg, peer)?;
    let ip = normalize_ip(peer.ip());
    let auth: &AuthConfig = &cfg.auth;
    // Key waiver is strict: only peers listed in `no_key_peers` skip the Bearer
    // key (plan: "Bearer key waived only for no_key_peers"; defaults list
    // loopback). Entries must be IP literals.
    let no_key = auth.no_key_peers.iter().any(|p| {
        let p = p.trim();
        p == ip.to_string()
            || p
                .parse::<IpAddr>()
                .map(|x| normalize_ip(x) == ip)
                .unwrap_or(false)
    });
    if no_key {
        return Ok(());
    }
    let Some(expected) = cfg.lan_key() else {
        return Err(ApiError::new(
            500,
            "missing_proxy_api_key",
            "Server misconfigured: set the LAN key (auth.lan_key_env, fallback LLM_PROXY_API_KEY) before exposing this proxy.",
        ));
    };
    if extract_api_keys(headers).iter().any(|k| k == &expected) {
        Ok(())
    } else {
        Err(ApiError::new(
            401,
            "invalid_api_key",
            "Invalid or missing API key. Use Authorization: Bearer <key>.",
        ))
    }
}

fn require_loopback(peer: SocketAddr) -> Result<(), ApiError> {
    if peer.ip().is_loopback() {
        Ok(())
    } else {
        Err(ApiError::new(
            403,
            "loopback_only",
            format!("admin endpoints are loopback-only (peer {})", peer.ip()),
        ))
    }
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn read_body(body: axum::body::Body) -> Result<Bytes, ApiError> {
    axum::body::to_bytes(body, BODY_LIMIT)
        .await
        .map_err(|e| ApiError::new(400, "body_error", e.to_string()))
}

// ---------------------------------------------------------------------------
// router
// ---------------------------------------------------------------------------

pub fn router(hub: Arc<Hub>) -> Router {
    Router::<Arc<Hub>>::new()
        .route("/", get(root))
        .route("/health", get(root))
        .route("/v1/models", get(models))
        .route("/v1/prices", get(prices))
        .route("/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/chat/completions", post(chat))
        .route("/v1/embeddings", post(embeddings))
        .route("/embeddings", post(embeddings))
        .route("/v1/systemone", post(systemone))
        .route("/v1/decisions", post(systemone))
        .route("/local/{*rest}", any(local_proxy))
        .route("/admin/presets/{name}/start", post(admin_start))
        .route("/admin/presets/{name}/stop", post(admin_stop))
        .route("/admin/turns", post(admin_turns))
        .route("/admin/abort", post(admin_abort))
        .route("/state", get(state))
        .route("/metrics", get(metrics))
        .route("/logs", get(logs_index))
        .route("/logs/{alias}", get(log_tail))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(CorsLayer::permissive())
        .with_state(hub)
}

pub fn ui_router(hub: Arc<Hub>) -> Router {
    Router::<Arc<Hub>>::new()
        .route("/runtime/api/state", get(ui_state))
        .route("/runtime/api/metrics", get(ui_metrics))
        .route("/runtime/api/logs/{alias}", get(ui_log))
        .route("/runtime/api/presets/{name}/start", post(ui_admin_start))
        .route("/runtime/api/presets/{name}/stop", post(ui_admin_stop))
        .fallback(crate::ui_proxy::handle)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(CorsLayer::permissive())
        .with_state(hub)
}

// ---------------------------------------------------------------------------
// public / catalog
// ---------------------------------------------------------------------------

async fn root(State(hub): State<Arc<Hub>>) -> Response {
    let cfg = hub.cfg.load_full();
    Json(json!({
        "ok": true,
        "service": "aigw",
        "version": env!("CARGO_PKG_VERSION"),
        "default_model": cfg.default_model,
        "default_alias": "default",
    }))
    .into_response()
}

async fn models(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    headers: HeaderMap,
) -> Response {
    let cfg = hub.cfg.load_full();
    if let Err(e) = authorize(&cfg, peer.0, &headers) {
        return e.into_response();
    }
    let default_ref = cfg.default_model.clone();
    let mut data = vec![json!({
        "id": "default",
        "object": "model",
        "created": 0,
        "owned_by": "aigw",
        "root": default_ref,
    })];
    for (alias, p) in cfg.local.iter() {
        let r = format!("local:{alias}");
        data.push(json!({
            "id": r,
            "object": "model",
            "created": 0,
            "owned_by": "aigw",
            "kind": "local",
            "enabled": p.enabled,
            "concurrency": p.concurrency,
            "context_window": p.context_window,
            "image": p.image,
            "wire_id": p.id,
            "default": default_ref.as_deref() == Some(r.as_str()),
            "price": p.price.to_json(),
        }));
    }
    for (pname, pv) in cfg.remote.iter() {
        for (alias, m) in pv.models.iter() {
            let r = format!("{pname}:{alias}");
            data.push(json!({
                "id": r,
                "object": "model",
                "created": 0,
                "owned_by": "aigw",
                "kind": "remote",
                "enabled": m.enabled,
                "concurrency": m.concurrency,
                "context_window": m.context_window,
                "wire_id": m.id,
                "default": default_ref.as_deref() == Some(r.as_str()),
                "price": m.price.to_json(),
            }));
        }
    }
    Json(json!({ "object": "list", "data": data })).into_response()
}

/// `GET /v1/prices` — every configured reference and its price, USD per
/// million tokens. Clients that only need to book spend read this instead of
/// the whole catalogue.
async fn prices(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    headers: HeaderMap,
) -> Response {
    let cfg = hub.cfg.load_full();
    if let Err(e) = authorize(&cfg, peer.0, &headers) {
        return e.into_response();
    }
    let mut out = serde_json::Map::new();
    for (alias, p) in cfg.local.iter() {
        out.insert(format!("local:{alias}"), p.price.to_json());
    }
    for (pname, pv) in cfg.remote.iter() {
        for alias in pv.models.keys() {
            if let Some(m) = pv.models.get(alias) {
                out.insert(format!("{pname}:{alias}"), m.price.to_json());
            }
        }
    }
    Json(json!({ "unit": "usd_per_million_tokens", "prices": out })).into_response()
}

// ---------------------------------------------------------------------------
// chat completions / embeddings
// ---------------------------------------------------------------------------

/// Resolve the preference chain from `x-aigw-model` (pipe-separated) or the
/// body `model`; `default` and aliases resolve through the config catalog.
async fn resolve_prefs(
    hub: &Hub,
    headers: &HeaderMap,
    body_model: Option<&str>,
) -> (Vec<String>, Option<ApiError>) {
    let cfg = hub.cfg.load_full();
    let requested = body_model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    let default_ref = hub
        .running_default()
        .await
        .or_else(|| cfg.default_model.clone());
    let prefs_raw: Vec<String> = match header_str(headers, "x-aigw-model") {
        Some(h) => h
            .split('|')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        None => vec![requested.clone()],
    };
    let mut prefs: Vec<String> = Vec::new();
    for p in &prefs_raw {
        let target = if p == "default" {
            match default_ref.as_deref() {
                Some(d) => d.to_string(),
                None => {
                    return (
                        vec![],
                        Some(ApiError::new(
                            400,
                            "unknown_model",
                            "no default_model configured",
                        )),
                    )
                }
            }
        } else {
            p.clone()
        };
        match cfg.resolve_ref(&target) {
            Ok(r) => {
                let s = r.reference();
                if !prefs.contains(&s) {
                    prefs.push(s);
                }
            }
            Err(e) => return (vec![], Some(ApiError::new(400, "unknown_model", e.to_string()))),
        }
    }
    if prefs.is_empty() {
        let target = if requested == "default" {
            default_ref.clone().unwrap_or(requested.clone())
        } else {
            requested.clone()
        };
        match cfg.resolve_ref(&target) {
            Ok(r) => prefs.push(r.reference()),
            Err(e) => {
                return (
                    vec![],
                    Some(ApiError::new(400, "unknown_model", e.to_string())),
                )
            }
        }
    }
    (prefs, None)
}

async fn chat(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    req: axum::http::Request<axum::body::Body>,
) -> Response {
    let headers = req.headers().clone();
    let body = req.into_body();
    if let Err(e) = authorize(&hub.cfg.load_full(), peer.0, &headers) {
        return e.into_response();
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    let body_json: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            return ApiError::new(400, "invalid_json", "request body must be valid JSON").into_response()
        }
    };
    let display = body_json
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    let (prefs, err) =
        resolve_prefs(&hub, &headers, body_json.get("model").and_then(Value::as_str)).await;
    if let Some(e) = err {
        return e.into_response();
    }
    let session = header_str(&headers, "x-aigw-session")
        .or_else(|| body_json.get("user").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
    let turn = header_str(&headers, "x-aigw-turn");
    let grant = hub
        .wait_for_grant(NewWaiter {
            prefs,
            session: session.clone(),
            turn: turn.clone(),
        })
        .await;
    match grant {
        Grant::Granted(slot) => {
            upstream::forward_chat(hub, slot, body_json, &display, session, turn).await
        }
        Grant::Failed(f) => ApiError::new(f.status, f.code, f.message).into_response(),
    }
}

async fn embeddings(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    req: axum::http::Request<axum::body::Body>,
) -> Response {
    let headers = req.headers().clone();
    let body = req.into_body();
    if let Err(e) = authorize(&hub.cfg.load_full(), peer.0, &headers) {
        return e.into_response();
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    let body_json: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            return ApiError::new(400, "invalid_json", "request body must be valid JSON").into_response()
        }
    };
    let (prefs, err) =
        resolve_prefs(&hub, &headers, body_json.get("model").and_then(Value::as_str)).await;
    if let Some(e) = err {
        return e.into_response();
    }
    let session = header_str(&headers, "x-aigw-session");
    let turn = header_str(&headers, "x-aigw-turn");
    let grant = hub
        .wait_for_grant(NewWaiter {
            prefs,
            session: session.clone(),
            turn: turn.clone(),
        })
        .await;
    match grant {
        Grant::Granted(slot) => {
            upstream::forward_embeddings(hub, slot, body_json, session, turn).await
        }
        Grant::Failed(f) => ApiError::new(f.status, f.code, f.message).into_response(),
    }
}

// ---------------------------------------------------------------------------
// systemone wire contract + generic local passthrough
// ---------------------------------------------------------------------------

async fn systemone(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    Query(params): Query<HashMap<String, String>>,
    req: axum::http::Request<axum::body::Body>,
) -> Response {
    let headers = req.headers().clone();
    let body = req.into_body();
    let cfg = hub.cfg.load_full();
    if let Err(e) = authorize(&cfg, peer.0, &headers) {
        return e.into_response();
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    // target: x-aigw-model header > ?model= > body.model
    let target: Option<String> = header_str(&headers, "x-aigw-model")
        .or_else(|| params.get("model").cloned())
        .or_else(|| {
            serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| {
                    v.get("model")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
        });
    let Some(target) = target else {
        return ApiError::new(
            400,
            "missing_target",
            "systemone requires a target: x-aigw-model header, ?model=, or body.model (local:<alias>)",
        )
        .into_response();
    };
    let reference = match cfg.resolve_ref(&target) {
        Ok(crate::config::ResolvedRef::Local(p)) => format!("local:{}", p.alias),
        Ok(crate::config::ResolvedRef::Remote(_)) => {
            return ApiError::new(
                400,
                "local_only",
                "systemone targets must be local:<alias>",
            )
            .into_response()
        }
        Err(e) => return ApiError::new(400, "unknown_model", e.to_string()).into_response(),
    };
    let session = header_str(&headers, "x-aigw-session");
    let turn = header_str(&headers, "x-aigw-turn");
    let grant = hub
        .wait_for_grant(NewWaiter {
            prefs: vec![reference.clone()],
            session: session.clone(),
            turn: turn.clone(),
        })
        .await;
    match grant {
        Grant::Granted(slot) => {
            let ct = headers.get(header::CONTENT_TYPE).cloned();
            upstream::forward_passthrough(
                hub,
                slot,
                Method::POST,
                "/v1/systemone",
                bytes,
                ct,
                session,
                turn,
            )
            .await
        }
        Grant::Failed(f) => ApiError::new(f.status, f.code, f.message).into_response(),
    }
}

async fn local_proxy(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    req: axum::http::Request<axum::body::Body>,
) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let headers = req.headers().clone();
    let body = req.into_body();
    let cfg = hub.cfg.load_full();
    if let Err(e) = authorize(&cfg, peer.0, &headers) {
        return e.into_response();
    }
    let path = uri.path().to_string();
    let remainder = path
        .strip_prefix("/local/")
        .unwrap_or_else(|| path.trim_start_matches('/'))
        .to_string();
    let (alias, rest) = match remainder.split_once('/') {
        Some((a, r)) => (a.to_string(), format!("/{}", r)),
        None => (remainder.clone(), "/".to_string()),
    };
    if alias.is_empty() || alias.contains("..") || alias.contains('/') {
        return ApiError::new(400, "bad_alias", "malformed /local/<alias>/… path").into_response();
    }
    if cfg.local.get(&alias).is_none() {
        return ApiError::new(
            400,
            "unknown_preset",
            format!("unknown preset `{alias}`"),
        )
        .into_response();
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    let reference = format!("local:{alias}");
    let session = header_str(&headers, "x-aigw-session");
    let turn = header_str(&headers, "x-aigw-turn");
    let grant = hub
        .wait_for_grant(NewWaiter {
            prefs: vec![reference.clone()],
            session: session.clone(),
            turn: turn.clone(),
        })
        .await;
    match grant {
        Grant::Granted(slot) => {
            let ct = headers.get(header::CONTENT_TYPE).cloned();
            upstream::forward_passthrough(hub, slot, method, &rest, bytes, ct, session, turn).await
        }
        Grant::Failed(f) => ApiError::new(f.status, f.code, f.message).into_response(),
    }
}

// ---------------------------------------------------------------------------
// admin (loopback-only)
// ---------------------------------------------------------------------------

async fn admin_start(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(e) = require_loopback(peer.0) {
        return e.into_response();
    }
    admin_start_inner(hub, name, q).await
}

async fn ui_admin_start(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(e) = reachable(&hub.cfg.load_full(), peer.0) {
        return e.into_response();
    }
    admin_start_inner(hub, name, q).await
}

async fn admin_start_inner(
    hub: Arc<Hub>,
    name: String,
    q: HashMap<String, String>,
) -> Response {
    let block: u64 = q
        .get("block_secs")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    match hub.start_preset(&name, block).await {
        Ok(HubStart::Running) => Json(json!({"status": "running", "preset": name})).into_response(),
        Ok(HubStart::Starting) => (
            StatusCode::ACCEPTED,
            Json(json!({"status": "starting", "preset": name})),
        )
            .into_response(),
        Ok(HubStart::PendingSwap { id, blockers }) => (
            StatusCode::ACCEPTED,
            Json(json!({"status": "pending_swap", "id": id,
                         "blocker": blockers.first(), "blockers": blockers,
                         "preset": name})),
        )
            .into_response(),
        Ok(HubStart::WaitTimeout) => ApiError::new(
            504,
            "wait_timeout",
            format!("preset `{name}` did not come up within {block}s"),
        )
        .into_response(),
        Ok(HubStart::Error(e)) => ApiError::new(409, "start_failed", e).into_response(),
        Err(e) => ApiError::new(400, "unknown_preset", e.to_string()).into_response(),
    }
}

async fn admin_stop(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    Path(name): Path<String>,
) -> Response {
    if let Err(e) = require_loopback(peer.0) {
        return e.into_response();
    }
    admin_stop_inner(hub, name).await
}

async fn ui_admin_stop(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    Path(name): Path<String>,
) -> Response {
    if let Err(e) = reachable(&hub.cfg.load_full(), peer.0) {
        return e.into_response();
    }
    admin_stop_inner(hub, name).await
}

async fn admin_stop_inner(hub: Arc<Hub>, name: String) -> Response {
    match hub.stop_preset(&name).await {
        Ok(phase) => Json(json!({"status": phase.as_str(), "preset": name})).into_response(),
        Err(e) => ApiError::new(400, "stop_failed", e.to_string()).into_response(),
    }
}

async fn admin_abort(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    req: axum::http::Request<axum::body::Body>,
) -> Response {
    let body = req.into_body();
    if let Err(e) = require_loopback(peer.0) {
        return e.into_response();
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    let v: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            return ApiError::new(400, "invalid_json", "request body must be valid JSON")
                .into_response()
        }
    };
    let session = v
        .get("session")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(session) = session else {
        return ApiError::new(400, "session_required", "`session` is required").into_response();
    };
    let turn = v
        .get("turn")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let released = hub.abort_session(session, turn).await;
    axum::Json(json!({ "ok": true, "session": session, "released": released })).into_response()
}

async fn admin_turns(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    req: axum::http::Request<axum::body::Body>,
) -> Response {
    let body = req.into_body();
    if let Err(e) = require_loopback(peer.0) {
        return e.into_response();
    }
    let bytes = match read_body(body).await {
        Ok(b) => b,
        Err(e) => return e.into_response(),
    };
    let v: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            return ApiError::new(400, "invalid_json", "request body must be valid JSON").into_response()
        }
    };
    let session = v
        .get("session")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let turn = v
        .get("turn")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let phase = v.get("phase").and_then(Value::as_str).unwrap_or("");
    let models: Vec<String> = v
        .get("models")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| m.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let (Some(session), Some(turn)) = (session, turn) else {
        return ApiError::new(400, "missing_fields", "session and turn are required").into_response();
    };
    match hub.turn_set(session, turn, phase, models).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => ApiError::new(400, "bad_phase", e.to_string()).into_response(),
    }
}

async fn ui_state(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
) -> Response {
    if let Err(e) = reachable(&hub.cfg.load_full(), peer.0) { return e.into_response(); }
    Json(json!({"available": true, "state": hub.state_snapshot().await})).into_response()
}

async fn ui_metrics(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
) -> Response {
    if let Err(e) = reachable(&hub.cfg.load_full(), peer.0) { return e.into_response(); }
    let (uptime, models) = hub.metrics_gauges().await;
    let mut text = crate::metrics::host_text();
    text.push_str(&crate::metrics::service_text(uptime, &models));
    Json(crate::ui_metrics::snapshot(&text)).into_response()
}

async fn ui_log(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    Path(alias): Path<String>,
) -> Response {
    if let Err(e) = reachable(&hub.cfg.load_full(), peer.0) { return e.into_response(); }
    if !hub.preset_aliases().iter().any(|a| *a == alias) {
        return ApiError::new(404, "unknown_preset", "unknown preset").into_response();
    }
    match crate::runtime::tail_lines(&hub.log_path(&alias), 200) {
        Ok(text) => Json(json!({"ok": true, "text": text})).into_response(),
        Err(e) => Json(json!({"ok": false, "text": e.to_string()})).into_response(),
    }
}

async fn state(State(hub): State<Arc<Hub>>, peer: PeerAddr) -> Response {
    if let Err(e) = require_loopback(peer.0) {
        return e.into_response();
    }
    Json(hub.state_snapshot().await).into_response()
}

async fn metrics(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = authorize(&hub.cfg.load_full(), peer.0, &headers) {
        return e.into_response();
    }
    let (uptime, models) = hub.metrics_gauges().await;
    let mut body = crate::metrics::host_text();
    body.push_str(&crate::metrics::service_text(uptime, &models));
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn logs_index(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = authorize(&hub.cfg.load_full(), peer.0, &headers) {
        return e.into_response();
    }
    let rows: Vec<Value> = hub
        .preset_aliases()
        .into_iter()
        .map(|alias| {
            let path = hub.log_path(&alias);
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            json!({
                "alias": alias,
                "path": path.to_string_lossy(),
                "exists": path.is_file(),
                "bytes": bytes,
            })
        })
        .collect();
    Json(json!({"logs": rows})).into_response()
}

async fn log_tail(
    State(hub): State<Arc<Hub>>,
    peer: PeerAddr,
    headers: HeaderMap,
    Path(alias): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(e) = authorize(&hub.cfg.load_full(), peer.0, &headers) {
        return e.into_response();
    }
    if !hub.preset_aliases().iter().any(|a| *a == alias) {
        return ApiError::new(
            404,
            "unknown_preset",
            format!("unknown preset `{alias}`"),
        )
        .into_response();
    }
    let lines: usize = q
        .get("lines")
        .and_then(|s| s.parse().ok())
        .unwrap_or(200)
        .clamp(1, 2000);
    let path = hub.log_path(&alias);
    if !path.is_file() {
        return ApiError::new(
            404,
            "no_log",
            format!("preset `{alias}` has no log yet (never started)"),
        )
        .into_response();
    }
    match crate::runtime::tail_lines(&path, lines) {
        Ok(text) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            text,
        )
            .into_response(),
        Err(e) => ApiError::new(500, "log_read_failed", e.to_string()).into_response(),
    }
}

// ---------------------------------------------------------------------------
// serve loop (plain HTTP or TLS)
// ---------------------------------------------------------------------------

pub async fn serve(hub: Arc<Hub>) -> Result<()> {
    let cfg = hub.cfg.load_full();
    let app = Arc::new(router(hub.clone()));
    let ui_app = Arc::new(ui_router(hub));
    let listener = tokio::net::TcpListener::bind(&cfg.listen)
        .await
        .with_context(|| format!("binding {}", cfg.listen))?;
    let ui_listener = match &cfg.ui_listen {
        Some(addr) => Some(
            tokio::net::TcpListener::bind(addr)
                .await
                .with_context(|| format!("binding UI {}", addr))?,
        ),
        None => None,
    };
    let acceptor = match &cfg.tls {
        Some(t) => Some(build_tls_acceptor(t)?),
        None => None,
    };
    eprintln!(
        "aigw listening on {}{}",
        cfg.listen,
        if cfg.tls.is_some() {
            " (TLS)"
        } else {
            " (plain HTTP)"
        }
    );
    if let Some(addr) = &cfg.ui_listen {
        eprintln!(
            "aigw control panel listening on {}{}",
            addr,
            if cfg.tls.is_some() {
                " (TLS)"
            } else {
                " (plain HTTP)"
            }
        );
    }
    loop {
        tokio::select! {
            acc = listener.accept() => {
                match acc {
                    Ok((stream, peer)) => spawn_conn(stream, app.clone(), PeerAddr(peer), acceptor.clone()),
                    Err(e) => eprintln!("aigw: accept failed: {e}"),
                }
            }
            acc = async {
                match &ui_listener {
                    Some(l) => l.accept().await,
                    None => std::future::pending::<std::io::Result<(tokio::net::TcpStream, SocketAddr)>>().await,
                }
            } => {
                match acc {
                    Ok((stream, peer)) => spawn_conn(stream, ui_app.clone(), PeerAddr(peer), acceptor.clone()),
                    Err(e) => eprintln!("aigw: UI accept failed: {e}"),
                }
            }
            _ = tokio::signal::ctrl_c() => {
                eprintln!("aigw: shutdown signal — presets keep running (re-adopted on next boot)");
                return Ok(());
            }
        }
    }
}

fn spawn_conn(
    stream: tokio::net::TcpStream,
    app: Arc<Router>,
    peer: PeerAddr,
    tls: Option<tokio_rustls::TlsAcceptor>,
) {
    tokio::spawn(async move {
        let Some(tls) = tls else {
            serve_conn(stream, app, peer).await;
            return;
        };
        let mut first = [0u8; 1];
        match stream.peek(&mut first).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if first[0] == 0x16 {
            if let Ok(stream) = tls.accept(stream).await {
                serve_conn(stream, app, peer).await;
            }
        } else {
            redirect_http(stream).await;
        }
    });
}

async fn redirect_http(stream: tokio::net::TcpStream) {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), reader.read_until(b'\n', &mut line)).await;
    let Ok(Ok(n)) = read else { return };
    if n == 0 { return }
    let target = String::from_utf8_lossy(&line)
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string();
    let mut host = String::new();
    loop {
        let mut h = Vec::new();
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(5), reader.read_until(b'\n', &mut h)).await else { return };
        if n == 0 { return }
        let text = String::from_utf8_lossy(&h);
        if text.trim().is_empty() { break }
        if let Some((k, v)) = text.split_once(':') {
            if k.trim().eq_ignore_ascii_case("host") {
                host = v.trim().to_string();
            }
        }
    }
    let port = reader.get_ref().local_addr().map(|a| a.port()).unwrap_or(443);
    let authority = if host.contains(':') {
        host
    } else if host.is_empty() {
        format!("localhost:{port}")
    } else {
        format!("{host}:{port}")
    };
    let _ = reader
        .get_mut()
        .write_all(
            format!(
                "HTTP/1.1 301 Moved Permanently\r\nLocation: https://{authority}{target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await;
}

/// Per-connection service: stamps the real peer address into request
/// extensions, then calls the axum router (a tower `Service`).
#[derive(Clone)]
struct ConnSvc {
    app: Arc<Router>,
    peer: PeerAddr,
}

impl hyper::service::Service<axum::http::Request<hyper::body::Incoming>> for ConnSvc {
    type Response = axum::http::Response<axum::body::Body>;
    type Error = std::convert::Infallible;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn call(&self, req: axum::http::Request<hyper::body::Incoming>) -> Self::Future {
        let mut app = (*self.app).clone();
        let peer = self.peer;
        Box::pin(async move {
            let mut req = req;
            req.extensions_mut().insert(peer);
            app.call(req).await
        })
    }
}

async fn serve_conn<I>(io: I, app: Arc<Router>, peer_addr: PeerAddr)
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let svc = ConnSvc { app, peer: peer_addr };
    let io = hyper_util::rt::TokioIo::new(io);
    let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
        .serve_connection_with_upgrades(io, svc)
        .await;
}

fn build_tls_acceptor(t: &crate::config::TlsConfig) -> Result<tokio_rustls::TlsAcceptor> {
    use std::io::BufReader;
    let cert_file =
        std::fs::File::open(&t.cert).with_context(|| format!("opening {}", t.cert.display()))?;
    let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(cert_file))
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("reading TLS certificates")?;
    if certs.is_empty() {
        anyhow::bail!("no certificates found in {}", t.cert.display());
    }
    let key_file =
        std::fs::File::open(&t.key).with_context(|| format!("opening {}", t.key.display()))?;
    let key = rustls_pemfile::private_key(&mut BufReader::new(key_file))
        .context("reading TLS key")?
        .ok_or_else(|| anyhow::anyhow!("no private key found in {}", t.key.display()))?;
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("building TLS server config")?;
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}
