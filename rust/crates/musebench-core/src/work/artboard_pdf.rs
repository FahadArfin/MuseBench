//! Ordered artboard pages with the original inch sizes, margins, crop marks and print scale.
use super::artboard_export::{self, Prepared};
use super::artboard_settings::{Options, Target};
use super::document_print::{escape, source::Saved};
use serde_json::Value;
use std::{collections::BTreeSet, fmt::Write as _, sync::LazyLock};

pub fn selection<'a>(data: &'a Value, range: &str) -> Result<Vec<&'a Value>, &'static str> {
    let boards = data["artboards"]
        .as_array()
        .ok_or("Missing saved artboards")?;
    if boards.is_empty() || boards.len() > 100 {
        return Err("Invalid saved artboard count");
    }
    Ok(indexes(range, boards.len(), false)?
        .into_iter()
        .map(|i| &boards[i])
        .collect())
}

pub(super) fn indexes(range: &str, count: usize, strict: bool) -> Result<Vec<usize>, &'static str> {
    if range.is_empty() {
        return Ok((0..count).collect());
    }
    static RANGE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[0-9]+(?:\s*-\s*[0-9]+)?(?:\s*,\s*[0-9]+(?:\s*-\s*[0-9]+)?)*$")
            .unwrap()
    });
    if range.len() > 1000 || !RANGE.is_match(range) {
        return Err("Invalid PDF artboard range");
    }
    let parse = |v: &str| {
        let text = v.trim();
        if strict && text.starts_with('0') {
            return Err("Start page numbers with a digit from 1 to 9");
        }
        text.parse::<usize>()
            .map_err(|_| "Invalid PDF artboard number")
    };
    let mut selected = BTreeSet::new();
    for token in range.split(',') {
        let (first, last) = token.split_once('-').unwrap_or((token, token));
        let first = parse(first)?;
        let last = parse(last)?;
        if first == 0 || last < first || last > count {
            return Err("PDF range exceeds saved artboards");
        }
        selected.extend(first - 1..last);
    }
    Ok(selected.into_iter().collect())
}
pub fn prepare(
    saved: &Saved,
    options: &Options,
    range: &str,
    encode: impl Fn(&[u8]) -> String,
    inter_css: impl FnOnce() -> String,
) -> Result<Prepared, &'static str> {
    let selected = if range.is_empty() {
        options.selection(&saved.document["data"], true)?
    } else {
        selection(&saved.document["data"], range)?
    };
    prepare_pages(saved, &selected, options, encode, inter_css)
}

pub(super) fn prepare_pages(
    saved: &Saved,
    selected: &[&Value],
    options: &Options,
    encode: impl Fn(&[u8]) -> String,
    inter_css: impl FnOnce() -> String,
) -> Result<Prepared, &'static str> {
    let layouts = super::slide_layout::Layouts::from_saved(saved);
    let mut css = String::new();
    let mut pages = String::new();
    let mut fonts = BTreeSet::new();
    let mut assets = BTreeSet::new();
    let mut inter = false;
    let mut first = (0, 0);
    for (i, board) in selected.iter().enumerate() {
        let sheet = options.sheet(board, Target::Pdf)?;
        let p = artboard_export::prepare_board_with_layouts(
            saved,
            board,
            options,
            Target::Pdf,
            &encode,
            String::new,
            &layouts,
        )?;
        fonts.extend(p.fonts);
        assets.extend(p.raster_assets);
        inter |= fonts.iter().any(|font| artboard_export::uses_inter(font));
        let (w, h) = (p.width, p.height);
        if i == 0 {
            first = (w, h);
        }
        let wi = ryu_js::Buffer::new()
            .format_finite(f64::from(w) / f64::from(sheet.dpi))
            .to_owned();
        let hi = ryu_js::Buffer::new()
            .format_finite(f64::from(h) / f64::from(sheet.dpi))
            .to_owned();
        let body = p
            .html
            .split_once("<body>")
            .and_then(|(_, s)| s.strip_suffix("</body></html>"))
            .ok_or("Missing artboard body")?;
        write!(css, "@page work{i}{{size:{wi}in {hi}in;margin:0}}").unwrap();
        let bg = escape(sheet.background);
        let scale = ryu_js::Buffer::new()
            .format_finite(96. / f64::from(sheet.dpi))
            .to_owned();
        let after = if i + 1 == selected.len() {
            "auto"
        } else {
            "page"
        };
        write!(pages,r#"<section style="page:work{i};position:relative;width:{wi}in;height:{hi}in;overflow:hidden;background:{bg};break-after:{after}"><div style="position:absolute;left:0;top:0;transform-origin:top left;transform:scale({scale});width:{w}px;height:{h}px">{body}</div></section>"#).unwrap();
        if pages.len() > artboard_export::HTML_LIMIT {
            return Err("Selected artboards exceed the PDF input limit");
        }
    }
    let font_css = if inter { inter_css() } else { String::new() };
    let html = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src data:; script-src 'none';"><style>{font_css}*{{box-sizing:border-box}}html,body{{margin:0;padding:0}}{css}</style></head><body>{pages}</body></html>"#
    );
    if html.len() > artboard_export::HTML_LIMIT {
        return Err("Selected artboards exceed the PDF input limit");
    }
    Ok(Prepared {
        html,
        width: first.0,
        height: first.1,
        fonts: fonts.into_iter().collect(),
        raster_assets: assets.into_iter().collect(),
    })
}
