//! Bind source formatting to the table created by a reviewed workbook import.
//! A rebased portable copy deliberately loses this binding. Names, display
//! labels and headings never identify the retained source or worksheet.
use sha2::{Digest, Sha256};
use super::Table;
use serde_json::Value;
use std::{collections::BTreeSet, sync::Arc};

pub const MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_SHEETS: usize = 64;

pub fn table_id(document: &str, digest: &str, ordinal: usize) -> String {
    let key = format!("work.xlsx.v1\0{document}\0{digest}\0{ordinal}");
    format!("xlsx-{ordinal}-{:x}", Sha256::digest(key.as_bytes()))
}

pub fn bound_sheet(id: &str, document: &str, digest: &str) -> Option<usize> {
    let (raw, _) = id.strip_prefix("xlsx-")?.split_once('-')?;
    let n = raw.parse::<usize>().ok().filter(|n| (1..=MAX_SHEETS).contains(n))?;
    (table_id(document, digest, n) == id).then_some(n)
}

/// Only worksheets already present in this validated Work revision participate.
/// Workbook metadata binds the tables. The current heading supplies the name
/// used in formulas, after binding. No retained file is opened for calculation.
#[derive(Clone, Debug)]
pub struct Sheets(pub(super) Arc<[(Option<String>, Table)]>);

impl Sheets {
    pub(crate) fn from_document(doc: &Value) -> Option<Self> {
        let mut assets = doc["assets"].as_array()?.iter().filter(|a| a["mediaType"] == MIME);
        let source = assets.next()?;
        if source["origin"] != "import" || assets.next().is_some() { return None; }
        let digest = source["hash"].as_str()?;
        let document = doc["id"].as_str()?;
        let blocks = doc["data"]["blocks"].as_array()?;
        let mut entries = Vec::new();
        let mut ordinals = BTreeSet::new();
        let mut count = 0usize;
        for (i, block) in blocks.iter().enumerate().filter(|(_, b)| b["type"] == "table") {
            let Some(ordinal) = bound_sheet(block["id"].as_str()?, document, digest) else { continue };
            if !ordinals.insert(ordinal) { return None; }
            let width = block["columns"].as_array()?.len();
            let rows = block["rows"].as_array()?;
            if !(1..=30).contains(&width) || rows.len() > 2000
                || rows.iter().any(|r| r.as_array().is_none_or(|v| v.len() != width))
            { return None; }
            count += width * (rows.len() + 1);
            if count > 100_000 { return None; }
            let name = heading(blocks, i);
            entries.push((name, Table { block: Arc::new(block.clone()), slide: None }));
        }
        (!entries.is_empty()).then(|| Self(entries.into()))
    }

    pub fn contains(&self, table: &Table) -> bool {
        self.0.iter().any(|(_, sheet)| sheet.id() == table.id())
    }

    pub fn example(&self, active: &Table) -> Option<String> {
        let mut names = BTreeSet::new();
        let mut duplicates = BTreeSet::new();
        for name in self.0.iter().filter_map(|(name, _)| name.as_ref()) {
            if !names.insert(name.to_lowercase()) { duplicates.insert(name.to_lowercase()); }
        }
        self.0.iter().find_map(|(name, table)| {
            let name = name.as_ref()?;
            (table.id() != active.id() && table.height() > 1 && !duplicates.contains(&name.to_lowercase()))
                .then(|| format!("='{}'!A2", name.replace('\'', "''")))
        })
    }
}

pub(super) fn heading(blocks: &[Value], i: usize) -> Option<String> {
    let heading = blocks.get(i.checked_sub(1)?)?;
    if heading["type"] != "heading" { return None; }
    let mut name = String::new();
    for run in heading["runs"].as_array()? {
        let text = run["text"].as_str()?;
        if name.len() + text.len() > 124 { return None; }
        name.push_str(text);
    }
    tab_key(&name)?;
    Some(name)
}

pub(super) fn tab_key(name: &str) -> Option<String> {
    if name.is_empty() || name.encode_utf16().count() > 31
        || name.starts_with('\'') || name.ends_with('\'')
        || name.chars().any(|c| c.is_control() || "[]:/\\?*".contains(c))
    {
        return None;
    }
    Some(name.to_lowercase())
}
