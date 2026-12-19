//! aigw config — `~/.config/aigw/config.yaml` (override: `AIGW_CONFIG_PATH`).
//!
//! The one place models are listed. Top-level sections mirror the reference
//! namespaces: `local.<alias>` ⇔ `local:<alias>`; `remote.<provider>.models.<alias>`
//! ⇔ `<provider>:<alias>`. `local` is reserved: a provider key named `local`
//! under `remote:` is rejected at load.
//!
//! Conventions (PLAN tmp/RUNTIME_PLAN.md v8):
//! - `enabled` is opt-out: defaults to `true`; only explicit `enabled: false` disables.
//! - `id` is the verbatim wire model string (remote: sent to the provider API;
//!   local: the model identifier presented to the preset server).
//! - Preset listening ports come from the preset's own args (`--port`); the system
//!   reserves no ports and rewrites nothing. Same-port presets are mutually
//!   exclusive by OS (EADDRINUSE); distinct ports run in parallel.
//! - Field spellings follow the sources: `contextWindow` (remote/agl) and
//!   `context_window` (local/inference); both are accepted, neither is normalized.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Deserialize;

pub const DEFAULT_CONFIG_PATH: &str = "~/.config/aigw/config.yaml";

// ---------------------------------------------------------------------------
// raw (deserialized) shapes
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RawConfig {
    pub listen: String,
    #[serde(default)]
    pub ui_listen: Option<String>,
    #[serde(default)]
    pub auth: RawAuth,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub remote: BTreeMap<String, RawRemoteProvider>,
    #[serde(default)]
    pub local: BTreeMap<String, RawLocalPreset>,
    #[serde(default)]
    pub queue: RawQueue,
    #[serde(default)]
    pub tls: Option<RawTls>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawAuth {
    /// Env var holding the shared LAN key. Falls back to `LLM_PROXY_API_KEY`
    /// when empty (parity with the bun aigw's `.env`).
    #[serde(default)]
    pub lan_key_env: Option<String>,
    /// Verbatim LAN key (mode-600 file, same as upstream keys). Last resort
    /// after both env vars; lets the config be the single source of secrets.
    #[serde(default)]
    pub lan_key: Option<String>,
    /// Peers that need no Bearer key (real socket peer address).
    #[serde(default)]
    pub no_key_peers: Option<Vec<String>>,
    /// Reachability gate checked against the real peer address. Empty ⇒ everyone
    /// allowed through (key check still applies).
    #[serde(default)]
    pub allowed_cidrs: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct RawRemoteProvider {
    #[serde(default, alias = "baseUrl")]
    pub base_url: Option<String>,
    #[serde(default, alias = "apiKey")]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api: Option<String>,
    #[serde(default)]
    pub compat: Option<serde_json::Value>,
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// Alias-keyed map. `models.<alias>` ⇔ reference `<provider>:<alias>`.
    #[serde(default)]
    pub models: BTreeMap<String, RawRemoteModel>,
}

/// Optional per-model price in USD per million tokens. Absent ⇒ free (every
/// local preset), which is what the metrics pages assume when nothing is set.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct RawPrice {
    #[serde(default)]
    pub input: Option<f64>,
    #[serde(default)]
    pub output: Option<f64>,
    #[serde(default, alias = "cacheRead", alias = "cache_read_input")]
    pub cache_read: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct RawRemoteModel {
    /// Verbatim upstream model id — what gets sent to the provider API.
    pub id: String,
    #[serde(default, alias = "contextWindow")]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub concurrency: Option<usize>,
    #[serde(default)]
    pub compat: Option<serde_json::Value>,
    #[serde(default)]
    pub price: Option<RawPrice>,
}

#[derive(Debug, Deserialize)]
pub struct RawLocalPreset {
    /// Verbatim model identifier presented to the preset server
    /// (`--alias`/`--model-id` at spawn). Defaults to the alias (map key).
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub server_bin: Option<String>,
    #[serde(default)]
    pub server_process: Option<String>,
    #[serde(default)]
    pub artifact: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub mmproj: Option<String>,
    #[serde(default)]
    pub draft: Option<String>,
    /// Bare flags and `[flag, value]` pairs, passed through verbatim.
    #[serde(default)]
    pub args: Vec<serde_yaml::Value>,
    #[serde(default, alias = "contextWindow")]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// How long to wait for `/health` after spawn (weights loading is slow).
    #[serde(default)]
    pub health_timeout_secs: Option<u64>,
    /// Health endpoint path (default `/health`).
    #[serde(default)]
    pub health_path: Option<String>,
    /// Exclusive presets (e.g. a VRAM-hungry LLM) are mutually exclusive
    /// with *all* other local presets, not just same-port holders: starting
    /// one gate-waits until every other running preset is idle, then evicts
    /// them; starting anything else while one runs swaps it out.
    #[serde(default)]
    pub exclusive: Option<bool>,
    #[serde(default)]
    pub llm: Option<bool>,
    /// Embedding-vector model (serves `--embeddings`-style requests).
    #[serde(default)]
    pub jev: Option<bool>,
    /// Vision-language model (image + text in, text out).
    #[serde(default)]
    pub vlm: Option<bool>,
    #[serde(default)]
    pub image: Option<bool>,
    #[serde(default)]
    pub price: Option<RawPrice>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RawQueue {
    #[serde(default)]
    pub quiet_timeout_secs: Option<u64>,
    #[serde(default)]
    pub keep_warm_secs: Option<u64>,
    /// Upper bound on how long a request may wait in the aigw queue before it
    /// is failed with 504 (client-disconnect detection is not available in
    /// axum, so this is the backstop for held requests).
    #[serde(default)]
    pub max_wait_secs: Option<u64>,
    /// How long a gate-timed preset swap may wait for the retention gate to
    /// open before the pending op fails.
    #[serde(default)]
    pub gate_timeout_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct RawTls {
    pub cert: String,
    pub key: String,
}

// ---------------------------------------------------------------------------
// normalized shapes
// ---------------------------------------------------------------------------

/// USD per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

impl Price {
    pub fn from_raw(raw: Option<RawPrice>) -> Price {
        let raw = raw.unwrap_or_default();
        Price {
            input: raw.input.unwrap_or(0.0).max(0.0),
            output: raw.output.unwrap_or(0.0).max(0.0),
            cache_read: raw.cache_read.unwrap_or(0.0).max(0.0),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "input": self.input,
            "output": self.output,
            "cacheRead": self.cache_read,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RemoteModel {
    pub provider: String,
    pub alias: String,
    /// Verbatim upstream id.
    pub id: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub compat: Option<serde_json::Value>,
    pub context_window: Option<u64>,
    pub enabled: bool,
    pub concurrency: usize,
    pub price: Price,
}

#[derive(Debug, Clone)]
pub struct RemoteProvider {
    pub compat: Option<serde_json::Value>,
    pub models: BTreeMap<String, RemoteModel>,
}

#[derive(Debug, Clone)]
pub struct LocalPreset {
    pub alias: String,
    /// Verbatim model id presented to the preset server.
    pub id: String,
    pub server_bin: Option<String>,
    pub server_process: Option<String>,
    pub artifact: Option<String>,
    pub model: Option<String>,
    pub mmproj: Option<String>,
    pub draft: Option<String>,
    /// Flattened argv tail (pairs expanded to consecutive elements).
    pub args: Vec<String>,
    pub context_window: Option<u64>,
    pub enabled: bool,
    pub concurrency: usize,
    pub health_timeout_secs: u64,
    pub health_path: String,
    /// Listening host parsed from args (`--host`), default `127.0.0.1`.
    pub host: String,
    /// Listening port parsed from args (`--port`), default `1234`.
    pub port: u16,
    /// See `RawLocalPreset::exclusive`.
    pub exclusive: bool,
    pub llm: bool,
    pub jev: bool,
    pub vlm: bool,
    pub image: Option<bool>,
    pub price: Price,
}

#[derive(Debug, Clone)]
pub struct QueueConfig {
    pub quiet_timeout_secs: u64,
    pub keep_warm_secs: u64,
    pub max_wait_secs: u64,
    pub gate_timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct TlsConfig {
    pub cert: PathBuf,
    pub key: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub path: PathBuf,
    pub listen: String,
    pub ui_listen: Option<String>,
    pub auth: AuthConfig,
    pub default_model: Option<String>,
    pub remote: BTreeMap<String, RemoteProvider>,
    pub local: BTreeMap<String, LocalPreset>,
    pub queue: QueueConfig,
    pub tls: Option<TlsConfig>,
    /// Warnings accumulated during load (port collisions with the bind, etc.).
    pub warnings: Vec<String>,
}

#[derive(Clone)]
pub struct AuthConfig {
    pub lan_key_env: String,
    pub lan_key: Option<String>,
    pub no_key_peers: Vec<String>,
    pub allowed_cidrs: Vec<String>,
}

impl std::fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthConfig")
            .field("lan_key_env", &self.lan_key_env)
            .field("lan_key", &self.lan_key.as_ref().map(|_| "[redacted]"))
            .field("no_key_peers", &self.no_key_peers)
            .field("allowed_cidrs", &self.allowed_cidrs)
            .finish()
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        PathBuf::from(expand_tilde(DEFAULT_CONFIG_PATH))
    }

    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading aigw config {}", path.display()))?;
        let raw: RawConfig =
            serde_yaml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        Self::from_raw(raw, path.to_path_buf())
    }

    fn from_raw(raw: RawConfig, path: PathBuf) -> Result<Config> {
        let mut warnings = Vec::new();

        // `local` is reserved.
        for name in raw.remote.keys() {
            if name == "local" {
                bail!("remote provider named `local` is reserved — `local:` is the local-preset namespace");
            }
        }

        let listen = raw.listen.trim().to_string();
        let listen_port = parse_listen_port(&listen)?;
        let ui_listen = match raw.ui_listen.as_deref() {
            None => Some("127.0.0.1:3019".to_string()),
            Some(s) if s.trim().is_empty() => None,
            Some(s) => Some(s.trim().to_string()),
        };
        let ui_port = match &ui_listen {
            Some(addr) => {
                let port = parse_listen_port(addr)?;
                if port == listen_port {
                    bail!("ui_listen `{addr}` uses the same port as listen `{listen}` — the control panel needs its own port");
                }
                let host = addr.rsplit_once(':').map(|(h, _)| h.trim()).unwrap_or("");
                let loopback = host.eq_ignore_ascii_case("localhost")
                    || host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
                if !loopback {
                    bail!("ui_listen `{addr}` must be loopback-only (e.g. 127.0.0.1:3019)");
                }
                Some(port)
            }
            None => None,
        };

        let auth = AuthConfig {
            lan_key_env: raw
                .auth
                .lan_key_env
                .unwrap_or_else(|| "AIGW_LAN_KEY".to_string()),
            lan_key: raw.auth.lan_key.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            // IPv4-only deployment: no ::1 default.
            no_key_peers: raw
                .auth
                .no_key_peers
                .unwrap_or_else(|| vec!["127.0.0.1".to_string()]),
            allowed_cidrs: raw.auth.allowed_cidrs.unwrap_or_default(),
        };

        let mut remote: BTreeMap<String, RemoteProvider> = BTreeMap::new();
        for (pname, pv) in raw.remote {
            // v1 speaks openai-completions only — fail loudly on anything else.
            if let Some(api) = pv.api.as_deref() {
                if api != "openai-completions" {
                    bail!(
                        "remote provider `{pname}`: unsupported api `{api}` — aigw v1 speaks openai-completions only"
                    );
                }
            }
            let base_url = pv
                .base_url
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("remote provider `{pname}` has no baseUrl"))?;
            let provider_concurrency = pv.concurrency.unwrap_or(1);
            let mut models = BTreeMap::new();
            for (alias, mv) in pv.models {
                if alias.trim().is_empty() {
                    bail!("remote provider `{pname}` has an empty model alias");
                }
                models.insert(
                    alias.clone(),
                    RemoteModel {
                        provider: pname.clone(),
                        alias: alias.clone(),
                        id: mv.id.clone(),
                        base_url: base_url.trim().trim_end_matches('/').to_string(),
                        api_key: expand_api_key(pv.api_key.as_deref()),
                        compat: merge_json(pv.compat.as_ref(), mv.compat.as_ref()),
                        context_window: mv.context_window,
                        enabled: mv.enabled.unwrap_or(true),
                        concurrency: mv.concurrency.unwrap_or(provider_concurrency),
                        price: Price::from_raw(mv.price.clone()),
                    },
                );
            }
            remote.insert(pname, RemoteProvider { compat: pv.compat, models });
        }

        let mut local: BTreeMap<String, LocalPreset> = BTreeMap::new();
        for (alias, lp) in raw.local {
            if alias.trim().is_empty() {
                bail!("empty preset alias under `local:`");
            }
            let has_bin_artifact = lp.server_bin.is_some() && lp.artifact.is_some();
            if !has_bin_artifact && lp.model.is_none() {
                bail!(
                    "preset `{alias}` must define `model` (llama-style) or `server_bin` + `artifact`"
                );
            }
            let args = flatten_yaml_args(&lp.args);
            let (host, port) = parse_host_port(&args);
            let id = lp
                .id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| alias.clone());
            if port == listen_port {
                warnings.push(format!(
                    "preset `{alias}` listens on port {port} — collides with aigw's own bind ({listen}); starting it will fail with EADDRINUSE until the port is changed"
                ));
            }
            if Some(port) == ui_port {
                warnings.push(format!(
                    "preset `{alias}` listens on port {port} — collides with the control panel bind ({}); starting it will fail with EADDRINUSE until the port is changed",
                    ui_listen.as_deref().unwrap_or("")
                ));
            }
            local.insert(
                alias.clone(),
                LocalPreset {
                    alias: alias.clone(),
                    id,
                    server_bin: lp.server_bin.map(|s| expand_tilde(&s)),
                    server_process: lp.server_process,
                    artifact: lp.artifact.map(|s| expand_tilde(&s)),
                    model: lp.model.map(|s| expand_tilde(&s)),
                    mmproj: lp.mmproj.map(|s| expand_tilde(&s)),
                    draft: lp.draft.map(|s| expand_tilde(&s)),
                    args,
                    context_window: lp.context_window,
                    enabled: lp.enabled.unwrap_or(true),
                    concurrency: lp.concurrency.unwrap_or(1),
                    health_timeout_secs: lp.health_timeout_secs.unwrap_or(600),
                    health_path: lp
                        .health_path
                        .unwrap_or_else(|| "/health".to_string()),
                    host,
                    port,
                    exclusive: lp.exclusive.unwrap_or(false),
                    llm: lp.llm.unwrap_or(false),
                    jev: lp.jev.unwrap_or(false),
                    vlm: lp.vlm.unwrap_or(false),
                    image: lp.image,
                    price: Price::from_raw(lp.price.clone()),
                },
            );
        }

        // Same-port presets are the mutual-exclusion convention (plan decision
        // "Ports"): note them, never reject.
        let mut by_port: BTreeMap<u16, Vec<String>> = BTreeMap::new();
        for (alias, p) in &local {
            by_port.entry(p.port).or_default().push(alias.clone());
        }
        for (port, aliases) in &by_port {
            if aliases.len() > 1 {
                warnings.push(format!(
                    "port {port} is shared by presets [{}] — they are mutually exclusive by OS (EADDRINUSE on the second start)",
                    aliases.join(", ")
                ));
            }
        }

        let queue = QueueConfig {
            quiet_timeout_secs: raw.queue.quiet_timeout_secs.unwrap_or(60),
            keep_warm_secs: raw.queue.keep_warm_secs.unwrap_or(60),
            max_wait_secs: raw.queue.max_wait_secs.unwrap_or(900),
            gate_timeout_secs: raw.queue.gate_timeout_secs.unwrap_or(600),
        };

        let tls = raw.tls.map(|t| {
            let cert = resolve_from(&path, &t.cert);
            let key = resolve_from(&path, &t.key);
            TlsConfig { cert, key }
        });

        Ok(Config {
            path,
            listen,
            ui_listen,
            auth,
            default_model: raw.default_model.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            remote,
            local,
            queue,
            tls,
            warnings,
        })
    }

    /// Resolve a model reference (`default`, `local:<alias>`, `<provider>:<alias>`)
    /// to a remote model entry or a local preset.
    pub fn resolve_ref(&self, reference: &str) -> Result<ResolvedRef<'_>> {
        let s = reference.trim();
        if s.is_empty() || s == "default" {
            let d = self
                .default_model
                .as_deref()
                .filter(|d| !d.is_empty())
                .ok_or_else(|| anyhow::anyhow!("no default_model configured"))?;
            return self.resolve_ref(d);
        }
        if let Some(rest) = s.strip_prefix("local:") {
            let alias = rest.trim();
            let p = self
                .local
                .get(alias)
                .ok_or_else(|| unknown_ref_err("local", alias, &self.local.keys().cloned().collect::<Vec<_>>()))?;
            return Ok(ResolvedRef::Local(p));
        }
        match s.split_once(':') {
            Some((provider, alias)) if !provider.is_empty() && !alias.is_empty() => {
                let p = self
                    .remote
                    .get(provider)
                    .ok_or_else(|| unknown_ref_err(provider, alias, &self.remote.keys().cloned().collect::<Vec<_>>()))?;
                let m = p
                    .models
                    .get(alias)
                    .ok_or_else(|| unknown_ref_err(provider, alias, &p.models.keys().cloned().collect::<Vec<_>>()))?;
                Ok(ResolvedRef::Remote(m))
            }
            _ => Err(anyhow::anyhow!(
                "unknown model reference `{s}` — expected `default`, `local:<alias>` or `<provider>:<alias>`"
            )),
        }
    }

    /// The LAN key: env var named by `auth.lan_key_env`, then
    /// `LLM_PROXY_API_KEY`, then the verbatim `auth.lan_key` (config file).
    pub fn lan_key(&self) -> Option<String> {
        let from_env = std::env::var(self.auth.lan_key_env.trim())
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if from_env.is_some() {
            return from_env;
        }
        let fallback = std::env::var("LLM_PROXY_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if fallback.is_some() {
            return fallback;
        }
        self.auth.lan_key.clone()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ResolvedRef<'a> {
    Local(&'a LocalPreset),
    Remote(&'a RemoteModel),
}

impl<'a> ResolvedRef<'a> {
    /// The reference string as configured (`local:<alias>` / `<provider>:<alias>`).
    pub fn reference(&self) -> String {
        match self {
            ResolvedRef::Local(p) => format!("local:{}", p.alias),
            ResolvedRef::Remote(m) => format!("{}:{}", m.provider, m.alias),
        }
    }
}

fn unknown_ref_err(kind: &str, name: &str, known: &[String]) -> anyhow::Error {
    let mut known = known.to_vec();
    known.sort();
    anyhow::anyhow!(
        "unknown {kind} `{name}` — known: {}",
        if known.is_empty() {
            "(none)".to_string()
        } else {
            known.join(", ")
        }
    )
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

pub fn expand_tilde(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    } else if s == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return home;
        }
    }
    s.to_string()
}

/// `$VAR` → env value (agl-rs parity); anything else passes through.
fn expand_api_key(v: Option<&str>) -> Option<String> {
    let s = v?.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(name) = s.strip_prefix('$') {
        return std::env::var(name.trim()).ok().filter(|v| !v.is_empty());
    }
    Some(s.to_string())
}

fn resolve_from(base: &Path, p: &str) -> PathBuf {
    let p = expand_tilde(p);
    let pb = PathBuf::from(&p);
    if pb.is_absolute() {
        pb
    } else {
        base.parent().map(|d| d.join(&pb)).unwrap_or(pb)
    }
}

fn parse_listen_port(listen: &str) -> Result<u16> {
    let port = listen
        .rsplit_once(':')
        .map(|(_, p)| p)
        .unwrap_or(listen)
        .trim();
    let n: u16 = port
        .parse()
        .with_context(|| format!("listen `{listen}` has no valid port"))?;
    Ok(n)
}

/// Flatten YAML args (bare strings and `[flag, value]` pairs) to a Vec<String>.
/// Non-scalar entries are dropped (they cannot be command-line args).
pub fn flatten_yaml_args(args: &[serde_yaml::Value]) -> Vec<String> {
    let mut out = Vec::new();
    for a in args {
        match a {
            serde_yaml::Value::Sequence(items) => {
                for it in items {
                    if let Some(s) = yaml_scalar_str(it) {
                        out.push(s);
                    }
                }
            }
            other => {
                if let Some(s) = yaml_scalar_str(other) {
                    out.push(s);
                }
            }
        }
    }
    out
}

fn yaml_scalar_str(v: &serde_yaml::Value) -> Option<String> {
    match v {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Parse `--host`/`--port` (space-separated or `=`-joined) from flattened args.
pub fn parse_host_port(args: &[String]) -> (String, u16) {
    let mut host = "127.0.0.1".to_string();
    let mut port = 1234u16;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(rest) = a.strip_prefix("--port=") {
            if let Ok(n) = rest.parse() {
                port = n;
            }
        } else if a == "--port" && i + 1 < args.len() {
            if let Ok(n) = args[i + 1].parse() {
                port = n;
                i += 1;
            }
        } else if let Some(rest) = a.strip_prefix("--host=") {
            host = rest.to_string();
        } else if (a == "--host" || a == "--listen") && i + 1 < args.len() {
            host = args[i + 1].clone();
            i += 1;
        }
        i += 1;
    }
    (host, port)
}

fn merge_json(base: Option<&serde_json::Value>, over: Option<&serde_json::Value>) -> Option<serde_json::Value> {
    match (base, over) {
        (None, None) => None,
        (Some(b), None) => Some(b.clone()),
        (None, Some(o)) => Some(o.clone()),
        (Some(serde_json::Value::Object(b)), Some(serde_json::Value::Object(o))) => {
            let mut out = b.clone();
            for (k, v) in o {
                let merged = merge_json(out.get(k), Some(v));
                out.insert(k.clone(), merged.unwrap_or_else(|| v.clone()));
            }
            Some(serde_json::Value::Object(out))
        }
        (_, Some(o)) => Some(o.clone()),
    }
}

