//! A literal search covers complete cues in original order, not the shortened
//! labels on the current inspector page. The same immutable plan is saved.
use super::{Timeline, Value};
use crate::work::{
    creative_edit::caption_text, document::js_whitespace,
    json::{js_json_utf8_len, utf16_len}, limits::MAX_DOCUMENT_BYTES, video::validate_captions,
};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
struct Source {
    id: String,
    text: String,
    start: u32,
    end: u32,
}

#[derive(Clone, Debug)]
pub struct CaptionSearch {
    item: String,
    revision: u64,
    bytes: usize,
    cues: Arc<[Source]>,
}

#[derive(Debug)]
struct Edit {
    index: usize,
    count: usize,
    after: String,
}

#[derive(Clone, Debug)]
pub struct CaptionReplacement {
    before: CaptionSearch,
    edits: Arc<[Edit]>,
    find: String,
    // None is a read-only result. Some("") explicitly deletes matched text.
    replace: Option<String>,
    matches: usize,
    issue: Option<String>,
}

impl CaptionSearch {
    pub(super) fn read(doc: &Value) -> Option<Self> {
        let cues = doc["data"]["captions"].as_array()?;
        if cues.is_empty() || cues.len() > 10_000 { return None; }
        let bytes = js_json_utf8_len(doc).ok()?;
        if bytes > MAX_DOCUMENT_BYTES { return None; }
        let mut sources = Vec::with_capacity(cues.len());
        for cue in cues {
            sources.push(Source {
                id: cue["id"].as_str()?.into(),
                text: cue["text"].as_str()?.into(),
                start: cue["start"].as_u64()?.try_into().ok()?,
                end: cue["end"].as_u64()?.try_into().ok()?,
            });
        }
        Some(Self {
            item: doc["id"].as_str()?.into(), revision: doc["revision"].as_u64()?,
            bytes, cues: sources.into(),
        })
    }

    pub fn revision(&self) -> u64 { self.revision }

    /// Keep only source row offsets and counts. Finding a caption never
    /// expands replacement text or authorizes a write.
    pub fn find(&self, find: &str) -> Result<CaptionReplacement, String> {
        if find.is_empty() { return Err("Enter text to find.".into()); }
        if !caption_text(find) {
            return Err("Use plain text up to 10,000 UTF-16 units.".into());
        }
        let mut matches = 0;
        let mut edits = Vec::new();
        for (index, source) in self.cues.iter().enumerate() {
            let count = source.text.matches(find).count();
            if count > 0 {
                matches += count;
                edits.push(Edit { index, count, after: String::new() });
            }
        }
        if edits.is_empty() { return Err("No matching text in any caption.".into()); }
        Ok(CaptionReplacement {
            before: self.clone(), edits: edits.into(), matches,
            find: find.into(), replace: None, issue: None,
        })
    }

    pub fn preview(&self, find: &str, replace: &str) -> Result<CaptionReplacement, String> {
        if find.is_empty() { return Err("Enter text to find.".into()); }
        if !caption_text(find) || !caption_text(replace) {
            return Err("Use plain text up to 10,000 UTF-16 units per field.".into());
        }
        // Validate the expanded size before allocating replacement strings.
        // JSON escaping is additive for literal substitutions of valid UTF-8.
        let encoded = |s: &str| js_json_utf8_len(&Value::String(s.into()))
            .map(|n| n as i64).map_err(|_| "Invalid caption text.".to_owned());
        let delta_bytes = encoded(replace)? - encoded(find)?;
        let delta_units = utf16_len(replace) as i64 - utf16_len(find) as i64;
        let mut bytes = self.bytes as i64;
        let mut matches = 0;
        let mut edits = Vec::new();
        let mut issue = (find == replace).then(|| "Enter different replacement text to make a change.".into());
        for (index, source) in self.cues.iter().enumerate() {
            let count = source.text.matches(find).count();
            if count == 0 { continue; }
            matches += count;
            bytes += delta_bytes * count as i64;
            if bytes > MAX_DOCUMENT_BYTES as i64 {
                return Err("This replacement would exceed the 16 MiB document limit.".into());
            }
            if utf16_len(&source.text) as i64 + delta_units * count as i64 > 10_000 {
                return Err(format!("Caption {} would exceed 10,000 UTF-16 units. Shorten the replacement.", index + 1));
            }
            let after = source.text.replace(find, replace);
            if after.trim_matches(js_whitespace).is_empty() {
                issue.get_or_insert_with(|| format!("Caption {} would be blank. Enter replacement text.", index + 1));
            } else if !caption_text(&after) {
                return Err(format!("Caption {} would contain unsupported text.", index + 1));
            }
            edits.push(Edit { index, count, after });
        }
        if edits.is_empty() { return Err("No matching text in any caption.".into()); }
        Ok(CaptionReplacement {
            before: self.clone(), edits: edits.into(), matches, issue,
            find: find.into(), replace: Some(replace.into()),
        })
    }
}

