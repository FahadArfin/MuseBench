//! Bounded cubic paths in a line shape's normalized, unrotated bounds.
use serde_json::Value;
pub const MAX_POINTS: usize = 49;
pub type Point = (f64, f64);
pub fn points(value: &Value) -> Option<Vec<Point>> {
    let list = value.as_array()?;
    if list.len() < 4 || list.len() > MAX_POINTS || (list.len() - 1) % 3 != 0 {
        return None;
    }
    list.iter()
        .map(|p| {
            let a = p.as_array()?;
            if a.len() != 2 {
                return None;
            }
            let (x, y) = (a[0].as_f64()?, a[1].as_f64()?);
            ((0. ..=1.).contains(&x) && (0. ..=1.).contains(&y)).then_some((x, y))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cubic_points_reject_partial_and_out_of_bounds_paths() {
        let valid = serde_json::json!([[0, 0], [0, 1], [1, 0], [1, 1]]);
        assert_eq!(points(&valid).unwrap().len(), 4);
        for invalid in [
            serde_json::json!([[0, 0], [0, 1]]),
            serde_json::json!([[0, 0], [0, 1], [2, 0], [1, 1]]),
        ] {
            assert!(points(&invalid).is_none());
        }
    }
}

/// A point edit stays inside the saved line's normalized bounds.
pub fn valid_point(index: usize, x: f64, y: f64) -> bool {
    index < MAX_POINTS && (0. ..=1.).contains(&x) && (0. ..=1.).contains(&y)
}
pub fn edit_point(node: &mut Value, index: usize, x: f64, y: f64) -> Option<()> {
    if !valid_point(index, x, y)
        || node["type"] != "shape"
        || node["shape"] != "line"
        || node["locked"] == true
        || node["hidden"] == true
    {
        return None;
    }
    let path = points(&node["curve"])?;
    let previous = *path.get(index)?;
    if previous == (x, y) {
        return None;
    }
    node["curve"][index] = serde_json::json!([x, y]);
    Some(())
}
#[cfg(test)]
mod edit_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn curve_point_edit_is_bounded_and_preserves_other_points() {
        let original = json!({"type":"shape","shape":"line","locked":false,"hidden":false,
            "curve":[[0,0],[0,1],[1,0],[1,1]],"style":{"stroke":"#123456"}});
        let mut node = original.clone();
        assert!(edit_point(&mut node, 1, 0.25, 0.75).is_some());
        assert_eq!(node["curve"][1], json!([0.25, 0.75]));
        for i in [0, 2, 3] {
            assert_eq!(node["curve"][i], original["curve"][i]);
        }
        assert_eq!(node["style"], original["style"]);
        let changed = node.clone();
        for (i, x, y) in [
            (1, 0.25, 0.75),
            (4, 0., 0.),
            (1, -0.01, 0.),
            (1, 0., f64::NAN),
        ] {
            assert!(edit_point(&mut node, i, x, y).is_none());
            assert_eq!(node, changed);
        }
        node["locked"] = json!(true);
        assert!(edit_point(&mut node, 1, 0., 0.).is_none());
        node["locked"] = json!(false);
        node["hidden"] = json!(true);
        assert!(edit_point(&mut node, 1, 0., 0.).is_none());
    }
}
