//! A paragraph keeps its imported layout across edits and moves. A new
//! document or an unrelated original cannot inherit that association.
use sha2::{Digest, Sha256};

pub const MIME: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
pub const MAX_BYTES: usize = 32 * 1024 * 1024;

pub fn block_id(document: &str, digest: &str, ordinal: usize) -> String {
    let key = format!("work.docx.v1\0{document}\0{digest}\0{ordinal}");
    format!("docx-{ordinal}-{:x}", Sha256::digest(key.as_bytes()))
}

/// A Word table remains bound to its original parsed block, document and asset.
pub fn table_id(document:&str,digest:&str,ordinal:usize)->String {
    let key=format!("work.docx.table.v1\0{document}\0{digest}\0{ordinal}");
    format!("docx-table-{ordinal}-{:x}",Sha256::digest(key.as_bytes()))
}
pub fn bound_table(id:&str,document:&str,digest:&str)->Option<usize> {
    let (raw,_)=id.strip_prefix("docx-table-")?.split_once('-')?;
    let ordinal=raw.parse::<usize>().ok().filter(|n|(1..=5000).contains(n))?;
    (table_id(document,digest,ordinal)==id).then_some(ordinal)
}

pub fn rebased_table_ids(doc:&serde_json::Value,destination:&str)->std::collections::BTreeMap<String,String> {
    let mut out=std::collections::BTreeMap::new();
    let Some(id)=doc["id"].as_str() else{return out;};
    let Some(assets)=doc["assets"].as_array() else{return out;};
    let mut originals=assets.iter().filter(|a|a["mediaType"]==MIME && a["origin"]=="import");
    let Some(first)=originals.next() else{return out;};
    let Some(digest)=first["hash"].as_str() else{return out;};
    if originals.next().is_some() {return out;}
    for block in doc["data"]["blocks"].as_array().into_iter().flatten().filter(|b|b["type"]=="table") {
        let Some(old)=block["id"].as_str() else{continue;};
        if let Some(ordinal)=bound_table(old,id,digest) {out.insert(old.to_owned(),table_id(destination,digest,ordinal));}
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub ordinal: usize,
    pub continuation: bool,
}

fn split_key(document: &str, digest: &str, ordinal: usize, fresh: &str) -> Option<String> {
    if fresh.len() != 36
        || !fresh.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
    {
        return None;
    }
    let key = format!("work.docx.split.v1\0{document}\0{digest}\0{ordinal}\0{fresh}");
    Some(format!(
        "docx-split-{ordinal}-{fresh}-{:x}",
        Sha256::digest(key.as_bytes())
    ))
}

/// Repeated splits refer directly to the original paragraph, keeping the ID
/// bounded even if intermediate paragraphs are later deleted.
pub fn continuation_id(
    parent_id: &str,
    document: &str,
    digest: &str,
    fresh: &str,
) -> Option<String> {
    split_key(
        document,
        digest,
        bound_block(parent_id, document, digest)?,
        fresh,
    )
}

pub fn binding(id: &str, document: &str, digest: &str) -> Option<Binding> {
    let tail = id.strip_prefix("docx-")?;
    let split = tail.strip_prefix("split-");
    let (raw, rest) = split.unwrap_or(tail).split_once('-')?;
    let ordinal = raw
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=5000).contains(n))?;
    let expected = if split.is_some() {
        split_key(document, digest, ordinal, rest.get(..36)?)?
    } else {
        block_id(document, digest, ordinal)
    };
    (expected == id).then_some(Binding {
        ordinal,
        continuation: split.is_some(),
    })
}

pub fn bound_block(id: &str, document: &str, digest: &str) -> Option<usize> {
    Some(binding(id, document, digest)?.ordinal)
}

/// Only the reviewed original can supply layout. Asset bytes are verified
/// independently when the preview or exporter obtains the layout itself.
pub(crate) fn for_split(doc: &serde_json::Value, parent: &str, fresh: &str) -> Option<String> {
    let mut sources = doc["assets"]
        .as_array()?
        .iter()
        .filter(|a| a["mediaType"] == MIME && a["origin"] == "import");
    let source = sources.next()?;
    if sources.next().is_some() {
        return None;
    }
    continuation_id(parent, doc["id"].as_str()?, source["hash"].as_str()?, fresh)
}

#[test]
fn word_layout_identity_is_document_source_and_block_specific() {
    let id = block_id("project", "original", 3);
    assert_eq!(bound_block(&id, "project", "original"), Some(3));
    assert_eq!(bound_block(&id, "copy", "original"), None);
    assert_eq!(bound_block(&id, "project", "other"), None);
    assert_eq!(
        bound_block(&id.replace("docx-3-", "docx-4-"), "project", "original"),
        None
    );
}

#[test]
fn word_table_binding_rebases_only_unique_verified_original() {
    let hash="a".repeat(64);let id=table_id("old",&hash,4);
    assert_eq!(bound_table(&id,"old",&hash),Some(4));
    assert_eq!(bound_table(&id,"other",&hash),None);
    let mut doc=serde_json::json!({"id":"old","assets":[{"mediaType":MIME,"origin":"import","hash":hash}],
        "data":{"blocks":[{"id":id,"type":"table"}]}});
    let mapped=rebased_table_ids(&doc,"new");
    assert_eq!(bound_table(&mapped[&id],"new",&hash),Some(4));
    let duplicate=doc["assets"][0].clone();
    doc["assets"].as_array_mut().unwrap().push(duplicate);
    assert!(rebased_table_ids(&doc,"new").is_empty());
}
