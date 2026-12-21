//! Export only completed pairs that agree in both saved projections.
//! Retained metadata alone can omit the files and sources of older prompts.
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet},io::{self,Write}};

pub struct Dataset<'a> {
    visible: BTreeMap<&'a str, (usize, &'a Value)>,
    ordered: Vec<Option<(usize, &'a Value)>>,
    replies: BTreeMap<String, usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CuratedCounts {
    pub pairs: usize,
    pub skipped_messages: usize,
    pub duplicate_pairs: usize,
    pub credential_pairs: usize,
}

#[derive(Serialize)]
struct Pair<'a> {
    messages: [Message<'a>;2],
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'static str,
    content: &'a str,
}

struct BoundedOutput<'a>(&'a mut Vec<u8>);

impl Write for BoundedOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > super::EXPORT_LIMIT.saturating_sub(self.0.len()) {
            return Err(io::Error::other("dataset exceeds serialized size limit"));
        }
        self.0.try_reserve(bytes.len()).map_err(io::Error::other)?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn plain(row: &Value) -> bool {
    row["outcome"] == "completed"
        && row.as_object().is_some_and(|obj| {
            obj.iter().all(|(key, v)| match key.as_str() {
                "id" | "role" | "at" | "turnId" | "outcome" | "text" => v.is_string(),
                "captureTruncated" | "contextTruncated" | "truncated" => v == false,
                "files" | "images" | "annotations" | "sources" => {
                    v.as_array().is_some_and(Vec::is_empty)
                }
                _ => false,
            })
        })
}

impl<'a> Dataset<'a> {
    pub fn new(messages: &'a [Value]) -> Option<Self> {
        if messages.len() > 25_000 {
            return None;
        }
        let mut visible = BTreeMap::new();
        for (index, m) in messages.iter().enumerate() {
            let id = m["id"].as_str().filter(|s| !s.trim().is_empty())?;
            if visible.insert(id, (index, m)).is_some() {
                return None;
            }
        }
        Some(Self {
            visible,
            ordered: Vec::new(),
            replies: BTreeMap::new(),
        })
    }

    pub fn observe(&mut self, id: &str, role: &str, text: &str, meta: &Value) -> Option<()> {
        if self.ordered.len() >= 25_000 || meta["id"] != id || meta["role"] != role {
            return None;
        }
        if role == "assistant" {
            if let Some(turn) = meta["turnId"].as_str() {
                *self.replies.entry(turn.to_owned()).or_default() += 1;
            }
        }
        let visible = self.visible.remove(id);
        if visible.is_some_and(|(_, m)| m["role"] != role) {
            return None;
        }
        self.ordered.push(visible.filter(|(_, m)| {
            plain(meta)
                && plain(m)
                && meta["captureTruncated"] == false
                && meta["at"].is_string()
                && meta["at"] == m["at"]
                && meta["turnId"] == m["turnId"]
                && m["text"] == text
                && !text.trim().is_empty()
                && !text.contains('\0')
                && meta.get("text").is_none_or(|v| v == text)
        }));
        Some(())
    }

    /// Returns the pair count and the number of excluded history rows.
    pub fn render(self, out: &mut Vec<u8>) -> Option<(usize, usize)> {
        let counts = self.render_curated(out)?;
        Some((counts.pairs,counts.skipped_messages))
    }

    pub fn render_curated(self, out: &mut Vec<u8>) -> Option<CuratedCounts> {
        if !self.visible.is_empty() || !out.is_empty() {
            return None;
        }
        let mut pairs = 0;
        let mut duplicate_pairs = 0;
        let mut credential_pairs = 0;
        let mut seen = BTreeSet::new();
        for window in self.ordered.windows(2) {
            let [Some((i, u)), Some((j, a))] = window else {
                continue;
            };
            let id = u["id"].as_str()?;
            if *j != *i + 1
                || u["role"] != "user"
                || a["role"] != "assistant"
                || u.get("turnId").is_some_and(|turn| turn != id)
                || a["turnId"] != id
                || self.replies.get(id) != Some(&1)
            {
                continue;
            }
            let user = u["text"].as_str()?;
            let assistant = a["text"].as_str()?;
            if super::archive::possible_credential(user) || super::archive::possible_credential(assistant) {
                credential_pairs += 1;
                continue;
            }
            if !seen.insert((user,assistant)) {
                duplicate_pairs += 1;
                continue;
            }
            let row = Pair { messages: [
                Message { role: "user", content: user },
                Message { role: "assistant", content: assistant },
            ] };
            let mut writer = BoundedOutput(&mut *out);
            serde_json::to_writer(&mut writer,&row).ok()?;
            writer.write_all(b"\n").ok()?;
            pairs += 1;
        }
        Some(CuratedCounts { pairs, skipped_messages: self.ordered.len() - 2 * pairs, duplicate_pairs, credential_pairs })
    }
}

