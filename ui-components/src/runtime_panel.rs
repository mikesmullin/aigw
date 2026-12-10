
use rustex1_kit::h::{lit, m, Node};


pub const CSS: &str = r#"
#runtime .runtime-panel {
  display: flex; flex-direction: column; gap: 10px;
  font-size: 12px; color: var(--gray);
}
#runtime .rt-head { display: flex; align-items: center; gap: 8px; min-width: 0; }
#runtime .rt-ico { color: var(--accent-soft); font-size: 14px; }
#runtime .rt-title { font-size: 13px; font-weight: 700; color: var(--fg); }
#runtime .rt-summary {
  flex: 1 1 auto; min-width: 0; text-align: right;
  font: 400 11px/1.6 var(--mono); color: var(--gray-dim);
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
#runtime .rt-note {
  margin: 0; padding: 7px 10px; border-radius: 8px;
  border: 1px solid var(--border); background: var(--panel-2);
  color: var(--gray-dim); font-size: 11.5px;
}
#runtime .rt-section { display: flex; flex-direction: column; gap: 6px; }
#runtime .rt-section-head {
  font: 600 10px/1.6 var(--mono); text-transform: uppercase; letter-spacing: .09em;
  color: var(--gray-dim);
}
#runtime .rt-table {
  display: flex; flex-direction: column;
  border: 1px solid var(--border); border-radius: 9px; overflow: hidden;
}
#runtime .rt-row {
  display: grid; gap: 8px; align-items: baseline;
  padding: 5px 10px; border-top: 1px solid var(--border);
  font: 400 11px/1.6 var(--mono); color: var(--gray);
}
#runtime .rt-row:first-child { border-top: 0; }
#runtime .rt-row-head {
  color: var(--gray-dim); font-size: 10px;
  text-transform: uppercase; letter-spacing: .07em;
  background: color-mix(in srgb, var(--panel-2) 70%, transparent);
}
#runtime .rt-row > span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#runtime .rt-presets .rt-row { grid-template-columns: 1.6fr .55fr .95fr .8fr .6fr .55fr .45fr; }
#runtime .rt-models .rt-row { grid-template-columns: 1.9fr .7fr .8fr .7fr .6fr; }
#runtime .rt-sessions .rt-row { grid-template-columns: 1.7fr 1.3fr .7fr .9fr; }
#runtime .rt-name { color: var(--fg); }
#runtime .rt-dot { font-size: 9px; line-height: 1; margin-right: 5px; }
#runtime .rt-dot.p-running { color: var(--pastel-green, #22c55e); }
#runtime .rt-dot.p-starting { color: var(--pastel-amber, #f5d8a6); }
#runtime .rt-dot.p-stopping { color: var(--pastel-amber, #f5d8a6); }
#runtime .rt-dot.p-crashed { color: var(--danger, #d9534f); }
#runtime .rt-dot.p-stopped { color: var(--gray-dim); }
#runtime .rt-tag {
  display: inline-block; padding: 0 5px; border-radius: 5px;
  background: var(--panel-2); border: 1px solid var(--border);
  color: var(--gray-dim); font-size: 9.5px; letter-spacing: .04em;
}
#runtime .rt-log-btn {
  border: 0; background: transparent; color: var(--accent-soft);
  font: inherit; font-size: 10.5px; cursor: pointer; padding: 0; text-align: right;
}
#runtime .rt-log-btn:hover { text-decoration: underline; }
#runtime .rt-presets .rt-row:not(.rt-row-head) { cursor: pointer; }
#runtime .rt-presets .rt-row:not(.rt-row-head):hover {
  background: color-mix(in srgb, var(--panel-2) 55%, transparent);
}
#runtime .rt-presets .rt-row.is-selected {
  background: var(--accent-tint);
  box-shadow: inset 2px 0 0 var(--accent);
}
#runtime .rt-toolbar {
  display: flex; align-items: center; gap: 8px; flex-wrap: wrap;
  padding: 6px 10px; border: 1px solid var(--border); border-radius: 8px;
  background: var(--panel-2); min-width: 0;
}
#runtime .rt-toolbar > i { color: var(--accent-soft); font-size: 13px; line-height: 1; }
#runtime .rt-sel {
  font: 600 11.5px/1.6 var(--mono); color: var(--fg);
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
#runtime .rt-phase-tag {
  font: 400 10px/1.6 var(--mono); text-transform: uppercase; letter-spacing: .06em;
  color: var(--gray-dim); border: 1px solid var(--border); border-radius: 5px;
  padding: 0 5px;
}
#runtime .rt-tbtn {
  display: inline-flex; align-items: center; gap: 5px;
  border: 1px solid var(--border); border-radius: 7px;
  background: var(--bg); color: var(--gray);
  padding: 3px 9px; font: 400 11px/1.6 var(--mono); cursor: pointer;
}
#runtime .rt-tbtn:hover { color: var(--fg); border-color: var(--accent); }
#runtime .rt-tbtn[disabled] { opacity: .5; cursor: default; }
#runtime .rt-tbtn.is-stop { color: var(--danger, #d9534f); border-color: currentColor; }
#runtime .rt-tnote { font: 400 10.5px/1.6 var(--mono); color: var(--gray-dim); }
#runtime .rt-terr { font: 400 10.5px/1.6 var(--mono); color: var(--danger, #d9534f); }
#runtime .rt-tclose {
  margin-left: auto; border: 0; background: transparent; color: var(--gray-dim);
  cursor: pointer; padding: 0; font-size: 12px; line-height: 1;
}
#runtime .rt-tclose:hover { color: var(--fg); }
#runtime .rt-logbox {
  display: flex; flex-direction: column; gap: 0;
  border: 1px solid var(--border); border-radius: 9px; overflow: hidden;
}
#runtime .rt-log-head {
  display: flex; align-items: center; gap: 8px;
  padding: 5px 10px; background: color-mix(in srgb, var(--panel-2) 70%, transparent);
}
#runtime .rt-log-alias { flex: 1 1 auto; font: 600 11px/1.6 var(--mono); color: var(--fg); }
#runtime .rt-log-close {
  border: 0; background: transparent; color: var(--gray-dim);
  cursor: pointer; padding: 0; font-size: 12px; line-height: 1;
}
#runtime .rt-log-close:hover { color: var(--fg); }
#runtime .rt-logtext {
  margin: 0; padding: 8px 10px; max-height: 260px; overflow: auto;
  font: 400 10.5px/1.55 var(--mono); color: var(--gray); white-space: pre-wrap;
  background: var(--bg);
}
#runtime .rt-gate-row { color: var(--pastel-amber, #f5d8a6); }
#runtime .rt-pending { color: var(--pastel-amber, #f5d8a6); }
"#;

