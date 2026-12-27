#[path = "document_print_types.rs"]
pub mod source;
use super::{blocks, scene, WorkError};
use serde_json::Value;
use std::fmt::Write as _;

const MAX_HTML: usize = 64 * 1024 * 1024;
fn invalid(message: &str) -> WorkError {
    WorkError::plain("TypeError", message)
}
fn bounded(text: &str) -> Result<(), WorkError> {
    if text.len() > MAX_HTML {
        Err(invalid("Document print output exceeds its size limit"))
    } else {
        Ok(())
    }
}
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
fn escaped_size(ch: char) -> usize {
    match ch {
        '&' | '\'' => 5,
        '<' | '>' => 4,
        '"' => 6,
        _ => ch.len_utf8(),
    }
}
fn escape_bounded(s: &str, limit: usize) -> Result<String, WorkError> {
    let mut size = 0usize;
    for ch in s.chars() {
        size = size.checked_add(escaped_size(ch))
            .filter(|&size| size <= limit)
            .ok_or_else(|| invalid("Document print output exceeds its size limit"))?;
    }
    Ok(escape(s))
}
pub fn runs(value: &Value) -> Result<String, WorkError> {
    runs_with_limit(value, MAX_HTML)
}
fn runs_with_limit(value: &Value, limit: usize) -> Result<String, WorkError> {
    // This entry point also accepts direct callers outside validated documents.
    // Bound nested JS-style conversions before building their temporary strings.
    super::json::check_json_budget(value)?;
    let arr = value
        .as_array()
        .ok_or_else(|| invalid("runs.map is not a function"))?;
    let mut html = String::new();
    for r in arr {
        if r.is_null() {
            return Err(invalid("Cannot read properties of null (reading 'text')"));
        }
        let raw = match r.get("text") {
            Some(v) => scene::js_text(v)?,
            None => "undefined".into(),
        };
        // Count escaped bytes and markup before allocating the transformed run.
        let mut needed = html.len();
        for ch in raw.chars() {
            let size = match ch { '&' => 5, '<' | '>' => 4, '"' => 6, '\'' => 5, '\n' => 4, _ => ch.len_utf8() };
            needed = needed.checked_add(size).ok_or_else(|| invalid("Document print output exceeds its size limit"))?;
        }
        for (mark, tag) in [("bold", "strong"), ("italic", "em"), ("underline", "u"), ("code", "code")] {
            if scene::truthy(&r[mark]) {
                needed = needed.checked_add(tag.len() * 2 + 5).ok_or_else(|| invalid("Document print output exceeds its size limit"))?;
            }
        }
        if r["strike"] == true { needed = needed.checked_add(7).ok_or_else(|| invalid("Document print output exceeds its size limit"))?; }
        let colors = crate::work::blocks::colors::RunColors::from_run(r);
        let mut style = String::new();
        if let Some(color) = colors.foreground { write!(style, "color:#{color:06X};").unwrap(); }
        if let Some(color) = colors.background() { write!(style, "background-color:#{color:06X};").unwrap(); }
        if !style.is_empty() { needed = needed.checked_add(style.len() + 22).ok_or_else(|| invalid("Document print output exceeds its size limit"))?; }
        if needed > limit { return Err(invalid("Document print output exceeds its size limit")); }
        let mut t = escape(&raw).replace('\n', "<br>");
        for (mark, tag) in [
            ("bold", "strong"),
            ("italic", "em"),
            ("underline", "u"),
            ("code", "code"),
        ] {
            if scene::truthy(&r[mark]) {
                t = format!("<{tag}>{t}</{tag}>");
            }
        }
        if r["strike"] == true {
            t = format!("<s>{t}</s>");
        }
        if !style.is_empty() { t = format!("<span style=\"{style}\">{t}</span>"); }
        html.push_str(&t);
        bounded(&html)?;
    }
    Ok(html)
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn print_runs_preserve_optional_strike_and_existing_marks() {
    let input = serde_json::json!([
        {"text":"A<&", "strike":true, "underline":true},
        {"text":"B", "strike":false}, {"text":"C"}
    ]);
    assert_eq!(runs(&input).unwrap(), "<s><u>A&lt;&amp;</u></s>BC");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn print_runs_check_expansion_before_building_html() {
    let input = serde_json::json!([{"text":"&\n", "bold":true}]);
    assert_eq!(runs_with_limit(&input, 26).unwrap(), "<strong>&amp;<br></strong>");
    assert!(runs_with_limit(&input, 25).is_err());
    assert!(runs_with_limit(&serde_json::json!([{"text":"😀"}]), 3).is_err());
}
fn num(n: f64) -> String {
    ryu_js::Buffer::new().format_finite(n).into()
}
fn text(v: &Value) -> &str {
    v.as_str().expect("validated document text")
}
fn number(v: &Value) -> f64 {
    v.as_f64().expect("validated document number")
}
fn array(v: &Value) -> &[Value] {
    v.as_array().expect("validated document array")
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Presentation {
    Compatibility,
    Native,
}

#[path = "document_chart_multi.rs"]
mod multi;

pub(super) fn chart(c: &Value) -> Result<String, WorkError> {
    chart_for(c, Presentation::Native, false)
}

// Conservative Arial 11px advance estimates for the native SVG axis. Limit
// labels by their actual slot budget before applying SVG textLength, so wide
// glyphs stay readable even on charts with many categories.
fn axis_glyph_width(ch: char) -> f64 {
    match ch {
        ' ' | 'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' => 4.,
        'M' | 'W' | 'm' | 'w' | '@' | '%' => 11.,
        c if c.is_ascii() => 9.,
        c if (0x300..=0x36f).contains(&(c as u32)) => 0.,
        c if (c as u32) >= 0x1f000 => 16.,
        _ => 13.,
    }
}
fn native_axis_label(raw: &str, available: f64) -> (String, bool) {
    let width: f64 = raw.chars().map(axis_glyph_width).sum();
    if width <= available { return (raw.to_owned(), false); }
    let budget = (available - axis_glyph_width('…')).max(0.);
    let mut used = 0.;
    let mut prefix = String::new();
    for ch in raw.chars() {
        let next = used + axis_glyph_width(ch);
        if next > budget { break; }
        prefix.push(ch);
        used = next;
    }
    prefix.push('…');
    (prefix, true)
}

fn chart_for(c: &Value, presentation: Presentation, has_print_table: bool) -> Result<String, WorkError> {
    if c.get("additionalSeries").is_some() || c.get("grouping").is_some() {
        return multi::chart(c, presentation, has_print_table);
    }
    let vals = array(&c["values"]);
    let labels = array(&c["labels"]);
    let min = vals.iter().map(number).fold(0f64, f64::min);
    let max = vals.iter().map(number).fold(1f64, f64::max);
    let native = presentation == Presentation::Native;
    // Reserve a conservative width for the rendered numeric endpoints. Native
    // charts may contain long signed or exponential values.
    let left = if native {
        (num(min).len().max(num(max).len()) as f64 * 8. + 12.).clamp(44., 260.)
    } else { 44. };
    let plot_width = 580. - left;
    let label_available = (plot_width / vals.len() as f64 - 4.).max(1.);
    let native_labels = if native && labels.len() <= 12 {
        labels.iter().map(|label| native_axis_label(text(label), label_available)).collect::<Vec<_>>()
    } else { Vec::new() };
    let x = |i: usize| left + (i as f64 + 0.5) * plot_width / vals.len() as f64;
    let y = |v: f64| 26. + (max - v) / (max - min) * 152.;
    let baseline = y(0.);
    let title = c["title"].as_str().or_else(|| if native { c["seriesName"].as_str() } else { None });
    let tag = escape(title.unwrap_or("Chart"));
    let alt = escape(
        &title
            .map(String::from)
            .unwrap_or_else(|| format!("{} chart", text(&c["type"]))),
    );
    // Use a conservative upper estimate for 11px bold Arial, including
    // wide ASCII glyphs and fallback CJK/emoji. SVG textLength caps the
    // visible title while title and aria-label retain the original text.
    let title_fit = if native && title.is_some_and(|s| s.chars().map(|c| if c.is_ascii() { 12usize } else { 24 }).sum::<usize>() > 536) {
        r#" textLength="536" lengthAdjust="spacingAndGlyphs""#
    } else { "" };
    let description = if native {
        let labels_note = if labels.len() > 12 {
            " Axis labels are omitted."
        } else if native_labels.iter().any(|(_, shortened)| *shortened) {
            " Long axis labels are abbreviated."
        } else {
            ""
        };
        let data_note = if has_print_table { "Full labels and values follow in the data table." } else { "Full labels and values are available in the editable chart." };
        let mut desc = format!("<desc>{} data points.{labels_note} {data_note} Chart data: ", labels.len());
        if let Some(series) = c["seriesName"].as_str().filter(|s| Some(*s) != title) {
            write!(desc, "Series {}. ", escape(series)).unwrap();
        }
        for (label, value) in labels.iter().zip(vals) {
            write!(desc, "{}: {}; ", escape(text(label)), num(number(value))).unwrap();
            bounded(&desc)?;
        }
        desc.push_str("</desc>");
        desc
    } else {
        String::new()
    };
    let color = if native {
        c["color"].as_str().filter(|s| s.strip_prefix('#').is_some_and(|v|
            v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))).unwrap_or("#4676cf")
    } else { "#4676cf" };
    if c["type"] == "horizontalBar" {
        // Signed bars share a vertical zero axis. The full data stays in the
        // description and the printable data table even for dense charts.
        let left = if labels.len() <= 12 { 170. } else { 44. };
        let x = |v: f64| left + (v - min) / (max - min) * (580. - left);
        let zero = x(0.);
        let mut out = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" role="img" aria-label="{alt}" viewBox="0 0 600 220" width="100%" height="220"><title>{tag}</title>{description}<g font-family="Arial" font-size="11" fill="#182132"><text x="44" y="16" font-weight="bold"{title_fit}>{tag}</text><line x1="{}" y1="26" x2="{}" y2="190" stroke="#697386"/>"##,
            num(zero), num(zero)
        );
        let slot = 160. / vals.len().max(1) as f64;
        let horizontal_labels = if native && labels.len() <= 12 {
            labels.iter().map(|label| native_axis_label(text(label), 120.)).collect::<Vec<_>>()
        } else { Vec::new() };
        for (i, value) in vals.iter().map(number).enumerate() {
            let y = 28. + i as f64 * slot;
            let label = escape(text(&labels[i]));
            write!(out, r##"<rect x="{}" y="{}" width="{}" height="{}" fill="{color}"><title>{label}: {}</title></rect>"##,
                num(x(value).min(zero)), num(y + slot * 0.18),
                num((x(value) - zero).abs()), num(slot * 0.64), num(value)).unwrap();
            if labels.len() <= 12 {
                if native {
                    // Keep short labels at their natural width. Long labels
                    // are abbreviated at scalar boundaries and remain
                    // available in the chart description and print table.
                    write!(out, r#"<text x="164" y="{}" text-anchor="end">{}</text>"#,
                        num(y + slot * 0.7), escape(&horizontal_labels[i].0)).unwrap();
                } else {
                    write!(out, r#"<text x="164" y="{}" text-anchor="end" textLength="120" lengthAdjust="spacingAndGlyphs">{label}</text>"#, num(y + slot * 0.7)).unwrap();
                }
            }
        }
        write!(out, r#"<text x="{left}" y="206">{}</text><text x="580" y="206" text-anchor="end">{}</text>"#, num(min), num(max)).unwrap();
        if native {
            let note = if has_print_table {
                if horizontal_labels.iter().any(|(_, shortened)| *shortened) {
                    "Labels abbreviated; full data follows in the table."
                } else { "Full data follows in the table." }
            } else { "Full data is available in the editable chart." };
            write!(out, r#"<text x="44" y="216" font-size="9">{note}</text>"#).unwrap();
        }
        out.push_str("</g></svg>");
        bounded(&out)?;
        return Ok(out);
    }
    // Right-align native numeric labels against the plot boundary. Explicit SVG
    // lengths keep the complete numbers inside the reserved gutter even when
    // the print renderer substitutes a different Arial font.
    let axis_labels = if native {
        let endpoint = |value: f64, y: u32| {
            let label = num(value);
            let width = label.len() * 7;
            format!(
                r#"<text x="{}" y="{y}" text-anchor="end" textLength="{width}" lengthAdjust="spacingAndGlyphs">{label}</text>"#,
                num(left - 8.)
            )
        };
        format!("{}{}", endpoint(max, 31), endpoint(min, 178))
    } else {
        format!(r#"<text x="3" y="31">{}</text><text x="3" y="178">{}</text>"#, num(max), num(min))
    };
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" role="img" aria-label="{alt}" viewBox="0 0 600 220" width="100%" height="220"><title>{tag}</title>{description}<g font-family="Arial" font-size="11" fill="#182132"><text x="44" y="16" font-weight="bold"{title_fit}>{tag}</text><line x1="{left}" y1="{base}" x2="580" y2="{base}" stroke="#697386"/>{axis_labels}"##,
        left = num(left),
        base = num(baseline)
    );
    let line = c["type"] == "line";
    if line {
        let points = vals
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{},{}", num(x(i)), num(y(number(v)))))
            .collect::<Vec<_>>()
            .join(" ");
        write!(
            out,
            r##"<polyline points="{points}" fill="none" stroke="{color}" stroke-width="2"/>"##
        )
        .unwrap();
    }
    for (i, v) in vals.iter().map(number).enumerate() {
        let title = format!("<title>{}: {}</title>", escape(text(&labels[i])), num(v));
        if line {
            write!(
                out,
                r##"<circle cx="{}" cy="{}" r="3" fill="{color}">{title}</circle>"##,
                num(x(i)),
                num(y(v))
            )
            .unwrap();
        } else {
            let slot = plot_width / vals.len() as f64;
            write!(
                out,
                r##"<rect x="{}" y="{}" width="{}" height="{}" fill="{color}">{title}</rect>"##,
                num(x(i) - slot * 0.32),
                num(y(v).min(baseline)),
                num(slot * 0.64),
                num((y(v) - baseline).abs().max(1.))
            )
            .unwrap();
        }
    }
    let abbreviated = native_labels.iter().any(|(_, shortened)| *shortened);
    if labels.len() <= 12 {
        for (i, label) in labels.iter().enumerate() {
            let raw = text(label);
            let part = if native {
                native_labels[i].0.clone()
            } else {
                let units: Vec<_> = raw.encode_utf16().take(18).collect();
                String::from_utf16(&units).map_err(|_| {
                    WorkError::plain(
                        "UnsupportedWorkBoundary",
                        "Chart label truncates a UTF-16 surrogate pair.",
                    )
                })?
            };
            let available = label_available;
            let estimated: f64 = part.chars().map(axis_glyph_width).sum();
            let fit = if native && estimated > available {
                format!(r#" textLength="{}" lengthAdjust="spacingAndGlyphs""#, num(available))
            } else { String::new() };
            write!(
                out,
                r#"<text x="{}" y="{}" text-anchor="middle"{}>{}</text>"#,
                num(x(i)),
                if native { 200 } else { 208 },
                fit,
                escape(&part)
            )
            .unwrap();
        }
    } else {
        let note = if native {
            "data points; axis labels omitted."
        } else {
            "data points; see editable chart data"
        };
        write!(
            out,
            r#"<text x="44" y="{}">{} {note}</text>"#,
            if native { 200 } else { 208 },
            labels.len()
        )
        .unwrap();
    }
    if native {
        let note = if has_print_table {
            if labels.len() <= 12 && abbreviated {
                "Labels abbreviated; full data follows in the table."
            } else {
                "Full data follows in the table."
            }
        } else if labels.len() <= 12 && abbreviated {
            "Labels abbreviated; values not shown. See editable chart."
        } else {
            "Values not shown. See editable chart."
        };
        write!(out, r#"<text x="44" y="216" font-size="9">{note}</text>"#).unwrap();
    }
    out.push_str("</g></svg>");
    Ok(out)
}
pub struct PrintHtml {
    pub html: String,
    pub pages: usize,
    pub images: u32,
    pub charts: u32,
    pub width: f64,
    pub height: f64,
}
/// The caller resolves only saved, approved asset IDs. The serializer itself
/// performs no file or network IO.
pub fn render(
    data: &Value,
    title: &str,
    image: impl FnMut(&str) -> Result<Option<String>, WorkError>,
) -> Result<PrintHtml, WorkError> {
    render_for(data, title, image, Presentation::Compatibility, None)
}

// Expand chart data into ordinary table blocks before pagination. This uses the
// same measured page fragmentation as document tables and keeps every value in
// selectable text. Synthetic IDs must not collide with any document or list ID.
// Keep long chart labels selectable when a single table row would exceed a
// page. Each continuation is a distinct row; iterate Rust chars so a Unicode
// scalar is never split, and keep the numeric value on the first row only.
#[cfg(test)]
fn chart_table_rows(chart: &Value, page: &Value, remaining: &mut usize) -> Result<Vec<Value>, WorkError> {
    series_table_rows(chart, chart, page, remaining)
}

fn series_table_rows(chart: &Value, series: &Value, page: &Value, remaining: &mut usize) -> Result<Vec<Value>, WorkError> {
    let width = number(&page["width"]) - number(&page["marginLeft"]) - number(&page["marginRight"]);
    let height = number(&page["height"]) - number(&page["marginTop"]) - number(&page["marginBottom"]);
    let cell_width = (width / 2. - 14.).max(10.);
    let capacity = (cell_width / (11. * 0.53)).floor().max(1.) as usize;
    let line_count = |s: &str| s.split('\n').map(|line| line.encode_utf16().count().div_ceil(capacity).max(1)).sum::<usize>();
    let header = (line_count("Category").max(line_count("Value")) * 16 + 16) as f64;
    let maximum_lines = ((height - header - 28.) / 16.).floor().max(1.) as usize;
    let mut rows = Vec::new();
    let mut append = |row| -> Result<(), WorkError> {
        *remaining = remaining.checked_sub(1)
            .ok_or_else(|| WorkError::plain("WorkPrintLimit", "Full chart data exceeds the print table budget. Split the document and retry."))?;
        rows.push(row);
        Ok(())
    };
    for (label, value) in array(&chart["labels"]).iter().zip(array(&series["values"])) {
        let label = text(label);
        let value = num(number(value));
        if line_count(label) <= maximum_lines {
            append(serde_json::json!([label, value]))?;
            continue;
        }
        // One logical line per fragment gives the layout estimator a bounded
        // row even for newline-heavy text. Empty fragments retain newlines.
        let mut part = String::new();
        let mut units = 0usize;
        let mut first = true;
        for ch in label.chars() {
            if !part.is_empty() && (ch == '\n' || units + ch.len_utf16() > capacity) {
                append(serde_json::json!([part, if first { value.as_str() } else { "" }]))?;
                first = false;
                part = String::new();
                units = 0;
            }
            part.push(ch);
            units += ch.len_utf16();
            if ch == '\n' {
                append(serde_json::json!([part, if first { value.as_str() } else { "" }]))?;
                first = false;
                part = String::new();
                units = 0;
            }
        }
        if !part.is_empty() { append(serde_json::json!([part, if first { value.as_str() } else { "" }]))?; }
    }
    Ok(rows)
}
fn with_chart_tables(data: &Value) -> Result<Value, WorkError> {
    let mut doc = blocks::validate(data, &mut super::ValidationContext::default())?;
    fn collect_ids(v: &Value, ids: &mut std::collections::HashSet<String>) {
        match v {
            Value::Object(map) => {
                if let Some(id) = map.get("id").and_then(Value::as_str) {
                    ids.insert(id.to_owned());
                }
                for value in map.values() { collect_ids(value, ids); }
            }
            Value::Array(values) => for value in values { collect_ids(value, ids); },
            _ => {}
        }
    }
    let mut ids = std::collections::HashSet::new();
    collect_ids(&doc, &mut ids);
    let original = std::mem::take(doc["blocks"].as_array_mut().expect("validated blocks"));
    let mut expanded = Vec::with_capacity(original.len());
    let mut next = 0usize;
    // Limit transient expansion before a potentially newline-heavy chart
    // allocates hundreds of thousands of individual JSON cells.
    let mut remaining_rows = 32_000;
    for block in original {
        let mut tables = Vec::new();
        if block["type"] == "chart" {
            let chart = &block["chart"];
            let title = chart["title"].as_str().map(str::to_owned)
                .unwrap_or_else(|| format!("{} chart", text(&chart["type"])));
            let extra = chart["additionalSeries"].as_array().map_or(&[][..], Vec::as_slice);
            for (index, series) in std::iter::once(chart).chain(extra).enumerate() {
                let caption = if extra.is_empty() {
                    title.clone()
                } else {
                    let name = series["seriesName"].as_str().unwrap_or("");
                    format!("{title} · Series {} {name}", index + 1)
                };
                tables.push((caption, series_table_rows(chart, series, &doc["page"], &mut remaining_rows)?));
            }
        }
        expanded.push(block);
        for (title, rows) in tables {
            // SVG titles and descriptions are not consistently included in PDF
            // tag trees. A real heading makes each following data table
            // discoverable by its chart title in the exported document.
            let heading_id = loop {
                let candidate = format!("__musebench_chart_data_{next}");
                next += 1;
                if ids.insert(candidate.clone()) { break candidate; }
            };
            expanded.push(serde_json::json!({
                "id": heading_id, "type": "heading", "level": 3,
                "runs": [{"text": format!("Chart data: {title}")}]
            }));
            // Persisted table validation limits each block to 2,000 rows.
            // Split generated continuations into separate validated tables.
            for chunk in rows.chunks(2000) {
                let id = loop {
                    let candidate = format!("__musebench_chart_data_{next}");
                    next += 1;
                    if ids.insert(candidate.clone()) { break candidate; }
                };
                expanded.push(serde_json::json!({"id": id, "type": "table", "columns": ["Category", "Value"], "rows": chunk}));
            }
        }
    }
    doc["blocks"] = Value::Array(expanded);
    Ok(doc)
}

fn render_for(
    data: &Value,
    title: &str,
    mut image: impl FnMut(&str) -> Result<Option<String>, WorkError>,
    presentation: Presentation,
    layouts: Option<&std::collections::BTreeMap<String, source::ParagraphLayout>>,
) -> Result<PrintHtml, WorkError> {
    // A native chart's SVG abbreviates labels. Never silently print that
    // abbreviated view when the full, selectable data table cannot fit the
    // bounded print layout. The caller can split the document and retry.
    let expanded_layout = if presentation == Presentation::Native
        && data["blocks"].as_array().is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "chart"))
    {
        let expanded = with_chart_tables(data)?;
        let layout = blocks::pagination::paginate_for_print(&expanded, layouts).map_err(|error| {
            WorkError::plain("WorkPrintLimit", format!(
                "Full chart data could not be paginated. Split the document and retry. {}",
                error.message
            ))
        })?;
        Some(layout)
    } else { None };
    let has_print_table = expanded_layout.is_some();
    let layout = match expanded_layout {
        Some(layout) => layout,
        None => blocks::pagination::paginate_for_print(data, layouts)?,
    };
    let pages = array(&layout);
    let page = &data["page"];
    let mut style = include_str!("document_print_style.css").to_owned();
    if presentation == Presentation::Native {
        // Ask the print engine to preserve author-specified run colors and fills.
        style.push_str("*{-webkit-print-color-adjust:exact;print-color-adjust:exact}");
        style.push_str("header,footer,h1,h2,h3,h4,h5,h6,li{white-space:pre-wrap;overflow-wrap:anywhere}footer{display:flow-root}");
    } else {
        // The legacy inline style ended at the last rule, without a file newline.
        style.truncate(style.trim_end().len());
    }
    for name in [
        "width",
        "height",
        "marginTop",
        "marginRight",
        "marginBottom",
        "marginLeft",
    ] {
        style = style.replace(&format!("${{p.{name}}}"), &num(number(&page[name])));
    }
    let language = match page.get("language") {
        Some(value) => value.as_str().filter(|tag| blocks::valid_language(tag))
            .ok_or_else(|| invalid("Invalid document language tag"))?,
        None => "und",
    };
    let language_attr = if presentation == Presentation::Native {
        format!(r#" lang="{language}""#)
    } else {
        String::new()
    };
    let mut out = format!(
        r#"<!doctype html><html{language_attr}><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: musebench-work-asset:; style-src 'unsafe-inline'"><title>{}</title><style>{style}</style></head><body>"#,
        escape_bounded(title, MAX_HTML.saturating_sub(style.len()))?
    );
    let header = escape(text(&page["header"]));
    let footer = escape(text(&page["footer"]));
    let mut images = 0;
    let mut charts = 0;
    for (index, pg) in pages.iter().enumerate() {
        let repeated = if presentation == Presentation::Native && index > 0 { r#" aria-hidden="true""# } else { "" };
        write!(out, r#"<section class="page"><header{repeated}>{header}</header>"#).unwrap();
        let blocks = array(&pg["blocks"]);
        for (position, b) in blocks.iter().enumerate() {
            match text(&b["type"]) {
                "paragraph" | "heading" => {
                    let tag = if b["type"] == "heading" {
                        format!("h{}", num(number(&b["level"])))
                    } else {
                        "p".into()
                    };
                    let body = runs(&b["runs"])?;
                    let align = b["id"]
                        .as_str()
                        .and_then(|id| layouts?.get(id)?.alignment)
                        .map(|value| match value {
                            source::ParagraphAlignment::Left => "left",
                            source::ParagraphAlignment::Center => "center",
                            source::ParagraphAlignment::Right => "right",
                            // A page boundary is not a paragraph break. Only
                            // the final fragment should have a ragged last line.
                            source::ParagraphAlignment::Justify
                                if position + 1 == blocks.len()
                                    && pages
                                        .get(index + 1)
                                        .and_then(|next| array(&next["blocks"]).first())
                                        .is_some_and(|next| next["id"] == b["id"]) =>
                            {
                                "justify;text-align-last:justify"
                            }
                            source::ParagraphAlignment::Justify => "justify",
                        });
                    let mut css = align.map(|a| format!("text-align:{a}")).unwrap_or_default();
                    if let Some(spacing) = b.get("printSpacing") {
                        // These numbers come only from the typed pagination
                        // projection. Never interpolate imported CSS or XML.
                        if !css.is_empty() {
                            css.push(';');
                        }
                        write!(
                            css,
                            "margin:0;padding-top:{}pt;padding-bottom:{}pt;line-height:{}pt",
                            num(number(&spacing[0])),
                            num(number(&spacing[1])),
                            num(number(&spacing[2]))
                        )
                        .unwrap();
                    }
                    let style = if css.is_empty() {
                        String::new()
                    } else {
                        format!(" style=\"{css}\"")
                    };
                    write!(
                        out,
                        "<{tag}{style}>{}</{tag}>",
                        if body.is_empty() { "&nbsp;" } else { &body }
                    )
                    .unwrap();
                }
                "table" => {
                    out.push_str("<table><thead><tr>");
                    for col in array(&b["columns"]) {
                        if presentation == Presentation::Native {
                            write!(out, "<th scope=\"col\">{}</th>", escape(text(col))).unwrap();
                        } else {
                            write!(out, "<th>{}</th>", escape(text(col))).unwrap();
                        }
                    }
                    out.push_str("</tr></thead><tbody>");
                    for row in array(&b["rows"]) {
                        out.push_str("<tr>");
                        for val in array(row) {
                            write!(out, "<td>{}</td>", escape(text(val))).unwrap();
                        }
                        out.push_str("</tr>");
                    }
                    out.push_str("</tbody></table>");
                }
                "list" => {
                    let tag = if b["ordered"] == true { "ol" } else { "ul" };
                    if tag == "ol" {
                        write!(
                            out,
                            r#"<ol start="{}">"#,
                            b["itemOffset"].as_u64().unwrap_or(0) + 1
                        )
                        .unwrap();
                    } else {
                        out.push_str("<ul>");
                    }
                    for i in array(&b["items"]) {
                        write!(out, "<li>{}</li>", runs(&i["runs"])?).unwrap();
                    }
                    write!(out, "</{tag}>").unwrap();
                }
                "image" => {
                    let alt = escape(text(&b["alt"]));
                    if let Some(url) = image(text(&b["assetId"]))?.filter(|s| !s.is_empty()) {
                        if ![
                            "data:image/png;base64,",
                            "data:image/jpeg;base64,",
                            "data:image/webp;base64,",
                            "musebench-work-asset:",
                        ]
                        .iter()
                        .any(|p| {
                            url.get(..p.len())
                                .is_some_and(|s| s.eq_ignore_ascii_case(p))
                        }) {
                            return Err(invalid("Unsafe document asset URL"));
                        }
                        let url = escape_bounded(&url, MAX_HTML.saturating_sub(out.len()))?;
                        let width = number(&b["width"]).min(
                            number(&page["width"])
                                - number(&page["marginLeft"])
                                - number(&page["marginRight"]),
                        );
                        let height = number(b.get("displayHeight").unwrap_or(&b["height"]));
                        if presentation == Presentation::Native {
                            let original_width = number(&b["width"]);
                            let original_height = number(&b["height"]);
                            let scale = (width / original_width).min(height / original_height).min(1.);
                            write!(out,r#"<img src="{}" alt="{alt}" style="display:block;width:{}pt;height:{}pt;object-fit:contain">"#,
                                url,num(original_width * scale),num(original_height * scale)).unwrap();
                        } else {
                            write!(out,r#"<img src="{}" alt="{alt}" style="width:{}pt;max-height:{}pt;object-fit:contain">"#,url,num(width),num(height)).unwrap();
                        }
                        images += 1;
                    } else {
                        if presentation == Presentation::Native {
                            let description = if text(&b["alt"]).trim().is_empty() {
                                escape(text(&b["assetId"]))
                            } else {
                                alt
                            };
                            write!(out, "<p>[Missing image: {description}]</p>").unwrap();
                        } else {
                            write!(out, "<p>[Missing image: {alt}]</p>").unwrap();
                        }
                    }
                }
                "chart" => {
                    let svg = chart_for(&b["chart"], presentation, has_print_table)?;
                    write!(out, "<figure>{svg}</figure>").unwrap();
                    charts += 1;
                }
                _ => (),
            }
            if let Some(src) = b.get("source") {
                write!(out, "<small>Source: {}", escape(text(&src["label"]))).unwrap();
                if let Some(url) = src["url"].as_str().filter(|s| !s.is_empty()) {
                    if presentation == Presentation::Native {
                        // Validation allows only HTTP(S); escape both attribute and text.
                        write!(out, " — <a href=\"{}\" aria-label=\"{}: {}\">{}</a>", escape(url), escape(text(&src["label"])), escape(url), escape(url)).unwrap();
                    } else {
                        write!(out, " — {}", escape(url)).unwrap();
                    }
                }
                out.push_str("</small>");
            }
            bounded(&out)?;
        }
        write!(out, "<footer{repeated}>{footer}").unwrap();
        if page["pageNumbers"] == true {
            let counter_hidden = if presentation == Presentation::Native { r#" aria-hidden="true""# } else { "" };
            write!(
                out,
                r#" <span style="float:right"{counter_hidden}>{} / {}</span>"#,
                index + 1,
                pages.len()
            )
            .unwrap();
        }
        out.push_str("</footer></section>");
    }
    out.push_str("</body></html>");
    bounded(&out)?;
    Ok(PrintHtml {
        html: out,
        pages: pages.len(),
        images,
        charts,
        width: number(&page["width"]),
        height: number(&page["height"]),
    })
}

#[cfg(test)]
#[test]
fn native_print_fits_images_without_distorting_aspect_ratio() {
    let data = serde_json::json!({"page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
        "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"wide","type":"image","assetId":"wide","width":800,"height":400,"alt":"Wide"},
            {"id":"tall","type":"image","assetId":"tall","width":100,"height":1000,"alt":"Tall"}]});
    let html = render_for(&data, "Images", |_| Ok(Some("data:image/png;base64,AA==".into())), Presentation::Native, None).unwrap().html;
    assert!(html.contains("width:400pt;height:200pt;object-fit:contain"));
    assert!(html.contains("width:58.8pt;height:588pt;object-fit:contain"));
}

#[cfg(test)]
#[test]
fn pdf_alignment_applies_to_each_paginated_fragment_without_affecting_other_blocks() {
    use source::ParagraphAlignment;
    let data = serde_json::json!({"page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
        "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"bound","type":"paragraph","runs":[{"text":"hello ".repeat(2200)}]},
            {"id":"unbound","type":"paragraph","runs":[{"text":"Plain"}]}]});
    let align = std::collections::BTreeMap::from([(
        "bound".to_string(),
        source::ParagraphLayout {
            alignment: Some(ParagraphAlignment::Center),
            ..Default::default()
        },
    )]);
    let rendered = render_for(
        &data,
        "Title",
        |_| Ok(None),
        Presentation::Native,
        Some(&align),
    )
    .unwrap();
    assert!(rendered.pages > 1);
    assert!(
        rendered
            .html
            .matches("<p style=\"text-align:center\">")
            .count()
            > 1
    );
    assert!(rendered.html.contains("<p>Plain</p>"));
    let ordinary = render_for(&data, "Title", |_| Ok(None), Presentation::Native, None).unwrap();
    assert_eq!(ordinary.pages, rendered.pages);
    assert!(!ordinary.html.contains("text-align:center"));
    let align = std::collections::BTreeMap::from([(
        "bound".to_string(),
        source::ParagraphLayout {
            alignment: Some(ParagraphAlignment::Justify),
            ..Default::default()
        },
    )]);
    let justified = render_for(
        &data,
        "Title",
        |_| Ok(None),
        Presentation::Native,
        Some(&align),
    )
    .unwrap();
    let fragments = justified
        .html
        .matches(r#"<p style="text-align:justify"#)
        .count();
    assert!(fragments >= 3);
    assert_eq!(
        justified.html.matches("text-align-last:justify").count(),
        fragments - 1
    );
}

#[cfg(test)]
#[test]
fn word_print_spacing_follows_fragments_and_preserves_unbound_text() {
    use source::{LineSpacing, ParagraphLayout};
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"bound","type":"paragraph","runs":[{"text":"🍂".repeat(1800)}]},
            {"id":"unbound","type":"paragraph","runs":[{"text":"Plain"}]}]});
    let render = |layout| {
        let rows = std::collections::BTreeMap::from([("bound".to_owned(), layout)]);
        render_for(
            &data,
            "Title",
            |_| Ok(None),
            Presentation::Native,
            Some(&rows),
        )
    };
    let mut layout = ParagraphLayout {
        before: Some(200),
        after: Some(340),
        line: Some(LineSpacing::Exact(600)),
        alignment: None,
    };
    let output = render(layout).unwrap();
    assert!(output.pages > 3);
    assert_eq!(output.html.matches("padding-top:10pt").count(), 1);
    assert_eq!(output.html.matches("padding-bottom:17pt").count(), 1);
    assert!(output.html.matches("line-height:30pt").count() > 3);
    assert_eq!(output.html.matches('🍂').count(), 1800);
    assert!(output.html.contains("<p>Plain</p>"));
    layout.line = Some(LineSpacing::AtLeast(500));
    assert!(render(layout).unwrap().html.contains("line-height:25pt"));
    layout.line = Some(LineSpacing::Auto(480));
    assert!(render(layout).unwrap().pages > render(ParagraphLayout::default()).unwrap().pages);
    layout.line = Some(LineSpacing::Exact(0));
    assert!(render(layout).is_err());
    layout.line = None;
    layout.before = Some(31680);
    assert!(render(layout).is_err());
    layout.before = Some(31681);
    assert!(render(layout).is_err());
}

#[cfg(test)]
mod chart_disclosure_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_chart_reserves_axis_and_fits_long_text() {
        let title = "A wide chart title 🗺️ ".repeat(5);
        let chart_data = json!({"type":"bar", "title":title,
            "labels":vec!["界界界界界界界界界界"; 12],
            "values":[-1000000000000i64, 1000000000000i64, 0,0,0,0,0,0,0,0,0,0]});
        let html = chart(&chart_data).unwrap();
        assert!(html.contains("<line x1=\"124\""));
        assert!(html.contains("textLength=\"536\" lengthAdjust=\"spacingAndGlyphs\""));
        assert!(html.contains("界…</text>"));
        assert!(html.contains(&format!("<title>{}</title>", escape(&title))));
    }

    #[test]
    fn native_chart_caps_wide_titles_without_losing_accessible_text() {
        for title in ["W".repeat(50), "界".repeat(30), "🗺️".repeat(20)] {
            let data = json!({"type":"bar", "title":title, "labels":["A"], "values":[1]});
            let html = chart(&data).unwrap();
            assert!(html.contains("textLength=\"536\" lengthAdjust=\"spacingAndGlyphs\""));
            assert!(html.contains(&format!("<title>{}</title>", escape(&title))));
            assert!(html.contains(&format!("aria-label=\"{}\"", escape(&title))));
        }
    }

    #[test]
    fn native_numeric_endpoints_fit_the_reserved_gutter() {
        for values in [
            json!([-1000000000000i64, 1000000000000i64]),
            json!([-1.234567890123456e120, 9.876543210987654e119]),
            json!([-0.000000000123456789, 1.0000000001234567]),
        ] {
            let data = json!({"type":"bar", "labels":["A","B"], "values":values});
            let svg = chart(&data).unwrap();
            let min = array(&data["values"]).iter().map(number).fold(0f64, f64::min);
            let max = array(&data["values"]).iter().map(number).fold(1f64, f64::max);
            let left = (num(min).len().max(num(max).len()) as f64 * 8. + 12.).clamp(44., 260.);
            for (value, y) in [(max, 31), (min, 178)] {
                let label = num(value);
                let width = label.len() * 7;
                assert!(left - 8. - width as f64 >= 0.);
                let expected = format!(
                    r#"<text x="{}" y="{y}" text-anchor="end" textLength="{width}" lengthAdjust="spacingAndGlyphs">{label}</text>"#,
                    num(left - 8.)
                );
                assert!(svg.contains(&expected));
            }
            let compatibility = chart_for(&data, Presentation::Compatibility, false).unwrap();
            assert!(compatibility.contains(&format!(r#"<text x="3" y="31">{}</text>"#, num(max))));
        }
    }

    #[test]
    fn native_chart_discloses_missing_print_data() {
        let long = json!({"type":"bar", "labels":[format!("A very long category label{}", "W".repeat(100))], "values":[3]});
        let html = chart(&long).unwrap();
        assert!(html.contains("Labels abbreviated; values not shown. See editable chart."));
        assert!(html.contains(&format!("A very long category label{}: 3;", "W".repeat(100))));
        let many = json!({"type":"bar", "labels":vec!["category"; 13], "values":vec![3; 13]});
        let html = chart(&many).unwrap();
        assert!(html.contains("13 data points; axis labels omitted."));
        assert_eq!(html.matches("category: 3;").count(), 13);
        assert!(html.contains("Values not shown. See editable chart."));
        let short = json!({"type":"bar", "labels":["A"], "values":[3]});
        assert!(chart(&short).unwrap().contains("Values not shown. See editable chart."));
    }
}

#[cfg(test)]
#[test]
fn native_print_scopes_headers_and_links_validated_sources() {
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"t","type":"table","columns":["A & B"],"rows":[["value"]],
            "source":{"label":"Reference","url":"https://example.com/?a=1&b=2"}}]
    });
    let native = render_for(&data, "Title", |_| Ok(None), Presentation::Native, None).unwrap();
    assert!(native.html.contains("<th scope=\"col\">A &amp; B</th>"));
    assert!(native.html.contains("<a href=\"https://example.com/?a=1&amp;b=2\" aria-label=\"Reference: https://example.com/?a=1&amp;b=2\">https://example.com/?a=1&amp;b=2</a>"));
    let compat = render(&data, "Title", |_| Ok(None)).unwrap();
    assert!(compat.html.contains("<th>A &amp; B</th>"));
    let mut unsafe_data = data.clone();
    unsafe_data["blocks"][0]["source"]["url"] = "javascript:alert(1)".into();
    assert!(render_for(&unsafe_data, "Title", |_| Ok(None), Presentation::Native, None).is_err());
}

#[cfg(test)]
#[test]
fn native_chart_data_table_paginates_full_unicode_labels_and_values() {
    let labels: Vec<String> = (0..13).map(|i| format!("Category {i} {}", "😀wide".repeat(12))).collect();
    let values: Vec<i32> = (-6..7).collect();
    let data = serde_json::json!({
        "page":{"width":500,"height":400,"marginTop":40,"marginBottom":40,
            "marginLeft":40,"marginRight":40,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"chart","type":"chart","chart":{"type":"bar","labels":labels,"values":values}}]
    });
    let output = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None).unwrap();
    assert!(output.pages > 1);
    assert!(output.html.contains("<th scope=\"col\">Category</th>"));
    for (label, value) in labels.iter().zip(values.iter()) {
        assert!(output.html.contains(&format!("<td>{}</td><td>{value}</td>", escape(label))));
    }
    assert!(output.html.contains("Full data follows in the table."));
}