impl CaptionReplacement {
    pub fn matches_query(&self, find: &str, replace: &str) -> bool {
        self.find == find && self.replace.as_deref() == Some(replace)
    }
    pub fn read_only(&self) -> bool { self.replace.is_none() }

    fn current(&self, timeline: &Timeline) -> bool {
        timeline.captions.search().is_some_and(|now| {
            now.item == self.before.item && now.revision == self.before.revision
                && (Arc::ptr_eq(&now.cues, &self.before.cues) || now.cues == self.before.cues)
        })
    }

    /// Resolve by saved ordinal, never by timestamp. Overlapping cues may
    /// share a start even when their text and inspector pages differ.
    pub fn seek_target(&self, timeline: &Timeline, row: usize) -> Option<(usize, u32, u32)> {
        if !self.current(timeline) { return None; }
        let index = self.edits.get(row)?.index;
        let cue = self.before.cues.get(index)?;
        Some((index / super::super::super::PAGE, cue.start, cue.end))
    }

    pub fn end_tick(&self, row: usize) -> Option<u32> {
        Some(self.before.cues.get(self.edits.get(row)?.index)?.end)
    }
    pub fn cue_count(&self) -> usize { self.edits.len() }
    pub fn match_count(&self) -> usize { self.matches }
    pub fn issue(&self) -> Option<&str> { self.issue.as_deref() }

    /// Saved cue number, inspector page (zero based), start, hits, before and after.
    pub fn row(&self, index: usize) -> Option<(usize, usize, u32, usize, &str, &str)> {
        let edit = self.edits.get(index)?;
        let cue = self.before.cues.get(edit.index)?;
        Some((edit.index + 1, edit.index / super::super::super::PAGE,
            cue.start, edit.count, &cue.text, if self.read_only() { &cue.text } else { &edit.after }))
    }

    pub(in super::super) fn permitted(&self, timeline: &Timeline) -> bool {
        !self.read_only() && self.issue.is_none() && !self.edits.is_empty() && self.current(timeline)
    }

