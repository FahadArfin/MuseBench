use super::{
    C, CACHE, Legend, LegendPosition, Palette, Result, Series, chart_title, child, enabled, field,
    is, read_series,
};
use gpui_kit::*;
use roxmltree::Node;
use std::f32::consts::TAU;

#[derive(Debug)]
pub struct Radial {
    pub(super) title: String,
    pub(super) categories: Vec<String>,
    pub(super) series: Vec<Series>,
    start: u16,
    hole: Option<u8>,
    offsets: Vec<Vec<f32>>,
    legend: Option<Legend>,
    has_labels: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Slice {
    pub(super) center: (f32, f32),
    pub(super) inner: f32,
    pub(super) outer: f32,
    pub(super) start: f32,
    pub(super) sweep: f32,
    pub(super) color: u32,
}

// The reference renderer marks exploded points individually but paints every
// selected point in a series at that series' largest offset, in chart pixels.
fn selected_offsets(group: Node<'_, '_>, count: usize, doughnut: bool) -> Result<Vec<Vec<f32>>> {
    let read = |node| {
        field(node, "explosion")
            .unwrap_or("0")
            .parse::<u32>()
            .map_err(|_| CACHE)
    };
    let mut ordered = Vec::new();
    for series in group.children().filter(|n| is(*n, C, "ser")) {
        let order: usize = field(series, "order")
            .and_then(|v| v.parse().ok())
            .ok_or(CACHE)?;
        let mut values = vec![read(series)?; count];
        for point in series.children().filter(|n| is(*n, C, "dPt")) {
            let selected = read(point)?;
            if selected > 0 {
                let index: usize = field(point, "idx")
                    .and_then(|v| v.parse().ok())
                    .ok_or(CACHE)?;
                *values.get_mut(index).ok_or(CACHE)? = selected;
            }
        }
        let largest = values.iter().copied().max().unwrap_or(0);
        let pixels = if doughnut {
            largest
        } else {
            largest.div_ceil(2)
        } as f32;
        let offsets = values
            .into_iter()
            .map(|v| if v > 0 { pixels } else { 0. })
            .collect();
        ordered.push((order, offsets));
    }
    ordered.sort_by_key(|(order, _)| *order);
    Ok(ordered.into_iter().map(|(_, offsets)| offsets).collect())
}

impl Radial {
    pub(super) fn read(
        group: Node<'_, '_>,
        chart: Node<'_, '_>,
        palette: &Palette,
        budget: usize,
    ) -> Result<Self> {
        let start = field(group, "firstSliceAng")
            .unwrap_or("0")
            .parse::<u16>()
            .map_err(|_| CACHE)?;
        if start > 360 {
            return Err(CACHE);
        }
        let hole = if is(group, C, "doughnutChart") {
            let size = field(group, "holeSize")
                .unwrap_or("50")
                .parse::<u8>()
                .map_err(|_| CACHE)?;
            if !(10..=90).contains(&size) {
                return Err("Unsupported doughnut hole size");
            }
            Some(size)
        } else {
            None
        };
        let (categories, mut series) = read_series(group, palette, budget)?;
        if hole.is_none() && series.len() != 1 {
            return Err("Multi-series pie chart is unsupported");
        }
        let varies = enabled(group, "varyColors");
        for s in &mut series {
            if varies {
                for i in 0..categories.len() {
                    s.point_colors
                        .entry(i)
                        .or_insert_with(|| palette.chart_accent(i));
                }
            }
        }
        let has_labels = group
            .descendants()
            .filter(|n| is(*n, C, "dLbls") || is(*n, C, "dLbl"))
            .any(|n| {
                ["showVal", "showCatName", "showPercent", "showSerName"]
                    .iter()
                    .any(|key| enabled(n, key))
            });
        let offsets = selected_offsets(group, categories.len(), hole.is_some())?;
        let radial = Self {
            offsets,
            title: chart_title(chart)?,
            categories,
            series,
            start,
            hole,
            legend: child(chart, C, "legend").map(Legend::read),
            has_labels,
        };
        let radius = radial.placement().2;
        if radial.ring_spacing(radius).1 < 0.5 {
            return Err("Doughnut rings are too narrow to preview");
        }
        Ok(radial)
    }
    pub(super) fn name(&self) -> &'static str {
        if self.hole.is_some() {
            "Doughnut chart"
        } else {
            "Pie chart"
        }
    }
    fn placement(&self) -> (f32, f32, f32) {
        // Match the original viewer's percentage-based centre and radius. Its
        // pie layout applies the radius to half the shortest canvas dimension.
        let (mut cx, mut cy) = (0.5, 0.55);
        let mut radius: f32 = if self.has_labels { 78. } else { 82. };
        match self.legend.map(|l| l.position) {
            Some(LegendPosition::Left) => {
                cx = 0.62;
                radius = 82.;
            }
            Some(LegendPosition::Right | LegendPosition::TopRight) if self.hole.is_some() => {
                if self.offsets.iter().flatten().any(|v| *v > 0.) {
                    cx = 0.45;
                    cy = 0.55;
                    radius = 76.;
                } else {
                    cx = 0.39;
                    cy = 0.54;
                    radius = 87.;
                }
            }
            Some(LegendPosition::Right | LegendPosition::TopRight) => {
                cx = 0.38;
                radius = 82.;
            }
            Some(LegendPosition::Top) => {
                cy = 0.6;
                radius -= 4.;
            }
            Some(LegendPosition::Bottom) => {
                cy = 0.45;
                radius -= 4.;
            }
            None => (),
        }
        (cx, cy, radius)
    }
    fn ring_spacing(&self, radius: f32) -> (f32, f32) {
        let first = (radius * f32::from(self.hole.unwrap_or(0)) / 100.).round();
        let rings = self.series.len();
        let thickness = (radius - first - (rings - 1) as f32) / rings as f32;
        (first, thickness)
    }
    pub(super) fn slices(&self, w: f32, h: f32) -> Vec<Slice> {
        let (cx, cy, radius) = self.placement();
        let scale = w.min(h) / 200.;
        let (first, thickness) = self.ring_spacing(radius);
        let mut out = Vec::new();
        for (j, s) in self.series.iter().enumerate() {
            let inner = (first + j as f32 * (thickness + 1.)).round();
            let outer = (inner + thickness).round();
            let sum: f64 = s.points.iter().flatten().map(|v| v.max(0.)).sum();
            let nonnegative = s.points.iter().filter(|v| v.unwrap_or(0.) >= 0.).count();
            let mut angle = f32::from(self.start).to_radians() - TAU / 4.;
            for (i, value) in s.points.iter().enumerate() {
                let v = value.unwrap_or(0.);
                if v < 0. || (v == 0. && sum > 0.) {
                    continue;
                }
                let sweep = TAU
                    * if sum > 0. {
                        (v / sum) as f32
                    } else {
                        1. / nonnegative as f32
                    };
                let mid = angle + sweep * 0.5;
                let offset = self.offsets[j][i];
                out.push(Slice {
                    center: (cx * w + mid.cos() * offset, cy * h + mid.sin() * offset),
                    inner: inner * scale,
                    outer: outer * scale,
                    start: angle,
                    sweep,
                    color: s.point_colors.get(&i).copied().unwrap_or(s.color),
                });
                angle += sweep;
            }
        }
        out
    }
    pub(super) fn view(&self, outer: Div, index: usize, w: f32, h: f32, zoom: f32) -> Div {
        let slices = self.slices(w, h);
        let mut frame = div()
            .id(("ordinary.slide.chart", index))
            .relative()
            .size_full()
            .role(Role::Group)
            .aria_label(format!(
                "{}, {} series and {} categories",
                self.name(),
                self.series.len(),
                self.categories.len()
            ))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        for slice in &slices {
                            let mut path = PathBuilder::fill();
                            let point_at = |r: f32, a: f32| {
                                point(
                                    bounds.origin.x + px((slice.center.0 + r * a.cos()) * zoom),
                                    bounds.origin.y + px((slice.center.1 + r * a.sin()) * zoom),
                                )
                            };
                            let n = (slice.sweep * (slice.outer * zoom).sqrt())
                                .ceil()
                                .clamp(2., 512.) as usize;
                            path.move_to(point_at(slice.outer, slice.start));
                            for k in 1..=n {
                                path.line_to(point_at(
                                    slice.outer,
                                    slice.start + slice.sweep * k as f32 / n as f32,
                                ));
                            }
                            if slice.inner > 0. {
                                for k in (0..=n).rev() {
                                    path.line_to(point_at(
                                        slice.inner,
                                        slice.start + slice.sweep * k as f32 / n as f32,
                                    ));
                                }
                            } else {
                                path.line_to(point_at(0., 0.));
                            }
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, rgb(slice.color));
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        if !self.title.is_empty() {
            frame = frame.child(
                div()
                    .absolute()
                    .w_full()
                    .text_center()
                    .text_size(px((h * 0.0575).clamp(7., 18.) * zoom))
                    .text_color(rgb(0x222222))
                    .child(self.title.clone()),
            );
        }
        if let Some(legend) = self.legend {
            let s = &self.series[0];
            frame = legend.draw(
                frame,
                w,
                h,
                zoom,
                !self.title.is_empty(),
                self.categories.iter().enumerate().map(|(i, c)| {
                    (
                        c.as_str(),
                        s.point_colors.get(&i).copied().unwrap_or(s.color),
                    )
                }),
            );
        }
        outer.child(frame)
    }
}
