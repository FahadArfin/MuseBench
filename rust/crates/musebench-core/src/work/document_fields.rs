use crate::work::json::js_stringify;
use serde_json::{Value, json};
use std::sync::Arc;

#[path = "work_table.rs"]
pub mod table;
#[path = "document_rich_text.rs"]
pub mod rich;

/// The block comes from an already validated, size-limited saved revision.
/// Share it with the read-only view and project only the requested control.
#[derive(Clone, Debug)]
pub struct Fields {
    block: Arc<Value>,
    count: usize,
    list_ends: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Code,
    Strike,
}
impl Mark {
    pub const ALL: [Self; 5] = [Self::Bold, Self::Italic, Self::Underline, Self::Code, Self::Strike];
    pub fn label(self) -> &'static str {
        match self {
            Self::Bold => "Bold",
            Self::Italic => "Italic",
            Self::Underline => "Underline",
            Self::Code => "Code",
            Self::Strike => "Strikethrough",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Underline => "underline",
            Self::Code => "code",
            Self::Strike => "strike",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    Run { item: Option<usize>, run: usize },
    Column(usize),
    Cell(usize, usize),
    ChartTitle,
    ChartLabel(usize),
    ChartValue(usize, usize),
    ChartSeries(usize),
    ImageAlt,
    ImageWidth,
    ImageHeight,
    SourceLabel,
    SourceUrl,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub block: String,
    pub offset: usize,
    pub label: String,
    pub text: String,
    key: Key,
    marks: Option<[bool; 5]>,
}
#[derive(Clone, Debug)]
pub enum Replacement {
    Text(String),
    Rich { text: String, marks: [bool; 5] },
}
#[derive(Clone, Debug)]
pub struct Edit {
    pub field: Field,
    pub replacement: Replacement,
}

/// A single block replacement, tied to the image and page measurements used
/// for the preview. The image asset itself is never transformed or rewritten.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageFit {
    pub(super) id: String,
    asset: String,
    before: [f64; 2],
    content: [f64; 2],
    after: [f64; 2],
}
impl ImageFit {
    pub fn size(&self) -> [f64; 2] {
        self.after
    }
    pub(super) fn apply(&self, block: &mut Value, page: &super::page::Settings) -> Option<()> {
        if Fields::new(block)?.fit_image(page).as_ref() != Some(self) {
            return None;
        }
        block["width"] = json!(self.after[0]);
        block["height"] = json!(self.after[1]);
        Some(())
    }
}
impl Field {
    pub fn column_heading(&self) -> bool {
        matches!(self.key, Key::Column(_))
    }
    pub fn run_marks(&self) -> Option<[bool; 5]> {
        self.marks
    }
    pub fn permitted_text(&self, s: &str) -> bool {
        let size = s.encode_utf16().count();
        match self.key {
            Key::Run { .. } => size <= 100000,
            Key::Column(_) | Key::Cell(_, _) => size <= 10000,
            Key::ChartLabel(_) | Key::ChartSeries(_) | Key::ChartTitle | Key::SourceLabel => size <= 1000,
            Key::ImageAlt => size <= 2000,
            Key::ImageWidth | Key::ImageHeight => image_points(s).is_some(),
            Key::SourceUrl => {
                size <= 2048
                    && (s.is_empty()
                        || s.get(..7)
                            .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
                        || s.get(..8)
                            .is_some_and(|p| p.eq_ignore_ascii_case("https://")))
            }
            Key::ChartValue(_, _) => chart_number(s).is_some(),
        }
    }
    pub fn text_hint(&self) -> &'static str {
        match self.key {
            Key::ChartValue(_, _) => "Enter a number between −1 trillion and 1 trillion.",
            Key::SourceUrl => {
                "Enter a complete HTTP or HTTPS source URL of up to 2,048 characters, or clear the field."
            }
            Key::Column(_) | Key::Cell(_, _) => "The table field allows 10,000 characters.",
            Key::Run { .. } => "The text run allows 100,000 characters.",
            Key::ImageAlt => "The image description allows 2,000 characters.",
            Key::ImageWidth | Key::ImageHeight => "Enter a size from 1 to 2,400 points.",
            _ => "The field allows 1,000 characters.",
        }
    }
    pub fn change(&self, replacement: Replacement) -> Option<Edit> {
        let changed = match &replacement {
            Replacement::Text(t) => {
                self.permitted_text(t)
                    && match self.key {
                        Key::ChartValue(_, _) => chart_number(t) != chart_number(&self.text),
                        Key::ImageWidth | Key::ImageHeight => image_points(t) != image_points(&self.text),
                        _ => *t != self.text,
                    }
            }
            Replacement::Rich { text, marks } => self
                .marks
                .is_some_and(|v| self.permitted_text(text) && (v != *marks || self.text != *text)),
        };
        changed.then(|| Edit {
            field: self.clone(),
            replacement,
        })
    }
}
fn image_points(s: &str) -> Option<f64> {
    let value = s.trim().parse::<f64>().ok()?;
    (1.0..=2400.0).contains(&value).then_some(value)
}
fn chart_series_mut(block: &mut Value, index: usize) -> Option<&mut Value> {
    let chart = block.get_mut("chart")?;
    if index == 0 { Some(chart) } else { chart.get_mut("additionalSeries")?.get_mut(index - 1) }
}

