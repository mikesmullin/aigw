
use rustex1_kit::h::{lit, m, Node};


pub const CSS: &str = r#"
#runtime .runtime-panel {
  display: flex; flex-direction: column; gap: 10px;
  font-size: 12px; color: var(--gray);
}
#runtime .rt-summary {
  flex: 1 1 auto; min-width: 0; text-align: right; color: var(--gray-dim);
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
#runtime .rt-live-dot.is-live { color: var(--pastel-green, #22c55e); }
#runtime .rt-live-dot.is-down { color: var(--danger, #d9534f); }
#runtime .rt-note {
  margin: 0; padding: 7px 10px; border-radius: 8px;
  border: 1px solid var(--border); background: var(--panel-2);
  color: var(--gray-dim); font-size: 12px;
}
#runtime .rt-section { display: flex; flex-direction: column; gap: 6px; }
#runtime .rt-section-head {
  font: 600 12px/1.6 var(--sans, ui-sans-serif, system-ui, sans-serif); text-transform: uppercase; letter-spacing: .09em;
  color: var(--gray-dim);
  display: flex; align-items: center; gap: 4px;
}
#runtime .rt-section-head > i { color: var(--accent-soft); font-size: 12px; line-height: 1; }
#runtime .rt-table {
  display: flex; flex-direction: column;
  border: 1px solid var(--border); border-radius: 9px; overflow: hidden;
}
#runtime .rt-row {
  display: grid; gap: 8px; align-items: baseline;
  padding: 5px 10px; border-top: 1px solid var(--border);
  font: 400 12px/1.6 var(--sans, ui-sans-serif, system-ui, sans-serif); color: var(--gray);
}
#runtime .rt-row:first-child { border-top: 0; }
#runtime .rt-row-head {
  color: var(--gray-dim); font-size: 12px;
  text-transform: uppercase; letter-spacing: .07em;
  background: color-mix(in srgb, var(--panel-2) 70%, transparent);
}
#runtime .rt-row > span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#runtime .rt-models { width: 100%; border-collapse: separate; border-spacing: 0; }
#runtime .rt-models th, #runtime .rt-models td { padding: 5px 4px; border-top: 1px solid var(--border); text-align: left; vertical-align: middle; font: 400 12px/1.6 var(--sans, ui-sans-serif, system-ui, sans-serif); color: var(--gray); white-space: nowrap; }
#runtime .rt-models th:first-child, #runtime .rt-models td:first-child { padding-left: 10px; text-align: center; }
#runtime .rt-models th:last-child, #runtime .rt-models td:last-child { padding-right: 10px; }
#runtime .rt-models thead th { border-top: 0; background: var(--panel-2); color: var(--gray-dim); font-size: 12px; font-weight: 600; text-transform: uppercase; letter-spacing: .07em; position: sticky; top: 0; z-index: 2; }
#runtime .rt-models tbody tr.is-dim { opacity: .55; }
#runtime .rt-models tbody tr:hover { background: color-mix(in srgb, var(--panel-2) 55%, transparent); }
#runtime .rt-table.rt-ops .rt-row { grid-template-columns: 1.4fr .8fr 1.6fr .7fr; }
#runtime .rt-row.is-dim { opacity: .55; }
#runtime .rt-sessions .rt-row { grid-template-columns: 1.7fr 1.3fr .7fr .9fr; }
#runtime .rt-name { color: var(--fg); display: inline-flex; align-items: center; gap: 6px; min-width: 0; }
#runtime .rt-phase { display: inline-flex; align-items: center; gap: 4px; }
#runtime .rt-lock { color: var(--pastel-amber, #f5d8a6); font-size: 12px; }
#runtime .rt-name > span:first-child { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#runtime .rt-name > .rt-tag { flex: none; }
#runtime .rt-shimmer { position: relative; color: #666; }
#runtime .rt-shimmer::after {
  content: attr(data-text);
  position: absolute; inset: 0;
  white-space: nowrap; overflow: hidden;
  pointer-events: none;
  background: linear-gradient(100deg, transparent 35%, rgba(255, 255, 255, 0.9) 50%, transparent 65%);
  background-size: 220% 100%;
  -webkit-background-clip: text;
  background-clip: text;
  color: transparent;
  animation: rt-shimmer-slide 2.8s linear infinite;
}
@keyframes rt-shimmer-slide {
  from { background-position: 100% 0; }
  to { background-position: 0% 0; }
}
@media (prefers-reduced-motion: reduce) {
  #runtime .rt-shimmer::after { animation: none; }
}
#runtime .rt-tag {
  flex: 0 0 auto; display: inline-block;
  padding: 1px 5px; border-radius: 5px;
  border: 1px solid color-mix(in srgb, currentColor 50%, transparent);
  background: transparent; color: #7c7ef8;
  font: 400 9px/1.5 var(--mono, ui-monospace, monospace);
  letter-spacing: .05em; text-transform: uppercase;
}
#runtime .rt-tag.t-solo { color: #f0b072; }
#runtime .rt-tag.t-llm { color: #7c7ef8; }
#runtime .rt-tag.t-jev { color: #22c55e; }
#runtime .rt-tag.t-vlm { color: #f0b072; }
#runtime .rt-log-btn {
  border: 1px solid transparent; border-radius: 6px;
  background: transparent; color: var(--accent-soft);
  font: inherit; font-size: 12px; cursor: pointer; padding: 1px 5px; text-align: left;
  display: inline-flex; align-items: center; gap: 4px;
}
#runtime .rt-log-btn:hover { color: var(--fg); border-color: var(--border); background: var(--panel-2); }
#runtime .rt-icon-btn {
  border: 1px solid transparent; background: transparent; color: var(--pastel-green, #22c55e);
  font-size: 12px; line-height: 1; cursor: pointer; padding: 2px 6px;
  border-radius: 6px; justify-self: center;
}
#runtime .rt-icon-btn:hover { border-color: var(--border); background: var(--panel-2); }
#runtime .rt-icon-btn[disabled] { opacity: .45; cursor: default; }
#runtime .rt-icon-btn.is-stop { color: var(--danger, #d9534f); }
#runtime .rt-fav {
  border: 1px solid transparent; background: transparent;
  color: var(--muted, #8b9bb4);
  font-size: 12px; line-height: 1;
  cursor: pointer; padding: 2px 5px; border-radius: 6px;
}
#runtime .rt-fav:hover { border-color: var(--border); background: var(--panel-2); color: var(--text, #e7ecf3); }
#runtime .rt-fav.is-fav { color: var(--pastel-amber, #f5d8a6); }
#runtime .rt-table .rt-row:not(.rt-row-head):hover {
  background: color-mix(in srgb, var(--panel-2) 55%, transparent);
}
#runtime p.rt-terr { margin: 0; }
#runtime .rt-terr { font: 400 12px/1.6 var(--sans, ui-sans-serif, system-ui, sans-serif); color: var(--danger, #d9534f); }
#runtime .rt-logbox {
  display: flex; flex-direction: column; gap: 0;
  border: 1px solid var(--border); border-radius: 9px; overflow: hidden;
  flex: 1 1 auto; min-height: 0;
}
#runtime .rt-log-head {
  display: flex; align-items: center; gap: 8px;
  padding: 5px 10px; background: color-mix(in srgb, var(--panel-2) 70%, transparent);
}
#runtime .rt-log-alias { flex: 1 1 auto; font: 600 12px/1.6 var(--sans, ui-sans-serif, system-ui, sans-serif); color: var(--fg); }
#runtime .rt-logtext {
  margin: 0; padding: 8px 10px; overflow: auto;
  flex: 1 1 auto; min-height: 0;
  font: 400 12px/1.55 var(--mono); color: var(--gray); white-space: pre-wrap;
  background: var(--bg);
}
@media (max-width: 900px) {
  #runtime .rt-logtext { max-height: 260px; }
}
#runtime .rt-pending { color: var(--pastel-amber, #f5d8a6); }
"#;

