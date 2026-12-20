//! Preset runtime manager (PLAN Phase 2): spawn / health-wait / stop
//! (TERM→KILL) / crash-restart monitor with backoff, per-preset lock + log
//! files, and adoption of presets that survived an aigw restart.
//!
//! Deliberate stops are never restarted. `EADDRINUSE` on spawn surfaces as a
//! swap-required signal (the Hub turns it into a gate-timed pending swap),
//! never as a crash.

use std::collections::HashMap;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use arc_swap::ArcSwap;
use serde_json::json;
use tokio::sync::{Mutex, Notify};

use crate::config::{Config, LocalPreset};

/// Crash-restart backoff ladder (seconds), indexed by consecutive failures.
pub const BACKOFF_SECS: [u64; 5] = [2, 5, 15, 30, 60];
/// A preset counts as stably-up after this uptime; the failure ladder resets.
pub const STABLE_UPTIME: Duration = Duration::from_secs(300);
/// Give up restarting after this many *consecutive* crash cycles.
pub const MAX_RESTARTS: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

impl Phase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Phase::Stopped => "stopped",
            Phase::Starting => "starting",
            Phase::Running => "running",
            Phase::Stopping => "stopping",
            Phase::Crashed => "crashed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PresetInfo {
    pub alias: String,
    pub phase: Phase,
    pub pid: Option<u32>,
    pub host: String,
    pub port: u16,
    pub enabled: bool,
    pub concurrency: usize,
    pub context_window: Option<u64>,
    pub server_process: Option<String>,
    pub uptime_secs: Option<u64>,
    pub last_error: Option<String>,
    pub restarts: u32,
    pub log: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SpawnOutcome {
    Running,
    Starting,
    WaitTimeout,
    Error(String),
}

struct PresetRec {
    phase: Phase,
    gen: u64,
    pid: Option<u32>,
    child: Option<Child>,
    stop_requested: bool,
    started_at: Option<Instant>,
    last_error: Option<String>,
    restarts: u32,
    failed_restarts: u32,
}

struct State {
    presets: HashMap<String, PresetRec>,
}

pub struct Runtime {
    pub cfg: ArcSwap<Config>,
    pub http: reqwest::Client,
    pub cache_dir: PathBuf,
    state: Mutex<State>,
    /// Woken on every phase change; the Hub scheduler watches this too so
    /// `Starting → Running` re-evaluates waiters without waiting for the tick.
    pub notify: Notify,
    arc: std::sync::Mutex<Option<Arc<Runtime>>>,
}

impl Runtime {
    pub fn new(cfg: Arc<Config>, cache_dir: PathBuf, http: reqwest::Client) -> Result<Runtime> {
        std::fs::create_dir_all(cache_dir.join("logs"))?;
        std::fs::create_dir_all(cache_dir.join("locks"))?;
        let mut presets = HashMap::new();
        for alias in cfg.local.keys() {
            presets.insert(
                alias.clone(),
                PresetRec {
                    phase: Phase::Stopped,
                    gen: 0,
                    pid: None,
                    child: None,
                    stop_requested: false,
                    started_at: None,
                    last_error: None,
                    restarts: 0,
                    failed_restarts: 0,
                },
            );
        }
        Ok(Runtime {
            cfg: ArcSwap::from(cfg),
            http,
            cache_dir,
            state: Mutex::new(State { presets }),
            notify: Notify::new(),
            arc: std::sync::Mutex::new(None),
        })
    }

    pub fn set_arc(&self, arc: Arc<Runtime>) {
        if let Ok(mut g) = self.arc.lock() {
            *g = Some(arc);
        }
    }

    fn rarc(&self) -> Option<Arc<Runtime>> {
        self.arc.lock().ok().and_then(|g| g.clone())
    }

    pub fn locks_dir(&self) -> PathBuf {
        self.cache_dir.join("locks")
    }

    pub fn log_path(&self, alias: &str) -> PathBuf {
        self.cache_dir.join("logs").join(format!("{alias}.log"))
    }

