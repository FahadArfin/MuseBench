//! In-memory artboard fragments. The system clipboard and media bytes never
//! enter this path. All writes still go through the saved document author.
use super::{Boards, Geometry, Value, json, limits, js_stringify};
use std::{collections::{BTreeMap, BTreeSet}, fmt, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LayerTransfer {
    Copy,
    Cut,
    Paste,
    Duplicate,
}

struct Fragment {
    item: String,
    kind: String,
    created: String,
    nodes: Vec<Value>,
    groups: BTreeSet<String>,
    assets: BTreeMap<String, (String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteError {
    InvalidBoard,
    DocumentMismatch,
    InactiveSurface,
    CapacityExceeded,
    InvalidIdCount,
    InvalidGeometry,
    DuplicateId,
}

#[derive(Clone)]
pub struct LayerClipboard(Arc<Fragment>);

impl fmt::Debug for LayerClipboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LayerClipboard")
            .field("layers", &self.count())
            .field("groups", &self.0.groups.len())
            .finish_non_exhaustive()
    }
}

impl LayerClipboard {
    /// Capture a selection from the verified active artboard, in paint order.
    /// Cutting leaves every locked layer in place and out of the fragment.
    pub fn capture(doc: &Value, surface: &str, ids: &[String], cut: bool) -> Option<Self> {
        if !matches!(doc["kind"].as_str(), Some("design" | "image")) {
            return None;
        }
        let boards = Boards::read(&doc["data"])?;
        let selected = boards.selection(surface, ids)?;
        let board = doc["data"]["artboards"].as_array()?.iter().find(|b| b["id"] == surface)?;
        let mut nodes = Vec::new();
        let mut groups = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut assets = BTreeMap::new();
        for (node, layer) in board["nodes"].as_array()?.iter().zip(&boards.hit_layers) {
            if !selected.contains(&layer.id) || (cut && layer.locked) {
                continue;
            }
            if let Some(group) = layer.group_id.as_deref() {
                if !seen.insert(group) {
                    // A partial selection never joins an unselected source group.
                    groups.insert(group.to_owned());
                }
            }
            if let Some(id) = node["assetId"].as_str() {
                let asset = doc["assets"].as_array()?.iter().find(|a| a["id"] == id)?;
                assets.insert(id.to_owned(), (
                    asset["hash"].as_str()?.to_owned(),
                    asset["mediaType"].as_str()?.to_owned(),
                ));
            }
            nodes.push(node.clone());
        }
        if nodes.is_empty() {
            return None;
        }
        Some(Self(Arc::new(Fragment {
            item: doc["id"].as_str()?.to_owned(),
            kind: doc["kind"].as_str()?.to_owned(),
            created: doc["createdAt"].as_str()?.to_owned(),
            nodes, groups, assets,
        })))
    }

    pub fn count(&self) -> usize {
        self.0.nodes.len()
    }
    pub fn id_count(&self) -> usize {
        self.count() + self.0.groups.len()
    }
    pub fn belongs_to(&self, item: &str) -> bool {
        self.0.item == item
    }
    pub fn asset_ids(&self) -> impl Iterator<Item = &str> {
        self.0.assets.keys().map(String::as_str)
    }
    pub fn fits(&self, boards: &Boards) -> bool {
        boards.active_nodes.saturating_add(self.count()) <= limits::MAX_NODES_PER_SURFACE
            && boards.total_nodes.saturating_add(self.count()) <= limits::MAX_NODES
    }
    pub fn matches_document(&self, doc: &Value) -> bool {
        doc["id"] == self.0.item && doc["kind"] == self.0.kind
            && doc["createdAt"] == self.0.created
            && doc["assets"].as_array().is_some_and(|assets| {
                self.0.assets.iter().all(|(id, (hash, media))| assets.iter().any(|asset| {
                    asset["id"] == *id && asset["hash"] == *hash && asset["mediaType"] == *media
                }))
            })
    }

    /// Prefer the source position after a cut or on an empty board. A repeated
    /// paste steps diagonally past the previous copies without moving the source.
    fn offset(&self, boards: &Boards) -> Option<f64> {
        let Geometry([x, y, ..]) = Geometry::read(self.0.nodes.first()?)?;
        let mut occupied = BTreeSet::new();
        for layer in &boards.hit_layers {
            let step = ((layer.x - x) / 16.).round();
            if step >= 0. && (layer.x - x - step * 16.).abs() < 0.0001
                && (layer.y - y - step * 16.).abs() < 0.0001 {
                occupied.insert(step as usize);
            }
        }
        let next = (0..=occupied.len()).find(|step| !occupied.contains(step))? as f64 * 16.;
        for node in &self.0.nodes {
            if node["x"].as_f64()? + next > limits::MAX_COORDINATE
                || node["y"].as_f64()? + next > limits::MAX_COORDINATE {
                return Some(0.);
            }
        }
        Some(next)
    }

    pub(in crate::work::creative_edit) fn insert_into(
        &self, doc: &mut Value, surface: &str, fresh: Vec<String>,
    ) -> Result<(), PasteError> {
        let boards = Boards::read(&doc["data"]).ok_or(PasteError::InvalidBoard)?;
        if !self.matches_document(doc) {
            return Err(PasteError::DocumentMismatch);
        }
        if boards.active != surface {
            return Err(PasteError::InactiveSurface);
        }
        if !self.fits(&boards) {
            return Err(PasteError::CapacityExceeded);
        }
        if fresh.len() != self.id_count() {
            return Err(PasteError::InvalidIdCount);
        }
        let offset = self.offset(&boards).ok_or(PasteError::InvalidGeometry)?;
        let mut used = BTreeSet::new();
        for board in doc["data"]["artboards"].as_array().ok_or(PasteError::InvalidBoard)? {
            used.insert(board["id"].as_str().ok_or(PasteError::InvalidBoard)?);
            for node in board["nodes"].as_array().ok_or(PasteError::InvalidBoard)? {
                used.insert(node["id"].as_str().ok_or(PasteError::InvalidBoard)?);
                if let Some(group) = node["groupId"].as_str() {
                    used.insert(group);
                }
            }
        }
        for node in &self.0.nodes {
            used.insert(node["id"].as_str().ok_or(PasteError::InvalidBoard)?);
            if let Some(group) = node["groupId"].as_str() {
                used.insert(group);
            }
        }
        for id in &fresh {
            if !used.insert(id.as_str()) {
                return Err(PasteError::DuplicateId);
            }
        }
        drop(used);
        let (layer_ids, group_ids) = fresh.split_at(self.count());
        let groups: BTreeMap<_, _> = self.0.groups.iter().map(String::as_str).zip(group_ids).collect();
        let mut copies = Vec::with_capacity(self.count());
        for (node, id) in self.0.nodes.iter().zip(layer_ids) {
            let mut copy = node.clone();
            copy["id"] = json!(id);
            copy["locked"] = false.into();
            for key in ["x", "y"] {
                let value = node[key].as_f64().ok_or(PasteError::InvalidGeometry)? + offset;
                copy[key] = serde_json::from_str(&js_stringify(&json!(value)).map_err(|_| PasteError::InvalidGeometry)?).map_err(|_| PasteError::InvalidGeometry)?;
            }
            if let Some(group) = node["groupId"].as_str().and_then(|g| groups.get(g)) {
                copy["groupId"] = json!(group);
            } else {
                copy.as_object_mut().ok_or(PasteError::InvalidBoard)?.remove("groupId");
            }
            copies.push(copy);
        }
        let board = doc["data"]["artboards"].as_array_mut().ok_or(PasteError::InvalidBoard)?.iter_mut()
            .find(|b| b["id"] == surface).ok_or(PasteError::InvalidBoard)?;
        board["nodes"].as_array_mut().ok_or(PasteError::InvalidBoard)?.extend(copies);
        Ok(())
    }
}
