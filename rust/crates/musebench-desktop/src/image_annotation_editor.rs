use musebench_core::code_protocol::{
    CodeDraftSaveParamsImagesItemAnnotationMarksItem as Mark,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV0 as Comment,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV0Kind as CommentKind,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV1 as Drawing,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV1Kind as DrawingKind,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem as Point,
};

const MAX_MARKS: usize = 40;
const MAX_POINTS: usize = 500;
const MAX_TOTAL_POINTS: usize = 4000;
const MAX_HISTORY: usize = 80;

pub use musebench_platform::image_media::preview_dimensions;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ImageBounds {
    pub fn normalize(self, x: f32, y: f32, clamp: bool) -> Option<Point> {
        if ![self.x, self.y, self.width, self.height, x, y]
            .iter()
            .all(|v| v.is_finite())
            || self.width <= 0.0
            || self.height <= 0.0
        {
            return None;
        }
        let nx = (x - self.x) / self.width;
        let ny = (y - self.y) / self.height;
        if !clamp && (!(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny)) {
            return None;
        }
        Some(Point {
            x: nx.clamp(0.0, 1.0) as f64,
            y: ny.clamp(0.0, 1.0) as f64,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Comment,
    Pen,
    Arrow,
    Rectangle,
}

pub struct Editor {
    pub instance: u64,
    pub keyboard_cursor: Point,
    pub keyboard_drawing: bool,
    pub keyboard_notice: Option<&'static str>,
    pub marks: Vec<Mark>,
    pub selected: Option<usize>,
    pub tool: Tool,
    pub color: String,
    pub pending: Option<Drawing>,
    undo: Vec<Vec<Mark>>,
    redo: Vec<Vec<Mark>>,
}

impl Editor {
    pub fn new(marks: Vec<Mark>) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            instance: NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .expect("annotation editor identity exhausted"),
            keyboard_cursor: Point { x: 0.5, y: 0.5 },
            keyboard_drawing: false,
            keyboard_notice: None,
            marks,
            selected: None,
            tool: Tool::Comment,
            color: "#ef4444".into(),
            pending: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    fn checkpoint(&mut self) {
        if self.undo.len() == MAX_HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(self.marks.clone());
        self.redo.clear();
    }

    pub fn add_comment(&mut self, point: Point, text: &str) -> bool {
        let text = text.trim();
        if self.marks.len() >= MAX_MARKS
            || text.is_empty()
            || text.encode_utf16().count() > 1000
            || text.contains('\0')
        {
            return false;
        }
        self.checkpoint();
        self.marks.push(Mark::V0(Comment {
            kind: CommentKind::Comment,
            x: point.x,
            y: point.y,
            text: text.into(),
        }));
        self.selected = Some(self.marks.len() - 1);
        true
    }

    pub fn update_comment(&mut self, text: &str) -> bool {
        let Some(index) = self.selected else { return false; };
        let text = text.trim();
        if text.is_empty() || text.encode_utf16().count() > 1000 || text.contains('\0')
            || !matches!(self.marks.get(index), Some(Mark::V0(mark)) if mark.text != text) {
            return false;
        }
        self.checkpoint();
        if let Mark::V0(comment) = &mut self.marks[index] { comment.text = text.to_owned(); }
        true
    }

    pub fn start_drawing(&mut self, point: Point) -> bool {
        if self.marks.len() >= MAX_MARKS || self.pending.is_some()
            || self.used_points().saturating_add(2) > MAX_TOTAL_POINTS {
            return false;
        }
        let kind = match self.tool {
            Tool::Pen => DrawingKind::Pen,
            Tool::Arrow => DrawingKind::Arrow,
            Tool::Rectangle => DrawingKind::Rect,
            _ => return false,
        };
        self.pending = Some(Drawing {
            kind,
            color: self.color.clone(),
            points: vec![point.clone(), point],
        });
        true
    }

    pub fn move_drawing(&mut self, point: Point) {
        let remaining = MAX_TOTAL_POINTS.saturating_sub(self.used_points());
        let Some(drawing) = &mut self.pending else {
            return;
        };
        if matches!(drawing.kind, DrawingKind::Pen)
            && drawing.points.len() < MAX_POINTS && drawing.points.len() < remaining {
            drawing.points.push(point);
        } else if let Some(last) = drawing.points.last_mut() {
            *last = point;
        }
    }

    pub fn move_keyboard_cursor(&mut self, dx: f64, dy: f64) {
        self.keyboard_notice = None;
        self.keyboard_cursor.x = (self.keyboard_cursor.x + dx).clamp(0.0, 1.0);
        self.keyboard_cursor.y = (self.keyboard_cursor.y + dy).clamp(0.0, 1.0);
        if self.keyboard_drawing {
            self.move_drawing(self.keyboard_cursor.clone());
        }
    }

    pub fn toggle_keyboard_drawing(&mut self) -> bool {
        self.keyboard_notice = None;
        if self.keyboard_drawing {
            if self.pending.as_ref().is_none_or(|drawing| !self.has_drawing_budget(drawing)) {
                self.keyboard_notice = Some("Drawing limit reached. Cancel the unfinished drawing or remove existing marks.");
                return false;
            }
            let moved = self.pending.as_ref().is_some_and(|drawing| {
                drawing.points.first().is_some_and(|first| drawing.points.iter().skip(1)
                    .any(|point| point.x != first.x || point.y != first.y))
            });
            if !moved {
                self.keyboard_notice = Some("Move the cursor before finishing the drawing.");
                return false;
            }
            return self.finish_drawing();
        }
        if self.start_drawing(self.keyboard_cursor.clone()) {
            self.keyboard_drawing = true;
            true
        } else {
            self.keyboard_notice = Some("A drawing could not start. Finish the current stroke or remove an existing mark.");
            false
        }
    }

    pub fn cancel_drawing(&mut self) {
        self.pending = None;
        self.keyboard_drawing = false;
        self.keyboard_notice = None;
    }

    fn used_points(&self) -> usize {
        self.marks.iter().map(|mark| match mark {
            Mark::V1(d) => d.points.len(),
            _ => 0,
        }).sum()
    }

    fn has_drawing_budget(&self, drawing: &Drawing) -> bool {
        self.marks.len() < MAX_MARKS
            && self.used_points().saturating_add(drawing.points.len()) <= MAX_TOTAL_POINTS
    }

    pub fn finish_drawing(&mut self) -> bool {
        self.keyboard_drawing = false;
        let Some(drawing) = self.pending.take() else {
            return false;
        };
        if !self.has_drawing_budget(&drawing) {
            return false;
        }
        self.checkpoint();
        self.marks.push(Mark::V1(drawing));
        self.selected = Some(self.marks.len() - 1);
        true
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(index) = self.selected.filter(|index| *index < self.marks.len()) else {
            return false;
        };
        self.checkpoint();
        self.marks.remove(index);
        self.selected = None;
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.marks, previous));
        self.selected = None;
        self.cancel_drawing();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.marks, next));
        self.selected = None;
        self.cancel_drawing();
        true
    }
}