    pub fn preset(&self, alias: &str) -> Result<LocalPreset> {
        self.cfg
            .load_full()
            .local
            .get(alias)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("unknown preset `{alias}`"))
    }

    // ------------------------------------------------------------------
    // introspection
    // ------------------------------------------------------------------

    pub async fn snapshot(&self) -> Vec<PresetInfo> {
        let st = self.state.lock().await;
        let cfg = self.cfg.load_full();
        let mut out = Vec::new();
        for (alias, p) in cfg.local.iter() {
            let rec = st.presets.get(alias);
            out.push(PresetInfo {
                alias: alias.clone(),
                phase: rec.map(|r| r.phase).unwrap_or(Phase::Stopped),
                pid: rec.and_then(|r| r.pid),
                host: p.host.clone(),
                port: p.port,
                enabled: p.enabled,
                concurrency: p.concurrency,
                context_window: p.context_window,
                server_process: p.server_process.clone(),
                uptime_secs: rec
                    .and_then(|r| r.started_at)
                    .map(|t| t.elapsed().as_secs()),
                last_error: rec.and_then(|r| r.last_error.clone()),
                restarts: rec.map(|r| r.restarts).unwrap_or(0),
                log: self.log_path(alias).to_string_lossy().to_string(),
            });
        }
        out.sort_by(|a, b| a.alias.cmp(&b.alias));
        out
    }

    pub async fn phases(&self) -> HashMap<String, Phase> {
        let st = self.state.lock().await;
        st.presets.iter().map(|(a, r)| (a.clone(), r.phase)).collect()
    }

    pub async fn sync_presets(&self, cfg: &Config) {
        let mut st = self.state.lock().await;
        for alias in cfg.local.keys() {
            st.presets.entry(alias.clone()).or_insert_with(|| PresetRec {
                phase: Phase::Stopped,
                gen: 0,
                pid: None,
                child: None,
                stop_requested: false,
                started_at: None,
                last_error: None,
                restarts: 0,
                failed_restarts: 0,
            });
        }
    }

    pub async fn forget_preset(&self, alias: &str) {
        let mut st = self.state.lock().await;
        st.presets.remove(alias);
    }

    // ------------------------------------------------------------------
    // lifecycle
    // ------------------------------------------------------------------

    /// Start a preset: spawn + optional blocking health-wait. The Hub adds the
    /// port-blocker/pending-swap policy on top of this.
    pub async fn start(&self, alias: &str, block_secs: u64) -> Result<SpawnOutcome> {
        let p = self.preset(alias)?;
        if !p.enabled {
            return Ok(SpawnOutcome::Error(format!(
                "preset `{alias}` is disabled (enabled: false)"
            )));
        }
        {
            let st = self.state.lock().await;
            if let Some(rec) = st.presets.get(alias) {
                match rec.phase {
                    Phase::Running => return Ok(SpawnOutcome::Running),
                    Phase::Starting if block_secs == 0 => {
                        return Ok(SpawnOutcome::Starting)
                    }
                    Phase::Stopping => {
                        return Ok(SpawnOutcome::Error(format!(
                            "preset `{alias}` is stopping"
                        )))
                    }
                    _ => {}
                }
            }
        }
        // Pre-spawn failures (missing files, EADDRINUSE bind probe) come back
        // as an outcome, not a transport error, so the Hub can route
        // EADDRINUSE into the swap/orphan logic instead of mislabeling it.
        if let Err(e) = self.spawn_checked(&p) {
            return Ok(SpawnOutcome::Error(e.to_string()));
        }
        self.spawn_internal(alias, true).await?;
        if block_secs == 0 {
            return Ok(SpawnOutcome::Starting);
        }
        let deadline = Instant::now() + Duration::from_secs(block_secs);
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let (phase, err) = {
                let st = self.state.lock().await;
                match st.presets.get(alias) {
                    Some(rec) => (rec.phase, rec.last_error.clone()),
                    None => (Phase::Stopped, None),
                }
            };
            match phase {
                Phase::Running => return Ok(SpawnOutcome::Running),
                Phase::Crashed | Phase::Stopped => {
                    return Ok(SpawnOutcome::Error(err.unwrap_or_else(|| {
                        format!("preset `{alias}` did not come up")
                    })))
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return Ok(SpawnOutcome::WaitTimeout);
            }
        }
    }

    /// Stop a preset: TERM the process group, escalate to KILL after ~30 s,
    /// wait for it to be gone. Deliberate — the supervisor will not restart it.
    pub async fn stop(&self, alias: &str) -> Result<Phase> {
        self.preset(alias)?;
        {
            let mut st = self.state.lock().await;
            let rec = st
                .presets
                .get_mut(alias)
                .ok_or_else(|| anyhow::anyhow!("unknown preset `{alias}`"))?;
            match rec.phase {
                Phase::Stopped => return Ok(Phase::Stopped),
                Phase::Stopping => {}
                _ => {
                    rec.stop_requested = true;
                    rec.phase = Phase::Stopping;
                    if let Some(pid) = rec.pid {
                        kill_group(pid, libc::SIGTERM);
                    }
                }
            }
        }
        self.notify.notify_waiters();
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut killed = false;
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let gone = {
                let mut st = self.state.lock().await;
                let rec = match st.presets.get_mut(alias) {
                    Some(rec) => rec,
                    None => break,
                };
                let gone = match (&mut rec.child, rec.pid) {
                    (Some(child), _) => matches!(child.try_wait(), Ok(Some(_))),
                    (None, Some(pid)) => !pid_alive(pid),
                    (None, None) => true,
                };
                if gone {
                    rec.child = None;
                    rec.pid = None;
                    if rec.phase != Phase::Running {
                        rec.phase = Phase::Stopped;
                    }
                    rec.stop_requested = false;
                } else if !killed && Instant::now() + Duration::from_secs(10) >= deadline {
                    killed = true;
                    if let Some(pid) = rec.pid {
                        kill_group(pid, libc::SIGKILL);
                    }
                }
                gone
            };
            if gone || Instant::now() > deadline {
                break;
            }
        }
        let _ = std::fs::remove_file(self.locks_dir().join(format!("{alias}.json")));
        log_line(
            &self.log_path(alias),
            "=== stopped (deliberate — supervisor will not restart) ===",
        );
        self.notify.notify_waiters();
        let st = self.state.lock().await;
        Ok(st
            .presets
            .get(alias)
            .map(|r| r.phase)
            .unwrap_or(Phase::Stopped))
    }

    /// Spawn + attach a supervisor. `explicit` resets the consecutive-failure
    /// ladder (an operator/chat-initiated start is a fresh intent).
    async fn spawn_internal(&self, alias: &str, explicit: bool) -> Result<()> {
        let p = self.preset(alias)?;
        let argv = spawn_argv(&p)?;
        let log_path = self.log_path(alias);
        log_line(&log_path, &format!("=== spawn: {} ===", argv.join(" ")));
        let out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .with_context(|| format!("opening log {}", log_path.display()))?;
        let err_file = out.try_clone()?;
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err_file))
            .process_group(0);
        let child = cmd
            .spawn()
            .with_context(|| format!("spawning {} ({})", p.alias, argv[0]))?;
        let pid = child.id();
        let gen = {
            let mut st = self.state.lock().await;
            let rec = st
                .presets
                .get_mut(alias)
                .ok_or_else(|| anyhow::anyhow!("unknown preset `{alias}`"))?;
            rec.gen += 1;
            rec.phase = Phase::Starting;
            rec.pid = Some(pid);
            rec.child = Some(child);
            rec.stop_requested = false;
            rec.started_at = Some(Instant::now());
            rec.last_error = None;
            if explicit {
                rec.failed_restarts = 0;
            }
            rec.gen
        };
        self.write_lock(alias, pid);
        self.notify.notify_waiters();
        self.spawn_supervisor(alias, gen);
        Ok(())
    }

    /// Pre-spawn checks: required model files exist; the port is free (bind
    /// probe — a same-port preset or foreign process shows up as
    /// EADDRINUSE, which the Hub surfaces as swap-required, not a crash).
    fn spawn_checked(&self, p: &LocalPreset) -> Result<()> {
        let argv = spawn_argv(p)?;
        check_files_exist(&argv)?;
        let host = if p.host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            p.host.as_str()
        };
        match std::net::TcpListener::bind((host, p.port)) {
            Ok(l) => {
                drop(l);
                Ok(())
            }
            Err(e) if e.raw_os_error() == Some(libc::EADDRINUSE) => bail!(
                "port {} is already in use (EADDRINUSE) — swap-required, not a crash",
                p.port
            ),
            Err(e) => bail!("port probe on {}:{} failed: {}", p.host, p.port, e),
        }
    }

    // ------------------------------------------------------------------
    // adoption (presets survive an aigw restart)
    // ------------------------------------------------------------------

    /// Scan lock files; adopt live pids as Starting (the supervisor's
    /// health-wait flips them to Running — already-healthy probes pass at
    /// once). Stale locks are cleared.
    pub async fn adopt_init(&self) {
        let Ok(rd) = std::fs::read_dir(self.locks_dir()) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(alias) = name.strip_suffix(".json") else {
                continue;
            };
            let parsed = std::fs::read_to_string(e.path())
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
            let pid = parsed
                .as_ref()
                .and_then(|v| v.get("pid"))
                .and_then(|p| p.as_u64())
                .map(|p| p as u32);
            let Some(pid) = pid else {
                let _ = std::fs::remove_file(e.path());
                continue;
            };
            let known = self.cfg.load_full().local.contains_key(alias);
            if !known || !pid_alive(pid) {
                let _ = std::fs::remove_file(e.path());
                let mut st = self.state.lock().await;
                if let Some(rec) = st.presets.get_mut(alias) {
                    rec.phase = Phase::Stopped;
                    rec.pid = None;
                    rec.child = None;
                    rec.last_error = Some("stale lock at boot (pid not alive)".into());
                }
                continue;
            }
            let gen = {
                let mut st = self.state.lock().await;
                match st.presets.get_mut(alias) {
                    Some(rec) => {
                        rec.phase = Phase::Starting;
                        rec.pid = Some(pid);
                        rec.child = None;
                        rec.stop_requested = false;
                        rec.started_at = Some(Instant::now());
                        rec.last_error = None;
                        rec.gen
                    }
                    None => continue,
                }
            };
            self.write_lock(alias, pid);
            log_line(
                &self.log_path(alias),
                &format!("=== adopted pid {pid} (survived aigw restart) ==="),
            );
            self.spawn_supervisor(alias, gen);
        }
    }

    fn spawn_supervisor(&self, alias: &str, gen: u64) {
        let Some(rt) = self.rarc() else { return };
        let alias = alias.to_string();
        tokio::spawn(async move {
            supervisor_loop(rt, alias, gen).await;
        });
    }

    fn write_lock(&self, alias: &str, pid: u32) {
        if let Ok(p) = self.preset(alias) {
            let v = json!({
                "pid": pid, "alias": alias, "host": p.host, "port": p.port,
                "id": p.id, "started_at": chrono::Local::now().to_rfc3339(),
            });
            let _ = std::fs::write(self.locks_dir().join(format!("{alias}.json")), v.to_string());
        }
    }
}

