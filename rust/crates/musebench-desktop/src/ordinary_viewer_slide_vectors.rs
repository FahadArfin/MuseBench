//! Native paths for authored Office shapes, in document pixels before view zoom.
use super::{A, P, Palette, Rect, Transform, attr_bool, child, is, number};
use gpui_kit::*;
use musebench_core::work::scene::presets::{contour, Segment};
use roxmltree::Node;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Copy, Debug)]
pub(super) struct Vertex {
    pub x: f32,
    pub y: f32,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Edge {
    Move(Vertex),
    Line(Vertex),
    Cubic(Vertex, Vertex, Vertex),
    Close,
}
pub(super) struct Shape {
    pub frame: Rect,
    pub edges: Vec<Edge>,
    pub fill: Option<u32>,
    pub stroke: Option<(u32, f32)>,
    pub name: String,
}
fn solid(n: Node<'_, '_>, palette: &Palette) -> Option<u32> {
    palette
        .solid_alpha(n)
        .map(|(color, alpha)| (color << 8) | (alpha * 255.).round() as u32)
}
impl Shape {
    pub(super) fn read(
        n: Node<'_, '_>,
        t: Transform,
        palette: &Palette,
        omissions: &mut BTreeSet<&'static str>,
    ) -> Option<Self> {
        Self::read_with_text(n, t, palette, omissions, false)
    }
    pub(super) fn read_with_text(
        n: Node<'_, '_>,
        t: Transform,
        palette: &Palette,
        omissions: &mut BTreeSet<&'static str>,
        allow_text: bool,
    ) -> Option<Self> {
        let props = child(n, P, "spPr")?;
        let geom = child(props, A, "prstGeom")?.attribute("prst")?;
        if !matches!(geom, "rect" | "ellipse" | "line" | "straightConnector1" | "diamond" | "hexagon" | "octagon" | "roundRect") {
            return None;
        }
        // GPUI's text elements currently provide unrotated editable/saved
        // text runs. Keep that projection for a shape with an actual text body.
        if !allow_text && child(n, P, "txBody").is_some_and(|b| {
            b.descendants()
                .any(|c| is(c, A, "t") && c.text().is_some_and(|s| !s.is_empty()))
        }) {
            return None;
        }
        let xfrm = child(props, A, "xfrm")?;
        let off = child(xfrm, A, "off")?;
        let ext = child(xfrm, A, "ext")?;
        let (x, y) = (number(off, "x")?, number(off, "y")?);
        let (w, h) = (number(ext, "cx")?, number(ext, "cy")?);
        let line = matches!(geom, "line" | "straightConnector1");
        if w < 0. || h < 0. || w.max(h) == 0. || (!line && w.min(h) == 0.) {
            return None;
        }
        let background = if line { None } else { solid(props, palette) };
        let stroke = child(props, A, "ln").and_then(|ln| {
            if child(ln, A, "prstDash").is_some_and(|d| d.attribute("val") != Some("solid"))
                || child(ln, A, "custDash").is_some()
            {
                omissions.insert("vector dash patterns");
            }
            if ["headEnd", "tailEnd"].into_iter().any(|k| {
                child(ln, A, k)
                    .is_some_and(|end| end.attribute("type").is_some_and(|v| v != "none"))
            }) {
                omissions.insert("connector arrowheads");
            }
            let rgba = solid(ln, palette)?;
            let width = number(ln, "w").unwrap_or(9525.) * t.sx.abs().min(t.sy.abs());
            (width > 0.).then_some((rgba, width.min(300.)))
        });
        // A style reference may supply fill or stroke via the master. Leave it
        // with the original shape renderer until those references are resolved.
        if background.is_none() && stroke.is_none() {
            return None;
        }
        if ["gradFill", "pattFill", "blipFill"]
            .into_iter()
            .any(|name| child(props, A, name).is_some())
        {
            omissions.insert("complex vector fills");
        }
        let angle = (number(xfrm, "rot").unwrap_or(0.) / 60000.).to_radians();
        let (sin, cos) = angle.sin_cos();
        let (flip_x, flip_y) = (
            if attr_bool(xfrm, "flipH") { -1. } else { 1. },
            if attr_bool(xfrm, "flipV") { -1. } else { 1. },
        );
        let project = |u: f32, v: f32| {
            let a = (u - 0.5) * w * flip_x;
            let b = (v - 0.5) * h * flip_y;
            Vertex {
                x: t.x + t.sx * (x + w / 2. + a * cos - b * sin),
                y: t.y + t.sy * (y + h / 2. + a * sin + b * cos),
            }
        };
        let mut edges = Vec::new();
        if geom == "ellipse" {
            // Four cubic segments form an affine image of the unit circle.
            let k = 0.55228475 / 2.;
            edges.push(Edge::Move(project(0.5, 0.)));
            for (a, b, c) in [
                ((0.5 + k, 0.), (1., 0.5 - k), (1., 0.5)),
                ((1., 0.5 + k), (0.5 + k, 1.), (0.5, 1.)),
                ((0.5 - k, 1.), (0., 0.5 + k), (0., 0.5)),
                ((0., 0.5 - k), (0.5 - k, 0.), (0.5, 0.)),
            ] {
                edges.push(Edge::Cubic(
                    project(a.0, a.1),
                    project(b.0, b.1),
                    project(c.0, c.1),
                ));
            }
            edges.push(Edge::Close);
        } else if matches!(geom, "diamond" | "hexagon" | "octagon" | "roundRect") {
            let preset = child(props, A, "prstGeom")?;
            if child(preset, A, "avLst").is_some_and(|list| list.children().any(|c| is(c, A, "gd"))) {
                omissions.insert("preset shape adjustments approximated");
            }
            for segment in contour(geom, w, h)? {
                edges.push(match segment {
                    Segment::Move(x, y) => Edge::Move(project(x, y)),
                    Segment::Line(x, y) => Edge::Line(project(x, y)),
                    Segment::Cubic(a, b, c) => Edge::Cubic(project(a.0, a.1), project(b.0, b.1), project(c.0, c.1)),
                    Segment::Close => Edge::Close,
                });
            }
        } else {
            edges.push(Edge::Move(project(0., 0.)));
            if !line {
                edges.push(Edge::Line(project(1., 0.)));
            }
            edges.push(Edge::Line(project(1., 1.)));
            if !line {
                edges.push(Edge::Line(project(0., 1.)));
                edges.push(Edge::Close);
            }
        }
        // Use the actual transformed corners for the clipping box, including
        // stroke and antialias margins around zero-width horizontal/vertical lines.
        let corners = [
            project(0., 0.),
            project(1., 0.),
            project(1., 1.),
            project(0., 1.),
        ];
        let pad = stroke.map_or(1., |(_, w)| w / 2. + 1.);
        let min_x = corners.iter().map(|p| p.x).fold(f32::INFINITY, f32::min) - pad;
        let min_y = corners.iter().map(|p| p.y).fold(f32::INFINITY, f32::min) - pad;
        let max_x = corners
            .iter()
            .map(|p| p.x)
            .fold(f32::NEG_INFINITY, f32::max)
            + pad;
        let max_y = corners
            .iter()
            .map(|p| p.y)
            .fold(f32::NEG_INFINITY, f32::max)
            + pad;
        let frame = Rect {
            x: min_x,
            y: min_y,
            w: max_x - min_x,
            h: max_y - min_y,
        };
        if [frame.x, frame.y, frame.w, frame.h]
            .into_iter()
            .any(|v| !v.is_finite() || v.abs() > 20000.)
        {
            return None;
        }
        let nv = child(
            n,
            P,
            if is(n, P, "cxnSp") {
                "nvCxnSpPr"
            } else {
                "nvSpPr"
            },
        );
        let name = nv
            .and_then(|v| child(v, P, "cNvPr"))
            .and_then(|p| p.attribute("descr").or_else(|| p.attribute("name")))
            .filter(|v| !v.is_empty() && v.len() < 256)
            .unwrap_or(geom);
        Some(Self {
            frame,
            edges,
            fill: background,
            stroke,
            name: name.into(),
        })
    }
    pub(super) fn view(&self, frame: Div, index: usize, zoom: f32) -> Div {
        let (origin, fill, stroke) = (self.frame, self.fill, self.stroke);
        let edges: Arc<[_]> = self.edges.clone().into();
        let canvas = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let vertex = |v: Vertex| {
                    point(
                        bounds.origin.x + px((v.x - origin.x) * zoom),
                        bounds.origin.y + px((v.y - origin.y) * zoom),
                    )
                };
                let make = |mut path: PathBuilder| {
                    for e in edges.iter() {
                        match *e {
                            Edge::Move(v) => path.move_to(vertex(v)),
                            Edge::Line(v) => path.line_to(vertex(v)),
                            Edge::Cubic(a, b, c) => {
                                path.cubic_bezier_to(vertex(c), vertex(a), vertex(b))
                            }
                            Edge::Close => path.close(),
                        }
                    }
                    path.build()
                };
                if let Some(color) = fill.filter(|c| c & 0xff != 0) {
                    if let Ok(path) = make(PathBuilder::fill()) {
                        window.paint_path(path, rgba(color));
                    }
                }
                if let Some((color, width)) = stroke.filter(|(c, _)| c & 0xff != 0) {
                    if let Ok(path) = make(PathBuilder::stroke(px(width * zoom))) {
                        window.paint_path(path, rgba(color));
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        frame.child(
            div()
                .relative()
                .size_full()
                .id(("ordinary.slide.vector", index))
                .role(Role::Group)
                .aria_label(format!("Shape {}", self.name))
                .child(canvas),
        )
    }
}

#[cfg(test)]
#[path = "ordinary_viewer_vector_original.rs"]
mod originals;
