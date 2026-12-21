//! Read cached DrawingML chart data through the selected slide's own relationship.
#[path = "ordinary_viewer_chart_plot.rs"]
mod plot;
#[path = "ordinary_viewer_market_charts.rs"]
mod market;
#[path = "ordinary_viewer_radial_chart.rs"]
mod radial;
#[path = "ordinary_viewer_scatter_chart.rs"]
mod scatter;
#[path = "ordinary_viewer_radar_chart.rs"]
mod radar;
use super::super::C;
use super::{A, Palette, child, is};
use roxmltree::Node;
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, &'static str>;
const CACHE: &str = "Chart has incomplete or unsupported cached data";
const OPTIONS: &str = "Chart uses unsupported axis or grouping options";
const LIMIT: &str = "Chart exceeds the local preview limit";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Columns,
    ColumnLine(usize),
    Stock,
    Bars,
    Line,
    Area,
}
#[derive(Debug)]
pub struct Series {
    pub name: String,
    pub color: u32,
    pub points: Vec<Option<f64>>,
    pub point_colors: BTreeMap<usize, u32>,
    pub marker: bool,
    line_width: f32,
    marker_size: f32,
}
#[derive(Debug)]
pub struct Plot {
    pub kind: Kind,
    pub title: String,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
    pub min: f64,
    pub max: f64,
    pub major_unit: Option<f64>,
    axis_format: Option<AxisFormat>,
    pub category_reversed: bool,
    pub value_reversed: bool,
    pub stacked: bool,
    percent_totals: Option<Vec<f64>>,
    pub gap: f32,
    pub join_gaps: bool,
    pub zero_gaps: bool,
    legend: Option<Legend>,
    pub category_labels: bool,
    pub value_labels: bool,
    pub grid: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LegendPosition {
    Left,
    Right,
    TopRight,
    Top,
    Bottom,
}
#[derive(Clone, Copy, Debug)]
struct Legend {
    position: LegendPosition,
    overlay: bool,
}
impl Legend {
    fn read(node: Node<'_, '_>) -> Self {
        let position = match field(node, "legendPos") {
            Some("l") => LegendPosition::Left,
            Some("t") => LegendPosition::Top,
            Some("tr") => LegendPosition::TopRight,
            Some("b") => LegendPosition::Bottom,
            _ => LegendPosition::Right,
        };
        Self {
            position,
            overlay: enabled(node, "overlay"),
        }
    }
}
#[derive(Debug)]
struct AxisFormat {
    decimals: usize,
    percent: bool,
}

impl AxisFormat {
    fn parse(code: &str) -> Option<Self> {
        let number = code.strip_suffix('%').unwrap_or(code);
        let decimals = match number.strip_prefix("0.") {
            Some(fraction)
                if !fraction.is_empty()
                    && fraction.len() <= 15
                    && fraction.bytes().all(|b| b == b'0') =>
            {
                fraction.len()
            }
            None if number == "0" => 0,
            _ => return None,
        };
        Some(Self {
            decimals,
            percent: number.len() != code.len(),
        })
    }

