
use rustex1_kit::h::{lit, m, Node};

use crate::sparkline;

pub const CSS: &str = r#"
#runtime .metrics-panel {
  display: flex; flex-direction: column; gap: 10px;
  font-size: 12px; color: var(--gray);
}
#runtime .met-head { display: flex; align-items: center; gap: 4px; min-width: 0; }
#runtime .met-ico { color: var(--accent-soft); font-size: 12px; }
#runtime .met-title {
  flex: 1 1 auto; min-width: 0; font-size: 12px; font-weight: 700; color: var(--fg);
  text-transform: uppercase;
}
#runtime .met-chart-head > i,
#runtime .met-chart-head > span,
#runtime .met-chart-head > b { align-self: center; }
#runtime .met-note {
  margin: 0; padding: 7px 10px; border-radius: 8px;
  border: 1px solid var(--border); background: var(--panel-2);
  color: var(--gray-dim); font-size: 12px;
}
#runtime .met-charts {
  display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 8px;
}
#runtime .met-chart {
  display: flex; flex-direction: column; gap: 4px;
  padding: 8px 10px; border: 1px solid var(--border); border-radius: 9px;
  background: color-mix(in srgb, var(--panel-2) 60%, transparent);
  min-width: 0;
}
#runtime .met-chart-head {
  display: flex; align-items: baseline; gap: 4px; min-width: 0;
  min-height: 26px;
}
#runtime .met-chart-head span {
  flex: 1 1 auto; min-width: 0; color: var(--gray-dim); font-size: 12px;
  text-transform: uppercase; letter-spacing: .06em;
}
#runtime .met-chart-head b { font: 600 12px/1.5 var(--sans, ui-sans-serif, system-ui, sans-serif); color: var(--fg); }
#runtime .met-chart-head > .met-chart-temp { flex: none; align-self: center; gap: 3px; }
#runtime .met-chart-head .met-chart-temp > span { flex: 0 0 auto; min-width: auto; color: inherit; font-size: 12px; text-transform: none; letter-spacing: 0; }
#runtime .met-chart-head.has-core-grid > span { flex: 0 0 auto; }
#runtime .met-grid-wrap {
  flex: 1 1 auto; min-width: 0; align-self: center;
  display: flex; align-items: center; justify-content: center;
}
#runtime .met-plot { height: 30px; min-width: 0; }
#runtime .met-plot .sparkline { display: block; width: 100%; height: 30px; }
#runtime .core-grid {
  width: 100%; height: 20px; display: grid; pointer-events: none;
  grid-template-columns: repeat(32, minmax(0, 1fr));
  grid-auto-rows: minmax(0, 1fr); gap: 1px;
}
#runtime .core-cell {
  position: relative; overflow: hidden; border-radius: 1px;
  background: rgba(139, 155, 180, .28);
}
#runtime .core-fill {
  position: absolute; left: 0; right: 0; bottom: 0;
  background: var(--ok); border-radius: 1px;
}
#runtime .met-subname {
  font-size: 8px; line-height: 1.1; min-height: 9px; color: var(--gray-dim);
  text-transform: uppercase; letter-spacing: .06em;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
  margin-top: -2px; margin-bottom: -2px;
}
#runtime .met-chart-head > i { color: var(--accent-soft); font-size: 12px; line-height: 1; }
#runtime .met-ring { width: 26px; height: 26px; flex: none; color: var(--accent); display: block; }
#runtime .met-miniring { width: 16px; height: 16px; flex: none; color: var(--accent); }
#runtime .met-use { display: inline-flex; align-items: center; gap: 4px; }
#runtime .met-cols {
  display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  gap: 8px; align-items: start;
}
#runtime .met-col { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
@media (max-width: 900px) {
  #runtime .met-cols { grid-template-columns: minmax(0, 1fr); }
}
#runtime .met-table {
  display: flex; flex-direction: column;
  border: 1px solid var(--border); border-radius: 9px; overflow: hidden;
}
#runtime .met-row {
  display: grid; grid-template-columns: .7fr .8fr 1.1fr 1.15fr 1.2fr;
  gap: 8px; align-items: baseline;
  padding: 5px 10px; border-top: 1px solid var(--border);
  font: 400 12px/1.6 var(--sans, ui-sans-serif, system-ui, sans-serif); color: var(--gray);
}
#runtime .met-row:first-child { border-top: 0; }
#runtime .met-row-head {
  color: var(--gray-dim); font-size: 12px;
  text-transform: uppercase; letter-spacing: .07em;
  background: color-mix(in srgb, var(--panel-2) 70%, transparent);
}
#runtime .met-row.met-disk { grid-template-columns: 1fr 1.5fr; }
#runtime .met-row.met-disk > span:last-child { justify-self: end; }
#runtime .met-row > span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#runtime .met-table .met-row:not(.met-row-head):hover {
  background: color-mix(in srgb, var(--panel-2) 55%, transparent);
}
#runtime .met-name { color: var(--fg); }
"#;

