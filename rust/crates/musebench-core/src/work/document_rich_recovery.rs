//! Private single-block state. The caller must authenticate and decrypt before decoding.
use super::*;
use sha2::{Digest, Sha256};

const LIMIT: usize = 128 * 1024;
const BASE_LIMIT: usize = 256 * 1024;
const V2_LIMIT: usize = 192 * 1024;
const V2_SIZE: &str = "The draft and its original block exceed the recovery limit. Save the block to keep these changes.";
const SIZE: &str = "Draft exceeds the 128 KiB recovery limit. Save the block to keep these changes.";
const INVALID: &str = "The recovery copy does not match this block.";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    base: [u8; 32],
    kind: Kind,
    lines: Vec<Line>,
    active: usize,
    label: String,
    url: String,
}

impl Draft {
    fn base_hash(&self) -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, self.before.as_ref()).map_err(|_| INVALID)?;
        Ok(hash.finalize().into())
    }

    pub fn recovery_bytes(&self, fields: &Fields, label: &str, url: &str) -> Result<Option<Vec<u8>>> {
        if self.before != fields.block { return Err(INVALID); }
        let original = Self::open(fields).ok_or(INVALID)?;
        if self.kind == original.kind && self.lines == original.lines && self.source() == (label, url) {
            return Ok(None);
        }
        let bytes = serde_json::to_vec(&Snapshot {
            base: self.base_hash()?, kind: self.kind, lines: self.lines.clone(), active: self.active,
            label: label.to_owned(), url: url.to_owned(),
        }).map_err(|_| INVALID)?;
        if bytes.len() > LIMIT { return Err(SIZE); }
        Ok(Some(bytes))
    }

    /// The encrypted v2 checkpoint carries the exact original normalized
    /// block, so a later journal-pruning operation cannot strand this draft.
    pub fn recovery_bytes_v2(&self, fields: &Fields, label: &str, url: &str) -> Result<Option<Vec<u8>>> {
        use std::io::Write;
        let Some(draft) = self.recovery_bytes(fields, label, url)? else { return Ok(None); };

        let base = serde_json::to_vec(fields.block.as_ref()).map_err(|_| INVALID)?;
        if base.len() > BASE_LIMIT { return Err(V2_SIZE); }
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&(base.len() as u32).to_le_bytes()).map_err(|_| INVALID)?;
        encoder.write_all(&base).map_err(|_| INVALID)?;
        encoder.write_all(&draft).map_err(|_| INVALID)?;
        let bytes = encoder.finish().map_err(|_| INVALID)?;
        if bytes.len() > V2_LIMIT { return Err(V2_SIZE); }
        Ok(Some(bytes))
    }

    /// Accept only an authenticated v2 payload. The owner has already checked
    /// the profile and original item/revision/snapshot/block binding.
    /// When the original block is still available, check it independently.
    pub fn recover_v2(block: &str, current: Option<&Fields>, bytes: &[u8]) -> Result<(Self, String, String)> {
        use std::io::Read;
        if bytes.len() > V2_LIMIT { return Err(V2_SIZE); }
        let mut decoder = flate2::bufread::ZlibDecoder::new(bytes);
        let mut plain = Vec::new();
        (&mut decoder).take((4 + BASE_LIMIT + LIMIT + 1) as u64)
            .read_to_end(&mut plain).map_err(|_| INVALID)?;
        if !decoder.get_ref().is_empty() || plain.len() > 4 + BASE_LIMIT + LIMIT {
            return Err(INVALID);
        }
        let size = u32::from_le_bytes(plain.get(..4).ok_or(INVALID)?.try_into().map_err(|_| INVALID)?) as usize;
        if size > BASE_LIMIT { return Err(INVALID); }
        let base: Value = serde_json::from_slice(plain.get(4..4+size).ok_or(INVALID)?).map_err(|_| INVALID)?;
        if base["id"].as_str() != Some(block)
            || current.is_some_and(|fields| fields.block.as_ref() != &base)
        { return Err(INVALID); }
        let fields = Fields::new(&base).ok_or(INVALID)?;
        Self::recover(&fields, plain.get(4+size..).ok_or(INVALID)?)
    }
    pub fn recover(fields: &Fields, bytes: &[u8]) -> Result<(Self, String, String)> {
        if bytes.len() > LIMIT { return Err(SIZE); }
        let saved: Snapshot = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let mut draft = Self::open(fields).ok_or(INVALID)?;
        if saved.base != draft.base_hash()? || saved.active >= saved.lines.len()
            || saved.lines.len() > MAX_ITEMS
            || !matches!(saved.kind, Kind::List(_)) && saved.lines.len() != 1
            || matches!(saved.kind, Kind::Heading(n) if !(1..=6).contains(&n))
        {
            return Err(INVALID);
        }
        let mut allowed: std::collections::BTreeSet<&str> =
            draft.lines.iter().filter_map(|l| l.id.as_deref()).collect();
        for line in &saved.lines {
            if line.id.as_deref().is_some_and(|id| !allowed.remove(id))
                || line.runs.len() > MAX_RUNS
                || line.runs.iter().any(|r| r.text.encode_utf16().count() > MAX_RUN)
            {
                return Err(INVALID);
            }
        }
        draft.kind = saved.kind;
        draft.active = saved.active;
        draft.lines = saved.lines;
        // Source fields can still be incomplete. Save validates them through prepare_edit.
        Ok((draft, saved.label, saved.url))
    }
}

