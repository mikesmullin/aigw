use rustex1_kit::h::{m, Node};


pub const CSS: &str = r#"
#runtime .sparkline {
  display: block; width: 100%; height: 30px;
  overflow: visible; color: var(--accent);
}
#runtime .sparkline polyline { fill: none; }
#runtime .sparkline .spark-baseline { stroke: currentColor; stroke-opacity: .16; }
#runtime .sparkline .spark-core { stroke-opacity: .42; }
"#;

pub fn view(points: &str) -> Node {
    view_cores(points, None)
}

pub fn view_cores(points: &str, cores: Option<(&str, &str, &str)>) -> Node {
    let mut kids = vec![m("polyline").at(&[
        ("class", "spark-baseline"),
        ("points", "0,100 100,100"),
        ("stroke", "currentColor"),
        ("stroke-width", "1"),
        ("vector-effect", "non-scaling-stroke"),
    ])];
    if let Some((iter_expr, points_expr, tone_expr)) = cores {
        kids.push(
            m("polyline")
                .class("spark-core")
                .at(&[
                    ("stroke", "currentColor"),
                    ("stroke-width", ".9"),
                    ("stroke-linejoin", "round"),
                    ("stroke-linecap", "round"),
                    ("vector-effect", "non-scaling-stroke"),
                ])
                .for_each(iter_expr)
                .key("i")
                .bind("style", tone_expr)
                .bind("points", points_expr),
        );
    }
    kids.push(
        m("polyline")
            .at(&[
                ("stroke", "currentColor"),
                ("stroke-width", "1.6"),
                ("stroke-linejoin", "round"),
                ("stroke-linecap", "round"),
                ("vector-effect", "non-scaling-stroke"),
            ])
            .bind("points", points),
    );
    m("svg")
        .at(&[
            ("class", "sparkline"),
            ("viewBox", "0 0 100 100"),
            ("preserveAspectRatio", "none"),
            ("aria-hidden", "true"),
        ])
        .kids(kids)
}