fn head(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("div").class("rt-head").kids(vec![
        Node::icon("plug").class("ph ph-plug rt-ico"),
        m("span").class("rt-title").child(lit("runtime")),
        m("span")
            .class("rt-summary")
            .show(&format!("{rt}.available"))
            .text(&format!(
                "{st}.phaseCount({rt}.state.presets, 'running') + ' running · ' + \
                 ({rt}.state.queue.waiting || 0) + ' queued · default ' + ({rt}.state.default_model || '—')"
            )),
    ])
}

fn unavailable(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("p")
        .class("rt-note")
        .show(&format!("!{rt}.available"))
        .text(&format!("'aigw unreachable — ' + ({rt}.error || 'no state')"))
}

fn toolbar(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    let sel = format!("{st}.rtSelected");
    let running = format!("{st}.selRunning({rt}, {sel})");
    m("div")
        .class("rt-toolbar")
        .show(&sel)
        .kids(vec![
            Node::icon("cursor").class("ph ph-cursor rt-tico"),
            m("span").class("rt-sel").text(&sel),
            m("span")
                .class("rt-phase-tag")
                .text(&format!("{st}.selPhase({rt}, {sel})")),
            m("button")
                .attr("type", "button")
                .bind(
                    "class",
                    &format!("({running} ? 'rt-tbtn is-stop' : 'rt-tbtn')"),
                )
                .bind("disabled", &format!("{st}.rtBusy"))
                .on("click", &format!("{st}.togglePreset()"))
                .kids(vec![
                    Node::icon_dyn(&format!("({running} ? 'stop' : 'play')")),
                    m("span").text(&format!("({running} ? 'stop' : 'start')")),
                ]),
            m("span")
                .class("rt-tnote")
                .show(&format!("{st}.rtBusy"))
                .child(lit("working…")),
            m("span")
                .class("rt-terr")
                .show(&format!("{st}.rtError"))
                .text(&format!("{st}.rtError")),
            m("button")
                .class("rt-tclose")
                .attr("type", "button")
                .attr("title", "clear selection")
                .on("click", &format!("{st}.selectPreset('')"))
                .child(Node::icon("x")),
        ])
}

