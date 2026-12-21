//! Raster preparation for a selected, revision-bound Work design or image.
use super::{
    document_print::{escape, source::Saved},
    scene::js_text,
};
use serde_json::Value;
use std::{collections::BTreeSet, fmt::Write as _, sync::LazyLock};
#[path = "artboard_nodes.rs"]
mod nodes;
#[path="motion_export.rs"]
pub mod motion;
type Result<T> = std::result::Result<T, &'static str>;
pub const HTML_LIMIT: usize = 2 * 1024 * 1024;
pub struct Prepared {
    pub html: String,
    pub width: u32,
    pub height: u32,
    pub fonts: Vec<String>,
    pub raster_assets: Vec<String>,
}
pub fn active(data: &Value) -> Option<&Value> {
    let boards = data["artboards"].as_array()?;
    boards
        .iter()
        .find(|b| b["id"] == data["activeArtboardId"])
        .or_else(|| boards.first())
}
fn n(value: f64) -> String {
    ryu_js::Buffer::new().format_finite(value).into()
}
fn number(v: &Value) -> Result<f64> {
    v.as_f64().ok_or("Invalid saved artboard number")
}
fn as_text(v: &Value) -> Result<&str> {
    v.as_str().ok_or("Invalid saved artboard text")
}
fn first<'a>(v: &'a Value, fallback: &'a str) -> &'a str {
    v.as_str().filter(|v| !v.is_empty()).unwrap_or(fallback)
}
fn text(v: &Value) -> Result<String> {
    js_text(v).map_err(|_| "Invalid saved artboard content")
}
fn optional(v: &Value, default: f64) -> f64 {
    v.as_f64().unwrap_or(default)
}
fn default_num(v: &Value, default: f64) -> f64 {
    v.as_f64().filter(|v| *v != 0.).unwrap_or(default)
}
pub fn prepare(
    saved: &Saved,
    opaque_white: bool,
    encode: impl Fn(&[u8]) -> String,
    inter_css: impl FnOnce() -> String,
) -> Result<Prepared> {
    let options = super::artboard_settings::Options::default();
    let target = if opaque_white {
        super::artboard_settings::Target::OpaqueRaster
    } else {
        super::artboard_settings::Target::AlphaRaster
    };
    let board = active(&saved.document["data"]).ok_or("No active artboard")?;
    prepare_board(saved, board, &options, target, encode, inter_css)
}
pub fn uses_inter(font: &str) -> bool {
    static INTER: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i-u:\bInter\b)").unwrap());
    INTER.is_match(font)
}
pub fn prepare_board(
    saved: &Saved,
    board: &Value,
    options: &super::artboard_settings::Options,
    target: super::artboard_settings::Target,
    encode: impl Fn(&[u8]) -> String,
    inter_css: impl FnOnce() -> String,
) -> Result<Prepared> {
    let layouts = super::slide_layout::Layouts::from_saved(saved);
    prepare_board_with_layouts(saved, board, options, target, encode, inter_css, &layouts)
}

