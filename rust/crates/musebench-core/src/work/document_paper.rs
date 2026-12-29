use super::{block_text, runs};
use crate::work::blocks::colors::RunColors;
use crate::work::blocks::pagination::paginate;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct PaperPage {
    pub number: usize,
    pub pages: usize,
    pub width: f64,
    pub height: f64,
    pub header: String,
    pub footer: String,
    pub numbers: bool,
    pub blocks: Vec<PaperBlock>,
    pub outline: Vec<PaperHeading>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperHeading {
    /// Zero-based destination in the paginated preview, independent of editor blocks.
    pub page: usize,
    pub block: usize,
    pub level: u8,
    pub label: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperAlignment { Center, Right }

#[derive(Clone, Debug)]
pub struct PaperBlock {
    pub source_id: Option<String>,
    pub alignment: Option<PaperAlignment>,
    pub styles: Vec<RunStyle>,
    pub heading: Option<u8>,
    pub text: String,
    pub chart_svg: Option<String>,
    pub image: Option<PaperImage>,
    pub source: Option<String>,
}
#[derive(Clone, Debug)]
pub struct PaperImage {
    pub asset_id: String,
    pub width: f64,
    pub height: f64,
}
#[derive(Clone, Debug)]
pub struct RunStyle {
    pub bytes: std::ops::Range<usize>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub colors: RunColors,
}
fn run_styles(value: &Value, mut start: usize) -> Option<Vec<RunStyle>> {
    let mut styles = Vec::new();
    for r in value.as_array()? {
        let end = start.checked_add(r["text"].as_str()?.len())?;
        let style = RunStyle {
            bytes: start..end,
            bold: r["bold"] == true,
            italic: r["italic"] == true,
            underline: r["underline"] == true,
            strike: r["strike"] == true,
            code: r["code"] == true,
            colors: RunColors::from_run(r),
        };
        if start < end && (style.bold || style.italic || style.underline || style.strike || style.code || style.colors != RunColors::default()) {
            styles.push(style);
        }
        start = end;
    }
    Some(styles)
}
pub(super) fn page(data: &Value, index: usize) -> Option<PaperPage> {
    let rendered = paginate(data).ok()?;
    let array = rendered.as_array()?;
    let page = array.get(index)?;
    let settings = &data["page"];
    let mut blocks = Vec::new();
    for b in page["blocks"].as_array()? {
        let heading = if b["type"] == "heading" {
            b["level"].as_u64().and_then(|n| u8::try_from(n).ok())
        } else {
            None
        };
        let mut styles = Vec::new();
        let text = if b["type"] == "list" {
            let row = b["items"].as_array()?.first()?;
            let number = b["itemOffset"].as_u64()? + 1;
            let prefix = if b["ordered"] == true {
                format!("{number}. ")
            } else {
                "• ".into()
            };
            styles = run_styles(&row["runs"], prefix.len())?;
            let mut text = prefix + &runs(&row["runs"])?;
            if let Some(v) = b.get("source") {
                text.push_str("\nSource: ");
                text.push_str(v["label"].as_str()?);
                if let Some(url) = v["url"].as_str().filter(|s| !s.is_empty()) {
                    text.push_str(" — ");
                    text.push_str(url);
                }
            }
            text
        } else {
            let text = block_text(b)?;
            if let Some(level) = heading {
                let prefix = format!("Heading {level}: ");
                styles = run_styles(&b["runs"], 0)?;
                text.strip_prefix(&prefix)?.to_owned()
            } else {
                if b["type"] == "paragraph" {
                    styles = run_styles(&b["runs"], 0)?;
                }
                text
            }
        };
        let chart_svg = if b["type"] == "chart" {
            crate::work::document_print::chart(&b["chart"])
                .ok()
                // Standalone SVGs require an intrinsic pixel width. The print
                // renderer uses a percentage relative to its HTML page.
                .map(|svg| svg.replacen("width=\"100%\"", "width=\"600\"", 1))
                .filter(|svg| !svg.chars().any(|c| {
                    (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                        || matches!(c, '\u{fffe}' | '\u{ffff}')
                }))
        } else {
            None
        };
        let image = if b["type"] == "image" {
            let content_width = settings["width"].as_f64()?
                - settings["marginLeft"].as_f64()? - settings["marginRight"].as_f64()?;
            Some(PaperImage {
                asset_id: b["assetId"].as_str()?.to_owned(),
                width: b["width"].as_f64()?.min(content_width),
                height: b["displayHeight"].as_f64()?,
            })
        } else {
            None
        };
        let source = b.get("source").map(|source| {
            let mut text = format!("Source: {}", source["label"].as_str().unwrap_or_default());
            if let Some(url) = source["url"].as_str().filter(|s| !s.is_empty()) {
                text.push_str(" — ");
                text.push_str(url);
            }
            text
        });
        blocks.push(PaperBlock {
            source_id: matches!(b["type"].as_str(), Some("paragraph" | "heading"))
                .then(|| b["id"].as_str().map(str::to_owned)).flatten(),
            alignment: None,
            heading,
            text,
            styles,
            chart_svg,
            image,
            source,
        });
    }
    // Use real fragment positions, including page breaks and flowing tables.
    // Continuations belong to the first fragment, even across many pages.
    let mut outline = Vec::new();
    for (page, sheet) in array.iter().enumerate() {
        for (block, part) in sheet["blocks"].as_array()?.iter().enumerate() {
            if part["type"] != "heading" || part["continuation"] == true {
                continue;
            }
            let text = runs(&part["runs"])?;
            let mut label = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some((end, _)) = label.char_indices().nth(52) {
                label.truncate(end);
                label.push('…');
            }
            if label.is_empty() {
                label = "Untitled heading".into();
            }
            outline.push(PaperHeading {
                page, block, label,
                level: u8::try_from(part["level"].as_u64()?).ok()?,
            });
        }
    }
    Some(PaperPage {
        outline,
        number: index + 1,
        pages: array.len(),
        width: settings["width"].as_f64()?,
        height: settings["height"].as_f64()?,
        header: settings["header"].as_str()?.into(),
        footer: settings["footer"].as_str()?.into(),
        numbers: settings["pageNumbers"].as_bool()?,
        blocks,
    })
}

#[cfg(test)]
#[test]
fn document_paper_outline_tracks_first_fragment_and_explicit_breaks() {
    let data = serde_json::json!({
        "page":{"width":500,"height":312,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":true},
        "blocks":[
            {"type":"heading","id":"intro","level":1,"runs":[{"text":"Hello "},{"text":"world"}]},
            {"type":"pageBreak","id":"br-1"},
            {"type":"heading","id":"long-title","level":2,"runs":[{"text":"é".repeat(260)}]},
            {"type":"pageBreak","id":"br-2"},
            {"type":"paragraph","id":"body","runs":[{"text":"Body"}]},
            {"type":"heading","id":"last","level":4,"runs":[{"text":"  "}]}
        ]
    });
    let first = page(&data, 0).unwrap();
    let last = page(&data, first.pages - 1).unwrap();
    assert!(first.pages > 3);
    assert_eq!(first.outline, last.outline);
    assert_eq!(first.outline.len(), 3);
    assert_eq!(first.outline[0].label, "Hello world");
    assert_eq!(first.outline[1].page, 1);
    assert_eq!(first.outline[2], PaperHeading {
        page: first.pages - 1, block: 1, level: 4, label: "Untitled heading".into(),
    });
}

#[cfg(test)]
#[test]
fn document_paper_graphics_preserve_pagination_dimensions_and_source() {
    let data = serde_json::json!({
        "page":{"width":500,"height":400,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":70,"header":"","footer":"","pageNumbers":true},
        "blocks":[
            {"type":"image","id":"picture","assetId":"asset-1","width":450,"height":340,"alt":"Original"},
            {"type":"chart","id":"chart","chart":{"title":"A < B","type":"bar",
                "labels":["Loss","Gain"],"values":[-4,8]},
                "source":{"label":"Report","url":"https://example.com/report"}}
        ]
    });
    let first = page(&data, 0).unwrap();
    assert_eq!(first.pages, 2);
    let image = first.blocks[0].image.as_ref().unwrap();
    assert_eq!(image.asset_id, "asset-1");
    assert_eq!(image.width, 380.);
    // Pagination reserves 12 points of trailing space inside the printable area.
    assert_eq!(image.height, 300. - 12.);
    assert_eq!(first.blocks[0].text, "[Image: Original]");
    let second = page(&data, 1).unwrap();
    let chart = &second.blocks[0];
    let svg = chart.chart_svg.as_deref().unwrap();
    assert!(svg.contains("width=\"600\" height=\"220\""));
    assert!(svg.contains("A &lt; B"));
    assert!(svg.contains("<title>Loss: -4</title>"));
    assert!(svg.contains("<title>Gain: 8</title>"));
    assert_eq!(chart.source.as_deref(), Some("Source: Report — https://example.com/report"));
    let mut unicode = data;
    // Exceed the native axis slot so the visible label is abbreviated, while
    // the accessible title still carries the complete Unicode text.
    let prefix = "x".repeat(27);
    unicode["blocks"][1]["chart"]["labels"][0] = format!("{prefix}😀😀").into();
    let displayed = page(&unicode, 1).unwrap();
    let svg = displayed.blocks[0].chart_svg.as_deref().unwrap();
    assert!(svg.contains(&format!("{prefix}…")));
    assert!(svg.contains(&format!("<title>{prefix}😀😀: -4</title>")));
    assert!(displayed.blocks[0].text.contains("Source: Report"));
}

#[cfg(test)]
#[test]
fn paper_run_styles_preserve_strike_and_utf8_offsets() {
    let values = serde_json::json!([
        {"text":"A"}, {"text":"🧭!", "strike":true},
        {"text":"B", "strike":false}, {"text":"C", "bold":true, "strike":true}
    ]);
    let styles = run_styles(&values, 3).unwrap();
    assert_eq!(styles.len(), 2);
    assert_eq!(styles[0].bytes, 4..9);
    assert!(styles[0].strike && !styles[0].bold);
    assert_eq!(styles[1].bytes, 10..11);
    assert!(styles[1].strike && styles[1].bold);
}

#[cfg(test)]
#[test]
fn paper_colors_keep_utf8_offsets_and_background_order() {
    let runs = serde_json::json!([{"text":"界"}, {"text":"Hi","color":"#010203","highlight":"#FFFF00","shading":"#123456"}]);
    let styles = run_styles(&runs, 2).unwrap();
    assert_eq!(styles.len(), 1);
    assert_eq!(styles[0].bytes, 5..7);
    assert_eq!(styles[0].colors.foreground, Some(0x010203));
    assert_eq!(styles[0].colors.background(), Some(0xffff00));
}
