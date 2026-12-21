//! A single read-only layout snapshot of the loaded, script-disabled print view.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::Cursor,
    rc::Rc,
    time::Instant,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::core::w;

const INVALID: &str = "PDF layout, image or chart readiness could not be verified";
type Checked<T> = Result<T, &'static str>;

#[derive(Deserialize)]
struct Snapshot {
    documents: Vec<Document>,
    strings: Vec<String>,
}
#[derive(Deserialize)]
struct Document {
    nodes: Nodes,
    layout: Layout,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Nodes {
    parent_index: Vec<isize>,
    node_name: Vec<usize>,
    node_value: Vec<isize>,
    attributes: Vec<Vec<usize>>,
    #[serde(rename = "currentSourceURL", default)]
    image_sources: Sparse,
}
#[derive(Deserialize, Default)]
struct Sparse {
    index: Vec<usize>,
    value: Vec<usize>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    node_index: Vec<usize>,
    bounds: Vec<[f64; 4]>,
    styles: Vec<Vec<usize>>,
    client_rects: Vec<Vec<f64>>,
    scroll_rects: Vec<Vec<f64>>,
}

#[derive(Clone, Copy)]
struct PageBounds {
    rect: [f64; 4],
    content_top: f64,
    content_bottom: f64,
}

// Descendant text and cells can extend beyond a correctly sized direct child.
// Check their measured layout against the same printable vertical region.
fn inside_print_height(rect: [f64; 4], page: PageBounds) -> bool {
    rect.iter().all(|v| v.is_finite())
        && rect[2] >= 0.0
        && rect[3] >= 0.0
        && rect[1] >= page.content_top - 2.0
        && rect[1] + rect[3] <= page.content_bottom + 1.0
}

fn positive(rect: &[f64; 4]) -> bool {
    rect[2] > 0.0 && rect[3] > 0.0
}

fn raster(url: &str) -> Checked<()> {
    use musebench_core::work::limits::{MAX_RASTER_DIMENSION, MAX_RASTER_PIXELS};
    let (header, data) = url.split_once(',').ok_or(INVALID)?;
    let format = match header {
        "data:image/png;base64" => image::ImageFormat::Png,
        "data:image/jpeg;base64" => image::ImageFormat::Jpeg,
        "data:image/webp;base64" => image::ImageFormat::WebP,
        _ => return Err(INVALID),
    };
    let bytes = STANDARD.decode(data).map_err(|_| INVALID)?;
    if image::guess_format(&bytes).ok() != Some(format) {
        return Err(INVALID);
    }
    let reader = || image::ImageReader::with_format(Cursor::new(&bytes), format);
    let (w, h) = reader().into_dimensions().map_err(|_| INVALID)?;
    if w == 0
        || h == 0
        || w > MAX_RASTER_DIMENSION
        || h > MAX_RASTER_DIMENSION
        || u64::from(w) * u64::from(h) > MAX_RASTER_PIXELS
    {
        return Err(INVALID);
    }
    let mut decoder = reader();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(256 * 1024 * 1024);
    decoder.limits(limits);
    decoder.decode().map_err(|_| INVALID)?;
    Ok(())
}
impl Snapshot {
    fn pages(&self, images: u32, charts: u32) -> Checked<u64> {
        let [doc] = self.documents.as_slice() else {
            return Err(INVALID);
        };
        let (n, l) = (&doc.nodes, &doc.layout);
        let count = n.node_name.len();
        if count == 0
            || count > 250_000
            || [n.attributes.len(), n.parent_index.len(), n.node_value.len()] != [count; 3]
        {
            return Err(INVALID);
        }
        let size = l.node_index.len();
        if [
            l.bounds.len(),
            l.styles.len(),
            l.scroll_rects.len(),
            l.client_rects.len(),
        ] != [size; 4]
        {
            return Err(INVALID);
        }
        let string = |idx: usize| self.strings.get(idx).map(String::as_str).ok_or(INVALID);
        let mut boxes = vec![None; count];
        let mut fragmented = vec![false; count];
        for (layout, node) in l.node_index.iter().enumerate() {
            let place = boxes.get_mut(*node).ok_or(INVALID)?;
            // Inline text and list markers can contribute several layout
            // fragments. Only nodes used for box comparisons need one box.
            if place.replace(layout).is_some() {
                fragmented[*node] = true;
            }
        }
        if n.image_sources.index.len() != n.image_sources.value.len() {
            return Err(INVALID);
        }
        let image_urls = n
            .image_sources
            .index
            .iter()
            .copied()
            .zip(n.image_sources.value.iter().copied())
            .collect::<HashMap<_, _>>();
        let mut pages = 0;
        let mut page_bounds = vec![None; count];
        let mut in_figure = vec![false; count];
        let mut chart_owner = vec![None; count];
        let mut drawn = Vec::new();
        let mut found_images = 0;
        let mut decoded = HashSet::new();
        for i in 0..count {
            let name = string(n.node_name[i])?;
            let parent = usize::try_from(n.parent_index[i]).ok();
            if parent.is_some_and(|j| j >= i) || parent.is_none() && i != 0 {
                return Err(INVALID);
            }
            let parent_name = parent.map(|j| string(n.node_name[j])).transpose()?;
            // Generated Work pages use local system fonts. A layout snapshot after load
            // materializes glyph metrics. No linked sheet or downloadable face can be pending.
            if name == "LINK"
                || parent_name == Some("STYLE")
                    && string(usize::try_from(n.node_value[i]).map_err(|_| INVALID)?)?
                        .to_ascii_lowercase()
                        .contains("@font-face")
            {
                return Err(INVALID);
            }
            let attr = |key: &str| -> Checked<Option<&str>> {
                let (attrs, remainder) = n.attributes[i].as_chunks::<2>();
                if !remainder.is_empty() {
                    return Err(INVALID);
                }
                for [name, value] in attrs {
                    if string(*name)? == key {
                        return Ok(Some(string(*value)?));
                    }
                }
                Ok(None)
            };
            let layout = || boxes[i].filter(|_| !fragmented[i]).ok_or(INVALID);
            if name == "SECTION"
                && attr("class")?.is_some_and(|s| s.split_ascii_whitespace().any(|v| v == "page"))
            {
                let j = layout()?;
                let rect = l.bounds[j];
                let padding = |index: usize| -> Checked<f64> {
                    string(*l.styles[j].get(index).ok_or(INVALID)?)?
                        .strip_suffix("px")
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .ok_or(INVALID)
                };
                let bottom = padding(0)?;
                let top = padding(1)?;
                if !rect.iter().all(|v| v.is_finite()) || !positive(&rect) || top + bottom >= rect[3] {
                    return Err(INVALID);
                }
                page_bounds[i] = Some(PageBounds {
                    rect,
                    content_top: rect[1] + top,
                    content_bottom: rect[1] + rect[3] - bottom,
                });
                pages += 1;
            }
            if let Some(page) = parent.and_then(|j| page_bounds[j]) {
                if !matches!(name, "#text" | "#comment") {
                    let j = layout()?;
                    let rect = l.bounds[j];
                    let scroll = &l.scroll_rects[j];
                    let client = &l.client_rects[j];
                    let overflow_x = *scroll.get(2).ok_or(INVALID)? > *client.get(2).ok_or(INVALID)? + 2.0;
                    if matches!(name, "HEADER" | "FOOTER") {
                        let overflow_y = *scroll.get(3).ok_or(INVALID)? > *client.get(3).ok_or(INVALID)? + 2.0;
                        let [left, top, width, height] = rect;
                        let [page_left, page_top, page_width, page_height] = page.rect;
                        if !rect.iter().all(|v| v.is_finite()) || width < 0.0 || height < 0.0 {
                            return Err(INVALID);
                        }
                        // Empty chrome occupies no vertical print space. The
                        // footer establishes a flow root so a floated page
                        // number contributes to its measured height.
                        let outside_page = left < page_left - 1.0
                            || left + width > page_left + page_width + 1.0
                            || top < page_top - 1.0
                            || top + height > page_top + page_height + 1.0;
                        let enters_body = name == "HEADER" && top + height > page.content_top + 1.0
                            || name == "FOOTER" && top < page.content_bottom - 1.0;
                        if overflow_x || overflow_y || height > 0.0 && (outside_page || enters_body) {
                            return Err(if name == "HEADER" {
                                "PDF header exceeds the top margin; shorten the header or increase the top margin"
                            } else {
                                "PDF footer exceeds the bottom margin; shorten the footer or increase the bottom margin"
                            });
                        }
                    } else {
                        if rect[1] + rect[3] > page.content_bottom + 1.0 {
                            return Err("PDF content extends below the print area");
                        }
                        if overflow_x {
                            return Err("PDF content overflows its horizontal bounds");
                        }
                    }
                }
                in_figure[i] = name == "FIGURE";
            }
            if name == "IMG" {
                let source = attr("src")?.ok_or(INVALID)?;
                if string(*image_urls.get(&i).ok_or(INVALID)?)? != source
                    || !positive(&l.bounds[layout()?])
                {
                    return Err(INVALID);
                }
                found_images += 1;
                if found_images > images {
                    return Err(INVALID);
                }
                if decoded.insert(source) {
                    raster(source)
                        .map_err(|_| "PDF image could not be decoded within its limits")?;
                }
            }
            if name == "svg" && parent.is_some_and(|j| in_figure[j]) {
                if !positive(&l.bounds[layout()?]) {
                    return Err(INVALID);
                }
                chart_owner[i] = Some(drawn.len());
                drawn.push(false);
            } else if let Some(owner) = parent.and_then(|j| chart_owner[j]) {
                chart_owner[i] = Some(owner);
                if matches!(
                    name,
                    "rect" | "text" | "line" | "path" | "circle" | "polyline" | "polygon"
                ) && boxes[i].is_some_and(|j| positive(&l.bounds[j]))
                {
                    drawn[owner] = true;
                }
            }
        }
        // A section's immediate child can fit while a nested table cell,
        // list item or text fragment is clipped by the page. Track ancestry
        // separately from layout entries because inline nodes can have
        // multiple fragments. SVG internals use their own coordinate system;
        // their containing SVG is checked as a normal element.
        let mut scope = vec![None; count];
        for i in 0..count {
            if let Some(page) = page_bounds[i] {
                scope[i] = Some((page, 0u8, false, 0usize));
                continue;
            }
            let Some(parent) = usize::try_from(n.parent_index[i]).ok() else { continue };
            let Some((page, chrome, svg, depth)) = scope[parent] else { continue };
            let name = string(n.node_name[i])?;
            let chrome = match name { "HEADER" => 1, "FOOTER" => 2, _ => chrome };
            let svg = svg || name == "svg";
            scope[i] = Some((page, chrome, svg, depth + 1));
        }
        for (j, &i) in l.node_index.iter().enumerate() {
            let Some((page, chrome, svg, depth)) = scope[i] else { continue };
            if depth < 2 || (svg && string(n.node_name[i])? != "svg") {
                continue;
            }
            let name = string(n.node_name[i])?;
            if name == "#comment" {
                continue;
            }
            let rect = l.bounds[j];
            if !rect.iter().all(|v| v.is_finite()) || rect[2] < 0.0 || rect[3] < 0.0 {
                return Err(INVALID);
            }
            if chrome != 0 {
                if positive(&rect) {
                    let [left, top, width, height] = rect;
                    let [page_left, page_top, page_width, page_height] = page.rect;
                    let invalid = !rect.iter().all(|v| v.is_finite())
                        || left < page_left - 2.0
                        || left + width > page_left + page_width + 2.0
                        || top < page_top - 2.0
                        || top + height > page_top + page_height + 2.0
                        || chrome == 1 && top + height > page.content_top + 2.0
                        || chrome == 2 && top < page.content_bottom - 2.0;
                    if invalid {
                        return Err("PDF header or footer content overlaps the print area");
                    }
                }
                continue;
            }
            if positive(&rect) && !inside_print_height(rect, page) {
                return Err("PDF nested content extends beyond the print area");
            }
            // Scroll metrics expose clipping inside cells even when the
            // element's own border box fits the page. Inline fragments have
            // no client box and are covered by their measured bounds above.
            if matches!(name, "TD" | "TH" | "P" | "LI" | "SMALL") {
                let client = &l.client_rects[j];
                let scroll = &l.scroll_rects[j];
                let cw = *client.get(2).ok_or(INVALID)?;
                let ch = *client.get(3).ok_or(INVALID)?;
                if cw > 0.0 && ch > 0.0
                    && (*scroll.get(2).ok_or(INVALID)? > cw + 2.0
                        || *scroll.get(3).ok_or(INVALID)? > ch + 2.0)
                {
                    return Err("PDF nested content overflows its bounds");
                }
            }
        }
        if !(1..=10_000).contains(&pages)
            || images != found_images
            || drawn.len() != charts as usize
        {
            return Err(INVALID);
        }
        if !drawn.iter().all(|&visible| visible) {
            return Err("PDF chart has no visible geometry");
        }
        Ok(pages)
    }
}

pub(crate) fn inspect(
    view: &ICoreWebView2,
    images: u32,
    charts: u32,
    deadline: Instant,
) -> Result<u64, String> {
    let answer = Rc::new(RefCell::new(None));
    let done = answer.clone();
    unsafe {
        view.CallDevToolsProtocolMethod(
            w!("DOMSnapshot.captureSnapshot"),
            w!(r#"{"computedStyles":["padding-bottom","padding-top"],"includeDOMRects":true}"#),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, data| {
                *done.borrow_mut() = Some(status.is_ok().then_some(data));
                Ok(())
            })),
        )
        .map_err(|_| "WebView2 print layout inspection unavailable")?;
    }
    let raw = crate::work_pdf_render::wait_until(deadline, || answer.borrow_mut().take())?
        .ok_or(INVALID)?;
    if raw.len() > 64 * 1024 * 1024 {
        return Err(INVALID.into());
    }
    let snapshot: Snapshot =
        serde_json::from_str(&raw).map_err(|_| "PDF readiness snapshot format unavailable")?;
    snapshot.pages(images, charts).map_err(str::to_owned)
}