const PAIR_PAGE: usize = 20;
const PREVIEW_BYTES: usize = 4096;
const MAX_PAIRS: usize = 12_500;

#[derive(Clone)]
pub struct DatasetPairPage {
    pub total: usize,
    pub offset: usize,
    pub pairs: Vec<DatasetPairPreview>,
}

#[derive(Clone)]
pub struct DatasetPairPreview {
    pub index: usize,
    pub digest: [u8;32],
    pub user: String,
    pub assistant: String,
    pub user_shortened: bool,
    pub assistant_shortened: bool,
}

fn candidate_lines(payload: &[u8], count: usize) -> Option<impl Iterator<Item=&[u8]>> {
    if payload.len() > super::EXPORT_LIMIT || count > MAX_PAIRS
        || payload.is_empty() != (count == 0)
        || !payload.is_empty() && !payload.ends_with(b"\n")
        || payload.split(|byte| *byte == b'\n').count() != count + 1
    {
        return None;
    }
    Some(payload.split(|byte| *byte == b'\n').take(count))
}

fn preview(text: &str) -> (String,bool) {
    let mut end = text.len().min(PREVIEW_BYTES);
    while !text.is_char_boundary(end) { end -= 1; }
    (text[..end].to_owned(),end != text.len())
}

/// Only the bounded page of already screened pairs is materialized. The
/// digest binds the entire canonical JSONL line, including unshown content.
pub fn pair_page(payload: &[u8], count: usize, offset: usize) -> Option<DatasetPairPage> {
    if offset >= count && !(offset == 0 && count == 0) { return None; }
    let mut pairs = Vec::new();
    for (index,line) in candidate_lines(payload,count)?.enumerate().skip(offset).take(PAIR_PAGE) {
        let row: Value = serde_json::from_slice(line).ok()?;
        let messages = row["messages"].as_array()?;
        let [user,assistant] = messages.as_slice() else { return None; };
        if user["role"] != "user" || assistant["role"] != "assistant" { return None; }
        let (user,user_shortened) = preview(user["content"].as_str()?);
        let (assistant,assistant_shortened) = preview(assistant["content"].as_str()?);
        pairs.push(DatasetPairPreview { index,digest:Sha256::digest(line).into(),
            user,assistant,user_shortened,assistant_shortened });
    }
    Some(DatasetPairPage { total:count,offset,pairs })
}

/// One bounded, UTF-8-safe segment from each message of an already-screened
/// pair. The digest covers the complete canonical line, not the shown segment.
#[derive(Clone)]
pub struct DatasetPairChunk {
    pub index: usize,
    pub digest: [u8; 32],
    pub part: usize,
    pub user: String,
    pub assistant: String,
    pub has_next: bool,
}

fn message_chunk(text: &str, part: usize) -> Option<(String, bool)> {
    if part > super::EXPORT_LIMIT / (PREVIEW_BYTES - 3) + 1 { return None; }
    let mut start = 0;
    for _ in 0..part {
        if start == text.len() { return Some((String::new(), false)); }
        let mut end = (start + PREVIEW_BYTES).min(text.len());
        while !text.is_char_boundary(end) { end -= 1; }
        start = end;
    }
    let mut end = (start + PREVIEW_BYTES).min(text.len());
    while !text.is_char_boundary(end) { end -= 1; }
    Some((text[start..end].to_owned(), end < text.len()))
}