fn chart_number(s: &str) -> Option<f64> {
    // The source numeric input commits Number(value), including zero on clear.
    let n = if s.is_empty() {
        0.0
    } else {
        s.parse::<f64>().ok()?
    };
    ((-1e12..=1e12).contains(&n)).then_some(n)
}
impl Fields {
    pub(super) fn new(block: &Value) -> Option<Self> {
        let mut list_ends = Vec::new();
        let count = match block["type"].as_str()? {
            "paragraph" | "heading" => block["runs"].as_array()?.len().max(1),
            "list" => {
                let mut total = 0;
                for item in block["items"].as_array()? {
                    total += item["runs"].as_array()?.len().max(1);
                    list_ends.push(total);
                }
                total
            }
            "table" => block["columns"].as_array()?.len() * (1 + block["rows"].as_array()?.len()),
            "chart" => {
                let chart = &block["chart"];
                let extra = chart["additionalSeries"].as_array().map_or(0, Vec::len);
                let names = if extra > 0 { extra + 1 } else { 0 };
                1 + names + (2 + extra) * chart["labels"].as_array()?.len()
            }
            "image" => 3,
            "pageBreak" => 0,
            _ => return None,
        };
        Some(Self {
            block: Arc::new(block.clone()),
            count: count + 2,
            list_ends,
        })
    }
    pub fn count(&self) -> usize {
        self.count
    }
    pub fn is_table(&self) -> bool {
        self.block["type"] == "table"
    }
    pub fn fit_image(&self, page: &super::page::Settings) -> Option<ImageFit> {
        let b = &self.block;
        if b["type"] != "image" { return None; }
        let width = b["width"].as_f64()?;
        let height = b["height"].as_f64()?;
        let [max_width, content_height] = page.content_size();
        // Image pagination reserves twelve points of block spacing.
        let max_height = content_height - 12.0;
        let scale = (max_width / width).min(max_height / height);
        if scale >= 1.0 { return None; }
        let after = [(width * scale).min(max_width), (height * scale).min(max_height)];
        if !after.iter().all(|n| (1.0..=2400.0).contains(n)) { return None; }
        Some(ImageFit {
            id: b["id"].as_str()?.into(),
            asset: b["assetId"].as_str()?.into(),
            before: [width, height],
            content: [max_width, content_height],
            after,
        })
    }
    pub fn at(&self, offset: usize) -> Option<Field> {
        let b = &self.block;
        if offset >= self.count {
            return None;
        }
        // Keep the existing image alt and citation offsets stable.
        let source_start = if b["type"] == "image" { 1 } else { self.count - 2 };
        let (key, label) = if offset == source_start {
            (Key::SourceLabel, "Source label".into())
        } else if offset == source_start + 1 {
            (Key::SourceUrl, "Source URL".into())
        } else {
            match b["type"].as_str()? {
                "paragraph" | "heading" => (
                    Key::Run {
                        item: None,
                        run: offset,
                    },
                    format!("Text run {}", offset + 1),
                ),
                "list" => {
                    let item = self.list_ends.partition_point(|&end| end <= offset);
                    let run = offset - item.checked_sub(1).map_or(0, |i| self.list_ends[i]);
                    (
                        Key::Run {
                            item: Some(item),
                            run,
                        },
                        format!("List item {}, text run {}", item + 1, run + 1),
                    )
                }
                "table" => {
                    let cols = b["columns"].as_array()?.len();
                    if offset < cols {
                        (
                            Key::Column(offset),
                            format!("Column {} heading", offset + 1),
                        )
                    } else {
                        let row = offset / cols - 1;
                        let col = offset % cols;
                        (
                            Key::Cell(row, col),
                            format!("Row {}, column {}", row + 1, col + 1),
                        )
                    }
                }
                "chart" if offset == 0 => (Key::ChartTitle, "Chart title".into()),
                "chart" if b["chart"]["additionalSeries"].is_array() => {
                    let count = 1 + b["chart"]["additionalSeries"].as_array()?.len();
                    if offset <= count {
                        (Key::ChartSeries(offset - 1), format!("Series {offset} name"))
                    } else {
                        let cell = offset - count - 1;
                        let row = cell / (count + 1);
                        let column = cell % (count + 1);
                        if column == 0 {
                            (Key::ChartLabel(row), format!("Chart label {}", row + 1))
                        } else {
                            (Key::ChartValue(column - 1, row), format!("Series {column} · value {}", row + 1))
                        }
                    }
                }
                "chart" if offset % 2 == 1 => (
                    Key::ChartLabel(offset / 2),
                    format!("Chart label {}", 1 + offset / 2),
                ),
                "chart" => (
                    Key::ChartValue(0, (offset - 1) / 2),
                    format!("Chart value {}", offset / 2),
                ),
                "image" if offset == 0 => (Key::ImageAlt, "Alternative text".into()),
                "image" if offset == 3 => (Key::ImageWidth, "Image width (pt)".into()),
                "image" if offset == 4 => (Key::ImageHeight, "Image height (pt)".into()),
                _ => return None,
            }
        };
        let (value, marks) = match key {
            Key::Run { item, run } => {
                let arr = item
                    .map_or(&b["runs"], |i| &b["items"][i]["runs"])
                    .as_array()?;
                if arr.is_empty() {
                    (String::new(), Some([false; 5]))
                } else {
                    let value = arr.get(run)?;
                    (
                        value["text"].as_str()?.into(),
                        Some(Mark::ALL.map(|m| value[m.key()] == true)),
                    )
                }
            }
            Key::Column(i) => (b["columns"][i].as_str()?.into(), None),
            Key::Cell(r, c) => {
                let cell = &b["rows"][r][c];
                let value = match cell {
                    Value::String(text) => text.clone(),
                    Value::Number(_) | Value::Bool(_) => js_stringify(cell).ok()?,
                    Value::Null => String::new(),
                    _ => return None,
                };
                (value, None)
            },
            Key::ChartTitle => (b["chart"]["title"].as_str().unwrap_or("").into(), None),
            Key::ChartLabel(i) => (b["chart"]["labels"][i].as_str()?.into(), None),
            Key::ChartValue(index, i) => {
                let series = if index == 0 { &b["chart"] } else { &b["chart"]["additionalSeries"][index - 1] };
                (js_stringify(series["values"].get(i)?).ok()?, None)
            }
            Key::ChartSeries(index) => {
                let series = if index == 0 { &b["chart"] } else { &b["chart"]["additionalSeries"][index - 1] };
                (series["seriesName"].as_str().unwrap_or("").into(), None)
            }
            Key::ImageAlt => (b["alt"].as_str()?.into(), None),
            Key::ImageWidth => (js_stringify(&b["width"]).ok()?, None),
            Key::ImageHeight => (js_stringify(&b["height"]).ok()?, None),
            Key::SourceLabel => (b["source"]["label"].as_str().unwrap_or("").into(), None),
            Key::SourceUrl => (b["source"]["url"].as_str().unwrap_or("").into(), None),
        };
        Some(Field {
            block: b["id"].as_str()?.into(),
            offset,
            label,
            text: value,
            key,
            marks,
        })
    }
    pub fn permits(&self, edit: &Edit) -> bool {
        self.at(edit.field.offset).as_ref() == Some(&edit.field)
            && edit.field.change(edit.replacement.clone()).is_some()
    }
}
pub(super) fn replace(block: &mut Value, edit: &Edit) -> Option<()> {
    if !Fields::new(block)?.permits(edit) {
        return None;
    }
    let text = match &edit.replacement {
        Replacement::Text(t) => Some(t.as_str()),
        _ => None,
    };
    match edit.field.key {
        Key::Run { item, run } => {
            let arr = if let Some(i) = item {
                &mut block["items"][i]["runs"]
            } else {
                &mut block["runs"]
            }
            .as_array_mut()?;
            if arr.is_empty() {
                arr.push(json!({"text":""}));
            }
            let value = arr.get_mut(run)?;
            match &edit.replacement {
                Replacement::Text(t) => value["text"] = t.clone().into(),
                Replacement::Rich { text, marks } => {
                    value["text"] = text.clone().into();
                    let before = edit.field.run_marks()?;
                    for m in Mark::ALL {
                        let index = m as usize;
                        if before[index] != marks[index] {
                            if marks[index] {
                                value[m.key()] = true.into();
                            } else {
                                value.as_object_mut()?.remove(m.key());
                            }
                        }
                    }
                }
            }
        }
        Key::Column(i) => block["columns"][i] = text?.into(),
        Key::Cell(r, c) => block["rows"][r][c] = text?.into(),
        Key::ChartTitle => block["chart"]["title"] = text?.into(),
        Key::ChartLabel(i) => block["chart"]["labels"][i] = text?.into(),
        Key::ChartValue(index, i) => {
            let series = chart_series_mut(block, index)?;
            *series["values"].get_mut(i)? = json!(chart_number(text?)?);
        }
        Key::ChartSeries(index) => chart_series_mut(block, index)?["seriesName"] = text?.into(),
        Key::ImageAlt => block["alt"] = text?.into(),
        Key::ImageWidth => block["width"] = json!(image_points(text?)?),
        Key::ImageHeight => block["height"] = json!(image_points(text?)?),
        Key::SourceLabel => block["source"]["label"] = text?.into(),
        Key::SourceUrl => {
            let label = block["source"]["label"].as_str().unwrap_or("").to_owned();
            block["source"] = if text?.is_empty() {
                json!({"label":label})
            } else {
                json!({"label":label,"url":text?})
            };
        }
    }
    Some(())
}

/// Scene tables nest rows and columns under "table". Reuse the bounded field
/// projection while keeping document-only source fields out of the slide UI.
pub fn scene_fields(node: &Value) -> Option<Fields> {
    Fields::new(&scene_block(node)?)
}

fn scene_block(node: &Value) -> Option<Value> {
    let id = node["id"].as_str()?;
    match node["type"].as_str()? {
        "chart" => Some(json!({"id":id,"type":"chart","chart":node["chart"]})),
        "table" => Some(json!({"id":id,"type":"table","columns":node["table"]["columns"],"rows":node["table"]["rows"]})),
        _ => None,
    }
}

pub(crate) fn replace_scene(node: &mut Value, edit: &Edit) -> Option<()> {
    let mut block = scene_block(node)?;
    if edit.field.offset >= Fields::new(&block)?.count().checked_sub(2)? { return None; }
    replace(&mut block, edit)?;
    match node["type"].as_str()? {
        "chart" => node["chart"] = block["chart"].take(),
        "table" => {
            node["table"]["columns"] = block["columns"].take();
            node["table"]["rows"] = block["rows"].take();
        },
        _ => return None,
    }
    Some(())
}