#[cfg(test)]
mod nested_layout_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn nested_table_cell_overflow_is_rejected_by_snapshot_validation() {
        let fixture = serde_json::json!({
            "strings": ["#document", "SECTION", "TABLE", "TD", "class", "page", "40px", "40px"],
            "documents": [{
                "nodes": {
                    "parentIndex": [-1, 0, 1, 2],
                    "nodeName": [0, 1, 2, 3],
                    "nodeValue": [-1, -1, -1, -1],
                    "attributes": [[], [4, 5], [], []]
                },
                "layout": {
                    "nodeIndex": [1, 2, 3],
                    "bounds": [[0, 0, 600, 800], [40, 40, 520, 700], [40, 40, 520, 700]],
                    "styles": [[6, 7], [], []],
                    "clientRects": [[0, 0, 600, 800], [0, 0, 520, 700], [0, 0, 520, 700]],
                    "scrollRects": [[0, 0, 600, 800], [0, 0, 520, 700], [0, 0, 520, 700]]
                }
            }]
        });
        let good: Snapshot = serde_json::from_value(fixture.clone()).unwrap();
        assert_eq!(good.pages(0, 0), Ok(1));
        let mut clipped = fixture;
        clipped["documents"][0]["layout"]["bounds"][2][3] = serde_json::json!(725);
        let clipped: Snapshot = serde_json::from_value(clipped).unwrap();
        assert_eq!(clipped.pages(0, 0), Err("PDF nested content extends beyond the print area"));
    }

    #[::core::prelude::v1::test]
    fn nested_fragments_must_fit_the_printable_height() {
        let page = PageBounds {
            rect: [0.0, 0.0, 600.0, 800.0],
            content_top: 40.0,
            content_bottom: 760.0,
        };
        assert!(inside_print_height([45.0, 42.0, 100.0, 710.0], page));
        assert!(!inside_print_height([45.0, 42.0, 100.0, 720.0], page));
        assert!(!inside_print_height([45.0, 35.0, 100.0, 10.0], page));
        assert!(!inside_print_height([45.0, f64::NAN, 100.0, 10.0], page));
    }
}
