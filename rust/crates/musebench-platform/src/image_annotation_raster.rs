use musebench_core::code_protocol::{
    CodeDraftSaveParamsImagesItemAnnotationMarksItem as Mark,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV1Kind as DrawingKind,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem as Point,
};
const MAX_MARKS: usize = 40;
const MAX_POINTS: usize = 500;
const MAX_TOTAL_POINTS: usize = 4000;

/// Encode the displayed, orientation-corrected GPUI BGRA frame with the marks.
/// Refuse oversized decoded frames before allocating another image buffer.
pub fn composite_png(
    width: u32,
    height: u32,
    bgra: &[u8],
    marks: &[Mark],
) -> Result<Vec<u8>, &'static str> {
    use image::ImageEncoder;
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or("Image dimensions exceed the annotation limit.")?;
    if width == 0
        || height == 0
        || pixels > 16_000_000
        || bgra.len() != pixels * 4
        || marks.len() > MAX_MARKS
    {
        return Err("Image dimensions or annotations exceed the limit.");
    }
    let mut rgba = bgra.to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let point = |p: &Point| -> Result<(f32, f32), &'static str> {
        if !p.x.is_finite()
            || !p.y.is_finite()
            || !(0.0..=1.0).contains(&p.x)
            || !(0.0..=1.0).contains(&p.y)
        {
            return Err("Invalid annotation position.");
        }
        Ok((
            p.x as f32 * (width - 1) as f32,
            p.y as f32 * (height - 1) as f32,
        ))
    };
    let mut total = 0usize;
    let mut drawing_steps = 0usize;
    let mut comment_number = 0usize;
    for mark in marks {
        match mark {
            Mark::V0(comment) => {
                let (x, y) = point(&Point {
                    x: comment.x,
                    y: comment.y,
                })?;
                if comment.text.trim().is_empty()
                    || comment.text.encode_utf16().count() > 1000
                    || comment.text.contains('\0')
                {
                    return Err("Invalid image comment.");
                }
                comment_number += 1;
                let radius = (width.min(height) as f32 / 45.0).clamp(9.0, 32.0) as i32;
                paint_dot(
                    &mut rgba,
                    width,
                    height,
                    x as i32,
                    y as i32,
                    radius,
                    [37, 99, 235, 255],
                );
                paint_number(
                    &mut rgba,
                    width,
                    height,
                    x as i32,
                    y as i32,
                    radius,
                    comment_number,
                );
            }
            Mark::V1(drawing) => {
                let color = match drawing.color.as_str() {
                    "#ef4444" => [239, 68, 68, 255],
                    "#3b82f6" => [59, 130, 246, 255],
                    "#eab308" => [234, 179, 8, 255],
                    _ => return Err("Unsupported annotation color."),
                };
                if drawing.points.len() < 2
                    || drawing.points.len() > MAX_POINTS
                    || (!matches!(drawing.kind, DrawingKind::Pen) && drawing.points.len() != 2)
                {
                    return Err("Invalid annotation drawing.");
                }
                total += drawing.points.len();
                if total > MAX_TOTAL_POINTS {
                    return Err("Too many annotation points.");
                }
                let points = drawing
                    .points
                    .iter()
                    .map(point)
                    .collect::<Result<Vec<_>, _>>()?;
                let radius = ((width.min(height) as f32 / 400.0).round() as i32).clamp(1, 6);
                let path_steps: usize = points
                    .windows(2)
                    .map(|pair| {
                        (pair[1].0 - pair[0].0)
                            .abs()
                            .max((pair[1].1 - pair[0].1).abs())
                            .ceil() as usize
                    })
                    .sum();
                let multiplier = if matches!(drawing.kind, DrawingKind::Rect) {
                    4
                } else {
                    1
                };
                drawing_steps = drawing_steps.saturating_add(path_steps.saturating_mul(multiplier));
                if drawing_steps > 250_000 {
                    return Err("Image drawing is too complex to encode.");
                }
                if matches!(drawing.kind, DrawingKind::Rect) {
                    let a = points[0];
                    let b = points[1];
                    let c = (a.0, b.1);
                    let d = (b.0, a.1);
                    for (a, b) in [(a, c), (c, b), (b, d), (d, a)] {
                        paint_line(&mut rgba, width, height, a, b, radius, color);
                    }
                } else {
                    for pair in points.windows(2) {
                        paint_line(&mut rgba, width, height, pair[0], pair[1], radius, color);
                    }
                    if matches!(drawing.kind, DrawingKind::Arrow) {
                        let a = points[0];
                        let b = points[1];
                        let angle = (b.1 - a.1).atan2(b.0 - a.0);
                        let length = (radius * 8) as f32;
                        for side in [-0.5_f32, 0.5] {
                            let tip = (
                                b.0 - length * (angle + side).cos(),
                                b.1 - length * (angle + side).sin(),
                            );
                            paint_line(&mut rgba, width, height, b, tip, radius, color);
                        }
                    }
                }
            }
        }
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|_| "Could not encode annotated image.")?;
    if png.len() > 8 * 1024 * 1024 {
        return Err("Annotated image exceeds the 8 MB limit.");
    }
    Ok(png)
}

