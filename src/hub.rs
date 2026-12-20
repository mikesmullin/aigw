//! Central scheduling state: the request queue (per-model concurrency,
//! preference resolution + fallback, implicit turn affinity, same-model
//! batching), finish_reason tracking, the retention gate, and
//! gate-timed preset swaps.
//!
//! PLAN references: Phase 3 (scheduling core), Q2-b (60 s quiet from last
//! activity), Q5 (aigw-encapsulated scheduling;
//! implicit turn affinity), Phase 3.15 (gate-timed admin swaps).
//!
//! Preset process lifecycle lives in `crate::runtime`; this module owns the
//! queue/gate side and the retention policy that ties the two together.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use arc_swap::ArcSwap;
use serde_json::json;
use tokio::sync::{oneshot, Mutex, Notify};

use crate::config::Config;
use crate::runtime::{Phase, Runtime, SpawnOutcome};

fn process_uptime_secs() -> Option<u64> {
    let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
    let uptime: f64 = uptime.split_whitespace().next()?.parse().ok()?;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let after = &stat[stat.rfind(')')? + 1..];
    let ticks: f64 = after.split_whitespace().nth(19)?.parse().ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let hz = if hz > 0 { hz as f64 } else { 100.0 };
    Some((uptime - ticks / hz).max(0.0) as u64)
}

/// Safety expiry for chat turn records that never got an `end` notification.
pub const TURN_EXPIRY: Duration = Duration::from_secs(1800);
/// Finished pending-swap ops are pruned after this long.
const PENDING_PRUNE: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone)]
pub struct GrantFail {
    pub status: u16,
    pub code: String,
    pub message: String,
}

pub enum Grant {
    /// Granted slot: holds the model reference (`local:<alias>` /
    /// `<provider>:<alias>`) and releases its in-flight slot on drop.
    Granted(Granted),
    Failed(GrantFail),
}

/// One granted in-flight slot. Dropping it returns the slot to the model, so
/// every exit from a forwarded request releases — early return, error, panic,
/// or a handler future dropped when the client goes away.
///
/// The slot lives in `Inner::live` under its id and is released by *removal*
/// from that map, so a release is idempotent: whichever of the three events
/// arrives first wins, and the rest are no-ops.
///   - the ticket drops (request finished, errored, or its handler was dropped)
///   - the preset is lost (stopped, crashed, swapped out) — `forget_preset`
///   - the client says it aborted the turn (`/admin/abort`) — `abort_session`
pub struct Granted {
    hub: Option<Arc<Hub>>,
    pub reference: String,
    id: u64,
}

impl Granted {
    fn new(hub: Option<Arc<Hub>>, reference: String, id: u64) -> Self {
        Granted { hub, reference, id }
    }
}

impl Drop for Granted {
    fn drop(&mut self) {
        let Some(hub) = self.hub.clone() else { return };
        let id = self.id;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move { hub.release(id).await });
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewWaiter {
    /// Ordered preference chain of normalized references.
    pub prefs: Vec<String>,
    pub session: Option<String>,
    pub turn: Option<String>,
}

#[derive(Debug, Clone)]
pub enum HubStart {
    Running,
    Starting,
    PendingSwap { id: u64, blockers: Vec<String> },
    WaitTimeout,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingStatus {
    Pending,
    Executing,
    Done,
    Failed,
}

struct PendingOp {
    id: u64,
    target: String,
    blockers: Vec<String>,
    requested: Instant,
    status: PendingStatus,
    note: Option<String>,
}

struct Waiter {
    id: u64,
    prefs: Vec<String>,
    session: Option<String>,
    turn: Option<String>,
    enqueued: Instant,
    tx: oneshot::Sender<Grant>,
}

struct Session {
    in_flight: usize,
    last_ref: Option<String>,
    last_finish: Option<String>,
    last_activity: Instant,
}

impl Session {
    /// Q2-b: active while in-flight, or while its last completion was recent
    /// and non-terminal (`stop`/`error` release it; quiet ≥ quiet_timeout does).
    fn active(&self, quiet_secs: u64) -> bool {
        if self.in_flight > 0 {
            return true;
        }
        let recent = self.last_activity.elapsed().as_secs() < quiet_secs;
        let terminal = matches!(self.last_finish.as_deref(), Some("stop") | Some("error"));
        recent && !terminal
    }
}

struct LiveSlot {
    reference: String,
    session: Option<String>,
    turn: Option<String>,
}

struct TurnRec {
    session: String,
    turn: String,
    models: Vec<String>,
    started: Instant,
    updated: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Servable,
    Eventual,
    Unavailable,
    Disabled,
    Unknown,
}

struct Inner {
    seq: u64,
    pending: VecDeque<PendingOp>,
    in_flight: HashMap<String, usize>,
    /// Every live granted slot, by ticket id (see `Granted`).
    live: HashMap<u64, LiveSlot>,
    /// Preset phases as of the last grant pass (lost-preset detection).
    last_phases: HashMap<String, Phase>,
    waiters: VecDeque<Waiter>,
    /// turn -> (granted reference, last grant time)
    affinity: HashMap<String, (String, Instant)>,
    sessions: HashMap<String, Session>,
    /// raw turn id -> record (turn ids are globally unique — chat sends uuids)
    turns: HashMap<String, TurnRec>,
}

pub struct Hub {
    pub cfg: ArcSwap<Config>,
    rt: Arc<Runtime>,
    cache_dir: PathBuf,
    created: Instant,
    inner: Mutex<Inner>,
    pub notify: Notify,
    arc: std::sync::Mutex<Option<Arc<Hub>>>,
}

impl Hub {
    pub fn new(rt: Arc<Runtime>) -> Hub {
        let cache_dir = rt.cache_dir.clone();
        Hub {
            cfg: ArcSwap::from(rt.cfg.load_full()),
            rt,
            cache_dir,
            created: Instant::now(),
            inner: Mutex::new(Inner {
                seq: 0,
                pending: VecDeque::new(),
                in_flight: HashMap::new(),
                live: HashMap::new(),
                last_phases: HashMap::new(),
                waiters: VecDeque::new(),
                affinity: HashMap::new(),
                sessions: HashMap::new(),
                turns: HashMap::new(),
            }),
            notify: Notify::new(),
            arc: std::sync::Mutex::new(None),
        }
    }

