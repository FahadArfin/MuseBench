use super::super::super::{json::js_stringify, limits, scene, WorkContext};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[path = "creative_layer_clipboard.rs"]
mod clipboard;
pub use clipboard::{LayerClipboard, LayerTransfer, PasteError};

pub const FIELDS: [&str; 6] = ["x", "y", "width", "height", "rotation", "opacity"];
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry(pub [f64; 6]);
impl Geometry {
    pub fn read(node: &Value) -> Option<Self> {
        let mut values = [0.; 6];
        for (i, k) in FIELDS.iter().enumerate() {
            values[i] = node[*k].as_f64()?;
        }
        Some(Self(values))
    }
    pub fn valid_field(index: usize, value: f64) -> bool {
        match index {
            0 | 1 => (-limits::MAX_COORDINATE..=limits::MAX_COORDINATE).contains(&value),
            2 | 3 => (f64::EPSILON..=limits::MAX_DIMENSION).contains(&value),
            4 => (-360000.0..=360000.0).contains(&value),
            5 => (0.0..=1.0).contains(&value),
            _ => false,
        }
    }
    pub fn valid(&self) -> bool {
        self.0
            .iter()
            .enumerate()
            .all(|(i, &v)| Self::valid_field(i, v))
    }
    pub fn apply(&self, kind: &str, data: &mut Value, surface: &str, id: &str) -> Option<()> {
        if !self.valid() || !matches!(kind, "slides" | "design" | "image") {
            return None;
        }
        let key = if kind == "slides" {
            "slides"
        } else {
            "artboards"
        };
        let board = data[key]
            .as_array_mut()?
            .iter_mut()
            .find(|b| b["id"] == surface)?;
        let node = board["nodes"]
            .as_array_mut()?
            .iter_mut()
            .find(|n| n["id"] == id)?;
        if node["locked"] == true || Self::read(node)?.eq(self) {
            return None;
        }
        for (key, value) in FIELDS.iter().zip(self.0) {
            node[*key] = serde_json::from_str(&js_stringify(&json!(value)).ok()?).ok()?;
        }
        Some(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape {
    Rectangle,
    Ellipse,
    Line,
    Diamond,
    Hexagon,
    Octagon,
    RoundRect,
}
impl Shape {
    fn read(node: &Value) -> Self {
        match node["shape"].as_str() {
            Some("ellipse") => Self::Ellipse,
            Some("line") => Self::Line,
            Some("diamond") => Self::Diamond,
            Some("hexagon") => Self::Hexagon,
            Some("octagon") => Self::Octagon,
            Some("roundRect") => Self::RoundRect,
            _ => Self::Rectangle,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Rectangle => "rect",
            Self::Ellipse => "ellipse",
            Self::Line => "line",
            Self::Diamond => "diamond",
            Self::Hexagon => "hexagon",
            Self::Octagon => "octagon",
            Self::RoundRect => "roundRect",
        }
    }
}

/// Only the requested property changes, even on a mixed selection. Each node
/// keeps its own unrelated style fields, image settings and group membership.
#[derive(Clone, Copy, Debug)]
pub enum StyleChange {
    Shape(Shape),
    StrokeDash(&'static str),
    Color(u32),
    Font(&'static str),
    Size(f64),
    Bold(bool),
    Italic(bool),
    TextAlign(&'static str),
    Numbering(&'static str),
    NumberStart(u32),
}
impl StyleChange {
    pub const FONTS: [&'static str; 5] = [
        "Arial",
        "Georgia",
        "Times New Roman",
        "Courier New",
        "Inter",
    ];
    pub const DASHES: [&'static str; 4] = ["solid", "dash", "dot", "dashDot"];
    pub const ALIGNMENTS: [&'static str; 3] = ["left", "center", "right"];

    pub fn changes(self, layer: &BoardLayer) -> bool {
        self.edit(layer).is_some()
    }

    fn edit(self, layer: &BoardLayer) -> Option<(&'static str, Value)> {
        if layer.locked {
            return None;
        }
        let (key, value) = match self {
            Self::Shape(shape) if layer.shape? != shape => {
                return Some(("shape", json!(shape.key())))
            }
            Self::StrokeDash(dash) if layer.shape == Some(Shape::Line) && Self::DASHES.contains(&dash) => {
                ("strokeDash", json!(dash))
            }
            Self::Color(color) if color <= 0xffffff && (layer.is_text || layer.shape.is_some()) => {
                let key = if layer.is_text { "color" } else { "fill" };
                (key, json!(format!("#{color:06x}")))
            }
            Self::Font(font) if layer.is_text && Self::FONTS.contains(&font) => {
                ("fontFamily", json!(font))
            }
            Self::Size(size) if layer.is_text && (1.0..=2000.0).contains(&size) => {
                ("fontSize", json!(size))
            }
            Self::Bold(on) if layer.is_text => ("fontWeight", json!(if on { 700 } else { 400 })),
            Self::Italic(on) if layer.is_text => {
                ("fontStyle", json!(if on { "italic" } else { "normal" }))
            }
            Self::Numbering(format) if layer.is_text && scene::NUMBERING_FORMATS.contains(&format) => {
                let start = layer.style["numbering"]["start"].as_u64().unwrap_or(1);
                let mut next = json!({"format":format,"start":start});
                if format != "none" {
                    if let Some(levels) = layer.style["numbering"].get("levels") {
                        next["levels"] = levels.clone();
                    }
                }
                ("numbering", next)
            }
            Self::NumberStart(start) if layer.is_text && (1..=32767).contains(&start)
                && layer.style["numbering"]["format"].as_str().is_some_and(|f| f != "none") => {
                let mut next = layer.style["numbering"].clone();
                next["start"] = json!(start);
                ("numbering", next)
            }
            Self::TextAlign(align) if layer.is_text && Self::ALIGNMENTS.contains(&align) => {
                ("textAlign", json!(align))
            }
            _ => return None,
        };
        let old = &layer.style[key];
        if old == &value || old.as_f64().is_some_and(|v| Some(v) == value.as_f64()) {
            return None;
        }
        Some((key, value))
    }
}

#[derive(Clone, Debug)]
pub struct BoardLayer {
    pub shape: Option<Shape>,
    pub is_text: bool,
    pub style: Value,
    pub text_page: Option<usize>,
    pub id: String,
    pub group_id: Option<String>,
    pub locked: bool,
    pub hidden: bool,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub opacity: f64,
}
impl BoardLayer {
    pub fn geometry(&self) -> Geometry {
        Geometry([
            self.x,
            self.y,
            self.width,
            self.height,
            self.rotation,
            self.opacity,
        ])
    }
    fn read(node: &Value, text_page: Option<usize>) -> Option<Self> {
        let Geometry([x, y, width, height, rotation, opacity]) = Geometry::read(node)?;
        Some(Self {
            shape: (node["type"] == "shape").then(|| Shape::read(node)),
            is_text: node["type"] == "text",
            style: node["style"].clone(),
            text_page,
            id: node["id"].as_str()?.into(),
            group_id: node["groupId"].as_str().map(str::to_owned),
            locked: node["locked"] == true,
            hidden: node["hidden"] == true,
            x,
            y,
            width,
            height,
            rotation,
            opacity,
        })
    }
}
#[derive(Clone, Debug)]
pub struct Boards {
    pub choices: Vec<(String, String)>,
    pub active: String,
    pub active_nodes: usize,
    pub total_nodes: usize,
    /// Complete active-artboard membership, independent of the displayed layer page.
    pub alignment_nodes: Vec<(String, bool)>,
    /// All active-board layers in paint order, including hidden and locked members.
    pub hit_layers: Vec<BoardLayer>,
    pub width: f64,
    pub height: f64,
    pub guide_inset: f64,
    pub background: String,
    pub safe_area: Option<f64>,
}
#[derive(Clone, Debug)]
pub enum BoardChange {
    Select(String),
    AddShape(Shape),
    Paste(LayerClipboard),
    Add,
    Duplicate,
    Remove,
    Resize(u32, u32),
    Rename(String),
    Background(String),
    SafeArea(f64),
}
impl Boards {
    /// The layer page is only a view. Match the complete active surface once,
    /// even when the entire canvas is selected.
    fn selection<'a>(&self, surface: &str, ids: &'a [String]) -> Option<BTreeSet<&'a String>> {
        if surface != self.active || ids.len() > self.alignment_nodes.len() {
            return None;
        }
        let selected: BTreeSet<_> = ids.iter().collect();
        if selected.len() != ids.len()
            || (!selected.is_empty()
                && self
                    .alignment_nodes
                    .iter()
                    .filter(|(id, _)| selected.contains(id))
                    .count()
                    != selected.len())
        {
            return None;
        }
        Some(selected)
    }

    /// Selection part of original WorkCanvas pointer-down; geometry hit testing stays with the canvas.
    pub fn pick_selection(
        &self,
        current: &[String],
        hit: Option<&str>,
        extend: bool,
    ) -> Option<Vec<String>> {
        self.selection(&self.active, current)?;
        let Some(hit) = hit else {
            return Some(vec![]);
        };
        let node = self.hit_layers.iter().find(|n| n.id == hit)?;
        if node.hidden || node.locked || current.iter().any(|id| id == hit) {
            return Some(current.to_vec());
        }
        if extend {
            let mut next = current.to_vec();
            next.push(node.id.clone());
            return Some(next);
        }
        Some(match &node.group_id {
            Some(group) => self
                .hit_layers
                .iter()
                .filter(|n| n.group_id.as_ref() == Some(group))
                .map(|n| n.id.clone())
                .collect(),
            None => vec![node.id.clone()],
        })
    }
    /// Same WorkCanvas model for one selected slide; no deck fields or active slide are persisted.
    pub fn read_slide(data: &Value, surface: &str) -> Option<Self> {
        let slide = data["slides"]
            .as_array()?
            .iter()
            .find(|s| s["id"] == surface)?;
        let board = json!({
            "id":slide["id"], "name":slide["name"],
            "width":data["width"], "height":data["height"],
            "background":slide["background"], "nodes":slide["nodes"]
        });
        Self::read(&json!({"artboards":[board],"activeArtboardId":surface}))
    }
    pub fn read(data: &Value) -> Option<Self> {
        let list = data["artboards"].as_array()?;
        let active = data["activeArtboardId"]
            .as_str()
            .or_else(|| list.first()?["id"].as_str())?;
        let b = list.iter().find(|v| v["id"] == active)?;
        let choices = list
            .iter()
            .map(|v| Some((v["id"].as_str()?.into(), v["name"].as_str()?.into())))
            .collect::<Option<_>>()?;
        // The original text list traverses every artboard in source order.
        use crate::work::{creative_edit::editable_node, creative_preview::TEXT_LAYER_PAGE_SIZE};
        let mut text_index = 0;
        for preceding in list.iter().take_while(|board| board["id"] != active) {
            text_index += preceding["nodes"]
                .as_array()?
                .iter()
                .filter(|n| editable_node(n))
                .count();
        }
        let hit_layers = b["nodes"]
            .as_array()?
            .iter()
            .map(|n| {
                let page = editable_node(n).then(|| {
                    let index = text_index;
                    text_index += 1;
                    index / TEXT_LAYER_PAGE_SIZE
                });
                BoardLayer::read(n, page)
            })
            .collect::<Option<_>>()?;
        Some(Self {
            choices,
            active: active.into(),
            active_nodes: b["nodes"].as_array()?.len(),
            total_nodes: list.iter().try_fold(0usize, |count, board| {
                count.checked_add(board["nodes"].as_array()?.len())
            })?,
            alignment_nodes: b["nodes"]
                .as_array()?
                .iter()
                .map(|node| Some((node["id"].as_str()?.to_owned(), node["locked"] == true)))
                .collect::<Option<_>>()?,
            hit_layers,
            width: b["width"].as_f64()?,
            height: b["height"].as_f64()?,
            background: b["background"].as_str().unwrap_or("transparent").to_owned(),
            safe_area: b["safeArea"].as_f64(),
            guide_inset: ["safeArea", "margin"]
                .iter()
                .find_map(|key| b[*key].as_f64().filter(|n| *n > 0.))
                .unwrap_or(24.),
        })
    }
    pub fn permits(&self, from: &str, action: &BoardChange) -> bool {
        if self.active != from {
            return false;
        }
        match action {
            BoardChange::Select(id) => id != from && self.choices.iter().any(|(s, _)| s == id),
            BoardChange::Paste(clipboard) => clipboard.fits(self),
            BoardChange::AddShape(_) => {
                self.active_nodes < limits::MAX_NODES_PER_SURFACE
                    && self.total_nodes < limits::MAX_NODES
            }
            BoardChange::Add => self.choices.len() < limits::MAX_ARTBOARDS,
            BoardChange::Duplicate => {
                self.choices.len() < limits::MAX_ARTBOARDS
                    && self.total_nodes.saturating_add(self.active_nodes) <= limits::MAX_NODES
            }
            BoardChange::Remove => self.choices.len() > 1,
            BoardChange::Rename(name) => !name.is_empty() && name.encode_utf16().count() <= 240,
            BoardChange::Background(color) => {
                color == "transparent"
                    || (color.len() == 7
                        && color.starts_with('#')
                        && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
            }
            BoardChange::SafeArea(value) => {
                (0.0..=self.width.min(self.height) / 2.0).contains(value)
            }
            BoardChange::Resize(w, h) => {
                (1..=16384).contains(w)
                    && (1..=16384).contains(h)
                    && (self.width != f64::from(*w) || self.height != f64::from(*h))
            }
        }
    }
}
pub fn board(
    kind: &str,
    data: &mut Value,
    from: &str,
    action: &BoardChange,
    ctx: &mut WorkContext,
) -> Option<()> {
    if !matches!(kind, "design" | "image") || !Boards::read(data)?.permits(from, action) {
        return None;
    }
    let list = data["artboards"].as_array_mut()?;
    let index = list.iter().position(|v| v["id"] == from)?;
    let current = &list[index];
    let active = match action {
        BoardChange::Select(id) => id.clone(),
        // Paste requires the full document identity and its managed asset table.
        // The document author handles it before this data-only entry point.
        BoardChange::Paste(_) => return None,
        BoardChange::AddShape(shape) => {
            let id = ctx.take_id().ok()?;
            // WorkDesignEditor defaults. A new line starts as a thin horizontal strip.
            let height = if *shape == Shape::Line { 2 } else { 180 };
            list[index]["nodes"].as_array_mut()?.push(json!({
                "id": id, "type": "shape", "x": 64, "y": 64,
                "width": 240, "height": height, "rotation": 0, "opacity": 1,
                "locked": false, "hidden": false, "shape": shape.key(),
                "style": {"fill": "#7554e8"}
            }));
            return Some(());
        }
        BoardChange::Rename(name) => {
            list[index]["name"] = name.clone().into();
            return Some(());
        }
        BoardChange::Background(color) => {
            list[index]["background"] = color.clone().into();
            return Some(());
        }
        BoardChange::SafeArea(value) => {
            list[index]["safeArea"] =
                serde_json::from_str(&js_stringify(&json!(value)).ok()?).ok()?;
            return Some(());
        }
        BoardChange::Add => {
            let id = ctx.take_id().ok()?;
            let mut next = json!({"id":id,"name":format!("Artboard {}",list.len()+1),"width":current["width"],"height":current["height"]});
            if let Some(v) = current.get("background") {
                next["background"] = v.clone();
            }
            next["nodes"] = json!([]);
            list.push(next);
            id
        }
        BoardChange::Duplicate => {
            let id = ctx.take_id().ok()?;
            let mut duplicate = current.clone();
            duplicate["id"] = id.clone().into();
            duplicate["name"] = format!("{} variation", current["name"].as_str()?).into();
            for node in duplicate["nodes"].as_array_mut()? {
                node["id"] = ctx.take_id().ok()?.into();
                node.as_object_mut()?.remove("groupId");
            }
            list.push(duplicate);
            id
        }
        BoardChange::Remove => {
            list.remove(index);
            list.first()?["id"].as_str()?.into()
        }
        BoardChange::Resize(w, h) => {
            let next = scene::call(
                "resizeArtboard",
                &[current.clone(), json!(w), json!(h)],
                ctx,
            )
            .ok()?;
            // The source resize preserves scene contents and clamps only margins/safe area.
            let target = &mut list[index];
            target["width"] = json!(w);
            target["height"] = json!(h);
            for key in ["margin", "safeArea"] {
                if let Some(v) = next.get(key) {
                    target[key] = serde_json::from_str(&js_stringify(v).ok()?).ok()?;
                }
            }
            return Some(());
        }
    };
    data["activeArtboardId"] = active.into();
    Some(())
}

/// A selection from one reviewed saved artboard. The source document remains authoritative.
#[derive(Clone, Debug)]
pub struct Alignment {
    pub surface: String,
    pub ids: Vec<String>,
    pub mode: String,
}
impl Alignment {
    pub fn permits(&self, boards: &Boards) -> bool {
        let minimum = match self.mode.as_str() {
            "left" | "center" | "right" | "top" | "middle" | "bottom" => 2,
            "distribute-x" | "distribute-y" => 3,
            _ => return false,
        };
        if self.ids.len() < minimum {
            return false;
        }
        let Some(ids) = boards.selection(&self.surface, &self.ids) else {
            return false;
        };
        boards
            .alignment_nodes
            .iter()
            .filter(|(id, locked)| !locked && ids.contains(id))
            .count()
            >= minimum
    }
    pub fn apply(&self, kind: &str, data: &mut Value, ctx: &mut WorkContext) -> Option<()> {
        if !matches!(kind, "design" | "image") || !self.permits(&Boards::read(data)?) {
            return None;
        }
        let board = data["artboards"]
            .as_array_mut()?
            .iter_mut()
            .find(|b| b["id"] == self.surface)?;
        let next = scene::call(
            "alignScene",
            &[board["nodes"].clone(), json!(self.ids), json!(self.mode)],
            ctx,
        )
        .ok()?;
        // Normalize numbers through the same JSON representation as the original service.
        let next: Value = serde_json::from_str(&js_stringify(&next).ok()?).ok()?;
        board["nodes"] = next;
        Some(())
    }
}

/// Original Design/Image commands on an exact, potentially cross-page selection.
#[derive(Clone, Copy, Debug)]
pub enum SelectionAction {
    Property { field: usize, value: f64 },
    Style(StyleChange),
    Group,
    Ungroup,
    Duplicate,
    Delete,
}
#[derive(Clone, Debug)]
pub struct SelectedLayers {
    pub surface: String,
    pub ids: Vec<String>,
    pub operation: SelectionAction,
}
impl SelectedLayers {
    pub fn permits(&self, boards: &Boards) -> bool {
        if self.ids.is_empty() {
            return false;
        }
        let Some(selected) = boards.selection(&self.surface, &self.ids) else {
            return false;
        };
        match self.operation {
            SelectionAction::Property { field, value } => {
                Geometry::valid_field(field, value)
                    && boards.hit_layers.iter().any(|layer| {
                        !layer.locked
                            && selected.contains(&layer.id)
                            && layer.geometry().0[field] != value
                    })
            }
            SelectionAction::Style(change) => boards
                .hit_layers
                .iter()
                .any(|layer| selected.contains(&layer.id) && change.changes(layer)),
            SelectionAction::Group => self.ids.len() >= 2,
            SelectionAction::Duplicate => {
                boards
                    .active_nodes
                    .checked_add(self.ids.len())
                    .is_some_and(|n| n <= limits::MAX_NODES_PER_SURFACE)
                    && boards.total_nodes.saturating_add(self.ids.len()) <= limits::MAX_NODES
            }
            SelectionAction::Ungroup | SelectionAction::Delete => true,
        }
    }
    pub fn id_count(&self) -> usize {
        match self.operation {
            SelectionAction::Group => 1,
            SelectionAction::Duplicate => self.ids.len(),
            _ => 0,
        }
    }
    pub fn apply(&self, kind: &str, data: &mut Value, ctx: &mut WorkContext) -> Option<()> {
        let (key, canvas) = match kind {
            "design" | "image" => ("artboards", Boards::read(data)?),
            "slides" if matches!(self.operation, SelectionAction::Delete) => {
                ("slides", Boards::read_slide(data, &self.surface)?)
            }
            _ => return None,
        };
        if !self.permits(&canvas) {
            return None;
        }
        let board = data[key]
            .as_array_mut()?
            .iter_mut()
            .find(|b| b["id"] == self.surface)?;
        let nodes = &board["nodes"];
        let next = match self.operation {
            SelectionAction::Property { field, value } => {
                let mut patch = json!({});
                patch[*FIELDS.get(field)?] = json!(value);
                scene::call("editScene", &[nodes.clone(), json!(self.ids), patch], ctx).ok()?
            }
            SelectionAction::Style(change) => {
                let selected: BTreeSet<_> = self.ids.iter().collect();
                let mut next = nodes.clone();
                // Boards was just rebuilt from this exact saved surface in paint order.
                for (node, layer) in next.as_array_mut()?.iter_mut().zip(&canvas.hit_layers) {
                    if !selected.contains(&layer.id) {
                        continue;
                    }
                    if let Some((key, value)) = change.edit(layer) {
                        if key == "shape" {
                            // Changing a curve to another shape discards its line-only path.
                            node.as_object_mut()?.remove("curve");
                            node[key] = value;
                        } else {
                            node["style"][key] = value;
                        }
                    }
                }
                scene::validate_scene_nodes(&next, &mut Default::default()).ok()?
            }
            SelectionAction::Group => {
                let id = ctx.take_id().ok()?;
                scene::call(
                    "groupScene",
                    &[nodes.clone(), json!(self.ids), json!(id)],
                    ctx,
                )
                .ok()?
            }
            SelectionAction::Ungroup => {
                scene::call("groupScene", &[nodes.clone(), json!(self.ids)], ctx).ok()?
            }
            SelectionAction::Duplicate => scene::call(
                "duplicateSceneNodes",
                &[nodes.clone(), json!(self.ids)],
                ctx,
            )
            .ok()?,
            SelectionAction::Delete => Value::Array(
                nodes
                    .as_array()?
                    .iter()
                    .filter(|n| {
                        n["locked"] == true
                            || n["id"]
                                .as_str()
                                .is_none_or(|id| !self.ids.iter().any(|s| s == id))
                    })
                    .cloned()
                    .collect(),
            ),
        };
        board["nodes"] = serde_json::from_str(&js_stringify(&next).ok()?).ok()?;
        Some(())
    }
}

/// Original transformScene parameters; the saved artboard supplies the bounding box and locked rules.
#[derive(Clone, Debug, PartialEq)]
pub struct TransformSelection {
    pub surface: String,
    pub ids: Vec<String>,
    pub dx: f64,
    pub dy: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub rotation: f64,
}
impl TransformSelection {
    pub fn permits(&self, boards: &Boards) -> bool {
        [self.dx, self.dy, self.scale_x, self.scale_y, self.rotation]
            .iter()
            .all(|v| v.is_finite())
            && self.scale_x > 0.
            && self.scale_y > 0.
            && !self.ids.is_empty()
            && boards.selection(&self.surface, &self.ids).is_some()
    }
    pub fn apply(&self, kind: &str, data: &mut Value, ctx: &mut WorkContext) -> Option<()> {
        let (key, canvas) = match kind {
            "design" | "image" => ("artboards", Boards::read(data)?),
            "slides" => ("slides", Boards::read_slide(data, &self.surface)?),
            _ => return None,
        };
        if !self.permits(&canvas) {
            return None;
        }
        let board = data[key]
            .as_array_mut()?
            .iter_mut()
            .find(|b| b["id"] == self.surface)?;
        let next=scene::call("transformScene",&[board["nodes"].clone(),json!(self.ids),json!({"dx":self.dx,"dy":self.dy,"scaleX":self.scale_x,"scaleY":self.scale_y,"rotation":self.rotation})],ctx).ok()?;
        board["nodes"] = serde_json::from_str(&js_stringify(&next).ok()?).ok()?;
        Some(())
    }
}

#[cfg(test)]
mod shape_key_tests {
    use super::*;

    #[test]
    fn shape_keys_round_trip() {
        for shape in [Shape::Rectangle, Shape::Ellipse, Shape::Line, Shape::Diamond, Shape::Hexagon, Shape::Octagon, Shape::RoundRect] {
            assert_eq!(Shape::read(&json!({"shape": shape.key()})), shape);
        }
    }
}

#[cfg(test)]
#[test]
fn line_dash_edit_preserves_other_style_and_rejects_non_lines() {
    let layer = BoardLayer::read(&json!({
        "id":"line1","type":"shape","shape":"line","x":0,"y":0,"width":50,"height":8,"rotation":0,"opacity":1,
        "style":{"stroke":"#123456","strokeWidth":2}
    }), None).unwrap();
    let (key, value) = StyleChange::StrokeDash("dash").edit(&layer).unwrap();
    assert_eq!(key, "strokeDash");
    assert_eq!(value, "dash");
    assert_eq!(layer.style["stroke"], "#123456");
    assert!(!StyleChange::StrokeDash("unknown").changes(&layer));
    let mut other = layer.clone();
    other.shape = Some(Shape::Ellipse);
    assert!(!StyleChange::StrokeDash("dash").changes(&other));
    other.shape = Some(Shape::Line);
    other.locked = true;
    assert!(!StyleChange::StrokeDash("dash").changes(&other));
}
