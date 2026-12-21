//! Read-only membership and saved metadata subset of three Work catalogs.
//! Item IDs never become paths or display text; this is not document validation.
use super::{digest, Asset, Reader};
use serde::Deserialize;
pub(super) const MAX_WORK_ITEMS: usize = 1000;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Deserialize)]
struct Catalog {
    version: u32,
    items: Vec<Record>,
}
#[derive(Deserialize)]
struct Record {
    item: Item,
}
#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(flatten)]
    fields: serde_json::Map<String, serde_json::Value>,
}

#[derive(PartialEq)]
pub(super) struct Metadata {
    pub(super) title: String,
    pub(super) kind: String,
    pub(super) document_revision: Option<u64>,
}
fn metadata(item: &Item) -> Option<Metadata> {
    // Saved field names/bounds follow src/work/index.mjs restoredRecord and
    // readWorkManifest. Other record fields and actual document bodies remain
    // outside this explicitly labelled comparison subset.
    let fields = &item.fields;
    let title = fields.get("title")?.as_str()?;
    let kind = fields.get("kind")?.as_str()?;
    let document_revision = match fields.get("documentVersion") {
        None if matches!(kind, "dashboard" | "motion" | "document" | "slides")
            && !fields.contains_key("documentRevision") =>
        {
            None
        }
        Some(version)
            if version.as_u64() == Some(2)
                && matches!(
                    kind,
                    "design" | "image" | "slides" | "document" | "video" | "motion"
                ) =>
        {
            Some(
                fields
                    .get("documentRevision")?
                    .as_u64()
                    .filter(|value| *value <= 9_007_199_254_740_991)?,
            )
        }
        _ => return None,
    };
    let limit = if document_revision.is_some() {
        240
    } else {
        160
    };
    if title.trim().is_empty() || title.contains('\0') || title.encode_utf16().count() > limit {
        return None;
    }
    Some(Metadata {
        title: title.into(),
        kind: kind.into(),
        document_revision,
    })
}
pub(super) type Entries = BTreeMap<String, Option<Metadata>>;
fn catalog(bytes: &[u8]) -> Option<Entries> {
    let catalog: Catalog = serde_json::from_slice(bytes).ok()?;
    if catalog.version != 1 || catalog.items.len() > MAX_WORK_ITEMS {
        return None;
    }
    let mut result = BTreeMap::new();
    for row in catalog.items {
        let item_metadata = metadata(&row.item);
        let id = row.item.id;
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => c == b'-',
                _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
            })
            || result.insert(id, item_metadata).is_some()
        {
            return None;
        }
    }
    Some(result)
}

fn describe(
    base_entries: &Entries,
    original_entries: &Entries,
    candidate_entries: &Entries,
) -> String {
    let base: BTreeSet<_> = base_entries.keys().collect();
    let original: BTreeSet<_> = original_entries.keys().collect();
    let candidate: BTreeSet<_> = candidate_entries.keys().collect();
    let original_added: BTreeSet<_> = original.difference(&base).collect();
    let candidate_added: BTreeSet<_> = candidate.difference(&base).collect();
    let shared_added = original_added.intersection(&candidate_added).count();
    let original_removed: BTreeSet<_> = base.difference(&original).collect();
    let candidate_removed: BTreeSet<_> = base.difference(&candidate).collect();
    let shared_removed = original_removed.intersection(&candidate_removed).count();
    let membership = format!("Work catalog membership compared with {} sealed item IDs. Added IDs: {} in the original only, {} in the candidate only, {} on both sides. Removed IDs: {} from the original only, {} from the candidate only, {} from both sides. These counts describe catalog entries. Document contents and files outside the catalogs require separate review.",
        base.len(), original_added.len() - shared_added, candidate_added.len() - shared_added, shared_added,
        original_removed.len() - shared_removed, candidate_removed.len() - shared_removed, shared_removed);
    let (mut unchanged, mut original_only, mut candidate_only, mut identical, mut different) =
        (0, 0, 0, 0, 0);
    let (mut unavailable, mut absent, mut titles, mut references) = (0, 0, 0, 0);
    for (id, base) in base_entries {
        let (Some(left), Some(right)) = (original_entries.get(id), candidate_entries.get(id))
        else {
            absent += 1;
            continue;
        };
        let (Some(base), Some(left), Some(right)) = (base, left, right) else {
            unavailable += 1;
            continue;
        };
        match (left == base, right == base) {
            (true, true) => unchanged += 1,
            (false, true) => original_only += 1,
            (true, false) => candidate_only += 1,
            (false, false) if left == right => identical += 1,
            (false, false) => different += 1,
        }
        if left.title != base.title || right.title != base.title {
            titles += 1;
        }
        if left.kind != base.kind
            || right.kind != base.kind
            || left.document_revision != base.document_revision
            || right.document_revision != base.document_revision
        {
            references += 1;
        }
    }
    format!("{membership}\nSaved titles and document references: {unchanged} unchanged on both sides, {original_only} changed only in the original, {candidate_only} changed only in the candidate, {identical} changed identically on both sides, {different} changed differently on both sides. {titles} items had title changes; {references} had document-reference changes (counts may overlap). {unavailable} unavailable metadata comparisons; {absent} sealed items absent on at least one side. Only existing sealed items with supported metadata on all three sides were compared. This does not validate document contents, establish a merge conflict or authorize restoration.")
}