pub fn pair_chunk(payload: &[u8], count: usize, index: usize, digest: [u8; 32], part: usize) -> Option<DatasetPairChunk> {
    let line = candidate_lines(payload, count)?.nth(index)?;
    if <[u8; 32]>::from(Sha256::digest(line)) != digest { return None; }
    let row: Value = serde_json::from_slice(line).ok()?;
    let [user, assistant] = row["messages"].as_array()?.as_slice() else { return None; };
    if user["role"] != "user" || assistant["role"] != "assistant" { return None; }
    let (user, user_next) = message_chunk(user["content"].as_str()?, part)?;
    let (assistant, assistant_next) = message_chunk(assistant["content"].as_str()?, part)?;
    if part > 0 && user.is_empty() && assistant.is_empty() { return None; }
    Some(DatasetPairChunk { index, digest, part, user, assistant, has_next: user_next || assistant_next })
}

/// Search only the already-screened canonical candidate lines. Results retain
/// identities, never message text, and are capped independently of input size.
#[derive(Clone)]
pub struct DatasetSearch {
    pub hits: Vec<(usize, [u8;32])>,
    pub truncated: bool,
}

pub fn search_pairs(payload: &[u8], count: usize, query: &str) -> Option<DatasetSearch> {
    const MAX_QUERY: usize = 128;
    const MAX_HITS: usize = 100;
    if query.is_empty() || query.len() > MAX_QUERY || query.chars().any(char::is_control) { return None; }
    let mut hits = Vec::new();
    let mut truncated = false;
    for (index, line) in candidate_lines(payload,count)?.enumerate() {
        let row: Value = serde_json::from_slice(line).ok()?;
        let [user, assistant] = row["messages"].as_array()?.as_slice() else { return None; };
        if user["role"] != "user" || assistant["role"] != "assistant" { return None; }
        let user = user["content"].as_str()?;
        let assistant = assistant["content"].as_str()?;
        if user.contains(query) || assistant.contains(query) {
            if hits.len() == MAX_HITS { truncated=true; break; }
            hits.push((index,Sha256::digest(line).into()));
        }
    }
    Some(DatasetSearch { hits, truncated })
}