#[cfg(test)]
#[test]
fn native_chart_keeps_user_text_matching_disclosure_verbatim() {
    let label = "Values not shown. See editable chart.";
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"c","type":"chart","chart":{"type":"bar","title":label,"labels":[label],"values":[-2]}}]
    });
    let html = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None).unwrap().html;
    assert!(html.contains(&format!("<title>{label}</title>")));
    assert!(html.contains(&format!("<td>{label}</td><td>-2</td>")));
    assert!(html.contains(&format!("{label}: -2;")));
    assert!(html.contains("Full data follows in the table."));
}

#[cfg(test)]
#[test]
fn chart_table_avoids_document_ids_and_keeps_paragraph_layout() {
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[
            {"id":"__musebench_chart_data_0","type":"paragraph","runs":[{"text":"Keep aligned"}]},
            {"id":"c","type":"chart","chart":{"type":"bar","labels":["X"],"values":[1]}},
            {"id":"after","type":"paragraph","runs":[{"text":"After chart"}]}
        ]
    });
    let layouts = std::collections::BTreeMap::from([(
        "__musebench_chart_data_0".to_owned(), source::ParagraphLayout {
            alignment: Some(source::ParagraphAlignment::Center), ..Default::default()
        })]);
    let html = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, Some(&layouts)).unwrap().html;
    assert!(html.contains("<p style=\"text-align:center\">Keep aligned</p>"));
    let chart = html.find("<figure>").unwrap();
    let table = html.find("<td>X</td><td>1</td>").unwrap();
    let after = html.find("After chart").unwrap();
    assert!(chart < table && table < after);
}

