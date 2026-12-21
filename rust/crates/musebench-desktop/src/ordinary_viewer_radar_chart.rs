//! Bounded unfilled radar charts with a fixed zero-based linear scale.
//! Reject unsupported series instead of drawing misleading polygons.
use super::*;
use gpui_kit::*;
use std::sync::Arc;

const RADAR_UNSUPPORTED: &str = "Radar chart uses unsupported series or axis options";
#[derive(Debug)]
pub struct Radar {
    pub(super) title: String,
    pub(super) categories: Vec<String>,
    pub(super) series: Vec<Series>,
    max: f64,
    legend: Option<Legend>,
}

impl Radar {
    pub(super) fn read(
        group: Node<'_, '_>,
        chart: Node<'_, '_>,
        area: Node<'_, '_>,
        palette: &Palette,
        budget: usize,
    ) -> super::Result<Self> {
        if !matches!(field(group, "radarStyle"), Some("standard")) || enabled(group, "varyColors") {
            return Err(RADAR_UNSUPPORTED);
        }
        let axes: Vec<_> = area
            .children()
            .filter(|n| is(*n, C, "catAx") || is(*n, C, "valAx"))
            .collect();
        if axes.len() != 2 || area.children().any(|n| is(n, C, "dateAx")) {
            return Err(RADAR_UNSUPPORTED);
        }
        let cat = axes
            .iter()
            .copied()
            .find(|n| is(*n, C, "catAx"))
            .ok_or(RADAR_UNSUPPORTED)?;
        let val = axes
            .iter()
            .copied()
            .find(|n| is(*n, C, "valAx"))
            .ok_or(RADAR_UNSUPPORTED)?;
        let cat_id = field(cat, "axId").ok_or(RADAR_UNSUPPORTED)?;
        let val_id = field(val, "axId").ok_or(RADAR_UNSUPPORTED)?;
        let ids: Vec<_> = group
            .children()
            .filter(|n| is(*n, C, "axId"))
            .filter_map(|n| n.attribute("val"))
            .collect();
        if ids.len() != 2
            || cat_id == val_id
            || !ids.contains(&cat_id)
            || !ids.contains(&val_id)
            || enabled(cat, "delete")
            || enabled(val, "delete")
        {
            return Err(RADAR_UNSUPPORTED);
        }
        let (cat_reverse, cat_min, cat_max) = axis(cat)?;
        let (reverse, min, max) = axis(val)?;
        if cat_reverse || cat_min.is_some() || cat_max.is_some() || reverse || min != Some(0.) {
            return Err(RADAR_UNSUPPORTED);
        }
        let max = max.filter(|v| *v > 0.).ok_or(RADAR_UNSUPPORTED)?;
        for node in group.children().filter(|n| is(*n, C, "ser")) {
            if enabled(node, "smooth")
                || node
                    .children()
                    .any(|n| is(n, C, "dPt") || is(n, C, "errBars") || is(n, C, "trendline"))
                || child(node, C, "marker")
                    .is_some_and(|m| !matches!(field(m, "symbol"), Some("none")))
            {
                return Err(RADAR_UNSUPPORTED);
            }
            if child(node, C, "spPr").is_some_and(|p| {
                ["solidFill", "gradFill", "pattFill", "blipFill"]
                    .iter()
                    .any(|name| child(p, A, name).is_some())
            }) {
                return Err(RADAR_UNSUPPORTED);
            }
            if let Some(line) = child(node, C, "spPr").and_then(|p| child(p, A, "ln")) {
                // OOXML line widths are EMUs; cap at 10 pt before painting.
                if line.attribute("w").is_some_and(|raw| {
                    raw.parse::<u32>()
                        .ok()
                        .is_none_or(|w| !(1..=127_000).contains(&w))
                }) || [
                    "noFill", "gradFill", "pattFill", "blipFill", "grpFill", "custDash",
                ]
                .iter()
                .any(|name| child(line, A, name).is_some())
                    || child(line, A, "solidFill").is_some() && palette.solid(line).is_none()
                    || child(line, A, "prstDash")
                        .is_some_and(|n| n.attribute("val") != Some("solid"))
                {
                    return Err(RADAR_UNSUPPORTED);
                }
            }
        }
        let (categories, series) = read_series(group, palette, budget)?;
        if !(3..=12).contains(&categories.len())
            || series.is_empty()
            || series.len() > 8
            || categories.iter().any(|label| label.trim().is_empty())
            || series.iter().any(|s| {
                s.marker
                    || s.line_width <= 0.
                    || s.points.iter().any(|v| v.is_none_or(|v| v < 0. || v > max))
            })
        {
            return Err(RADAR_UNSUPPORTED);
        }
        Ok(Self {
            title: chart_title(chart)?,
            categories,
            series,
            max,
            legend: child(chart, C, "legend").map(Legend::read),
        })
    }
    pub(super) fn view(&self, outer: Div, index: usize, w: f32, h: f32, zoom: f32) -> Div {
        let count = self.categories.len();
        let center = (w * 0.43, h * 0.50);
        let radius = (w * 0.31).min(h * 0.33).max(1.);
        let vertex = |i: usize, scale: f32| {
            let a = std::f32::consts::TAU * i as f32 / count as f32 - std::f32::consts::FRAC_PI_2;
            (
                center.0 + radius * scale * a.cos(),
                center.1 + radius * scale * a.sin(),
            )
        };
        let polygons: Vec<_> = self
            .series
            .iter()
            .filter_map(|s| {
                let vertices = s
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, value)| value.map(|v| vertex(i, (v / self.max) as f32)))
                    .collect::<Option<Vec<_>>>()?;
                Some((s.color, s.line_width, vertices))
            })
            .collect();
        let spokes: Vec<_> = (0..count).map(|i| vertex(i, 1.)).collect();
        let draw_spokes = Arc::new(spokes.clone());
        let polygons = Arc::new(polygons);
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let p = |(x, y): (f32, f32)| {
                    point(
                        bounds.origin.x + px(x * zoom),
                        bounds.origin.y + px(y * zoom),
                    )
                };
                for &end in draw_spokes.iter() {
                    let mut line = PathBuilder::stroke(px(0.6 * zoom));
                    line.move_to(p(center));
                    line.line_to(p(end));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, rgb(0xbbbbbb));
                    }
                }
                for (color, width, points) in polygons.iter() {
                    let mut line = PathBuilder::stroke(px(*width * zoom));
                    line.move_to(p(points[0]));
                    for &v in &points[1..] {
                        line.line_to(p(v));
                    }
                    line.line_to(p(points[0]));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, rgb(*color));
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let mut frame = div()
            .id(("ordinary.slide.chart", index))
            .relative()
            .size_full()
            .role(Role::Group)
            .aria_label(format!(
                "Radar chart, {} series and {} categories",
                self.series.len(),
                count
            ))
            .child(picture);
        for (i, label) in self.categories.iter().enumerate() {
            let (x, y) = spokes[i];
            frame = frame.child(
                div()
                    .absolute()
                    .left(px((x - 35.).max(0.) * zoom))
                    .top(px((y - 6.).max(0.) * zoom))
                    .w(px(70. * zoom))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_center()
                    .text_size(px(10. * zoom))
                    .child(label.clone()),
            );
        }
        frame = frame.child(
            div()
                .absolute()
                .left(px(2. * zoom))
                .top(px((h - 12.).max(0.) * zoom))
                .text_size(px(9. * zoom))
                .child(format!(
                    "Radar preview · simplified axes · maximum {}",
                    self.max
                )),
        );
        if !self.title.is_empty() {
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(3. * zoom))
                    .top(px(2. * zoom))
                    .w(px(w * 0.8 * zoom))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(self.title.clone()),
            );
        }
        if let Some(legend) = self.legend {
            frame = legend.draw(
                frame,
                w,
                h,
                zoom,
                !self.title.is_empty(),
                self.series.iter().map(|s| (s.name.as_str(), s.color)),
            );
        }
        outer.child(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn fixed_scale_standard_radar_reads_and_rejects_filled_or_missing_values() {
        let xml = format!(
            "<chartSpace xmlns='http://schemas.openxmlformats.org/{C}'><chart><plotArea><radarChart><radarStyle val='standard'/><ser><idx val='0'/><order val='0'/><cat><strLit><ptCount val='3'/><pt idx='0'><v>A</v></pt><pt idx='1'><v>B</v></pt><pt idx='2'><v>C</v></pt></strLit></cat><val><numLit><ptCount val='3'/><pt idx='0'><v>1</v></pt><pt idx='1'><v>2</v></pt><pt idx='2'><v>3</v></pt></numLit></val></ser><axId val='1'/><axId val='2'/></radarChart><catAx><axId val='1'/></catAx><valAx><axId val='2'/><scaling><min val='0'/><max val='5'/></scaling></valAx></plotArea></chart></chartSpace>"
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let chart = Chart::read(doc.root_element(), &Palette::default(), 16);
        assert!(matches!(&chart, Chart::Radar(_)));
        assert!(chart.reading_text().contains("B\t2"));
        let with_line = |line: &str| {
            xml.replace("<chartSpace xmlns=", "<chartSpace xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main' xmlns=")
            .replace("<ser><idx", &format!("<ser><spPr>{line}</spPr><idx"))
        };
        let valid = with_line(
            "<a:ln w='25400'><a:solidFill><a:srgbClr val='FF0000'/></a:solidFill></a:ln>",
        );
        let doc = roxmltree::Document::parse(&valid).unwrap();
        assert!(matches!(
            Chart::read(doc.root_element(), &Palette::default(), 16),
            Chart::Radar(_)
        ));
        for line in [
            "<a:ln w='127001'/>",
            "<a:ln w='4294967295'/>",
            "<a:ln w='0'/>",
            "<a:ln w='bad'/>",
            "<a:ln><a:gradFill/></a:ln>",
            "<a:ln><a:pattFill/></a:ln>",
            "<a:ln><a:blipFill/></a:ln>",
            "<a:ln><a:grpFill/></a:ln>",
            "<a:ln><a:solidFill><a:unknown/></a:solidFill></a:ln>",
        ] {
            let bad = with_line(line);
            let doc = roxmltree::Document::parse(&bad).unwrap();
            assert!(
                matches!(
                    Chart::read(doc.root_element(), &Palette::default(), 16),
                    Chart::Unsupported(_)
                ),
                "{line}"
            );
        }
        for bad in [
            xml.replace("val='standard'", "val='filled'"),
            xml.replace("<pt idx='1'><v>2</v></pt>", ""),
            xml.replace("<max val='5'/>", ""),
            xml.replace("<v>3</v>", "<v>-3</v>"),
            xml.replace(
                "<min val='0'/>",
                "<orientation val='maxMin'/><min val='0'/>",
            ),
        ] {
            let doc = roxmltree::Document::parse(&bad).unwrap();
            assert!(matches!(
                Chart::read(doc.root_element(), &Palette::default(), 16),
                Chart::Unsupported(_)
            ));
        }
    }
}