/// Select the nearest visible mark in display pixels, never selecting by an
/// attachment-provided identity or by the image's letterbox.
pub fn hit_test(marks: &[Mark], bounds: ImageBounds, x: f32, y: f32) -> Option<usize> {
    if bounds.normalize(x, y, false).is_none() {
        return None;
    }
    let project = |p: &Point| {
        (
            bounds.x + p.x as f32 * bounds.width,
            bounds.y + p.y as f32 * bounds.height,
        )
    };
    let distance = |a: (f32, f32), b: (f32, f32)| {
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let length = dx * dx + dy * dy;
        let t = if length == 0.0 {
            0.0
        } else {
            (((x - a.0) * dx + (y - a.1) * dy) / length).clamp(0.0, 1.0)
        };
        ((x - a.0 - t * dx).powi(2) + (y - a.1 - t * dy).powi(2)).sqrt()
    };
    marks.iter().enumerate().rev().find_map(|(i, mark)| {
        let near = match mark {
            Mark::V0(c) => {
                distance(
                    (
                        bounds.x + c.x as f32 * bounds.width,
                        bounds.y + c.y as f32 * bounds.height,
                    ),
                    (
                        bounds.x + c.x as f32 * bounds.width,
                        bounds.y + c.y as f32 * bounds.height,
                    ),
                ) <= 10.0
            }
            Mark::V1(d) if matches!(d.kind, DrawingKind::Rect) && d.points.len() >= 2 => {
                let a = project(&d.points[0]);
                let b = project(&d.points[d.points.len() - 1]);
                let c = (a.0, b.1);
                let e = (b.0, a.1);
                [(a, c), (c, b), (b, e), (e, a)]
                    .into_iter()
                    .any(|(a, b)| distance(a, b) <= 7.0)
            }
            Mark::V1(d) => d
                .points
                .windows(2)
                .any(|p| distance(project(&p[0]), project(&p[1])) <= 7.0),
        };
        near.then_some(i)
    })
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

pub fn paint_marks(
    window: &mut gpui_kit::Window,
    bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
    marks: &[Mark],
    pending: Option<&Drawing>,
    selected: Option<usize>,
) {
    use gpui_kit::{point, px, rgb, PathBuilder};
    let project = |p: &Point| {
        point(
            bounds.origin.x + bounds.size.width * p.x as f32,
            bounds.origin.y + bounds.size.height * p.y as f32,
        )
    };
    let mut paint = |points: Vec<Point>, color: u32, closed: bool| {
        if points.len() < 2 {
            return;
        }
        let mut path = PathBuilder::stroke(px(2.));
        path.move_to(project(&points[0]));
        for p in &points[1..] {
            path.line_to(project(p));
        }
        if closed {
            path.line_to(project(&points[0]));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, rgb(color));
        }
    };
    let width = f32::from(bounds.size.width).max(1.0);
    let height = f32::from(bounds.size.height).max(1.0);
    let mut comment_number = 0usize;
    for (index, mark) in marks.iter().enumerate() {
        match mark {
            Mark::V0(c) => {
                comment_number += 1;
                let dx = 7.0 / width as f64;
                let dy = 7.0 / height as f64;
                let x = c.x;
                let y = c.y;
                paint(
                    vec![
                        Point {
                            x: x - dx,
                            y: y - dy,
                        },
                        Point {
                            x: x + dx,
                            y: y - dy,
                        },
                        Point {
                            x: x + dx,
                            y: y + dy,
                        },
                        Point {
                            x: x - dx,
                            y: y + dy,
                        },
                    ],
                    0x2563eb,
                    true,
                );
                for row in -6..=6 {
                    let row_y = y + row as f64 / height as f64;
                    paint(
                        vec![
                            Point {
                                x: x - dx,
                                y: row_y,
                            },
                            Point {
                                x: x + dx,
                                y: row_y,
                            },
                        ],
                        0x2563eb,
                        false,
                    );
                }
                let label = comment_number.to_string();
                let unit = if label.len() == 1 { 1.5 } else { 1.0 };
                let left = -((label.len() as f64 * 4.0 - 1.0) * unit) / 2.0;
                for (i, digit) in label.bytes().enumerate() {
                    for (row, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
                        for col in 0..3 {
                            if bits & (1 << (2 - col)) != 0 {
                                let px = left + (i as f64 * 4.0 + col as f64) * unit;
                                let py = (row as f64 - 2.0) * unit;
                                paint(
                                    vec![
                                        Point {
                                            x: x + px / width as f64,
                                            y: y + py / height as f64,
                                        },
                                        Point {
                                            x: x + (px + unit * 0.6) / width as f64,
                                            y: y + py / height as f64,
                                        },
                                    ],
                                    0xffffff,
                                    false,
                                );
                            }
                        }
                    }
                }
            }
            Mark::V1(d) => paint_drawing(&mut paint, d, selected == Some(index), width, height),
        }
    }
    if let Some(d) = pending {
        paint_drawing(&mut paint, d, false, width, height);
    }
}
fn paint_drawing(
    paint: &mut impl FnMut(Vec<Point>, u32, bool),
    d: &Drawing,
    selected: bool,
    width: f32,
    height: f32,
) {
    if d.points.len() < 2 {
        return;
    }
    let color = if selected {
        0xffffff
    } else {
        match d.color.as_str() {
            "#3b82f6" => 0x3b82f6,
            "#eab308" => 0xeab308,
            _ => 0xef4444,
        }
    };
    if matches!(d.kind, DrawingKind::Rect) {
        let a = &d.points[0];
        let b = &d.points[d.points.len() - 1];
        paint(
            vec![
                a.clone(),
                Point { x: a.x, y: b.y },
                b.clone(),
                Point { x: b.x, y: a.y },
            ],
            color,
            true,
        );
    } else {
        paint(d.points.clone(), color, false);
        if matches!(d.kind, DrawingKind::Arrow) {
            let a = &d.points[0];
            let b = &d.points[d.points.len() - 1];
            let angle = ((b.y - a.y) * height as f64).atan2((b.x - a.x) * width as f64);
            for side in [-0.5_f64, 0.5] {
                paint(
                    vec![
                        b.clone(),
                        Point {
                            x: b.x - 10.0 * (angle + side).cos() / width as f64,
                            y: b.y - 10.0 * (angle + side).sin() / height as f64,
                        },
                    ],
                    color,
                    false,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn preview_header_rejects_oversized_or_invalid_images_before_decode() {
        // Both have CRC-checked PNG headers; the oversized fixture is not decoded.
        let small = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 96, 96, 96,
            248, 15, 0, 1, 4, 1, 0, 95, 229, 195, 75, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        let oversized = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 15, 161, 0, 0, 15,
            160, 8, 6, 0, 0, 0, 1, 189, 136, 60, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 96, 96,
            96, 248, 15, 0, 1, 4, 1, 0, 95, 229, 195, 75, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
            130,
        ];
        assert_eq!(
            preview_dimensions(&small, image::ImageFormat::Png),
            Some((1, 1))
        );
        assert_eq!(
            preview_dimensions(&oversized, image::ImageFormat::Png),
            None
        );
        assert_eq!(
            preview_dimensions(b"invalid", image::ImageFormat::Png),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn pointer_coordinates_are_relative_to_the_actual_image_and_drag_is_clamped() {
        let image = ImageBounds {
            x: 100.,
            y: 50.,
            width: 200.,
            height: 100.,
        };
        assert!(image.normalize(99., 75., false).is_none());
        let center = image.normalize(200., 100., false).unwrap();
        assert_eq!((center.x, center.y), (0.5, 0.5));
        let outside = image.normalize(350., 0., true).unwrap();
        assert_eq!((outside.x, outside.y), (1., 0.));
    }

    #[::core::prelude::v1::test]
    fn selection_uses_painted_image_coordinates() {
        let bounds = ImageBounds {
            x: 100.0,
            y: 50.0,
            width: 200.0,
            height: 100.0,
        };
        let mark = Mark::V0(Comment {
            kind: CommentKind::Comment,
            x: 0.25,
            y: 0.75,
            text: "note".into(),
        });
        assert_eq!(hit_test(&[mark.clone()], bounds, 150.0, 125.0), Some(0));
        assert_eq!(hit_test(&[mark], bounds, 250.0, 75.0), None);
    }

    #[::core::prelude::v1::test]
    fn pen_stroke_is_retained_at_total_point_limit() {
        let point = Point { x: 0.25, y: 0.75 };
        let marks = (0..8).map(|_| Mark::V1(Drawing {
            kind: DrawingKind::Pen,
            color: "#ef4444".into(),
            points: vec![point.clone(); 499],
        })).collect();
        let mut editor = Editor::new(marks);
        editor.tool = Tool::Pen;
        assert!(editor.start_drawing(point.clone()));
        for i in 0..20 {
            editor.move_drawing(Point { x: i as f64 / 20.0, y: 0.5 });
        }
        assert!(editor.finish_drawing());
        assert_eq!(editor.used_points(), MAX_TOTAL_POINTS);
        assert!(!editor.start_drawing(point));
    }

    #[::core::prelude::v1::test]
    fn undo_redo_and_delete_preserve_prior_marks() {
        let point = Point { x: 0.25, y: 0.75 };
        let mut editor = Editor::new(vec![]);
        assert!(editor.add_comment(point.clone(), "note"));
        editor.tool = Tool::Arrow;
        assert!(editor.start_drawing(point.clone()));
        editor.move_drawing(Point { x: 0.9, y: 0.1 });
        assert!(editor.finish_drawing());
        assert!(editor.delete_selected());
        assert_eq!(editor.marks.len(), 1);
        assert!(editor.undo());
        assert_eq!(editor.marks.len(), 2);
        assert!(editor.redo());
        assert_eq!(editor.marks.len(), 1);
    }
}
