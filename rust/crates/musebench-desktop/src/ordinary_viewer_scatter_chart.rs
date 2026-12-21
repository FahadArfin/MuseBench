//! Bounded XY charts from cached numeric pairs. Marker-only and straight
//! line variants are supported; unsupported semantics reject the whole chart.
use super::*;
use gpui_kit::*;
use std::sync::Arc;

const UNSUPPORTED: &str = "Scatter chart uses unsupported series or axis options";

#[derive(Debug)]
struct ScatterSeries {
    name: String,
    color: u32,
    points: Vec<(f64, f64)>,
    size: f32,
    marker: bool,
    line: Option<(u32, f32)>,
    bubbles: Option<Vec<f64>>,
}
#[derive(Debug)]
pub struct Scatter {
    title: String,
    series: Vec<ScatterSeries>,
    x: (f64, f64),
    y: (f64, f64),
    reverse_x: bool,
    reverse_y: bool,
    legend: Option<Legend>,
    bubble: bool,
}

fn numeric_pairs(
    x: Node<'_, '_>,
    y: Node<'_, '_>,
    budget: usize,
) -> super::Result<Vec<(f64, f64)>> {
    for value in [x, y] {
        let source = value.children().find(Node::is_element).ok_or(CACHE)?;
        if !is(source, C, "numRef") && !is(source, C, "numLit") {
            return Err(CACHE);
        }
    }
    let xs = cache(x)?;
    let ys = cache(y)?;
    if xs.len() != ys.len() || xs.len() > budget {
        return Err(CACHE);
    }
    let mut points = Vec::new();
    for (x, y) in xs.iter().zip(&ys) {
        match (x.as_deref(), y.as_deref()) {
            (None, None) => {}
            (Some(x), Some(y)) if !x.is_empty() && !y.is_empty() => {
                points.push((finite(x)?, finite(y)?))
            }
            _ => return Err(CACHE),
        }
    }
    if points.is_empty() {
        return Err(CACHE);
    }
    Ok(points)
}

fn bounds(
    values: impl Iterator<Item = f64>,
    low: Option<f64>,
    high: Option<f64>,
) -> super::Result<(f64, f64)> {
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for value in values {
        min = min.min(value);
        max = max.max(value);
    }
    if !min.is_finite() || !max.is_finite() {
        return Err(CACHE);
    }
    if min == max {
        let pad = (min.abs() * 0.1).max(1.);
        min -= pad;
        max += pad;
    }
    min = low.unwrap_or(min);
    max = high.unwrap_or(max);
    if !min.is_finite() || !max.is_finite() || min >= max || !(max - min).is_finite() {
        return Err(OPTIONS);
    }
    Ok((min, max))
}

// DrawingML line widths are EMUs; GPUI chart coordinates use CSS pixels.
// Resolve only explicit opaque solid paints, never substitute an accent for an
// unresolved or partially transparent line.
fn line_style(line: Node<'_, '_>, palette: &Palette) -> super::Result<(u32, f32)> {
    if ["gradFill", "pattFill", "blipFill", "noFill", "grpFill"]
        .iter().any(|name| child(line, A, name).is_some()) { return Err(UNSUPPORTED); }
    let mut fills=line.children().filter(|node|is(*node,A,"solidFill"));
    let fill=fills.next().ok_or(UNSUPPORTED)?;
    if fills.next().is_some() {return Err(UNSUPPORTED);}
    let mut colors=fill.children().filter(Node::is_element);
    let color_node=colors.next().ok_or(UNSUPPORTED)?;
    if colors.next().is_some() {return Err(UNSUPPORTED);}
    let mut alpha=1f64;
    for effect in color_node.children().filter(Node::is_element) {
        let name=effect.tag_name().name();
        if !is(effect,A,name) { return Err(UNSUPPORTED); }
        let value=effect.attribute("val").and_then(|v|v.parse::<u32>().ok())
            .filter(|v|*v<=100_000).ok_or(UNSUPPORTED)? as f64 / 100_000.;
        match name {
            "alpha" => alpha=value,
            "alphaMod" => alpha*=value,
            "alphaOff" => alpha+=value,
            "tint" | "shade" | "lumMod" | "lumOff" => {},
            _ => return Err(UNSUPPORTED),
        }
        alpha=alpha.clamp(0.,1.);
    }
    if (alpha-1.).abs()>1e-9 {return Err(UNSUPPORTED);}
    let color=palette.solid(line).ok_or(UNSUPPORTED)?;
    let width=match line.attribute("w") {
        Some(value) => value.parse::<u32>().ok().filter(|v|*v>0 && *v<=12_700_000).ok_or(UNSUPPORTED)?,
        None => 12_700,
    };
    Ok((color,width as f32 / 9_525.))
}

