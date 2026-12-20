use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use notify::{Event, RecursiveMode, Watcher};
use tokio::sync::Mutex;

use crate::config::Config;
use crate::hub::Hub;
use crate::runtime::{Phase, Runtime};

const DEBOUNCE: Duration = Duration::from_millis(150);
const MAX_WAIT: Duration = Duration::from_millis(800);

pub fn spawn(rt: Arc<Runtime>, hub: Arc<Hub>, path: PathBuf) {
    let handle = match tokio::runtime::Handle::try_current() {
        Ok(h) => h,
        Err(_) => return,
    };
    let (tx, rx) = std::sync::mpsc::channel::<notify::Result<Event>>();
    let mut watcher = match notify::recommended_watcher(tx) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("aigw: config watcher unavailable: {e}");
            return;
        }
    };
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let file_name = path.file_name().map(|s| s.to_owned()).unwrap_or_default();
    if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
        eprintln!("aigw: cannot watch {}: {e}", dir.display());
        return;
    }
    eprintln!("aigw: watching {} for config changes", path.display());
    std::thread::spawn(move || {
        let _watcher = watcher;
        let last = Arc::new(std::sync::Mutex::new(Vec::new()));
        let gate = Arc::new(Mutex::new(()));
        loop {
            let mut hit = match rx.recv() {
                Ok(Ok(ev)) => relevant(&ev, &file_name),
                Ok(Err(e)) => {
                    eprintln!("aigw: config watcher error: {e}");
                    continue;
                }
                Err(_) => break,
            };
            if !hit {
                continue;
            }
            let started = Instant::now();
            while let Ok(Ok(ev)) = rx.recv_timeout(DEBOUNCE) {
                if relevant(&ev, &file_name) {
                    hit = true;
                }
                if started.elapsed() > MAX_WAIT {
                    break;
                }
            }
            if !hit {
                continue;
            }
            let (rt2, hub2, path2, last2, gate2) = (
                rt.clone(),
                hub.clone(),
                path.clone(),
                last.clone(),
                gate.clone(),
            );
            handle.spawn(async move {
                reload(rt2, hub2, path2, last2, gate2).await;
            });
        }
    });
}

fn relevant(ev: &Event, file_name: &std::ffi::OsStr) -> bool {
    ev.paths.iter().any(|p| p.file_name() == Some(file_name))
}

async fn reload(
    rt: Arc<Runtime>,
    hub: Arc<Hub>,
    path: PathBuf,
    last: Arc<std::sync::Mutex<Vec<u8>>>,
    gate: Arc<Mutex<()>>,
) {
    let _serial = gate.lock().await;
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("aigw: config reload — cannot read {}: {e}", path.display());
            return;
        }
    };
    if last.lock().map(|g| *g == bytes).unwrap_or(false) {
        return;
    }
    let new_cfg = match Config::load(&path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("aigw: config reload failed — keeping previous config: {e:#}");
            return;
        }
    };
    let old = rt.cfg.load_full();
    let new = Arc::new(new_cfg);
    if old.listen != new.listen {
        eprintln!(
            "aigw: config reload — `listen` changed ({} → {}); restart required to apply",
            old.listen, new.listen
        );
    }
    if old.ui_listen != new.ui_listen {
        eprintln!("aigw: config reload — `ui_listen` changed; restart required to apply");
    }
    if old.tls != new.tls {
        eprintln!("aigw: config reload — `tls` changed; restart required to apply");
    }
    let phases = rt.phases().await;
    for alias in old.local.keys() {
        if new.local.contains_key(alias) {
            continue;
        }
        if matches!(phases.get(alias), Some(Phase::Running | Phase::Starting)) {
            eprintln!("aigw: config reload — preset `{alias}` removed from config; stopping");
            if let Err(e) = rt.stop(alias).await {
                eprintln!("aigw: config reload — stop `{alias}` failed: {e}");
            }
        }
        rt.forget_preset(alias).await;
    }
    rt.sync_presets(&new).await;
    rt.cfg.store(new.clone());
    hub.cfg.store(new.clone());
    for (alias, p) in new.local.iter() {
        if old.local.get(alias).is_some_and(|oldp| *oldp != *p) {
            eprintln!(
                "aigw: config reload — preset `{alias}` changed; a running process keeps its current definition until restarted"
            );
        }
    }
    if let Ok(mut g) = last.lock() {
        *g = bytes;
    }
    hub.notify.notify_waiters();
    rt.notify.notify_waiters();
    eprintln!(
        "aigw: reloaded {} — {} local presets, {} remote providers, default_model={:?}",
        path.display(),
        new.local.len(),
        new.remote.len(),
        new.default_model
    );
}