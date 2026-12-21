//! Convert published v1 Work content into native v2 editing data.
use super::{
    blocks, error::utf16_prefix, json::js_stringify, legacy_artifact::Artifact, slides,
    WorkContext, WorkError,
};
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, WorkError>;
pub(super) fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub(super) fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}
pub(super) fn scalar(v: &Value) -> Result<String> {
    match v.as_str() {
        Some(s) => Ok(s.into()),
        None => js_stringify(v),
    }
}
pub(super) fn chart(v: &Value) -> Value {
    json!({"type":v["type"],"title":v["title"],"labels":v["labels"],"values":v["values"]})
}
pub(super) fn strings(table: &Value) -> Result<Value> {
    let mut rows_out = Vec::new();
    for row in rows(table, "rows") {
        rows_out.push(
            row.as_array()
                .unwrap()
                .iter()
                .map(scalar)
                .collect::<Result<Vec<_>>>()?,
        );
    }
    Ok(json!({"columns":table["columns"],"rows":rows_out}))
}

pub fn document(input: &Value, options: Option<&Value>, ctx: &mut WorkContext) -> Result<Value> {
    if options.is_some_and(Value::is_null) {
        return Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of null (reading 'makeId')",
        ));
    }
    let artifact = Artifact::from_value(input)?;
    let a = artifact.value();
    let mut data = blocks::create(None, ctx)?;
    let mut output = Vec::new();
    let mut block = |kind: &str, extra: Value| -> Result<()> {
        if options.and_then(|v| v.get("makeId")).is_some() {
            return Err(WorkError::plain("TypeError", "makeId is not a function"));
        }
        let mut v = json!({"id":ctx.take_id()?,"type":kind});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        output.push(v);
        Ok(())
    };
    let heading = |text: &str, level: u8| json!({"level":level,"runs":[{"text":text}]});
    let paragraph = |text: &str| json!({"runs":[{"text":text}]});
    block("heading", heading(artifact.title(), 1))?;
    if !string(a, "summary").is_empty() {
        block("paragraph", paragraph(string(a, "summary")))?;
    }
    if !rows(a, "metrics").is_empty() {
        block("heading", heading("Metrics", 2))?;
        block(
            "table",
            json!({"columns":["Metric","Value","Change","Detail"],"rows":metric_rows(rows(a,"metrics"))}),
        )?;
    }
    for s in rows(a, "sections") {
        block("heading", heading(string(s, "heading"), 2))?;
        if !string(s, "body").is_empty() {
            block("paragraph", paragraph(string(s, "body")))?;
        }
    }
    for c in rows(a, "charts") {
        block("chart", json!({"chart":chart(c)}))?;
        for (key, label) in [
            ("unit", "Unit"),
            ("calculation", "Calculation"),
            ("source", "Source"),
        ] {
            if !string(c, key).is_empty() {
                block(
                    "paragraph",
                    paragraph(&format!("{label}: {}", string(c, key))),
                )?;
            }
        }
    }
    if let Some(table) = a.get("table") {
        block("heading", heading("Data table", 2))?;
        block("table", strings(table)?)?;
    }
    if !rows(a, "scenes").is_empty() {
        block("heading", heading("Scenes", 2))?;
        for s in rows(a, "scenes") {
            block("heading", heading(string(s, "title"), 3))?;
            for k in ["kicker", "body"] {
                if !string(s, k).is_empty() {
                    block("paragraph", paragraph(string(s, k)))?;
                }
            }
            block(
                "paragraph",
                paragraph(&format!("Duration: {} seconds", scalar(&s["duration"])?)),
            )?;
        }
    }
    if !rows(a, "sources").is_empty() {
        block("heading", heading("Sources", 2))?;
        for s in rows(a, "sources") {
            block("heading", heading(string(s, "name"), 3))?;
            if !string(s, "detail").is_empty() {
                block("paragraph", paragraph(string(s, "detail")))?;
            }
        }
    }
    data["blocks"] = output.into();
    blocks::validate(&data, &mut Default::default())
}
fn metric_rows(metrics: &[Value]) -> Vec<Value> {
    metrics
        .iter()
        .map(|m| {
            json!([
                m["label"],
                m["value"],
                string(m, "change"),
                string(m, "detail")
            ])
        })
        .collect()
}
pub(super) fn summaries(a: &Value) -> Vec<String> {
    rows(a, "sources")
        .iter()
        .map(|s| format!("{}: {}", string(s, "name"), string(s, "detail")))
        .collect()
}
struct Deck<'a> {
    ctx: &'a mut WorkContext,
    notes: String,
    slides: Vec<Value>,
}
impl Deck<'_> {
    fn node(
        &mut self,
        kind: &str,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        extra: Value,
    ) -> Result<Value> {
        let mut v = json!({"id":self.ctx.take_id()?,"type":kind,"x":x,"y":y,"width":width,"height":height,"rotation":0,"opacity":1,"locked":false,"hidden":false});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        Ok(v)
    }
    fn text(&mut self, s: &str, y: i32, h: i32, size: i32) -> Result<Value> {
        self.node(
            "text",
            56,
            y,
            848,
            h,
            json!({"text":s,"style":{"fontFamily":"Arial","fontSize":size,"color":"#172033"}}),
        )
    }
    fn base(&mut self, title: &str, notes: &str) -> Result<Value> {
        let name = utf16_prefix(title, 240).ok_or_else(WorkError::utf16_boundary)?;
        let id = self.ctx.take_id()?;
        let node = self.text(title, 32, 72, 30)?;
        let caption = [self.notes.as_str(), notes]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        Ok(
            json!({"id":id,"name":if name.is_empty(){"Slide"}else{&name},"background":"#FFFFFF","notes":caption,"nodes":[node]}),
        )
    }
    fn add_text(&mut self, title: &str, body: &str, notes: &str) -> Result<()> {
        // Split on Unicode scalar boundaries while preserving the 1,000 UTF-16
        // unit limit. A supplementary character must remain on one slide.
        let mut chunks = Vec::new();
        let mut start = 0;
        let mut units = 0;
        for (at, ch) in body.char_indices() {
            if units + ch.len_utf16() > 1000 {
                chunks.push(&body[start..at]);
                start = at;
                units = 0;
            }
            units += ch.len_utf16();
        }
        chunks.push(&body[start..]);
        for (i, text) in chunks.into_iter().enumerate() {
            let title = if i == 0 {
                title.into()
            } else {
                format!("{title} (continued {})", i + 1)
            };
            let mut slide = self.base(&title, notes)?;
            slide["nodes"]
                .as_array_mut()
                .unwrap()
                .push(self.text(text, 126, 350, 14)?);
            self.slides.push(slide);
        }
        Ok(())
    }
    fn add_object(&mut self, title: &str, notes: &str, kind: &str, content: Value) -> Result<()> {
        let mut slide = self.base(title, notes)?;
        slide["nodes"].as_array_mut().unwrap().push(self.node(
            kind,
            56,
            126,
            848,
            350,
            json!({(kind):content}),
        )?);
        self.slides.push(slide);
        Ok(())
    }
}
pub fn presentation(input: &Value, ctx: &mut WorkContext) -> Result<Value> {
    let artifact = Artifact::from_value(input)?;
    let a = artifact.value();
    if artifact.kind() != "slides" {
        return Err(WorkError::plain(
            "Error",
            "Legacy presentation artifact required.",
        ));
    }
    let mut deck = Deck {
        ctx,
        notes: rows(a, "sources")
            .iter()
            .map(|s| string(s, "name"))
            .collect::<Vec<_>>()
            .join("\n"),
        slides: vec![],
    };
    deck.add_text(
        artifact.title(),
        string(a, "summary"),
        "Legacy overview. Layout and wrapping are normalized to an editable presentation.",
    )?;
    for s in rows(a, "sections") {
        deck.add_text(string(s, "heading"), string(s, "body"), "")?;
    }
    for s in rows(a, "scenes") {
        let mut notes = vec![];
        if !string(s, "kicker").is_empty() {
            notes.push(format!("Kicker: {}", string(s, "kicker")));
        }
        notes.push(format!(
            "Legacy scene duration: {} seconds.",
            scalar(&s["duration"])?
        ));
        deck.add_text(string(s, "title"), string(s, "body"), &notes.join("\n"))?;
    }
    for m in rows(a, "metrics").chunks(6) {
        deck.add_object(
            "Metrics",
            "",
            "table",
            json!({"columns":["Metric","Value","Change","Detail"],"rows":metric_rows(m)}),
        )?;
    }
    for c in rows(a, "charts") {
        let notes = [
            ("unit", "Unit"),
            ("source", "Chart source"),
            ("calculation", "Calculation"),
        ]
        .into_iter()
        .filter(|(k, _)| !string(c, k).is_empty())
        .map(|(k, label)| format!("{label}: {}", string(c, k)))
        .collect::<Vec<_>>()
        .join("\n");
        deck.add_object(string(c, "title"), &notes, "chart", chart(c))?;
    }
    if let Some(table) = a.get("table") {
        let rows = rows(table, "rows");
        for i in 0..rows.len().div_ceil(8).max(1) {
            let chunk = &rows[8 * i..(8 * i + 8).min(rows.len())];
            deck.add_object(
                if i == 0 {
                    "Data table"
                } else {
                    "Data table (continued)"
                },
                "",
                "table",
                json!({"columns":table["columns"],"rows":chunk}),
            )?;
        }
    }
    let details = summaries(a).join("\n");
    if !details.is_empty() {
        let first = &mut deck.slides[0];
        first["notes"] = format!(
            "{}\n\nFull source details:\n{details}",
            string(first, "notes")
        )
        .into();
    }
    slides::validate(
        &json!({"width":960,"height":540,"slides":deck.slides}),
        &mut Default::default(),
    )
}

#[cfg(test)]
mod unicode_slide_tests {
    use super::*;

    #[test]
    fn slide_text_preserves_supplementary_characters_at_utf16_boundary() {
        let body = format!("{}😀{}", "a".repeat(999), "b".repeat(1001));
        let mut ctx = WorkContext {
            now: String::new(), ids: (0..12).map(|n| format!("fixture-{n}")).collect(), next_id: 0,
        };
        let mut deck = Deck { ctx: &mut ctx, notes: String::new(), slides: Vec::new() };
        deck.add_text("Title", &body, "").unwrap();
        let parts: Vec<_> = deck.slides.iter().map(|slide| slide["nodes"][1]["text"].as_str().unwrap()).collect();
        assert_eq!(parts.concat(), body);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|part| part.encode_utf16().count() <= 1000));
        assert!(parts[1].starts_with('😀'));
        let mut empty = Deck { ctx: &mut ctx, notes: String::new(), slides: Vec::new() };
        empty.add_text("Empty", "", "").unwrap();
        assert_eq!(empty.slides.len(), 1);
        assert_eq!(empty.slides[0]["nodes"][1]["text"], "");
    }
}
