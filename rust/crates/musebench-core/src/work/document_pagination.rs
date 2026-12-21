use super::{fail, validate};
use crate::work::document_print::source::{LineSpacing, ParagraphLayout};
use crate::work::{ValidationContext, WorkError};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, WorkError>;
struct Pages {
    pages: Vec<Value>,
    height: f64,
    used: f64,
}
impl Pages {
    fn fresh(&mut self) -> Result<()> {
        if self.pages.len() == 2000 {
            return Err(fail("pagination", "page limit exceeded"));
        }
        self.used = 0.;
        self.pages
            .push(json!({"number":self.pages.len()+1,"blocks":[],"usedHeight":0}));
        Ok(())
    }
    fn has_block(&self) -> bool {
        !self.pages.last().unwrap()["blocks"]
            .as_array()
            .unwrap()
            .is_empty()
    }
    fn place(&mut self, value: Value, amount: f64) -> Result<()> {
        if self.used + amount > self.height && self.has_block() {
            self.fresh()?;
        }
        let page = self.pages.last_mut().unwrap();
        page["blocks"].as_array_mut().unwrap().push(value);
        self.used += amount;
        page["usedHeight"] = self.used.into();
        Ok(())
    }
}
fn data_without(v: &Value, excluded: &str) -> Value {
    // Retain the original key order, but do not repeatedly clone the full data array for each page.
    Value::Object(
        v.as_object()
            .unwrap()
            .iter()
            .map(|(k, val)| {
                (
                    k.clone(),
                    if k == excluded {
                        Value::Null
                    } else {
                        val.clone()
                    },
                )
            })
            .collect::<Map<_, _>>(),
    )
}
fn lines(s: &str, width: f64) -> usize {
    let capacity = (width / (11. * 0.53)).floor().max(1.) as usize;
    s.split('\n')
        .map(|line| line.encode_utf16().count().div_ceil(capacity).max(1))
        .sum()
}
fn row_height(v: &Value, width: f64) -> f64 {
    let height = v
        .as_array()
        .unwrap()
        .iter()
        .map(|c| lines(c.as_str().unwrap(), width))
        .max()
        .unwrap_or(0);
    (height * 16 + 16) as f64
}
fn table(pages: &mut Pages, b: &Value, width: f64) -> Result<()> {
    let source = b["rows"].as_array().unwrap();
    let cell_width = (width / b["columns"].as_array().unwrap().len() as f64 - 14.).max(10.);
    let header = row_height(&b["columns"], cell_width);
    let mut offset = 0;
    loop {
        if header + 44. > pages.height {
            return Err(fail(
                "table",
                "table header is taller than the page; shorten the header",
            ));
        }
        let available = pages.height - pages.used - header - 12.;
        if available < 32. && pages.has_block() {
            pages.fresh()?;
            continue;
        }
        let start = offset;
        let mut used = header;
        while offset < source.len() {
            let height = row_height(&source[offset], cell_width);
            if offset > start && used + height > available + header {
                break;
            }
            if height > pages.height - header - 12. {
                return Err(fail(
                    "table",
                    "a table row is taller than a page; shorten or split this row",
                ));
            }
            offset += 1;
            used += height;
            if used >= available + header {
                break;
            }
        }
        let mut part = data_without(b, "rows");
        part["rows"] = Value::Array(source[start..offset].to_vec());
        part["continuation"] = (start > 0).into();
        part["rowOffset"] = start.into();
        pages.place(part, used + 12.)?;
        if offset >= source.len() {
            return Ok(());
        }
        pages.fresh()?;
    }
}
struct Run<'a> {
    raw: &'a Value,
    start: usize,
    end: usize,
}
struct Spacing {
    before: f64,
    after: f64,
    line: f64,
}

fn print_spacing(layout: Option<&ParagraphLayout>, font: f64) -> Result<Option<Spacing>> {
    let Some(layout) =
        layout.filter(|v| v.before.is_some() || v.after.is_some() || v.line.is_some())
    else {
        return Ok(None);
    };
    let invalid = || {
        fail(
            "pagination",
            "Word paragraph spacing is outside the supported range",
        )
    };
    let twips = |n: u32| {
        (n <= 31680)
            .then_some(f64::from(n) / 20.)
            .ok_or_else(invalid)
    };
    let default_line = font * 1.45;
    let line = match layout.line {
        None => default_line,
        Some(LineSpacing::Auto(n)) if (1..=31680).contains(&n) => {
            default_line * f64::from(n) / 240.
        }
        Some(LineSpacing::Exact(n)) => twips(n)?,
        Some(LineSpacing::AtLeast(n)) if n > 0 => default_line.max(twips(n)?),
        _ => return Err(invalid()),
    };
    // A smaller box can clip or overlap the glyphs. Refuse the print
    // instead of silently changing an exact value or dropping text.
    if line < font {
        return Err(invalid());
    }
    Ok(Some(Spacing {
        before: twips(layout.before.unwrap_or(0))?,
        after: twips(layout.after.unwrap_or(240))?,
        line,
    }))
}

