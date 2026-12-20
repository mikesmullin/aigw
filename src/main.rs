//! aigw — OpenAI-compatible gateway + local (model+runtime) preset manager.
//!
//! Entry points:
//!   aigw run    serve (config: $AIGW_CONFIG_PATH or ~/.config/aigw/config.yaml)

mod config;
mod err;
mod hub;
mod metrics;
mod runtime;
mod server;
mod upstream;
mod ui_metrics;
mod ui_proxy;
mod watch;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        None | Some("run") => run(),
        Some("--help") | Some("-h") | Some("help") => {
            usage();
            Ok(())
        }
        Some(other) => {
            eprintln!("aigw: unknown command `{other}`\n");
            usage();
            std::process::exit(2);
        }
    }
}

fn usage() {
    eprintln!("aigw — OpenAI-compatible gateway + local preset runtime");
    eprintln!();
    eprintln!("usage:");
    eprintln!(
        "  aigw run            serve ($AIGW_CONFIG_PATH or ~/.config/aigw/config.yaml)"
    );
}

/// .env discovery: $AIGW_ENV_FILE, then CWD/.env, then repo-root .env
/// relative to the executable (target/<profile>/../..).
fn dotenv_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("AIGW_ENV_FILE") {
        if !p.trim().is_empty() {
            out.push(PathBuf::from(p.trim()));
        }
    }
    out.push(PathBuf::from(".env"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("../../.env"));
            out.push(dir.join("../.env"));
        }
    }
    out
}

/// Load the first existing .env; process env always wins (bun mergeEnv parity).
fn load_dotenv() {
    for p in dotenv_candidates() {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            if k.is_empty() || std::env::var(k).is_ok() {
                continue;
            }
            let mut v = v.trim().to_string();
            if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
                || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2)
            {
                v = v[1..v.len() - 1].to_string();
            }
            std::env::set_var(k, v);
        }
        return; // first existing file wins
    }
}

fn home_join(rel: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(rel)
}

fn run() -> Result<()> {
    load_dotenv();
    let config_path = std::env::var("AIGW_CONFIG_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| config::Config::default_path());
    let cfg = config::Config::load(&config_path)
        .with_context(|| format!("loading {}", config_path.display()))?;
    for w in &cfg.warnings {
        eprintln!("warning: {w}");
    }
    let cache_dir = std::env::var("AIGW_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home_join(".cache/aigw"));
    let http = reqwest::Client::builder()
        .pool_idle_timeout(None)
        .build()
        .context("building http client")?;
    let rt = Arc::new(
        runtime::Runtime::new(Arc::new(cfg), cache_dir, http).context("runtime init")?,
    );
    rt.set_arc(rt.clone());
    let hub = Arc::new(hub::Hub::new(rt.clone()));
    hub.set_arc(hub.clone());

    let hub_cfg = hub.cfg.load_full();
    eprintln!(
        "aigw: config {} — {} local presets, {} remote providers, default_model={:?}",
        hub_cfg.path.display(),
        hub_cfg.local.len(),
        hub_cfg.remote.len(),
        hub_cfg.default_model
    );

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("tokio runtime")?;
    ui_proxy::start();
    tokio_rt.block_on(async move {
        watch::spawn(rt.clone(), hub.clone(), config_path.clone());
        let h = hub.clone();
        tokio::spawn(async move { h.scheduler_loop().await });
        let h = hub.clone();
        tokio::spawn(async move { h.pending_swap_loop().await });
        let h = hub.clone();
        tokio::spawn(async move { h.sweeper_loop().await });
        hub.runtime().adopt_init().await;
        hub.write_state_file().await;
        server::serve(hub).await
    })
}
