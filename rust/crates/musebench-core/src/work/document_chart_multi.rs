//! Shared geometry for grouped and stacked Word charts. Both the on-screen
//! SVG and the print SVG use a 600 × 220 view box, including the legend.
use super::{bounded, escape, invalid, native_axis_label, num, Presentation, Value, WorkError};
use std::fmt::Write as _;

const COLORS: [&str; 8] = [
    "#2866B4", "#D97706", "#15803D", "#9333EA", "#BE123C", "#0E7490", "#854D0E", "#475569",
];

struct Series<'a> {
    name: String,
    color: &'a str,
    values: Vec<f64>,
}

fn series(chart: &Value, count: usize) -> Result<Vec<Series<'_>>, WorkError> {
    let extra = match chart.get("additionalSeries") {
        Some(v) => v
            .as_array()
            .filter(|s| s.len() < COLORS.len())
            .ok_or_else(|| invalid("Too many chart series"))?
            .as_slice(),
        None => &[],
    };
    std::iter::once(chart)
        .chain(extra)
        .enumerate()
        .map(|(i, s)| {
            let name = s["seriesName"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if i == 0 {
                        "Value".into()
                    } else {
                        format!("Series {}", i + 1)
                    }
                });
            let color = s["color"]
                .as_str()
                .filter(|s| {
                    s.strip_prefix('#')
                        .is_some_and(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                })
                .unwrap_or(COLORS[i]);
            let values = s["values"]
                .as_array()
                .filter(|a| a.len() == count)
                .ok_or_else(|| invalid("Mismatched chart values"))?
                .iter()
                .map(|v| {
                    v.as_f64()
                        .filter(|n| n.abs() <= 1e12)
                        .ok_or_else(|| invalid("Invalid chart value"))
                })
                .collect::<Result<_, _>>()?;
            Ok(Series {
                name,
                color,
                values,
            })
        })
        .collect()
}

// Each sign accumulates away from zero independently for every category.
// Use the same intervals to determine the scale and to place every rectangle.
fn intervals<'a>(
    series: &'a [Series<'a>],
    index: usize,
    stacked: bool,
) -> impl Iterator<Item = (f64, f64)> + 'a {
    let (mut positive, mut negative) = (0., 0.);
    series.iter().map(move |s| {
        let value = s.values[index];
        if !stacked {
            return (0., value);
        }
        let sum = if value < 0. {
            &mut negative
        } else {
            &mut positive
        };
        let start = *sum;
        *sum += value;
        (start, *sum)
    })
}

fn short(raw: &str, width: f64) -> String {
    let mut chars = raw.chars();
    let mut clipped: String = chars.by_ref().take(96).collect();
    if chars.next().is_some() {
        clipped.push('…');
    }
    escape(&native_axis_label(&clipped, width).0)
}