pub fn summary_spans(st: &str) -> Vec<Node> {
    vec![m("span").class("rt-summary")
        .show(&format!("{st}.runtime.available || {st}.metrics.available"))
        .kids(vec![
            m("span")
                .show(&format!("{st}.runtime.available"))
                .text(&format!(
                    "{st}.phaseCount({st}.runtime.state.presets, 'running') + ' running · ' + \
                     ({st}.runtime.state.queue.waiting || 0) + ' queued · default ' + ({st}.runtime.state.default_model || '—')"
                )),
            m("span")
                .show(&format!("{st}.metrics.available"))
                .text(&format!("' · up ' + {st}.dur({st}.metrics.uptime)")),
        ])]
}

fn unavailable(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("p")
        .class("rt-note")
        .show(&format!("!{rt}.available"))
        .text(&format!("'aigw unreachable — ' + ({rt}.error || 'no state')"))
}

fn fav_star(st: &str, reference: &str) -> Node {
    m("button")
        .attr("type", "button")
        .bind("class", &format!("'rt-fav' + ({st}.favs[{reference}] ? ' is-fav' : '')"))
        .bind("title", &format!("({st}.favs[{reference}] ? 'unfavorite ' : 'favorite ') + ({reference})"))
        .on("click", &format!("{st}.toggleFav({reference})"))
        .child(m("i").bind(
            "class",
            &format!("'ph ' + ({st}.favs[{reference}] ? 'ph-fill ph-star' : 'ph-star')"),
        ))
}

