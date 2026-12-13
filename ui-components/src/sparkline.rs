use rustex1_kit::h::{m, Node};


pub const CSS: &str = r#"
#runtime .sparkline {
  display: block; width: 100%; height: 30px;
  overflow: visible; color: var(--accent);
}
#runtime .sparkline polyline { fill: none; }
#runtime .sparkline .spark-baseline { stroke: currentColor; stroke-opacity: .16; }
"#;

pub fn view(points: &str) -> Node {
    m("svg")
        .at(&[
            ("class", "sparkline"),
            ("viewBox", "0 0 100 100"),
            ("preserveAspectRatio", "none"),
            ("aria-hidden", "true"),
        ])
        .kids(vec![
            m("polyline").at(&[
                ("class", "spark-baseline"),
                ("points", "0,100 100,100"),
                ("stroke", "currentColor"),
                ("stroke-width", "1"),
                ("vector-effect", "non-scaling-stroke"),
            ]),
            m("polyline")
                .at(&[
                    ("stroke", "currentColor"),
                    ("stroke-width", "1.6"),
                    ("stroke-linejoin", "round"),
                    ("stroke-linecap", "round"),
                    ("vector-effect", "non-scaling-stroke"),
                ])
                .bind("points", points),
        ])
}