async fn mark_running(rt: &Runtime, alias: &str, gen: u64) {
    let mut st = rt.state.lock().await;
    if let Some(rec) = st.presets.get_mut(alias) {
        if rec.gen == gen && rec.phase == Phase::Starting {
            rec.phase = Phase::Running;
        }
    }
}

async fn mark_crashed(rt: &Runtime, alias: &str, gen: u64, msg: &str) {
    let mut st = rt.state.lock().await;
    if let Some(rec) = st.presets.get_mut(alias) {
        if rec.gen == gen {
            rec.phase = Phase::Crashed;
            rec.last_error = Some(msg.to_string());
            rec.child = None;
            rec.pid = None;
        }
    }
}

// ---------------------------------------------------------------------------
// supervisor: health-wait → monitor → crash-restart with backoff
// ---------------------------------------------------------------------------

async fn supervisor_loop(rt: Arc<Runtime>, alias: String, gen: u64) {
    let Ok(preset) = rt.preset(&alias) else { return };

    // Phase A: health-wait (spawn/adopt already happened).
    let deadline = Instant::now() + Duration::from_secs(preset.health_timeout_secs.max(1));
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (phase, stop_requested, alive, pid) = {
            let mut st = rt.state.lock().await;
            match st.presets.get_mut(&alias) {
                Some(rec) if rec.gen == gen => {
                    let alive = match (&mut rec.child, rec.pid) {
                        (Some(child), _) => !matches!(child.try_wait(), Ok(Some(_))),
                        (None, Some(pid)) => pid_alive(pid),
                        (None, None) => false,
                    };
                    (rec.phase, rec.stop_requested, alive, rec.pid)
                }
                _ => (Phase::Stopped, true, false, None),
            }
        };
        if stop_requested || matches!(phase, Phase::Stopping | Phase::Stopped) {
            return;
        }
        if phase == Phase::Running {
            break;
        }
        if !alive {
            mark_crashed(&rt, &alias, gen, "exited during startup — see log").await;
            log_line(&rt.log_path(&alias), "=== died during startup ===");
            rt.notify.notify_waiters();
            return;
        }
        if health_probe(&rt.http, &preset.host, preset.port, &preset.health_path).await {
            mark_running(&rt, &alias, gen).await;
            log_line(&rt.log_path(&alias), "=== health OK — running ===");
            rt.notify.notify_waiters();
            break;
        }
        if Instant::now() >= deadline {
            mark_crashed(
                &rt,
                &alias,
                gen,
                &format!(
                    "health timeout after {} s — see log",
                    preset.health_timeout_secs
                ),
            )
            .await;
            if let Some(pid) = pid {
                kill_group(pid, libc::SIGTERM);
            }
            rt.notify.notify_waiters();
            return;
        }
    }

    // Phase B: monitor. Crash → restart with backoff (deliberate stops never
    // restart). The consecutive-failure ladder lives on the rec and survives
    // generations; it resets after a stable uptime.
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (exited, stop_requested, is_running) = {
            let mut st = rt.state.lock().await;
            match st.presets.get_mut(&alias) {
                Some(rec) if rec.gen == gen => {
                    let exit = match (&mut rec.child, rec.pid) {
                        (Some(child), _) => matches!(child.try_wait(), Ok(Some(_))),
                        (None, Some(pid)) => !pid_alive(pid),
                        (None, None) => true,
                    };
                    if exit {
                        rec.child = None;
                        rec.pid = None;
                    }
                    (exit, rec.stop_requested, rec.phase == Phase::Running)
                }
                _ => (false, true, false),
            }
        };
        if stop_requested || !is_running {
            return;
        }
        if !exited {
            continue;
        }
        let (delay, give_up) = {
            let mut st = rt.state.lock().await;
            match st.presets.get_mut(&alias) {
                Some(rec) if rec.gen == gen => {
                    let stable = rec
                        .started_at
                        .map(|t| t.elapsed() > STABLE_UPTIME)
                        .unwrap_or(false);
                    if stable {
                        rec.failed_restarts = 0;
                    }
                    rec.phase = Phase::Crashed;
                    rec.last_error = Some("process exited unexpectedly".into());
                    rec.restarts += 1;
                    rec.failed_restarts += 1;
                    let delay = BACKOFF_SECS
                        [(rec.failed_restarts - 1).min(BACKOFF_SECS.len() as u32 - 1) as usize];
                    (delay, rec.failed_restarts > MAX_RESTARTS)
                }
                _ => (BACKOFF_SECS[0], false),
            }
        };
        log_line(
            &rt.log_path(&alias),
            &format!("=== crashed — restarting in {delay}s ==="),
        );
        rt.notify.notify_waiters();
        if give_up {
            log_line(
                &rt.log_path(&alias),
                &format!(
                    "=== {MAX_RESTARTS} consecutive crashes — giving up; operator action required ==="
                ),
            );
            return;
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
        // spawn_internal attaches the new supervisor (new gen) and returns;
        // this supervisor is superseded and simply exits.
        if let Err(e) = rt.spawn_internal(&alias, false).await {
            log_line(
                &rt.log_path(&alias),
                &format!("=== restart failed: {e} ==="),
            );
        }
        return;
    }
}

