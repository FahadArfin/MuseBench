//! Text projection of saved creative surfaces. Assets are labels only.
use super::{
    creative_edit::{editable_node, multiline_text, surfaces},
    document_preview::{DocumentPage, EditableParagraph},
    json::js_stringify,
    limits::MAX_DOCUMENT_BYTES,
    validate_work_document,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub struct CreativePage {
    pub text_index: usize,
    pub controls: super::creative_edit::controls::Controls,
    pub page: DocumentPage,
    pub slide_id: Option<String>,
    pub notes: Option<String>,
    pub has_captions: bool,
    pub insert_targets: Vec<super::creative_edit::insert::TextTarget>,
}
const MAX_PAGE: usize = 50_000;
fn array(value: &Value) -> Option<&[Value]> {
    value.as_array().map(Vec::as_slice)
}
fn string(value: &Value) -> Option<&str> {
    value.as_str()
}
fn joined(values: &Value) -> Option<String> {
    Some(
        array(values)?
            .iter()
            .map(|cell| cell.as_str().map(str::to_owned).or_else(|| num(cell)))
            .collect::<Option<Vec<_>>>()?
            .join(" | "),
    )
}
fn num(value: &Value) -> Option<String> {
    value.as_f64()?;
    js_stringify(value).ok()
}

// Number((ticks / timebase).toFixed(3)) uses the actual binary64 quotient and
// rounds a midpoint toward the higher integer. For example, .0625 becomes .063.
fn seconds(ticks: f64, timebase: f64) -> Option<String> {
    let value = ticks / timebase;
    if !value.is_finite() || value < 0. {
        return None;
    }
    if value == 0. {
        return Some("0 s".into());
    }
    let bits = value.to_bits();
    let scaled = (((bits & ((1u64 << 52) - 1)) | (1u64 << 52)) as u128) * 1000;
    let exponent = ((bits >> 52) & 0x7ff) as i32 - 1023 - 52;
    let millis = if exponent >= 0 {
        scaled.checked_mul(1u128.checked_shl(exponent as u32)?)?
    } else if exponent <= -128 {
        0
    } else {
        (scaled + (1u128 << (-exponent - 1))) >> (-exponent)
    };
    let decimal = format!("{}.{:03}", millis / 1000, millis % 1000);
    Some(format!(
        "{} s",
        decimal.trim_end_matches('0').trim_end_matches('.')
    ))
}
struct Lines {
    text: String,
    count: usize,
}
impl Lines {
    fn new() -> Self {
        Self {
            text: String::new(),
            count: 0,
        }
    }
    fn push(&mut self, line: &str) -> Option<()> {
        if self.text.len() + line.len() + 1 > MAX_DOCUMENT_BYTES {
            return None;
        }
        if self.count > 0 {
            self.text.push('\n');
        }
        self.text.push_str(line);
        self.count += 1;
        Some(())
    }
}
fn scene(
    out: &mut Lines,
    nodes: &[Value],
    assets: &HashMap<&str, &str>,
    animated: bool,
) -> Option<()> {
    for n in nodes {
        if n["hidden"] == true || !animated && n["opacity"].as_f64() == Some(0.) {
            continue;
        }
        match string(&n["type"])? {
            "text" => {
                let t = super::scene::numbered_text(n);
                if !t.is_empty() {
                    out.push(&t)?;
                }
            }
            "image" => out.push(&format!(
                "[Image: {}]",
                assets
                    .get(string(&n["assetId"])?)
                    .filter(|s| !s.is_empty())
                    .copied()
                    .unwrap_or("unnamed image")
            ))?,
            "shape" => out.push(&format!(
                "[Shape: {}]",
                n["shape"].as_str().unwrap_or("rect")
            ))?,
            "table" => {
                let table = &n["table"];
                out.push(&joined(&table["columns"])?)?;
                for row in array(&table["rows"])? {
                    out.push(&joined(row)?)?;
                }
            }
            "chart" => {
                let chart = &n["chart"];
                out.push(&format!(
                    "[Chart: {}]",
                    chart["title"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or(chart["type"].as_str())?
                ))?;
                let extra = match chart.get("additionalSeries") {
                    Some(v) => array(v)?,
                    None => &[],
                };
                let series = || std::iter::once(chart).chain(extra);
                if !extra.is_empty() || chart.get("seriesName").is_some() || chart["grouping"] == "stacked" {
                    let names = series().enumerate().map(|(index, row)| {
                        row["seriesName"].as_str().filter(|s| !s.trim().is_empty())
                            .map(str::to_owned).unwrap_or_else(|| {
                                if index == 0 { "Value".into() } else { format!("Series {}", index + 1) }
                            })
                    }).collect::<Vec<_>>();
                    let heading = if chart["grouping"] == "stacked" { "Stacked series" } else { "Series" };
                    out.push(&format!("{heading}: {}", names.join(" | ")))?;
                }
                for (index, label) in array(&chart["labels"])?.iter().enumerate() {
                    let values = series().map(|s| num(&s["values"][index])).collect::<Option<Vec<_>>>()?;
                    out.push(&format!("{}: {}", string(label)?, values.join(" | ")))?;
                }
            }
            _ => {}
        }
    }
    Some(())
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn slide_chart_text_follows_legend_order() {
    let node = serde_json::json!({"type":"chart","chart":{
        "type":"bar","grouping":"stacked","seriesName":"Net","labels":["Q1","Q2"],"values":[-8,9],
        "additionalSeries":[{"values":[10,-11]}]
    }});
    let mut out = Lines::new();
    scene(&mut out, &[node], &HashMap::new(), false).unwrap();
    assert_eq!(out.text, "[Chart: bar]\nStacked series: Net | Series 2\nQ1: -8 | 10\nQ2: 9 | -11");
}

fn timeline(data: &Value, assets: &HashMap<&str, &str>) -> Option<Lines> {
    let mut lines = Lines::new();
    let timebase = data["timebase"].as_f64()?;
    lines.push(&format!(
        "{} × {} · {}/{} fps",
        num(&data["width"])?,
        num(&data["height"])?,
        num(&data["frameRate"]["numerator"])?,
        num(&data["frameRate"]["denominator"])?
    ))?;
    for track in array(&data["tracks"])? {
        lines.push(&format!(
            "Track: {}{}",
            string(&track["name"])?,
            if track["muted"] == true {
                " (muted)"
            } else {
                ""
            }
        ))?;
        for clip in array(&track["clips"])? {
            let label = clip["text"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    clip["assetId"]
                        .as_str()
                        .and_then(|id| assets.get(id).copied())
                        .filter(|s| !s.is_empty())
                })
                .or(clip["kind"].as_str())?;
            let start = clip["start"].as_f64()?;
            lines.push(&format!(
                "{}–{} · {label}",
                seconds(start, timebase)?,
                seconds(start + clip["duration"].as_f64()?, timebase)?
            ))?;
        }
    }
    for cap in array(&data["captions"])? {
        lines.push(&format!(
            "Caption {}–{}: {}",
            seconds(cap["start"].as_f64()?, timebase)?,
            seconds(cap["end"].as_f64()?, timebase)?,
            string(&cap["text"])?
        ))?;
    }
    for scene in array(&data["storyboard"])? {
        lines.push(&format!(
            "Storyboard: {} · {}",
            string(&scene["title"])?,
            seconds(scene["duration"].as_f64()?, timebase)?
        ))?;
        lines.push(string(&scene["narration"])?)?;
        if let Some(caption) = scene["caption"].as_str().filter(|s| !s.is_empty()) {
            lines.push(caption)?;
        }
    }
    Some(lines)
}
fn describe_surface(
    index: usize,
    surface: &Value,
    kind: &str,
    data: &Value,
    assets: &HashMap<&str, &str>,
    out: &mut Lines,
) -> Option<()> {
    let label = match kind {
        "slides" => "Slide",
        "motion" => "Scene",
        "image" | "design" => "Artboard",
        _ => return None,
    };
    out.push(&format!(
        "{label} {}: {}{}",
        index + 1,
        string(&surface["name"])?,
        if kind == "slides" && surface["hidden"] == true {
            " (hidden)"
        } else {
            ""
        }
    ))?;
    let nodes = array(&surface["nodes"])?;
    if kind == "motion" {
        let base = data["timebase"].as_f64()?;
        let start = surface["startTicks"].as_f64()?;
        out.push(&format!(
            "{}–{}",
            seconds(start, base)?,
            seconds(start + surface["durationTicks"].as_f64()?, base)?
        ))?;
    }
    scene(out, nodes, assets, kind == "motion")?;
    if kind == "motion" {
        let visible = nodes
            .iter()
            .filter(|n| n["hidden"] != true)
            .filter_map(|n| n["id"].as_str())
            .collect::<HashSet<_>>();
        for track in array(&surface["tracks"])? {
            if visible.contains(string(&track["nodeId"])?) {
                let count = array(&track["keyframes"])?.len();
                out.push(&format!(
                    "Animation: {} · {count} {}",
                    string(&track["property"])?,
                    if count == 1 { "keyframe" } else { "keyframes" }
                ))?;
            }
        }
    }
    Some(())
}
// Slide pages begin with a new surface. Long surfaces and creative outlines
// continue at UTF-8 boundaries without breaking or silently dropping text.
fn parts(data: &str) -> impl Iterator<Item = &str> {
    let mut remaining = Some(data);
    std::iter::from_fn(move || {
        let rest = remaining.take()?;
        let mut end = rest.len().min(MAX_PAGE);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        if end < rest.len() {
            remaining = Some(&rest[end..]);
        }
        Some(&rest[..end])
    })
}
fn part<'a>(data: &'a str, skip: &mut usize) -> Option<(&'a str, bool)> {
    let mut pages = parts(data).peekable();
    while let Some(text) = pages.next() {
        if *skip == 0 {
            return Some((text, pages.peek().is_some()));
        }
        *skip -= 1;
    }
    None
}
pub(crate) const TEXT_LAYER_PAGE_SIZE: usize=10;
fn fields(surfaces: &[Value], page: usize) -> Option<(Vec<EditableParagraph>, bool)> {
    let mut rows = Vec::new();
    let mut eligible = 0;
    let mut position = 0;
    for surface in surfaces {
        let id = string(&surface["id"])?;
        for node in array(&surface["nodes"])? {
            position += 1;
            if !editable_node(node) {
                continue;
            }
            if eligible / TEXT_LAYER_PAGE_SIZE == page {
                rows.push(EditableParagraph {
                    surface_id: Some(id.into()),
                    block_id: string(&node["id"])?.into(),
                    text: string(&node["text"])?.into(),
                    position,
                });
            }
            eligible += 1;
        }
    }
    Some((rows, eligible > (page + 1) * TEXT_LAYER_PAGE_SIZE))
}
pub fn from_snapshot(
    bytes: &[u8],
    id: &str,
    kind: &str,
    rev: u64,
    text_page: usize,
    object_page: usize,
    notes_for: Option<&str>,
    reopen_slide: Option<&str>,
) -> Option<CreativePage> {
    if bytes.len() > MAX_DOCUMENT_BYTES || text_page > 1000 || object_page > 1000 {
        return None;
    }
    let doc: Value = serde_json::from_slice(bytes).ok()?;
    if doc["id"] != id || doc["kind"] != kind || doc["revision"].as_u64() != Some(rev) {
        return None;
    }
    let doc = validate_work_document(&doc).ok()?;
    let data = &doc["data"];
    let assets = array(&doc["assets"])?
        .iter()
        .map(|a| Some((string(&a["id"])?, string(&a["name"])?)))
        .collect::<Option<HashMap<_, _>>>()?;
    let mut skip = text_page;
    let make = |text: &str,
                more_text,
                editable: Vec<EditableParagraph>,
                more_paragraphs: bool,
                slide_id: Option<String>,
                notes| {
        let (insert_targets, more_targets) =
            super::creative_edit::insert::targets(kind, data, slide_id.as_deref(), object_page)?;
        let mut controls =
            super::creative_edit::controls::page(kind, data, slide_id.as_deref(), object_page)?;
        if kind=="video"{let timeline=super::creative_edit::controls::timeline::Timeline::read(&doc,object_page)?;controls.more|=timeline.more;controls.timeline=Some(timeline);let board=super::creative_edit::controls::storyboard::Page::read(&doc,object_page)?;controls.more|=board.more;controls.storyboard=Some(board);}
        if object_page > 0
            && editable.is_empty()
            && insert_targets.is_empty()
            && controls.layers.is_empty()
            && controls.cues.is_empty()
            && controls.timeline.as_ref().is_none_or(|t|t.clips.is_empty())
            && controls.storyboard.as_ref().is_none_or(|s|s.scenes.is_empty())
            && controls.animation.as_ref().is_none_or(|m|m.rows.is_empty())
        {
            return None;
        }
        let more_controls = controls.more;
        Some(CreativePage {
            text_index: text_page,
            controls,
            insert_targets,
            has_captions: kind == "video"
                && data["captions"]
                    .as_array()
                    .is_some_and(|cues| !cues.is_empty()),
            page: DocumentPage {
                blocks:None,paper:None,
                title: string(&doc["title"])?.into(),
                updated_at: string(&doc["updatedAt"])?.into(),
                text: text.into(),
                more_text,
                editable,
                more_paragraphs: more_paragraphs || more_targets || more_controls,
            },
            slide_id,
            notes,
        })
    };
    if kind == "slides" {
        let slides = array(&data["slides"])?;
        let mut slide_page = 0usize;
        for (index, slide) in slides.iter().enumerate() {
            let mut lines = Lines::new();
            describe_surface(index, slide, kind, data, &assets, &mut lines)?;
            if reopen_slide.is_some_and(|id| slide["id"] != id) {
                slide_page += parts(&lines.text).count();
                continue;
            }
            let Some((text, more)) = part(&lines.text, &mut skip) else {
                continue;
            };
            let (editable, more_objects) = fields(std::slice::from_ref(slide), object_page)?;
            let id = string(&slide["id"])?;
            let notes = if let Some(requested) = notes_for {
                if requested != id {
                    return None;
                }
                Some(
                    string(&slide["notes"])
                        .filter(|s| multiline_text(s))?
                        .to_owned(),
                )
            } else {
                None
            };
            let mut result = make(
                text,
                more || index + 1 < slides.len(),
                editable,
                more_objects,
                Some(id.into()),
                notes,
            )?;
            if reopen_slide.is_some() {
                result.text_index = slide_page;
            }
            return Some(result);
        }
        return None;
    }
    if notes_for.is_some() {
        return None;
    }
    let (out, editable, more_objects) = if kind == "video" {
        let list = array(&data["captions"])?;
        let mut editable = Vec::new();
        let mut count = 0;
        for (position, cue) in list.iter().enumerate() {
            let id = string(&cue["id"])?;
            let text = string(&cue["text"])?;
            if !crate::protocol::valid_identifier(id) || !super::creative_edit::caption_text(text) {
                continue;
            }
            if count / 10 == object_page {
                editable.push(EditableParagraph {
                    surface_id: None,
                    block_id: id.into(),
                    text: text.into(),
                    position: position + 1,
                });
            }
            count += 1;
        }
        (
            timeline(data, &assets)?,
            editable,
            count > (object_page + 1) * 10,
        )
    } else {
        let mut lines = Lines::new();
        let surfaces = array(&data[surfaces(kind)?])?;
        for (i, s) in surfaces.iter().enumerate() {
            if i > 0 {
                lines.push("")?;
            }
            describe_surface(i, s, kind, data, &assets, &mut lines)?;
        }
        let (editable, more) = fields(surfaces, object_page)?;
        (lines, editable, more)
    };
    let (text, more) = part(&out.text, &mut skip)?;
    make(text, more, editable, more_objects, None, None)
}

#[cfg(test)]
#[test]
fn seconds_rejects_millisecond_overflow() {
    assert_eq!(seconds(2f64.powi(120), 1.0), None);
    assert_eq!(seconds(0.0625, 1.0).as_deref(), Some("0.063 s"));
}