const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];
fn paint_number(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    radius: i32,
    number: usize,
) {
    let label = number.to_string();
    let scale = (radius / if label.len() == 1 { 5 } else { 7 }).max(1);
    let left = x - ((label.len() as i32 * 4 - 1) * scale) / 2;
    let top = y - 5 * scale / 2;
    for (digit_index, digit) in label.bytes().enumerate() {
        for (row, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            paint_dot(
                                rgba,
                                width,
                                height,
                                left + digit_index as i32 * 4 * scale + col * scale + dx,
                                top + row as i32 * scale + dy,
                                0,
                                [255, 255, 255, 255],
                            );
                        }
                    }
                }
            }
        }
    }
}
fn paint_dot(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    radius: i32,
    color: [u8; 4],
) {
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let px = x + dx;
            let py = y + dy;
            if dx * dx + dy * dy <= radius * radius
                && px >= 0
                && py >= 0
                && px < width as i32
                && py < height as i32
            {
                let index = ((py as u32 * width + px as u32) * 4) as usize;
                rgba[index..index + 4].copy_from_slice(&color);
            }
        }
    }
}
fn paint_line(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    a: (f32, f32),
    b: (f32, f32),
    radius: i32,
    color: [u8; 4],
) {
    let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil() as usize).max(1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        paint_dot(
            rgba,
            width,
            height,
            (a.0 + (b.0 - a.0) * t).round() as i32,
            (a.1 + (b.1 - a.1) * t).round() as i32,
            radius,
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::code_protocol::{
        CodeDraftSaveParamsImagesItemAnnotationMarksItemV0 as Comment,
        CodeDraftSaveParamsImagesItemAnnotationMarksItemV0Kind as CommentKind,
        CodeDraftSaveParamsImagesItemAnnotationMarksItemV1 as Drawing,
    };
    #[test]
    fn png_contains_drawing_and_rejects_invalid_positions() {
        let drawing = Mark::V1(Drawing {
            kind: DrawingKind::Arrow,
            color: "#ef4444".into(),
            points: vec![Point { x: 0.1, y: 0.5 }, Point { x: 0.9, y: 0.5 }],
        });
        let pixels = vec![255u8; 64 * 64 * 4];
        let png = composite_png(64, 64, &pixels, &[drawing]).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_ne!(decoded.get_pixel(32, 32).0, [255, 255, 255, 255]);
        let invalid = Mark::V0(Comment {
            kind: CommentKind::Comment,
            x: 1.1,
            y: 0.5,
            text: "outside".into(),
        });
        assert!(composite_png(64, 64, &pixels, &[invalid]).is_err());
    }
}
