//! Compose nested DrawingML group transforms in point space. Keep the full
//! affine map until a leaf is reached, including non-uniform scale and flips.
use super::{child, number, yes, Node, Result, A, EMU, LIMIT, P};

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Bounds {
    pub fn write(self, node: &mut serde_json::Value) {
        node["x"] = self.x.into();
        node["y"] = self.y.into();
        node["width"] = self.width.into();
        node["height"] = self.height.into();
        node["rotation"] = self.rotation.into();
    }

    // An inset changes the center. Work rotates about the new center, so
    // map the displacement in the original object's local axes first.
    pub fn inset(self, [left, top, right, bottom]: [f64; 4]) -> Option<Self> {
        let width = self.width - left - right;
        let height = self.height - top - bottom;
        let dx = (left - right) * if self.flip_x { -0.5 } else { 0.5 };
        let dy = (top - bottom) * if self.flip_y { -0.5 } else { 0.5 };
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let x = self.x + (self.width - width) * 0.5 + dx * cos - dy * sin;
        let y = self.y + (self.height - height) * 0.5 + dx * sin + dy * cos;
        Self { x, y, width, height, ..self }.checked()
    }

    pub fn checked(self) -> Option<Self> {
        let valid = (-100_000.0..=100_000.).contains(&self.x)
            && (-100_000.0..=100_000.).contains(&self.y)
            && (f64::EPSILON..=32_768.).contains(&self.width)
            && (f64::EPSILON..=32_768.).contains(&self.height)
            && (-360_000.0..=360_000.).contains(&self.rotation);
        valid.then_some(self)
    }
}

fn coordinate(n: Node<'_, '_>, key: &str) -> Option<f64> {
    // Local group coordinates can be much larger than the final slide.
    number(n, key).filter(|v| v.abs() <= 9_007_199_254_740_991.).map(|v| v / EMU)
}

fn rotation(n: Node<'_, '_>) -> Option<f64> {
    if !n.has_attribute("rot") {
        return Some(0.);
    }
    let degrees = number(n, "rot")? / 60_000.;
    (degrees.abs() <= 360_000.).then_some(degrees)
}

pub(super) fn geometry(shape: Node<'_, '_>, inherited: Option<Bounds>) -> Result<Option<Bounds>> {
    let transform =
        child(shape, P, "xfrm").or_else(|| child(shape, P, "spPr").and_then(|n| child(n, A, "xfrm")));
    from_transform(transform, inherited)
}

pub(super) fn from_transform(
    transform: Option<Node<'_, '_>>,
    inherited: Option<Bounds>,
) -> Result<Option<Bounds>> {
    let Some(t) = transform else { return Ok(inherited) };
    // A slide or layout may adjust just the offset, extent or rotation of
    // a placeholder. Resolve each missing pair against the previous layer.
    let off = child(t, A, "off");
    let ext = child(t, A, "ext");
    let (x, y) = if let Some(n) = off {
        (coordinate(n, "x").ok_or(LIMIT)?, coordinate(n, "y").ok_or(LIMIT)?)
    } else if let Some(b) = inherited {
        (b.x, b.y)
    } else {
        return Ok(None);
    };
    let (width, height) = if let Some(n) = ext {
        (
            coordinate(n, "cx").filter(|v| *v >= 0.).ok_or(LIMIT)?,
            coordinate(n, "cy").filter(|v| *v >= 0.).ok_or(LIMIT)?,
        )
    } else if let Some(b) = inherited {
        (b.width, b.height)
    } else {
        return Ok(None);
    };
    let previous = inherited.filter(|_| off.is_none() || ext.is_none());
    Ok(Some(Bounds {
        x,
        y,
        width,
        height,
        rotation: if t.has_attribute("rot") {
            rotation(t).ok_or(LIMIT)?
        } else {
            previous.map_or(0., |b| b.rotation)
        },
        flip_x: if t.has_attribute("flipH") { yes(t, "flipH") } else { previous.is_some_and(|b| b.flip_x) },
        flip_y: if t.has_attribute("flipV") { yes(t, "flipV") } else { previous.is_some_and(|b| b.flip_y) },
    }))
}

#[derive(Clone, Copy)]
struct Point(f64, f64);

impl Point {
    fn length(self) -> f64 {
        self.0.hypot(self.1)
    }
    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0, self.1 + other.1)
    }
    fn scale(self, k: f64) -> Self {
        Self(self.0 * k, self.1 * k)
    }
    fn angle(self) -> f64 {
        self.1.atan2(self.0).to_degrees()
    }
}

pub(super) struct Placement {
    pub bounds: Bounds,
    pub shear: bool,
    pub font_scale: f64,
    pub stroke_scale: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Transform {
    // The transformed local basis and origin, in slide points.
    x: Point,
    y: Point,
    origin: Point,
    mirror_x: bool,
    mirror_y: bool,
    pub hidden: bool,
    pub group: Option<usize>,
}

impl Transform {
    pub fn root() -> Self {
        Self {
            x: Point(1., 0.),
            y: Point(0., 1.),
            origin: Point(0., 0.),
            mirror_x: false,
            mirror_y: false,
            hidden: false,
            group: None,
        }
    }

    pub fn tree(tree: Node<'_, '_>) -> Self {
        Self { hidden: super::group_hidden(tree), ..Self::root() }
    }