pub(super) fn chart(
    c: &Value,
    presentation: Presentation,
    has_print_table: bool,
) -> Result<String, WorkError> {
    let labels = c["labels"]
        .as_array()
        .filter(|a| (1..=1000).contains(&a.len()))
        .ok_or_else(|| invalid("Invalid chart categories"))?;
    let series = series(c, labels.len())?;
    let stacked = c["grouping"] == "stacked";
    let horizontal = c["type"] == "horizontalBar";
    let line = c["type"] == "line";
    if (stacked && line) || (!horizontal && !line && c["type"] != "bar") {
        return Err(invalid("Unsupported chart layout"));
    }

    let mut low = 0f64;
    let mut high = 0f64;
    for i in 0..labels.len() {
        for (_, end) in intervals(&series, i, stacked) {
            low = low.min(end);
            high = high.max(end);
        }
    }
    if low == high {
        high = 1.;
    }
    let kind = match (line, horizontal, stacked) {
        (true, _, _) => "Line chart",
        (_, true, true) => "Stacked horizontal bar chart",
        (_, true, false) => "Grouped horizontal bar chart",
        (_, false, true) => "Stacked column chart",
        _ => "Grouped column chart",
    };
    let title = c["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(kind);
    let tag = escape(title);
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" role="img" aria-label="{tag}" viewBox="0 0 600 220" width="100%" height="220"><title>{tag}</title><desc>{kind}. Series in order: "##
    );
    // Never repeat arbitrarily long pasted labels for every point. Full names
    // and category text occur once in the description, in the same order as
    // the legend and the data rows.
    for (i, s) in series.iter().enumerate() {
        write!(out, "{}. {}. ", i + 1, escape(&s.name)).unwrap();
    }
    for (i, label) in labels.iter().enumerate() {
        let name = label
            .as_str()
            .ok_or_else(|| invalid("Invalid chart label"))?;
        write!(out, "{}: ", escape(name)).unwrap();
        for (j, s) in series.iter().enumerate() {
            if j != 0 {
                out.push_str(", ");
            }
            out.push_str(&num(s.values[i]));
        }
        out.push_str("; ");
        bounded(&out)?;
    }
    write!(out,r##"</desc><g font-family="Arial" font-size="11" fill="#182132"><text x="20" y="15" font-weight="bold">{}</text>"##, short(title,550.)).unwrap();
    let cols = series.len().min(4);
    let cell = 560. / cols as f64;
    for (i, s) in series.iter().enumerate() {
        let x = 20. + (i % cols) as f64 * cell;
        let y = 32 + 15 * (i / cols);
        write!(out,r##"<rect x="{x}" y="{}" width="10" height="10" fill="{}"/><text x="{}" y="{y}">{}</text>"##,
            y-9,s.color,x+15.,short(&s.name,cell-21.)).unwrap();
    }

    let top = if series.len() > 4 { 57. } else { 42. };
    let bottom = 183.;
    let right = 580.;
    let sparse = labels.len() <= if horizontal { 9 } else { 12 };
    let left = if horizontal {
        if sparse {
            161.
        } else {
            20.
        }
    } else {
        (num(low).len().max(num(high).len()) as f64 * 8. + 14.).max(44.)
    };
    let scale = |n: f64| {
        let fraction = (n - low) / (high - low);
        if horizontal {
            left + fraction * (right - left)
        } else {
            bottom - fraction * (bottom - top)
        }
    };
    let zero = scale(0.);
    if horizontal {
        write!(out,r##"<line x1="{zero}" x2="{zero}" y1="{top}" y2="{bottom}" stroke="#697386"/><text x="{left}" y="199">{}</text><text x="{right}" y="199" text-anchor="end">{}</text>"##,num(low),num(high)).unwrap();
    } else {
        write!(out,r##"<line x1="{left}" x2="{right}" y1="{zero}" y2="{zero}" stroke="#697386"/><text x="{}" y="{}" text-anchor="end">{}</text><text x="{}" y="{bottom}" text-anchor="end">{}</text>"##, left-7.,top+4.,num(high),left-7.,num(low)).unwrap();
    }
    let slot = (if horizontal {
        bottom - top
    } else {
        right - left
    }) / labels.len() as f64;
    let center = |i: usize| (if horizontal { top } else { left }) + (i as f64 + 0.5) * slot;
    if line {
        for s in &series {
            write!(
                out,
                r#"<polyline fill="none" stroke="{}" stroke-width="2" points=""#,
                s.color
            )
            .unwrap();
            for (i, &v) in s.values.iter().enumerate() {
                write!(out, "{:.3},{:.3} ", center(i), scale(v)).unwrap();
            }
            out.push_str("\"/>");
        }
    }
    let span = slot * 0.78;
    let width = if stacked {
        span
    } else {
        span / series.len() as f64
    };
    for (i, label) in labels.iter().enumerate() {
        let raw = label.as_str().unwrap();
        let mid = center(i);
        if sparse {
            if horizontal {
                write!(
                    out,
                    r#"<text x="153" y="{}" text-anchor="end">{}</text>"#,
                    mid + 3.5,
                    short(raw, 133.)
                )
                .unwrap();
            } else {
                write!(
                    out,
                    r#"<text x="{mid}" y="199" text-anchor="middle">{}</text>"#,
                    short(raw, slot - 4.)
                )
                .unwrap();
            }
        }
        let category = short(raw, 220.);
        for (j, (start, end)) in intervals(&series, i, stacked).enumerate() {
            let s = &series[j];
            let tip = format!(
                "<title>{category} · {}: {}</title>",
                short(&s.name, 150.),
                num(s.values[i])
            );
            let color = s.color;
            if line {
                let r = (slot * 0.23).clamp(0.5, 2.5);
                write!(
                    out,
                    r#"<circle cx="{mid}" cy="{}" r="{r}" fill="{color}">{tip}</circle>"#,
                    scale(end)
                )
                .unwrap();
            } else {
                let along = mid - span / 2. + if stacked { 0. } else { j as f64 * width };
                let origin = scale(start).min(scale(end));
                let extent = (scale(start) - scale(end)).abs();
                let (x, y, w, h) = if horizontal {
                    (origin, along, extent, width)
                } else {
                    (along, origin, width, extent)
                };
                write!(
                    out,
                    r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{color}">{tip}</rect>"#
                )
                .unwrap();
            }
        }
        bounded(&out)?;
    }
    if presentation == Presentation::Native || !sparse {
        let note = if has_print_table {
            "Full data follows in the table."
        } else {
            "See editable chart for full data."
        };
        let axis = if sparse { "" } else { "Axis labels omitted. " };
        write!(
            out,
            r#"<text x="20" y="215" font-size="9">{axis}{note}</text>"#
        )
        .unwrap();
    }
    out.push_str("</g></svg>");
    bounded(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn word_chart_signed_stacks_and_escaped_description() {
        let data = json!({
            "type":"horizontalBar","grouping":"stacked","title":"X < Y",
            "seriesName":"R&D","labels":["<Q1>","Q2"],"values":[3,-2],
            "additionalSeries":[{"values":[-4,3]},{"values":[5,-6]}]
        });
        let rows = series(&data, 2).unwrap();
        assert_eq!(
            intervals(&rows, 0, true).collect::<Vec<_>>(),
            [(0., 3.), (0., -4.), (3., 8.)]
        );
        assert_eq!(
            intervals(&rows, 1, true).collect::<Vec<_>>(),
            [(0., -2.), (0., 3.), (-2., -8.)]
        );
        let svg = chart(&data, Presentation::Native, true).unwrap();
        assert!(svg.contains("R&amp;D") && svg.contains("&lt;Q1&gt;: 3, -4, 5"));
        assert!(svg.contains("X &lt; Y"));
        assert!(svg.contains("Full data follows in the table."));
    }

    #[::core::prelude::v1::test]
    fn word_chart_grouped_and_line_use_each_series() {
        let mut data = json!({
            "type":"bar","labels":["a","b"],"values":[0,0],
            "additionalSeries":[{"color":"url(unsafe)","values":[1,2]}]
        });
        let svg = chart(&data, Presentation::Native, false).unwrap();
        assert_eq!(svg.matches("<rect ").count(), 6);
        assert!(svg.contains(COLORS[1]) && !svg.contains("unsafe"));
        data["type"] = json!("line");
        let svg = chart(&data, Presentation::Native, false).unwrap();
        assert_eq!(svg.matches("<polyline ").count(), 2);
        assert_eq!(svg.matches("<circle ").count(), 4);
        data["additionalSeries"][0]["values"] = json!([2]);
        assert!(chart(&data, Presentation::Native, false).is_err());
    }
}