#[cfg(test)]
#[test]
fn work_rich_recovery_round_trip_preserves_runs_items_and_incomplete_source() {
    let mut value = json!({"id":"a","type":"paragraph","runs":[{"text":"Old","italic":true}]});
    let fields = Fields::new(&value).unwrap();
    let mut draft = Draft::open(&fields).unwrap();
    assert!(draft.recovery_bytes(&fields, "", "").unwrap().is_none());
    draft.set_kind(Kind::List(true)).unwrap();
    draft.list(ListAction::Insert, 0).unwrap();
    draft.input("🧭", 4).unwrap();
    draft.format(0..4, Some(Mark::Bold)).unwrap();
    let bytes = draft.recovery_bytes(&fields, "source", "https:/").unwrap().unwrap();
    let (back, label, url) = Draft::recover(&fields, &bytes).unwrap();
    assert_eq!(back.lines, draft.lines);
    assert_eq!(back.kind(), draft.kind());
    assert_eq!(back.index(), draft.index());
    assert!(back.edit(&label, &url).is_err());
    assert!(back.edit(&label, "https://example.org").is_ok());
    value["runs"][0]["text"] = "changed".into();
    assert!(Draft::recover(&Fields::new(&value).unwrap(), &bytes).is_err());
    assert!(Draft::recover(&fields, &bytes[..bytes.len()-1]).is_err());
    assert!(draft.recovery_bytes(&fields, &"x".repeat(LIMIT), "").is_err());
}



#[cfg(test)]
#[test]
fn work_rich_recovery_v2_retains_bound_base_without_source_revision() {
    use std::io::{Read, Write};

    let original = json!({"id":"a","type":"paragraph","runs":[{"text":"Original","italic":true}]});
    let fields = Fields::new(&original).unwrap();
    let mut draft = Draft::open(&fields).unwrap();
    draft.input("Recovered 🧭", "Recovered 🧭".len()).unwrap();
    draft.format(0..9, Some(Mark::Bold)).unwrap();
    let bytes = draft.recovery_bytes_v2(&fields, "Local label", "https:/").unwrap().unwrap();

    // None represents a pruned historical source. The authenticated embedded
    // base still binds this exact block and reproduces its complete draft.
    let (restored, label, url) = Draft::recover_v2("a", None, &bytes).unwrap();
    assert_eq!(restored.lines, draft.lines);
    assert_eq!(restored.kind(), draft.kind());
    assert_eq!(restored.index(), draft.index());
    assert_eq!(label, "Local label");
    assert_eq!(url, "https:/");
    assert!(Draft::recover_v2("other", None, &bytes).is_err());

    let changed = json!({"id":"a","type":"paragraph","runs":[{"text":"Altered","italic":true}]});
    let changed_fields = Fields::new(&changed).unwrap();
    assert!(Draft::recover_v2("a", Some(&changed_fields), &bytes).is_err());

    // Simulate a malformed decrypted v2 payload: the block still has the
    // correct ID but its embedded original text no longer matches the draft's
    // authenticated base digest. The reader must refuse this even without
    // the historical snapshot to compare.
    let mut payload = Vec::new();
    flate2::bufread::ZlibDecoder::new(bytes.as_slice()).read_to_end(&mut payload).unwrap();
    let size = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    let changed_base = serde_json::to_vec(&changed).unwrap();
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&(changed_base.len() as u32).to_le_bytes()).unwrap();
    encoder.write_all(&changed_base).unwrap();
    encoder.write_all(&payload[4+size..]).unwrap();
    let tampered = encoder.finish().unwrap();
    assert!(Draft::recover_v2("a", None, &tampered).is_err());

    // The pre-existing v1 codec still uses the original fields.
    let v1 = draft.recovery_bytes(&fields, "Local label", "https:/").unwrap().unwrap();
    assert_eq!(Draft::recover(&fields, &v1).unwrap().0.lines, draft.lines);
    assert!(Draft::recover(&changed_fields, &v1).is_err());
}

#[cfg(test)]
#[test]
fn work_rich_recovery_rejects_oversized_and_trailing_payloads() {
    use std::io::Write;

    let original = json!({"id":"a","type":"paragraph","runs":[{"text":"Original"}]});
    let fields = Fields::new(&original).unwrap();
    let mut draft = Draft::open(&fields).unwrap();
    draft.input("Edited", 6).unwrap();
    let mut bytes = draft.recovery_bytes_v2(&fields, "", "").unwrap().unwrap();
    bytes.push(0);
    assert!(Draft::recover_v2("a", Some(&fields), &bytes).is_err());
    assert!(Draft::recover_v2("a", None, &vec![0; V2_LIMIT + 1]).is_err());
    assert!(Draft::recover(&fields, &vec![0; LIMIT + 1]).is_err());

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&vec![0; 4 + BASE_LIMIT + LIMIT + 1]).unwrap();
    let expanded = encoder.finish().unwrap();
    assert!(expanded.len() <= V2_LIMIT);
    assert!(Draft::recover_v2("a", None, &expanded).is_err());
}
