//! Work line nodes have no attached endpoints or custom paths. Preserve
//! connector routes as an ordered group of independently editable strokes.
use super::*;

type Point = (f64, f64);
type Edge = (Point, Point);

fn midpoint(a: Point, b: Point) -> Point {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

fn handles(preset: Node<'_, '_>, defaults_used: &mut bool) -> [f64; 3] {
    let mut values = [0.5; 3];
    let Some(list) = child(preset, A, "avLst") else {
        return values;
    };
    for guide in super::compat::elements(list).filter(|n| is(*n, A, "gd")) {
        let slot = match guide.attribute("name") {
            Some("adj" | "adj1") => 0,
            Some("adj2") => 1,
            Some("adj3") => 2,
            _ => {
                *defaults_used = true;
                continue;
            }
        };
        let mut tokens = guide
            .attribute("fmla")
            .unwrap_or("")
            .split_ascii_whitespace();
        let value = match (tokens.next(), tokens.next(), tokens.next()) {
            (Some("val"), Some(raw), None) => raw.parse::<i32>().ok(),
            _ => None,
        };
        if let Some(value) = value {
            // PowerPoint allows a bend beyond both endpoints. Do not clamp
            // adjustments to the object's box. Check final slide space below.
            values[slot] = f64::from(value) / 100_000.;
        } else {
            *defaults_used = true;
        }
    }
    values
}

fn route(kind: &str, [x, y, x2]: [f64; 3]) -> Option<Vec<Point>> {
    let a = (0., 0.);
    let b = (1., 1.);
    Some(match kind {
        "straightConnector1" | "line" => vec![a, b],
        "lineInv" => vec![(0., 1.), (1., 0.)],
        "bentConnector2" | "curvedConnector2" => vec![a, (1., 0.), b],
        "bentConnector3" | "curvedConnector3" => vec![a, (x, 0.), (x, 1.), b],
        "bentConnector4" | "curvedConnector4" => vec![a, (x, 0.), (x, y), (1., y), b],
        "bentConnector5" | "curvedConnector5" => vec![a, (x, 0.), (x, y), (x2, y), (x2, 1.), b],
        _ => return None,
    })
}

#[path = "ordinary_startup_work_pptx_strokes.rs"]
mod strokes;

fn length((a, b): Edge) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn wings(tip: Point, other: Point, end: Node<'_, '_>, thickness: f64) -> [Edge; 2] {
    let span = length((tip, other));
    let dx = (other.0 - tip.0) / span;
    let dy = (other.1 - tip.1) / span;
    let size = |attr| match end.attribute(attr) {
        Some("sm") => 2.,
        Some("lg") => 5.,
        _ => 3.,
    };
    let back = (size("len") * thickness.max(1.)).min(span * 0.7);
    let side = (size("w") * thickness.max(1.) * 0.5).min(span * 0.5);
    [-side, side].map(|offset| {
        (
            tip,
            (
                tip.0 + back * dx - offset * dy,
                tip.1 + back * dy + offset * dx,
            ),
        )
    })
}

// Work's line model has no filled connector decorations. Preserve the static
// outline as bounded editable strokes, with the end point at the original tip.
fn closed_decoration(tip: Point, other: Point, end: Node<'_, '_>, thickness: f64, oval: bool) -> Vec<Edge> {
    let span = length((tip, other));
    let dx = (other.0 - tip.0) / span;
    let dy = (other.1 - tip.1) / span;
    let size = |attr| match end.attribute(attr) { Some("sm") => 2., Some("lg") => 5., _ => 3. };
    let depth = (size("len") * thickness.max(1.) * 2.).min(span * 0.7);
    let side = (size("w") * thickness.max(1.) * 0.5).min(span * 0.5);
    let point = |along: f64, across: f64| (tip.0 + along * dx - across * dy, tip.1 + along * dy + across * dx);
    let points = if oval {
        (0..12).map(|i| {
            let theta = std::f64::consts::TAU * f64::from(i) / 12.;
            point(depth * (1. - theta.cos()) * 0.5, side * theta.sin())
        }).collect::<Vec<_>>()
    } else {
        vec![tip, point(depth * 0.5, side), point(depth, 0.), point(depth * 0.5, -side)]
    };
    (0..points.len()).map(|i| (points[i], points[(i + 1) % points.len()])).collect()
}

// Work supports rotated filled ellipses and rectangles. A rotated square is
// an exact diamond only when its two diagonals are equal; other diamonds
// retain the explicit outline approximation below.
fn filled_decoration(tip: Point, other: Point, end: Node<'_, '_>, thickness: f64, oval: bool) -> Option<(&'static str, f64, f64, f64, f64, f64)> {
    let span = length((tip, other));
    if !span.is_finite() || span < 1e-6 { return None; }
    let dx = (other.0 - tip.0) / span;
    let dy = (other.1 - tip.1) / span;
    let size = |attr| match end.attribute(attr) { Some("sm") => 2., Some("lg") => 5., _ => 3. };
    let depth = (size("len") * thickness.max(1.) * 2.).min(span * 0.7);
    let cross = (size("w") * thickness.max(1.)).min(span);
    let (shape, width, height, offset) = if oval {
        ("ellipse", depth, cross, 0.)
    } else {
        if (depth-cross).abs() > depth.max(cross) * 1e-9 { return None; }
        let side = depth / std::f64::consts::SQRT_2;
        ("rect", side, side, 45.)
    };
    let center = (tip.0 + depth * 0.5 * dx, tip.1 + depth * 0.5 * dy);
    let x = center.0-width*0.5;
    let y = center.1-height*0.5;
    let rotation = dy.atan2(dx).to_degrees()+offset;
    if !(-100_000.0..=100_000.).contains(&x) || !(-100_000.0..=100_000.).contains(&y)
        || !(f64::EPSILON..=32_768.).contains(&width) || !(f64::EPSILON..=32_768.).contains(&height)
        || !rotation.is_finite() { return None; }
    Some((shape,x,y,width,height,rotation))
}

fn native_dash(line: Node<'_, '_>, edge_count: usize) -> Option<&'static str> {
    if edge_count != 1 || child(line, A, "custDash").is_some() {
        return None;
    }
    match child(line, A, "prstDash").and_then(|n| n.attribute("val")) {
        Some("dash") => Some("dash"),
        Some("dot") => Some("dot"),
        Some("dashDot") => Some("dashDot"),
        _ => None,
    }
}