/// Remove only uniquely identified original candidates. Every requested
/// omission must match its complete line digest before any output is used.
pub fn exclude_pairs(payload: &[u8], count: usize,
    omitted: &[(usize,[u8;32])], out: &mut Vec<u8>,
) -> Option<()> {
    if !out.is_empty() || omitted.len() > count { return None; }
    let mut requested = BTreeMap::new();
    for &(index,digest) in omitted {
        if index >= count || requested.insert(index,digest).is_some() { return None; }
    }
    for (index,line) in candidate_lines(payload,count)?.enumerate() {
        if let Some(expected) = requested.remove(&index) {
            if <[u8;32]>::from(Sha256::digest(line)) != expected { return None; }
            continue;
        }
        let mut writer = BoundedOutput(&mut *out);
        writer.write_all(line).ok()?;
        writer.write_all(b"\n").ok()?;
    }
    requested.is_empty().then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pair(id: &str) -> [Value; 2] {
        [
            json!({"id":id,"role":"user","at":"t","text":"hello\n\"world\"","files":[],"outcome":"completed"}),
            json!({"id":format!("a{id}"),"role":"assistant","turnId":id,"at":"t","text":"✓","outcome":"completed"}),
        ]
    }

    fn export(rows: &[Value]) -> ((usize, usize), String) {
        let mut data = Dataset::new(rows).unwrap();
        for row in rows {
            let mut meta = row.clone();
            meta.as_object_mut().unwrap().remove("files");
            meta["captureTruncated"] = json!(false);
            data.observe(
                row["id"].as_str().unwrap(),
                row["role"].as_str().unwrap(),
                row["text"].as_str().unwrap(),
                &meta,
            )
            .unwrap();
        }
        let mut out = vec![];
        (
            data.render(&mut out).unwrap(),
            String::from_utf8(out).unwrap(),
        )
    }

    #[test]
    fn one_line_per_pair_with_only_message_text() {
        let mut second = pair("v");
        second[1]["text"] = json!("different");
        let (counts, text) = export(&[pair("u"), second].concat());
        assert_eq!(counts, (2, 0));
        assert_eq!(text.lines().count(), 2);
        for (line, reply) in text.lines().zip(["✓","different"]) {
            assert_eq!(
                serde_json::from_str::<Value>(line).unwrap(),
                json!({"messages":[{"role":"user","content":"hello\n\"world\""},{"role":"assistant","content":reply}]})
            );
        }
    }

    #[test]
    fn cannot_join_across_hidden_rows_or_divergent_snapshots() {
        let rows = pair("u");
        for case in ["gap", "changed", "truncated", "older"] {
            let mut data = Dataset::new(if case == "older" { &[] } else { &rows[..] }).unwrap();
            let user = json!({"id":"u","role":"user","at":"t","outcome":"completed","captureTruncated":case=="truncated"});
            let body = if case == "changed" {
                "different"
            } else {
                rows[0]["text"].as_str().unwrap()
            };
            data.observe("u", "user", body, &user).unwrap();
            if case == "gap" {
                data.observe("s", "system", "private", &json!({"id":"s","role":"system"}))
                    .unwrap();
            }
            let mut reply = rows[1].clone();
            reply["captureTruncated"] = json!(false);
            data.observe("au", "assistant", rows[1]["text"].as_str().unwrap(), &reply)
                .unwrap();
            let mut out = Vec::new();
            assert_eq!(
                data.render(&mut out),
                Some((0, if case == "gap" { 3 } else { 2 }))
            );
            assert!(out.is_empty());
        }
    }
    #[test]
    fn rejects_partial_media_and_ambiguous_pairs() {
        for (index, key, value) in [
            (0, "files", json!(["secret"])),
            (1, "outcome", json!("interrupted")),
            (0, "contextTruncated", json!(true)),
            (1, "turnId", json!("other")),
            (1, "text", json!(" ")),
        ] {
            let mut rows = pair("u");
            rows[index][key] = value;
            assert_eq!(export(&rows), ((0, 2), String::new()));
        }
        let mut rows = pair("u").to_vec();
        let mut extra = rows[1].clone();
        extra["id"] = json!("extra");
        rows.push(extra);
        rows.extend(pair("v"));
        assert_eq!(export(&rows).0, (1, 3));
        assert!(Dataset::new(&[pair("u"), pair("u")].concat()).is_none());
    }

    #[test]
    fn curated_pairs_skip_exact_duplicates_and_credential_like_text() {
        let mut sensitive = pair("s");
        sensitive[0]["text"] = json!("Authorization: Bearer abcdefghi123");
        let mut changed = pair("d");
        changed[1]["text"] = json!("different");
        let rows = [pair("u"),pair("v"),sensitive,changed].concat();
        let mut data = Dataset::new(&rows).unwrap();
        for row in &rows {
            let mut meta = row.clone();
            meta["captureTruncated"] = json!(false);
            data.observe(row["id"].as_str().unwrap(),row["role"].as_str().unwrap(),
                row["text"].as_str().unwrap(),&meta).unwrap();
        }
        let mut out = Vec::new();
        let counts = data.render_curated(&mut out).unwrap();
        assert_eq!(counts,CuratedCounts { pairs:2, skipped_messages:4,
            duplicate_pairs:1, credential_pairs:1 });
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains("Bearer"));
        assert_eq!(text.lines().count(),2);
    }

    #[test]
    fn serialized_output_never_exceeds_cap() {
        let mut out = vec![0;super::super::EXPORT_LIMIT-1];
        let mut writer = BoundedOutput(&mut out);
        assert!(writer.write_all(b"xx").is_err());
        assert_eq!(out.len(),super::super::EXPORT_LIMIT-1);
    }

    #[test]
    fn curated_pair_pages_and_exclusion_bind_full_original_lines() {
        let mut source = Vec::new();
        for index in 0..21 {
            let mut pair = pair(&index.to_string());
            pair[1]["text"] = json!(if index == 0 {
                format!("{}🧭hidden","x".repeat(4095))
            } else { format!("reply {index}") });
            source.extend(pair);
        }
        let ((count,_),jsonl) = export(&source);
        assert_eq!(count,21);
        let first = pair_page(jsonl.as_bytes(),count,0).unwrap();
        assert_eq!((first.offset,first.total,first.pairs.len()),(0,21,20));
        assert!(first.pairs[0].assistant_shortened);
        assert_eq!(first.pairs[0].assistant.len(),4095);
        let last = pair_page(jsonl.as_bytes(),count,20).unwrap();
        assert_eq!(last.pairs[0].index,20);

        let omitted = [(first.pairs[0].index,first.pairs[0].digest),
            (last.pairs[0].index,last.pairs[0].digest)];
        let mut out = Vec::new();
        exclude_pairs(jsonl.as_bytes(),count,&omitted,&mut out).unwrap();
        assert_eq!(out.iter().filter(|byte| **byte == b'\n').count(),19);
        assert!(!String::from_utf8(out).unwrap().contains("hidden"));

        let changed = jsonl.replace("hidden","change");
        let changed_page = pair_page(changed.as_bytes(),count,0).unwrap();
        assert_eq!(changed_page.pairs[0].assistant,first.pairs[0].assistant);
        assert_ne!(changed_page.pairs[0].digest,first.pairs[0].digest);
        assert!(exclude_pairs(changed.as_bytes(),count,&omitted,&mut Vec::new()).is_none());
        assert!(exclude_pairs(jsonl.as_bytes(),count,&[omitted[0],omitted[0]],&mut Vec::new()).is_none());
        assert!(pair_page(jsonl.as_bytes(),count,count).is_none());

        let mut all = first.pairs.iter().map(|p|(p.index,p.digest)).collect::<Vec<_>>();
        all.push((last.pairs[0].index,last.pairs[0].digest));
        let mut empty = Vec::new();
        exclude_pairs(jsonl.as_bytes(),count,&all,&mut empty).unwrap();
        assert!(empty.is_empty());
    }
}

