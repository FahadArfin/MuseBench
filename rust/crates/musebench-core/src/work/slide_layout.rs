//! Revision-bound proportions for editable tables imported from PowerPoint.
//! No new keys are added to slide nodes. The retained conversion report owns
//! the layout and the node ID binds the document, original, report and ordinal.
use super::{document_print::source::Saved, limits, office_conversion_report as report};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const MIME: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
pub const MAX_GRIDS: usize = 256;
pub const MAX_WEIGHTS: usize = 2048;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableGrid {
    pub ordinal: usize,
    pub columns: Vec<u64>,
    pub rows: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<TableMerge>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableMerge {
    pub row: usize,
    pub col: usize,
    pub width: usize,
    pub height: usize,
}

fn valid_axis(weights: &[u64], limit: usize) -> bool {
    weights.len() <= limit && weights.iter().all(|w| (1..=i32::MAX as u64).contains(w))
}

pub fn valid_grids(grids: &[TableGrid]) -> bool {
    let mut previous = 0;
    let mut total = 0usize;
    !grids.is_empty()
        && grids.len() <= MAX_GRIDS
        && grids.iter().all(|grid| {
            if grid.ordinal <= previous
                || grid.ordinal > limits::MAX_NODES
                || !valid_axis(&grid.columns, limits::MAX_TABLE_COLUMNS)
                || !valid_axis(&grid.rows, limits::MAX_TABLE_ROWS + 1)
                || grid.columns.is_empty() && grid.rows.is_empty()
            {
                return false;
            }
            if !grid.valid_merges() { return false; }
            previous = grid.ordinal;
            total = total.saturating_add(grid.columns.len()).saturating_add(grid.rows.len())
                .saturating_add(grid.merges.len().saturating_mul(4));
            total <= MAX_WEIGHTS
        })
}

// Round cumulative boundaries, leaving at least one unit for every remaining
// cell. This preserves the exact extent even for very uneven source weights.
fn sizes(weights: &[u64], extent: i64, count: usize) -> Option<Vec<i64>> {
    if count == 0
        || weights.len() != count
        || !valid_axis(weights, limits::MAX_TABLE_ROWS + 1)
        || extent < count as i64
    {
        return None;
    }
    let total = i128::from(weights.iter().sum::<u64>());
    let mut seen = 0i128;
    let mut last = 0i64;
    let mut result = Vec::with_capacity(count);
    for (i, &weight) in weights.iter().enumerate() {
        seen += i128::from(weight);
        let target = ((seen * i128::from(extent) + total / 2) / total) as i64;
        let boundary = target.clamp(last + 1, extent - (count - i - 1) as i64);
        result.push(boundary - last);
        last = boundary;
    }
    Some(result)
}

impl TableGrid {
    fn valid_merges(&self) -> bool {
        if self.merges.is_empty() { return true; }
        if self.columns.is_empty() || self.rows.is_empty()
            || self.columns.len() > limits::MAX_TABLE_COLUMNS || self.rows.len() > limits::MAX_TABLE_ROWS + 1
            || self.merges.len() > MAX_WEIGHTS / 4 {
            return false;
        }
        let mut occupied = vec![false; self.columns.len() * self.rows.len()];
        let mut previous = None;
        for merge in &self.merges {
            let key = (merge.row, merge.col);
            if previous.is_some_and(|p| p >= key) || merge.width == 0 || merge.height == 0
                || merge.width == 1 && merge.height == 1 { return false; }
            let Some(end_row) = merge.row.checked_add(merge.height) else { return false };
            let Some(end_col) = merge.col.checked_add(merge.width) else { return false };
            if end_row > self.rows.len() || end_col > self.columns.len() { return false; }
            for row in merge.row..end_row {
                for col in merge.col..end_col {
                    let slot = &mut occupied[row * self.columns.len() + col];
                    if *slot { return false; }
                    *slot = true;
                }
            }
            previous = Some(key);
        }
        true
    }

    /// Returns the merge covering the cell, including its anchor.
    pub fn merge_at(&self, row: usize, col: usize) -> Option<&TableMerge> {
        let end = self.merges.partition_point(|m| m.row <= row);
        self.merges[..end].iter().rev().find(|m| {
            row.saturating_sub(m.row) < m.height && col >= m.col
                && col.saturating_sub(m.col) < m.width
        })
    }
    pub fn column_sizes(&self, extent: i64, count: usize) -> Option<Vec<i64>> {
        sizes(&self.columns, extent, count)
    }
    pub fn row_sizes(&self, extent: i64, count: usize) -> Option<Vec<i64>> {
        sizes(&self.rows, extent, count)
    }
    fn matches(&self, node: &Value) -> bool {
        let table = &node["table"];
        if !self.valid_merges() { return false; }
        for merge in &self.merges {
            for row in merge.row..merge.row + merge.height {
                for col in merge.col..merge.col + merge.width {
                    if row == merge.row && col == merge.col { continue; }
                    let cell = if row == 0 { table["columns"].get(col) }
                        else { table["rows"].get(row - 1).and_then(|r| r.get(col)) };
                    if !cell.and_then(Value::as_str).is_some_and(str::is_empty) { return false; }
                }
            }
        }
        (self.columns.is_empty()
            || table["columns"]
                .as_array()
                .is_some_and(|v| v.len() == self.columns.len()))
            && (self.rows.is_empty()
                || table["rows"]
                    .as_array()
                    .is_some_and(|v| v.len() + 1 == self.rows.len()))
    }
}

struct Binding<'a> {
    doc: &'a str,
    original: &'a str,
    attachment: &'a Value,
    digest: &'a str,
}
fn digest(asset: &Value) -> Option<&str> {
    asset["hash"].as_str().filter(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
impl<'a> Binding<'a> {
    fn read(doc: &'a Value) -> Option<Self> {
        let assets = doc["assets"].as_array()?;
        let mut originals = assets
            .iter()
            .filter(|a| a["origin"] == "import" && a["mediaType"] == MIME);
        let original = digest(originals.next()?)?;
        let mut reports = assets.iter().filter(|a| {
            a["origin"] == "import"
                && a["mediaType"] == "application/zip"
                && a["name"] == report::NAME
        });
        let attachment = reports.next()?;
        if reports.next().is_some()
            || originals.next().is_some()
            || !(1..=report::MAX_ARCHIVE as u64).contains(&attachment["bytes"].as_u64()?)
        {
            return None;
        }
        let id = doc["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 512)?;
        Some(Self {
            doc: id,
            original,
            attachment,
            digest: digest(attachment)?,
        })
    }

    fn key(&self, ordinal: usize) -> String {
        self.key_for(self.doc, ordinal)
    }
    fn key_for(&self, document: &str, ordinal: usize) -> String {
        let bytes = format!(
            "work.pptx.table.v1\0{}\0{}\0{}\0{ordinal}",
            document, self.original, self.digest
        );
        format!("pptx-grid-{ordinal}-{:x}", Sha256::digest(bytes.as_bytes()))
    }
    fn recognizes(&self, node: &Value) -> bool {
        self.ordinal(node).is_some()
    }
    fn ordinal(&self, node: &Value) -> Option<usize> {
        if node["type"] != "table" {
            return None;
        }
        let id = node["id"].as_str()?;
        let ordinal = id
            .strip_prefix("pptx-grid-")
            .and_then(|s| s.split_once('-'))
            .and_then(|(s, _)| s.parse::<usize>().ok());
        ordinal.filter(|n| (1..=limits::MAX_NODES).contains(n) && self.key(*n) == id)
    }
}

/// Relocate only surviving, source-bound tables. Their current positions are
/// unrelated to their original ordinals after a slide move or deletion.
/// The renderer still verifies the exact report bytes in the destination.
pub fn rebased_table_ids(source: &Value, target: &str) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let Some(binding) = Binding::read(source) else {
        return result;
    };
    for node in source["data"]["slides"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|slide| slide["nodes"].as_array().into_iter().flatten())
    {
        if let Some(n) = binding.ordinal(node) {
            result.insert(binding.key(n), binding.key_for(target, n));
        }
    }
    result
}

/// Called only on a newly rebased, private import before publication.
pub fn bind_tables(doc: &mut Value, grids: &[TableGrid]) -> bool {
    if !valid_grids(grids) {
        return false;
    }
    let Some(binding) = Binding::read(doc) else {
        return false;
    };
    let Some(slides) = doc["data"]["slides"].as_array() else {
        return false;
    };
    let mut assignments = Vec::with_capacity(grids.len());
    let mut ordinal = 0;
    for (slide, s) in slides.iter().enumerate() {
        let Some(nodes) = s["nodes"].as_array() else {
            return false;
        };
        for (index, node) in nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n["type"] == "table")
        {
            ordinal += 1;
            if let Some(grid) = grids
                .get(assignments.len())
                .filter(|g| g.ordinal == ordinal)
            {
                if !grid.matches(node) {
                    return false;
                }
                assignments.push((slide, index, binding.key(ordinal)));
            }
        }
    }
    if assignments.len() != grids.len() {
        return false;
    }
    for (slide, index, id) in assignments {
        doc["data"]["slides"][slide]["nodes"][index]["id"] = id.into();
    }
    true
}

/// Request only the small imported report when at least one bound node survives.
pub fn report_id(doc: &Value) -> Option<&str> {
    let binding = Binding::read(doc)?;
    doc["data"]["slides"]
        .as_array()?
        .iter()
        .flat_map(|s| s["nodes"].as_array().into_iter().flatten())
        .any(|n| binding.recognizes(n))
        .then_some(())?;
    binding.attachment["id"].as_str()
}

#[derive(Default)]
pub struct Layouts(BTreeMap<String, TableGrid>);
impl Layouts {
    /// Unsaved import preview only. Carry dimensions, never slide text or notes,
    /// across the audience-rendering boundary.
    pub fn from_review(data: &Value, grids: &[TableGrid]) -> Option<Self> {
        if grids.is_empty() {
            return Some(Self::default());
        }
        if !valid_grids(grids) {
            return None;
        }
        let mut mapped = BTreeMap::new();
        let mut ordinal = 0;
        for slide in data["slides"].as_array()? {
            for node in slide["nodes"]
                .as_array()?
                .iter()
                .filter(|n| n["type"] == "table")
            {
                ordinal += 1;
                if let Some(grid) = grids
                    .get(mapped.len())
                    .filter(|grid| grid.ordinal == ordinal)
                {
                    if !grid.matches(node)
                        || mapped
                            .insert(node["id"].as_str()?.to_owned(), grid.clone())
                            .is_some()
                    {
                        return None;
                    }
                }
            }
        }
        (mapped.len() == grids.len()).then_some(Self(mapped))
    }

    pub fn from_saved(saved: &Saved) -> Self {
        Self::verified(saved).unwrap_or_default()
    }
    fn verified(saved: &Saved) -> Option<Self> {
        let binding = Binding::read(&saved.document)?;
        let asset = saved.assets.get(binding.attachment["id"].as_str()?)?;
        if asset.media_type != "application/zip"
            || asset.name != report::NAME
            || asset.bytes.len() as u64 != binding.attachment["bytes"].as_u64()?
            || format!("{:x}", Sha256::digest(&asset.bytes)) != binding.digest
        {
            return None;
        }
        let report = report::Report::decode(&asset.bytes).ok()?;
        if report.original_media_type != MIME || report.original_sha256 != binding.original {
            return None;
        }
        Some(Self(
            report
                .table_grids
                .into_iter()
                .map(|g| (binding.key(g.ordinal), g))
                .collect(),
        ))
    }
    pub fn for_node(&self, node: &Value) -> Option<&TableGrid> {
        if node["type"] != "table" {
            return None;
        }
        self.0.get(node["id"].as_str()?).filter(|grid| grid.matches(node))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::document_print::source::Media;
    use serde_json::json;

    fn grid() -> TableGrid {
        TableGrid {
            ordinal: 2,
            columns: vec![1, 3],
            rows: vec![3, 1],
            merges: vec![],
        }
    }

    #[test]
    fn merge_geometry_rejects_hidden_content_and_invalid_shapes() {
        let mut g = grid();
        g.merges = vec![TableMerge { row: 0, col: 0, width: 2, height: 2 }];
        assert!(valid_grids(&[g.clone()]));
        assert_eq!(g.merge_at(1, 1), g.merges.first());
        assert!(g.merge_at(2, 0).is_none());
        let mut node = json!({"type":"table","table":{"columns":["anchor", ""],"rows":[["", ""]]}});
        assert!(g.matches(&node));
        node["table"]["rows"][0][1] = json!("content");
        assert!(!g.matches(&node));
        let mut overlapping = g.clone();
        overlapping.merges.push(TableMerge { row: 1, col: 0, width: 2, height: 1 });
        assert!(!valid_grids(&[overlapping]));
        g.merges[0].width = usize::MAX;
        assert!(!valid_grids(&[g]));
        let old = json!({"ordinal":2,"columns":[1,3],"rows":[3,1]});
        assert!(serde_json::from_value::<TableGrid>(old).unwrap().merges.is_empty());
    }

    #[test]
    fn slide_layout_exact_rounding_and_axis_fallback() {
        assert_eq!(sizes(&[1, 3], 100, 2), Some(vec![25, 75]));
        assert_eq!(sizes(&[1, 9999, 1], 5, 3), Some(vec![1, 3, 1]));
        assert_eq!(sizes(&[1, 1, 1], 2, 3), None);
        assert_eq!(sizes(&[1, 0], 200, 2), None);
        assert_eq!(sizes(&[1, 3], 100, 3), None);
        assert_eq!(
            sizes(&[1, 1, 1], i64::MAX, 3).unwrap().iter().sum::<i64>(),
            i64::MAX
        );
        assert!(!valid_grids(&[grid(), grid()]));
        assert!(!valid_grids(&[TableGrid {
            ordinal: 0,
            ..grid()
        }]));
    }

    #[test]
    fn slide_layout_follows_identity_across_moves_and_rejects_foreign_evidence() {
        let original = "e".repeat(64);
        let bytes = report::Report::new(&original, MIME, "Two slides")
            .unwrap()
            .with_table_grids(vec![grid()])
            .unwrap()
            .encode()
            .unwrap();
        let mut doc = json!({"id":"doc","kind":"slides","assets":[
            {"id":"source","hash":original,"origin":"import","mediaType":MIME},
            {"id":"report","name":report::NAME,"mediaType":"application/zip","origin":"import",
             "bytes":bytes.len(),"hash":format!("{:x}",Sha256::digest(&bytes))}
        ],"data":{"slides":[
            {"hidden":true,"nodes":[{"id":"unbound","type":"table"}]},
            {"nodes":[{"id":"source-table","type":"table","table":{"columns":["a","b"],"rows":[["1","2"]]}}]}
        ]}});
        let preview = Layouts::from_review(&doc["data"], &[grid()]).unwrap();
        assert_eq!(
            preview.for_node(&doc["data"]["slides"][1]["nodes"][0]),
            Some(&grid())
        );
        assert!(bind_tables(&mut doc, &[grid()]));
        doc["data"]["slides"].as_array_mut().unwrap().reverse();
        assert_eq!(report_id(&doc), Some("report"));
        let mut saved = Saved {
            document: doc,
            assets: BTreeMap::from([(
                "report".into(),
                Media {
                    name: report::NAME.into(),
                    media_type: "application/zip".into(),
                    bytes,
                },
            )]),
        };
        let layouts = Layouts::from_saved(&saved);
        let slides = &saved.document["data"]["slides"];
        assert_eq!(layouts.for_node(&slides[0]["nodes"][0]), Some(&grid()));
        assert!(layouts.for_node(&slides[1]["nodes"][0]).is_none());
        let mut duplicate = slides[0]["nodes"][0].clone();
        duplicate["id"] = "duplicate".into();
        assert!(layouts.for_node(&duplicate).is_none());
        let replacements = rebased_table_ids(&saved.document, "copy");
        assert_eq!(replacements.len(), 1);
        let mut copy = saved.document.clone();
        copy["id"] = "copy".into();
        let copied = &mut copy["data"]["slides"][0]["nodes"][0];
        copied["id"] = replacements[copied["id"].as_str().unwrap()].clone().into();
        assert_eq!(report_id(&copy), Some("report"));
        assert!(layouts
            .for_node(&copy["data"]["slides"][0]["nodes"][0])
            .is_none());
        std::mem::swap(&mut saved.document, &mut copy);
        assert_eq!(
            Layouts::from_saved(&saved).for_node(&saved.document["data"]["slides"][0]["nodes"][0]),
            Some(&grid())
        );
        std::mem::swap(&mut saved.document, &mut copy);
        saved.document["id"] = "different".into();
        assert!(report_id(&saved.document).is_none());
        saved.document["id"] = "doc".into();
        saved.assets.get_mut("report").unwrap().bytes[0] ^= 1;
        assert!(Layouts::from_saved(&saved).0.is_empty());
    }
}