fn presets(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    let row = |kids: Vec<Node>| m("div").class("rt-row").kids(kids);
    m("div").class("rt-section").kids(vec![
        m("div").class("rt-section-head").child(lit("presets")),
        toolbar(st),
        m("div").class("rt-table rt-presets").kids(vec![
            row(vec![
                m("span").child(lit("preset")),
                m("span").child(lit("port")),
                m("span").child(lit("phase")),
                m("span").child(lit("up")),
                m("span").child(lit("flight")),
                m("span").child(lit("rst")),
                m("span").child(lit("log")),
            ])
            .class("rt-row rt-row-head"),
            m("div")
                .bind(
                    "class",
                    &format!(
                        "('rt-row' + ({st}.rtSelected === p.alias ? ' is-selected' : ''))"
                    ),
                )
                .for_each(&format!("p in ({rt}.state.presets || [])"))
                .key("p.alias")
                .on("click", &format!("{st}.selectPreset(p.alias)"))
                .kids(vec![
                    m("span").class("rt-name").kids(vec![
                        m("span").text("p.alias"),
                        m("span").class("rt-tag").show("p.exclusive").child(lit("excl")),
                    ]),
                    m("span").text("p.port"),
                    m("span").kids(vec![
                        m("i")
                            .class("ph ph-circle rt-dot")
                            .bind("class", "'ph ph-circle rt-dot p-' + p.phase"),
                        m("span").text("p.phase"),
                    ]),
                    m("span").text(&format!(
                        "p.uptime_secs == null ? '—' : {st}.dur(p.uptime_secs)"
                    )),
                    m("span").text("p.in_flight + ' / ' + p.concurrency"),
                    m("span").text("p.restarts"),
                    m("button")
                        .class("rt-log-btn")
                        .attr("type", "button")
                        .attr("title", "tail this preset's log")
                        .on("click", &format!("$event.stopPropagation(); {st}.loadLog(p.alias)"))
                        .child(lit("tail")),
                ]),
        ]),
    ])
}

fn logbox(st: &str) -> Node {
    m("div")
        .class("rt-logbox")
        .show(&format!("{st}.logAlias"))
        .kids(vec![
            m("div").class("rt-log-head").kids(vec![
                Node::icon("terminal-window"),
                m("span").class("rt-log-alias").text(&format!("{st}.logAlias")),
                m("button")
                    .class("rt-log-close")
                    .attr("type", "button")
                    .attr("title", "close")
                    .on("click", &format!("{st}.closeLog()"))
                    .child(Node::icon("x")),
            ]),
            m("pre").class("rt-logtext").text(&format!("{st}.logText")),
        ])
}

fn pending(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("div")
        .class("rt-section")
        .show(&format!("({rt}.state.pending_swaps || []).length > 0"))
        .kids(vec![
            m("div").class("rt-section-head").child(lit("pending swaps")),
            m("div")
                .class("rt-table")
                .kids(vec![m("div")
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

fn models(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("div").class("rt-section").kids(vec![
        m("div").class("rt-section-head").child(lit("models")),
        m("div").class("rt-table rt-models").kids(vec![
            m("div").class("rt-row rt-row-head").kids(vec![
                m("span").child(lit("ref")),
                m("span").child(lit("kind")),
                m("span").child(lit("flight")),
                m("span").child(lit("queue")),
                m("span").child(lit("state")),
            ]),
            m("div")
                .class("rt-row")
                .for_each(&format!("(m, ref) in ({rt}.state.models || {{}})"))
                .key("ref")
                .kids(vec![
                    m("span").class("rt-name").text("ref"),
                    m("span").text("m.kind"),
                    m("span").text("(m.in_flight || 0) + ' / ' + (m.limit || 0)"),
                    m("span").text("m.waiting || 0"),
                    m("span").text("(m.enabled === false ? 'disabled' : 'enabled')"),
                ]),
        ]),
    ])
}

fn sessions(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("div")
        .class("rt-section")
        .show(&format!("Object.keys({rt}.state.sessions || {{}}).length > 0"))
        .kids(vec![
            m("div").class("rt-section-head").child(lit("tracked sessions")),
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
                        m("span").text("s.last_ref || '—'"),
                        m("span").text("s.last_finish || (s.in_flight ? 'in flight' : '—')"),
                        m("span").text(&format!(
                            "s.active ? 'active' : Math.max(0, ({rt}.state.queue.quiet_timeout_secs || 0) - (s.idle_secs || 0)) + 's'"
                        )),
                    ]),
            ]),
        ])
}

fn gates(st: &str) -> Node {
    let rt = format!("{st}.runtime");
    m("div")
        .class("rt-section")
        .show(&format!("({rt}.state.gates || []).length > 0"))
        .kids(vec![
            m("div").class("rt-section-head").child(lit("retention gate")),
            m("div").class("rt-table").kids(vec![m("div")
                .class("rt-row rt-gate-row")
                .for_each(&format!("(g, gi) in ({rt}.state.gates || [])"))
                .key("gi")
                .show("g.open === false")
                .key("g.preset")
                .kids(vec![
                    m("span").class("rt-name").text("g.preset"),
                    m("span").text("(g.closed_because || []).join(', ') || 'closed'"),
                    m("span").text("(g.blockers || []).length ? 'blockers: ' + g.blockers.join(', ') : ''"),
                ])]),
        ])
}

pub fn parts(st: &str) -> Vec<Node> {
    let children = vec![
        head(st),
        unavailable(st),
        presets(st),
        logbox(st),
        pending(st),
        models(st),
        sessions(st),
        gates(st),
    ];
    vec![m("div").class("runtime-panel").kids(children)]
}