fn chart(
    icon: &str,
    title: &str,
    value: &str,
    fraction: Option<&str>,
    history: &str,
    cores: Option<(&str, &str, &str)>,
    grid_values: Option<&str>,
    temp: Option<(&str, &str)>,
    subname: Option<&str>,
) -> Node {
    let mut head = vec![
        Node::icon(icon),
        m("span").child(lit(title)),
        m("b").text(value),
    ];
    if let Some((st, expr)) = temp {
        head.push(m("div").class("met-use met-chart-temp").kids(vec![
            m("span")
                .bind("style", &format!("'color:' + {st}.tempTone({expr})"))
                .text(&format!("{st}.tempPair({expr})")),
            miniring(&format!("{st}.tempFrac({expr})"), Some(&format!("{st}.tempTone({expr})"))),
        ]));
    }
    if let Some(vals) = grid_values {
        head.push(
            m("div").class("met-grid-wrap").kids(vec![
                m("div").class("core-grid").kids(vec![
                    m("div")
                        .class("core-cell")
                        .for_each(&format!("(v, i) in ({vals})"))
                        .key("i")
                        .kids(vec![m("div")
                            .class("core-fill")
                            .bind(
                                "style",
                                &format!("'height:' + Math.round(Math.min(1, Math.max(0, v || 0)) * 100) + '%'"),
                            )]),
                ]),
            ]),
        );
    }
    if let Some(fraction) = fraction {
        head.push(m("svg").class("met-ring").attr("viewBox", "0 0 16 16").attr("aria-hidden", "true").kids(vec![
            m("circle").at(&[("cx", "8"), ("cy", "8"), ("r", "6"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-opacity", ".22"), ("stroke-width", "2"), ("pathLength", "1")]),
            m("circle").at(&[("cx", "8"), ("cy", "8"), ("r", "6"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-width", "2"), ("pathLength", "1"), ("stroke-linecap", "round"), ("transform", "rotate(-90 8 8)")]).bind("stroke-dasharray", &format!("({fraction}) + ' 1'")),
        ]));
    }
    let head_cls = if grid_values.is_some() {
        "met-chart-head has-core-grid"
    } else {
        "met-chart-head"
    };
    let mut kids = vec![m("div").class(head_cls).kids(head)];
    if let Some(name) = subname {
        kids.push(m("div").class("met-subname").text(name));
    }
    kids.push(m("div").class("met-plot").kids(vec![sparkline::view_cores(history, cores)]));
    m("div").class("met-chart").kids(kids)
}

const POWER_MAX_W: i64 = 450;

fn miniring(fraction: &str, tone: Option<&str>) -> Node {
    let mut svg = m("svg")
        .class("met-miniring")
        .attr("viewBox", "0 0 16 16")
        .attr("aria-hidden", "true")
        .kids(vec![
            m("circle").at(&[("cx", "8"), ("cy", "8"), ("r", "6"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-opacity", ".22"), ("stroke-width", "2"), ("pathLength", "1")]),
            m("circle").at(&[("cx", "8"), ("cy", "8"), ("r", "6"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-width", "2"), ("pathLength", "1"), ("stroke-linecap", "round"), ("transform", "rotate(-90 8 8)")]).bind("stroke-dasharray", &format!("({fraction}) + ' 1'")),
        ]);
    if let Some(tone) = tone {
        svg = svg.bind("style", &format!("'color:' + {tone}"));
    }
    svg
}

pub fn parts(st: &str) -> Vec<Node> {
    let met = format!("{st}.metrics");
    let core_iter = format!("(row, i) in (({met}.history && {met}.history.cpuCores) || [])");
    let core_points = format!("{st}.spark(row, 1)");
    let core_tone = "'color:hsl(' + Math.round((i * 137.508) % 360) + ',72%,62%)'";
    let core_values = format!("{met}.cpuCores || []");
    let charts_left = m("div")
        .class("met-charts")
        .show(&format!("{met}.available"))
        .kids(vec![
            chart(
                "cpu",
                "cpu",
                &format!("{st}.pct({met}.cpu)"),
                None,
                &spark_points_expr(st, &met, "cpu", "1"),
                Some((&core_iter, &core_points, core_tone)),
                Some(&core_values),
                Some((st, &format!("{met}.cpuTemp"))),
                Some(&format!("({met}.cpuName || '')")),
            ),
            chart(
                "memory",
                "memory",
                &format!("{st}.gbPair({met}.mem.used, {met}.mem.total)"),
                Some(&format!("({met}.mem.used / ({met}.mem.total || 1))", )),
                &spark_points_expr(st, &met, "memUsed", &format!("({met}.mem.total || 1)")),
                None,
                None,
                None,
                Some("''"),
            ),
        ]);
    let charts_right = m("div")
        .class("met-charts")
        .show(&format!("{met}.available && ({met}.gpus || []).length > 0"))
        .kids(vec![
            m("div")
                .class("met-chart")
                .for_each(&format!("(g, i) in ({met}.gpus || [])"))
                .key("g.gpu")
                .kids(vec![
                    m("div").class("met-chart-head").kids(vec![
                        Node::icon("graphics-card"),
                        m("span").text("'gpu ' + g.gpu"),
                        m("b").text(&format!("{st}.pct(g.util)")),
                        m("svg").class("met-ring").attr("viewBox", "0 0 16 16").attr("aria-hidden", "true").kids(vec![
                            m("circle").at(&[("cx", "8"), ("cy", "8"), ("r", "6"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-opacity", ".22"), ("stroke-width", "2"), ("pathLength", "1")]),
                            m("circle").at(&[("cx", "8"), ("cy", "8"), ("r", "6"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-width", "2"), ("pathLength", "1"), ("stroke-linecap", "round"), ("transform", "rotate(-90 8 8)")]).bind("stroke-dasharray", "(g.util || 0) + ' 1'"),
                        ]),
                    ]),
                    m("div").class("met-subname").text("(g.name || '')"),
                    sparkline::view(&format!(
                        "{st}.spark((({met}.history && {met}.history.gpus[i] && {met}.history.gpus[i].util) || []), 1)"
                    )),
                ]),
        ]);

    let disks = m("div")
        .class("met-table")
        .show(&format!("{met}.available && ({met}.disks || []).length > 0"))
        .kids(vec![
            m("div").class("met-row met-disk met-row-head").kids(vec![
                m("span").child(lit("mount")),
                m("span").child(lit("used")),
            ]),
            m("div")
                .class("met-row met-disk")
                .for_each(&format!("d in ({met}.disks || [])"))
                .show("d.total >= 1024*1024*1024")
                .key("d.mount")
                .kids(vec![
                    m("span").class("met-name").text("d.mount"),
                    m("span").class("met-use").kids(vec![
                        m("span").text(&format!("{st}.sizePair(d.used, d.total)")),
                        miniring("(d.used / (d.total || 1))", None),
                    ]),
                ]),
        ]);

    let gpus = m("div")
        .class("met-table")
        .show(&format!("{met}.available && ({met}.gpus || []).length > 0"))
        .kids(vec![
            m("div").class("met-row met-row-head").kids(vec![
                m("span").child(lit("gpu")),
                m("span").child(lit("util")),
                m("span").child(lit("mem")),
                m("span").child(lit("temp")),
                m("span").child(lit("power")),
            ]),
            m("div")
                .class("met-row")
                .for_each(&format!("g in ({met}.gpus || [])"))
                .key("g.gpu")
                .kids(vec![
                    m("span").class("met-name").text("'#' + g.gpu"),
                    m("span").class("met-use").kids(vec![
                        m("span").text(&format!("{st}.pct(g.util)")),
                        miniring("(g.util || 0)", None),
                    ]),
                    m("span").class("met-use").kids(vec![
                        m("span").text(&format!("{st}.gbPair(g.memUsed, g.memTotal)")),
                        miniring("(g.memUsed / (g.memTotal || 1))", None),
                    ]),
                    m("span").class("met-use").kids(vec![
                        m("span")
                            .bind("style", &format!("'color:' + {st}.tempTone(g.temp)"))
                            .text(&format!("{st}.tempPair(g.temp)")),
                        miniring(&format!("{st}.tempFrac(g.temp)"), Some(&format!("{st}.tempTone(g.temp)"))),
                    ]),
                    m("span").class("met-use").kids(vec![
                        m("span").text(&format!("(g.power == null ? '' : Math.round(g.power) + '/{POWER_MAX_W} W')")),
                        miniring(&format!("((g.power || 0) / {POWER_MAX_W})"), None),
                    ]),
                ]),
        ]);

    vec![m("div").class("metrics-panel").kids(vec![
        m("div").class("met-head").kids(vec![
            Node::icon("gauge").class("ph ph-gauge met-ico"),
            m("span").class("met-title").child(lit("host")),
        ]),
        m("p")
            .class("met-note")
            .show(&format!("!{met}.available"))
            .text(&format!("'metrics unavailable — ' + ({met}.error || 'aigw unreachable')")),
        m("div").class("met-cols").kids(vec![
            m("div").class("met-col").kids(vec![charts_left, disks]),
            m("div")
                .class("met-col")
                .show(&format!("({met}.gpus || []).length > 0"))
                .kids(vec![charts_right, gpus]),
        ]),
    ])]
}

fn spark_points_expr(st: &str, met: &str, key: &str, max: &str) -> String {
    format!("{st}.spark((({met}.history && {met}.history.{key}) || []), {max})")
}