    pub fn set_arc(&self, arc: Arc<Hub>) {
        if let Ok(mut g) = self.arc.lock() {
            *g = Some(arc);
        }
    }

    fn arc(&self) -> Option<Arc<Hub>> {
        self.arc.lock().ok().and_then(|g| g.clone())
    }

    pub fn runtime(&self) -> &Arc<Runtime> {
        &self.rt
    }

    pub fn preset_aliases(&self) -> Vec<String> {
        let cfg = self.cfg.load_full();
        cfg.local.keys().cloned().collect()
    }

    pub fn http(&self) -> reqwest::Client {
        self.rt.http.clone()
    }

    // ------------------------------------------------------------------
    // preset start/stop (lifecycle policy lives here; mechanism in runtime)
    // ------------------------------------------------------------------

    /// Chat/admin entry point: start a preset, or — when its port is held by a
    /// running preset — register a gate-timed pending swap (Q1-B: chat
    /// initiates, aigw times the swap behind the retention gate).
    /// Presets that must be evicted before `alias` may start: same-port
    /// running holders (the VRAM-exclusivity convention), plus — when the
    /// target is `exclusive` — every other running preset, and — when any
    /// *other* running preset is `exclusive` — that preset.
    fn blockers_for(&self, alias: &str, phases: &HashMap<String, Phase>) -> Vec<String> {
        let cfg = self.cfg.load_full();
        let Some(p) = cfg.local.get(alias) else {
            return Vec::new();
        };
        let mut blockers: Vec<String> = Vec::new();
        // Same-port holders come from the runtime (live phases); the rest
        // from the config + phase map.
        for (other, phase) in phases {
            if other == alias
                || !matches!(phase, Phase::Running | Phase::Starting)
            {
                continue;
            }
            let other_exclusive = cfg
                .local
                .get(other)
                .map(|o| o.exclusive)
                .unwrap_or(false);
            let same_port = cfg
                .local
                .get(other)
                .map(|o| o.port == p.port)
                .unwrap_or(false);
            if same_port || p.exclusive || other_exclusive {
                blockers.push(other.clone());
            }
        }
        blockers.sort();
        blockers
    }

    pub async fn start_preset(&self, alias: &str, block_secs: u64) -> Result<HubStart> {
        let cfg = self.cfg.load_full();
        if !cfg.local.contains_key(alias) {
            return Err(anyhow::anyhow!("unknown preset `{alias}`"));
        }
        let phases = self.rt.phases().await;
        let blockers = self.blockers_for(alias, &phases);
        if !blockers.is_empty() {
            let id = self.register_pending(alias, blockers.clone()).await;
            return Ok(HubStart::PendingSwap { id, blockers });
        }
        match self.rt.start(alias, block_secs).await? {
            SpawnOutcome::Running => Ok(HubStart::Running),
            SpawnOutcome::Starting => Ok(HubStart::Starting),
            SpawnOutcome::WaitTimeout => Ok(HubStart::WaitTimeout),
            SpawnOutcome::Error(e) if e.contains("EADDRINUSE") => {
                // Lost a start race (or a foreign occupant): recompute once.
                // A fresh blocker set becomes a pending swap; a truly
                // unmanaged port gets a clear error instead of a
                // retry-loop or a misleading swap signal.
                let phases = self.rt.phases().await;
                let blockers = self.blockers_for(alias, &phases);
                if blockers.is_empty() {
                    let port = cfg.local.get(alias).map(|p| p.port).unwrap_or(0);
                    Ok(HubStart::Error(format!(
                        "port {port} is held by a process aigw does not manage \
                         (stale preset process?) — free it and retry"
                    )))
                } else {
                    let id = self.register_pending(alias, blockers.clone()).await;
                    Ok(HubStart::PendingSwap { id, blockers })
                }
            }
            SpawnOutcome::Error(e) => Ok(HubStart::Error(e)),
        }
    }

