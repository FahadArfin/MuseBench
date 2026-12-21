//! DrawingML preset outlines, normalized to the object's unrotated box.
//! Use the short side for physical corner radii even on wide banners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    Cubic((f32, f32), (f32, f32), (f32, f32)),
    Close,
}

pub fn is_preset(name: &str) -> bool {
    matches!(name, "diamond" | "hexagon" | "octagon" | "roundRect")
}

pub fn contour(name: &str, width: f32, height: f32) -> Option<Vec<Segment>> {
    use Segment::*;
    if !(width.is_finite() && height.is_finite() && width > 0. && height > 0.) {
        return None;
    }
    let short = width.min(height);
    Some(match name {
        "diamond" => vec![
            Move(0.5, 0.),
            Line(1., 0.5),
            Line(0.5, 1.),
            Line(0., 0.5),
            Close,
        ],
        "hexagon" => {
            let x = 0.28868 * (short / width);
            vec![
                Move(x, 0.),
                Line(1. - x, 0.),
                Line(1., 0.5),
                Line(1. - x, 1.),
                Line(x, 1.),
                Line(0., 0.5),
                Close,
            ]
        }
        "octagon" => {
            let x = 0.29289 * (short / width);
            let y = 0.29289 * (short / height);
            vec![
                Move(x, 0.),
                Line(1. - x, 0.),
                Line(1., y),
                Line(1., 1. - y),
                Line(1. - x, 1.),
                Line(x, 1.),
                Line(0., 1. - y),
                Line(0., y),
                Close,
            ]
        }
        "roundRect" => {
            let x = 0.16667 * (short / width);
            let y = 0.16667 * (short / height);
            // Distance of the cubic control from the bounding corner.
            let u = x * (1. - 0.55228475);
            let v = y * (1. - 0.55228475);
            vec![
                Move(x, 0.),
                Line(1. - x, 0.),
                Cubic((1. - u, 0.), (1., v), (1., y)),
                Line(1., 1. - y),
                Cubic((1., 1. - v), (1. - u, 1.), (1. - x, 1.)),
                Line(x, 1.),
                Cubic((u, 1.), (0., 1. - v), (0., 1. - y)),
                Line(0., y),
                Cubic((0., v), (u, 0.), (x, 0.)),
                Close,
            ]
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{contour, Segment::*};
    #[test]
    fn normalized_shapes_close_and_keep_short_axis_radius() {
        for (key, count) in [
            ("diamond", 5),
            ("hexagon", 7),
            ("octagon", 9),
            ("roundRect", 10),
        ] {
            let path = contour(key, 300., 60.).unwrap();
            assert_eq!(path.len(), count);
            assert_eq!(path.last(), Some(&Close));
            assert!(contour(key, 0., 60.).is_none());
        }
        let path = contour("roundRect", 300., 60.).unwrap();
        let (Move(x, _), Cubic(_, _, (_, y))) = (path[0], path[2]) else {
            panic!()
        };
        assert!((x * 300. - y * 60.).abs() < 0.001);
        assert!(contour("unknown", 1., 1.).is_none());
    }
}