#[cfg(test)]
#[test]
fn native_print_rejects_invalid_blocks_without_panicking() {
    for blocks in [serde_json::Value::Null, serde_json::json!({}), serde_json::json!("bad")] {
        let data = serde_json::json!({"page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false}, "blocks":blocks});
        assert!(render_for(&data, "Title", |_| Ok(None), Presentation::Native, None).is_err());
    }
}

#[cfg(test)]
#[test]
fn long_chart_label_is_split_into_scalar_safe_print_rows() {
    let label = format!("{}\n{}", "😀".repeat(240), "Wide界".repeat(100));
    let page = serde_json::json!({"width":500,"height":400,"marginTop":40,"marginBottom":40,
        "marginLeft":40,"marginRight":40,"header":"","footer":"","pageNumbers":false});
    let chart = serde_json::json!({"type":"bar","labels":[label],"values":[-12.5]});
    let mut remaining = 32_000;
    let rows = chart_table_rows(&chart, &page, &mut remaining).unwrap();
    let mut short = rows.len() - 1;
    assert!(chart_table_rows(&chart, &page, &mut short).is_err());
    assert!(rows.len() > 1);
    assert_eq!(rows.iter().map(|row| row[0].as_str().unwrap()).collect::<String>(), label);
    assert_eq!(rows[0][1], "-12.5");
    assert!(rows[1..].iter().all(|row| row[1] == ""));
    let data = serde_json::json!({"page":page,"blocks":[{"id":"chart","type":"chart","chart":chart}]});
    let output = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None).unwrap();
    assert!(output.html.contains("Labels abbreviated; full data follows in the table."));
    assert!(output.html.contains("-12.5"));
    for row in rows { assert!(output.html.contains(&format!("<td>{}</td>", escape(row[0].as_str().unwrap())))); }
}


#[cfg(test)]
#[test]
fn expanded_chart_tables_respect_row_limits_and_keep_all_data() {
    let labels: Vec<String> = (0..9).map(|i| format!("{i}{}", "x".repeat(949))).collect();
    let values: Vec<i32> = (0..9).collect();
    let data = serde_json::json!({
        "page": {"width":144,"height":400,"marginTop":40,"marginBottom":40,
            "marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
        "blocks": [{"id":"chart","type":"chart","chart":{"type":"bar","labels":labels,"values":values}}]
    });
    let expanded = with_chart_tables(&data).unwrap();
    let tables = &expanded["blocks"].as_array().unwrap()[2..];
    assert!(tables.len() > 1);
    assert!(tables.iter().all(|table| table["rows"].as_array().unwrap().len() <= 2000));
    blocks::pagination::paginate_for_print(&expanded, None).unwrap();
    let rows: Vec<_> = tables.iter().flat_map(|table| table["rows"].as_array().unwrap()).collect();
    let combined: String = rows.iter().map(|row| row[0].as_str().unwrap()).collect();
    assert_eq!(combined, labels.concat());
    let actual: Vec<_> = rows.iter().filter_map(|row| {
        let value = row[1].as_str().unwrap();
        (!value.is_empty()).then_some(value)
    }).collect();
    assert_eq!(actual, (0..9).map(|i| i.to_string()).collect::<Vec<_>>());
}

#[cfg(test)]
#[test]
fn run_colors_print_with_highlight_precedence() {
    let html = runs_with_limit(&serde_json::json!([{ "text":"<&", "color":"#123456", "highlight":"#FFFF00", "shading":"#ABCDEF", "bold":true }]), 1000).unwrap();
    assert!(html.contains("color:#123456;background-color:#FFFF00;"));
    assert!(html.contains("<strong>&lt;&amp;</strong>"));
    let html = runs_with_limit(&serde_json::json!([{ "text":"x", "shading":"#ABCDEF" }]), 1000).unwrap();
    assert!(html.contains("background-color:#ABCDEF;"));
}

#[cfg(test)]
#[test]
fn native_print_hides_repeated_running_text_and_page_counters() {
    let data = serde_json::json!({
        "page":{"width":500,"height":400,"marginTop":40,"marginBottom":40,
            "marginLeft":40,"marginRight":40,"header":"Header <&>","footer":"Footer & \"quote\"","pageNumbers":true},
        "blocks":[
            {"id":"one","type":"paragraph","runs":[{"text":format!("BodyOne {}", "alpha ".repeat(300))}]},
            {"id":"two","type":"paragraph","runs":[{"text":format!("BodyTwo {}", "beta ".repeat(300))}]}
        ]
    });
    let output = render_for(&data, "Title", |_| Ok(None), Presentation::Native, None).unwrap();
    assert!(output.pages > 1);
    assert_eq!(output.html.matches("<header>Header &lt;&amp;&gt;</header>").count(), 1);
    assert_eq!(output.html.matches("<header aria-hidden=\"true\">Header &lt;&amp;&gt;</header>").count(), output.pages - 1);
    assert_eq!(output.html.matches("<footer>Footer &amp; &quot;quote&quot;").count(), 1);
    assert_eq!(output.html.matches("<footer aria-hidden=\"true\">Footer &amp; &quot;quote&quot;").count(), output.pages - 1);
    assert_eq!(output.html.matches("<span style=\"float:right\" aria-hidden=\"true\">").count(), output.pages);
    assert_eq!(output.html.matches("BodyOne").count(), 1);
    assert_eq!(output.html.matches("BodyTwo").count(), 1);
    let compat = render(&data, "Title", |_| Ok(None)).unwrap();
    assert!(!compat.html.contains("aria-hidden=\"true\""));
    assert_eq!(compat.html.matches("<header>Header &lt;&amp;&gt;</header>").count(), compat.pages);
}


#[cfg(test)]
#[test]
fn native_chart_print_refuses_to_omit_data_when_expansion_exceeds_block_limit() {
    let mut blocks = Vec::new();
    for i in 0..4999 {
        blocks.push(serde_json::json!({"id":format!("p{i}"),"type":"paragraph","runs":[{"text":""}]}));
    }
    blocks.push(serde_json::json!({"id":"chart","type":"chart","chart":{
        "type":"bar","labels":["Full 😀 label"],"values":[7]
    }}));
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":blocks
    });
    assert!(blocks::validate(&data, &mut super::ValidationContext::default()).is_ok());
    let error = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None)
        .err().expect("full chart data cannot fit the block budget");
    assert_eq!(error.name, "WorkPrintLimit");
    assert!(error.message.contains("blocks"));
    assert!(render(&data, "Charts", |_| Ok(None)).is_ok());
}