// ---------------------------------------------------------------------------
// spawn plumbing (mirrors inference.mjs buildServerArgv, with per-preset id)
// ---------------------------------------------------------------------------

pub fn spawn_argv(p: &LocalPreset) -> Result<Vec<String>> {
    let mut argv = Vec::new();
    if let (Some(bin), Some(art)) = (&p.server_bin, &p.artifact) {
        // non-llama backend: <bin> <artifact> --model-id <id> + args
        argv.push(bin.clone());
        argv.push(art.clone());
        argv.push("--model-id".into());
        argv.push(p.id.clone());
    } else if let Some(m) = &p.model {
        // stock llama-server or a compatible fork: <bin> --alias <id> -m <model> …
        let bin = p.server_bin.clone().unwrap_or_else(|| "llama-server".into());
        argv.push(bin);
        argv.push("--alias".into());
        argv.push(p.id.clone());
        argv.push("-m".into());
        argv.push(m.clone());
        if let Some(mm) = &p.mmproj {
            argv.push("--mmproj".into());
            argv.push(mm.clone());
        }
        if let Some(d) = &p.draft {
            argv.push("-md".into());
            argv.push(d.clone());
        }
    } else {
        bail!(
            "preset `{}` must define `model` or `server_bin` + `artifact`",
            p.alias
        );
    }
    argv.extend(p.args.iter().cloned());
    Ok(argv)
}