    pub(in super::super) fn apply(&self, doc: &mut Value) -> Option<()> {
        if self.read_only() || self.issue.is_some() || self.edits.is_empty() || doc["id"] != self.before.item
            || doc["revision"].as_u64()? != self.before.revision { return None; }
        let mut cues = doc["data"]["captions"].clone();
        let list = cues.as_array_mut()?;
        if list.len() != self.before.cues.len() { return None; }
        for (cue, old) in list.iter().zip(self.before.cues.iter()) {
            if cue["id"] != old.id || cue["text"] != old.text
                || cue["start"] != old.start || cue["end"] != old.end { return None; }
        }
        for edit in self.edits.iter() {
            list.get_mut(edit.index)?["text"] = Value::String(edit.after.clone());
        }
        doc["data"]["captions"] = validate_captions(&cues).ok()?;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Change;
    use crate::work::{captions::default_style, video::default_data};
    use serde_json::json;

    fn saved() -> Value {
        let mut data = default_data();
        let mut cues = Vec::new();
        for i in 0..32 {
            let text = match i {
                0 => "Rain\nrain 🌧",
                31 => "A match beyond the caption excerpt · rain rain",
                _ => "Unchanged",
            };
            cues.push(json!({"id":format!("c-{i}"),"start":i*1000,"end":i*1000+1500,
                "text":text,"style":default_style()}));
        }
        data["captions"] = Value::Array(cues);
        json!({"kind":"video","id":"film","revision":7,"assets":[],"data":data})
    }

    #[test]
    fn caption_find_only_tracks_exact_spans_across_pages_and_cannot_apply() {
        let mut doc = saved();
        let view = Timeline::read(&doc, 0).unwrap();
        let search = view.captions.search().unwrap();
        assert!(search.find("").is_err());
        assert!(search.find("RAIN").is_err());
        let plan = search.find("rain").unwrap();
        assert!(plan.read_only());
        assert!(!plan.matches_query("rain", ""));
        assert_eq!((plan.cue_count(), plan.match_count()), (2, 3));
        assert_eq!(plan.seek_target(&view, 0), Some((0, 0, 1500)));
        assert_eq!(plan.seek_target(&Timeline::read(&doc, 3).unwrap(), 1), Some((3, 31000, 32500)));
        assert_eq!(plan.end_tick(1), Some(32500));
        assert_eq!(plan.seek_target(&view, 2), None);
        let action = Change::ReplaceCaptionText(plan.clone());
        assert!(!action.permitted(&view, 30000));
        assert!(action.apply(&mut doc, vec![]).is_none());
        assert_eq!(doc, saved());
        doc["data"]["captions"][31]["end"] = json!(33000);
        assert_eq!(plan.seek_target(&Timeline::read(&doc, 3).unwrap(), 1), None);
        let removal = search.preview("rain", "").unwrap();
        assert!(!removal.read_only());
        assert!(removal.matches_query("rain", ""));
    }

    #[test]
    fn global_caption_replacement_preview_matches_one_text_only_edit() {
        let mut doc = saved();
        let view = Timeline::read(&doc, 0).unwrap();
        let plan = view.captions.search().unwrap().preview("rain", "$1☂").unwrap();
        assert_eq!((plan.match_count(), plan.cue_count()), (3, 2));
        assert_eq!(plan.row(1).unwrap().1, 3);
        assert!(plan.matches_query("rain", "$1☂"));
        assert!(!plan.matches_query("rain", "other"));
        let mut expected = doc.clone();
        expected["data"]["captions"][0]["text"] = json!("Rain\n$1☂ 🌧");
        expected["data"]["captions"][31]["text"] = json!("A match beyond the caption excerpt · $1☂ $1☂");
        let action = Change::ReplaceCaptionText(plan);
        assert!(action.permitted(&Timeline::read(&doc, 3).unwrap(), 30000));
        action.apply(&mut doc, vec![]).unwrap();
        assert_eq!(doc, expected);
    }

    #[test]
    fn stale_or_unbounded_caption_replacements_do_not_mutate_the_snapshot() {
        let mut doc = saved();
        let search = CaptionSearch::read(&doc).unwrap();
        assert!(search.preview("", "x").is_err());
        assert!(search.preview("rain", &"🌧".repeat(5000)).is_err());
        assert!(search.preview("rain", "rain").unwrap().issue().is_some());
        assert!(search.preview("Unchanged", "").unwrap().apply(&mut doc).is_none());
        assert_eq!(doc, saved());
        let plan = search.preview("rain", "dry").unwrap();
        for key in ["id", "revision", "text"] {
            let mut changed = doc.clone();
            match key {
                "id" => changed["id"] = json!("different"),
                "revision" => changed["revision"] = json!(8),
                _ => changed["data"]["captions"][31]["text"] = json!("a later edit"),
            }
            let before = changed.clone();
            assert!(plan.apply(&mut changed).is_none());
            assert_eq!(changed, before);
        }
    }
}