impl Import<'_, '_, '_> {
    pub(super) fn connector(
        &mut self,
        shape: Node<'_, '_>,
        transform: Transform,
        template: &Template,
        room: usize,
    ) -> Result<Option<Vec<Value>>> {
        let connector = is(shape, P, "cxnSp");
        if !connector && !is(shape, P, "sp") {
            return Ok(None);
        }
        let Some(props) = child(shape, P, "spPr") else {
            return Ok(None);
        };
        let preset = child(props, A, "prstGeom");
        let custom = child(props, A, "custGeom").and_then(custom_cubic);
        let kind = preset.and_then(|n| n.attribute("prst")).unwrap_or("");
        if !connector && custom.is_none()
            && !matches!(kind, "line" | "lineInv" | "straightConnector1")
            && !kind.starts_with("bentConnector")
            && !kind.starts_with("curvedConnector")
        {
            return Ok(None);
        }
        if child(props, A, "blipFill").is_some()
            || child(shape, P, "txBody").is_some_and(|body| {
                super::compat::descendants(body)
                    .any(|n| is(n, A, "t") && n.text().is_some_and(|s| !s.is_empty()))
            })
        {
            // Retain the existing picture/text conversion for mixed objects.
            self.warn("Connectors with text or pictures kept as editable content");
            return Ok(None);
        }
        let mut defaults_used = false;
        let adjustments = preset.map_or([0.5; 3], |n| handles(n, &mut defaults_used));
        let default_line = connector && kind.is_empty() && child(props, A, "custGeom").is_none();
        let path = custom.clone().or_else(|| route(
            if default_line { "straightConnector1" } else { kind },
            adjustments,
        ));
        let Some(path) = path else {
            self.warn("Unsupported connector paths omitted");
            return Ok(Some(Vec::new()));
        };
        if defaults_used {
            self.warn("Unsupported bend adjustments replaced with defaults");
        }
        let Ok(Some(raw)) = geometry(shape, template.defaults(shape).0) else {
            self.warn("Connectors with missing or invalid endpoints omitted");
            return Ok(Some(Vec::new()));
        };
        let mapped: Vec<_> = path
            .into_iter()
            .map(|p| transform.path_point(raw, p))
            .collect();
        let curve = if custom.is_some() {
            Some(mapped.clone())
        } else if kind.starts_with("curvedConnector") {
            Some(strokes::cubic_points(&mapped))
        } else { None };
        let mapped = if let Some(points) = &curve {
            strokes::flatten_curve(points)
        } else { mapped };
        let mut edges: Vec<_> = mapped
            .windows(2)
            .map(|p| (p[0], p[1]))
            .filter(|edge| length(*edge) >= 1e-6)
            .collect();
        if edges.is_empty() {
            self.warn("Zero-length connectors omitted");
            return Ok(Some(Vec::new()));
        }
        let line = child(props, A, "ln");
        let reference = child(shape, P, "style").and_then(|n| child(n, A, "lnRef"));
        let (mut stroke, alpha) = template.palette.paint(line, reference);
        if reference.is_none()
            && line.is_some_and(|n| {
                !["noFill", "solidFill", "gradFill", "pattFill"]
                    .iter()
                    .any(|name| child(n, A, name).is_some())
            })
        {
            self.warn("Connector outlines without a color use a default dark stroke");
            stroke = "#172033".into();
        }
        let thickness = line
            .and_then(|n| number(n, "w"))
            .map(|v| v / EMU)
            .unwrap_or(if stroke == "transparent" { 0. } else { 1. });
        let thickness = (thickness * transform.stroke_scale()).clamp(0., 1000.);
        if let Some(curve) = &curve {
            // Keep decorated and dashed routes on the bounded stroke fallback.
            let plain = line.is_none_or(|n| {
                strokes::pattern(n).is_some_and(|p| p.is_empty())
                    && ["headEnd", "tailEnd"].iter().all(|key|
                        child(n, A, key).is_none_or(|end| matches!(end.attribute("type"), None | Some("none"))))
            });
            let hidden = transform.hidden || super::compat::elements(shape)
                .filter_map(|p| child(p, P, "cNvPr")).any(|n| yes(n, "hidden"));
            if plain {
                if let Some(mut node) = curve_node(curve, self.nodes + 1, &stroke, thickness, alpha, hidden) {
                    if let Some(group) = transform.group {
                        node["groupId"] = format!("office-group-{group}").into();
                    }
                    return Ok(Some(vec![node]));
                }
            }
            self.warn("Curved connectors approximated by grouped straight segments");
        }
        // Keep supported straight strokes as one editable line. Complex routes and
        // custom patterns retain the bounded segment conversion below.
        let native_dash = line.and_then(|ln| native_dash(ln, edges.len()));
        let mut decorations = Vec::new();
        if let Some(line) = line {
            let shaft = edges.len();
            let first = edges[0];
            let last = edges[edges.len() - 1];
            for (key, (tip, other)) in [("headEnd", first), ("tailEnd", (last.1, last.0))] {
                let Some(end) = child(line, A, key) else {
                    continue;
                };
                match end.attribute("type") {
                    None | Some("none") => {}
                    Some("arrow" | "triangle" | "stealth") => {
                        self.warn("Arrowheads approximated with editable open strokes");
                        edges.extend(wings(tip, other, end, thickness));
                    }
                    Some("diamond" | "oval") => {
                        let oval = end.attribute("type") == Some("oval");
                        if let Some(decoration) = filled_decoration(tip, other, end, thickness, oval) {
                            decorations.push(decoration);
                        } else {
                            self.warn("Unsupported connector diamond or oval geometry approximated as an unfilled editable outline");
                            edges.extend(closed_decoration(tip, other, end, thickness, oval));
                        }
                    }
                    _ => self.warn("Unsupported connector end decorations omitted"),
                }
            }
            let available = room.saturating_sub(edges.len() - shaft + decorations.len());
            match if native_dash.is_some() { Some(Vec::new()) } else { strokes::pattern(line) } {
                Some(pattern) if pattern.is_empty() => {}
                Some(pattern) => {
                    if let Some(dashes) = strokes::dashed(&edges[..shaft], &pattern, thickness, available) {
                        edges.splice(..shaft, dashes);
                    } else {
                        self.warn("Dense or oversized connector dash patterns shown as solid strokes");
                    }
                }
                None => self.warn("Unsupported connector dash patterns shown as solid strokes"),
            }
        }
        if super::compat::descendants(shape)
            .any(|n| is(n, A, "stCxn") || is(n, A, "endCxn"))
        {
            self.warn(
                "Connector endpoints keep their positions but no longer follow attached shapes",
            );
        }
        if edges.len().saturating_add(decorations.len()) > room {
            self.warn("Connector strokes exceed the remaining editable layer limit and were omitted");
            return Ok(Some(Vec::new()));
        }
        let group = transform.group.or_else(|| {
            if edges.len() == 1 && decorations.is_empty() {
                return None;
            }
            self.groups += 1;
            Some(self.groups)
        });
        let hidden = transform.hidden
            || super::compat::elements(shape)
                .filter_map(|p| child(p, P, "cNvPr"))
                .any(|n| yes(n, "hidden"));
        let mut nodes = Vec::with_capacity(edges.len() + decorations.len());
        let height = (thickness * 4.).max(1.);
        for (edge_index, (a, b)) in edges.into_iter().enumerate() {
            let width = length((a, b));
            let rotation = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
            let center = midpoint(a, b);
            let x = center.0 - width * 0.5;
            let y = center.1 - height * 0.5;
            if !(-100_000.0..=100_000.).contains(&x)
                || !(-100_000.0..=100_000.).contains(&y)
                || !(f64::EPSILON..=32_768.).contains(&width)
                || !rotation.is_finite()
            {
                self.warn("Connectors outside Work geometry limits omitted");
                return Ok(Some(Vec::new()));
            }
            let mut node = json!({
                "id":format!("office-node-{}", self.nodes + nodes.len() + 1),
                "type":"shape","shape":"line","hidden":hidden,"locked":false,
                "x":x,"y":y,"width":width,"height":height,"rotation":rotation,"opacity":alpha.unwrap_or(1.),
                "style":{"fill":"transparent","stroke":stroke,"strokeWidth":thickness}
            });
            if edge_index == 0 {
                if let Some(dash) = native_dash {
                    node["style"]["strokeDash"] = dash.into();
                }
            }
            if let Some(group) = group {
                node["groupId"] = format!("office-group-{group}").into();
            }
            nodes.push(node);
        }
        for (shape, x, y, width, height, rotation) in decorations {
            let mut node = json!({
                "id":format!("office-node-{}", self.nodes + nodes.len() + 1),
                "type":"shape","shape":shape,"hidden":hidden,"locked":false,
                "x":x,"y":y,"width":width,"height":height,"rotation":rotation,"opacity":alpha.unwrap_or(1.),
                "style":{"fill":stroke,"stroke":"transparent","strokeWidth":0}
            });
            if let Some(group) = group { node["groupId"] = format!("office-group-{group}").into(); }
            nodes.push(node);
        }
        Ok(Some(nodes))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn connector_closed_decorations_keep_tip_and_stay_within_segment() {
    let xml = roxmltree::Document::parse(r#"<a:tailEnd xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" type="diamond" len="lg" w="sm"/>"#).unwrap();
    let end = xml.root_element();
    for oval in [false, true] {
        let edges = closed_decoration((10., 20.), (20., 20.), end, 2., oval);
        assert_eq!(edges.len(), if oval { 12 } else { 4 });
        assert_eq!(edges[0].0, (10., 20.));
        assert_eq!(edges.last().unwrap().1, (10., 20.));
        assert!(edges.iter().flat_map(|(a,b)| [a,b]).all(|p| (10. ..=17.).contains(&p.0)));
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn filled_connector_ends_preserve_tip_and_only_use_exact_supported_shapes() {
    let xml = roxmltree::Document::parse(r#"<a:tailEnd xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" type="oval" len="lg" w="sm"/>"#).unwrap();
    let end = xml.root_element();
    let (shape,x,y,w,h,rotation)=filled_decoration((10.,20.),(20.,20.),end,2.,true).unwrap();
    assert_eq!(shape,"ellipse");
    assert!((x-10.).abs()<1e-9 && (y+h/2.-20.).abs()<1e-9);
    assert!((w-7.).abs()<1e-9 && (h-4.).abs()<1e-9 && rotation.abs()<1e-9);
    assert!(filled_decoration((10.,20.),(20.,20.),end,2.,false).is_none());
    let square=roxmltree::Document::parse(r#"<a:tailEnd xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" type="diamond" len="sm" w="med"/>"#).unwrap();
    let (shape,_,_,w,h,rotation)=filled_decoration((0.,0.),(3./0.7,0.),square.root_element(),1.,false).unwrap();
    assert_eq!(shape,"rect"); assert!((w-h).abs()<1e-9 && (rotation-45.).abs()<1e-9);
    assert!(filled_decoration((0.,0.),(0.,0.),end,1.,true).is_none());
}


/// Accept one open DrawingML path with a move and bounded cubic segments.
/// Other custom geometries continue through the existing unsupported path.
fn custom_cubic(geom: Node<'_, '_>) -> Option<Vec<Point>> {
    let list = child(geom, A, "pathLst")?;
    let mut paths = list.children().filter(|n| n.is_element());
    let path = paths.next()?;
    if !is(path, A, "path") || paths.next().is_some() || path.attribute("fill") != Some("none")
        || matches!(path.attribute("stroke"), Some("0" | "false")) { return None; }
    let w = path.attribute("w")?.parse::<f64>().ok()?;
    let h = path.attribute("h")?.parse::<f64>().ok()?;
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. { return None; }
    let mut out = Vec::new();
    for command in path.children().filter(|n| n.is_element()) {
        let count = if out.is_empty() && is(command, A, "moveTo") { 1 }
            else if !out.is_empty() && is(command, A, "cubicBezTo") { 3 }
            else { return None; };
        let before = out.len();
        for point in command.children().filter(|n| n.is_element()) {
            if !is(point, A, "pt") || out.len() >= musebench_core::work::scene::curves::MAX_POINTS { return None; }
            let x = point.attribute("x")?.parse::<f64>().ok()? / w;
            let y = point.attribute("y")?.parse::<f64>().ok()? / h;
            if !(0. ..=1.).contains(&x) || !(0. ..=1.).contains(&y) { return None; }
            out.push((x,y));
        }
        if out.len()-before != count { return None; }
    }
    (out.len() >= 4).then_some(out)
}

fn curve_node(points: &[Point], id: usize, stroke: &str, thickness: f64, alpha: Option<f64>, hidden: bool) -> Option<Value> {
    if points.len() < 4 || points.len() > musebench_core::work::scene::curves::MAX_POINTS
        || (points.len()-1)%3 != 0 || points.iter().any(|(x,y)| !x.is_finite() || !y.is_finite()) { return None; }
    let x = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let y = points.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let w = (points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max)-x).max(1e-6);
    let h = (points.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max)-y).max(1e-6);
    if !(-100000. ..=100000.).contains(&x) || !(-100000. ..=100000.).contains(&y)
        || w > 32768. || h > 32768. { return None; }
    let normalized: Vec<_> = points.iter().map(|(px,py)| [((px-x)/w).clamp(0.,1.),((py-y)/h).clamp(0.,1.)]).collect();
    Some(json!({"id":format!("office-node-{id}"),"type":"shape","shape":"line","hidden":hidden,"locked":false,
        "x":x,"y":y,"width":w,"height":h,"rotation":0.,"opacity":alpha.unwrap_or(1.),
        "curve":normalized,"style":{"fill":"transparent","stroke":stroke,"strokeWidth":thickness}}))
}

#[cfg(test)]
mod cubic_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn editable_cubic_preserves_transformed_endpoints_and_rejects_unsupported_paths() {
        let xml = format!(r#"<a:custGeom xmlns:a="{A}"><a:pathLst><a:path w="100" h="100" fill="none"><a:moveTo><a:pt x="0" y="100"/></a:moveTo><a:cubicBezTo><a:pt x="0" y="0"/><a:pt x="100" y="0"/><a:pt x="100" y="100"/></a:cubicBezTo></a:path></a:pathLst></a:custGeom>"#);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let points = custom_cubic(doc.root_element()).unwrap();
        assert_eq!(points, vec![(0.,1.),(0.,0.),(1.,0.),(1.,1.)]);
        let transformed: Vec<_> = points.iter().map(|(x,y)| (10.+20.*x, 40.+10.*y)).collect();
        let node = curve_node(&transformed, 1, "#123456", 2., None, false).unwrap();
        assert_eq!(node["curve"], json!([[0.,1.],[0.,0.],[1.,0.],[1.,1.]]));
        assert!(curve_node(&[(0.,0.); 3], 1, "#123456", 2., None, false).is_none());
        let bad = xml.replace("cubicBezTo", "lnTo");
        assert!(custom_cubic(roxmltree::Document::parse(&bad).unwrap().root_element()).is_none());
    }
    #[::core::prelude::v1::test]
    fn curved_preset_exports_bounded_cubics_with_original_endpoints() {
        let route = [(0.,0.),(40.,0.),(40.,80.),(100.,80.)];
        let cubic = strokes::cubic_points(&route);
        assert_eq!(cubic.len(), 7);
        assert_eq!(cubic[0], route[0]);
        assert_eq!(*cubic.last().unwrap(), route[3]);
        let flat = strokes::flatten_curve(&cubic);
        assert_eq!(flat[0], route[0]);
        assert_eq!(*flat.last().unwrap(), route[3]);
        assert!(flat.len() <= 65);
    }
}

#[cfg(test)]
mod roundtrip_tests {
    use super::*;
    use std::{collections::BTreeMap, time::{Duration, Instant}};
    use musebench_core::work::document_print::source::Saved;
    #[::core::prelude::v1::test]
    fn editable_curved_connector_pptx_round_trip_preserves_cubic() {
        let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
        let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
        let slide = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:cxnSp><p:nvCxnSpPr><p:cNvPr id="2" name="Curve"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="127000" y="127000"/><a:ext cx="1270000" cy="635000"/></a:xfrm><a:prstGeom prst="curvedConnector3"><a:avLst/></a:prstGeom><a:ln w="12700"><a:solidFill><a:srgbClr val="123456"/></a:solidFill></a:ln></p:spPr></p:cxnSp></p:spTree></p:cSld></p:sld>"#;
        let parts = BTreeMap::from([
            ("ppt/presentation.xml".into(), presentation.to_vec()),
            ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()),
            ("ppt/slides/slide1.xml".into(), slide.to_vec()),
        ]);
        let budget = super::super::super::Deadline { until: Instant::now()+Duration::from_secs(15), current: &|| true };
        let draft = super::super::parse(&parts, &budget).unwrap();
        let curve = draft.data["slides"][0]["nodes"][0]["curve"].clone();
        assert_eq!(musebench_core::work::scene::curves::points(&curve).unwrap().len(), 7);
        let saved = Saved { document: json!({"title":"Curve fixture","assets":[],"data":draft.data}), assets: BTreeMap::new() };
        let output = crate::work_pptx::render(&saved, "").unwrap();
        let exported = super::super::super::archive::collect(&output, true, &budget, true).unwrap();
        let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
        assert!(xml.contains("<a:cubicBezTo>"));
        let reopened = super::super::parse(&exported, &budget).unwrap();
        let after = musebench_core::work::scene::curves::points(&reopened.data["slides"][0]["nodes"][0]["curve"]).unwrap();
        let before = musebench_core::work::scene::curves::points(&curve).unwrap();
        assert_eq!(after.len(), before.len());
        for (a,b) in after.iter().zip(before) {
            assert!((a.0-b.0).abs() < 0.0001 && (a.1-b.1).abs() < 0.0001);
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn native_connector_dashes_keep_supported_presets_and_reject_custom() {
    for dash in ["dash", "dot", "dashDot", "lgDash"] {
        let xml = format!(r#"<a:ln xmlns:a="{A}"><a:prstDash val="{dash}"/></a:ln>"#);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let expected = (dash != "lgDash").then_some(dash);
        assert_eq!(native_dash(doc.root_element(), 1), expected);
        assert_eq!(native_dash(doc.root_element(), 2), None);
    }
    let xml = format!(r#"<a:ln xmlns:a="{A}"><a:custDash><a:ds d="100000" sp="300000"/></a:custDash><a:prstDash val="dash"/></a:ln>"#);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert_eq!(native_dash(doc.root_element(), 1), None);
}
