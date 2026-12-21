#[path = "document_fields.rs"]
pub mod fields;
#[path = "document_page_settings.rs"]
pub mod page;
use super::super::super::{WorkContext, blocks};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Insert {
    Paragraph,
    Heading,
    List,
    Table,
    Chart,
    PageBreak,
}
impl Insert {
    pub const ALL: [Self; 6] = [
        Self::Paragraph,
        Self::Heading,
        Self::List,
        Self::Table,
        Self::Chart,
        Self::PageBreak,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Paragraph => "Paragraph",
            Self::Heading => "Heading",
            Self::List => "List",
            Self::Table => "Table",
            Self::Chart => "Chart",
            Self::PageBreak => "Page break",
        }
    }
    fn block(self, ctx: &mut WorkContext) -> Option<Value> {
        let id = ctx.take_id().ok()?;
        Some(match self {
            Self::Paragraph => json!({"id":id,"type":"paragraph","runs":[{"text":""}]}),
            Self::Heading => {
                json!({"id":id,"type":"heading","level":1,"runs":[{"text":"Heading"}]})
            }
            Self::List => {
                json!({"id":id,"type":"list","ordered":false,"items":[{"id":ctx.take_id().ok()?,"runs":[{"text":"List item"}]}]})
            }
            Self::Table => {
                json!({"id":id,"type":"table","columns":["Column 1","Column 2"],"rows":[["",""]]})
            }
            Self::Chart => {
                json!({"id":id,"type":"chart","chart":{"type":"bar","labels":["First","Second","Third"],"values":[20,45,30],"title":"Chart"}})
            }
            Self::PageBreak => json!({"id":id,"type":"pageBreak"}),
        })
    }
}
#[derive(Clone, Debug)]
pub enum Change {
    Field(fields::Edit),
    FitImage(fields::ImageFit),
    Rich(fields::rich::Edit),
    Page(Box<page::Edit>),
    Insert { after: Option<String>, kind: Insert },
    Delete(String),
    Heading(String, u8),
    Numbered(String, bool),
    ListItem(String),
    TableRow(String),
    TableColumn(String),
    ChartType(String, bool),
    ChartStacked(String, bool),
    ChartHorizontal(String, bool),
    ChartAddSeries(String),
}
impl Change {
    pub fn ids(&self) -> usize {
        match self {
            Self::Rich(edit) => edit.ids(),
            Self::Insert {
                kind: Insert::List, ..
            } => 2,
            Self::Insert { .. } | Self::ListItem(_) => 1,
            _ => 0,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Block {
    pub fields: fields::Fields,
    pub id: String,
    pub kind: String,
    pub label: String,
    pub level: Option<u64>,
    pub ordered: Option<bool>,
    pub chart_line: Option<bool>,
    pub chart_horizontal: bool,
    pub chart_stacked: bool,
    pub chart_series: usize,
}
#[derive(Clone, Debug)]
pub struct Document {
    pub blocks: Vec<Block>,
    pub sheets: Option<fields::table::workbook::Sheets>,
    pub has_tables: bool,
    pub more: bool,
    pub page: page::Settings,
}
impl Document {
    pub fn read(data: &Value, page: usize) -> Option<Self> {
        let all = data["blocks"].as_array()?;
        let mut blocks = Vec::new();
        for (i, b) in all.iter().enumerate().skip(page.checked_mul(10)?).take(10) {
            let kind = b["type"].as_str()?;
            let label = b["runs"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|r| r["text"].as_str())
                .or_else(|| b["chart"]["title"].as_str())
                .or_else(|| b["alt"].as_str())
                .unwrap_or("");
            let label = label
                .chars()
                .take(60)
                .collect::<String>()
                .replace(['\r', '\n', '\t'], " ");
            blocks.push(Block {
                fields: fields::Fields::new(b)?,
                id: b["id"].as_str()?.into(),
                kind: kind.into(),
                label: format!(
                    "{} · {}{}",
                    i + 1,
                    kind,
                    if label.is_empty() {
                        String::new()
                    } else {
                        format!(" · {label}")
                    }
                ),
                level: b["level"].as_u64(),
                ordered: b["ordered"].as_bool(),
                chart_line: b["chart"]["type"].as_str().map(|ty| ty == "line"),
                chart_horizontal: b["chart"]["type"] == "horizontalBar",
                chart_stacked: b["chart"]["grouping"] == "stacked",
                chart_series: 1 + b["chart"]["additionalSeries"].as_array().map_or(0, Vec::len),
            });
        }
        Some(Self {
            blocks,
            sheets: None,
            has_tables: all.iter().any(|block| block["type"] == "table"),
            more: all.len() > page.saturating_add(1).saturating_mul(10),
            page: page::Settings::read(&data["page"])?,
        })
    }
    pub fn permits(&self, op: &Change) -> bool {
        let (id, filter): (&str, &str) = match op {
            Change::Page(edit) => return edit.matches(&self.page),
            Change::FitImage(edit) => return self.blocks.iter().any(|b| {
                b.id == edit.id && b.fields.fit_image(&self.page).as_ref() == Some(edit)
            }),
            Change::Rich(edit) => return self.blocks.iter().any(|b| edit.matches(&b.fields)),
            Change::Field(edit) => {
                return self
                    .blocks
                    .iter()
                    .any(|b| b.id == edit.field.block && b.fields.permits(edit));
            }
            Change::Insert { after: None, .. } => return true,
            Change::Insert {
                after: Some(id), ..
            }
            | Change::Delete(id) => (id, ""),
            Change::Heading(id, level) => {
                if !(1..=6).contains(level) {
                    return false;
                }
                (id, "heading")
            }
            Change::Numbered(id, _) | Change::ListItem(id) => (id, "list"),
            Change::TableRow(id) | Change::TableColumn(id) => (id, "table"),
            Change::ChartType(id, _) | Change::ChartStacked(id, _)
            | Change::ChartHorizontal(id, _) | Change::ChartAddSeries(id) => (id, "chart"),
        };
        self.blocks.iter().any(|b| {
            b.id == id
                && (filter.is_empty() || b.kind == filter)
                && match op {
                    Change::Heading(_, n) => b.level != Some(u64::from(*n)),
                    Change::Numbered(_, n) => b.ordered != Some(*n),
                    Change::ChartType(_, n) => b.chart_line != Some(*n),
                    Change::ChartStacked(_, n) => b.chart_line == Some(false) && b.chart_stacked != *n,
                    Change::ChartHorizontal(_, n) => b.chart_line == Some(false) && b.chart_horizontal != *n,
                    Change::ChartAddSeries(_) => b.chart_series < 8,
                    _ => true,
                }
        })
    }
}
pub fn apply(data: &mut Value, change: &Change, ctx: &mut WorkContext) -> Option<()> {
    let mut following = None;
    let op = match change {
        Change::Page(edit) => edit.operation(&data["page"])?,
        Change::Insert { after, kind } => {
            let mut op = json!({"type":"insertBlock","block":kind.block(ctx)?});
            if let Some(after) = after {
                op["afterId"] = json!(after);
            }
            op
        }
        Change::Delete(id) => json!({"type":"deleteBlock","blockId":id}),
        other => {
            let id: &str = match other {
                Change::Rich(edit) => edit.id(),
                Change::Field(edit) => &edit.field.block,
                Change::FitImage(edit) => &edit.id,
                Change::Heading(id, _)
                | Change::Numbered(id, _)
                | Change::ListItem(id)
                | Change::TableRow(id)
                | Change::TableColumn(id)
                | Change::ChartType(id, _) | Change::ChartStacked(id, _)
                | Change::ChartHorizontal(id, _) | Change::ChartAddSeries(id) => id,
                _ => return None,
            };
            let mut block = data["blocks"]
                .as_array()?
                .iter()
                .find(|b| b["id"] == id)?
                .clone();
            match other {
                Change::Field(edit) => fields::replace(&mut block, edit)?,
                Change::FitImage(edit) => edit.apply(&mut block, &page::Settings::read(&data["page"])?)?,
                Change::Rich(edit) => edit.apply(&mut block, ctx, &mut following)?,
                Change::Heading(_, n) => block["level"] = json!(n),
                Change::Numbered(_, n) => block["ordered"] = json!(n),
                Change::ListItem(_) => block["items"]
                    .as_array_mut()?
                    .push(json!({"id":ctx.take_id().ok()?,"runs":[{"text":"New item"}]})),
                Change::TableRow(_) => {
                    let row =
                        vec![Value::String(String::new()); block["columns"].as_array()?.len()];
                    block["rows"].as_array_mut()?.push(Value::Array(row));
                }
                Change::TableColumn(_) => {
                    let cols = block["columns"].as_array_mut()?;
                    cols.push(format!("Column {}", cols.len() + 1).into());
                    for r in block["rows"].as_array_mut()? {
                        r.as_array_mut()?.push("".into());
                    }
                }
                Change::ChartType(_, line) => {
                    if *line { block["chart"].as_object_mut()?.remove("grouping"); }
                    block["chart"]["type"] = if *line { "line" } else { "bar" }.into();
                }
                Change::ChartStacked(_, stacked) => {
                    if block["chart"]["type"] == "line" { return None; }
                    if *stacked { block["chart"]["grouping"] = "stacked".into(); }
                    else { block["chart"].as_object_mut()?.remove("grouping"); }
                }
                Change::ChartHorizontal(_, horizontal) => {
                    if block["chart"]["type"] == "line" { return None; }
                    block["chart"]["type"] = if *horizontal { "horizontalBar" } else { "bar" }.into();
                }
                Change::ChartAddSeries(_) => {
                    let n = block["chart"]["labels"].as_array()?.len();
                    let extra = block["chart"].as_object_mut()?.entry("additionalSeries")
                        .or_insert_with(|| json!([])).as_array_mut()?;
                    if extra.len() >= 7 { return None; }
                    extra.push(json!({"seriesName":format!("Series {}", extra.len() + 2), "values":vec![0; n]}));
                }
                _ => return None,
            }
            json!({"type":"replaceBlock","blockId":id,"block":block})
        }
    };
    let mut result = blocks::call("applyDocumentOperation", &[data.clone(), op], ctx).ok()?;
    // Publish neither half unless the complete document validates and paginates.
    if let Some(block) = following {
        let Change::Rich(edit) = change else { return None };
        let insert = json!({"type":"insertBlock", "afterId":edit.id(), "block":block});
        result = blocks::call("applyDocumentOperation", &[result, insert], ctx).ok()?;
    }
    blocks::pagination::paginate(&result).ok()?;
    *data = result;
    Some(())
}

#[cfg(test)]
mod image_tests {
    use super::*;
    use super::super::{Action, apply as manage};

    fn sample() -> Value {
        json!({
            "page":{"width":500,"height":312,"marginTop":50,"marginBottom":50,
                    "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":true},
            "blocks":[{"id":"photo","type":"image","assetId":"asset-1","width":800,"height":600,
                       "alt":"Lake","source":{"label":"Field notes","url":"https://example.org"}}]
        })
    }

    #[test]
    fn document_image_dimensions_preserve_citations_and_reject_invalid_or_stale_values() {
        let mut data = sample();
        let doc = Document::read(&data, 0).unwrap();
        let fields = &doc.blocks[0].fields;
        assert_eq!(fields.count(), 5);
        assert_eq!(fields.at(0).unwrap().text, "Lake");
        assert_eq!(fields.at(1).unwrap().text, "Field notes");
        assert_eq!(fields.at(2).unwrap().text, "https://example.org");
        let width = fields.at(3).unwrap();
        let height = fields.at(4).unwrap();
        for value in ["", "0", "0.99", "-1", "2401", "NaN", "inf", "800.0"] {
            assert!(width.change(fields::Replacement::Text(value.into())).is_none());
        }
        for (field, value) in [(width, "320.5"), (height, "2400")] {
            let change = Change::Field(field.change(fields::Replacement::Text(value.into())).unwrap());
            assert!(doc.permits(&change));
            let action = Action::Document(change);
            manage("document", &mut data, &action, vec![]).unwrap();
            assert!(manage("document", &mut data, &action, vec![]).is_none());
        }
        let mut expected = sample();
        expected["blocks"][0]["width"] = json!(320.5);
        expected["blocks"][0]["height"] = json!(2400.0);
        assert_eq!(data, expected);
    }

    #[test]
    fn document_image_fit_respects_margins_spacing_and_current_asset() {
        let mut data = sample();
        let doc = Document::read(&data, 0).unwrap();
        let fit = doc.blocks[0].fields.fit_image(&doc.page).unwrap();
        let [width, height] = fit.size();
        assert_eq!(height, 200.0);
        assert!((width / height - 4.0 / 3.0).abs() < 1e-10);
        let change = Change::FitImage(fit);
        assert!(doc.permits(&change));
        let action = Action::Document(change);
        let mut stale = data.clone();
        stale["blocks"][0]["assetId"] = json!("asset-2");
        assert!(manage("document", &mut stale, &action, vec![]).is_none());
        stale = data.clone();
        stale["page"]["marginRight"] = json!(60);
        assert!(manage("document", &mut stale, &action, vec![]).is_none());
        manage("document", &mut data, &action, vec![]).unwrap();
        let fitted = Document::read(&data, 0).unwrap();
        assert!(fitted.blocks[0].fields.fit_image(&fitted.page).is_none());
        assert_eq!(data["blocks"][0]["assetId"], "asset-1");
        assert_eq!(data["blocks"][0]["source"], sample()["blocks"][0]["source"]);
    }

    #[test]
    fn document_image_fit_handles_width_limit_and_extreme_aspect() {
        let mut data = sample();
        data["blocks"][0]["height"] = json!(200);
        let doc = Document::read(&data, 0).unwrap();
        assert_eq!(doc.blocks[0].fields.fit_image(&doc.page).unwrap().size(), [400.0, 100.0]);
        data["blocks"][0]["height"] = json!(1);
        let doc = Document::read(&data, 0).unwrap();
        assert!(doc.blocks[0].fields.fit_image(&doc.page).is_none());
    }
}

#[cfg(test)]
#[test]
fn word_chart_series_are_independently_editable() {
    let mut data = json!({"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,
        "marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"plot","type":"chart","chart":{"type":"bar","labels":["A","B"],"values":[2,3]}}]});
    let mut ctx = WorkContext { now: String::new(), ids: vec![], next_id: 0 };
    for change in [Change::ChartAddSeries("plot".into()), Change::ChartStacked("plot".into(), true),
        Change::ChartHorizontal("plot".into(), true)] {
        assert!(Document::read(&data, 0).unwrap().permits(&change));
        apply(&mut data, &change, &mut ctx).unwrap();
    }
    for (offset, text) in [(2, "Net costs"), (5, "-7.5")] {
        let view = Document::read(&data, 0).unwrap();
        let field = view.blocks[0].fields.at(offset).unwrap();
        let edit = field.change(fields::Replacement::Text(text.into())).unwrap();
        apply(&mut data, &Change::Field(edit), &mut ctx).unwrap();
    }
    let chart = &data["blocks"][0]["chart"];
    assert_eq!(chart["type"], "horizontalBar");
    assert_eq!(chart["grouping"], "stacked");
    assert_eq!(chart["values"], json!([2,3]));
    assert_eq!(chart["additionalSeries"][0]["values"][0], -7.5);
    assert_eq!(chart["additionalSeries"][0]["seriesName"], "Net costs");
    apply(&mut data, &Change::ChartType("plot".into(), true), &mut ctx).unwrap();
    assert!(data["blocks"][0]["chart"].get("grouping").is_none());
}