    fn display(&self, value: f64) -> String {
        let (number, suffix) = if self.percent {
            (value * 100., "%")
        } else {
            (value, "")
        };
        format!("{number:.precision$}{suffix}", precision = self.decimals)
    }
}
#[derive(Debug)]
pub enum Chart {
    Plot(Plot),
    Radial(radial::Radial),
    Scatter(scatter::Scatter),
    Radar(radar::Radar),
    Unsupported(&'static str),
}
fn field<'a>(n: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    child(n, C, tag)?.attribute("val")
}
fn enabled(n: Node<'_, '_>, tag: &str) -> bool {
    child(n, C, tag).is_some_and(|v| !matches!(v.attribute("val"), Some("0" | "false" | "off")))
}
fn bounded_text(raw: &str) -> Result<String> {
    if raw.len() > 1024
        || raw
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(LIMIT);
    }
    Ok(raw.to_owned())
}
fn cache(n: Node<'_, '_>) -> Result<Vec<Option<String>>> {
    let container = n.children().find(Node::is_element).ok_or(CACHE)?;
    let (record, points) = if is(container, C, "multiLvlStrRef") {
        let record = child(container, C, "multiLvlStrCache").ok_or(CACHE)?;
        let mut levels = record.children().filter(|p| is(*p, C, "lvl"));
        let level = levels.next().ok_or(CACHE)?;
        if levels.next().is_some() {
            return Err("Multilevel chart categories are unsupported");
        }
        (record, level)
    } else if is(container, C, "strRef") || is(container, C, "numRef") {
        let record = child(
            container,
            C,
            if is(container, C, "numRef") {
                "numCache"
            } else {
                "strCache"
            },
        )
        .ok_or(CACHE)?;
        (record, record)
    } else if is(container, C, "numLit") || is(container, C, "strLit") {
        (container, container)
    } else {
        return Err(CACHE);
    };
    let count: usize = field(record, "ptCount")
        .and_then(|v| v.parse().ok())
        .ok_or(CACHE)?;
    if count > 256 {
        return Err(LIMIT);
    }
    let mut values = vec![None; count];
    for point in points.children().filter(|p| is(*p, C, "pt")) {
        let idx: usize = point
            .attribute("idx")
            .and_then(|v| v.parse().ok())
            .ok_or(CACHE)?;
        let slot = values.get_mut(idx).ok_or(CACHE)?;
        if slot.is_some() {
            return Err(CACHE);
        }
        *slot = Some(bounded_text(
            child(point, C, "v").ok_or(CACHE)?.text().unwrap_or(""),
        )?);
    }
    Ok(values)
}
fn finite(s: &str) -> Result<f64> {
    s.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && n.abs() <= 1e150)
        .ok_or(CACHE)
}
fn chart_type(name: &str) -> &'static str {
    match name {
        "ofPieChart" => "Split pie chart preview is unavailable",
        "scatterChart" | "bubbleChart" => "Scatter or bubble chart preview is unavailable",
        "radarChart" => "Radar chart preview is unavailable",
        "surfaceChart" | "surface3DChart" => "Surface chart preview is unavailable",
        _ => "This chart type is unsupported",
    }
}
fn axis(axis: Node<'_, '_>) -> Result<(bool, Option<f64>, Option<f64>)> {
    let Some(scale) = child(axis, C, "scaling") else {
        return Ok((false, None, None));
    };
    if child(scale, C, "logBase").is_some() {
        return Err("Logarithmic chart axes are unsupported");
    }
    let reversed = match field(scale, "orientation").unwrap_or("minMax") {
        "minMax" => false,
        "maxMin" => true,
        _ => return Err(OPTIONS),
    };
    Ok((
        reversed,
        field(scale, "min").map(finite).transpose()?,
        field(scale, "max").map(finite).transpose()?,
    ))
}
fn read_series(
    group: Node<'_, '_>,
    palette: &Palette,
    budget: usize,
) -> Result<(Vec<String>, Vec<Series>)> {
    let mut ordered = Vec::new();
    let mut categories = None;
    let mut slots = 0usize;
    for s in group.children().filter(|n| is(*n, C, "ser")) {
        if ordered.len() >= 16 {
            return Err(LIMIT);
        }
        if enabled(s, "smooth") {
            return Err("Smoothed line chart preview is unavailable");
        }
        let order: usize = field(s, "order")
            .and_then(|v| v.parse().ok())
            .ok_or(CACHE)?;
        let idx: usize = field(s, "idx").and_then(|v| v.parse().ok()).ok_or(CACHE)?;
        let labels = cache(child(s, C, "cat").ok_or(CACHE)?)?
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect::<Vec<_>>();
        let data = cache(child(s, C, "val").ok_or(CACHE)?)?;
        if labels.is_empty() || labels.len() != data.len() {
            return Err(CACHE);
        }
        slots += labels.len();
        if slots > budget {
            return Err(LIMIT);
        }
        if let Some(original) = &categories {
            if original != &labels {
                return Err("Series with different category axes are unsupported");
            }
        } else {
            categories = Some(labels)
        }
        let points = data
            .iter()
            .map(|s| {
                s.as_deref()
                    .filter(|s| !s.is_empty())
                    .map(finite)
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let name = if let Some(tx) = child(s, C, "tx") {
            if let Some(t) = child(tx, C, "v") {
                bounded_text(t.text().unwrap_or(""))?
            } else {
                cache(tx)?.into_iter().next().flatten().unwrap_or_default()
            }
        } else {
            format!("Series {}", ordered.len() + 1)
        };
        let shape = child(s, C, "spPr");
        let stroke = shape.and_then(|n| child(n, A, "ln"));
        let line_width = if stroke.is_some_and(|n| child(n, A, "noFill").is_some()) {
            0.
        } else {
            stroke
                .and_then(|n| n.attribute("w"))
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|w| *w > 0)
                .map_or(3., |w| ((w as f32) / 12_700.).max(1.))
        };
        let marker_size = child(s, C, "marker")
            .and_then(|n| field(n, "size"))
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|v| (2..=72).contains(v))
            .map_or(5., |v| f32::from(v) * 4. / 3.);
        let color = shape
            .and_then(|n| {
                palette
                    .solid(n)
                    .or_else(|| stroke.and_then(|l| palette.solid(l)))
            })
            .unwrap_or_else(|| palette.chart_accent(idx));
        let mut point_colors = BTreeMap::new();
        for d in s.children().filter(|n| is(*n, C, "dPt")) {
            let i: usize = field(d, "idx").and_then(|v| v.parse().ok()).ok_or(CACHE)?;
            if i >= points.len() {
                return Err(CACHE);
            }
            if let Some(fill) = child(d, C, "spPr").and_then(|n| palette.solid(n)) {
                point_colors.insert(i, fill);
            }
        }
        let marker = child(s, C, "marker")
            .map(|n| field(n, "symbol") != Some("none"))
            .unwrap_or(enabled(group, "marker"));
        ordered.push((
            order,
            Series {
                name,
                color,
                points,
                point_colors,
                marker,
                marker_size,
                line_width,
            },
        ));
    }
    let categories = categories.ok_or(CACHE)?;
    // The original PowerPoint exporter may assign the same order to several
    // series. A stable sort preserves their authored order in that case.
    ordered.sort_by_key(|(order, _)| *order);
    let series: Vec<_> = ordered.into_iter().map(|(_, s)| s).collect();
    Ok((categories, series))
}
fn chart_title(chart: Node<'_, '_>) -> Result<String> {
    let mut title = String::new();
    if let Some(t) = child(chart, C, "title").and_then(|t| child(t, C, "tx")) {
        if let Some(rich) = child(t, C, "rich") {
            for t in rich.descendants().filter(|n| is(*n, A, "t")) {
                let s = t.text().unwrap_or("");
                if title.len() + s.len() > 1024 {
                    return Err(LIMIT);
                }
                title.push_str(s);
            }
        } else {
            title = cache(t)?.into_iter().next().flatten().unwrap_or_default();
        }
    }
    Ok(title)
}
fn parse(space: Node<'_, '_>, palette: &Palette, budget: usize) -> Result<Chart> {
    if !is(space, C, "chartSpace") {
        return Err(CACHE);
    }
    let chart = child(space, C, "chart").ok_or(CACHE)?;
    let area = child(chart, C, "plotArea").ok_or(CACHE)?;
    let mut plots = area.children().filter(|n| {
        n.is_element() && is(*n, C, n.tag_name().name()) && n.tag_name().name().ends_with("Chart")
    });
    let first = plots.next().ok_or("This chart type is unsupported")?;
    let (group, overlay) = if let Some(second) = plots.next() {
        if plots.next().is_some() { return Err(market::COMBINATION); }
        match (first.tag_name().name(), second.tag_name().name()) {
            ("barChart", "lineChart") => (first, Some(second)),
            ("lineChart", "barChart") => (second, Some(first)),
            _ => return Err(market::COMBINATION),
        }
    } else { (first, None) };
    // The original viewer plots these 3D Office groups on the same flat axes.
    if matches!(
        group.tag_name().name(),
        "pieChart" | "pie3DChart" | "doughnutChart"
    ) {
        return radial::Radial::read(group, chart, palette, budget).map(Chart::Radial);
    }
    if is(group, C, "radarChart") {
        return radar::Radar::read(group, chart, area, palette, budget).map(Chart::Radar);
    }
    if is(group, C, "scatterChart") || is(group, C, "bubbleChart") {
        return scatter::Scatter::read(group, chart, area, palette, budget).map(Chart::Scatter);
    }
    let kind = match group.tag_name().name() {
        "barChart" | "bar3DChart" => match field(group, "barDir").unwrap_or("col") {
            "col" => Kind::Columns,
            "bar" => Kind::Bars,
            _ => return Err(OPTIONS),
        },
        "lineChart" | "line3DChart" => Kind::Line,
        "stockChart" => Kind::Stock,
        "areaChart" | "area3DChart" => Kind::Area,
        other => return Err(chart_type(other)),
    };
    let grouping = field(group, "grouping").unwrap_or(if matches!(kind, Kind::Line | Kind::Area | Kind::Stock) {
        "standard"
    } else {
        "clustered"
    });
    let percent = grouping == "percentStacked";
    let stacked = match grouping {
        "standard"
            if matches!(kind, Kind::Line | Kind::Area | Kind::Stock)
                || group.tag_name().name() == "bar3DChart" =>
        {
            false
        }
        "clustered" if matches!(kind, Kind::Bars | Kind::Columns) => false,
        "stacked" | "percentStacked" => true,
        _ => return Err(OPTIONS),
    };
    if enabled(group, "smooth") {
        return Err("Smoothed line chart preview is unavailable");
    }
    let cat = child(area, C, "catAx").ok_or(OPTIONS)?;
    let val = child(area, C, "valAx").ok_or(OPTIONS)?;
    if area
        .children()
        .filter(|n| is(*n, C, "catAx") || is(*n, C, "valAx"))
        .count()
        != 2
        || child(area, C, "dateAx").is_some()
    {
        return Err(OPTIONS);
    }
    let (category_reversed, _, _) = axis(cat)?;
    let (value_reversed, low, high) = axis(val)?;
    let (categories, mut series) = read_series(group, palette, budget)?;
    let kind = if let Some(lines) = overlay {
        market::check_axes(group, cat, val)?;
        market::check_axes(lines, cat, val)?;
        let columns = series.len();
        market::combine(group, lines, palette, &categories, &mut series, budget)?;
        Kind::ColumnLine(columns)
    } else if kind == Kind::Stock {
        if stacked || child(group, C, "upDownBars").is_some() && series.len() != 4 {
            return Err(OPTIONS);
        }
        market::check_axes(group, cat, val)?;
        market::stock(&mut series)?;
        Kind::Stock
    } else { kind };
    let (mut min, mut max) = (0f64, 0f64);
    let mut observed = (f64::INFINITY, f64::NEG_INFINITY);
    let mut percent_totals = percent.then(|| Vec::with_capacity(categories.len()));
    for i in 0..categories.len() {
        let (mut neg, mut pos) = (0., 0.);
        let mut any = false;
        for s in &series {
            if let Some(v) = s.points[i] {
                any = true;
                if !stacked {
                    observed.0 = observed.0.min(v);
                    observed.1 = observed.1.max(v);
                }
                if stacked {
                    if v < 0. { neg += v } else { pos += v }
                } else {
                    min = min.min(v);
                    max = max.max(v)
                }
            }
        }
        if let Some(totals) = &mut percent_totals {
            if !pos.is_finite() {
                return Err(CACHE);
            }
            totals.push(pos);
        }
        min = min.min(neg);
        max = max.max(pos);
        if stacked && any {
            observed.0 = observed.0.min(neg + pos);
            observed.1 = observed.1.max(neg + pos);
        }
    }
    if kind == Kind::Stock {
        let range = observed.1 - observed.0;
        let margin = if range > 0. { range * 0.05 } else { observed.0.abs().max(1.) * 0.05 };
        min = observed.0 - margin;
        max = observed.1 + margin;
    }
    let mut auto_step = None;
    if kind == Kind::Area && !percent && observed.0.is_finite() && observed.1.is_finite() {
        // The original area preview targets eight intervals with 1/2/5 steps.
        let range = observed.1 - observed.0.min(0.);
        let step = if range > 0. {
            let raw = range / 8.;
            let power = 10f64.powf(raw.log10().floor());
            let ratio = raw / power;
            power
                * if ratio <= 1. {
                    1.
                } else if ratio <= 2. {
                    2.
                } else if ratio <= 5. {
                    5.
                } else {
                    10.
                }
        } else {
            1.
        };
        if !step.is_finite() || step <= 0. {
            return Err(OPTIONS);
        }
        auto_step = Some(step);
        if low.is_none() {
            min = (min / step).floor() * step;
        }
        if high.is_none() {
            let rounded = (observed.1 / step).ceil() * step;
            max = if stacked || rounded - observed.1 < step * 0.25 {
                rounded + step
            } else {
                rounded
            };
        }
    }
    if percent {
        min = 0.;
        max = 1.;
    }
    min = low.unwrap_or(min);
    max = high.unwrap_or(max);
    if min == max && low.is_none() && high.is_none() {
        max = if min == 0. { 1. } else { min + min.abs() * 0.1 };
    }
    if min >= max || !(max - min).is_finite() {
        return Err(OPTIONS);
    }
    let major_unit = field(val, "majorUnit")
        .map(finite)
        .transpose()?
        .or(percent.then_some(0.1))
        .or(auto_step);
    if major_unit.is_some_and(|step| step <= 0. || (max - min) / step > 64.) {
        return Err("Chart tick interval exceeds the local preview limit");
    }
    let title = chart_title(chart)?;
    let blank = field(chart, "dispBlanksAs").unwrap_or("gap");
    if !matches!(blank, "span" | "gap" | "zero") {
        return Err(OPTIONS);
    }
    let gap = field(group, "gapWidth")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(150.);
    if !(0.0..=500.).contains(&gap) {
        return Err(OPTIONS);
    }
    Ok(Chart::Plot(Plot {
        kind,
        title,
        categories,
        series,
        min,
        max,
        major_unit,
        axis_format: if percent {
            AxisFormat::parse("0%")
        } else {
            child(val, C, "numFmt")
                .and_then(|node| node.attribute("formatCode"))
                .and_then(AxisFormat::parse)
        },
        category_reversed,
        value_reversed,
        stacked,
        percent_totals,
        gap,
        join_gaps: blank == "span",
        zero_gaps: blank == "zero",
        legend: child(chart, C, "legend").map(Legend::read),
        category_labels: !enabled(cat, "delete") && field(cat, "tickLblPos") != Some("none"),
        value_labels: !enabled(val, "delete") && field(val, "tickLblPos") != Some("none"),
        grid: child(val, C, "majorGridlines").is_some(),
    }))
}
impl Chart {
    pub(super) fn read(root: Node<'_, '_>, palette: &Palette, budget: usize) -> Self {
        match parse(root, palette, budget) {
            Ok(chart) => chart,
            Err(reason) => Self::Unsupported(reason),
        }
    }
    pub(super) fn note_details(root: Node<'_, '_>, omissions: &mut BTreeSet<&'static str>) {
        let Some(chart) = child(root, C, "chart") else {
            return;
        };
        if child(chart, C, "plotArea").is_some_and(|a| child(a, C, "stockChart").is_some()) {
            omissions.insert("stock prices drawn with range lines and open/close ticks");
        }
        if let Some(legend) = child(chart, C, "legend") {
            if child(legend, C, "layout")
                .and_then(|n| child(n, C, "manualLayout"))
                .is_some()
                || field(legend, "legendPos")
                    .is_some_and(|p| !matches!(p, "l" | "r" | "tr" | "t" | "b"))
            {
                omissions.insert("custom legend placement");
            }
        }
        let Some(area) = child(chart, C, "plotArea") else {
            return;
        };
        for n in area.descendants().filter(Node::is_element) {
            if is(n, C, "dLbls")
                && ["showVal", "showCatName", "showSerName", "showPercent"]
                    .into_iter()
                    .any(|v| enabled(n, v))
            {
                omissions.insert("chart data labels (values are in the slide text)");
            } else if is(n, C, "trendline") || is(n, C, "errBars") {
                omissions.insert("chart trendlines or error bars");
            } else if is(n, C, "marker")
                && !matches!(field(n, "symbol"), None | Some("circle" | "none" | "auto"))
            {
                omissions.insert("custom chart marker shapes");
            } else if (is(n, C, "catAx") || is(n, C, "valAx")) && child(n, C, "title").is_some() {
                omissions.insert("chart axis titles");
            } else if is(n, C, "numFmt")
                && n.parent().is_some_and(|parent| is(parent, C, "valAx"))
                && n.attribute("formatCode").is_some_and(|code| {
                    !code.is_empty()
                        && !code.eq_ignore_ascii_case("General")
                        && AxisFormat::parse(code).is_none()
                })
            {
                omissions.insert("custom value-axis number format");
            } else if is(n, A, "gradFill") || is(n, A, "pattFill") || is(n, A, "blipFill") {
                omissions.insert("complex chart fills");
            } else if is(n, C, "varyColors")
                && !matches!(n.attribute("val"), Some("0" | "false"))
                && !n.parent().is_some_and(|parent| {
                    is(parent, C, "pieChart")
                        || is(parent, C, "pie3DChart")
                        || is(parent, C, "doughnutChart")
                })
            {
                omissions.insert("automatically varied data-point colors");
            }
        }
    }
    pub(super) fn cost(&self) -> usize {
        match self {
            Self::Plot(p) => p.categories.len() * p.series.len(),
            Self::Radial(p) => p.categories.len() * p.series.len(),
            Self::Scatter(p) => p.cost(),
            Self::Radar(p) => p.categories.len() * p.series.len(),
            Self::Unsupported(_) => 0,
        }
    }
    pub(in super::super) fn reading_text(&self) -> String {
        if let Self::Scatter(p) = self { return p.reading_text(); }
        let (name, title, categories, series) = match self {
            Self::Plot(p) => (
                match p.kind {
                    Kind::Columns => "Column chart",
                    Kind::ColumnLine(_) => "Column and line chart",
                    Kind::Stock => "Stock chart",
                    Kind::Bars => "Bar chart",
                    Kind::Line => "Line chart",
                    Kind::Area => "Area chart",
                },
                &p.title,
                &p.categories,
                &p.series,
            ),
            Self::Radial(p) => (p.name(), &p.title, &p.categories, &p.series),
            Self::Radar(p) => ("Radar chart", &p.title, &p.categories, &p.series),
            Self::Unsupported(reason) => return (*reason).into(),
            Self::Scatter(_) => unreachable!(),
        };
        use std::fmt::Write;
        let mut text = String::from(name);
        if !title.is_empty() {
            text.push_str(" — ");
            text.push_str(title);
        }
        for (i, series) in series.iter().enumerate() {
            if let Self::Plot(Plot { kind: Kind::ColumnLine(n), .. }) = self {
                text.push_str(if i < *n { "\nColumn series" } else { "\nLine series" });
            }
            let _ = write!(text, "\n{}", series.name);
            for (cat, v) in categories.iter().zip(&series.points) {
                let _ = write!(
                    text,
                    "\n  {cat}\t{}",
                    v.map(|v| v.to_string()).unwrap_or_else(|| "—".into())
                );
            }
        }
        text
    }
}

#[cfg(test)]
#[path = "ordinary_viewer_chart_original.rs"]
mod originals;