#[cfg(test)]
#[test]
fn native_print_rejects_chart_data_that_exceeds_table_budget() {
    let data = serde_json::json!({
        "page":{"width":500,"height":400,"marginTop":40,"marginBottom":40,
            "marginLeft":40,"marginRight":40,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"chart","type":"chart","chart":{"type":"bar",
            "labels":vec!["\n".repeat(900); 40],"values":vec![1; 40]}}]
    });
    let error = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None).err().unwrap();
    assert_eq!(error.name, "WorkPrintLimit");
    assert!(error.message.contains("print table budget"));
    // The compatibility renderer does not promise an expanded data table.
    assert!(render(&data, "Charts", |_| Ok(None)).is_ok());
}


#[cfg(test)]
#[test]
fn native_chart_export_preserves_signed_values_across_multiple_charts() {
    let labels: Vec<String> = (0..24).map(|i| format!("Label {i} <界>")).collect();
    let values: Vec<i32> = (-12..12).collect();
    let data = serde_json::json!({"page":{"width":500,"height":400,"marginTop":40,"marginBottom":40,
        "marginLeft":40,"marginRight":40,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"bar","type":"chart","chart":{"type":"bar","labels":labels,"values":values}},
            {"id":"line","type":"chart","chart":{"type":"line","labels":["Down","Up"],"values":[-3,5]}}]});
    let out = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None).unwrap();
    assert!(out.pages > 1);
    for (label, value) in labels.iter().zip(values.iter()) {
        assert!(out.html.contains(&format!("<td>{}</td><td>{value}</td>", escape(label))));
    }
    assert!(out.html.contains("<td>Down</td><td>-3</td>"));
    assert!(out.html.contains("<td>Up</td><td>5</td>"));
}

