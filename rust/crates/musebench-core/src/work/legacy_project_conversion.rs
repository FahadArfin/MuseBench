//! Independent editable copies of original Work reports and selected dashboard figures.
use super::{
    blocks,
    legacy_artifact::Artifact,
    legacy_editable::{self, chart, rows, scalar, string, strings, summaries},
    motion,
    project_conversion::Converted,
    validate_work_document, WorkContext, WorkError,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
type Result<T> = std::result::Result<T, WorkError>;
fn error(s: &str) -> WorkError {
    WorkError::plain("Error", s)
}
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Destination {
    Design,
    Slides,
    Document,
}
impl Destination {
    pub fn key(self) -> &'static str {
        match self {
            Self::Design => "design",
            Self::Slides => "slides",
            Self::Document => "document",
        }
    }
}
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Selection {
    Chart(usize),
    Table,
}
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Choice {
    Editable,
    Figure(Selection, Destination),
}
fn report(
    id: &str,
    conversion: String,
    mut losses: Vec<String>,
    mut attributions: Vec<String>,
    mut notes: Vec<String>,
) -> Result<Value> {
    let mut bytes = 0;
    for rows in [&mut attributions, &mut losses, &mut notes] {
        if rows.len() > 1000 {
            return Err(error("Conversion report exceeds the original entry limit."));
        }
        let mut seen = BTreeSet::new();
        for s in rows.iter() {
            bytes += s.len();
            if s.encode_utf16().count() > 100000
                || bytes > 1024 * 1024
                || s.chars()
                    .any(|c| c < ' ' && !matches!(c, '\r' | '\t' | '\n'))
            {
                return Err(error("Conversion report exceeds the original text limit."));
            }
        }
        rows.retain(|v| seen.insert(v.clone()));
    }
    let v = json!({"sourceItemId":id,"sourceRevision":0,"conversion":conversion,"attributions":attributions,"losses":losses,"notes":notes});
    if super::json::js_stringify(&v)?.len() > 1024 * 1024 {
        return Err(error("Conversion report exceeds the original file limit."));
    }
    Ok(v)
}
fn marked(v: &Value, keys: &[&str]) -> String {
    keys.iter()
        .filter_map(|k| v[*k].as_str().map(|s| format!("{k}: {s}")))
        .collect::<Vec<_>>()
        .join(" · ")
}
fn editable(a: &Artifact, id: &str, ctx: &mut WorkContext) -> Result<(Value, Value)> {
    let v = a.value();
    let mut losses=vec!["The original legacy artifact remains unchanged. Layout, fonts and wrapping are normalized; review the editable copy before export.".to_string()];
    let mut notes = vec![];
    let data = match a.kind() {
        "slides" => {
            losses.push("Long section text and tables are split into independently editable slides. Dense tables may need manual layout adjustment. Legacy scene timing is retained in notes, not as presentation playback timing.".into());
            legacy_editable::presentation(v, ctx)?
        }
        "document" => {
            losses.push("Legacy HTML styling is normalized to native document headings, paragraphs, lists, charts and tables. Pagination can differ.".into());
            legacy_editable::document(v, None, ctx)?
        }
        "motion" => {
            losses.push("Scene titles, body text, kickers, numeric chart data and durations remain editable. Original decorative orbit animations and automatic chart reveals are not reproduced.".into());
            if !string(v, "summary").is_empty()
                || !rows(v, "metrics").is_empty()
                || !rows(v, "sections").is_empty()
                || v.get("table").is_some()
            {
                losses.push("Overview summary, global metrics, report sections and source table remain in the original and conversion report; they are not added to motion scenes.".into());
                notes.push(format!("Legacy summary: {}", string(v, "summary")));
                for metric in rows(v, "metrics") {
                    notes.push(format!(
                        "Legacy metric: {}",
                        marked(metric, &["label", "value", "change", "detail"])
                    ));
                }
                for s in rows(v, "sections") {
                    notes.push(format!("{}\n{}", string(s, "heading"), string(s, "body")));
                }
                if let Some(table) = v.get("table") {
                    let lines = std::iter::once(&table["columns"])
                        .chain(rows(table, "rows"))
                        .map(|row| {
                            row.as_array()
                                .unwrap()
                                .iter()
                                .map(scalar)
                                .collect::<Result<Vec<_>>>()
                                .map(|s| s.join("\t"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    notes.push(format!("Legacy table:\n{}", lines.join("\n")));
                }
            }
            for c in rows(v, "charts") {
                let mut parts = vec![format!("title: {}", string(c, "title"))];
                for key in ["unit", "source", "calculation"] {
                    if !string(c, key).is_empty() {
                        parts.push(format!("{key}: {}", string(c, key)));
                    }
                }
                notes.push(format!("Chart attribution: {}", parts.join(" · ")));
            }
            motion::call("convertToMotionData", std::slice::from_ref(v), ctx)?
        }
        _ => return Err(error("Choose a dashboard chart or table.")),
    };
    let doc = json!({"version":2,"id":ctx.take_id()?,"kind":a.kind(),"title":a.title(),"revision":0,"createdAt":ctx.now,"updatedAt":ctx.now,"assets":[],"data":data});
    Ok((
        doc,
        report(
            id,
            format!("{}-v1-to-v2", a.kind()),
            losses,
            summaries(v),
            notes,
        )?,
    ))
}
fn figure(
    a: &Artifact,
    id: &str,
    which: Selection,
    dest: Destination,
    ctx: &mut WorkContext,
) -> Result<(Value, Value)> {
    if a.kind() != "dashboard" {
        return Err(error(
            "Selected chart/table conversion requires a dashboard.",
        ));
    }
    let v = a.value();
    let mut notes = vec![format!(
        "Copied from dashboard “{}” ({id}, revision 0). Values are an independent snapshot.",
        a.title()
    )];
    let (kind, title, content) = match which {
        Selection::Chart(i) => {
            let c = rows(v, "charts")
                .get(i)
                .ok_or_else(|| error("Selected chart does not exist."))?;
            for (k, l) in [
                ("source", "Source"),
                ("calculation", "Calculation"),
                ("unit", "Unit"),
            ] {
                if !string(c, k).is_empty() {
                    notes.push(format!("{l}: {}", string(c, k)));
                }
            }
            ("chart", string(c, "title").to_owned(), chart(c))
        }
        Selection::Table => (
            "table",
            format!("{} — data", a.title()),
            v.get("table")
                .ok_or_else(|| error("Selected table does not exist."))?
                .clone(),
        ),
    };
    notes.extend(summaries(v));
    let attribution = notes.join("\n");
    let project = ctx.take_id()?;
    let data = match dest {
        Destination::Document => {
            let objid = ctx.take_id()?;
            let obj = if kind == "table" {
                let mut contents = strings(&content)?;
                contents["id"] = objid.into();
                contents["type"] = "table".into();
                contents
            } else {
                json!({"type":"chart","chart":content,"id":objid})
            };
            let mut data = blocks::create(None, ctx)?;
            data["blocks"] = json!([{"id":ctx.take_id()?,"type":"heading","level":1,"runs":[{"text":title}]},obj,{"id":ctx.take_id()?,"type":"paragraph","runs":[{"text":attribution}]}]);
            data
        }
        Destination::Design | Destination::Slides => {
            let mut node = |kind: &str, y: i32, h: i32, extra: Value| -> Result<Value> {
                let mut n = json!({"id":ctx.take_id()?,"type":kind,"x":64,"y":y,"width":1152,"height":h,"rotation":0,"opacity":1,"locked":false,"hidden":false});
                n.as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().unwrap().clone());
                Ok(n)
            };
            let nodes = vec![
                node(
                    "text",
                    40,
                    64,
                    json!({"text":title,"style":{"fontSize":32,"color":"#152238"}}),
                )?,
                node(kind, 132, 400, json!({(kind):content}))?,
                node(
                    "text",
                    560,
                    112,
                    json!({"text":attribution,"style":{"fontSize":14,"color":"#43516a"}}),
                )?,
            ];
            let surface = ctx.take_id()?;
            if dest == Destination::Slides {
                json!({"width":1280,"height":720,"slides":[{"id":surface,"name":title,"background":"#ffffff","nodes":nodes,"notes":attribution}]})
            } else {
                json!({"artboards":[{"id":surface,"name":title,"width":1280,"height":720,"background":"#ffffff","nodes":nodes}],"activeArtboardId":surface})
            }
        }
    };
    let doc = json!({"version":2,"id":project,"kind":dest.key(),"title":title,"revision":0,"createdAt":ctx.now,"updatedAt":ctx.now,"assets":[],"data":data});
    Ok((doc,report(id,format!("dashboard-{kind}-to-{}",dest.key()),vec!["Only the selected chart or table is copied; the original artifact remains unchanged.".into()],summaries(v),vec![])?))
}
pub fn convert(a: &Artifact, id: &str, choice: Choice, ctx: &mut WorkContext) -> Result<Converted> {
    if !super::super::protocol::valid_identifier(id) {
        return Err(error("Invalid source item identity."));
    }
    let (document, report) = match choice {
        Choice::Editable => editable(a, id, ctx)?,
        Choice::Figure(s, d) => figure(a, id, s, d, ctx)?,
    };
    Ok(Converted {
        document: validate_work_document(&document)?,
        report,
    })
}