    async fn register_pending(&self, alias: &str, blockers: Vec<String>) -> u64 {
        let id = {
            let mut inner = self.inner.lock().await;
            if let Some(op) = inner.pending.iter().find(|op| op.target == alias && matches!(op.status, PendingStatus::Pending | PendingStatus::Executing)) {
                return op.id;
            }
            inner.seq += 1;
            let id = inner.seq;
            inner.pending.push_back(PendingOp {
                id,
                target: alias.to_string(),
                blockers,
                requested: Instant::now(),
                status: PendingStatus::Pending,
                note: None,
            });
            id
        };
        self.write_state_file().await;
        id
    }

    pub async fn stop_preset(&self, alias: &str) -> Result<Phase> {
        self.rt.stop(alias).await
    }

    // ------------------------------------------------------------------
    // queue
    // ------------------------------------------------------------------

    /// Enqueue a request and await its grant. The grant pass runs on notify +
    /// a 100 ms tick and fails waiters past `queue.max_wait_secs` (504), so
    /// this always terminates. If the handler future is dropped (client
    /// gone), the waiter is removed.
    pub async fn wait_for_grant(&self, w: NewWaiter) -> Grant {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut inner = self.inner.lock().await;
            inner.seq += 1;
            let id = inner.seq;
            inner.waiters.push_back(Waiter {
                id,
                prefs: w.prefs,
                session: w.session,
                turn: w.turn,
                enqueued: Instant::now(),
                tx,
            });
            id
        };
        self.notify.notify_waiters();

        struct Cancel {
            hub: Option<Arc<Hub>>,
            id: u64,
            done: std::cell::Cell<bool>,
        }
        impl Drop for Cancel {
            fn drop(&mut self) {
                if self.done.get() {
                    return;
                }
                let Some(hub) = self.hub.clone() else { return };
                let id = self.id;
                tokio::spawn(async move {
                    let mut inner = hub.inner.lock().await;
                    if let Some(pos) = inner.waiters.iter().position(|w| w.id == id) {
                        inner.waiters.remove(pos);
                    }
                });
            }
        }
        let cancel = Cancel {
            hub: self.arc(),
            id,
            done: std::cell::Cell::new(false),
        };

        let grant = rx.await.unwrap_or_else(|_| Grant::Failed(GrantFail {
            status: 500,
            code: "gateway".into(),
            message: "grant channel closed".into(),
        }));
        cancel.done.set(true);
        drop(cancel);
        grant
    }

    /// One grant pass. Returns true when state changed (caller persists).
    fn grant_pass(&self, inner: &mut Inner, phases: &HashMap<String, Phase>) -> bool {
        let cfg = self.cfg.load_full();
        let max_wait = Duration::from_secs(cfg.queue.max_wait_secs);
        let mut notified = false;
        let mut i = 0;
        while i < inner.waiters.len() {
            // expiry (backstop for clients that vanished without disconnect
            // detection firing)
            if inner.waiters[i].enqueued.elapsed() > max_wait {
                let w = inner.waiters.remove(i).unwrap();
                let _ = w.tx.send(Grant::Failed(GrantFail {
                    status: 504,
                    code: "queue_timeout".into(),
                    message: format!("no servable model within {} s", max_wait.as_secs()),
                }));
                notified = true;
                continue;
            }
            // Candidates: turn affinity first (sticky while servable/eventual);
            // fall back to the preference chain when the granted model is gone.
            let (prefs, turn) = {
                let w = &inner.waiters[i];
                (w.prefs.clone(), w.turn.clone())
            };
            let mut cands: Vec<String> = Vec::new();
            if let Some(turn) = &turn {
                if let Some((aref, _)) = inner.affinity.get(turn) {
                    if prefs.contains(aref) {
                        match self.classify(aref, inner, phases) {
                            Class::Servable | Class::Eventual => cands.push(aref.clone()),
                            _ => {}
                        }
                    }
                }
            }
            if cands.is_empty() {
                cands = prefs.clone();
            }
            let mut servable: Option<String> = None;
            let mut eventual = false;
            let mut missing: Vec<String> = Vec::new();
            let mut saw_disabled = false;
            for c in &cands {
                match self.classify(c, inner, phases) {
                    Class::Servable => {
                        servable = Some(c.clone());
                        break;
                    }
                    Class::Eventual => eventual = true,
                    Class::Unavailable => missing.push(c.clone()),
                    Class::Disabled => saw_disabled = true,
                    Class::Unknown => {}
                }
            }
            if let Some(r) = servable {
                let w = inner.waiters.remove(i).unwrap();
                // Send first; account only on success (a dead receiver must
                // not leak a slot, so a failed send hands the ticket back
                // before it was ever registered).
                inner.seq += 1;
                let id = inner.seq;
                let slot = Granted::new(self.arc(), r.clone(), id);
                match w.tx.send(Grant::Granted(slot)) {
                    Ok(()) => {
                        inner.live.insert(
                            id,
                            LiveSlot {
                                reference: r.clone(),
                                session: w.session.clone(),
                                turn: w.turn.clone(),
                            },
                        );
                        *inner.in_flight.entry(r.clone()).or_default() += 1;
                        if let Some(turn) = &w.turn {
                            inner
                                .affinity
                                .insert(turn.clone(), (r.clone(), Instant::now()));
                        }
                        if let Some(sess) = &w.session {
                            let s = inner
                                .sessions
                                .entry(sess.clone())
                                .or_insert_with(|| Session {
                                    in_flight: 0,
                                    last_ref: None,
                                    last_finish: None,
                                    last_activity: Instant::now(),
                                });
                            s.in_flight += 1;
                            s.last_ref = Some(r.clone());
                            s.last_activity = Instant::now();
                        }
                        notified = true;
                    }
                    Err(_) => {}
                }
                continue; // next waiter shifted into slot i
            }
            if eventual {
                i += 1;
                continue;
            }
            // No hope: fail the waiter.
            let w = inner.waiters.remove(i).unwrap();
            let fail = if !missing.is_empty() {
                GrantFail {
                    status: 503,
                    code: "preset_not_running".into(),
                    message: format!(
                        "no servable model — not running: {}",
                        missing.join(", ")
                    ),
                }
            } else if saw_disabled {
                GrantFail {
                    status: 400,
                    code: "model_disabled".into(),
                    message: "requested models are disabled (enabled: false)".into(),
                }
            } else {
                GrantFail {
                    status: 400,
                    code: "unknown_model".into(),
                    message: format!(
                        "requested models could not be resolved: {}",
                        prefs.join(", ")
                    ),
                }
            };
            let _ = w.tx.send(Grant::Failed(fail));
            notified = true;
        }
        notified
    }