pub fn prepare_board_with_layouts(
    saved: &Saved,
    board: &Value,
    options: &super::artboard_settings::Options,
    target: super::artboard_settings::Target,
    encode: impl Fn(&[u8]) -> String,
    inter_css: impl FnOnce() -> String,
    layouts: &super::slide_layout::Layouts,
) -> Result<Prepared> {
    let setup = options.sheet(board, target)?;
    let sw = number(&board["width"])?;
    let sh = number(&board["height"])?;
    let (w, h) = (setup.output_width, setup.output_height);
    let source = board["nodes"]
        .as_array()
        .ok_or("Invalid saved artboard objects")?;
    let mut seen = BTreeSet::new();
    let mut urls = std::collections::BTreeMap::new();
    let mut fonts = BTreeSet::new();
    let mut inter = false;
    for node in source {
        let hidden = node["hidden"] == true;
        if node["type"] == "image" {
            // Every saved image reference must still identify a managed
            // asset. Only the bytes of objects that can paint are embedded.
            let id = as_text(&node["assetId"])?;
            let meta = saved.document["assets"]
                .as_array()
                .and_then(|a| a.iter().find(|m| m["id"] == id))
                .ok_or("Artboard image metadata is missing")?;
            if !hidden && seen.insert(id.to_owned()) {
                let media = saved.assets.get(id).ok_or("Artboard image is missing")?;
                if !matches!(
                    media.media_type.as_str(),
                    "image/png" | "image/jpeg" | "image/webp" | "image/gif"
                ) || media.bytes.len() > HTML_LIMIT * 3 / 4
                {
                    return Err("Managed artboard image exceeds viewport input limit");
                }
                urls.insert(
                    id,
                    (
                        format!("data:{};base64,{}", media.media_type, encode(&media.bytes)),
                        meta,
                    ),
                );
            }
        }
        if hidden {
            continue;
        }
        // Match the actual visual object markup. Shapes and images have no
        // text, and bar-chart labels specify Arial in their own style.
        let uses_saved_font = match node["type"].as_str() {
            Some("text") => node["text"].as_str().is_some_and(|text| !text.is_empty()),
            Some("table") => true,
            Some("chart") => node["chart"]["type"] == "line",
            _ => false,
        };
        if uses_saved_font {
            if let Some(font) = node["style"]["fontFamily"]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                inter |= uses_inter(font);
                fonts.insert(font.to_owned());
            }
        }
    }
    let mut objects = String::new();
    for node in source.iter().filter(|node| node["hidden"] != true) {
        let content = nodes::content(node, &urls, layouts.for_node(node))?;
        if objects.len() + content.len() > HTML_LIMIT {
            return Err("Artboard exceeds viewport input limit");
        }
        write!(
            objects,
            "<div style=\"{}\">{content}</div>",
            escape(&nodes::style(node)?)
        )
        .unwrap();
    }
    let fill = escape(setup.surface);
    let bg = escape(setup.background);
    let margin = setup.margin;
    let bleed = setup.bleed;
    let inner_w = setup.width + 2 * bleed;
    let inner_h = setup.height + 2 * bleed;
    let marks = if setup.marks {
        let p = margin + bleed;
        let right = w - p;
        let bottom = h - p;
        format!(
            r##"<svg style="position:absolute;inset:0;pointer-events:none" width="{w}" height="{h}"><path d="M0 {p} H{p} M{p} 0 V{p} M{right} 0 V{p} M{right} {p} H{w} M0 {bottom} H{p} M{p} {bottom} V{h} M{right} {bottom} H{w} M{right} {bottom} V{h}" stroke="#000" fill="none"/></svg>"##
        )
    } else {
        String::new()
    };
    let css = if inter { inter_css() } else { String::new() };
    let html = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:; script-src 'none';"><style>{css}*{{box-sizing:border-box}}html,body{{margin:0;padding:0;width:{w}px;height:{h}px;overflow:hidden;background:{bg}}}@page{{margin:0;size:{}in {}in}}</style></head><body><div style="position:absolute;left:{margin}px;top:{margin}px;width:{inner_w}px;height:{inner_h}px;overflow:hidden"><div style="position:absolute;left:{bleed}px;top:{bleed}px;width:{}px;height:{}px;transform-origin:top left;transform:scale({},{});background:{fill}">{objects}</div></div>{marks}</body></html>"#,
        n(f64::from(w) / f64::from(setup.dpi)),
        n(f64::from(h) / f64::from(setup.dpi)),
        n(sw),
        n(sh),
        n(f64::from(setup.width) / sw),
        n(f64::from(setup.height) / sh)
    );
    if html.len() > HTML_LIMIT {
        return Err("Artboard exceeds viewport input limit");
    }
    Ok(Prepared {
        html,
        width: w,
        height: h,
        fonts: fonts.into_iter().collect(),
        raster_assets: seen.into_iter().collect(),
    })
}
