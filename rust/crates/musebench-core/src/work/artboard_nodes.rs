use super::*;
use std::collections::BTreeMap;

pub(super) fn style(node: &Value) -> Result<String> {
    let s = &node["style"];
    let mut output = format!(
        "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;transform:rotate({}deg);transform-origin:center;opacity:{};display:{};box-sizing:border-box;overflow:hidden;color:{};font-family:{};font-size:{}px;font-weight:{};font-style:{};text-align:{};white-space:pre-wrap;line-height:1.2",
        n(number(&node["x"])?),
        n(number(&node["y"])?),
        n(number(&node["width"])?),
        n(number(&node["height"])?),
        n(optional(&node["rotation"], 0.)),
        n(optional(&node["opacity"], 1.)),
        if node["hidden"] == true {
            "none"
        } else {
            "block"
        },
        first(&s["color"], "#172033"),
        first(&s["fontFamily"], "Arial, sans-serif"),
        n(default_num(&s["fontSize"], 32.)),
        if super::super::scene::truthy(&s["fontWeight"]) {
            text(&s["fontWeight"])?
        } else {
            "400".into()
        },
        first(&s["fontStyle"], "normal"),
        first(&s["textAlign"], "left")
    );
    if node["type"] == "shape" {
        if node["shape"] == "line" && matches!(s["strokeDash"].as_str(), Some("dash" | "dot" | "dashDot")) {
            output.push_str(";overflow:visible");
            return Ok(output);
        }
        if !node["curve"].is_null() || super::super::scene::presets::is_preset(node["shape"].as_str().unwrap_or("")) {
            output.push_str(";overflow:visible");
            return Ok(output);
        }
        if let Some(stroke) = s["stroke"].as_str().filter(|v| !v.is_empty()) {
            write!(
                output,
                ";border:{}px solid {stroke}",
                n(default_num(&s["strokeWidth"], 1.))
            )
            .unwrap();
        }
        write!(output, ";background:{}", first(&s["fill"], "#7554e8")).unwrap();
        if node["shape"] == "ellipse" {
            output.push_str(";border-radius:50%");
        }
    }
    Ok(output)
}
pub(super) fn content(node: &Value, assets: &BTreeMap<&str, (String, &Value)>,
    grid: Option<&super::super::slide_layout::TableGrid>) -> Result<String> {
    match as_text(&node["type"])? {
        "text" => Ok(escape(&super::super::scene::numbered_text(node))),
        "image" => {
            let id = as_text(&node["assetId"])?;
            let (url, m) = assets.get(id).ok_or("Managed artboard image unavailable")?;
            let a = &node["image"];
            let crop = &a["crop"];
            let (dw, dh) = if m["width"].as_f64().is_some_and(|v| v != 0.)
                && m["height"].as_f64().is_some_and(|v| v != 0.)
            {
                (number(&m["width"])?, number(&m["height"])?)
            } else {
                (number(&node["width"])?, number(&node["height"])?)
            };
            let (x, y, w, h) = (
                n(optional(&crop["x"], 0.) * dw),
                n(optional(&crop["y"], 0.) * dh),
                n(optional(&crop["width"], 1.) * dw),
                n(optional(&crop["height"], 1.) * dh),
            );
            let clip = format!(
                "musecrop-{}",
                as_text(&node["id"])?
                    .chars()
                    .map(|c| format!("{:x}", u32::from(c)))
                    .collect::<Vec<_>>()
                    .join("-")
            );
            Ok(format!(
                r##"<div style="position:relative;width:100%;height:100%;overflow:hidden;transform:scale({},{});border-radius:{}"><svg width="100%" height="100%" viewBox="{x} {y} {w} {h}" preserveAspectRatio="xMidYMid {}" style="overflow:hidden;filter:brightness({}) contrast({}) saturate({})"><defs><clipPath id="{clip}" clipPathUnits="userSpaceOnUse"><rect x="{x}" y="{y}" width="{w}" height="{h}"/></clipPath></defs><image href="{url}" x="0" y="0" width="{}" height="{}" preserveAspectRatio="none" clip-path="url(#{clip})"/></svg></div>"##,
                if a["flipX"] == true { -1 } else { 1 },
                if a["flipY"] == true { -1 } else { 1 },
                match a["mask"].as_str() {
                    Some("ellipse") => "50%",
                    Some("rounded") => "12%",
                    _ => "0",
                },
                if a["fit"] == "cover" { "slice" } else { "meet" },
                n(1. + optional(&a["brightness"], 0.)),
                n(optional(&a["contrast"], 1.)),
                n(optional(&a["saturation"], 1.)),
                n(dw),
                n(dh)
            ))
        }
        "table" => {
            let tbl = &node["table"];
            let columns=tbl["columns"].as_array().ok_or("Invalid table")?;
            let rows=tbl["rows"].as_array().ok_or("Invalid table")?;
            // A row insertion must not reset valid column proportions.
            let grid = grid.filter(|_| rows.iter().all(|row|
                row.as_array().is_some_and(|cells| cells.len() == columns.len())));
            let widths = grid.and_then(|g| g.column_sizes(1_000_000, columns.len()));
            let heights = grid.and_then(|g| g.row_sizes(1_000_000, rows.len() + 1));
            let mut s = String::from(r#"<table style="width:100%;"#);
            if heights.is_some() { s.push_str("height:100%;"); }
            if widths.is_some() { s.push_str("table-layout:fixed;"); }
            s.push_str(r#"border-collapse:collapse;font-size:16px">"#);
            if let Some(widths) = widths {
                s.push_str("<colgroup>");
                for width in widths {
                    write!(s, r#"<col style="width:{}%">"#, n(width as f64 / 10000.)).unwrap();
                }
                s.push_str("</colgroup>");
            }
            // Only apply merges when the entire saved geometry still matches and
            // every covered cell is empty. Otherwise retain all editable text.
            let merge_grid = grid.filter(|g| {
                if g.column_sizes(1_000_000, columns.len()).is_none() || g.row_sizes(1_000_000, rows.len() + 1).is_none() { return false; }
                for m in &g.merges {
                    let Some(end_row) = m.row.checked_add(m.height) else { return false; };
                    let Some(end_col) = m.col.checked_add(m.width) else { return false; };
                    if m.width == 0 || m.height == 0 || end_row > rows.len() + 1 || end_col > columns.len() { return false; }
                    for r in m.row..end_row {
                        for c in m.col..end_col {
                            if !g.merge_at(r,c).is_some_and(|found| std::ptr::eq(found, m)) { return false; }
                            if r != m.row || c != m.col {
                                let value = if r == 0 { &columns[c] } else { &rows[r-1][c] };
                                if !value.as_str().is_some_and(str::is_empty) { return false; }
                            }
                        }
                    }
                }
                true
            });
            // A single row group allows merged cells to cross the header boundary.
            s.push_str("<tbody>");
            for r in 0..=rows.len() {
                if let Some(heights) = &heights { write!(s,r#"<tr style="height:{}%">"#,n(heights[r] as f64 / 10000.)).unwrap(); }
                else { s.push_str("<tr>"); }
                let cell_count = if r == 0 { columns.len() } else { rows[r-1].as_array().ok_or("Invalid table row")?.len() };
                for c in 0..cell_count {
                    let merge = merge_grid.and_then(|g| g.merge_at(r,c));
                    if merge.is_some_and(|m| m.row != r || m.col != c) { continue; }
                    let tag = if r == 0 { "th" } else { "td" };
                    let value = if r == 0 { as_text(&columns[c])?.to_owned() } else { text(&rows[r-1][c])? };
                    write!(s,"<{tag}").unwrap();
                    if let Some(m) = merge {
                        if m.width > 1 { write!(s, r#" colspan="{}""#, m.width).unwrap(); }
                        if m.height > 1 { write!(s, r#" rowspan="{}""#, m.height).unwrap(); }
                    }
                    write!(s,r#" style="border:1px solid #aaa;padding:5px">{}</{tag}>"#,escape(&value)).unwrap();
                }
                s.push_str("</tr>");
                if s.len() > HTML_LIMIT {return Err("Artboard table exceeds input limit");}
            }
            s.push_str("</tbody></table>");
            Ok(s)
        }
        "chart" => chart(node),
        "shape" if node["shape"] == "line" && !node["curve"].is_null() => curve_svg(node),
        "shape" if node["shape"] == "line" && matches!(node["style"]["strokeDash"].as_str(), Some("dash" | "dot" | "dashDot")) => {
            let style = &node["style"];
            let width = number(&node["width"])?;
            let y = number(&node["height"])? / 2.;
            let sw = default_num(&style["strokeWidth"], 2.);
            let pattern = match style["strokeDash"].as_str() {
                Some("dash") => vec![4., 3.],
                Some("dot") => vec![1., 3.],
                _ => vec![4., 3., 1., 3.],
            };
            let dash = pattern.iter().map(|v| n(v * sw)).collect::<Vec<_>>().join(" ");
            let ink = escape(first(&style["stroke"], first(&style["fill"], "#7554e8")));
            Ok(format!(r#"<svg width="100%" height="100%" overflow="visible" style="display:block"><line x1="0" y1="{y}" x2="{width}" y2="{y}" stroke="{ink}" stroke-width="{sw}" stroke-dasharray="{dash}"/></svg>"#))
        }
        "shape" if node["shape"] == "line" => Ok(format!(
            r#"<div style="height:{}px;background:{};margin-top:{}px"></div>"#,
            n(default_num(&node["style"]["strokeWidth"], 2.)),
            escape(first(
                &node["style"]["stroke"],
                first(&node["style"]["fill"], "#7554e8")
            )),
            n(number(&node["height"])? / 2.)
        )),
        "shape" if super::super::scene::presets::is_preset(node["shape"].as_str().unwrap_or("")) => preset_svg(node),
        "shape" => Ok(String::new()),
        _ => Err("Unsupported saved artboard object"),
    }
}
fn preset_svg(node: &Value) -> Result<String> {
    use super::super::scene::presets::{contour, Segment};
    let width = number(&node["width"])?;
    let height = number(&node["height"])?;
    let shape = as_text(&node["shape"])?;
    let path = contour(shape, width as f32, height as f32).ok_or("Invalid preset geometry")?;
    let at = |(x,y): (f32,f32)| format!("{} {}", n(f64::from(x)*width), n(f64::from(y)*height));
    let mut d = String::new();
    for edge in path {
        match edge {
            Segment::Move(x,y) => write!(d, "M{}", at((x,y))),
            Segment::Line(x,y) => write!(d, "L{}", at((x,y))),
            Segment::Cubic(a,b,c) => write!(d, "C{} {} {}", at(a), at(b), at(c)),
            Segment::Close => d.write_char('Z'),
        }.unwrap();
    }
    let style = &node["style"];
    let paint = |key:&str, default:&str| {
        let v = first(&style[key], default);
        if super::super::scene::safe_paint(v) { escape(v) } else { default.to_owned() }
    };
    let fill = paint("fill", "#7554e8");
    let stroke = paint("stroke", "none");
    let sw = n(optional(&style["strokeWidth"], 1.));
    Ok(format!(r#"<svg width="100%" height="100%" overflow="visible" style="display:block"><path d="{d}" fill="{fill}" stroke="{stroke}" stroke-width="{sw}"/></svg>"#))
}

#[cfg(test)]
#[test]
fn preset_export_preserves_outline_without_a_second_box() {
    let mut node = serde_json::json!({"type":"shape","shape":"diamond","x":0,"y":0,
        "width":100,"height":80,"style":{"fill":"#123456","stroke":"#654321","strokeWidth":2}});
    let svg = preset_svg(&node).unwrap();
    assert!(svg.contains("M50 0L100 40L50 80L0 40Z"));
    assert!(svg.contains(r#"stroke-width="2""#));
    assert!(!style(&node).unwrap().contains("background:"));
    node["style"]["fill"]="url(https://example.invalid)".into();
    assert!(!preset_svg(&node).unwrap().contains("url("));
}

// Constrain visible text to its allotted width while keeping full text in SVG titles.
fn chart_text(raw: &str, width: f64) -> (String, String) {
    let budget = ((width / 7.).floor() as usize).max(1);
    let count = raw.chars().count();
    let visible = if count > budget {
        let mut prefix: String = raw.chars().take(budget.saturating_sub(1)).collect();
        prefix.push('…');
        prefix
    } else { raw.to_owned() };
    // Wide glyphs can exceed the character estimate; constrain every string.
    (escape(&visible), format!(r#"textLength="{}" lengthAdjust="spacingAndGlyphs""#, n(width.min((visible.chars().count() as f64 * 7.).max(1.)))))
}
fn chart(node: &Value) -> Result<String> {
    let c = &node["chart"];
    let extended = crate::work::blocks::has_chart_series_metadata(c);
    if extended || c["type"] == "horizontalBar" {
        let fill = node["style"]["fill"].as_str().filter(|value| {
            value.strip_prefix('#').is_some_and(|hex|
                matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        }).unwrap_or("#7554e8");
        // The paper renderer has a fixed print height. Fit its view box inside
        // the slide node, keeping the aspect ratio, legend and axes intact.
        let svg = crate::work::document_print::chart(c)
            .map_err(|_| "Invalid artboard chart")?
            .replacen(r#"height="220""#, r#"height="100%" preserveAspectRatio="xMidYMid meet" style="display:block""#, 1);
        // Only legacy horizontal charts inherited their fill from the node.
        // Scope substitution to paint attributes, never user-provided labels.
        return Ok(if extended {
            svg
        } else {
            svg.replace(r##"fill="#4676cf""##, &format!(r#"fill="{fill}""#))
        });
    }
    let values = c["values"]
        .as_array()
        .ok_or("Invalid artboard chart")?
        .iter()
        .map(number)
        .collect::<Result<Vec<_>>>()?;
    let labels = c["labels"]
        .as_array()
        .filter(|a| a.len() == values.len())
        .ok_or("Invalid artboard chart categories")?;
    // Normalize before subtracting, so even very large finite values cannot
    // overflow the signed range while finding the zero baseline.
    let magnitude = values.iter().copied().map(f64::abs).fold(0., f64::max);
    let magnitude = if magnitude == 0. { 1. } else { magnitude };
    let scaled: Vec<_> = values.iter().map(|v| *v / magnitude).collect();
    let low = scaled.iter().copied().fold(0., f64::min);
    let high = scaled.iter().copied().fold(0., f64::max);
    let span = (high - low).max(f64::EPSILON);
    let y = |v: f64| 145. - (v - low) / span * 110.;
    let baseline = y(0.);
    // Never pass arbitrary SVG paint (including url(...)) into the export.
    let fill = node["style"]["fill"].as_str().filter(|value| {
        value.strip_prefix('#').is_some_and(|hex|
            matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
    }).unwrap_or("#7554e8");
    let raw_title = first(&c["title"], if c["type"] == "line" { "Line chart" } else { "Bar chart" });
    let title = escape(raw_title);
    let (visible_title, title_width) = chart_text(raw_title, 270.);
    let mut output = format!(
        r##"<svg width="100%" height="100%" viewBox="0 0 300 180" role="img" aria-label="{title}"><text x="150" y="16" text-anchor="middle" font-size="12" {title_width}><title>{title}</title>{visible_title}</text><path d="M20 35V145 M20 {}H280" stroke="#777" fill="none"/>"##,
        n(baseline)
    );
    let count = values.len();
    if c["type"] == "line" {
        let coords: Vec<_> = scaled.iter().enumerate().map(|(i, value)| {
            (20. + i as f64 * 260. / count.saturating_sub(1).max(1) as f64, y(*value))
        }).collect();
        let points = coords.iter().map(|(x,y)| format!("{},{}", n(*x), n(*y))).collect::<Vec<_>>().join(" ");
        write!(output, r##"<polyline points="{points}" fill="none" stroke="{fill}" stroke-width="3"/>"##).unwrap();
        for (i, (x, point_y)) in coords.iter().enumerate() {
            let label = escape(as_text(&labels[i])?);
            let width = (260. / count.max(1) as f64).max(1.);
            let (visible, attrs) = chart_text(as_text(&labels[i])?, width);
            let text_x = x.clamp(width / 2., 300. - width / 2.);
            write!(output, r##"<circle cx="{}" cy="{}" r="4" fill="{fill}"><title>{label}: {}</title></circle><text x="{}" y="165" text-anchor="middle" font-size="10" {attrs}><title>{label}</title>{visible}</text>"##, n(*x), n(*point_y), n(values[i]), n(text_x)).unwrap();
        }
    } else {
        let slot = 260. / count.max(1) as f64;
        for (i, value) in scaled.iter().enumerate() {
            let label = escape(as_text(&labels[i])?);
            let (visible, attrs) = chart_text(as_text(&labels[i])?, slot);
            let value_text = n(values[i]);
            let (visible_value, value_attrs) = chart_text(&value_text, slot);
            let position = y(*value);
            let x = 20. + (i as f64 + 0.5) * slot;
            write!(output, r##"<rect x="{}" y="{}" width="{}" height="{}" fill="{fill}"><title>{label}: {}</title></rect><text x="{}" y="160" text-anchor="middle" font-size="10" {attrs}><title>{label}</title>{visible}</text><text x="{}" y="174" text-anchor="middle" font-size="10" {value_attrs}><title>{value_text}</title>{visible_value}</text>"##,
                n(x - slot * 0.32), n(position.min(baseline)), n(slot * 0.64), n((position - baseline).abs()), n(values[i]), n(x), n(x)).unwrap();
        }
    }
    output.push_str("</svg>");
    Ok(output)
}

#[cfg(test)]
mod table_layout_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn slide_chart_fits_frame_and_preserves_series_colors() {
        let node = serde_json::json!({"style":{"fill":"#123456"},"chart":{
            "type":"horizontalBar","grouping":"stacked","labels":["#4676cf"],"values":[-7],
            "color":"#4676cf","additionalSeries":[{"seriesName":"A & B","values":[12],"color":"#456789"}]
        }});
        let html = chart(&node).unwrap();
        assert!(html.contains(r#"height="100%" preserveAspectRatio="xMidYMid meet""#));
        assert!(html.contains(r##"fill="#4676cf""##));
        assert!(html.contains(r##"fill="#456789""##));
        assert!(html.contains("A &amp; B"));
        assert!(html.contains("#4676cf: -7, 12"));
    }

    #[::core::prelude::v1::test]
    fn horizontal_chart_preserves_signed_cached_values() {
        let node = serde_json::json!({"chart":{"type":"horizontalBar","title":"A & B","labels":["Loss","Gain"],"values":[-4,8]}});
        let html = chart(&node).unwrap();
        assert_eq!(html.matches("<rect ").count(), 2);
        assert!(html.contains("Loss: -4"));
        assert!(html.contains("Gain: 8"));
        assert!(html.contains("A &amp; B"));
    }

    #[::core::prelude::v1::test]
    fn chart_uses_signed_baseline_and_saved_title_and_fill() {
        let node = serde_json::json!({"style":{"fill":"#123456"},"chart":{
            "type":"bar","title":"Profit & loss","labels":["negative","zero","positive"],"values":[-2,0,2]}});
        let html = chart(&node).unwrap();
        // n() uses ECMAScript-compatible ryu formatting; integral f64s have
        // no decimal suffix. Check geometry and visible values independently.
        assert_eq!(n(90.), "90");
        assert_eq!(n(55.), "55");
        let bars: Vec<_> = html.split("<rect ").skip(1).collect();
        assert_eq!(bars.len(), 3);
        assert!(bars[0].starts_with(r##"x=""##) && bars[0].contains(r##"y="90""##) && bars[0].contains(r##"height="55""##));
        assert!(bars[1].contains(r##"height="0""##));
        assert!(bars[2].contains(r##"y="35""##) && bars[2].contains(r##"height="55""##));
        assert!(bars.iter().all(|bar| bar.contains(r##"fill="#123456""##)));
        for value in ["-2", "0", "2"] {
            assert!(html.contains(&format!(">{value}</text>")));
        }
        assert!(html.contains("Profit &amp; loss"));
        let mut line = node;
        line["chart"]["type"] = serde_json::json!("line");
        let html = chart(&line).unwrap();
        assert!(html.contains(r##"stroke="#123456""##));
        assert_eq!(html.matches(r##"fill="#123456""##).count(), 3);
        assert!(html.contains("Profit &amp; loss"));
        line["style"]["fill"] = serde_json::json!("url(https://example.invalid/paint)");
        let safe = chart(&line).unwrap();
        assert!(!safe.contains("example.invalid"));
        assert!(safe.contains(r##"stroke="#7554e8""##));
    }

    #[::core::prelude::v1::test]
    fn chart_text_is_bounded_and_preserves_full_data_in_titles() {
        let node = serde_json::json!({"style":{},"chart":{
            "type":"bar","title":"Chart","labels":["A very long category label", "last"],"values":[-123456789, 2]}});
        let html = chart(&node).unwrap();
        assert!(html.contains("<title>A very long category label: -123456789</title>"));
        assert!(html.contains("<title>-123456789</title>"));
        assert!(html.contains("…"));
        assert!(html.contains(r#"lengthAdjust="spacingAndGlyphs""#));
        assert!(html.contains(r#"y="174""#));
    }

    #[::core::prelude::v1::test]
    fn saved_table_grid_emits_proportions_and_invalid_grid_falls_back() {
        let node=serde_json::json!({"type":"table","table":{"columns":["First","Second"],"rows":[["A","B"]]}});
        let grid=super::super::super::slide_layout::TableGrid {ordinal:1,columns:vec![100,300],rows:vec![100,300],merges:vec![]};
        let html=content(&node,&BTreeMap::new(),Some(&grid)).unwrap();
        assert!(html.contains("table-layout:fixed"));
        assert!(html.contains("<col style=\"width:25%\"><col style=\"width:75%\">"));
        assert!(html.contains("<tr style=\"height:25%\">"));
        assert!(html.contains("<tr style=\"height:75%\">"));
        let bad=super::super::super::slide_layout::TableGrid {ordinal:1,columns:vec![100],rows:vec![100,300],merges:vec![]};
        let fallback=content(&node,&BTreeMap::new(),Some(&bad)).unwrap();
        assert!(fallback.contains("height:25%"));
        assert!(!fallback.contains("table-layout:fixed") && !fallback.contains("<colgroup>"));
    }
    #[::core::prelude::v1::test]
    fn merged_table_preserves_content_and_rejects_stale_geometry() {
        use super::super::super::slide_layout::{TableGrid, TableMerge};
        let mut node=serde_json::json!({"type":"table","table":{"columns":["Header", ""],"rows":[["", ""],["A", "B"]]}});
        let grid=TableGrid { ordinal:1, columns:vec![100,300], rows:vec![100,200,300], merges:vec![TableMerge {row:0,col:0,width:2,height:2}] };
        let html=content(&node,&BTreeMap::new(),Some(&grid)).unwrap();
        assert!(html.contains("colspan=\"2\" rowspan=\"2\""));
        assert_eq!(html.matches("<th").count(), 1);
        node["table"]["rows"][0][1]=serde_json::json!("Keep me");
        let fallback=content(&node,&BTreeMap::new(),Some(&grid)).unwrap();
        assert!(!fallback.contains("colspan="));
        assert!(fallback.contains("Keep me"));
    }

}

fn curve_svg(node: &Value) -> Result<String> {
    let points = super::super::scene::curves::points(&node["curve"]).ok_or("Invalid curve")?;
    let (w,h) = (number(&node["width"])?, number(&node["height"])?);
    let at = |(x,y): (f64,f64)| format!("{} {}", n(x*w), n(y*h));
    let mut d = format!("M{}", at(points[0]));
    for p in points[1..].chunks_exact(3) {
        write!(d, " C{} {} {}", at(p[0]), at(p[1]), at(p[2])).unwrap();
    }
    let style = &node["style"];
    let ink = first(&style["stroke"], first(&style["fill"], "#7554e8"));
    let ink = if super::super::scene::safe_paint(ink) { escape(ink) } else { "#7554e8".into() };
    Ok(format!(r#"<svg width="100%" height="100%" overflow="visible"><path d="{d}" fill="none" stroke="{ink}" stroke-width="{}"/></svg>"#, n(optional(&style["strokeWidth"], 2.))))
}
