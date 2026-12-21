use super::*;

fn hex_color(css: &str) -> Option<&str> {
    css.strip_prefix('#').filter(|s| {
        matches!(s.len(), 3 | 4 | 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

// Work scene styles can use CSS names and numeric functions in addition to
// hex. Keep fractional alpha until the final DrawingML opacity conversion.
fn css_paint(css: &str) -> Option<(String, f64)> {
    if let Some(hex) = hex_color(css) {
        let hex = if hex.len() <= 4 {
            hex.chars().flat_map(|c| [c,c]).collect::<String>()
        } else { hex.to_owned() };
        let channel = if hex.len() == 8 { u8::from_str_radix(&hex[6..], 16).ok()? } else { 255 };
        return Some((hex[..6].into(), f64::from(channel) / 255.));
    }
    let mut opacity = 1.;
    let parsed = if let Some((function, args)) = css.split_once('(') {
        let function = function.to_ascii_lowercase();
        let name = match function.as_str() {
            "rgb" | "rgba" => "rgb",
            "hsl" | "hsla" => "hsl",
            _ => return None,
        };
        let args = args.strip_suffix(')')?;
        let components: Vec<_> = if args.contains(',') {
            args.split(',').map(str::trim).collect()
        } else { args.split_ascii_whitespace().collect() };
        let [a,b,c,..] = components.as_slice() else { return None; };
        if components.len() > 4 || components.len() == 4 && !args.contains(',') { return None; }
        let number = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
        for channel in [a,b,c] { number(channel.trim_end_matches('%'))?; }
        if name == "hsl" && (a.ends_with('%') || !b.ends_with('%') || !c.ends_with('%')) {
            return None;
        }
        if name == "rgb" && (a.ends_with('%') != b.ends_with('%') || a.ends_with('%') != c.ends_with('%')) {
            return None;
        }
        if let Some(alpha) = components.get(3) {
            opacity = match alpha.strip_suffix('%') {
                Some(p) => number(p)? / 100.,
                None => number(alpha)?,
            }.clamp(0., 1.);
        }
        format!("{name}({a},{b},{c})").parse::<svgtypes::Color>().ok()?
    } else {
        css.parse::<svgtypes::Color>().ok()?
    };
    Some((format!("{:02X}{:02X}{:02X}", parsed.red, parsed.green, parsed.blue), opacity))
}

pub(super) fn uses_default_color(node: &Value) -> bool {
    let fields: &[&str] = match node["type"].as_str() {
        Some("shape") => &["fill", "stroke"],
        Some("chart") => &["fill", "color"],
        Some("text" | "table") => &["color"],
        _ => &[],
    };
    fields.iter().any(|key| {
        node["style"][*key].as_str().is_some_and(|s| {
            !s.eq_ignore_ascii_case("transparent") && css_paint(s).is_none()
        })
    })
}

pub(super) fn paint(value: &Value, fallback: &str, alpha: i64) -> String {
    let css = value.as_str().unwrap_or("");
    if css.eq_ignore_ascii_case("transparent") {
        return "<a:noFill/>".into();
    }
    let (color, coverage) = css_paint(css).unwrap_or_else(|| (fallback.to_owned(), 1.));
    let alpha = round(alpha as f64 * coverage).clamp(0, 100_000);
    let effect = if alpha != 100000 {
        format!(r#"<a:alpha val="{alpha}"/>"#)
    } else {
        String::new()
    };
    format!(r#"<a:solidFill><a:srgbClr val="{color}">{effect}</a:srgbClr></a:solidFill>"#)
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_scene_paint_preserves_css_color_and_combined_opacity() {
    for (style, rgb, alpha) in [
        ("rgba(255, 0, 128, 0.5)", "FF0080", 25000),
        ("hsla(-120, 100%, 50%, 25%)", "0000FF", 12500),
        ("rgb(100% 0% 0%)", "FF0000", 50000),
        ("RoyalBlue", "4169E1", 50000),
        ("#aBc8", "aaBBcc", 26667),
    ] {
        let v = Value::String(style.to_owned());
        let fill = paint(&v, "111111", 50000);
        assert!(fill.contains(&format!("val=\"{rgb}\"")) && fill.contains(&format!("val=\"{alpha}\"")), "{style} produced {fill}");
        let node = serde_json::json!({"type":"chart","style":{"fill":v}});
        assert!(!uses_default_color(&node));
    }
    assert_eq!(paint(&Value::String("transparent".into()), "111111", 50000), "<a:noFill/>");
    for invalid in ["notacolor", "rgb(1,2)", "hsl(0,30,10)", "rgba(0,0,0,%)"] {
        assert!(css_paint(invalid).is_none(), "{invalid}");
    }
}

fn geometry(n: &Value, graphic: bool) -> String {
    // Work bounds are validated in points. Convert directly to EMUs at
    // every size, even when a shape is larger than the slide.
    let tag = if graphic { "p:xfrm" } else { "a:xfrm" };
    let mut attrs = String::new();
    let rotate = groups::angle(n);
    if !graphic && rotate != 0 {
        write!(attrs, r#" rot="{rotate}""#).unwrap();
    }
    if n["type"] == "image" {
        if n["image"]["flipX"] == true {
            attrs.push_str(r#" flipH="1""#);
        }
        if n["image"]["flipY"] == true {
            attrs.push_str(r#" flipV="1""#);
        }
    }
    let x = emu(&n["x"]);
    let mut y = emu(&n["y"]);
    let w = emu(&n["width"]).max(1);
    let mut h = emu(&n["height"]).max(1);
    if n["type"] == "shape" && n["shape"] == "line" && n["curve"].is_null() {
        // DrawingML draws corner to corner. Work rotates a horizontal rule
        // around its center, with height reserved for the stroke.
        y += (h + 1) / 2;
        h = 0;
    }
    format!(r#"<{tag}{attrs}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></{tag}>"#)
}
fn paragraphs(
    text: &str,
    style: &Value,
    size: f64,
    alpha: i64,
    header: bool,
) -> Result<String, &'static str> {
    numbered_paragraphs(text, style, size, alpha, header, &Value::Null)
}

fn numbered_paragraphs(
    text: &str,
    style: &Value,
    size: f64,
    alpha: i64,
    header: bool,
    numbering: &Value,
) -> Result<String, &'static str> {
    let font = font(&style["fontFamily"])?;
    let pt = round(
        style["fontSize"]
            .as_f64()
            .filter(|s| *s != 0.)
            .unwrap_or(size)
            * 100.,
    );
    let bold = header
        || style["fontWeight"] == "bold"
        || style["fontWeight"].as_f64().unwrap_or(400.) >= 600.;
    let italic = style["fontStyle"] == "italic";
    let weight = if bold { r#" b="1""# } else { "" };
    let slant = if italic { r#" i="1""# } else { "" };
    let align = match style["textAlign"].as_str() {
        Some("right") => r#" algn="r""#,
        Some("center") => r#" algn="ctr""#,
        Some("justify") => r#" algn="just""#,
        None if header => r#" algn="ctr""#,
        _ => r#" algn="l""#,
    };
    let fill = paint(&style["color"], "172033", alpha);
    let mut out = String::new();
    for paragraph in musebench_core::work::scene::list_lines(text, numbering) {
        let line = paragraph.text;
        let level = paragraph.level;
        let margin = level * 457_200;
        let scheme = match paragraph.format {
            "decimal" => Some("arabicPeriod"),
            "decimalParen" => Some("arabicParenR"),
            "decimalBoth" => Some("arabicParenBoth"),
            kind @ ("alphaLcPeriod" | "alphaUcPeriod" | "romanLcPeriod" | "romanUcPeriod") => Some(kind),
            _ => None,
        };
        let bullet = if let Some(scheme) = scheme {
            let start = paragraph.number;
            let initial = if paragraph.restart { format!(r#" startAt="{start}""#) } else { String::new() };
            format!(r#"<a:buAutoNum type="{scheme}"{initial}/>"#)
        } else { "<a:buNone/>".to_owned() };
        if out.len() > 8 * 1024 * 1024 {
            return Err("PowerPoint text exceeds the editable XML size limit");
        }
        write!(out,r#"<a:p><a:pPr{align} lvl="{level}" indent="0" marL="{margin}">{bullet}</a:pPr><a:r><a:rPr lang="en-US" sz="{pt}"{weight}{slant} dirty="0">{fill}<a:latin typeface="{font}" pitchFamily="34" charset="0"/><a:ea typeface="{font}" pitchFamily="34" charset="-122"/><a:cs typeface="{font}" pitchFamily="34" charset="-120"/></a:rPr><a:t xml:space="preserve">{}</a:t></a:r><a:endParaRPr lang="en-US" sz="{pt}" dirty="0"/></a:p>"#,xml(line)?.replace('\r', "&#13;")).unwrap();
    }
    Ok(out)
}
// Preserve original styling only when the base style still matches and the
// text can be mapped back to the original runs.
fn retained_runs(node: &Value) -> Result<Option<String>, &'static str> {
    let rich = &node["richText"];
    // Group metadata must never be interpreted as a standalone text node.
    if rich.get("source").is_some() || rich.get("parts").is_some() { return Ok(None); }
    let Some(runs) = rich["runs"].as_array().filter(|r| !r.is_empty() && r.len() <= 256) else {
        return Ok(None);
    };
    let Some(text) = node["text"].as_str() else { return Ok(None) };
    if text.contains(['\n', '\r', '\t'])
        || rich["baseStyle"] != node["style"]
        || rich["baseOpacity"].as_f64() != node["opacity"].as_f64()
        || node["style"].get("numbering").is_some()
    { return Ok(None); }
    let mut joined = String::new();
    for run in runs {
        if !run["style"].is_object() { return Ok(None); }
        let Some(part) = run["text"].as_str() else { return Ok(None) };
        if part.contains(['\n', '\r', '\t']) || joined.len().saturating_add(part.len()) > 400_000 {
            return Ok(None);
        }
        joined.push_str(part);
    }
    // Derive UTF-8 boundaries from Unicode scalar values. Preserve the original
    // runs on either side of the changed span.
    let mut pieces: Vec<(&str, &Value)> = Vec::new();
    if joined != text {
        if text.len() > 400_000 { return Ok(None); }
        let prefix: usize = joined.chars().zip(text.chars())
            .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        let suffix: usize = joined[prefix..].chars().rev().zip(text[prefix..].chars().rev())
            .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        if prefix == 0 && suffix == 0 { return Ok(None); }
        let end = joined.len() - suffix;
        let replacement = &text[prefix..text.len() - suffix];
        let mut offset = 0;
        let mut target = None;
        for (index, run) in runs.iter().enumerate() {
            let part = run["text"].as_str().unwrap_or("");
            let next = offset + part.len();
            if prefix >= offset && end <= next && (prefix < end || (prefix > offset && prefix < next)) {
                target = Some(index);
                break;
            }
            offset = next;
        }
      // A lone coincidental character cannot reliably identify styles across
      // multiple replaced runs. Fall back to the node style in that case.
      if target.is_none() && joined[..prefix].chars().count() + joined[end..].chars().count() < 2 {
          return Ok(None);
      }
        offset = 0;
        let mut inserted = false;
        for (index, run) in runs.iter().enumerate() {
            let part = run["text"].as_str().unwrap_or("");
            let next = offset + part.len();
            if let Some(changed) = target {
                // Keep a single edited run intact, including its unchanged edges.
                let value = if changed == index {
                    &text[offset..text.len() - (joined.len() - next)]
                } else { part };
                pieces.push((value, &run["style"]));
                inserted = true;
                offset = next;
                continue;
            }
            if offset < prefix {
                pieces.push((&part[..prefix.min(next) - offset], &run["style"]));
            }
            if !inserted && next >= prefix {
                // A replacement across styles uses the node's base style.
                pieces.push((replacement, &node["style"]));
                inserted = true;
            }
            if next > end {
                pieces.push((&part[end.saturating_sub(offset)..], &run["style"]));
            }
            offset = next;
        }
        if !inserted { pieces.push((replacement, &node["style"])); }
    } else {
        for run in runs {
            pieces.push((run["text"].as_str().unwrap_or(""), &run["style"]));
        }
    }
    let base = numbered_paragraphs(text, &node["style"], 32., 100_000, false, &Value::Null)?;
    let (prefix, rest) = base.split_once("<a:r>").ok_or("Invalid PowerPoint text")?;
    let (_, suffix) = rest.split_once("</a:r>").ok_or("Invalid PowerPoint text")?;
    let mut output = prefix.to_owned();
    for (part, style) in pieces {
        if part.is_empty() { continue; }
        let xml = numbered_paragraphs(part, style, 32., 100_000, false, &Value::Null)?;
        let (_, rest) = xml.split_once("<a:r>").ok_or("Invalid PowerPoint text")?;
        let (body, _) = rest.split_once("</a:r>").ok_or("Invalid PowerPoint text")?;
        if output.len().saturating_add(body.len()) > 8 * 1024 * 1024 {
            return Err("PowerPoint text exceeds the editable XML size limit");
        }
        write!(output, "<a:r>{body}</a:r>").unwrap();
    }
    output.push_str(suffix);
    Ok(Some(output))
}

fn graphic(id: usize, name: &str, geom: &str, uri: &str, content: &str) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{name}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{geom}<a:graphic><a:graphicData uri="{DRAW}/{uri}">{content}</a:graphicData></a:graphic></p:graphicFrame>"#
    )
}
// Distribute integer remainders without accumulating a rounding error across
// the entire grid. Each row and column needs at least one EMU.
fn grid_size(extent: i64, count: usize, index: usize) -> i64 {
    let n = count as i64;
    (extent / n + if (index as i64) < extent % n { 1 } else { 0 }).max(1)
}
pub(super) fn render(
    n: &Value,
    id: usize,
    index: usize,
    relation: Option<&str>,
    meta: Option<&Value>,
    grid: Option<&musebench_core::work::slide_layout::TableGrid>,
) -> Result<String, &'static str> {
    let kind = string(&n["type"]);
    let s = &n["style"];
    let alpha = opacity(n);
    let geom = geometry(n, matches!(kind, "table" | "chart"));
    match kind {
        "text" | "shape" => {
            let text = kind == "text";
            let name = if text { "Text" } else { "Shape" };
            let textbox = if text { r#" txBox="1""# } else { "" };
            let shape = if text {
                "rect"
            } else {
                match n["shape"].as_str() {
                    Some("line") => "line",
                    Some("ellipse" | "roundRect" | "diamond" | "hexagon" | "octagon") => n["shape"].as_str().unwrap_or("rect"),
                    _ => "rect",
                }
            };
            let (paint, textbody) = if text {
                let runs = match retained_runs(n)? {
                    Some(runs) => runs,
                    None => numbered_paragraphs(n["text"].as_str().unwrap_or(""), s, 32., alpha, false, &s["numbering"])?,
                };
                (
                    "<a:noFill/><a:ln><a:noFill/></a:ln>".into(),
                    format!(
                        r#"<p:txBody><a:bodyPr wrap="square" vertOverflow="clip" horzOverflow="clip" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="t"><a:noAutofit/></a:bodyPr><a:lstStyle/>{runs}</p:txBody>"#
                    ),
                )
            } else {
                let line = shape == "line";
                let fill = if line { "<a:noFill/>".into() } else { paint(&s["fill"], "7554E8", alpha) };
                let stroke = if s["stroke"].is_string() {
                    paint(&s["stroke"], "7554E8", alpha)
                } else if line {
                    paint(&s["fill"], "7554E8", alpha)
                } else {
                    "<a:noFill/>".into()
                };
                let default_width = if line { 2. } else { 1. };
                let width = round(s["strokeWidth"].as_f64()
                    .filter(|w| *w > 0.).unwrap_or(default_width) * 12700.);
                let dash = match s["strokeDash"].as_str() {
                    Some(d @ ("dash" | "dot" | "dashDot")) => d,
                    _ => "solid",
                };
                (
                    format!(r#"{fill}<a:ln w="{width}">{stroke}<a:prstDash val="{dash}"/></a:ln>"#),
                    String::new(),
                )
            };
            let outline = if !n["curve"].is_null() {
                let pts = musebench_core::work::scene::curves::points(&n["curve"]).ok_or("Invalid curve")?;
                let pt = |(x,y): (f64,f64)| format!(r#"<a:pt x="{}" y="{}"/>"#, round(x*100000.), round(y*100000.));
                let mut path = format!(r#"<a:moveTo>{}</a:moveTo>"#, pt(pts[0]));
                for p in pts[1..].chunks_exact(3) {
                    write!(path, "<a:cubicBezTo>{}{}{}</a:cubicBezTo>", pt(p[0]),pt(p[1]),pt(p[2])).unwrap();
                }
                format!(r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="l" t="t" r="r" b="b"/><a:pathLst><a:path w="100000" h="100000" fill="none">{path}</a:path></a:pathLst></a:custGeom>"#)
            } else {
                format!(r#"<a:prstGeom prst="{shape}"><a:avLst/></a:prstGeom>"#)
            };
            Ok(format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name} {index}"/><p:cNvSpPr{textbox}/><p:nvPr/></p:nvSpPr><p:spPr>{geom}{outline}{paint}</p:spPr>{textbody}</p:sp>"#
            ))
        }
        "image" => {
            let rel = relation.ok_or("Missing PowerPoint image relationship")?;
            picture::render(n, meta, id, index, rel, &geom, alpha)
        }
        "chart" => {
            let rel = relation.ok_or("Missing PowerPoint chart relationship")?;
            Ok(graphic(
                id,
                &format!("Chart {index}"),
                &geom,
                "chart",
                &format!(r#"<c:chart xmlns:c="{DRAW}/chart" r:id="{rel}"/>"#),
            ))
        }
        "table" => {
            let cols = arr(&n["table"]["columns"]);
            let rows = arr(&n["table"]["rows"]);
            if cols.is_empty() {
                return Err("PowerPoint table has no columns");
            }
            let border = paint(&Value::Null, "AAAAAA", alpha);
            let props = template(
                include_str!("work_pptx_parts/table-cell-properties.xml"),
                &[("BORDER", &border)],
            );
            let widths = grid.and_then(|g| g.column_sizes(emu(&n["width"]), cols.len()));
            let heights = grid.and_then(|g| g.row_sizes(emu(&n["height"]), rows.len() + 1));
            // An edited follower must remain visible. Restore each retained merge
            // only while every covered non-anchor cell still exists and is empty.
            let all_rows: Vec<&[Value]> = std::iter::once(cols).chain(rows.iter().map(arr)).collect();
            let mut merge_cells = vec![None; all_rows.len() * cols.len()];
            if let Some(grid) = grid {
                for merge in &grid.merges {
                    let Some(end_row) = merge.row.checked_add(merge.height) else { continue };
                    let Some(end_col) = merge.col.checked_add(merge.width) else { continue };
                    if merge.width == 0 || merge.height == 0 || end_row > all_rows.len() || end_col > cols.len() { continue; }
                    let safe = (merge.row..end_row).all(|r| (merge.col..end_col).all(|c| {
                        all_rows[r].get(c).is_some_and(|value| {
                            (r == merge.row && c == merge.col) || value.is_null() || value.as_str() == Some("")
                        })
                    }));
                    if safe {
                        for r in merge.row..end_row {
                            for c in merge.col..end_col {
                                merge_cells[r * cols.len() + c] = Some(merge);
                            }
                        }
                    }
                }
            }
            let mut tb = String::from(r#"<a:tbl><a:tblPr firstRow="1"/><a:tblGrid>"#);
            for i in 0..cols.len() {
                let width = widths.as_ref().map_or_else(|| grid_size(emu(&n["width"]), cols.len(), i), |sizes| sizes[i]);
                write!(tb, r#"<a:gridCol w="{width}"/>"#).unwrap();
            }
            tb.push_str("</a:tblGrid>");
            for (i, row) in std::iter::once(cols).chain(rows.iter().map(arr)).enumerate() {
                let height = heights.as_ref().map_or_else(|| grid_size(emu(&n["height"]), rows.len() + 1, i), |sizes| sizes[i]);
                write!(tb, r#"<a:tr h="{height}">"#).unwrap();
                for (column, value) in row.iter().enumerate() {
                    let mut merge_attrs = String::new();
                    if let Some(merge) = merge_cells.get(i * cols.len() + column).and_then(|m| *m) {
                        if i == merge.row && column == merge.col {
                            if merge.width > 1 { write!(merge_attrs, r#" gridSpan="{}""#, merge.width).unwrap(); }
                            if merge.height > 1 { write!(merge_attrs, r#" rowSpan="{}""#, merge.height).unwrap(); }
                        } else {
                            if column > merge.col { merge_attrs.push_str(r#" hMerge="1""#); }
                            if i > merge.row { merge_attrs.push_str(r#" vMerge="1""#); }
                            // Vertical followers in the first column reserve the
                            // horizontal span in their own row.
                            if i == merge.row && merge.height > 1 {
                                write!(merge_attrs, r#" rowSpan="{}""#, merge.height).unwrap();
                            }
                            if column == merge.col && merge.width > 1 {
                                write!(merge_attrs, r#" gridSpan="{}""#, merge.width).unwrap();
                            }
                        }
                    }
                    let text = if let Some(s) = value.as_str() {
                        s.to_owned()
                    } else if value.is_null() {
                        String::new()
                    } else {
                        numeric(value)?
                    };
                    let t = paragraphs(&text, s, 16., alpha, i == 0)?;
                    write!(
                        tb,
                        "<a:tc{merge_attrs}><a:txBody><a:bodyPr/><a:lstStyle/>{t}</a:txBody>{props}</a:tc>"
                    )
                    .unwrap();
                    if tb.len() > 8 * 1024 * 1024 {
                        return Err("PowerPoint table exceeds the editable XML size limit");
                    }
                }
                tb.push_str("</a:tr>");
            }
            tb.push_str("</a:tbl>");
            Ok(graphic(id, &format!("Table {index}"), &geom, "table", &tb))
        }
        _ => Err("Unsupported PowerPoint object"),
    }
}

#[cfg(test)]
mod text_export_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn paragraphs_preserve_crlf_lone_cr_and_empty_lines() {
        let source = "leading\r\n\n lone\rreturn & ";
        let fragment = paragraphs(source, &serde_json::json!({}), 32., 100000, false).unwrap();
        let xml = format!(r#"<root xmlns:a="{DRAW}/main">{fragment}</root>"#);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let actual = parsed.root_element().children().filter(|n| n.is_element())
            .map(|p| p.descendants().find(|n| n.is_element() && n.tag_name().name() == "t")
                .and_then(|n| n.text()).unwrap_or("").to_owned())
            .collect::<Vec<_>>().join("\n");
        assert_eq!(actual, source);
    }

    #[::core::prelude::v1::test]
    fn preserves_paragraph_breaks_and_significant_spaces() {
        let xml = paragraphs(" leading \n\ntrailing ", &serde_json::json!({}), 32., 100000, false).unwrap();
        assert_eq!(xml.matches("<a:p>").count(), 3);
        assert!(xml.contains("<a:t xml:space=\"preserve\"> leading </a:t>"));
        assert!(xml.contains("<a:t xml:space=\"preserve\"></a:t>"));
        assert!(xml.contains("<a:t xml:space=\"preserve\">trailing </a:t>"));
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use musebench_core::work::slide_layout::TableGrid;

    #[test]
    fn pptx_table_uses_saved_grid_and_equal_fallback() {
        let node = serde_json::json!({
            "type":"table", "x":0, "y":0, "width":100, "height":90,
            "table":{"columns":["A","B"],"rows":[["1","2"]]}, "style":{}
        });
        let grid = TableGrid { ordinal: 1, columns: vec![1, 3], rows: vec![1, 2], merges: vec![] };
        let xml = render(&node, 2, 0, None, None, Some(&grid)).unwrap();
        assert!(xml.contains(r#"<a:gridCol w="317500"/><a:gridCol w="952500"/>"#));
        assert!(xml.contains(r#"<a:tr h="381000">"#));
        assert!(xml.contains(r#"<a:tr h="762000">"#));
        let fallback = render(&node, 2, 0, None, None, None).unwrap();
        assert!(fallback.contains(r#"<a:gridCol w="635000"/><a:gridCol w="635000"/>"#));
        assert_eq!(fallback.matches(r#"<a:tr h="571500">"#).count(), 2);
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_table_merges_preserve_rectangles_and_show_edited_followers() {
    use musebench_core::work::slide_layout::{TableGrid, TableMerge};
    let mut node = serde_json::json!({
        "type":"table", "x":0, "y":0, "width":120, "height":90,
        "table":{"columns":["Anchor", "", "Vertical"], "rows":[["", "", ""], ["Horizontal", "", "Tail"]]}, "style":{}
    });
    let grid = TableGrid {
        ordinal: 1, columns: vec![1, 1, 1], rows: vec![1, 1, 1],
        merges: vec![
            TableMerge { row: 0, col: 0, width: 2, height: 2 },
            TableMerge { row: 0, col: 2, width: 1, height: 2 },
            TableMerge { row: 2, col: 0, width: 2, height: 1 },
        ],
    };
    let xml = render(&node, 2, 0, None, None, Some(&grid)).unwrap();
    let wrapped = format!(r#"<root xmlns:a="{DRAW}/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">{xml}</root>"#);
    let parsed = roxmltree::Document::parse(&wrapped).unwrap();
    let cells: Vec<_> = parsed.descendants().filter(|n| n.tag_name().name() == "tc").collect();
    assert_eq!(cells.len(), 9);
    assert_eq!(cells[0].attribute("gridSpan"), Some("2"));
    assert_eq!(cells[0].attribute("rowSpan"), Some("2"));
    assert_eq!(cells[1].attribute("hMerge"), Some("1"));
    assert_eq!(cells[2].attribute("rowSpan"), Some("2"));
    assert_eq!(cells[3].attribute("vMerge"), Some("1"));
    assert_eq!(cells[3].attribute("gridSpan"), Some("2"));
    assert_eq!(cells[4].attribute("hMerge"), Some("1"));
    assert_eq!(cells[4].attribute("vMerge"), Some("1"));
    assert_eq!(cells[5].attribute("vMerge"), Some("1"));
    assert_eq!(cells[6].attribute("gridSpan"), Some("2"));
    assert_eq!(cells[7].attribute("hMerge"), Some("1"));

    node["table"]["rows"][0][1] = "Edited & visible".into();
    let edited = render(&node, 2, 0, None, None, Some(&grid)).unwrap();
    assert!(edited.contains("Edited &amp; visible"));
    let wrapped = format!(r#"<root xmlns:a="{DRAW}/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">{edited}</root>"#);
    let parsed = roxmltree::Document::parse(&wrapped).unwrap();
    let cells: Vec<_> = parsed.descendants().filter(|n| n.tag_name().name() == "tc").collect();
    for index in [0, 1, 3, 4] {
        for name in ["gridSpan", "rowSpan", "hMerge", "vMerge"] {
            assert_eq!(cells[index].attribute(name), None);
        }
    }
    // Independent merges remain intact when another merge is invalidated.
    assert_eq!(cells[2].attribute("rowSpan"), Some("2"));
    assert_eq!(cells[5].attribute("vMerge"), Some("1"));
    assert_eq!(cells[6].attribute("gridSpan"), Some("2"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_line_dash_presets_are_written_as_editable_strokes() {
    for dash in ["solid", "dash", "dot", "dashDot"] {
        let node = serde_json::json!({
            "type":"shape", "shape":"line", "x":0, "y":0, "width":100, "height":8,
            "style":{"stroke":"#123456", "strokeWidth":2, "strokeDash":dash}
        });
        let xml = render(&node, 2, 0, None, None, None).unwrap();
        assert!(xml.contains(&format!(r#"<a:prstDash val="{dash}"/>"#)));
        assert!(xml.contains(r#"<a:prstGeom prst="line">"#));
    }
}

#[cfg(test)]
mod retained_run_tests {
    use super::*;
    use serde_json::json;
    #[::core::prelude::v1::test]
    fn pptx_retained_runs_preserve_unicode_around_cross_run_edit() {
        let base = json!({"fontSize":24});
        let mut node = json!({"text":"é🌊 NEW 終", "style":base, "opacity":1,
            "richText":{"baseStyle":base,"baseOpacity":1,"runs":[
                {"text":"é🌊 old", "style":{"fontWeight":700}},
                {"text":" words 終", "style":{"fontStyle":"italic"}}]}});
        let xml = retained_runs(&node).unwrap().unwrap();
        assert!(xml.contains("é🌊 ") && xml.contains("NEW") && xml.contains(" 終"));
        assert!(xml.contains(" b=\"1\"") && xml.contains(" i=\"1\""));
        assert!(!xml.contains("old") && !xml.contains("words"));
        let new_run = xml.split("<a:r>").find(|r| r.contains(">NEW<")).unwrap();
        assert!(!new_run.contains(" b=\"1\"") && !new_run.contains(" i=\"1\""));
        node["richText"]["runs"][1]["text"] = json!(42);
        assert!(retained_runs(&node).unwrap().is_none());
    }
    #[::core::prelude::v1::test]
    fn pptx_retained_runs_preserve_styles_for_single_unicode_edit() {
        let base = json!({"fontSize":24});
        let mut node = json!({"type":"text","text":"Café 🌊 blue","style":base,"opacity":1,
            "richText":{"baseStyle":base,"baseOpacity":1,"runs":[
                {"text":"Café ","style":{"fontWeight":700}},
                {"text":"🌊 blue","style":{"fontStyle":"italic"}}]}});
        node["text"] = json!("Café 🌊 green");
        let xml = retained_runs(&node).unwrap().unwrap();
        assert!(xml.contains("Café ") && xml.contains("🌊 green"));
        assert!(xml.contains(" b=\"1\"") && xml.contains(" i=\"1\""));
        node["text"] = json!("Changed");
        assert!(retained_runs(&node).unwrap().is_none());
        node["text"] = json!("Café 🌊 green");
        node["richText"]["runs"][1]["style"] = json!(null);
        assert!(retained_runs(&node).unwrap().is_none());
    }

    #[::core::prelude::v1::test]
    fn pptx_retained_runs_export_only_unchanged_text_and_style() {
        let base = json!({"fontFamily":"Arial","fontSize":24,"color":"#112233"});
        let mut node = json!({"type":"text","text":"Bold italic","style":base,"opacity":0.5,
            "richText":{"baseStyle":base,"baseOpacity":0.5,"runs":[
                {"text":"Bold","style":{"fontFamily":"Arial","fontSize":24,"fontWeight":700,"color":"#11223380"}},
                {"text":" italic","style":{"fontFamily":"Arial","fontSize":24,"fontStyle":"italic","color":"#445566"}}
            ]}});
        let xml = retained_runs(&node).unwrap().unwrap();
        assert!(xml.contains(" b=\"1\"") && xml.contains(" i=\"1\""));
        assert!(xml.contains("val=\"112233\"") && xml.contains("val=\"445566\""));
        node["text"] = json!("Changed");
        assert!(retained_runs(&node).unwrap().is_none());
        node["text"] = json!("Bold italic");
        node["style"]["fontSize"] = json!(30);
        assert!(retained_runs(&node).unwrap().is_none());
        node["style"] = base;
        node["opacity"] = json!(0.8);
        assert!(retained_runs(&node).unwrap().is_none());
    }
}
