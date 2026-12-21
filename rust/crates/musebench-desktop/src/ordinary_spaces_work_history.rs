// Keep canonical artifact bytes, not rendered data controls or a capability
// to copy a historical revision into a private Work library.
#[derive(PartialEq)]
struct Revision {
    title: String,
    body: String,
    work: bool,
}

impl Revision {
    fn read(page: &Value, artifact: Option<&Value>) -> Option<Self> {
        let title = page["title"].as_str()?.to_owned();
        let (body, work) = match page["type"].as_str()? {
            "note" => (page["body"].as_str().filter(|text| text.len() <= 400_000)?.to_owned(), false),
            "artifact" => {
                let value = musebench_core::work::legacy_artifact::Artifact::from_value(artifact?).ok()?;
                (serde_json::to_string(value.value()).ok()?, true)
            }
            _ => return None,
        };
        Some(Self { title, body, work })
    }

    fn len(&self) -> usize { self.title.len() + self.body.len() }

    fn render(&self) -> Option<(String, String)> {
        if !self.work {
            let note = format!("{} · Markdown\n\n{}", self.title, self.body);
            return Some((note.clone(), note));
        }
        let data: Value = serde_json::from_str(&self.body).ok()?;
        let source = format!("{} · Work\n\n{}", self.title, serde_json::to_string_pretty(&data).ok()?);
        let mut lines = vec![format!("{} · Work {}", self.title, data["kind"].as_str()?)];
        if data["title"] != self.title {
            lines.push(format!("Work title · {}", data["title"].as_str()?));
        }
        if let Some(summary) = data["summary"].as_str().filter(|s| !s.is_empty()) {
            lines.push(summary.to_owned());
        }
        // Put each metric, data point and row on its own line. The raw
        // comparison remains available for exact field and whitespace edits.
        for metric in data["metrics"].as_array()? {
            lines.push(format!("\n{} · {}", metric["label"].as_str()?, metric["value"].as_str()?));
            optional_fields(&mut lines, metric, &[("change", "Change"), ("detail", "Detail")]);
        }
        for chart in data["charts"].as_array()? {
            lines.push(format!("\n{} · {} chart", chart["title"].as_str()?, chart["type"].as_str()?));
            optional_fields(&mut lines, chart, &[("unit", "Unit"), ("calculation", "Calculation"), ("source", "Source")]);
            for (label, value) in chart["labels"].as_array()?.iter().zip(chart["values"].as_array()?) {
                lines.push(format!("{} · {value}", label.as_str()?));
            }
        }
        if let Some(table) = data.get("table") {
            lines.push("\nTable".into());
            for row in std::iter::once(&table["columns"]).chain(table["rows"].as_array()?) {
                let cells: Vec<_> = row.as_array()?.iter().map(|cell| {
                    cell.as_str().map(str::to_owned).unwrap_or_else(|| cell.to_string())
                }).collect();
                lines.push(cells.join("  |  "));
            }
        }
        for section in data["sections"].as_array()? {
            lines.push(format!("\n{}", section["heading"].as_str()?));
            lines.push(section["body"].as_str()?.to_owned());
        }
        for scene in data["scenes"].as_array()? {
            lines.push(format!("\n{} · {} s", scene["title"].as_str()?, scene["duration"]));
            optional_fields(&mut lines, scene, &[("kicker", "Kicker"), ("body", "Text")]);
        }
        for source in data["sources"].as_array()? {
            lines.push(format!("\nSource · {}", source["name"].as_str()?));
            lines.push(source["detail"].as_str()?.to_owned());
        }
        Some((lines.join("\n"), source))
    }
}

fn optional_fields(lines: &mut Vec<String>, object: &Value, fields: &[(&str, &str)]) {
    for &(field, label) in fields {
        if let Some(text) = object[field].as_str() { lines.push(format!("{label} · {text}")); }
    }
}