    fn classify(
        &self,
        reference: &str,
        inner: &Inner,
        phases: &HashMap<String, Phase>,
    ) -> Class {
        let cfg = self.cfg.load_full();
        if let Some(alias) = reference.strip_prefix("local:") {
            let Some(p) = cfg.local.get(alias) else {
                return Class::Unknown;
            };
            if !p.enabled {
                return Class::Disabled;
            }
            if inner.pending.iter().any(|op| op.status == PendingStatus::Executing && op.blockers.iter().any(|b| b == alias)) {
                return Class::Eventual;
            }
            return match phases.get(alias).copied() {
                Some(Phase::Running) => {
                    if inner.in_flight.get(reference).copied().unwrap_or(0) < p.concurrency.max(1)
                    {
                        Class::Servable
                    } else {
                        Class::Eventual
                    }
                }
                Some(Phase::Starting | Phase::Stopping) => Class::Eventual,
                _ if inner.pending.iter().any(|op| op.target == alias && matches!(op.status, PendingStatus::Pending | PendingStatus::Executing))
                    || !self.blockers_for(alias, phases).is_empty() => Class::Eventual,
                _ => Class::Unavailable,
            };
        }
        if let Some((provider, alias)) = reference.split_once(':') {
            if let Some(pv) = cfg.remote.get(provider) {
                if let Some(m) = pv.models.get(alias) {
                    if !m.enabled {
                        return Class::Disabled;
                    }
                    let limit = m.concurrency.max(1);
                    return if inner.in_flight.get(reference).copied().unwrap_or(0) < limit {
                        Class::Servable
                    } else {
                        Class::Eventual
                    };
                }
            }
        }
        Class::Unknown
    }