impl Scatter {
    pub(super) fn read(
        group: Node<'_, '_>,
        chart: Node<'_, '_>,
        area: Node<'_, '_>,
        palette: &Palette,
        budget: usize,
    ) -> super::Result<Self> {
        let bubble = is(group, C, "bubbleChart");
        if bubble && (enabled(group, "bubble3D") || enabled(group, "showNegBubbles")
            || field(group, "sizeRepresents").is_some_and(|v| v != "area")
            || field(group, "bubbleScale").is_some_and(|v| v != "100")) { return Err(UNSUPPORTED); }
        let (connect, default_marker) = if bubble { (false, true) } else { match field(group, "scatterStyle") {
            Some("marker") => (false, true),
            Some("line") => (true, false),
            Some("lineMarker") => (true, true),
            _ => return Err(UNSUPPORTED),
        }};
        if enabled(group, "varyColors") { return Err(UNSUPPORTED); }
        let axes: Vec<_> = area.children().filter(|n| is(*n, C, "valAx")).collect();
        if axes.len() != 2
            || area
                .children()
                .any(|n| is(n, C, "catAx") || is(n, C, "dateAx"))
        {
            return Err(UNSUPPORTED);
        }
        let xaxis = axes
            .iter()
            .copied()
            .find(|a| matches!(field(*a, "axPos"), Some("b" | "t")))
            .ok_or(UNSUPPORTED)?;
        let yaxis = axes
            .iter()
            .copied()
            .find(|a| matches!(field(*a, "axPos"), Some("l" | "r")))
            .ok_or(UNSUPPORTED)?;
        let ids: Vec<_> = group
            .children()
            .filter(|n| is(*n, C, "axId"))
            .filter_map(|n| n.attribute("val"))
            .collect();
        let xid = field(xaxis, "axId").ok_or(UNSUPPORTED)?;
        let yid = field(yaxis, "axId").ok_or(UNSUPPORTED)?;
        if ids.len() != 2 || xid == yid || !ids.contains(&xid) || !ids.contains(&yid) {
            return Err(UNSUPPORTED);
        }
        let (reverse_x, xlow, xhigh) = axis(xaxis)?;
        let (reverse_y, ylow, yhigh) = axis(yaxis)?;
        let mut ordered = Vec::new();
        let mut total = 0usize;
        for node in group.children().filter(|n| is(*n, C, "ser")) {
            if ordered.len() >= 16
                || enabled(node, "smooth")
                || node
                    .children()
                    .any(|n| is(n, C, "dPt") || is(n, C, "errBars") || is(n, C, "trendline"))
            {
                return Err(UNSUPPORTED);
            }
            let marker = child(node, C, "marker");
            if marker
                .and_then(|m| child(m, C, "spPr"))
                .is_some_and(|s| child(s, A, "noFill").is_some())
            {
                return Err(UNSUPPORTED);
            }
            let line = child(node, C, "spPr").and_then(|s| child(s, A, "ln"));
            if line.is_some_and(|line| {
                child(line, A, "custDash").is_some()
                    || child(line, A, "prstDash").is_some_and(|dash| dash.attribute("val") != Some("solid"))
                    || (child(line, A, "noFill").is_some() == connect)
            }) { return Err(UNSUPPORTED); }
            let show_marker = match marker.and_then(|m|field(m,"symbol")) {
                None | Some("auto") => default_marker,
                Some("circle") => true,
                Some("none") => false,
                _ => return Err(UNSUPPORTED),
            };
            let order: usize = field(node, "order")
                .and_then(|v| v.parse().ok())
                .ok_or(CACHE)?;
            let idx: usize = field(node, "idx")
                .and_then(|v| v.parse().ok())
                .ok_or(CACHE)?;
            let x = child(node, C, "xVal").ok_or(CACHE)?;
            let y = child(node, C, "yVal").ok_or(CACHE)?;
            let points = numeric_pairs(x, y, budget.saturating_sub(total))?;
            // Missing pairs must not silently join points across a gap.
            if connect && points.len() != cache(x)?.len() { return Err(UNSUPPORTED); }
            total = total.checked_add(points.len()).ok_or(LIMIT)?;
            let name = if let Some(tx) = child(node, C, "tx") {
                if let Some(v) = child(tx, C, "v") {
                    bounded_text(v.text().unwrap_or(""))?
                } else {
                    cache(tx)?.into_iter().next().flatten().unwrap_or_default()
                }
            } else {
                format!("Series {}", ordered.len() + 1)
            };
            let shape = child(node, C, "spPr");
            let color = marker
                .and_then(|m| child(m, C, "spPr"))
                .and_then(|s| palette.solid(s))
                .or_else(|| shape.and_then(|s| palette.solid(s)))
                .unwrap_or_else(|| palette.chart_accent(idx));
            let line_paint = if connect { Some(line_style(line.ok_or(UNSUPPORTED)?, palette)?) } else { None };
            let size = match marker.and_then(|m| field(m, "size")) {
                None => 5.,
                Some(value) => {
                    f32::from(
                        value
                            .parse::<u8>()
                            .ok()
                            .filter(|v| (2..=72).contains(v))
                            .ok_or(UNSUPPORTED)?,
                    ) * 4.
                        / 3.
                }
            };
            let bubbles = if bubble {
                if enabled(node, "bubble3D") { return Err(UNSUPPORTED); }
                let source = child(node, C, "bubbleSize").ok_or(CACHE)?;
                let src = source.children().find(Node::is_element).ok_or(CACHE)?;
                if !is(src, C, "numRef") && !is(src, C, "numLit") { return Err(CACHE); }
                let sizes = cache(source)?;
                if sizes.len() != points.len() || points.len() != cache(x)?.len() { return Err(CACHE); }
                Some(sizes.iter().map(|v| {
                    let n = finite(v.as_deref().ok_or(CACHE)?)?;
                    if n <= 0. { return Err(UNSUPPORTED); }
                    Ok(n)
                }).collect::<super::Result<Vec<_>>>()?)
            } else { None };
            ordered.push((
                order,
                ScatterSeries {
                    name,
                    color,
                    points,
                    size,
                    marker: show_marker,
                    line: line_paint,
                    bubbles,
                },
            ));
        }
        if ordered.is_empty() {
            return Err(CACHE);
        }
        ordered.sort_by_key(|(order, _)| *order);
        let series: Vec<_> = ordered.into_iter().map(|(_, s)| s).collect();
        let x = bounds(
            series.iter().flat_map(|s| s.points.iter().map(|p| p.0)),
            xlow,
            xhigh,
        )?;
        let y = bounds(
            series.iter().flat_map(|s| s.points.iter().map(|p| p.1)),
            ylow,
            yhigh,
        )?;
        // Lines crossing a clipped explicit axis need segment clipping; do
        // not pretend that dropping an endpoint preserves the authored line.
        if series.iter().any(|s|s.line.is_some() && s.points.iter().any(|&(px,py)|px<x.0 || px>x.1 || py<y.0 || py>y.1)) {
            return Err(UNSUPPORTED);
        }
        Ok(Self {
            title: chart_title(chart)?,
            series,
            x,
            y,
            reverse_x,
            reverse_y,
            bubble,
            legend: child(chart, C, "legend").map(Legend::read),
        })
    }
    pub(super) fn cost(&self) -> usize {
        self.series.iter().map(|s| s.points.len()).sum()
    }
    pub(super) fn reading_text(&self) -> String {
        use std::fmt::Write;
        let mut text = String::from(if self.bubble { "Bubble chart" } else { "Scatter chart" });
        if !self.title.is_empty() {
            let _ = write!(text, " — {}", self.title);
        }
        for s in &self.series {
            let _ = write!(text, "\n{}", s.name);
            for (i, (x, y)) in s.points.iter().enumerate() {
                let _ = write!(text, "\n  {x}\t{y}");
                if let Some(sizes) = &s.bubbles { let _ = write!(text, "\t{}", sizes[i]); }
            }
        }
        text
    }
    pub(super) fn view(&self, outer: Div, index: usize, w: f32, h: f32, zoom: f32) -> Div {
        let area = (w * 0.14, h * 0.16, (w * 0.70).max(1.), (h * 0.68).max(1.));
        let mut dots = Vec::new();
        let mut lines = Vec::new();
        let max_bubble = self.series.iter().filter_map(|s| s.bubbles.as_ref()).flatten().copied().fold(0f64, f64::max);
        for s in &self.series {
            let mut path = Vec::new();
            for (i, &(x, y)) in s.points.iter().enumerate() {
                if x < self.x.0 || x > self.x.1 || y < self.y.0 || y > self.y.1 {
                    continue;
                }
                let mut nx = ((x - self.x.0) / (self.x.1 - self.x.0)) as f32;
                let mut ny = ((y - self.y.0) / (self.y.1 - self.y.0)) as f32;
                if self.reverse_x {
                    nx = 1. - nx;
                }
                if self.reverse_y {
                    ny = 1. - ny;
                }
                let point = (area.0 + area.2 * nx, area.1 + area.3 * (1. - ny));
                path.push(point);
                let diameter = s.bubbles.as_ref().map_or(s.size, |sizes| ((sizes[i] / max_bubble).sqrt() as f32) * (w.min(h) * 0.15).min(48.));
                if s.marker { dots.push((point.0, point.1, s.color, diameter)); }
            }
            if let Some((color,width)) = s.line { lines.push((color,width,path)); }
        }
        let dots = Arc::new(dots);
        let lines = Arc::new(lines);
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let p = |(x, y): (f32, f32)| {
                    point(
                        bounds.origin.x + px(x * zoom),
                        bounds.origin.y + px(y * zoom),
                    )
                };
                for (a, b) in [
                    ((area.0, area.1), (area.0, area.1 + area.3)),
                    (
                        (area.0, area.1 + area.3),
                        (area.0 + area.2, area.1 + area.3),
                    ),
                ] {
                    let mut line = PathBuilder::stroke(px(zoom));
                    line.move_to(p(a));
                    line.line_to(p(b));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, rgb(0x888888));
                    }
                }
                for (color,width,points) in lines.iter() {
                    if let Some(first) = points.first() {
                        let mut line = PathBuilder::stroke(px(*width * zoom));
                        line.move_to(p(*first));
                        for &point in &points[1..] { line.line_to(p(point)); }
                        if let Ok(path) = line.build() { window.paint_path(path,rgb(*color)); }
                    }
                }
                for &(x, y, color, size) in dots.iter() {
                    window.paint_quad(quad(
                        Bounds::new(p((x - size / 2., y - size / 2.)), size_px(size, zoom)),
                        px(size * zoom / 2.),
                        rgb(color),
                        px(0.),
                        rgb(color),
                        BorderStyle::Solid,
                    ));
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
            .aria_label(format!("{}, {} series", if self.bubble { "Bubble chart" } else { "Scatter chart" }, self.series.len()))
            .child(picture);
        for (x, y, label) in [
            (
                area.0,
                area.1 + area.3,
                format!("{}", if self.reverse_x { self.x.1 } else { self.x.0 }),
            ),
            (
                area.0 + area.2 - 45.,
                area.1 + area.3,
                format!("{}", if self.reverse_x { self.x.0 } else { self.x.1 }),
            ),
            (
                0.,
                area.1,
                format!("{}", if self.reverse_y { self.y.0 } else { self.y.1 }),
            ),
            (
                0.,
                area.1 + area.3 - 12.,
                format!("{}", if self.reverse_y { self.y.1 } else { self.y.0 }),
            ),
        ] {
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(x * zoom))
                    .top(px(y * zoom))
                    .w(px(70. * zoom))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(10. * zoom))
                    .child(label),
            );
        }
        frame = frame.child(
            div()
                .absolute()
                .left(px(area.0 * zoom))
                .top(px((h - 12.) * zoom))
                .text_size(px(9. * zoom))
                .child("XY preview · simplified axes"),
        );
        if !self.title.is_empty() {
            frame = frame.child(
                div()
                    .absolute()
                    .left(px(area.0 * zoom))
                    .top(px(2. * zoom))
                    .w(px(area.2 * zoom))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13. * zoom))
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
fn size_px(diameter: f32, zoom: f32) -> Size<Pixels> {
    size(px(diameter * zoom), px(diameter * zoom))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn bubble_preview_preserves_sizes_and_rejects_unsupported_options() {
        let xml = format!("<chartSpace xmlns='http://schemas.openxmlformats.org/{C}'><chart><plotArea><bubbleChart><ser><idx val='0'/><order val='0'/><xVal><numLit><ptCount val='1'/><pt idx='0'><v>2</v></pt></numLit></xVal><yVal><numLit><ptCount val='1'/><pt idx='0'><v>3</v></pt></numLit></yVal><bubbleSize><numLit><ptCount val='1'/><pt idx='0'><v>7</v></pt></numLit></bubbleSize></ser><axId val='1'/><axId val='2'/></bubbleChart><valAx><axId val='1'/><axPos val='b'/></valAx><valAx><axId val='2'/><axPos val='l'/></valAx></plotArea></chart></chartSpace>");
        let read = |xml: &str| {
            let doc = roxmltree::Document::parse(xml).unwrap();
            Chart::read(doc.root_element(), &Palette::default(), 8)
        };
        let chart = read(&xml);
        assert!(matches!(&chart, Chart::Scatter(_)));
        assert!(chart.reading_text().contains("2\t3\t7"));
        for changed in [
            xml.replace("<bubbleChart>", "<bubbleChart><bubble3D val='1'/>"),
            xml.replace("<bubbleChart>", "<bubbleChart><sizeRepresents val='w'/>"),
            xml.replace("<v>7</v>", "<v>-7</v>"),
            xml.replace("bubbleSize", "missingSize"),
        ] {
            assert!(matches!(read(&changed), Chart::Unsupported(_)));
        }
    }
    #[::core::prelude::v1::test]
    fn reads_marker_and_straight_line_charts_but_rejects_smoothing() {
        let xml=format!("<chartSpace xmlns='http://schemas.openxmlformats.org/{C}'><chart><plotArea><scatterChart><scatterStyle val='marker'/><ser><idx val='0'/><order val='0'/><xVal><numLit><ptCount val='1'/><pt idx='0'><v>2</v></pt></numLit></xVal><yVal><numLit><ptCount val='1'/><pt idx='0'><v>3</v></pt></numLit></yVal></ser><axId val='1'/><axId val='2'/></scatterChart><valAx><axId val='1'/><axPos val='b'/></valAx><valAx><axId val='2'/><axPos val='l'/></valAx></plotArea></chart></chartSpace>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let chart = Chart::read(doc.root_element(), &Palette::default(), 8);
        assert!(matches!(&chart, Chart::Scatter(_)));
        assert!(chart.reading_text().contains("2\t3"));
        let strict = xml.replace("http://schemas.openxmlformats.org/drawingml/2006/chart", "http://purl.oclc.org/ooxml/drawingml/chart");
        let doc = roxmltree::Document::parse(&strict).unwrap();
        assert!(matches!(Chart::read(doc.root_element(), &Palette::default(), 8), Chart::Scatter(_)));
        let cached = xml.replace("<xVal><numLit>", "<xVal><numRef><f>Sheet1!A1</f><numCache>")
            .replace("</numLit></xVal>", "</numCache></numRef></xVal>");
        let doc = roxmltree::Document::parse(&cached).unwrap();
        assert!(matches!(Chart::read(doc.root_element(), &Palette::default(), 8), Chart::Scatter(_)));
        let line = xml.replace("val='marker'", "val='lineMarker'")
            .replace("<ser>", "<ser><spPr><a:ln xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main' w='9525'><a:solidFill><a:srgbClr val='112233'/></a:solidFill></a:ln></spPr>");
        let doc = roxmltree::Document::parse(&line).unwrap();
        assert!(matches!(Chart::read(doc.root_element(), &Palette::default(), 8), Chart::Scatter(_)));
        let unsupported = xml.replace("val='marker'", "val='smoothMarker'");
        let doc = roxmltree::Document::parse(&unsupported).unwrap();
        assert!(matches!(
            Chart::read(doc.root_element(), &Palette::default(), 8),
            Chart::Unsupported(UNSUPPORTED)
        ));
    }
    #[::core::prelude::v1::test]
    fn straight_scatter_rejects_gaps_and_unclipped_axis_crossings() {
        let xml=format!("<chartSpace xmlns='http://schemas.openxmlformats.org/{C}'><chart><plotArea><scatterChart><scatterStyle val='line'/><ser><spPr><a:ln xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main' w='9525'><a:solidFill><a:srgbClr val='112233'/></a:solidFill></a:ln></spPr><idx val='0'/><order val='0'/><xVal><numLit><ptCount val='2'/><pt idx='0'><v>1</v></pt><pt idx='1'><v>2</v></pt></numLit></xVal><yVal><numLit><ptCount val='2'/><pt idx='0'><v>3</v></pt><pt idx='1'><v>4</v></pt></numLit></yVal></ser><axId val='1'/><axId val='2'/></scatterChart><valAx><axId val='1'/><axPos val='b'/></valAx><valAx><axId val='2'/><axPos val='l'/></valAx></plotArea></chart></chartSpace>");
        let doc=roxmltree::Document::parse(&xml).unwrap();
        assert!(matches!(Chart::read(doc.root_element(),&Palette::default(),8),Chart::Scatter(_)));
        let gap=xml.replace("<pt idx='1'><v>2</v></pt>","").replace("<pt idx='1'><v>4</v></pt>","");
        let doc=roxmltree::Document::parse(&gap).unwrap();
        assert!(matches!(Chart::read(doc.root_element(),&Palette::default(),8),Chart::Unsupported(_)));
        let clipped=xml.replace("<axPos val='b'/>","<axPos val='b'/><scaling><min val='1.5'/><max val='3'/></scaling>");
        let doc=roxmltree::Document::parse(&clipped).unwrap();
        assert!(matches!(Chart::read(doc.root_element(),&Palette::default(),8),Chart::Unsupported(_)));
    }
    #[::core::prelude::v1::test]
    fn scatter_line_uses_css_pixels_and_rejects_unrepresentable_paint() {
        let check = |content: &str, width: &str| {
            let xml=format!("<a:ln xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main' w='{width}'>{content}</a:ln>");
            let doc=roxmltree::Document::parse(&xml).unwrap();
            line_style(doc.root_element(), &Palette::default())
        };
        let opaque="<a:solidFill><a:srgbClr val='112233'/></a:solidFill>";
        assert_eq!(check(opaque,"9525").unwrap(),(0x112233,1.));
        assert!((check(opaque,"4762").unwrap().1 - 4762. / 9525.).abs()<1e-6);
        assert!(check("<a:gradFill/>","9525").is_err());
        assert!(check("<a:pattFill/>","9525").is_err());
        assert!(check("<a:solidFill><a:schemeClr val='unknown'/></a:solidFill>","9525").is_err());
        assert!(check("<a:solidFill><a:srgbClr val='112233'><a:alpha val='50000'/></a:srgbClr></a:solidFill>","9525").is_err());
        assert!(check("<a:solidFill><a:srgbClr val='112233'><a:alphaOff val='100000'/><a:alphaMod val='50000'/></a:srgbClr></a:solidFill>","9525").is_err());
        assert!(check("<a:solidFill><a:srgbClr val='112233'><a:alpha val='bad'/></a:srgbClr></a:solidFill>","9525").is_err());
    }
    #[::core::prelude::v1::test]
    fn cached_pairs_reject_mismatch_and_nonfinite() {
        let parse = |x: &str, y: &str| {
            let xml=format!("<root xmlns='http://schemas.openxmlformats.org/{C}'><xVal><numLit><ptCount val='1'/><pt idx='0'><v>{x}</v></pt></numLit></xVal><yVal><numLit><ptCount val='1'/><pt idx='0'><v>{y}</v></pt></numLit></yVal></root>");
            let d = roxmltree::Document::parse(&xml).unwrap();
            numeric_pairs(
                child(d.root_element(), C, "xVal").unwrap(),
                child(d.root_element(), C, "yVal").unwrap(),
                8,
            )
        };
        assert_eq!(parse("2", "-3").unwrap(), vec![(2., -3.)]);
        assert!(parse("NaN", "1").is_err());
        assert!(parse("1", "inf").is_err());
        let unequal = format!("<root xmlns='http://schemas.openxmlformats.org/{C}'><xVal><numLit><ptCount val='1'/><pt idx='0'><v>1</v></pt></numLit></xVal><yVal><numLit><ptCount val='2'/><pt idx='0'><v>2</v></pt></numLit></yVal></root>");
        let doc = roxmltree::Document::parse(&unequal).unwrap();
        assert!(numeric_pairs(child(doc.root_element(), C, "xVal").unwrap(), child(doc.root_element(), C, "yVal").unwrap(), 8).is_err());
        assert_eq!(bounds([4., 4.].into_iter(), None, None).unwrap(), (3., 5.));
        assert!(bounds([1., 2.].into_iter(), Some(3.), Some(2.)).is_err());
    }
}
