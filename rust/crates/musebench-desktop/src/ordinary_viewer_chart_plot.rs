use super::{Chart, Kind, Legend, LegendPosition, Plot};
use gpui_kit::*;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub(super) struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Segment {
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub color: u32,
    pub weight: f32,
}
#[derive(Debug)]
pub(super) enum Mark {
    Bar(Box2, u32),
    Area([(f32, f32); 4], u32),
    Dot(f32, f32, u32, f32),
    Line(Segment),
}
struct Label {
    x: f32,
    y: f32,
    w: f32,
    text: String,
    size: f32,
    center: bool,
}
#[cfg(test)]
mod legend_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn authored_legend_positions_keep_series_in_order() {
        for (xml, position) in [
            ("", LegendPosition::Right),
            ("<legendPos val='l'/>", LegendPosition::Left),
            ("<legendPos val='tr'/>", LegendPosition::TopRight),
            ("<legendPos val='t'/>", LegendPosition::Top),
            ("<legendPos val='b'/>", LegendPosition::Bottom),
        ] {
            let xml = format!(
                "<legend xmlns='http://schemas.openxmlformats.org/{}'>{xml}<overlay val='1'/></legend>",
                super::super::C
            );
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let legend = Legend::read(doc.root_element());
            assert_eq!(legend.position, position);
            assert!(legend.overlay);
            let first = legend.entry_box(0, 4, 800., 450., true);
            let last = legend.entry_box(3, 4, 800., 450., true);
            if matches!(position, LegendPosition::Top | LegendPosition::Bottom) {
                assert_eq!(first.y, last.y);
                assert!(first.x + first.w <= last.x);
            } else {
                assert_eq!(first.x, last.x);
                assert!(first.y + first.h <= last.y);
            }
            assert!(last.x + last.w <= 800.01 && last.y + last.h <= 450.01);
        }
    }
}
impl Legend {
    fn entry_box(self, index: usize, count: usize, w: f32, h: f32, has_title: bool) -> Box2 {
        let title_space = if has_title { h * 0.10 } else { 0. };
        let count = count as f32;
        let idx = index as f32;
        if matches!(self.position, LegendPosition::Top | LegendPosition::Bottom) {
            let cell = w / count;
            let y = if self.position == LegendPosition::Top {
                title_space
            } else {
                h * 0.91
            };
            return Box2 {
                x: idx * cell,
                y,
                w: cell,
                h: h * 0.09,
            };
        }
        let row = (h * 0.075).clamp(9., 22.).min((h - title_space) / count);
        let top = if self.position == LegendPosition::TopRight {
            title_space
        } else {
            title_space + (h - title_space - count * row) / 2.
        };
        Box2 {
            x: if self.position == LegendPosition::Left {
                0.
            } else {
                w * 0.78
            },
            y: top + idx * row,
            w: w * 0.22,
            h: row,
        }
    }
}
impl Plot {
    fn ticks(&self) -> Vec<f64> {
        if let Some(step) = self.major_unit {
            let n = ((self.max - self.min) / step + 1e-9).floor() as usize;
            return (0..=n.min(64))
                .map(|i| self.min + i as f64 * step)
                .collect();
        }
        (0..=4)
            .map(|i| self.min + (self.max - self.min) * f64::from(i) / 4.)
            .collect()
    }
    fn unit(&self, v: f64) -> f32 {
        let n = ((v - self.min) / (self.max - self.min)).clamp(0., 1.) as f32;
        if self.value_reversed { 1. - n } else { n }
    }
    fn chart_area(&self, w: f32, h: f32) -> Box2 {
        let mut area = Box2 { x: 0., y: 0., w, h };
        if let Some(legend) = self.legend.filter(|l| !l.overlay) {
            match legend.position {
                LegendPosition::Left => {
                    area.x = w * 0.22;
                    area.w -= area.x;
                }
                LegendPosition::Right | LegendPosition::TopRight => area.w -= w * 0.22,
                LegendPosition::Top => {
                    area.y = h * 0.09;
                    area.h -= area.y;
                }
                LegendPosition::Bottom => area.h -= h * 0.08,
            }
        }
        area
    }
    fn plot_box(&self, w: f32, h: f32) -> Box2 {
        let area = self.chart_area(w, h);
        let left = if self.kind == Kind::Bars && self.category_labels {
            w * 0.2
        } else if self.value_labels {
            w * 0.12
        } else {
            w * 0.04
        };
        let top = if self.title.is_empty() {
            h * 0.09
        } else {
            h * 0.17
        };
        let bottom = h * 0.16;
        Box2 {
            x: area.x + left,
            y: area.y + top,
            w: (area.w - left - w * 0.05).max(1.),
            h: (area.h - top - bottom).max(1.),
        }
    }
    fn cat(&self, i: usize) -> f32 {
        let n = if self.kind == Kind::Area && self.categories.len() > 1 {
            i as f32 / (self.categories.len() - 1) as f32
        } else {
            (i as f32 + 0.5) / self.categories.len() as f32
        };
        if self.category_reversed { 1. - n } else { n }
    }
    pub(super) fn marks(&self, w: f32, h: f32) -> Vec<Mark> {
        let plot = self.plot_box(w, h);
        let to_y = |v: f64| plot.y + plot.h * (1. - self.unit(v));
        let to_x = |v: f64| plot.x + plot.w * self.unit(v);
        let mut out = Vec::new();
        if self.grid {
            for value in self.ticks() {
                let t = self.unit(value);
                let (a, b) = if self.kind == Kind::Bars {
                    let x = plot.x + plot.w * t;
                    ((x, plot.y), (x, plot.y + plot.h))
                } else {
                    let y = plot.y + plot.h * (1. - t);
                    ((plot.x, y), (plot.x + plot.w, y))
                };
                out.push(Mark::Line(Segment {
                    a,
                    b,
                    color: 0xb0b0b0,
                    weight: 0.75,
                }));
            }
        }
        let (a, b) = if self.kind == Kind::Bars {
            ((to_x(0.), plot.y), (to_x(0.), plot.y + plot.h))
        } else {
            ((plot.x, to_y(0.)), (plot.x + plot.w, to_y(0.)))
        };
        out.push(Mark::Line(Segment {
            a,
            b,
            color: 0x888888,
            weight: 1.,
        }));
        let count = self.categories.len();
        let band = if self.kind == Kind::Bars {
            plot.h
        } else {
            plot.w
        } / count as f32;
        if self.kind == Kind::Stock {
            let index = self.series.len() - 3;
            let tick = (band * 0.29).min(14.);
            for i in 0..count {
                let Some(high) = self.series[index].points[i] else { continue; };
                let Some(low) = self.series[index+1].points[i] else { continue; };
                if high < self.min || low > self.max { continue; }
                let x = plot.x + self.cat(i) * plot.w;
                let color = self.series[index].color;
                out.push(Mark::Line(Segment {
                    a:(x,to_y(high)), b:(x,to_y(low)), color, weight:1.5,
                }));
                for (slot, side) in [(0, -1.), (index + 2, 1.)] {
                    if slot == 0 && index == 0 { continue; }
                    if let Some(price) = self.series[slot].points[i].filter(|v| (self.min..=self.max).contains(v)) {
                        let y = to_y(price);
                        out.push(Mark::Line(Segment {
                            a:(x,y), b:(x + tick * side,y),
                            color:self.series[slot].color, weight:2.,
                        }));
                    }
                }
            }
            return out;
        }
        let groups = if self.stacked {
            1.
        } else {
            match self.kind {
                Kind::ColumnLine(n) => n as f32,
                _ => self.series.len() as f32,
            }
        };
        let bar = band / (groups + self.gap / 100.);
        let span = bar * groups;
        let mut positive = vec![0.; count];
        let mut negative = vec![0.; count];
        for (s, series) in self.series.iter().enumerate() {
            let mut last = None;
            let mut last_base = 0.;
            let mut fills = Vec::new();
            let series_start = out.len();
            for (i, entry) in series.points.iter().enumerate() {
                let Some(value) =
                    entry.or((self.zero_gaps || self.percent_totals.is_some()).then_some(0.))
                else {
                    if !self.join_gaps {
                        last = None;
                    }
                    continue;
                };
                let color = series.point_colors.get(&i).copied().unwrap_or(series.color);
                let coordinate = self.cat(i);
                let value = if let Some(totals) = &self.percent_totals {
                    if totals[i] > 0. {
                        (value.max(0.) / totals[i] * 1_000_000.).round() / 1_000_000.
                    } else {
                        0.
                    }
                } else {
                    value
                };
                let start = if self.stacked {
                    let sums = if value >= 0. {
                        &mut positive
                    } else {
                        &mut negative
                    };
                    let start = sums[i];
                    sums[i] += value;
                    start
                } else {
                    0.
                };
                let end = start + value;
                if matches!(self.kind, Kind::Line | Kind::Area)
                    || matches!(self.kind, Kind::ColumnLine(n) if s >= n) {
                    let value = end;
                    let x = plot.x + coordinate * plot.w;
                    if let Some((prev_x, prev_value)) = last {
                        if self.kind == Kind::Area {
                            // Split at axis limits and where the top and baseline cross.
                            // Each remaining strip can be clipped without changing its slope.
                            let mut cuts = vec![0., 1.];
                            for (a, b, level) in [
                                (prev_value, value, self.min),
                                (prev_value, value, self.max),
                                (last_base, start, self.min),
                                (last_base, start, self.max),
                                (prev_value - last_base, value - start, 0.),
                            ] {
                                if a != b {
                                    let t = (level - a) / (b - a);
                                    if t > 0. && t < 1. {
                                        cuts.push(t);
                                    }
                                }
                            }
                            cuts.sort_by(f64::total_cmp);
                            cuts.dedup();
                            let point = |t: f64, a: f64, b: f64| {
                                (prev_x + (x - prev_x) * t as f32, to_y(a + (b - a) * t))
                            };
                            for pair in cuts.windows(2) {
                                let [a, b] = [pair[0], pair[1]];
                                fills.push(Mark::Area(
                                    [
                                        point(a, prev_value, value),
                                        point(b, prev_value, value),
                                        point(b, last_base, start),
                                        point(a, last_base, start),
                                    ],
                                    series.color,
                                ));
                            }
                        }
                        // Intersect the segment in value space. Clamping its
                        // endpoints alone would fabricate lines on a plot edge.
                        if series.line_width > 0.
                            && value.min(prev_value) <= self.max
                            && value.max(prev_value) >= self.min
                        {
                            let interpolate = |v: f64| {
                                if value == prev_value {
                                    0.
                                } else {
                                    ((v - prev_value) / (value - prev_value)) as f32
                                }
                            };
                            let start = prev_value.clamp(self.min, self.max);
                            let end = value.clamp(self.min, self.max);
                            let a = if start == prev_value {
                                prev_x
                            } else {
                                prev_x + (x - prev_x) * interpolate(start)
                            };
                            let b = if end == value {
                                x
                            } else {
                                prev_x + (x - prev_x) * interpolate(end)
                            };
                            out.push(Mark::Line(Segment {
                                a: (a, to_y(start)),
                                b: (b, to_y(end)),
                                color: series.color,
                                weight: series.line_width,
                            }));
                        }
                    }
                    if series.marker && (self.min..=self.max).contains(&value) {
                        out.push(Mark::Dot(x, to_y(value), color, series.marker_size));
                    }
                    last = Some((x, value));
                    last_base = start;
                    continue;
                }
                let offset = if self.stacked { 0. } else { s as f32 * bar } - span / 2.;
                let rect = if self.kind == Kind::Bars {
                    let x = to_x(start);
                    let next = to_x(end);
                    Box2 {
                        x: x.min(next),
                        y: plot.y + (1. - coordinate) * plot.h + offset,
                        w: (x - next).abs(),
                        h: bar,
                    }
                } else {
                    let y = to_y(start);
                    let next = to_y(end);
                    Box2 {
                        x: plot.x + coordinate * plot.w + offset,
                        y: y.min(next),
                        w: bar,
                        h: (y - next).abs(),
                    }
                };
                if rect.w > 0. && rect.h > 0. {
                    out.push(Mark::Bar(rect, color));
                }
            }
            out.splice(series_start..series_start, fills);
        }
        out
    }
    fn labels(&self, w: f32, h: f32) -> Vec<Label> {
        let plot = self.plot_box(w, h);
        let left = self.chart_area(w, h).x;
        let font = (h * 0.05).clamp(6., 16.);
        let mut labels = vec![];
        if !self.title.is_empty() {
            labels.push(Label {
                x: 0.,
                y: 1.,
                w,
                text: self.title.clone(),
                size: font * 1.15,
                center: true,
            });
        }
        if self.value_labels {
            for v in self.ticks() {
                let t = self.unit(v);
                let (x, y, width, center) = if self.kind == Kind::Bars {
                    (plot.x + plot.w * t - 26., plot.y + plot.h + 2., 52., true)
                } else {
                    (
                        left,
                        plot.y + plot.h * (1. - t) - font / 2.,
                        plot.x - left - 3.,
                        true,
                    )
                };
                let text = if let Some(format) = &self.axis_format {
                    format.display(v)
                } else if v.abs() > 1e7 || (v != 0. && v.abs() < 0.001) {
                    format!("{v:.2e}")
                } else {
                    format!("{v:.3}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .into()
                };
                labels.push(Label {
                    x,
                    y,
                    w: width,
                    text,
                    size: font * 0.8,
                    center,
                });
            }
        }
        if self.category_labels {
            let n = self.categories.len();
            let stride = if self.kind == Kind::Bars {
                (n as f32 * font * 1.2 / plot.h).ceil() as usize
            } else {
                (n as f32 * font * 3. / plot.w).ceil() as usize
            }
            .max(1);
            for i in (0..n).step_by(stride) {
                let c = self.cat(i);
                let tw = plot.w / n as f32 * stride as f32;
                let (x, y, width, center) = if self.kind == Kind::Bars {
                    (
                        left,
                        plot.y + (1. - c) * plot.h - font / 2.,
                        plot.x - left - 3.,
                        false,
                    )
                } else {
                    (
                        plot.x + c * plot.w - tw / 2.,
                        plot.y + plot.h + 2.,
                        tw,
                        true,
                    )
                };
                labels.push(Label {
                    x,
                    y,
                    w: width,
                    text: self.categories[i].clone(),
                    size: font * 0.85,
                    center,
                });
            }
        }
        labels
    }
}
impl Chart {
    pub(in super::super) fn view(
        &self,
        outer: Div,
        index: usize,
        w: f32,
        h: f32,
        zoom: f32,
    ) -> Div {
        let p = match self {
            Chart::Unsupported(reason) => {
                return outer
                    .border_1()
                    .border_color(rgb(0xbbbbbb))
                    .p_2()
                    .text_color(rgb(0x343434))
                    .bg(rgb(0xffffff))
                    .child(
                        div()
                            .id(("ordinary.slide.chart", index))
                            .role(Role::Group)
                            .aria_label(*reason)
                            .child(*reason),
                    );
            }
            Chart::Radial(p) => return p.view(outer, index, w, h, zoom),
            Chart::Scatter(p) => return p.view(outer, index, w, h, zoom),
            Chart::Radar(p) => return p.view(outer, index, w, h, zoom),
            Chart::Plot(p) => p,
        };
        let chart_name = match p.kind {
            Kind::Bars => "Bar",
            Kind::Columns => "Column",
            Kind::ColumnLine(_) => "Column and line",
            Kind::Stock => "Stock",
            Kind::Line => "Line",
            Kind::Area => "Area",
        };
        let mut frame = div()
            .id(("ordinary.slide.chart", index))
            .relative()
            .size_full()
            .role(Role::Group)
            .aria_label(format!(
                "{chart_name} chart, {} series and {} categories",
                p.series.len(),
                p.categories.len()
            ));
        let visible = Arc::new(p.marks(w, h));
        let picture = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let project = |(x, y): (f32, f32)| {
                    point(
                        bounds.origin.x + px(x * zoom),
                        bounds.origin.y + px(y * zoom),
                    )
                };
                for mark in visible.iter() {
                    match mark {
                        Mark::Area(points, color) => {
                            let mut path = PathBuilder::fill();
                            path.move_to(project(points[0]));
                            for &p in &points[1..] {
                                path.line_to(project(p));
                            }
                            path.close();
                            if let Ok(path) = path.build() {
                                window.paint_path(path, rgb(*color));
                            }
                        }
                        Mark::Line(l) => {
                            let mut line = PathBuilder::stroke(px(l.weight * zoom));
                            line.move_to(project(l.a));
                            line.line_to(project(l.b));
                            if let Ok(line) = line.build() {
                                window.paint_path(line, rgb(l.color));
                            }
                        }
                        Mark::Bar(r, c) => window.paint_quad(fill(
                            Bounds::new(project((r.x, r.y)), size(px(r.w * zoom), px(r.h * zoom))),
                            rgb(*c),
                        )),
                        Mark::Dot(x, y, c, diameter) => window.paint_quad(quad(
                            Bounds::new(
                                project((*x - diameter / 2., *y - diameter / 2.)),
                                size(px(diameter * zoom), px(diameter * zoom)),
                            ),
                            px(diameter * zoom / 2.),
                            rgb(*c),
                            px(0.),
                            rgb(*c),
                            BorderStyle::Solid,
                        )),
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        frame = frame.child(picture);
        for l in p.labels(w, h) {
            let mut label = div()
                .absolute()
                .left(px(l.x * zoom))
                .top(px(l.y * zoom))
                .w(px(l.w.max(1.) * zoom))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(rgb(0x222222))
                .text_size(px(l.size * zoom))
                .line_height(px(l.size * 1.15 * zoom))
                .child(l.text);
            if l.center {
                label = label.text_center();
            }
            frame = frame.child(label);
        }
        if let Some(legend) = p.legend {
            frame = legend.draw(
                frame,
                w,
                h,
                zoom,
                !p.title.is_empty(),
                p.series.iter().map(|s| (s.name.as_str(), s.color)),
            );
        }
        outer.child(frame)
    }
}

impl Legend {
    pub(super) fn draw<'a>(
        self,
        mut frame: Stateful<Div>,
        w: f32,
        h: f32,
        zoom: f32,
        has_title: bool,
        entries: impl ExactSizeIterator<Item = (&'a str, u32)>,
    ) -> Stateful<Div> {
        let count = entries.len();
        for (i, (name, color)) in entries.enumerate() {
            let cell = self.entry_box(i, count, w, h, has_title);
            frame = frame.child(
                div()
                    .absolute()
                    .flex()
                    .items_center()
                    .left(px((cell.x + 3.) * zoom))
                    .top(px(cell.y * zoom))
                    .w(px((cell.w - 4.).max(1.) * zoom))
                    .h(px(cell.h * zoom))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(9. * zoom))
                            .h(px(6. * zoom))
                            .bg(rgb(color)),
                    )
                    .child(
                        div()
                            .ml(px(3. * zoom))
                            .text_size(px((h * 0.045).clamp(6., 14.) * zoom))
                            .whitespace_nowrap()
                            .text_color(rgb(0x222222))
                            .child(name.to_owned()),
                    ),
            );
        }
        frame
    }
}