    /// Background grant loop: notify-driven + 100 ms tick.
    pub async fn scheduler_loop(&self) {
        loop {
            tokio::select! {
                _ = self.notify.notified() => {}
                _ = self.rt.notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
            let phases = self.rt.phases().await;
            let cfg = self.cfg.load_full();
            let target = {
                let inner = self.inner.lock().await;
                if inner.pending.iter().any(|op| matches!(op.status, PendingStatus::Pending | PendingStatus::Executing)) {
                    None
                } else {
                    inner.waiters.iter()
                        .find(|w| !w.prefs.iter().any(|r| self.classify(r, &inner, &phases) == Class::Servable))
                        .and_then(|w| w.prefs.iter().filter_map(|r| r.strip_prefix("local:"))
                            .find(|alias| cfg.local.get(*alias).is_some_and(|p| p.enabled)
                                && !matches!(phases.get(*alias), Some(Phase::Running | Phase::Starting | Phase::Stopping)))
                            .map(str::to_string))
                }
            };
            if let Some(target) = target {
                let _ = self.start_preset(&target, 0).await;
            }
            let phases = self.rt.phases().await;
            let changed = {
                let mut inner = self.inner.lock().await;
                let forgot = self.forget_lost_presets(&mut inner, &phases);
                forgot | self.grant_pass(&mut inner, &phases)
            };
            if changed {
                self.write_state_file().await;
            }
        }
    }

    // ------------------------------------------------------------------
    // finish tracking + turns
    // ------------------------------------------------------------------

    /// Record a forwarded request's completion. `finish` = captured
    /// `finish_reason` (`stop`/`tool_calls`/`error`/…), or `None` for
    /// non-chat endpoints (systemone, embeddings, ocr/vision passthrough).
    ///
    /// The in-flight slot itself is held by the `Granted` ticket handed out at
    /// grant time and released when it drops — never here, so a request whose
    /// handler was dropped or whose exit path skipped this call still returns
    /// its slot.
    pub async fn record_finish(
        &self,
        session: Option<&str>,
        turn: Option<&str>,
        reference: &str,
        finish: Option<&str>,
    ) {
        {
            let mut inner = self.inner.lock().await;
            let _ = reference;
            if let Some(sess) = session.and_then(|s| inner.sessions.get_mut(s)) {
                sess.last_finish = finish.map(|f| f.to_string());
                sess.last_activity = Instant::now();
            }
            if let Some(turn) = turn {
                if matches!(finish, Some("stop") | Some("error")) {
                    inner.affinity.remove(turn);
                }
                if let Some(t) = inner.turns.get_mut(turn) {
                    t.updated = Instant::now();
                }
            }
        }
        self.notify.notify_waiters();
    }

    /// Return a granted slot. Removal from `live` is the release, so this is
    /// idempotent: a slot already dropped with its preset, or already released
    /// by an abort, is simply not there.
    async fn release(&self, id: u64) {
        {
            let mut inner = self.inner.lock().await;
            let Some(slot) = inner.live.remove(&id) else { return };
            Self::uncount(&mut inner, &slot);
        }
        self.notify.notify_waiters();
    }

    fn uncount(inner: &mut Inner, slot: &LiveSlot) {
        if let Some(n) = inner.in_flight.get_mut(&slot.reference) {
            *n = n.saturating_sub(1);
        }
        if let Some(sess) = slot.session.as_deref().and_then(|s| inner.sessions.get_mut(s)) {
            sess.in_flight = sess.in_flight.saturating_sub(1);
        }
    }

    /// The client says it aborted this session's work (Composer Stop). Release
    /// every slot still attributed to it — the counter otherwise stays taken
    /// until aigw next writes to a client that is no longer reading.
    pub async fn abort_session(&self, session: &str, turn: Option<&str>) -> usize {
        let released = {
            let mut inner = self.inner.lock().await;
            let ids: Vec<u64> = inner
                .live
                .iter()
                .filter(|(_, s)| {
                    s.session.as_deref() == Some(session)
                        && turn.map(|t| s.turn.as_deref() == Some(t)).unwrap_or(true)
                })
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                if let Some(slot) = inner.live.remove(id) {
                    Self::uncount(&mut inner, &slot);
                }
            }
            ids.len()
        };
        if released > 0 {
            self.notify.notify_waiters();
        }
        released
    }

    /// A preset left `Running`: everything granted against it died with it, so
    /// clear its count, drop the tickets, and drop the evidence that would
    /// otherwise keep it looking busy (turn affinity, session activity).
    /// Returns true when something was released.
    fn forget_preset(&self, inner: &mut Inner, alias: &str) -> bool {
        let reference = format!("local:{alias}");
        let released = inner.in_flight.remove(&reference).unwrap_or(0);
        let ids: Vec<u64> = inner
            .live
            .iter()
            .filter(|(_, s)| s.reference == reference)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            inner.live.remove(&id);
        }
        inner.affinity.retain(|_, (r, _)| r != &reference);
        for s in inner
            .sessions
            .values_mut()
            .filter(|s| s.last_ref.as_deref() == Some(reference.as_str()))
        {
            s.in_flight = 0;
            s.last_finish = Some("error".into());
            s.last_activity = Instant::now();
        }
        released > 0
    }

    /// Compare this pass's phases with the previous one and forget every preset
    /// that stopped, crashed, or was swapped out since. Catches the toolbar
    /// Stop/Start, a Composer stop that takes the model down, a crash, and a
    /// gate-timed swap — one path, no per-caller wiring.
    fn forget_lost_presets(
        &self,
        inner: &mut Inner,
        phases: &HashMap<String, Phase>,
    ) -> bool {
        let mut released = false;
        for (alias, phase) in phases {
            let prev = inner.last_phases.insert(alias.clone(), *phase);
            if matches!(prev, Some(Phase::Running)) && !matches!(phase, Phase::Running) {
                released |= self.forget_preset(inner, alias);
            }
        }
        released
    }

