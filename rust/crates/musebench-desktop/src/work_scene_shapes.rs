//! Shared bounded in-memory rasterizer for supported saved shape scenes.
use resvg::tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};
use serde_json::Value;

/// CSS short and long hex forms put alpha last. Other saved color syntaxes
/// continue through the full scene renderer.
fn rgba(css: &str) -> Option<[u8; 4]> {
    if css.eq_ignore_ascii_case("transparent") {
        return Some([0; 4]);
    }
    let hex = css.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digits = match hex.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut channels = [0, 0, 0, 255];
    for (i, channel) in channels.iter_mut().take(hex.len() / digits).enumerate() {
        let value = u8::from_str_radix(&hex[i * digits..(i + 1) * digits], 16).ok()?;
        *channel = if digits == 1 { value * 17 } else { value };
    }
    Some(channels)
}

fn color([r, g, b, a]: [u8; 4], opacity: f64) -> Color {
    Color::from_rgba8(r, g, b, (f64::from(a) * opacity).round() as u8)
}

// CSS composites the border and line over the background before applying
// the layer's opacity. Flatten these solid colors without a full-size scratch bitmap.
fn over(top: [u8; 4], bottom: [u8; 4]) -> [u8; 4] {
    let a = u32::from(top[3]) * 255;
    let b = u32::from(bottom[3]) * (255 - u32::from(top[3]));
    let total = a + b;
    if total == 0 {
        return [0; 4];
    }
    let mut out = [0, 0, 0, ((total + 127) / 255) as u8];
    for i in 0..3 {
        out[i] = ((a * u32::from(top[i]) + b * u32::from(bottom[i]) + total / 2) / total) as u8;
    }
    out
}

