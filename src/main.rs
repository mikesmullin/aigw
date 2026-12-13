//! aigw — OpenAI-compatible gateway + local (model+runtime) preset manager.
//!
//! Entry points:
//!   aigw run    serve (config: $AIGW_CONFIG_PATH or ~/.config/aigw/config.yaml)
//!   aigw seed   merge ~/.config/inference + ~/.config/agl into the aigw config

mod config;
mod err;
mod hub;
mod metrics;
mod runtime;
mod seed;
mod server;
mod upstream;
mod ui_metrics;
mod ui_proxy;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        None | Some("run") => run(),
        Some("seed") => seed_main(&args[2..]),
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
    eprintln!("  aigw seed [opts]     merge inference+agl configs into the aigw config");
    eprintln!(
        "      --inference PATH   --agl PATH   --env PATH   --out PATH   --dry-run   --force"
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

    eprintln!(
        "aigw: config {} — {} local presets, {} remote providers, default_model={:?}",
        hub.cfg.path.display(),
        hub.cfg.local.len(),
        hub.cfg.remote.len(),
        hub.cfg.default_model
    );

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("tokio runtime")?;
    ui_proxy::start();
    tokio_rt.block_on(async move {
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

fn arg_value(args: &[String], i: usize, flag: &str) -> Result<PathBuf> {
    args
        .get(i + 1)
        .filter(|s| !s.starts_with("--"))
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("{flag} requires a value"))
}

fn seed_main(args: &[String]) -> Result<()> {
    let mut opts = seed::SeedOpts::default();
    let mut env_explicit = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--inference" => {
                opts.inference = arg_value(args, i, "--inference")?;
                i += 2;
            }
            "--agl" => {
                opts.agl = arg_value(args, i, "--agl")?;
                i += 2;
            }
            "--env" => {
                opts.env = arg_value(args, i, "--env")?;
                env_explicit = true;
                i += 2;
            }
            "--out" => {
                opts.out = arg_value(args, i, "--out")?;
                i += 2;
            }
            "--dry-run" => {
                opts.dry_run = true;
                i += 1;
            }
            "--force" => {
                opts.force = true;
                i += 1;
            }
            other => anyhow::bail!("unknown seed option `{other}`"),
        }
    }
    if !env_explicit && !opts.env.is_file() {
        for p in dotenv_candidates() {
            if p.is_file() {
                opts.env = p;
                break;
            }
        }
    }
    seed::run(&opts)
}