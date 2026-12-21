use super::{document::js_whitespace, json::js_stringify, legacy_artifact::Artifact};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Csv,
    Json,
}
impl Format {
    pub const ALL: [Self; 3] = [Self::Markdown, Self::Csv, Self::Json];
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Csv => "CSV",
            Self::Json => "JSON",
        }
    }
    pub fn render(self, a: &Artifact) -> String {
        match self {
            Self::Markdown => markdown(a),
            Self::Csv => csv(a),
            Self::Json => {
                let mut out = String::new();
                pretty(a.value(), 0, &mut out);
                out.push('\n');
                out
            }
        }
    }
}
// The source exporter uses JSON.stringify(artifact, null, 2), including ECMAScript number spelling.
pub(super) fn pretty(v: &Value, depth: usize, out: &mut String) {
    let indent = |out: &mut String, n: usize| {
        for _ in 0..n {
            out.push_str("  ");
        }
    };
    let Some((open, close, n)) = (match v {
        Value::Object(m) => Some(('{', '}', m.len())),
        Value::Array(a) => Some(('[', ']', a.len())),
        _ => None,
    }) else {
        out.push_str(&js_stringify(v).unwrap());
        return;
    };
    out.push(open);
    for i in 0..n {
        if i > 0 {
            out.push(',');
        }
        out.push('\n');
        indent(out, depth + 1);
        let child = if let Some(map) = v.as_object() {
            let (k, v) = map.iter().nth(i).unwrap();
            out.push_str(&js_stringify(&Value::String(k.clone())).unwrap());
            out.push_str(": ");
            v
        } else {
            &v[i]
        };
        pretty(child, depth + 1, out);
    }
    if n > 0 {
        out.push('\n');
        indent(out, depth);
    }
    out.push(close);
}

