//! The Work scene renderer paints shape fills and outlines only on shapes.
//! Put a real shape immediately behind a text-bearing PowerPoint shape and
//! keep the two editable objects together in the original stacking order.
use super::*;
use musebench_core::work::{json::js_json_utf8_len, limits};

pub(super) fn values(value: &Value) -> usize {
    1 + match value {
        Value::Array(items) => items.iter().map(values).sum::<usize>(),
        Value::Object(items) => items.values().map(values).sum::<usize>(),
        _ => 0,
    }
}

fn visible(ink: &Value) -> bool {
    ink.as_str().is_some_and(|s| s.starts_with('#') && !(s.len() == 9 && s.ends_with("00")))
}

pub(super) struct Frame {
    shape: &'static str,
    inherited: bool,
    bounds: Bounds,
}

#[derive(Clone, Copy)]
pub(super) struct TextLayout {
    margins: [f64; 4],
    rotation: f64,
    upright: bool,
    turn: Option<f64>,
    invalid: bool,
    pub font_scale: Option<f64>,
    pub anchor: f64,
    pub no_wrap: bool,
}

impl Default for TextLayout {
    fn default() -> Self {
        // DrawingML bodyPr defaults: 0.1 inch horizontally and 0.05 inch
        // vertically. Work slide coordinates are points.
        Self {
            margins: [7.2, 3.6, 7.2, 3.6],
            rotation: 0.,
            upright: false,
            turn: None,
            invalid: false,
            font_scale: None,
            anchor: 0.,
            no_wrap: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_insets_default_and_sparse_overrides() {
        let mut layout = TextLayout::default();
        assert_eq!(layout.margins, [7.2, 3.6, 7.2, 3.6]);
        let doc = roxmltree::Document::parse("<bodyPr lIns=\"0\" bIns=\"12700\"/>").unwrap();
        layout.overlay(doc.root_element());
        assert_eq!(layout.margins, [0., 3.6, 7.2, 1.]);
        let empty = roxmltree::Document::parse("<bodyPr/>").unwrap();
        layout.overlay(empty.root_element());
        assert_eq!(layout.margins, [0., 3.6, 7.2, 1.]);
    }

    #[test]
    fn exported_zero_insets_preserve_work_label_bounds() {
        let bounds = Bounds { x: 10., y: 20., width: 100., height: 50., rotation: 0., flip_x: false, flip_y: false };
        let mut layout = TextLayout::default();
        let doc = roxmltree::Document::parse("<bodyPr lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\"/>").unwrap();
        layout.overlay(doc.root_element());
        let label = label_bounds(layout, bounds, bounds).unwrap();
        assert_eq!((label.x, label.y, label.width, label.height), (10., 20., 100., 50.));
    }
}

impl TextLayout {
    // Placeholder overrides are sparse. An empty bodyPr on a slide should
    // retain the layout's vertical direction and explicit margins.
    pub fn overlay(&mut self, body: Node<'_, '_>) {
        if let Some(wrap) = body.attribute("wrap") {
            self.no_wrap = wrap == "none";
        }
        for (i, key) in ["lIns", "tIns", "rIns", "bIns"].into_iter().enumerate() {
            if body.has_attribute(key) {
                if let Some(n) = number(body, key).filter(|n| n.abs() <= 2_147_483_648.) {
                    self.margins[i] = n / EMU;
                } else {
                    self.invalid = true;
                }
            }
        }
        if body.has_attribute("upright") {
            self.upright = yes(body, "upright");
        }
        if let Some(anchor) = body.attribute("anchor") {
            self.anchor = match anchor {
                "ctr" => 0.5,
                "b" => 1.,
                _ => 0.,
            };
        }
        if body.has_attribute("rot") {
            if let Some(n) = number(body, "rot").filter(|n| n.abs() <= 360_000. * 60_000.) {
                self.rotation = n / 60_000.;
            } else {
                self.invalid = true;
            }
        }
        if let Some(mode) = body.attribute("vert") {
            self.turn = match mode {
                "horz" => None,
                "vert" => Some(90.),
                "vert270" => Some(-90.),
                _ => Some(0.),
            };
        }
        if let Some(fit) = child(body, A, "normAutofit") {
            self.font_scale =
                fit.attribute("fontScale").and_then(pictures::fraction).filter(|n| *n > 0. && *n <= 1.);
        } else if child(body, A, "noAutofit").is_some() || child(body, A, "spAutoFit").is_some() {
            self.font_scale = None;
        }
    }
}

fn label_bounds(layout: TextLayout, bounds: Bounds, raw: Bounds) -> Option<Bounds> {
    // Explicit insets are local EMUs. Scale them along the placed axes
    // before rotating the label independently of its enclosing shape.
    let sx = if raw.width > 0. { bounds.width / raw.width } else { 1. };
    let sy = if raw.height > 0. { bounds.height / raw.height } else { 1. };
    let [l, t, r, b] = layout.margins;
    let mut label = bounds.inset([l * sx, t * sy, r * sx, b * sy])?;
    if layout.upright {
        label.rotation = 0.;
    }
    label.rotation += layout.rotation;
    let turn = layout.turn.unwrap_or(0.);
    if turn != 0. {
        let offset = (label.width - label.height) * 0.5;
        label.x += offset;
        label.y -= offset;
        std::mem::swap(&mut label.width, &mut label.height);
        label.rotation += turn;
    }
    label.rotation %= 360.;
    label.checked()
}

impl Import<'_, '_, '_> {
    pub(super) fn prepare_text(
        &mut self,
        source: Node<'_, '_>,
        node: &mut Value,
        inherited: bool,
        raw: Bounds,
        bounds: Bounds,
        layout: TextLayout,
    ) {
        if layout.turn == Some(0.) {
            self.warn("Stacked and East Asian vertical text kept horizontal");
        }
        let label = label_bounds(layout, bounds, raw);
        if layout.invalid || label.is_none() {
            self.warn("Invalid text insets or orientation ignored");
        }
        if let Some(label) = label {
            label.write(node);
        }
        if !is(source, P, "sp") {
            return;
        }
        let style = &node["style"];
        if !visible(&style["fill"])
            && !(visible(&style["stroke"]) && style["strokeWidth"].as_f64().unwrap_or(0.) > 0.)
        {
            return;
        }
        let props = child(source, P, "spPr");
        let preset = props.and_then(|p| child(p, A, "prstGeom")).and_then(|n| n.attribute("prst"));
        let shape = match preset {
            Some("ellipse") => "ellipse",
            Some("rect") => "rect",
            Some("roundRect") => "roundRect",
            Some("diamond") => "diamond",
            Some("hexagon") => "hexagon",
            Some("octagon") => "octagon",
            None if props.is_none_or(|p| child(p, A, "custGeom").is_none()) => "rect",
            Some("line" | "straightConnector1" | "lineInv") => {
                self.warn("Line outlines behind text omitted");
                return;
            }
            _ => {
                self.warn("Unsupported text shape outlines approximated by rectangles");
                "rect"
            }
        };
        if let Some(id) = node["id"].as_str() {
            self.text_frames.insert(id.to_owned(), Frame { shape, inherited, bounds });
        }
    }

    // Defer the optional layers until all original objects have been accepted.
    // A crowded slide or deck should keep the user's text, even if adding
    // every frame would exceed Work's document or scene limits.
    pub(super) fn add_text_frames(&mut self, data: &mut Value) -> Result<()> {
        if self.text_frames.is_empty() {
            return Ok(());
        }
        self.budget.check()?;
        // Leave room for the document envelope and the managed asset records.
        let mut bytes = js_json_utf8_len(data).map_err(|_| LIMIT)? + 4096 + 1024 * self.images.len();
        let mut count = values(data) + 64 + 24 * self.images.len();
        let slides = data["slides"].as_array_mut().ok_or(INVALID)?;
        for (i, slide) in slides.iter_mut().enumerate() {
            self.slide_number = i + 1;
            let nodes = slide["nodes"].as_array_mut().ok_or(INVALID)?;
            let mut room = limits::MAX_NODES_PER_SURFACE.saturating_sub(nodes.len());
            for mut label in std::mem::take(nodes) {
                let Some(Frame { shape, inherited, bounds }) =
                    label["id"].as_str().and_then(|id| self.text_frames.remove(id))
                else {
                    nodes.push(label);
                    continue;
                };
                self.budget.check()?;
                let existing = label["groupId"].as_str();
                let group = existing
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("office-group-{}", self.groups + 1));
                let style = &label["style"];
                let width = style["strokeWidth"].as_f64().unwrap_or(0.);
                let stroke = if width > 0. {
                    style["stroke"].as_str().unwrap_or("transparent")
                } else {
                    "transparent"
                };
                let mut frame = json!({
                    "id":format!("office-node-{}", self.nodes + 1),
                    "type":"shape", "shape":shape, "groupId":group,
                    "opacity":1, "hidden":label["hidden"], "locked":label["locked"],
                    "style":{"fill":style["fill"], "stroke":stroke, "strokeWidth":width},
                });
                bounds.write(&mut frame);
                let size = js_json_utf8_len(&frame).map_err(|_| LIMIT)? + 64;
                let added = values(&frame) + usize::from(existing.is_none());
                if room == 0
                    || self.nodes >= limits::MAX_NODES
                    || bytes + size > limits::MAX_DOCUMENT_BYTES
                    || count + added > limits::MAX_VALUES
                {
                    self.warn("Text shape backgrounds omitted to stay within document limits");
                } else {
                    bytes += size;
                    count += added;
                    room -= 1;
                    self.nodes += 1;
                    self.inherited += usize::from(inherited);
                    if existing.is_none() {
                        self.groups += 1;
                        label["groupId"] = group.into();
                    }
                    let text_style = label["style"].as_object_mut().ok_or(INVALID)?;
                    for key in ["fill", "stroke", "strokeWidth"] {
                        text_style.remove(key);
                    }
                    nodes.push(frame);
                    self.warn("Text and shape backgrounds kept as grouped editable objects");
                }
                nodes.push(label);
            }
        }
        Ok(())
    }
}
