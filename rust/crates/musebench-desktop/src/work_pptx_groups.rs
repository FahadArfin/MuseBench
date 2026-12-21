//! A Work group is an ID on siblings in paint order. PresentationML groups
//! occupy one slot in that order, so a group spanning unrelated visible
//! objects must stay flat. Hidden objects do not participate in the plan.
use super::*;

pub(super) struct Layout<'a> {
    pub nodes: Vec<&'a Value>,
    pub interleaved: bool,
    starts: BTreeMap<usize, usize>,
    ends: HashSet<usize>,
}

pub(super) fn angle(node: &Value) -> i64 {
    round((node["rotation"].as_f64().unwrap_or(0.) % 360.) * 60_000.) % 21_600_000
}

fn open_group(out: &mut String, id: usize, name: &str, bounds: [i64; 4], rot: i64) {
    let [x, y, w, h] = bounds;
    // Children already use slide EMUs. Identical parent and child rectangles
    // retain that coordinate system, including negative slide offsets.
    write!(out,
        concat!(
            "<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"{}\" name=\"{}\"/>",
            "<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>",
            "<a:xfrm rot=\"{}\"><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/>",
            "<a:chOff x=\"{}\" y=\"{}\"/><a:chExt cx=\"{}\" cy=\"{}\"/>",
            "</a:xfrm></p:grpSpPr>"
        ),
        id, name, rot, x, y, w, h, x, y, w, h
    ).unwrap();
}

fn bounds(nodes: &[&Value]) -> [i64; 4] {
    let mut left = f64::INFINITY;
    let mut top = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    for node in nodes {
        let w = emu(&node["width"]).max(1) as f64 * 0.5;
        let h = emu(&node["height"]).max(1) as f64 * 0.5;
        let x = emu(&node["x"]) as f64 + w;
        let y = emu(&node["y"]) as f64 + h;
        let (sin, cos) = (angle(node) as f64 / 60_000.).to_radians().sin_cos();
        let dx = w * cos.abs() + h * sin.abs();
        let dy = h * cos.abs() + w * sin.abs();
        left = left.min(x - dx);
        top = top.min(y - dy);
        right = right.max(x + dx);
        bottom = bottom.max(y + dy);
    }
    let (x, y) = (left.floor() as i64, top.floor() as i64);
    [x, y, (right.ceil() as i64 - x).max(1), (bottom.ceil() as i64 - y).max(1)]
}

impl<'a> Layout<'a> {
    pub fn new(slide: &'a Value, include_hidden: bool) -> Self {
        let nodes: Vec<_> = arr(&slide["nodes"]).iter().filter(|n| include_hidden || n["hidden"] != true).collect();
        let mut spans = BTreeMap::new();
        for (i, node) in nodes.iter().enumerate() {
            if let Some(key) = node["groupId"].as_str().filter(|key| !key.is_empty()) {
                let span = spans.entry(key).or_insert((i, i, 0usize));
                span.1 = i;
                span.2 += 1;
            }
        }
        let mut starts = BTreeMap::new();
        let mut ends = HashSet::new();
        let mut interleaved = false;
        for (start, end, count) in spans.into_values() {
            if end + 1 - start != count {
                interleaved = true;
            } else if count > 1 {
                starts.insert(start, end);
                ends.insert(end);
            }
        }
        Self { nodes, interleaved, starts, ends }
    }

    pub fn append(&self, out: &mut String, index: usize, object: &str) {
        // Shape IDs begin at 2. Reserve distinct ranges after them for
        // user groups and transform wrappers, even on mixed-media slides.
        let id = self.nodes.len() + index + 2;
        if let Some(&end) = self.starts.get(&index) {
            let name = format!("Group {}", index + 1);
            open_group(out, id, &name, bounds(&self.nodes[index..=end]), 0);
        }
        let node = self.nodes[index];
        let rot = angle(node);
        // A graphicFrame's own p:xfrm carries only an offset and extent.
        // Give a rotated chart or table an editable parent transform.
        let wrap = rot != 0 && matches!(node["type"].as_str(), Some("chart" | "table"));
        if wrap {
            let rect = [
                emu(&node["x"]), emu(&node["y"]),
                emu(&node["width"]).max(1), emu(&node["height"]).max(1),
            ];
            let name = format!("Rotated object {}", index + 1);
            open_group(out, id + self.nodes.len(), &name, rect, rot);
        }
        out.push_str(object);
        if wrap {
            out.push_str("</p:grpSp>");
        }
        if self.ends.contains(&index) {
            out.push_str("</p:grpSp>");
        }
    }
}