    /// Chat turn registry (POST /admin/turns). `models` = normalized refs the
    /// turn needs (retention-gate layer 3). Turn ids must be globally unique
    /// (chat sends uuids).
    pub async fn turn_set(
        &self,
        session: &str,
        turn: &str,
        phase: &str,
        models: Vec<String>,
    ) -> Result<()> {
        let mut inner = self.inner.lock().await;
        match phase {
            "start" => {
                inner.turns.insert(
                    turn.to_string(),
                    TurnRec {
                        session: session.to_string(),
                        turn: turn.to_string(),
                        models,
                        started: Instant::now(),
                        updated: Instant::now(),
                    },
                );
            }
            "end" => {
                inner.turns.remove(turn);
                inner.affinity.retain(|k, _| k != turn);
            }
            other => bail!("unknown turn phase `{other}` (expected start|end)"),
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // retention gate + pending swaps
    // ------------------------------------------------------------------

    /// The retention gate for a blocker preset (PLAN Phase 3): opens when
    /// 1. no in-flight completions on it,
    /// 2. every tracked session on it is terminal or quiet ≥ quiet_timeout,
    /// 3. no chat turn reported active that needs it.
    /// A blocker that is not running has nothing to protect → open.
    fn gate_open(
        &self,
        blocker: &str,
        inner: &Inner,
        phases: &HashMap<String, Phase>,
    ) -> (bool, Vec<String>) {
        let phase = phases.get(blocker).copied().unwrap_or(Phase::Stopped);
        if !matches!(phase, Phase::Running | Phase::Starting) {
            return (true, vec![]);
        }
        let cfg = self.cfg.load_full();
        let r = format!("local:{blocker}");
        let quiet = cfg.queue.quiet_timeout_secs;
        let mut reasons = Vec::new();
        if let Some(n) = inner.in_flight.get(&r).filter(|n| **n > 0) {
            reasons.push(format!("{r}: {n} in-flight"));
        }
        if inner
            .sessions
            .values()
            .any(|s| s.last_ref.as_deref() == Some(r.as_str()) && s.active(quiet))
        {
            reasons.push(format!("{r}: active session"));
        }
        if inner.affinity.iter().any(|(turn, (model, at))| model == &r && (inner.turns.contains_key(turn) || at.elapsed().as_secs() < quiet)) {
            reasons.push(format!("{r}: active turn affinity"));
        }
        if inner
            .turns
            .values()
            .any(|t| t.models.iter().any(|m| m == &r))
        {
            reasons.push(format!("{r}: active chat turn"));
        }
        // A turn naming the literal `default` needs whichever preset
        // `default` currently resolves to (chat forwards it verbatim).
        if inner.turns.values().any(|t| t.models.iter().any(|m| m == "default"))
            && Self::default_target(&cfg, phases).as_deref() == Some(r.as_str())
        {
            reasons.push(format!("{r}: active default turn"));
        }
        (reasons.is_empty(), reasons)
    }

    /// Background: execute pending swaps when the gate opens; fail them on
    /// gate timeout. (Phase 3.15.)
    pub async fn pending_swap_loop(&self) {
        let Some(hub) = self.arc() else { return };
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let phases = hub.rt.phases().await;
            let cfg = hub.cfg.load_full();
            let gate_timeout = Duration::from_secs(cfg.queue.gate_timeout_secs);
            let mut due: Vec<(u64, String, Vec<String>)> = Vec::new();
            {
                let mut inner = hub.inner.lock().await;
                for op in inner.pending.iter_mut().filter(|op| op.status == PendingStatus::Pending) {
                    op.blockers = hub.blockers_for(&op.target, &phases);
                }
                // Pass 1: decide (immutable borrow — gate_open takes &Inner).
                #[derive(Clone, Copy, PartialEq)]
                enum Act {
                    Skip,
                    Exec,
                    Timeout,
                }
                let mut occupied = inner.pending.iter().any(|op| op.status == PendingStatus::Executing);
                let acts: Vec<(u64, Act)> = inner
                    .pending
                    .iter()
                    .map(|op| {
                        if op.status != PendingStatus::Pending {
                            (op.id, Act::Skip)
                        } else if op.requested.elapsed() > gate_timeout {
                            (op.id, Act::Timeout)
                        } else if occupied {
                            (op.id, Act::Skip)
                        } else {
                            // The union gate: every blocker must be evictable.
                            let open = op.blockers.iter().all(|b| {
                                hub.gate_open(b, &inner, &phases).0
                            });
                            if open { occupied = true; }
                            (op.id, if open { Act::Exec } else { Act::Skip })
                        }
                    })
                    .collect();
                // Pass 2: apply.
                for (id, act) in acts {
                    let Some(op) = inner.pending.iter_mut().find(|o| o.id == id) else {
                        continue;
                    };
                    match act {
                        Act::Skip => {}
                        Act::Timeout => {
                            op.status = PendingStatus::Failed;
                            op.note = Some("gate timeout".into());
                        }
                        Act::Exec => {
                            op.status = PendingStatus::Executing;
                            due.push((op.id, op.target.clone(), op.blockers.clone()));
                        }
                    }
                }
                // prune old finished ops
                inner.pending.retain(|op| {
                    !(matches!(op.status, PendingStatus::Done | PendingStatus::Failed)
                        && op.requested.elapsed() > PENDING_PRUNE)
                });
                while inner.pending.len() > 50 {
                    inner.pending.pop_front();
                }
            }
            for (id, target, blockers) in due {
                let h = hub.clone();
                tokio::spawn(async move {
                    let outcome: Result<()> = async {
                        for blocker in &blockers {
                            h.rt.stop(blocker).await?;
                        }
                        match h.rt.start(&target, 0).await? {
                            SpawnOutcome::Running | SpawnOutcome::Starting => Ok(()),
                            SpawnOutcome::WaitTimeout => {
                                bail!("target `{target}`: wait expired")
                            }
                            SpawnOutcome::Error(e) => bail!("{e}"),
                        }
                    }
                    .await;
                    let mut inner = h.inner.lock().await;
                    if let Some(op) = inner.pending.iter_mut().find(|o| o.id == id) {
                        match outcome {
                            Ok(()) => {
                                op.status = PendingStatus::Done;
                                op.note = Some(format!(
                                    "swapped [{}] → {target}",
                                    blockers.join(", ")
                                ));
                            }
                            Err(e) => {
                                op.status = PendingStatus::Failed;
                                op.note = Some(e.to_string());
                            }
                        }
                    }
                    drop(inner);
                    h.write_state_file().await;
                });
            }
        }
    }

    /// Background: expire idle sessions, stale affinity, dead turn records.
    /// (Phase 3.14 sweeper; Q2-b quiet release.)
    pub async fn sweeper_loop(&self) {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let quiet = self.cfg.load_full().queue.quiet_timeout_secs;
            let mut inner = self.inner.lock().await;
            inner
                .sessions
                .retain(|_, s| s.in_flight > 0 || s.last_activity.elapsed().as_secs() < quiet * 4);
            let stale_affinity: Vec<String> = inner
                .affinity
                .iter()
                .filter(|(_, (_, at))| at.elapsed().as_secs() >= quiet)
                .map(|(turn, _)| turn.clone())
                .collect();
            for turn in stale_affinity {
                if !inner.turns.contains_key(&turn) {
                    inner.affinity.remove(&turn);
                }
            }
            inner
                .turns
                .retain(|_, t| t.updated.elapsed() < TURN_EXPIRY);
        }
    }