fn check_files_exist(argv: &[String]) -> Result<()> {
    const FILE_FLAGS: &[&str] = &["-m", "--mmproj", "-md"];
    let mut i = 0;
    while i + 1 < argv.len() {
        if FILE_FLAGS.contains(&argv[i].as_str()) && !Path::new(&argv[i + 1]).exists() {
            bail!("file not found for {}: {}", argv[i], argv[i + 1]);
        }
        i += 1;
    }
    Ok(())
}

pub fn log_line(path: &Path, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            f,
            "[{}] {line}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        );
    }
}

pub fn pid_alive(pid: u32) -> bool {
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn kill_group(pid: u32, sig: libc::c_int) {
    unsafe {
        libc::kill(-(pid as libc::pid_t), sig);
    }
}

async fn health_probe(http: &reqwest::Client, host: &str, port: u16, path: &str) -> bool {
    let host = if host == "0.0.0.0" { "127.0.0.1" } else { host };
    let url = format!("http://{host}:{port}{path}");
    match tokio::time::timeout(Duration::from_secs(3), http.get(&url).send()).await {
        Ok(Ok(resp)) => resp.status().is_success(),
        _ => false,
    }
}

pub fn tail_lines(path: &Path, n: usize) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let mut pos = file.metadata()?.len();
    const CHUNK: u64 = 16 * 1024;
    const MAX_READ: usize = 4 * 1024 * 1024;
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut read = 0usize;
    let mut newlines = 0usize;
    while pos > 0 && read < MAX_READ && newlines <= n {
        let step = CHUNK.min(pos);
        pos -= step;
        file.seek(SeekFrom::Start(pos))?;
        let mut chunk = vec![0u8; step as usize];
        file.read_exact(&mut chunk)?;
        read += chunk.len();
        newlines += chunk.iter().filter(|b| **b == b'\n').count();
        chunks.push(chunk);
    }
    chunks.reverse();
    let buf: Vec<u8> = chunks.concat();
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(n);
    Ok(lines[start..].join("\n"))
}