fn text(pages: &mut Pages, b: &Value, width: f64, layout: Option<&ParagraphLayout>) -> Result<()> {
    let font = if b["type"] == "heading" {
        28. - b["level"].as_f64().unwrap() * 2.
    } else {
        11.
    };
    let spacing = print_spacing(layout, font)?;
    let line_height = spacing.as_ref().map_or(font * 1.45, |s| s.line);
    let cols = (width / (font * 1.05)).floor().max(1.) as usize;
    let source = if b.get("source").is_some() { 18. } else { 0. };
    let max_lines = (((pages.height - 12. - source) / line_height).floor() - 1.).max(1.) as usize;
    let mut utf16 = Vec::new();
    let mut runs = Vec::new();
    for raw in b["runs"].as_array().unwrap() {
        let start = utf16.len();
        utf16.extend(raw["text"].as_str().unwrap().encode_utf16());
        runs.push(Run {
            raw,
            start,
            end: utf16.len(),
        });
    }
    let mut at = 0;
    let mut first_run = 0;
    loop {
        let start = at;
        let mut n = 0;
        let mut before = 0.;
        let mut after = 12.;
        let mut limit = max_lines;
        if let Some(s) = &spacing {
            if start == 0 {
                before = s.before;
            }
            after = 0.;
            let available = pages.height - pages.used - source - before;
            limit = (available / line_height).floor().max(0.) as usize;
        }
        let mut previous = start;
        while n < limit && at < utf16.len() {
            previous = at;
            let mut end = utf16.len().min(at.saturating_add(cols));
            // Keep a surrogate pair together. A one-unit line still has to
            // admit the entire scalar to make progress on very narrow pages.
            if end < utf16.len()
                && (0xd800..=0xdbff).contains(&utf16[end - 1])
                && (0xdc00..=0xdfff).contains(&utf16[end])
            {
                if end - at == 1 {
                    end += 1;
                } else {
                    end -= 1;
                }
            }
            at = utf16[at..end]
                .iter()
                .position(|c| *c == 10)
                .map_or(end, |i| at + i + 1);
            n += 1;
        }
        if let Some(s) = &spacing {
            let available = pages.height - pages.used - source - before;
            if at == utf16.len() {
                after = s.after;
            }
            // Leave the final line for a new page if its trailing gap does
            // not fit. Newline-terminated fragments need a blank line too.
            let mut lines = n.max(1) + usize::from(at > start && utf16[at - 1] == 10);
            if n > 1 && lines as f64 * line_height + after > available {
                at = previous;
                n -= 1;
                after = 0.;
                lines = n + usize::from(utf16[at - 1] == 10);
            }
            if (at == start && at < utf16.len()) || lines as f64 * line_height + after > available {
                if pages.has_block() {
                    at = start;
                    pages.fresh()?;
                    continue;
                }
                return Err(fail(
                    "pagination",
                    "Word paragraph spacing exceeds the printable page",
                ));
            }
        }
        let mut part = data_without(b, "runs");
        let mut sliced = Vec::new();
        while first_run < runs.len() && runs[first_run].end <= start {
            first_run += 1;
        }
        for r in &runs[first_run..] {
            if r.start >= at {
                break;
            }
            let lo = start.max(r.start);
            let hi = at.min(r.end);
            if hi > lo {
                let mut value = data_without(r.raw, "text");
                value["text"] = String::from_utf16(&utf16[lo..hi])
                    .map_err(|_| WorkError::utf16_boundary())?
                    .into();
                sliced.push(value);
            }
        }
        part["runs"] = Value::Array(sliced);
        part["textStart"] = start.into();
        part["textEnd"] = at.into();
        part["continuation"] = (start > 0).into();
        let line_total = n.max(1) + usize::from(at > start && utf16[at - 1] == 10);
        if spacing.is_some() {
            // Only emitted after validation, never read from the saved block.
            part["printSpacing"] = json!([before, after, line_height]);
        }
        pages.place(
            part,
            line_total as f64 * line_height + before + after + source,
        )?;
        if at >= utf16.len() {
            return Ok(());
        }
        if spacing.is_some() {
            pages.fresh()?;
        }
    }
}
pub fn paginate(value: &Value) -> Result<Value> {
    paginate_for_print(value, None)
}