    // ------------------------------------------------------------------
    // state
    // ------------------------------------------------------------------

    pub async fn state_snapshot(&self) -> serde_json::Value {
        let presets = self.rt.snapshot().await;
        let phases = self.rt.phases().await;
        let cfg = self.cfg.load_full();
        let inner = self.inner.lock().await;
        let quiet = cfg.queue.quiet_timeout_secs;

        let preset_json: Vec<serde_json::Value> = presets
            .iter()
            .map(|p| {
                let r = format!("local:{}", p.alias);
                json!({
                    "alias": p.alias, "phase": p.phase.as_str(), "pid": p.pid,
                    "host": p.host, "port": p.port, "enabled": p.enabled,
                    "concurrency": p.concurrency, "context_window": p.context_window,
                    "server_process": p.server_process,
                    "exclusive": cfg.local.get(&p.alias).map(|c| c.exclusive).unwrap_or(false),
                    "llm": cfg.local.get(&p.alias).map(|c| c.llm).unwrap_or(false),
                    "jev": cfg.local.get(&p.alias).map(|c| c.jev).unwrap_or(false),
                    "vlm": cfg.local.get(&p.alias).map(|c| c.vlm).unwrap_or(false),
                    "image": cfg.local.get(&p.alias).and_then(|c| c.image),
                    "in_flight": inner.in_flight.get(&r).copied().unwrap_or(0),
                    "uptime_secs": p.uptime_secs, "last_error": p.last_error,
                    "restarts": p.restarts, "log": p.log,
                })
            })
            .collect();

        // Servable first: running, then starting/stopping, then everything
        // else (stable by alias) — the dashboard lists presets in this order.
        let mut preset_json = preset_json;
        preset_json.sort_by(|a, b| {
            let rank = |v: &serde_json::Value| match v.get("phase").and_then(|p| p.as_str()) {
                Some("running") => 0,
                Some("starting") | Some("stopping") => 1,
                _ => 2,
            };
            rank(a).cmp(&rank(b)).then_with(|| {
                a.get("alias").and_then(|x| x.as_str())
                    .cmp(&b.get("alias").and_then(|x| x.as_str()))
            })
        });

        let mut models: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        for p in &presets {
            let r = format!("local:{}", p.alias);
            models.insert(
                r.clone(),
                json!({
                    "kind": "local", "enabled": p.enabled, "limit": p.concurrency,
                    "in_flight": inner.in_flight.get(&r).copied().unwrap_or(0),
                    "context_window": p.context_window,
                }),
            );
        }
        for (pname, pv) in cfg.remote.iter() {
            for (alias, m) in pv.models.iter() {
                let r = format!("{pname}:{alias}");
                models.insert(
                    r.clone(),
                    json!({
                        "kind": "remote", "enabled": m.enabled, "limit": m.concurrency,
                        "in_flight": inner.in_flight.get(&r).copied().unwrap_or(0),
                        "context_window": m.context_window,
                    }),
                );
            }
        }
        let mut waiting: BTreeMap<String, usize> = BTreeMap::new();
        for w in inner.waiters.iter() {
            for p in &w.prefs {
                *waiting.entry(p.clone()).or_default() += 1;
            }
        }
        for (k, v) in &waiting {
            if let Some(obj) = models.get_mut(k) {
                if let Some(o) = obj.as_object_mut() {
                    o.insert("waiting".into(), json!(v));
                }
            }
        }

        let sessions: serde_json::Map<String, serde_json::Value> = inner
            .sessions
            .iter()
            .map(|(sid, s)| {
                (
                    sid.clone(),
                    json!({
                        "last_ref": s.last_ref,
                        "last_finish": s.last_finish,
                        "in_flight": s.in_flight,
                        "active": s.active(quiet),
                        "idle_secs": s.last_activity.elapsed().as_secs(),
                    }),
                )
            })
            .collect();

        let turns: Vec<serde_json::Value> = inner
            .turns
            .values()
            .map(|t| {
                json!({
                    "session": t.session, "turn": t.turn, "models": t.models,
                    "started_secs_ago": t.started.elapsed().as_secs(),
                    "updated_secs_ago": t.updated.elapsed().as_secs(),
                })
            })
            .collect();

        let gates: Vec<serde_json::Value> = cfg
            .local
            .keys()
            .map(|alias| {
                // `open` is the preset's own protection state (a running hot
                // preset reads closed) — the UI/observability contract.
                // `blockers` lists what an admin start of this alias would
                // wait on (same-port holders, or — for exclusive targets and
                // exclusive blockers — the wider eviction set); the
                // gate-timed swap path evaluates the union gate over those.
                let (open, reasons) = self.gate_open(alias, &inner, &phases);
                json!({
                    "preset": alias,
                    "ref": format!("local:{alias}"),
                    "open": open,
                    "blockers": self.blockers_for(alias, &phases),
                    "closed_because": reasons,
                })
            })
            .collect();

        // The table is live work only: terminal ops (done/failed) drop out
        // of view the moment they finish (memory keeps them until prune).
        let pending: Vec<serde_json::Value> = inner
            .pending
            .iter()
            .rev()
            .filter(|op| matches!(op.status, PendingStatus::Pending | PendingStatus::Executing))
            .take(50)
            .map(|op| {
                json!({
                    "id": op.id, "target": op.target, "blockers": op.blockers,
                    "blocker": op.blockers.first(),
                    "requested_secs_ago": op.requested.elapsed().as_secs(),
                    "status": format!("{:?}", op.status).to_lowercase(),
                    "note": op.note,
                })
            })
            .collect();

        json!({
            "service": "aigw",
            "uptime_secs": self.started_secs(),
            "default_model": cfg.default_model,
            "presets": preset_json,
            "pending_swaps": pending,
            "models": models,
            "queue": {
                "waiting": inner.waiters.len(),
                "max_wait_secs": cfg.queue.max_wait_secs,
                "quiet_timeout_secs": quiet,
                "keep_warm_secs": cfg.queue.keep_warm_secs,
                "gate_timeout_secs": cfg.queue.gate_timeout_secs,
                "per_model_waiting": waiting,
            },
            "sessions": sessions,
            "turns": turns,
            "gates": gates,
        })
    }