#[cfg(test)]
#[test]
fn document_print_language_survives_validation_and_native_render() {
    let mut data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"p","type":"paragraph","runs":[{"text":"Bonjour"}]}]
    });
    assert!(render_for(&data, "Title", |_| Ok(None), Presentation::Native, None)
        .unwrap().html.contains(r#"<html lang="und">"#));
    data["page"]["language"] = "fr-CA".into();
    blocks::validate(&data, &mut super::ValidationContext::default()).unwrap();
    assert!(render_for(&data, "Title", |_| Ok(None), Presentation::Native, None)
        .unwrap().html.contains(r#"<html lang="fr-CA">"#));
    for bad in ["", r#"en-US" onclick="x"#, "en--US", "en-US-extra", "EN"] {
        data["page"]["language"] = bad.into();
        assert!(blocks::validate(&data, &mut super::ValidationContext::default()).is_err());
        assert!(render_for(&data, "Title", |_| Ok(None), Presentation::Native, None).is_err());
    }
}

#[cfg(test)]
#[test]
fn native_chart_tables_have_distinct_accessible_title_headings() {
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[
            {"id":"first","type":"chart","chart":{"type":"bar","title":"Revenue <2026>","labels":["North"],"values":[12]}},
            {"id":"second","type":"chart","chart":{"type":"line","title":"Costs 🧾","labels":["South"],"values":[-4]}}
        ]
    });
    let html = render_for(&data, "Charts", |_| Ok(None), Presentation::Native, None).unwrap().html;
    let first = html.find("<h3>Chart data: Revenue &lt;2026&gt;</h3>").unwrap();
    let north = html.find("<td>North</td><td>12</td>").unwrap();
    let second = html.find("<h3>Chart data: Costs 🧾</h3>").unwrap();
    let south = html.find("<td>South</td><td>-4</td>").unwrap();
    assert!(first < north && north < second && second < south);
    assert_eq!(html.matches("<th scope=\"col\">Category</th>").count(), 2);
    let compatibility = render_for(&data, "Charts", |_| Ok(None), Presentation::Compatibility, None).unwrap().html;
    assert!(!compatibility.contains("Chart data:"));
}
#[cfg(test)]
#[test]
fn native_chart_wide_labels_fit_slots_and_keep_full_table_text() {
    let labels: Vec<String> = (0..12).map(|i| format!("界界界界界界界界{i}")).collect();
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"chart","type":"chart","chart":{"type":"bar","labels":labels,"values":vec![-1000000000000i64;12]}}]
    });
    let output = render_for(&data, "Wide", |_| Ok(None), Presentation::Native, None).unwrap();
    assert!(output.html.contains("Labels abbreviated; full data follows in the table."));
    for label in &labels {
        assert!(output.html.contains(&format!("<td>{}</td>", escape(label))));
    }
    let (short, shortened) = native_axis_label("界界界界界界界界", 40.);
    assert!(shortened);
    assert_eq!(short, "界界…");
    assert!(short.chars().map(axis_glyph_width).sum::<f64>() <= 40.);
    assert_eq!(native_axis_label("Hi", 40.), ("Hi".into(), false));
}