pub(crate) fn paginate_for_print(
    value: &Value,
    layouts: Option<&BTreeMap<String, ParagraphLayout>>,
) -> Result<Value> {
    let doc = validate(value, &mut ValidationContext::default())?;
    let p = &doc["page"];
    let dim = |k: &str| p[k].as_f64().unwrap();
    let width = dim("width") - dim("marginLeft") - dim("marginRight");
    let mut pages = Pages {
        pages: vec![],
        height: dim("height") - dim("marginTop") - dim("marginBottom"),
        used: 0.,
    };
    pages.fresh()?;
    for block in doc["blocks"].as_array().unwrap() {
        match block["type"].as_str().unwrap() {
            "pageBreak" => pages.fresh()?,
            "table" => table(&mut pages, block, width)?,
            "paragraph" | "heading" => {
                let layout = block["id"].as_str().and_then(|id| layouts?.get(id));
                text(&mut pages, block, width, layout)?;
            }
            "list" => {
                for (i, item) in block["items"].as_array().unwrap().iter().enumerate() {
                    let text = item["runs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|r| r["text"].as_str().unwrap())
                        .collect::<String>();
                    let h = (lines(&text, width - 24.) * 16 + 8) as f64;
                    if h > pages.height {
                        return Err(fail("list", "list item exceeds a page; split this item"));
                    }
                    let mut part = data_without(block, "items");
                    part["items"] = json!([item]);
                    part["itemOffset"] = i.into();
                    part["continuation"] = (i > 0).into();
                    pages.place(part, h)?;
                }
            }
            kind => {
                let h = if kind == "image" {
                    // Reserve the same trailing space passed to place below.
                    block["height"].as_f64().unwrap().min(pages.height - 12.)
                } else {
                    if 220. + 12. > pages.height {
                        return Err(fail("pagination", "chart is taller than the printable page"));
                    }
                    220.
                };
                let mut part = block.clone();
                part["displayHeight"] = h.into();
                pages.place(part, h + 12.)?;
            }
        }
    }
    Ok(Value::Array(pages.pages))
}

#[cfg(test)]
#[test]
fn paragraph_pagination_preserves_surrogates_and_utf16_offsets() {
    let block = json!({"id":"original","type":"paragraph","runs":[
        {"text":"A😀B", "bold":true}, {"text":"😃C", "italic":true}
    ]});
    // Test both a pair at the start and one straddling a line boundary.
    for width in [11.55, 23.1] {
        // One line per fragment makes every split visible in the result.
        let mut pages = Pages {
            pages: vec![],
            height: 50.,
            used: 0.,
        };
        pages.fresh().unwrap();
        text(&mut pages, &block, width, None).unwrap();
        let mut reconstructed = String::new();
        let mut offset = 0usize;
        let mut fragments = 0;
        for page in &pages.pages {
            for part in page["blocks"].as_array().unwrap() {
                assert_eq!(part["id"], "original");
                assert_eq!(part["textStart"].as_u64(), Some(offset as u64));
                assert_eq!(part["continuation"], offset != 0);
                let start = offset;
                for run in part["runs"].as_array().unwrap() {
                    let value = run["text"].as_str().unwrap();
                    offset += value.encode_utf16().count();
                    reconstructed.push_str(value);
                }
                assert!(offset > start);
                assert_eq!(part["textEnd"].as_u64(), Some(offset as u64));
                fragments += 1;
            }
        }
        assert!(fragments > 1);
        assert_eq!(reconstructed, "A😀B😃C");
        assert_eq!(offset, 7);
    }
}

#[cfg(test)]
#[test]
fn table_rejects_row_when_footer_exceeds_page() {
    let mut pages = Pages { pages: vec![], height: 88., used: 0. };
    pages.fresh().unwrap();
    let block = json!({"columns":["H"],"rows":[["123456789012345"]]});
    assert!(table(&mut pages, &block, 100.).is_err());
    assert!(pages.pages[0]["blocks"].as_array().unwrap().is_empty());
}

#[cfg(test)]
#[test]
fn image_pagination_reserves_trailing_space() {
    let doc = json!({"page":{"width":144,"height":144,"marginTop":36,"marginRight":36,
        "marginBottom":36,"marginLeft":36,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"image","type":"image","assetId":"asset","width":100,"height":100,"alt":""}]});
    let result = paginate(&doc).unwrap();
    assert_eq!(result[0]["blocks"][0]["displayHeight"], 60.);
    assert_eq!(result[0]["usedHeight"], 72.);
}

#[cfg(test)]
#[test]
fn chart_pagination_rejects_page_too_short() {
    let doc = json!({"page":{"width":144,"height":144,"marginTop":36,"marginRight":36,
        "marginBottom":36,"marginLeft":36,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"chart","type":"chart","chart":{"type":"bar","labels":["A"],"values":[1]}}]});
    assert!(paginate(&doc).is_err());
}