    fn started_secs(&self) -> u64 {
        process_uptime_secs().unwrap_or_else(|| self.created.elapsed().as_secs())
    }

    pub async fn metrics_gauges(&self) -> (u64, Vec<(String, usize, usize)>) {
        let cfg = self.cfg.load_full();
        let inner = self.inner.lock().await;
        let mut refs: BTreeMap<String, usize> = BTreeMap::new();
        for alias in cfg.local.keys() {
            refs.insert(format!("local:{alias}"), 0);
        }
        for (pname, pv) in cfg.remote.iter() {
            for alias in pv.models.keys() {
                refs.insert(format!("{pname}:{alias}"), 0);
            }
        }
        let mut waiting: BTreeMap<String, usize> = BTreeMap::new();
        for w in inner.waiters.iter() {
            for p in &w.prefs {
                *waiting.entry(p.clone()).or_default() += 1;
            }
        }
        let rows = refs
            .into_keys()
            .map(|r| {
                let in_flight = inner.in_flight.get(&r).copied().unwrap_or(0);
                let waiting = waiting.get(&r).copied().unwrap_or(0);
                (r, in_flight, waiting)
            })
            .collect();
        (self.started_secs(), rows)
    }

    pub async fn running_default(&self) -> Option<String> {
        let phases = self.rt.phases().await;
        let cfg = self.cfg.load_full();
        Self::running_target(&cfg, &phases)
    }

    /// First running, enabled local preset marked `llm` — what the literal
    /// `default` means right now. Sync variant for callers that already
    /// hold the phase map.
    fn running_target(cfg: &Config, phases: &HashMap<String, Phase>) -> Option<String> {
        cfg.local
            .iter()
            .find(|(alias, p)| {
                p.enabled && p.llm && matches!(phases.get(*alias), Some(Phase::Running))
            })
            .map(|(alias, _)| format!("local:{alias}"))
    }

    /// What the literal `default` resolves to: the running llm preset, else
    /// the configured default. Chat forwards `default` verbatim, so the
    /// retention gate uses this when a turn names `default` instead of a
    /// concrete ref.
    fn default_target(cfg: &Config, phases: &HashMap<String, Phase>) -> Option<String> {
        Self::running_target(cfg, phases).or_else(|| cfg.default_model.clone())
    }

    pub fn log_path(&self, alias: &str) -> PathBuf {
        self.rt.log_path(alias)
    }

    pub async fn write_state_file(&self) {
        let snap = self.state_snapshot().await;
        let _ = std::fs::write(
            self.cache_dir.join("aigw-state.json"),
            serde_json::to_string_pretty(&snap).unwrap_or_default(),
        );
    }
}
