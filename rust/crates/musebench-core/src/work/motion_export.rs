//! Script-free motion frames sampled at the original timeline's exact millisecond ticks.
use super::{HTML_LIMIT, Prepared, Result, as_text, escape, n, nodes, number, uses_inter};
use crate::work::document_print::source::Saved;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Gif,
    Mp4,
}
/// The original editor samples absolute project ticks and keeps a scene's final frame at the end.
pub fn sampled_board(data:&Value,tick:u64)->Result<Value>{
    if data["durationTicks"].as_u64().is_none_or(|last|tick>last){return Err("Motion playhead outside the project");}
    crate::work::motion::sample(Some(data),Some(&json!(tick)),Some(&json!({"loop":false}))).map_err(|_|"Could not sample saved motion scene")
}
pub struct Plan<'a> {
    data: &'a Value,
    layouts: super::super::slide_layout::Layouts,
    assets: BTreeMap<&'a str, (String, &'a Value)>,
    fonts: Vec<String>,
    css: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub count: usize,
}
impl<'a> Plan<'a> {
    pub fn new(
        saved: &'a Saved,
        width: u32,
        height: u32,
        fps: u32,
        encode: impl Fn(&[u8]) -> String,
        inter_css: impl FnOnce() -> String,
    ) -> Result<Self> {
        Self::for_format(saved, Container::Gif, width, height, fps, encode, inter_css)
    }
    pub fn for_format(
        saved: &'a Saved,
        format: Container,
        width: u32,
        height: u32,
        fps: u32,
        encode: impl Fn(&[u8]) -> String,
        inter_css: impl FnOnce() -> String,
    ) -> Result<Self> {
        if saved.document["kind"] != "motion"
            || ![12, 15, 24, 30].contains(&fps)
            || (format == Container::Gif && fps == 30)
        {
            return Err("Unsupported format or motion frame rate");
        }
        let max = if format == Container::Gif { 720 } else { 1920 };
        if ![width, height]
            .into_iter()
            .all(|n| (16..=max).contains(&n) && n % 2 == 0)
        {
            return Err("Choose even dimensions within the selected motion format limit");
        }
        let data = &saved.document["data"];
        let duration = number(&data["durationTicks"])?;
        let timebase = number(&data["timebase"])?;
        let count = (duration * f64::from(fps) / timebase).ceil() as usize;
        if !(1..=7200).contains(&count) || count as f64 / f64::from(fps) > 120. {
            return Err("Motion export supports up to 120 seconds and 7200 frames");
        }
        let mut assets = BTreeMap::new();
        let mut fonts = BTreeSet::new();
        let scenes = data["scenes"].as_array().ok_or("Missing motion scenes")?;
        for scene in scenes {
            for node in scene["nodes"].as_array().ok_or("Missing motion objects")? {
                if let Some(font) = node["style"]["fontFamily"]
                    .as_str()
                    .filter(|f| !f.is_empty())
                {
                    fonts.insert(font.to_owned());
                }
                if node["type"] == "image" {
                    let id = as_text(&node["assetId"])?;
                    if assets.contains_key(id) {
                        continue;
                    }
                    let asset = saved.assets.get(id).ok_or("Missing managed motion image")?;
                    let meta = saved.document["assets"]
                        .as_array()
                        .and_then(|a| a.iter().find(|m| m["id"] == id))
                        .ok_or("Missing managed motion image metadata")?;
                    if !matches!(
                        asset.media_type.as_str(),
                        "image/png" | "image/jpeg" | "image/webp"
                    ) || asset.bytes.len() > HTML_LIMIT * 3 / 4
                    {
                        return Err(
                            "Convert this motion image to a supported raster before exporting",
                        );
                    }
                    assets.insert(
                        id,
                        (
                            format!("data:{};base64,{}", asset.media_type, encode(&asset.bytes)),
                            meta,
                        ),
                    );
                }
            }
        }
        let css = if fonts.iter().any(|f| uses_inter(f)) {
            inter_css()
        } else {
            String::new()
        };
        Ok(Self {
            data,
            layouts: super::super::slide_layout::Layouts::from_saved(saved),
            width,
            height,
            fps,
            count,
            assets,
            fonts: fonts.into_iter().collect(),
            css,
        })
    }

    pub fn frame(&self, index: usize) -> Result<String> {
        if index >= self.count {
            return Err("Motion frame is outside the saved range");
        }
        let time = index as f64 * number(&self.data["timebase"])? / f64::from(self.fps);
        let scene = crate::work::motion::sample(
            Some(self.data),
            Some(&json!(time)),
            Some(&json!({"loop":false})),
        )
        .map_err(|_| "Could not sample saved motion scene")?;
        let w = number(&self.data["width"])?;
        let h = number(&self.data["height"])?;
        let mut out = format!(
            r#"<div style="position:relative;width:{}px;height:{}px;overflow:hidden;transform:scale({},{});transform-origin:top left;background:{}">"#,
            n(w),
            n(h),
            n(f64::from(self.width) / w),
            n(f64::from(self.height) / h),
            escape(as_text(&scene["background"])?)
        );
        for node in scene["nodes"]
            .as_array()
            .ok_or("Missing sampled motion nodes")?
        {
            let html = nodes::content(node, &self.assets, self.layouts.for_node(node))?;
            if html.len() + out.len() > HTML_LIMIT {
                return Err("A motion frame exceeds the viewport input limit");
            }
            write!(
                out,
                r#"<div style="{}">{html}</div>"#,
                escape(&nodes::style(node)?)
            )
            .unwrap();
        }
        out.push_str("</div>");
        Ok(out)
    }

    /// Capture several full frames in one hidden compositor, then crop along exact pixel rows.
    pub fn sheet(&self, start: usize) -> Result<(Prepared, usize)> {
        if start >= self.count {
            return Err("Motion frame is outside the saved range");
        }
        let max = (8192 / self.height)
            .min(4_000_000 / (self.width * self.height))
            .max(1) as usize;
        let mut count = 0;
        let mut frames = String::new();
        for index in start..self.count.min(start + max) {
            let frame = self.frame(index)?;
            let tile = format!(
                r#"<div style="position:relative;overflow:hidden;width:{}px;height:{}px">{frame}</div>"#,
                self.width, self.height
            );
            if frames.len() + tile.len() + self.css.len() + 1024 > HTML_LIMIT {
                if count == 0 {
                    return Err("A motion frame exceeds the viewport input limit");
                }
                break;
            }
            frames.push_str(&tile);
            count += 1;
        }
        let html = format!(
            r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; font-src data:; style-src 'unsafe-inline'; script-src 'none'"><style>{}html,body{{margin:0;padding:0;overflow:hidden;background:#000}}</style></head><body>{frames}</body></html>"#,
            self.css
        );
        Ok((
            Prepared {
                html,
                width: self.width,
                height: self.height * count as u32,
                fonts: self.fonts.clone(),
                raster_assets: self.assets.keys().map(|id| (*id).to_owned()).collect(),
            },
            count,
        ))
    }
}
