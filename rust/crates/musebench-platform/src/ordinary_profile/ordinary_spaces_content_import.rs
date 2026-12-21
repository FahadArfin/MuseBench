use super::*;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, time::Instant};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ROWS: usize = 10_000;
const MAX_REVISION: u64 = 9_007_199_254_740_991;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchiveContent {
    format: String,
    version: u32,
    purpose: String,
    pub(super) rooms: Vec<ArchiveRoom>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchiveRoom {
    // Derived only from the validated top-level format version, never from
    // room data supplied by an archive.
    #[serde(skip)]
    pub(super) preserve_order: bool,
    #[serde(skip)]
    preview: PreviewIndex,
    pub(super) room: RoomHeader,
    pub(super) pages: Vec<ArchivePage>,
    pub(super) revisions: Vec<ArchiveRevision>,
    pub(super) comments: Vec<ArchiveComment>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct RoomHeader {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) created_at: String,
}

// Require the archive fields even where their content is JSON null.
fn nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where D: Deserializer<'de>, T: Deserialize<'de> {
    Option::<T>::deserialize(deserializer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct ArchivePage {
    pub(super) id: String,
    pub(super) title: String,
    #[serde(rename = "type")]
    pub(super) kind: String,
    #[serde(deserialize_with = "nullable")]
    pub(super) body: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub(super) artifact: Option<Value>,
    pub(super) revision: u64,
    pub(super) updated_at: String,
    pub(super) author: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct ArchiveRevision {
    pub(super) page_id: String,
    pub(super) title: String,
    #[serde(rename = "type")]
    pub(super) kind: String,
    #[serde(deserialize_with = "nullable")]
    pub(super) body: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub(super) artifact: Option<Value>,
    pub(super) revision: u64,
    pub(super) at: String,
    pub(super) author: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct ArchiveComment {
    pub(super) id: String,
    pub(super) page_id: String,
    pub(super) text: String,
    pub(super) created_at: String,
    pub(super) author: String,
    pub(super) resolved: bool,
}

fn text(value: &str, limit: usize, empty: bool) -> bool {
    let blank = |c: char| (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}';
    (empty || !value.trim_matches(blank).is_empty())
        && value.encode_utf16().count() <= limit
        && !value.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}'))
}

fn date(value: &str) -> bool {
    // Both the native SQLite and original hub use UTC ISO milliseconds.
    let bytes = value.as_bytes();
    if bytes.len() != 24 || bytes.iter().enumerate().any(|(i, b)| match i {
        4 | 7 => *b != b'-',
        10 => *b != b'T',
        13 | 16 => *b != b':',
        19 => *b != b'.',
        23 => *b != b'Z',
        _ => !b.is_ascii_digit(),
    }) {
        return false;
    }
    let number = |start: usize, end: usize| {
        bytes[start..end].iter().fold(0u32, |n, b| n * 10 + u32::from(*b - b'0'))
    };
    let year = number(0, 4);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match number(5, 7) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    year > 0 && (1..=days).contains(&number(8, 10))
        && number(11, 13) < 24 && number(14, 16) < 60 && number(17, 19) < 60
}

fn content_valid(kind: &str, body: &Option<String>, artifact: &Option<Value>) -> bool {
    match (kind, body, artifact) {
        ("note", body, None) => body.as_ref().is_none_or(|value| text(value, 100_000, true)),
        ("artifact", None, Some(artifact)) => {
            serde_json::to_vec(artifact).is_ok_and(|bytes| bytes.len() <= 524288)
                && listener::validated_artifact(artifact).is_ok_and(|normalized| &normalized == artifact)
        }
        _ => false,
    }
}

fn parse(bytes: &[u8], deadline: Instant) -> Result<ArchiveContent, SpacesRequestError> {
    use SpacesRequestError::Rejected;
    if bytes.is_empty() || bytes.len() > MAX_BYTES || Instant::now() >= deadline {
        return Err(Rejected);
    }
    // Value fields such as artifacts otherwise silently collapse duplicate keys.
    // Reject ambiguous nested content before deserializing the closed schema.
    let unique = musebench_core::work::source_transfer::parse_unique_json(bytes).ok_or(Rejected)?;
    let mut content: ArchiveContent = serde_json::from_value(unique).map_err(|_| Rejected)?;
    if content.format != "musebench-spaces-content-archive" || !matches!(content.version, 1 | 2)
        || content.purpose != "Read-only archival copy of locally owned content. Establishes no membership or sharing authority."
        || content.rooms.is_empty() || content.rooms.len() > 100 {
        return Err(Rejected);
    }
    let mut room_ids = BTreeSet::new();
    let mut page_ids = BTreeSet::new();
    let mut comment_ids = BTreeSet::new();
    let mut rows = 0usize;
    let preserve_order = content.version == 2;
    for room in &mut content.rooms {
        room.preserve_order = preserve_order;
        rows += 1 + room.pages.len() + room.revisions.len() + room.comments.len();
        if rows > MAX_ROWS || room.pages.len() > 100 || Instant::now() >= deadline
            || !work_item_uuid(&room.room.id) || !room_ids.insert(room.room.id.as_str())
            || !text(&room.room.name, 100, false) || !text(&room.room.description, 2000, true)
            || !date(&room.room.created_at) {
            return Err(Rejected);
        }
        let mut pages = BTreeMap::new();
        for page in &room.pages {
            if Instant::now() >= deadline || !work_item_uuid(&page.id)
                || !page_ids.insert(page.id.as_str()) || !text(&page.title, 160, false)
                || !text(&page.author, 100, false) || !date(&page.updated_at)
                || !(1..=MAX_REVISION).contains(&page.revision)
                || !content_valid(&page.kind, &page.body, &page.artifact) {
                return Err(Rejected);
            }
            pages.insert(page.id.as_str(), page);
        }
        let mut histories = BTreeMap::<&str, BTreeMap<u64, &ArchiveRevision>>::new();
        for revision in &room.revisions {
            let page = pages.get(revision.page_id.as_str()).ok_or(Rejected)?;
            if Instant::now() >= deadline || !(1..=page.revision).contains(&revision.revision)
                || !text(&revision.title, 160, false) || !text(&revision.author, 100, false)
                || !date(&revision.at) || !content_valid(&revision.kind, &revision.body, &revision.artifact)
                || histories.entry(revision.page_id.as_str()).or_default().insert(revision.revision, revision).is_some() {
                return Err(Rejected);
            }
        }
        for page in &room.pages {
            let history = histories.get(page.id.as_str()).ok_or(Rejected)?;
            let floor = page.revision.saturating_sub(29).max(1);
            if history.len() as u64 != page.revision - floor + 1
                || !history.keys().copied().eq(floor..=page.revision) {
                return Err(Rejected);
            }
            let head = history.get(&page.revision).ok_or(Rejected)?;
            if head.title != page.title || head.kind != page.kind || head.body != page.body
                || head.artifact != page.artifact || head.author != page.author || head.at != page.updated_at {
                return Err(Rejected);
            }
        }
        let mut discussions = BTreeMap::<&str, usize>::new();
        for comment in &room.comments {
            if Instant::now() >= deadline || !work_item_uuid(&comment.id)
                || !comment_ids.insert(comment.id.as_str()) || !pages.contains_key(comment.page_id.as_str())
                || !text(&comment.text, 4000, false) || !text(&comment.author, 100, false)
                || !date(&comment.created_at) {
                return Err(Rejected);
            }
            let count = discussions.entry(comment.page_id.as_str()).or_default();
            *count += 1;
            if *count > 200 {
                return Err(Rejected);
            }
        }
        room.preview = PreviewIndex::build(room).ok_or(Rejected)?;
    }
    Ok(content)
}

// Export must be accepted by the same closed schema and linkage rules as import.
pub(super) fn validate_export(bytes: &[u8], deadline: Instant) -> Result<(), SpacesRequestError> {
    parse(bytes, deadline).map(|_| ())
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archive_validation_rejects_missing_history_and_orphan_comments() {
    let room="11111111-1111-4111-8111-111111111111";
    let page="22222222-2222-4222-8222-222222222222";
    let comment="33333333-3333-4333-8333-333333333333";
    let at="2026-01-01T00:00:00.000Z";
    let mut archive=serde_json::json!({"format":"musebench-spaces-content-archive","version":2,
        "purpose":"Read-only archival copy of locally owned content. Establishes no membership or sharing authority.",
        "rooms":[{"room":{"id":room,"name":"Room","description":"","createdAt":at},
            "pages":[{"id":page,"title":"Note","type":"note","body":"new","artifact":null,"revision":2,"updatedAt":at,"author":"Owner"}],
            "revisions":[{"pageId":page,"title":"Note","type":"note","body":"old","artifact":null,"revision":1,"at":at,"author":"Owner"},
                {"pageId":page,"title":"Note","type":"note","body":"new","artifact":null,"revision":2,"at":at,"author":"Owner"}],
            "comments":[{"id":comment,"pageId":page,"text":"Question","createdAt":at,"author":"Owner","resolved":false}]}]});
    let valid=|v:&Value| validate_export(&serde_json::to_vec(v).unwrap(), Instant::now()+std::time::Duration::from_secs(5)).is_ok();
    assert!(valid(&archive));
    archive["version"]=serde_json::json!(1);
    assert!(valid(&archive));
    archive["version"]=serde_json::json!(2);
    archive["rooms"][0]["revisions"].as_array_mut().unwrap().remove(0);
    assert!(!valid(&archive));
    archive["rooms"][0]["revisions"]=serde_json::json!([
        {"pageId":page,"title":"Note","type":"note","body":"old","artifact":null,"revision":1,"at":at,"author":"Owner"},
        {"pageId":page,"title":"Note","type":"note","body":"new","artifact":null,"revision":2,"at":at,"author":"Owner"}]);
    archive["rooms"][0]["comments"][0]["pageId"]=serde_json::json!("44444444-4444-4444-8444-444444444444");
    assert!(!valid(&archive));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archive_rejects_duplicate_nested_artifact_fields() {
    let at="2026-01-01T00:00:00.000Z";
    let page="22222222-2222-4222-8222-222222222222";
    let artifact=serde_json::json!({"version":1,"kind":"document","title":"Inner","summary":"",
        "sources":[],"metrics":[],"charts":[],"sections":[{"heading":"H","body":"B"}],"scenes":[]});
    let archive=serde_json::json!({"format":"musebench-spaces-content-archive","version":2,
        "purpose":"Read-only archival copy of locally owned content. Establishes no membership or sharing authority.",
        "rooms":[{"room":{"id":"11111111-1111-4111-8111-111111111111","name":"Room","description":"","createdAt":at},
            "pages":[{"id":page,"title":"Page","type":"artifact","body":null,"artifact":artifact,"revision":1,"updatedAt":at,"author":"Owner"}],
            "revisions":[{"pageId":page,"title":"Page","type":"artifact","body":null,"artifact":artifact,"revision":1,"at":at,"author":"Owner"}],"comments":[]}]});
    let raw=serde_json::to_string(&archive).unwrap();
    let deadline=|| Instant::now()+std::time::Duration::from_secs(5);
    assert!(parse(raw.as_bytes(),deadline()).is_ok());
    let ambiguous=raw.replacen("\"title\":\"Inner\"", "\"title\":\"discarded\",\"title\":\"Inner\"",1);
    assert_ne!(raw,ambiguous);
    assert!(parse(ambiguous.as_bytes(),deadline()).is_err());
    assert_eq!(serde_json::from_str::<Value>(&ambiguous).unwrap(),archive);
}

// Bounded, inert presentation derived only from the reviewed content.
pub struct ArchivePreviewText {
    pub text: String,
    pub truncated: bool,
}

pub struct ArchivePreviewRoom {
    pub description: ArchivePreviewText,
    pub created_at: String,
    pub page_count: usize,
    pub page: Option<ArchivePreviewPage>,
}

pub struct ArchivePreviewPage {
    pub title: String,
    pub author: String,
    pub updated_at: String,
    pub revision: u64,
    pub content_kind: String,
    pub artifact_title: Option<String>,
    pub excerpt: ArchivePreviewText,
    pub revision_count: usize,
    pub revision_previous: Option<usize>,
    pub revision_next: Option<usize>,
    pub revisions: Vec<ArchivePreviewRevision>,
    pub comment_count: usize,
    pub comment_previous: Option<usize>,
    pub comment_next: Option<usize>,
    pub comments: Vec<ArchivePreviewComment>,
}

pub struct ArchivePreviewRevision {
    pub title: String,
    pub author: String,
    pub at: String,
    pub revision: u64,
}

pub struct ArchivePreviewComment {
    pub author: String,
    pub created_at: String,
    pub resolved: bool,
    pub excerpt: ArchivePreviewText,
}

const PREVIEW_REVISIONS: usize = 5;
const PREVIEW_COMMENTS: usize = 3;

fn preview_text(text: &str, units: usize, lines: usize) -> ArchivePreviewText {
    let mut used = 0usize;
    let mut breaks = 0usize;
    let mut end = 0usize;
    for (index, ch) in text.char_indices() {
        let line_break = matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}');
        if used + ch.len_utf16() > units || line_break && breaks + 1 >= lines {
            break;
        }
        used += ch.len_utf16();
        breaks += usize::from(line_break);
        end = index + ch.len_utf8();
    }
    ArchivePreviewText { text: text[..end].to_owned(), truncated: end < text.len() }
}

fn preview_navigation(count: usize, offset: usize, chunk: usize) -> Option<(Option<usize>, Option<usize>)> {
    if offset % chunk != 0 || (count == 0 && offset != 0) || (count > 0 && offset >= count) {
        return None;
    }
    Some((
        offset.checked_sub(chunk),
        (offset + chunk < count).then_some(offset + chunk),
    ))
}

#[derive(Default)]
struct PreviewIndex {
    pages: Vec<PageIndex>,
}

struct PageIndex {
    page: usize,
    revisions: Vec<usize>,
    comments: Vec<usize>,
}

impl PreviewIndex {
    /// Pure offsets into the already validated archive. The viewer never
    /// needs to sort or scan unrelated page history when rendering a slice.
    fn build(room: &ArchiveRoom) -> Option<Self> {
        let by_id = room.pages.iter().enumerate().map(|(index,page)|(page.id.as_str(),index))
            .collect::<BTreeMap<_,_>>();
        let mut pages = (0..room.pages.len()).map(|page|PageIndex {
            page,revisions:Vec::new(),comments:Vec::new(),
        }).collect::<Vec<_>>();
        for (index,row) in room.revisions.iter().enumerate() {
            pages[*by_id.get(row.page_id.as_str())?].revisions.push(index);
        }
        for (index,row) in room.comments.iter().enumerate() {
            pages[*by_id.get(row.page_id.as_str())?].comments.push(index);
        }
        for page in &mut pages {
            page.revisions.sort_by_key(|&index|std::cmp::Reverse(room.revisions[index].revision));
            if !room.preserve_order {
                page.comments.sort_by(|&a,&b|{
                    let a=&room.comments[a];
                    let b=&room.comments[b];
                    (&a.created_at,&a.id).cmp(&(&b.created_at,&b.id))
                });
            }
        }
        pages.sort_by(|a,b|(&room.pages[b.page].updated_at,b.page)
            .cmp(&(&room.pages[a.page].updated_at,a.page)));
        Some(Self{pages})
    }
}

fn folded(text: &str) -> String { text.chars().flat_map(char::to_lowercase).collect() }

fn search_query(query: &str) -> Option<String> {
    if query.encode_utf16().count()>200 || query.chars().any(char::is_control) { return None; }
    Some(folded(query.trim()))
}

fn record_match<'a>(
    title: &'a str, author: &'a str, kind: &'a str, body: Option<&'a str>,
    artifact: Option<&'a Value>, query: &str,
) -> Option<(&'static str,std::borrow::Cow<'a,str>)> {
    use std::borrow::Cow;
    let artifact_field = |key:&str|artifact.and_then(|value|value[key].as_str());
    for (label,value) in [("title",title),("historical author",author)] {
        if folded(value).contains(query) { return Some((label,Cow::Borrowed(value))); }
    }
    let display_kind = artifact_field("kind").map(|kind|format!("Shared {kind} artifact"))
        .unwrap_or_else(||kind.to_owned());
    if folded(&display_kind).contains(query) {
        return Some(("content type",Cow::Owned(display_kind)));
    }
    [
        ("note text",body),("artifact title",artifact_field("title")),
        ("artifact type",artifact_field("kind")),("artifact summary",artifact_field("summary")),
    ].into_iter().find_map(|(label,value)| {
        let value = value?;
        folded(value).contains(query).then_some((label,Cow::Borrowed(value)))
    })
}
/// Locate a case-folded match without using offsets in the folded string to
/// slice the original Unicode text. Include the full matching characters and
/// up to 48 original characters of surrounding context on either side.
fn match_excerpt(text: &str, query: &str) -> Option<String> {
    let haystack = folded(text);
    let start = haystack.find(query)?;
    let end = start+query.len();
    let mut folded_offset = 0;
    let mut original_start = None;
    let mut original_end = None;
    for (index,ch) in text.char_indices() {
        let next = folded_offset+ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if next > start && folded_offset < end {
            original_start.get_or_insert(index);
            original_end = Some(index+ch.len_utf8());
        }
        if next >= end { break; }
        folded_offset = next;
    }
    let start = original_start?;
    let end = original_end?;
    let lo = text[..start].char_indices().rev().nth(47).map_or(0,|(index,_)|index);
    let hi = end+text[end..].char_indices().nth(48).map_or(text.len()-end,|(index,_)|index);
    Some(format!("{}{}{}",if lo>0 {"…"} else {""},&text[lo..hi],
        if hi<text.len() {"…"} else {""}))
}

fn page_matches(room: &ArchiveRoom, indexed: &PageIndex, query: &str) -> bool {
    let page=&room.pages[indexed.page];
    record_match(&page.title,&page.author,&page.kind,page.body.as_deref(),page.artifact.as_ref(),query).is_some()
        || indexed.revisions.iter().map(|&index|&room.revisions[index])
            .filter(|row|row.revision!=page.revision)
            .any(|row|record_match(&row.title,&row.author,&row.kind,row.body.as_deref(),row.artifact.as_ref(),query).is_some())
        || indexed.comments.iter().map(|&index|&room.comments[index])
            .any(|row|folded(&row.text).contains(query) || folded(&row.author).contains(query))
}
// Keep the granted source handle through review and apply. No path is reopened.
pub struct SpacesArchiveReview {
    file: File,
    identity: Identity,
    path: String,
    content: ArchiveContent,
    digest: String,
    summary: String,
    bytes: usize,
}
impl SpacesArchiveReview {
    pub fn open(file: File, deadline: Instant) -> Result<Self, SpacesRequestError> {
        use SpacesRequestError::Rejected;
        let identity = file_identity(&file).map_err(|_| Rejected)?;
        let path = normalized_path(&file, 0).map_err(|_| Rejected)?;
        if !std::path::Path::new(&path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
            return Err(Rejected);
        }
        let raw = read_archive(&file, identity, &path, deadline)?;
        let content = parse(&raw, deadline)?;
        let summary = format!(
            "{} rooms, {} pages, {} retained revisions, {} comments. Historical author names are content attribution only. {}",
            content.rooms.len(),
            content.rooms.iter().map(|room| room.pages.len()).sum::<usize>(),
            content.rooms.iter().map(|room| room.revisions.len()).sum::<usize>(),
            content.rooms.iter().map(|room| room.comments.len()).sum::<usize>(),
            if content.version == 2 {
                "Saved page and discussion insertion order is preserved."
            } else {
                "Older archive: discussion order is reconstructed from timestamps and IDs. Original insertion order is unavailable."
            },
        );
        let digest = format!("{:x}", Sha256::digest(&*raw));
        let bytes = raw.len();
        if Instant::now() >= deadline { return Err(Rejected); }
        Ok(Self { file, identity, path, content, digest, summary, bytes })
    }

    pub fn digest(&self) -> &str { &self.digest }
    pub fn summary(&self) -> &str { &self.summary }
    pub fn bytes(&self) -> usize { self.bytes }

    pub fn rooms(&self) -> Vec<(String, String)> {
        self.content.rooms.iter().map(|room| (room.room.id.clone(), room.room.name.clone())).collect()
    }

    pub fn room_summary(&self, room_id: &str) -> Option<String> {
        let room = self.content.rooms.iter().find(|room| room.room.id == room_id)?;
        Some(format!("{} pages, {} retained revisions, {} comments.", room.pages.len(), room.revisions.len(), room.comments.len()))
    }

    /// Find pages in the same order as the archive viewer. Search full saved
    /// note/summary, revision and discussion text, even beyond preview bounds.
    pub fn room_content_search(&self, room_id: &str, query: &str) -> Option<(usize,Vec<usize>)> {
        let room = self.content.rooms.iter().find(|room|room.room.id==room_id)?;
        let query = search_query(query)?;
        let pages = &room.preview.pages;
        let matching = pages.iter().enumerate().filter_map(|(index,page)|
            (query.is_empty() || page_matches(room,page,&query)).then_some(index)).collect();
        Some((pages.len(),matching))
    }

    /// One bounded context per matching page or historical record; only the
    /// selected page's contexts are materialized. Offsets are exact preview
    /// chunks, not user-supplied identifiers or remote authority.
    pub fn room_page_match_contexts(&self, room_id: &str, page_index: usize, query: &str)
        -> Option<Vec<(String,String,Option<usize>,Option<usize>)>> {
        let room = self.content.rooms.iter().find(|room|room.room.id==room_id)?;
        let query = search_query(query)?;
        if query.is_empty() { return Some(Vec::new()); }
        let pages = &room.preview.pages;
        let indexed = pages.get(page_index)?;
        let page = &room.pages[indexed.page];
        let mut contexts = Vec::new();
        if let Some((field,text)) = record_match(&page.title,&page.author,&page.kind,
            page.body.as_deref(),page.artifact.as_ref(),&query) {
            contexts.push((format!("Current page · {field}"),match_excerpt(text.as_ref(),&query)?,None,None));
        }
        for (index,&row_index) in indexed.revisions.iter().enumerate() {
            let row = &room.revisions[row_index];
            // The head repeats exactly the current page and its matching fields.
            if row.revision==page.revision { continue; }
            if let Some((field,text)) = record_match(&row.title,&row.author,&row.kind,
                row.body.as_deref(),row.artifact.as_ref(),&query) {
                contexts.push((format!("Revision {} · {field}",row.revision),match_excerpt(text.as_ref(),&query)?,
                    Some(index/PREVIEW_REVISIONS*PREVIEW_REVISIONS),None));
            }
        }
        for (index,&row_index) in indexed.comments.iter().enumerate() {
            let row = &room.comments[row_index];
            let matched = [("comment text",row.text.as_str()),("historical author",row.author.as_str())]
                .into_iter().find(|(_,text)|folded(text).contains(&query));
            if let Some((field,text)) = matched {
                contexts.push((format!("Comment {} · {field}",index+1),match_excerpt(text,&query)?,
                    None,Some(index/PREVIEW_COMMENTS*PREVIEW_COMMENTS)));
            }
        }
        Some(contexts)
    }

    /// Preview one saved page and bounded slices of its retained revision and
    /// discussion metadata. Author names are historical display strings only.
    pub fn room_content_preview(
        &self, room_id: &str, page_index: usize, revision_offset: usize, comment_offset: usize,
    ) -> Option<ArchivePreviewRoom> {
        let room = self.content.rooms.iter().find(|room| room.room.id == room_id)?;
        let mut preview = ArchivePreviewRoom {
            description: preview_text(&room.room.description, 1000, 8),
            created_at: room.room.created_at.clone(),
            page_count: room.pages.len(),
            page: None,
        };
        if room.pages.is_empty() {
            return (page_index == 0 && revision_offset == 0 && comment_offset == 0).then_some(preview);
        }
        // The imported room displays pages by descending update time and
        // descending insertion rowid for ties. Its insertion order is the
        // validated array order, including the older version-1 archives.
        let pages = &room.preview.pages;
        let indexed = pages.get(page_index)?;
        let page = &room.pages[indexed.page];
        let revisions = &indexed.revisions;
        let comments = &indexed.comments;
        let (revision_previous, revision_next) = preview_navigation(revisions.len(), revision_offset, PREVIEW_REVISIONS)?;
        let (comment_previous, comment_next) = preview_navigation(comments.len(), comment_offset, PREVIEW_COMMENTS)?;
        let (content_kind, artifact_title, body) = if let Some(artifact) = &page.artifact {
            (
                format!("Shared {} artifact", artifact["kind"].as_str()?),
                Some(artifact["title"].as_str()?.to_owned()),
                artifact["summary"].as_str()?,
            )
        } else {
            ("Note".into(), None, page.body.as_deref().unwrap_or(""))
        };
        preview.page = Some(ArchivePreviewPage {
            title: page.title.clone(),
            author: page.author.clone(),
            updated_at: page.updated_at.clone(),
            revision: page.revision,
            content_kind, artifact_title,
            excerpt: preview_text(body, 2000, 12),
            revision_count: revisions.len(), revision_previous, revision_next,
            revisions: revisions.iter().skip(revision_offset).take(PREVIEW_REVISIONS).map(|&index| {
                let rev=&room.revisions[index];
                ArchivePreviewRevision { title: rev.title.clone(), author: rev.author.clone(),
                    at: rev.at.clone(), revision: rev.revision }
            }).collect(),
            comment_count: comments.len(), comment_previous, comment_next,
            comments: comments.iter().skip(comment_offset).take(PREVIEW_COMMENTS).map(|&index| {
                let comment=&room.comments[index];
                ArchivePreviewComment { author: comment.author.clone(), created_at: comment.created_at.clone(),
                    resolved: comment.resolved, excerpt: preview_text(&comment.text, 800, 8) }
            }).collect(),
        });
        Some(preview)
    }

    pub(super) fn content(&self, deadline: Instant) -> Result<&ArchiveContent, SpacesRequestError> {
        let raw = read_archive(&self.file, self.identity, &self.path, deadline)
            .map_err(|_| SpacesRequestError::Stale)?;
        if raw.len() != self.bytes || format!("{:x}", Sha256::digest(&*raw)) != self.digest
            || Instant::now() >= deadline {
            return Err(SpacesRequestError::Stale);
        }
        Ok(&self.content)
    }
}

fn read_archive(
    file: &File, identity: Identity, path: &str, deadline: Instant,
) -> Result<zeroize::Zeroizing<Vec<u8>>, SpacesRequestError> {
    use SpacesRequestError::Rejected;
    let verify = || {
        check_regular(file, identity).map_err(|_| Rejected)?;
        let metadata = file.metadata().map_err(|_| Rejected)?;
        if metadata.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
            || normalized_path(file, 0).map_err(|_| Rejected)? != path
            || !(1..=MAX_BYTES as u64).contains(&metadata.len())
            || Instant::now() >= deadline {
            return Err(Rejected);
        }
        Ok(metadata.len())
    };
    let length = verify()?;
    let mut bytes = zeroize::Zeroizing::new(vec![0; length as usize]);
    let mut offset = 0;
    while offset < bytes.len() {
        if Instant::now() >= deadline { return Err(Rejected); }
        let end = (offset + 65536).min(bytes.len());
        let n = file.seek_read(&mut bytes[offset..end], offset as u64).map_err(|_| Rejected)?;
        if n == 0 { return Err(Rejected); }
        offset += n;
    }
    if verify()? != length { return Err(Rejected); }
    Ok(bytes)
}

#[cfg(test)]
mod archive_search_tests {
    use super::*;

    #[test]
    fn match_context_keeps_unicode_and_unshown_text() {
        let text = format!("{} İSTANBUL 🧭 {}","x".repeat(2500),"y".repeat(200));
        let excerpt = match_excerpt(&text,&folded("istanbul")).unwrap_or_else(|| {
            match_excerpt(&text,&folded("İSTANBUL")).unwrap()
        });
        assert!(excerpt.starts_with('…'));
        assert!(excerpt.contains("İSTANBUL 🧭"));
        assert!(excerpt.ends_with('…'));
        assert!(excerpt.len()<256);
        assert_eq!(match_excerpt("aİb",&folded("i")).as_deref(),Some("aİb"));
    }

    #[test]
    fn search_matches_historical_note_and_discussion_in_preview_order() {
        let page = |id:&str, date:&str|ArchivePage {
            id:id.into(),title:"Current title".into(),kind:"note".into(),body:Some("Current text".into()),
            artifact:None,revision:2,updated_at:date.into(),author:"Author".into(),
        };
        let mut room = ArchiveRoom {
            preserve_order:false, preview:PreviewIndex::default(),
            room:RoomHeader { id:"room".into(),name:"Room".into(),description:String::new(),created_at:String::new() },
            pages:vec![page("old","2026-01-01"),page("new","2026-02-01")],
            revisions:vec![ArchiveRevision { page_id:"old".into(),title:"Old title".into(),kind:"note".into(),
                body:Some(format!("{} historical needle","z".repeat(2500))),artifact:None,revision:1,
                at:"2025-01-01".into(),author:"Prior author".into() }],
            comments:vec![
                ArchiveComment { id:"b".into(),page_id:"new".into(),text:"Needle comment".into(),
                    created_at:"2026-02-02".into(),author:"Reviewer".into(),resolved:false },
                ArchiveComment { id:"a".into(),page_id:"new".into(),text:"Earlier comment".into(),
                    created_at:"2026-02-01".into(),author:"Reviewer".into(),resolved:false },
            ],
        };
        room.preview=PreviewIndex::build(&room).unwrap();
        let ordered=&room.preview.pages;
        assert_eq!(room.pages[ordered[0].page].id,"new");
        assert!(ordered.iter().all(|page|page_matches(&room,page,&folded("NEEDLE"))));
        assert_eq!(room.comments[ordered[0].comments[1]].id,"b");
        assert!(!page_matches(&room,&ordered[0],&folded("historical needle")));
        assert!(page_matches(&room,&ordered[1],&folded("historical needle")));

        // The v2 index retains insertion order even when timestamps disagree.
        room.preserve_order=true;
        room.pages[0].updated_at=room.pages[1].updated_at.clone();
        room.preview=PreviewIndex::build(&room).unwrap();
        let ordered=&room.preview.pages;
        assert_eq!(room.pages[ordered[0].page].id,"new");
        assert_eq!(room.comments[ordered[0].comments[0]].id,"b");
        assert_eq!(room.comments[ordered[0].comments[1]].id,"a");
        assert!(ordered[1].comments.is_empty());
    }
}