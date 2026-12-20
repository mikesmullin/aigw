use std::sync::Arc;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response, StatusCode};
use axum::response::IntoResponse;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use crate::hub::Hub;
use crate::server::PeerAddr;

pub async fn handle(State(hub): State<Arc<Hub>>, mut req: Request<Body>) -> Response<Body> {
    let path = req.uri().path();
    if req.method() != axum::http::Method::GET || !(matches!(path, "/runtime" | "/app.mjs" | "/hot.mjs" | "/kit.css" | "/styles.css" | "/favicon.png" | "/api/config" | "/__m_hmr") || path.starts_with("/pkg/") || path.starts_with("/vendor/")) {
        return crate::err::ApiError::new(404, "not_found", format!("Not found: {} {}", req.method(), path)).into_response();
    }
    let peer = req.extensions().get::<PeerAddr>().copied();
    let Some(peer) = peer else { return StatusCode::FORBIDDEN.into_response(); };
    if let Err(e) = crate::server::reachable(&hub.cfg.load_full(), peer.0) { return e.into_response(); }
    let target = format!("127.0.0.1:{}", port());
    if path == "/__m_hmr" {
        let mut upstream = match tokio::net::TcpStream::connect(&target).await { Ok(v) => v, Err(_) => return StatusCode::BAD_GATEWAY.into_response() };
        let mut request = format!("GET {} HTTP/1.1\r\nHost: {}\r\n", req.uri(), target);
        for (key, value) in req.headers() {
            if key != axum::http::header::HOST {
                if let Ok(value) = value.to_str() { request.push_str(&format!("{key}: {value}\r\n")); }
            }
        }
        request.push_str("\r\n");
        if upstream.write_all(request.as_bytes()).await.is_err() { return StatusCode::BAD_GATEWAY.into_response(); }
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
            let mut byte = [0];
            if upstream.read_exact(&mut byte).await.is_err() { return StatusCode::BAD_GATEWAY.into_response(); }
            head.push(byte[0]);
        }
        let header = String::from_utf8_lossy(&head);
        if !header.starts_with("HTTP/1.1 101 ") { return StatusCode::BAD_GATEWAY.into_response(); }
        let mut builder = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS);
        for line in header.split("\r\n").skip(1) {
            if let Some((key, value)) = line.split_once(':') { builder = builder.header(key, value.trim()); }
        }
        let upgrade = hyper::upgrade::on(&mut req);
        tokio::spawn(async move {
            if let Ok(upgraded) = upgrade.await {
                let mut client = hyper_util::rt::TokioIo::new(upgraded);
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            }
        });
        return builder.body(Body::empty()).unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response());
    }
    let url = format!("http://{target}{}", req.uri());
    let response = match reqwest::get(url).await { Ok(v) => v, Err(_) => return StatusCode::BAD_GATEWAY.into_response() };
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = match response.bytes().await { Ok(v) => v, Err(_) => return StatusCode::BAD_GATEWAY.into_response() };
    let mut result = Response::builder().status(status);
    for name in [axum::http::header::CONTENT_TYPE, axum::http::header::CACHE_CONTROL] {
        if let Some(value) = headers.get(&name) { result = result.header(name, value); }
    }
    result.body(Body::from(bytes)).unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}
pub fn port() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        std::env::var("AIGW_UI_DEV_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
            std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                .and_then(|listener| listener.local_addr())
                .map(|address| address.port())
                .unwrap_or(3023)
        })
    })
}
pub fn start() {
    let mut config = rustex1_devserver::Config::discover(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    config.port = port();
    if !cfg!(debug_assertions) {
        config.server.watch.clear();
        if config.pkg_dir().join("aigw_ui.js").is_file() { config.app.watch.clear(); }
    }
    if let Ok(home) = std::env::var("HOME") {
        let cargo = std::path::Path::new(&home).join(".cargo/bin/cargo");
        if cargo.is_file() && std::env::var_os("RUSTEX1_CARGO").is_none() {
            std::env::set_var("RUSTEX1_CARGO", cargo);
        }
    }
    std::thread::spawn(move || rustex1_devserver::Server::new(config).run());
}