#[cfg(test)]
#[test]
fn native_horizontal_chart_uses_validated_series_color_and_escaped_name() {
    let mut data = serde_json::json!({"type":"horizontalBar","values":[-4,8],
        "labels":["Loss","Gain"],"seriesName":"R&D <west>","color":"#21794A"});
    let svg = chart_for(&data, Presentation::Native, true).unwrap();
    assert_eq!(svg.matches("fill=\"#21794A\"").count(), 2);
    assert!(svg.contains("<title>R&amp;D &lt;west&gt;</title>"));
    data["color"] = "url(invalid)".into();
    let svg = chart_for(&data, Presentation::Native, true).unwrap();
    assert!(!svg.contains("url(invalid)"));
    assert_eq!(svg.matches("fill=\"#4676cf\"").count(), 2);
}

#[cfg(test)]
#[test]
fn native_horizontal_chart_abbreviates_only_wide_labels_and_keeps_full_data() {
    let wide = "界".repeat(30);
    let chart = serde_json::json!({"type":"horizontalBar","labels":["A",wide],"values":[-2,3]});
    let svg = chart_for(&chart, Presentation::Native, true).unwrap();
    assert!(svg.contains(">A</text>"));
    assert!(svg.contains("…</text>"));
    assert!(svg.contains(&format!("{wide}: 3;")));
    assert!(svg.contains("Labels abbreviated; full data follows in the table."));
    assert!(!svg.contains(r#"textLength="120""#));
    let compatibility = chart_for(&chart, Presentation::Compatibility, false).unwrap();
    assert!(compatibility.contains(r#"textLength="120""#));
}

#[cfg(test)]
#[test]
fn print_escape_checks_expansion_before_allocating() {
    assert_eq!(escape_bounded("&😀<", 13).unwrap(), "&amp;😀&lt;");
    assert!(escape_bounded("&😀<", 12).is_err());
    assert_eq!(escape_bounded("", 0).unwrap(), "");
}

#[cfg(test)]
#[test]
fn native_missing_image_without_alt_identifies_the_asset() {
    let data = serde_json::json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"image","type":"image","assetId":"asset-42","width":100,"height":100,"alt":""}]
    });
    let html = render_for(&data, "Images", |_| Ok(None), Presentation::Native, None).unwrap().html;
    assert!(html.contains("[Missing image: asset-42]"));
}

#[cfg(test)]
#[test]
fn word_chart_tables_include_every_series_and_reject_mismatched_data() {
    let mut data = serde_json::json!({"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,
        "marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
        "blocks":[{"id":"plot","type":"chart","chart":{"type":"bar","grouping":"stacked",
            "labels":["East","West"],"values":[2,3],"seriesName":"Sales",
            "additionalSeries":[{"seriesName":"Costs","values":[-9,4]}]}}]});
    let expanded = with_chart_tables(&data).unwrap();
    assert_eq!(expanded["blocks"][2]["rows"][0][1], "2");
    assert_eq!(expanded["blocks"][4]["rows"][0][1], "-9");
    assert!(expanded["blocks"][3]["runs"][0]["text"].as_str().unwrap().contains("Costs"));
    data["blocks"][0]["chart"]["additionalSeries"][0]["values"] = serde_json::json!([0]);
    assert!(with_chart_tables(&data).is_err());
}