fn models(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    let th = |label: &str, tip: &str| m("th").attr("title", tip).child(lit(label));
    let td = |kids: Vec<Node>| m("td").kids(kids);
    let running = "(p.phase === 'running' || p.phase === 'starting')";
    m("div").class("rt-section rt-models-wrap").kids(vec![
        m("div")
            .class("rt-section-head")
            .attr("title", "every known model: local presets (startable here, with live phase) and remote provider models")
            .kids(vec![
                Node::icon("brain"),
                m("span").child(lit("models")),
            ]),
        m("p")
            .class("rt-terr")
            .show(&format!("{st}.rtError"))
            .text(&format!("{st}.rtError")),
        m("div").class("rt-table-scroll").kids(vec![
            m("table").class("rt-models").kids(vec![
                m("thead").kids(vec![
                    m("tr").kids(vec![
                        th("action", "start or stop this preset"),
                        th("phase", "preset lifecycle: running · starting · stopping · stopped · crashed (blank for remote models) — a lock means the retention gate is holding this preset, hover it for why"),
                        th("ref", "model reference — local:<preset> or <provider>:<model>"),
                        th("log", "tail this preset's log"),
                        th("up", "preset process uptime"),
                        th("flight", "in-flight completions / concurrency limit"),
                        th("queue", "requests queued waiting for this model"),
                        th("rst", "supervisor restarts — nonzero hints at crashes"),
                    ]),
                ]),
                m("tbody").kids(vec![
                    // local presets: live phase, uptime, restarts, log + start/stop
                    m("tr")
                        .bind("class", "p.enabled === false ? 'is-dim' : ''")
                        .bind("title", "(p.enabled === false ? 'disabled in config' : '')")
                        .for_each(&format!("p in ({rt}.state.presets || [])"))
                        .key("p.alias")
                        .kids(vec![
                            td(vec![
                                m("button")
                                    .attr("type", "button")
                                    .bind("class", &format!("({running} ? 'rt-icon-btn is-stop' : 'rt-icon-btn')"))
                                    .bind("title", &format!("({running} ? 'stop ' + p.alias : 'start ' + p.alias)"))
                                    .bind("disabled", &format!("{st}.rtBusy"))
                                    .on("click", &format!("{st}.togglePreset(p.alias)"))
                                    .child(m("i").bind(
                                        "class",
                                        &format!("'ph ph-fill ph-' + ({running} ? 'stop' : 'play')"),
                                    )),
                            ]),
                            td(vec![
                                m("span").class("rt-phase").kids(vec![
                                    m("span").text("p.phase"),
                                    m("i")
                                        .class("ph ph-lock rt-lock")
                                        .bind("style", &format!("'visibility:' + (({rt}.state.gates || []).find(g => g.preset === p.alias && !g.open) ? 'visible' : 'hidden')"))
                                        .bind("title", &format!("(((({rt}.state.gates || []).find(g => g.preset === p.alias && !g.open) || {{}}).closed_because || []).join(', ') || 'retention gate closed')")),
                                ]),
                            ]),
                            td(vec![
                                fav_star(st, "'local:' + p.alias"),
                                m("span").class("rt-name").kids(vec![
                                    m("span")
                                        .bind("title", "'local:' + p.alias")
                                        .bind("class", &format!("(({rt}.state.gates || []).find(g => g.preset === p.alias && !g.open) ? 'rt-shimmer' : '')"))
                                        .bind("data-text", "'local:' + p.alias")
                                        .text("'local:' + p.alias"),
                                    m("span").class("rt-tag t-solo").show("p.exclusive").child(lit("SOLO")),
                                    m("span").class("rt-tag t-llm").attr("title", "Large language model").show("p.llm").child(lit("LLM")),
                                    m("span").class("rt-tag t-jev").attr("title", "(Jev-like) System One decision model").show("p.jev").child(lit("JEV")),
                                    m("span").class("rt-tag t-vlm").attr("title", "Vision-Language model").show("p.vlm").child(lit("VLM")),
                                ]),
                            ]),
                            td(vec![
                                m("button")
                                    .class("rt-log-btn")
                                    .attr("type", "button")
                                    .attr("title", "tail this preset's log")
                                    .on("click", &format!("{st}.loadLog(p.alias)"))
                                    .kids(vec![
                                        Node::icon("terminal-window"),
                                        m("span").child(lit("tail")),
                                    ]),
                            ]),
                            td(vec![m("span").text(&format!(
                                "p.uptime_secs == null ? '' : {st}.dur(p.uptime_secs)"
                            ))]),
                            td(vec![m("span").text("p.in_flight + ' / ' + p.concurrency")]),
                            td(vec![m("span").text(&format!(
                                "(({rt}.state.models || {{}})[('local:' + p.alias)] || {{}}).waiting || 0"
                            ))]),
                            td(vec![m("span").text("p.restarts")]),
                        ]),
                    // remote provider models: no lifecycle on this host
                    m("tr")
                        .bind("class", "m.enabled === false ? 'is-dim' : ''")
                        .bind("title", "(m.enabled === false ? 'disabled in config' : '')")
                        .for_each(&format!("(m, ref) in ({rt}.state.models || {{}})"))
                        .show("!ref.startsWith('local:')")
                        .key("ref")
                        .kids(vec![
                            td(vec![m("span")]),
                            td(vec![m("span")]),
                            td(vec![
                                fav_star(st, "ref"),
                                m("span").class("rt-name").bind("title", "ref").text("ref"),
                            ]),
                            td(vec![m("span")]),
                            td(vec![m("span")]),
                            td(vec![m("span").text("(m.in_flight || 0) + ' / ' + (m.limit || 0)")]),
                            td(vec![m("span").text("m.waiting || 0")]),
                            td(vec![m("span")]),
                        ]),
                ]),
            ]),
        ]),
    ])
}