fn scalar(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        s.to_owned()
    } else if v.is_number() {
        js_stringify(v).unwrap()
    } else {
        String::new()
    }
}
fn md(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&\\#39;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '|' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}
fn field(v: &Value, key: &str, default: &str) -> String {
    md(v[key].as_str().filter(|s| !s.is_empty()).unwrap_or(default))
}
fn one_line(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\r', '\n'], " ")
}
fn join_cells(v: &Value) -> String {
    v.as_array()
        .unwrap()
        .iter()
        .map(|cell| {
            one_line(&md(&scalar(cell)))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

pub fn markdown(artifact: &Artifact) -> String {
    let a = artifact.value();
    let mut lines = vec![
        format!("# {}", md(artifact.title())),
        String::new(),
        field(a, "summary", ""),
        String::new(),
    ];
    let metrics = a["metrics"].as_array().unwrap();
    if !metrics.is_empty() {
        lines.extend(["## Key metrics".into(), String::new()]);
    }
    for metric in metrics {
        let mut value = field(metric, "value", "");
        if metric["change"].as_str().is_some_and(|s| !s.is_empty()) {
            value.push_str(" — ");
            value.push_str(&field(metric, "change", ""));
        }
        lines.extend([
            format!("### {}", field(metric, "label", "")),
            String::new(),
            value,
            String::new(),
            field(metric, "detail", "Calculation and source not provided."),
            String::new(),
        ]);
    }
    for chart in a["charts"].as_array().unwrap() {
        let unit = field(chart, "unit", "");
        let label = if unit.is_empty() {
            String::new()
        } else {
            format!(" ({unit})")
        };
        lines.extend([
            format!("## {}", field(chart, "title", "")),
            String::new(),
            format!(
                "Calculation: {}",
                field(chart, "calculation", "Not provided.")
            ),
            format!("Source: {}", field(chart, "source", "Not provided.")),
            String::new(),
            format!("| Label | Value{label} |"),
            "| --- | ---: |".into(),
        ]);
        for (label, n) in chart["labels"]
            .as_array()
            .unwrap()
            .iter()
            .zip(chart["values"].as_array().unwrap())
        {
            lines.push(format!(
                "| {} | {} |",
                one_line(&md(label.as_str().unwrap())),
                scalar(n)
            ));
        }
        lines.push(String::new());
    }
    if let Some(table) = a.get("table") {
        lines.extend([
            "## Data".into(),
            String::new(),
            format!("| {} |", join_cells(&table["columns"])),
            format!(
                "| {} |",
                vec!["---"; table["columns"].as_array().unwrap().len()].join(" | ")
            ),
        ]);
        for row in table["rows"].as_array().unwrap() {
            lines.push(format!("| {} |", join_cells(row)));
        }
        lines.push(String::new());
    }
    for section in a["sections"].as_array().unwrap() {
        lines.extend([
            format!("## {}", field(section, "heading", "")),
            String::new(),
            field(section, "body", ""),
            String::new(),
        ]);
    }
    for (i, scene) in a["scenes"].as_array().unwrap().iter().enumerate() {
        let kicker = field(scene, "kicker", "");
        let suffix = if kicker.is_empty() {
            String::new()
        } else {
            format!(" · {kicker}")
        };
        lines.extend([
            format!("## Scene {}: {}", i + 1, field(scene, "title", "")),
            String::new(),
            format!("{} seconds{suffix}", scalar(&scene["duration"])),
            String::new(),
            field(scene, "body", ""),
            String::new(),
        ]);
    }
    lines.extend(["## Sources".into(), String::new()]);
    let sources = a["sources"].as_array().unwrap();
    if sources.is_empty() {
        lines.extend(["No sources provided.".into(), String::new()]);
    }
    for source in sources {
        lines.extend([
            format!("### {}", field(source, "name", "")),
            String::new(),
            field(source, "detail", ""),
            String::new(),
        ]);
    }
    lines.join("\n")
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn markdown_table_cells_remain_on_one_line() {
    let cells = serde_json::json!(["first\r\nsecond", "third\rfourth\nfifth", "a|b"]);
    assert_eq!(join_cells(&cells), "first second | third fourth fifth | a\\|b");
}
pub(super) fn csv_cell(v: &Value) -> String {
    let s = scalar(v);
    let unsafe_prefix = v.is_string()
        && (s.starts_with(['\t', '\r', '\n'])
            || s.trim_start_matches(js_whitespace)
                .starts_with(['=', '+', '-', '@']));
    format!(
        "\"{}{}\"",
        if unsafe_prefix { "'" } else { "" },
        s.replace('"', "\"\"")
    )
}
pub fn csv(artifact: &Artifact) -> String {
    let a = artifact.value();
    let mut out = String::new();
    let mut row = |cells: &[&Value]| {
        for (i, cell) in cells.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&csv_cell(cell));
        }
        out.push_str("\r\n");
    };
    let metrics = a["metrics"].as_array().unwrap();
    let charts = a["charts"].as_array().unwrap();
    if let Some(table) = a.get("table") {
        for cells in std::iter::once(&table["columns"]).chain(table["rows"].as_array().unwrap()) {
            row(&cells.as_array().unwrap().iter().collect::<Vec<_>>());
        }
    } else if !metrics.is_empty() {
        row(&[
            &"Metric".into(),
            &"Value".into(),
            &"Change".into(),
            &"Calculation and source".into(),
        ]);
        for m in metrics {
            row(&[&m["label"], &m["value"], &m["change"], &m["detail"]]);
        }
    } else if !charts.is_empty() {
        row(&[
            &"Chart".into(),
            &"Label".into(),
            &"Value".into(),
            &"Unit".into(),
            &"Calculation".into(),
            &"Source".into(),
        ]);
        for c in charts {
            for (l, n) in c["labels"]
                .as_array()
                .unwrap()
                .iter()
                .zip(c["values"].as_array().unwrap())
            {
                row(&[
                    &c["title"],
                    l,
                    n,
                    &c["unit"],
                    &c["calculation"],
                    &c["source"],
                ]);
            }
        }
    } else if artifact.kind() == "motion" {
        row(&[
            &"Scene".into(),
            &"Title".into(),
            &"Body".into(),
            &"Duration (seconds)".into(),
        ]);
        for (i, s) in a["scenes"].as_array().unwrap().iter().enumerate() {
            row(&[&(i + 1).into(), &s["title"], &s["body"], &s["duration"]]);
        }
    } else {
        row(&[&"Heading".into(), &"Body".into()]);
        for s in a["sections"].as_array().unwrap() {
            row(&[&s["heading"], &s["body"]]);
        }
    }
    out
}