pub(crate) fn render(
    board: &Value,
    current: &(impl Fn() -> bool + Sync),
    viewport: Option<musebench_core::work::slide_presenter::Viewport>,
) -> Option<Result<Vec<u8>, String>> {
    let (w, h) = (board["width"].as_f64()?, board["height"].as_f64()?);
    if !(1. ..=16384.).contains(&w) || !(1. ..=16384.).contains(&h) {
        return None;
    }
    let nodes = board["nodes"].as_array()?;
    if nodes
        .iter()
        .any(|n| n["hidden"] != true && n["type"] != "shape")
    {
        return None;
    }
    let (width, height) = if let Some(viewport) = viewport {
        viewport.fit(w, h).ok()?
    } else {
        let scale = (960. / w).min(640. / h).min(1.);
        (
            (w * scale).round().max(1.) as u32,
            (h * scale).round().max(1.) as u32,
        )
    };
    let mut frame = Pixmap::new(width, height)?;
    frame.fill(color(rgba(board["background"].as_str()?)?, 1.));
    for node in nodes.iter().filter(|n| n["hidden"] != true) {
        if !current() {
            return Some(Err("The selected scene changed.".into()));
        }
        let rect = Rect::from_xywh(
            node["x"].as_f64()? as f32,
            node["y"].as_f64()? as f32,
            node["width"].as_f64()? as f32,
            node["height"].as_f64()? as f32,
        )?;
        let style = &node["style"];
        let fill = rgba(style["fill"].as_str().unwrap_or("#7554e8"))?;
        let opacity = node["opacity"].as_f64().unwrap_or(1.);
        let stroke_width = style["strokeWidth"]
            .as_f64()
            .filter(|n| *n > 0.)
            .map(|v| v as f32);
        let transform = Transform::from_rotate_at(
            node["rotation"].as_f64().unwrap_or(0.) as f32,
            rect.x() + rect.width() / 2.,
            rect.y() + rect.height() / 2.,
        )
        .post_scale(
            frame.width() as f32 / w as f32,
            frame.height() as f32 / h as f32,
        );
        if !node["curve"].is_null() {
            use resvg::tiny_skia::Stroke;
            let pts = musebench_core::work::scene::curves::points(&node["curve"])?;
            let at = |(x,y): (f64,f64)| (rect.x()+x as f32*rect.width(), rect.y()+y as f32*rect.height());
            let mut path = PathBuilder::new();
            let (x,y) = at(pts[0]);
            path.move_to(x,y);
            for p in pts[1..].chunks_exact(3) {
                let (a,b) = at(p[0]); let (c,d) = at(p[1]); let (e,f) = at(p[2]);
                path.cubic_to(a,b,c,d,e,f);
            }
            let path = path.finish()?;
            let ink = rgba(style["stroke"].as_str().or_else(|| style["fill"].as_str()).unwrap_or("#7554e8"))?;
            let mut paint = Paint::default();
            paint.anti_alias = true;
            paint.set_color(color(ink, opacity));
            let stroke = Stroke { width: stroke_width.unwrap_or(2.), ..Stroke::default() };
            frame.stroke_path(&path, &paint, &stroke, transform, None);
            continue;
        }
        if node["shape"] == "line" && matches!(style["strokeDash"].as_str(), Some("dash" | "dot" | "dashDot")) {
            let pattern: &[f32] = match style["strokeDash"].as_str() {
                Some("dash") => &[4., 3.],
                Some("dot") => &[1., 3.],
                _ => &[4., 3., 1., 3.],
            };
            let ink = rgba(style["stroke"].as_str().unwrap_or_else(|| style["fill"].as_str().unwrap_or("#7554e8")))?;
            let unit = style["strokeWidth"].as_f64().unwrap_or(2.) as f32;
            if unit > 0. {
                let mut paint = Paint::default();
                paint.anti_alias = true;
                paint.set_color(color(ink, opacity));
                let mut pos = 0.;
                let mut i = 0;
                while pos < rect.width() && i < 8192 {
                    let next = (pos + pattern[i % pattern.len()] * unit).min(rect.width());
                    if next <= pos { break; }
                    if i % 2 == 0 {
                        let dash = Rect::from_xywh(rect.x() + pos, rect.y() + rect.height() / 2. - unit / 2., next - pos, unit)?;
                        frame.fill_rect(dash, &paint, transform, None);
                    }
                    pos = next;
                    i += 1;
                }
                if pos < rect.width() {
                    let tail = Rect::from_xywh(rect.x() + pos, rect.y() + rect.height() / 2. - unit / 2., rect.width() - pos, unit)?;
                    frame.fill_rect(tail, &paint, transform, None);
                }
            }
            continue;
        }
        // Preset paths share their geometry with the SVG renderer. Composite the
        // complete shape as a group so fill/stroke overlap receives opacity once.
        if matches!(node["shape"].as_str(), Some("diamond" | "hexagon" | "octagon" | "roundRect")) {
            use musebench_core::work::scene::presets::{contour, Segment};
            use resvg::tiny_skia::{PixmapPaint, Stroke};
            let segments = contour(node["shape"].as_str()?, rect.width(), rect.height())?;
            let mut builder = PathBuilder::new();
            let point = |x: f32, y: f32| (rect.x() + x * rect.width(), rect.y() + y * rect.height());
            for segment in segments {
                match segment {
                    Segment::Move(x, y) => { let (x, y) = point(x, y); builder.move_to(x, y); }
                    Segment::Line(x, y) => { let (x, y) = point(x, y); builder.line_to(x, y); }
                    Segment::Cubic(a, b, c) => {
                        let (x1, y1) = point(a.0, a.1);
                        let (x2, y2) = point(b.0, b.1);
                        let (x3, y3) = point(c.0, c.1);
                        builder.cubic_to(x1, y1, x2, y2, x3, y3);
                    }
                    Segment::Close => builder.close(),
                }
            }
            let path = builder.finish()?;
            let stroke = style["stroke"].as_str().filter(|s| !s.is_empty());
            let stroke_size = style["strokeWidth"].as_f64().unwrap_or(1.) as f32;
            let draw = |target: &mut Pixmap, alpha: f64| -> Option<()> {
                let mut paint = Paint::default();
                paint.anti_alias = true;
                paint.set_color(color(fill, alpha));
                target.fill_path(&path, &paint, FillRule::Winding, transform, None);
                if let Some(ink) = stroke.filter(|_| stroke_size > 0.) {
                    paint.set_color(color(rgba(ink)?, alpha));
                    let settings = Stroke { width: stroke_size, ..Stroke::default() };
                    target.stroke_path(&path, &paint, &settings, transform, None);
                }
                Some(())
            };
            if opacity == 1. || stroke.is_none() || stroke_size == 0. || fill[3] == 0 {
                draw(&mut frame, opacity)?;
            } else if opacity > 0. {
                let mut layer = Pixmap::new(width, height)?;
                draw(&mut layer, 1.)?;
                let group = PixmapPaint { opacity: opacity as f32, ..PixmapPaint::default() };
                frame.draw_pixmap(0, 0, layer.as_ref(), &group, Transform::identity(), None);
            }
            continue;
        }
        let contour = |builder: &mut PathBuilder, bounds: Rect| {
            if node["shape"] == "ellipse" {
                builder.push_oval(bounds);
            } else {
                builder.push_rect(bounds);
            }
        };
        let mut draw = |bounds: Rect, hole: Option<Rect>, channels| -> Option<()> {
            let mut path = PathBuilder::new();
            contour(&mut path, bounds);
            if let Some(hole) = hole {
                contour(&mut path, hole);
            }
            let mut paint = Paint::default();
            paint.set_color(color(channels, opacity));
            frame.fill_path(&path.finish()?, &paint, FillRule::EvenOdd, transform, None);
            Some(())
        };
        let mut content = rect;
        let mut ink = fill;
        if let Some(stroke) = style["stroke"].as_str().filter(|s| !s.is_empty()) {
            let inset = stroke_width.unwrap_or(1.);
            // Border-box dimensions smaller than the border itself require CSS layout.
            content = Rect::from_xywh(
                rect.x() + inset,
                rect.y() + inset,
                rect.width() - 2. * inset,
                rect.height() - 2. * inset,
            )?;
            ink = rgba(stroke)?;
            draw(rect, Some(content), over(ink, fill))?;
        }
        // The original line is a clipped child with a half-height top margin.
        // A stored fill still paints the surrounding box.
        let mut line = None;
        if node["shape"] == "line" && over(ink, fill) != fill {
            let offset = rect.height() / 2.;
            let height = stroke_width.unwrap_or(2.).min(content.height() - offset);
            if height > 0. {
                line = Some(Rect::from_xywh(
                    content.x(),
                    content.y() + offset,
                    content.width(),
                    height,
                )?);
            }
        }
        draw(content, line, fill)?;
        if let Some(line) = line {
            draw(line, None, over(ink, fill))?;
        }
    }
    if !current() {
        return Some(Err("The selected scene changed.".into()));
    }
    Some(frame.encode_png().map_err(|e| e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn raster(shape: &str, style: Value, opacity: f64) -> Pixmap {
        let board = json!({
            "width": 100, "height": 100, "background": "transparent",
            "nodes": [{ "type": "shape", "shape": shape, "x": 20, "y": 20,
                "width": 60, "height": 60, "opacity": opacity, "style": style }]
        });
        let png = render(&board, &|| true, None).expect("supported scene").expect("PNG encoding");
        Pixmap::decode_png(&png).expect("valid PNG")
    }

    #[::core::prelude::v1::test]
    fn cubic_scene_raster_preserves_curve_and_transparent_interior() {
        let board = json!({"width":100,"height":100,"background":"transparent","nodes":[{
            "type":"shape","shape":"line","x":20,"y":20,"width":60,"height":60,"opacity":1,
            "curve":[[0,1],[0,0],[1,0],[1,1]],"style":{"fill":"transparent","stroke":"#ff0000","strokeWidth":3}
        }]});
        let png = render(&board, &|| true, None).unwrap().unwrap();
        let image = Pixmap::decode_png(&png).unwrap();
        assert!(image.pixel(50,35).unwrap().alpha() > 0);
        assert_eq!(image.pixel(50,60).unwrap().alpha(), 0);
    }

    #[test]
    fn presets_cut_corners_and_fill_center() {
        for shape in ["diamond", "hexagon", "octagon", "roundRect"] {
            let image = raster(shape, json!({"fill": "#ff0000"}), 1.);
            assert_eq!(image.pixel(20, 20).unwrap().alpha(), 0, "{shape} corner");
            assert_eq!(image.pixel(50, 50).unwrap().alpha(), 255, "{shape} center");
        }
    }

    #[test]
    fn preset_stroke_and_fill_share_layer_opacity() {
        let image = raster("diamond", json!({"fill": "#0000ff", "stroke": "#ff0000", "strokeWidth": 8}), 0.5);
        let center = image.pixel(50, 50).unwrap();
        assert!((127..=128).contains(&center.alpha()));
        assert_eq!(center.red(), 0);
        assert!((127..=128).contains(&center.blue()));
        // This pixel lies inside both the fill and the centered stroke.
        let edge = image.pixel(50, 22).unwrap();
        assert!((127..=128).contains(&edge.alpha()));
        assert!((127..=128).contains(&edge.red()));
        assert_eq!(edge.blue(), 0);
        assert_eq!(image.pixel(20, 20).unwrap().alpha(), 0);
    }
}