pub fn logbox(st: &str) -> Node {
    m("div").class("rt-section rt-logsec").show(&format!("{st}.logAlias")).kids(vec![
        m("div")
            .class("rt-section-head")
            .attr("title", "live tail of the selected preset's log")
            .kids(vec![
                Node::icon("terminal-window"),
                m("span").child(lit("logs")),
            ]),
        m("div")
            .class("rt-logbox")
            .kids(vec![
            m("div").class("rt-log-head").kids(vec![
                m("span").class("rt-log-alias").text(&format!("{st}.logAlias")),
            ]),
            m("pre").class("rt-logtext").text(&format!("{st}.logText")),
        ])
    ])
}

fn pending(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    let row = |kids: Vec<Node>| m("div").class("rt-row").kids(kids);
    let th = |label: &str, tip: &str| m("span").attr("title", tip).child(lit(label));
    m("div")
        .class("rt-section")
        .show(&format!("({rt}.state.pending_swaps || []).length > 0"))
        .kids(vec![
            m("div")
                .class("rt-section-head")
                .attr("title", "preset starts waiting on the retention gate: each target starts once its blockers go idle, or fails at the gate timeout")
                .child(lit("pending swaps")),
            m("div")
                .class("rt-table rt-ops")
                .kids(vec![
                    row(vec![
                        th("target", "preset the swap is waiting to start"),
                        th("status", "pending · executing · done · failed"),
                        th("blockers", "running presets that must go idle before the target starts"),
                        th("age", "how long the swap has been waiting"),
                    ])
                    .class("rt-row rt-row-head"),
                    m("div")
                    .class("rt-row rt-pending")
                    .for_each(&format!("op in {rt}.state.pending_swaps"))
                    .key("op.id")
                    .kids(vec![
                        m("span").class("rt-name").text("op.target"),
                        m("span").text("op.status"),
                        m("span").text("(op.blockers || []).join(', ')"),
                        m("span").text("op.requested_secs_ago + 's ago'"),
                    ])]),
        ])
}

fn sessions(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("div")
        .class("rt-section")
        .show(&format!("Object.keys({rt}.state.sessions || {{}}).length > 0"))
        .kids(vec![
            m("div")
                .class("rt-section-head")
                .attr("title", "conversations the retention gate is protecting — a preset serving an active session can't be swapped out")
                .child(lit("tracked sessions")),
            m("div").class("rt-table rt-sessions").kids(vec![
                m("div").class("rt-row rt-row-head").kids(vec![
                    m("span").child(lit("session")),
                    m("span").child(lit("last model")),
                    m("span").child(lit("finish")),
                    m("span").child(lit("quiet in")),
                ]),
                m("div")
                    .class("rt-row")
                    .for_each(&format!("(s, sid) in ({rt}.state.sessions || {{}})"))
                    .key("sid")
                    .kids(vec![
                        m("span").class("rt-name").text("sid"),
                        m("span").text("s.last_ref || ''"),
                        m("span").text("s.last_finish || (s.in_flight ? 'in flight' : '')"),
                        m("span").text(&format!(
                            "s.active ? 'active' : Math.max(0, ({rt}.state.queue.quiet_timeout_secs || 0) - (s.idle_secs || 0)) + 's'"
                        )),
                    ]),
            ]),
        ])
}

pub fn middle(st: &str) -> Node {
    m("div").class("rt-middle").kids(vec![
        unavailable(st),
        models(st),
        pending(st),
        sessions(st),
    ])
}

pub fn bottom(st: &str) -> Vec<Node> {
    vec![logbox(st)]
}