#[cfg(test)]
#[test]
fn full_pair_chunks_are_bounded_utf8_and_digest_bound() {
    let user = "é".repeat(3000);
    let line = serde_json::json!({"messages":[{"role":"user","content":user},{"role":"assistant","content":"ok"}]}).to_string();
    let digest: [u8;32] = Sha256::digest(line.as_bytes()).into();
    let payload = format!("{line}\n");
    let first = pair_chunk(payload.as_bytes(), 1, 0, digest, 0).unwrap();
    let second = pair_chunk(payload.as_bytes(), 1, 0, digest, 1).unwrap();
    assert!(first.user.len() <= PREVIEW_BYTES && first.has_next);
    assert_eq!(format!("{}{}", first.user, second.user), user);
    assert!(second.assistant.is_empty() && !second.has_next);
    assert!(pair_chunk(payload.as_bytes(), 1, 0, [0;32], 0).is_none());
    assert!(pair_chunk(payload.as_bytes(), 1, 0, digest, 2).is_none());
    assert!(pair_chunk(payload.as_bytes(), 1, 0, digest, usize::MAX).is_none());
}

#[cfg(test)]
#[test]
fn candidate_search_is_bounded_and_uses_complete_screened_text() {
    let line = serde_json::json!({"messages":[{"role":"user","content":format!("{}needle", "x".repeat(5000))},{"role":"assistant","content":"yes"}]}).to_string();
    let payload = format!("{line}\n").repeat(101);
    let found = search_pairs(payload.as_bytes(),101,"needle").unwrap();
    assert_eq!(found.hits.len(),100);
    assert!(found.truncated);
    assert_eq!(found.hits[0].0,0);
    assert_eq!(found.hits[0].1, <[u8;32]>::from(Sha256::digest(line.as_bytes())));
    assert!(search_pairs(payload.as_bytes(),101,"").is_none());
    assert!(search_pairs(payload.as_bytes(),101,&"a".repeat(129)).is_none());
    assert!(search_pairs(payload.as_bytes(),101,"\n").is_none());
    assert!(!search_pairs(payload.as_bytes(),101,"NEEDLE").unwrap().truncated);
}