pub(super) fn compare(
    reader: &mut Reader,
    sealed_stage: &Path,
    candidate_stage: &Path,
    asset: &Asset,
    manifest: &super::Manifest,
) -> Option<String> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let bytes = reader
        .bytes(&sealed_stage.join(&asset.destination), LIMIT)
        .ok()?;
    if bytes.len() as u64 != asset.bytes || digest(&bytes) != asset.sha256 {
        return None;
    }
    let base = catalog(&bytes)?;
    let original_path = reader.root.join(&asset.path);
    let original = catalog(&reader.bytes(&original_path, LIMIT).ok()?)?;
    let candidate = catalog(
        &reader
            .bytes(&candidate_stage.join(&asset.destination), LIMIT)
            .ok()?,
    )?;
    let mut text = describe(&base, &original, &candidate);
    text.push_str(&super::work_item_review::inspect(
        reader,
        sealed_stage,
        candidate_stage,
        manifest,
        &base,
        &original,
        &candidate,
    ));
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_ids_compare_titles_and_document_heads_on_both_branches() {
        let bytes = |rows: Vec<serde_json::Value>| {
            serde_json::to_vec(&serde_json::json!({"version":1,"items":rows})).unwrap()
        };
        let row = |i: u32, title: &str, revision: u64| serde_json::json!({"item":{"id":format!("00000000-0000-0000-0000-{i:012x}"),"title":title,"kind":"document","documentVersion":2,"documentRevision":revision}});
        let base = bytes((1..=7).map(|i| row(i, "Saved", 1)).collect());
        let original = bytes(vec![
            row(1, "Renamed", 1),
            row(2, "Saved", 1),
            row(3, "Same edit", 2),
            row(4, "Left edit", 1),
            row(5, "Saved", 1),
            row(6, "Saved", 1),
            row(7, "Saved", 1),
        ]);
        let mut unsupported = row(6, "Saved", 1);
        unsupported["item"]["documentRevision"] = serde_json::json!(null);
        let candidate = bytes(vec![
            row(1, "Saved", 1),
            row(2, "Saved", 2),
            row(3, "Same edit", 2),
            row(4, "Right edit", 3),
            row(5, "Saved", 1),
            unsupported,
        ]);
        let text = describe(
            &catalog(&base).unwrap(),
            &catalog(&original).unwrap(),
            &catalog(&candidate).unwrap(),
        );
        assert!(text.contains("Saved titles and document references: 1 unchanged on both sides, 1 changed only in the original, 1 changed only in the candidate, 1 changed identically on both sides, 1 changed differently on both sides"));
        assert!(text.contains("3 items had title changes; 3 had document-reference changes"));
        assert!(text.contains(
            "1 unavailable metadata comparisons; 1 sealed items absent on at least one side"
        ));
        assert!(!text.contains("00000000"));
        assert!(!text.contains("Left edit"));
    }
    #[test]
    fn unknown_fields_remain_unknown_and_title_limits_follow_saved_js_strings() {
        let parse = |item: serde_json::Value| {
            catalog(
                &serde_json::to_vec(&serde_json::json!({"version":1,"items":[{"item":item}]}))
                    .unwrap(),
            )
            .unwrap()
            .into_values()
            .next()
            .unwrap()
        };
        let id = "00000000-0000-0000-0000-000000000001";
        assert!(parse(serde_json::json!({"id":id})).is_none());
        assert!(parse(serde_json::json!({"id":id,"title":"Legacy","kind":"dashboard"})).is_some());
        assert!(parse(serde_json::json!({"id":id,"title":"Saved","kind":"document","documentVersion":2,"documentRevision":9007199254740992u64})).is_none());
        assert!(parse(serde_json::json!({"id":id,"title":"\u{1f9ed}".repeat(120),"kind":"document","documentVersion":2,"documentRevision":0})).is_some());
        assert!(parse(serde_json::json!({"id":id,"title":"\u{1f9ed}".repeat(121),"kind":"document","documentVersion":2,"documentRevision":0})).is_none());
    }
    #[test]
    fn catalog_membership_counts_both_branches_and_rejects_duplicate_ids() {
        let catalog = |indexes: &[u32]| {
            let rows: Vec<_> = indexes.iter().map(|i| serde_json::json!({"item":{"id":format!("00000000-0000-0000-0000-{i:012x}")}})).collect();
            serde_json::to_vec(&serde_json::json!({"version":1,"items":rows})).unwrap()
        };
        let text = describe(
            &super::catalog(&catalog(&[1, 2, 3, 4])).unwrap(),
            &super::catalog(&catalog(&[1, 3, 5, 7])).unwrap(),
            &super::catalog(&catalog(&[1, 2, 6, 7])).unwrap(),
        );
        assert!(text.contains(
            "Added IDs: 1 in the original only, 1 in the candidate only, 1 on both sides"
        ));
        assert!(text.contains(
            "Removed IDs: 1 from the original only, 1 from the candidate only, 1 from both sides"
        ));
        assert!(super::catalog(&catalog(&[1, 1])).is_none());
    }
}