    fn vector(self, x: f64, y: f64) -> Point {
        self.x.scale(x).add(self.y.scale(y))
    }
    fn point(self, x: f64, y: f64) -> Point {
        self.origin.add(self.vector(x, y))
    }

    pub fn descend(self, shape: Node<'_, '_>, id: usize) -> Option<Self> {
        let hidden = super::group_hidden(shape);
        let mut next = Self { hidden: self.hidden || hidden, group: Some(id), ..self };
        let Some(t) = child(shape, P, "grpSpPr").and_then(|p| child(p, A, "xfrm")) else {
            return Some(next);
        };
        let off = child(t, A, "off");
        let ext = child(t, A, "ext");
        let child_off = child(t, A, "chOff");
        let child_ext = child(t, A, "chExt");
        let axis = |position, size, mirror| {
            // The four pairs are optional. A missing extent implies unit
            // scale, while an explicitly malformed pair remains invalid.
            let span = match ext.or(child_ext) {
                Some(n) => coordinate(n, size)?,
                None => 0.,
            };
            let inner = match child_ext {
                Some(n) => coordinate(n, size)?,
                None => span,
            };
            if span < 0. || inner < 0. {
                return None;
            }
            let ratio = if inner == 0. && span == 0. { 1. } else { span / inner };
            if !(1e-8..=1e8).contains(&ratio) {
                return None;
            }
            Some((
                off.map_or(Some(0.), |n| coordinate(n, position))? + span * 0.5,
                child_off.map_or(Some(0.), |n| coordinate(n, position))? + inner * 0.5,
                if mirror { -ratio } else { ratio },
            ))
        };
        let (fx, fy) = (yes(t, "flipH"), yes(t, "flipV"));
        let (x, cx, sx) = axis("x", "cx", fx)?;
        let (y, cy, sy) = axis("y", "cy", fy)?;
        let (sin, cos) = rotation(t)?.to_radians().sin_cos();
        next.x = self.vector(cos * sx, sin * sx);
        next.y = self.vector(-sin * sy, cos * sy);
        // Child center maps to the displayed center. Rotate about that
        // center, never about the slide origin or the upper left corner.
        next.origin = self.point(x, y).add(next.vector(-cx, -cy));
        next.mirror_x ^= fx;
        next.mirror_y ^= fy;
        if !(1e-8..=1e8).contains(&next.x.length())
            || !(1e-8..=1e8).contains(&next.y.length())
            || next.origin.length() > 1e13
        {
            return None;
        }
        Some(next)
    }

    /// Map each connector control point before measuring the stroke. This
    /// retains asymmetric bends through rotations, mirrors and parent shear.
    pub fn path_point(self, raw: Bounds, at: (f64, f64)) -> (f64, f64) {
        let dx = (at.0 - 0.5) * raw.width * if raw.flip_x { -1. } else { 1. };
        let dy = (at.1 - 0.5) * raw.height * if raw.flip_y { -1. } else { 1. };
        let (sin, cos) = raw.rotation.to_radians().sin_cos();
        let point = self.point(
            raw.x + raw.width * 0.5 + cos * dx - sin * dy,
            raw.y + raw.height * 0.5 + sin * dx + cos * dy,
        );
        (point.0, point.1)
    }

    pub fn stroke_scale(self) -> f64 {
        (self.x.0 * self.y.1 - self.x.1 * self.y.0).abs().sqrt()
    }

    pub fn place(self, raw: Bounds, line: bool) -> Option<Placement> {
        let center = self.point(raw.x + raw.width * 0.5, raw.y + raw.height * 0.5);
        let (sin, cos) = raw.rotation.to_radians().sin_cos();
        let u = self.vector(cos, sin);
        let v = self.vector(-sin, cos);
        let scale = u.length();
        let determinant = u.0 * v.1 - u.1 * v.0;
        let vertical = determinant.abs() / scale;
        if !(1e-8..=1e8).contains(&scale) || !(1e-8..=1e8).contains(&vertical) {
            return None;
        }
        let parallel = (u.0 * v.0 + u.1 * v.1) / scale;
        let shear = !line && parallel.abs() > 1e-7 * v.length();
        let (width, height, rotation) = if line {
            // PowerPoint lines run between opposite box corners. Work draws
            // a horizontal line through the center of a rotated rectangle.
            let segment = u
                .scale(if raw.flip_x { -raw.width } else { raw.width })
                .add(v.scale(if raw.flip_y { -raw.height } else { raw.height }));
            (segment.length(), 1., segment.angle())
        } else {
            // Work has no skew field. A sheared leaf keeps its center and
            // horizontal orientation, with a box enclosing all four corners.
            let width = raw.width * scale + if shear { raw.height * parallel.abs() } else { 0. };
            let angle = if self.mirror_x { u.scale(-1.).angle() } else { u.angle() };
            (width, raw.height * vertical, angle)
        };
        let (width, height) = (width.max(1.), height.max(1.));
        let (x, y) = (center.0 - width * 0.5, center.1 - height * 0.5);
        Some(Placement {
            bounds: Bounds {
                x,
                y,
                width,
                height,
                rotation,
                flip_x: self.mirror_x ^ raw.flip_x,
                flip_y: self.mirror_y ^ raw.flip_y,
            }
            .checked()?,
            shear,
            font_scale: vertical,
            stroke_scale: determinant.abs().sqrt(),
        })
    }
}
