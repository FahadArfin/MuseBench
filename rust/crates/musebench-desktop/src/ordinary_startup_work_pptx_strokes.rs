use super::{child, is, length, midpoint, Edge, Node, Point, A};

// DrawingML curvedConnector2..5 use the same elbows as bentConnector2..5.
// Each cubic joins successive segment midpoints (full endpoints at the
// extremes), with both controls halfway toward the shared elbow.
pub(super) fn cubic_points(points: &[Point]) -> Vec<Point> {
    if points.len() < 3 { return Vec::new(); }
    let mut result = vec![points[0]];
    for (i, triple) in points.windows(3).enumerate() {
        let start = *result.last().unwrap();
        let corner = triple[1];
        let end = if i + 3 == points.len() { triple[2] } else { midpoint(corner, triple[2]) };
        result.extend([midpoint(start, corner), midpoint(corner, end), end]);
    }
    result
}

pub(super) fn flatten_curve(points: &[Point]) -> Vec<Point> {
    if points.len() < 4 || (points.len()-1)%3 != 0 { return Vec::new(); }
    let mut result = vec![points[0]];
    let mut start = points[0];
    for p in points[1..].chunks_exact(3) {
        flatten([start,p[0],p[1],p[2]], 5, &mut result);
        start = p[2];
    }
    result
}

pub(super) fn curved(points: &[Point]) -> Vec<Point> {
    flatten_curve(&cubic_points(points))
}

// Subdivide in transformed slide coordinates. Bound the deviation from
// a linear parameterization, including collinear curves that turn back.
fn flatten([a, b, c, d]: [Point; 4], depth: u8, out: &mut Vec<Point>) {
    let linear = |t: f64| (a.0 + (d.0 - a.0) * t, a.1 + (d.1 - a.1) * t);
    if depth == 0 || (length((b, linear(1. / 3.))) <= 0.5 && length((c, linear(2. / 3.))) <= 0.5) {
        out.push(d);
        return;
    }
    let ab = midpoint(a, b);
    let bc = midpoint(b, c);
    let cd = midpoint(c, d);
    let left = midpoint(ab, bc);
    let right = midpoint(bc, cd);
    let center = midpoint(left, right);
    flatten([a, ab, left, center], depth - 1, out);
    flatten([center, right, cd, d], depth - 1, out);
}

fn fraction(raw: &str) -> Option<f64> {
    let value = if let Some(p) = raw.strip_suffix('%') {
        p.parse::<f64>().ok()? / 100.
    } else {
        f64::from(raw.parse::<u32>().ok()?) / 100_000.
    };
    (value.is_finite() && value > 0.).then_some(value)
}

pub(super) fn pattern(line: Node<'_, '_>) -> Option<Vec<f64>> {
    if let Some(custom) = child(line, A, "custDash") {
        let mut result = Vec::new();
        for pair in custom.children().filter(|n| n.is_element()) {
            if !is(pair, A, "ds") || result.len() >= 32 {
                return None;
            }
            result.push(fraction(pair.attribute("d")?)?);
            result.push(fraction(pair.attribute("sp")?)?);
        }
        return (!result.is_empty()).then_some(result);
    }
    let Some(preset) = child(line, A, "prstDash") else {
        return Some(Vec::new());
    };
    Some(match preset.attribute("val")? {
        "solid" => Vec::new(),
        "dot" => vec![1., 3.],
        "dash" => vec![4., 3.],
        "lgDash" => vec![8., 3.],
        "dashDot" => vec![4., 3., 1., 3.],
        "lgDashDot" => vec![8., 3., 1., 3.],
        "lgDashDotDot" => vec![8., 3., 1., 3., 1., 3.],
        "sysDash" => vec![3., 1.],
        "sysDot" => vec![1., 1.],
        "sysDashDot" => vec![3., 1., 1., 1.],
        "sysDashDotDot" => vec![3., 1., 1., 1., 1., 1.],
        _ => return None,
    })
}

// Carry the dash phase through each bend. Fall back atomically if the
// pattern is invalid or would consume too many editable scene nodes.
pub(super) fn dashed(
    edges: &[Edge],
    pattern: &[f64],
    thickness: f64,
    room: usize,
) -> Option<Vec<Edge>> {
    let limit = room.min(192);
    let mut out = Vec::new();
    let step = |i: usize| pattern[i] * thickness;
    if pattern.is_empty()
        || pattern.len() % 2 != 0
        || (0..pattern.len()).any(|i| !step(i).is_finite() || step(i) < 1e-6)
    {
        return None;
    }
    let mut index = 0;
    let mut remaining = step(index);
    for &(a, b) in edges {
        let total = length((a, b));
        if !total.is_finite() {
            return None;
        }
        let point = |s: f64| {
            if s == total {
                b
            } else {
                (
                    a.0 + (b.0 - a.0) * (s / total),
                    a.1 + (b.1 - a.1) * (s / total),
                )
            }
        };
        let mut pos = 0.;
        while pos < total {
            let next = (pos + remaining).min(total);
            if next <= pos {
                return None;
            }
            if index % 2 == 0 {
                if out.len() >= limit {
                    return None;
                }
                out.push((point(pos), point(next)));
            }
            remaining -= next - pos;
            if remaining <= 1e-9 {
                index = (index + 1) % pattern.len();
                remaining = step(index);
            }
            pos = next;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transformed_cubic_preserves_endpoints_and_midpoint() {
        let path = curved(&[(100., 0.), (0., 0.), (0., 100.)]);
        assert_eq!(path[0], (100., 0.));
        assert_eq!(path.last(), Some(&(0., 100.)));
        assert!(path.contains(&(31.25, 31.25)));
        assert!(path.len() <= 33);
        let adjusted = curved(&[
            (0., 0.),
            (-40., 0.),
            (-40., 60.),
            (80., 60.),
            (80., 100.),
            (100., 100.),
        ]);
        for joint in [(-40., 30.), (20., 60.), (80., 80.)] {
            assert!(adjusted.contains(&joint));
        }
        assert!(adjusted.len() <= 129);
    }
    #[test]
    fn dash_phase_survives_bends_and_budget_falls_back_as_a_unit() {
        let edges = [((0., 0.), (3., 0.)), ((3., 0.), (3., 7.))];
        assert_eq!(
            dashed(&edges, &[2., 1.], 2., 3).unwrap(),
            vec![edges[0], ((3., 0.), (3., 1.)), ((3., 3.), (3., 7.))]
        );
        assert!(dashed(&edges, &[2., 1.], 2., 2).is_none());
        assert!(dashed(&edges, &[0., 1.], 2., 3).is_none());
        assert!(dashed(&edges, &[1., 1.], 0.00001, 2000).is_none());
    }
    #[test]
    fn custom_dashes_support_both_percentage_encodings() {
        let xml = format!(r#"<ln xmlns="{A}"><custDash><ds d="200000" sp="50%"/></custDash></ln>"#);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        assert_eq!(pattern(doc.root_element()), Some(vec![2., 0.5]));
        assert_eq!(fraction("NaN%"), None);
    }
}
