// Window-session drafts retain the original file text and SHA-1 until explicitly saved or discarded.
use std::{collections::BTreeMap, sync::Arc};
pub(crate) const FILE_BYTES: usize = 5 * 1024 * 1024;
const PAGE_BYTES: usize = 24 * 1024;
const BUFFER_BYTES: usize = 128 * 1024 * 1024;
type Key = (String, String);
struct Draft {
    initial: Arc<str>,
    hash: String,
    text: String,
}
struct Active {
    identity: Arc<()>,
    key: Key,
    draft: Draft,
    disk: Arc<str>,
    disk_hash: String,
    start: usize,
    end: usize,
    reviewed: bool,
    review_start: usize,
    stale: bool,
    undo: Option<Replacement>,
}
struct Replacement {
    before: String,
    after_hash: [u8; 32],
    selection: std::ops::Range<usize>,
}
#[derive(Clone, Copy)]
pub(super) enum SourceAction { Previous, Next, Replace, ReplaceAll, Undo }
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SaveShortcut { Clean, Save, Review, Reload }

pub(super) struct SourceHit {
    pub page: String,
    pub selection: std::ops::Range<usize>,
    pub status: String,
}
#[derive(Default)]
pub(crate) struct Buffers {
    parked: BTreeMap<Key, Draft>,
    active: Option<Active>,
    discard: Option<Key>,
}
include!("ordinary_sites_replace_review.rs");

fn page_end(text: &str, start: usize) -> usize {
    let mut end = (start + PAGE_BYTES).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}
impl Buffers {
    pub(crate) fn current_dirty(&self, visible: &str) -> bool {
        self.active.as_ref().is_some_and(|a| {
            let old = &a.draft.text;
            if visible == &old[a.start..a.end] {
                return old.as_str() != a.draft.initial.as_ref();
            }
            let initial = a.draft.initial.as_ref();
            old.len() - (a.end - a.start) + visible.len() != initial.len()
                || !initial.starts_with(&old[..a.start])
                || !initial.ends_with(&old[a.end..])
                || initial.get(a.start..a.start + visible.len()) != Some(visible)
        })
    }
    fn flush(&mut self, visible: &str) -> Result<(), &'static str> {
        let Some(a) = &mut self.active else {
            return Ok(());
        };
        if a.draft.text.len() - (a.end - a.start) + visible.len() > FILE_BYTES {
            return Err("The edited file exceeds 5 MiB. Shorten the current page to keep editing.");
        }
        if &a.draft.text[a.start..a.end] != visible {
            a.draft.text.replace_range(a.start..a.end, visible);
            a.end = a.start + visible.len();
        }
        Ok(())
    }
    pub(crate) fn can_park(&self, visible: &str) -> Result<(), &'static str> {
        let Some(a) = self.active.as_ref() else {
            return Ok(());
        };
        let length = a.draft.text.len() - (a.end - a.start) + visible.len();
        if length > FILE_BYTES {
            return Err("The edited file exceeds 5 MiB. Shorten the current page.");
        }
        if self.current_dirty(visible) {
            let other = self
                .parked
                .values()
                .map(|v| v.text.len() + v.initial.len())
                .sum::<usize>();
            if other + length + a.draft.initial.len() > BUFFER_BYTES {
                return Err(
                    "Save this edit or discard another file edit before opening more files.",
                );
            }
        }
        Ok(())
    }
    pub(crate) fn park(&mut self, visible: &str) -> Result<(), &'static str> {
        self.can_park(visible)?;
        self.flush(visible)?;
        if let Some(a) = self.active.take() {
            if a.draft.text.as_str() != a.draft.initial.as_ref() {
                self.parked.insert(a.key, a.draft);
            }
        }
        Ok(())
    }
    pub(crate) fn open(
        &mut self,
        site: &str,
        file: &str,
        disk: String,
        hash: String,
        reset: bool,
    ) -> String {
        let key = (site.to_owned(), file.to_owned());
        self.discard = None;
        let previous = self.parked.remove(&key);
        let disk: Arc<str> = disk.into();
        let draft = previous.filter(|_| !reset).unwrap_or_else(|| Draft {
            initial: disk.clone(),
            hash: hash.clone(),
            text: disk.to_string(),
        });
        let end = page_end(&draft.text, 0);
        let visible = draft.text[..end].to_owned();
        self.active = Some(Active {
            identity: Arc::new(()),
            key,
            draft,
            disk,
            disk_hash: hash,
            start: 0,
            end,
            reviewed: false,
            review_start: 0,
            stale: false,
            undo: None,
        });
        visible
    }
    pub(crate) fn full(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.draft.text.as_str())
    }
    pub(super) fn saved_source(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.disk.as_ref())
    }
    pub(super) fn active_identity(&self) -> Option<Arc<()>> {
        self.active.as_ref().map(|active| active.identity.clone())
    }
    pub(super) fn is_active_identity(&self, expected: &Arc<()>) -> bool {
        self.active.as_ref().is_some_and(|active| Arc::ptr_eq(&active.identity, expected))
    }
    pub(crate) fn bounds(&self) -> Option<(usize, usize, usize)> {
        self.active
            .as_ref()
            .map(|a| (a.start, a.end, a.draft.text.len()))
    }
    pub(crate) fn page(&mut self, visible: &str, forward: bool) -> Result<String, &'static str> {
        self.flush(visible)?;
        let a = self.active.as_mut().ok_or("Open a file first.")?;
        if forward && a.end < a.draft.text.len() {
            a.start = a.end;
            a.end = page_end(&a.draft.text, a.start);
        }
        if !forward && a.start > 0 {
            a.end = a.start;
            a.start = a.end.saturating_sub(PAGE_BYTES);
            while !a.draft.text.is_char_boundary(a.start) {
                a.start += 1;
            }
        }
        Ok(a.draft.text[a.start..a.end].to_owned())
    }
    pub(crate) fn conflict(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.draft.hash != a.disk_hash)
    }
    pub(crate) fn replace_text(&mut self, text: String) -> Option<String> {
        let a = self.active.as_mut()?;
        if text.len() > FILE_BYTES {
            return None;
        }
        a.draft.text = text;
        a.undo = None;
        a.start = 0;
        a.end = page_end(&a.draft.text, 0);
        a.reviewed = false;
        Some(a.draft.text[..a.end].to_owned())
    }
    pub(super) fn replacement_available(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.undo.is_some())
    }

    // Search the complete unsaved draft, including a result that starts on
    // one page and ends on the next. GPUI selections and string ranges both
    // use UTF-8 byte offsets.
    pub(super) fn search(
        &mut self,
        visible: &str,
        selection: std::ops::Range<usize>,
        query: &str,
        replacement: &str,
        command: SourceAction,
    ) -> Result<SourceHit, &'static str> {
        use sha2::{Digest, Sha256};
        if visible.get(selection.clone()).is_none() {
            return Err("Select the text again.");
        }
        self.flush(visible)?;
        let active = self.active.as_mut().ok_or("Open a source file first.")?;
        let selection = active.start + selection.start .. active.start + selection.end;
        let text = &mut active.draft.text;
        if !matches!(command, SourceAction::Undo) && (query.is_empty() || query.len() > 4096) {
            return Err("Enter an exact search up to 4 KiB.");
        }
        let (found, status) = match command {
            SourceAction::Previous | SourceAction::Next => {
                let at = if matches!(command, SourceAction::Next) {
                    text[selection.end..].find(query).map(|n|n + selection.end).or_else(||text.find(query))
                } else {
                    text[..selection.start].rfind(query).or_else(||text.rfind(query))
                }.ok_or("No exact matches in the current file.")?;
                let prefix = &text[..at];
                let line = 1 + prefix.bytes().filter(|&b|b == b'\n').count();
                let column = 1 + prefix.rsplit('\n').next().unwrap_or("").chars().count();
                (at..at + query.len(), format!("Line {line}, column {column}"))
            }
            SourceAction::Replace | SourceAction::ReplaceAll => {
                let all = matches!(command, SourceAction::ReplaceAll);
                let (at, count) = if all {
                    let mut occurrences = text.match_indices(query);
                    let (at, _) = occurrences.next().ok_or("No exact matches in the current file.")?;
                    (at, 1 + occurrences.count())
                } else {
                    if text.get(selection.clone()) != Some(query) {
                        return Err("Use Find next or select the exact match to replace.");
                    }
                    (selection.start, 1)
                };
                replacement_size(text.len(), count, query, replacement)?;
                let changed = if all {
                    text.replace(query, replacement)
                } else {
                    let mut copy = text.clone();
                    copy.replace_range(selection.clone(), replacement);
                    copy
                };
                let before = std::mem::replace(text, changed);
                active.undo = Some(Replacement {
                    before, after_hash: Sha256::digest(text.as_bytes()).into(),
                    selection: at..at + query.len(),
                });
                active.reviewed = false;
                (at..at + replacement.len(), format!("Replaced {count} in the draft. Save the file to keep the change."))
            }
            SourceAction::Undo => {
                let undo = active.undo.as_ref().ok_or("No replacements to undo.")?;
                if undo.after_hash != <[u8;32]>::from(Sha256::digest(text.as_bytes())) {
                    return Err("The source changed after the replacement. Your newer edits were kept.");
                }
                let undo = active.undo.take().ok_or("No replacements to undo.")?;
                *text = undo.before;
                active.reviewed = false;
                (undo.selection, "Replacement undone.".to_owned())
            }
        };
        active.start = found.start.saturating_sub(PAGE_BYTES / 3);
        while !text.is_char_boundary(active.start) { active.start += 1; }
        active.end = page_end(text, active.start);
        Ok(SourceHit {
            page: text[active.start..active.end].to_owned(),
            selection: found.start - active.start .. found.end - active.start,
            status,
        })
    }
    pub(crate) fn invalidate_review(&mut self) {
        if let Some(a) = &mut self.active {
            a.stale = true;
            a.reviewed = false;
            a.review_start = 0;
        }
    }
    pub(crate) fn stale(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.stale)
    }
    pub(crate) fn review(&mut self) {
        if let Some(a) = self.active.as_mut().filter(|a| !a.stale) {
            a.reviewed = true;
            a.review_start = 0;
        }
    }
    pub(crate) fn review_bounds(&self) -> Option<(usize, usize, usize)> {
        let a = self.active.as_ref().filter(|a| a.reviewed)?;
        Some((
            a.review_start,
            page_end(&a.disk, a.review_start),
            a.disk.len(),
        ))
    }
    pub(crate) fn move_review(&mut self, forward: bool) {
        let Some(a) = self.active.as_mut().filter(|a| a.reviewed) else {
            return;
        };
        let end = page_end(&a.disk, a.review_start);
        if forward && end < a.disk.len() {
            a.review_start = end;
        }
        if !forward {
            a.review_start = a.review_start.saturating_sub(PAGE_BYTES);
            while !a.disk.is_char_boundary(a.review_start) {
                a.review_start += 1;
            }
        }
    }
    pub(crate) fn reviewed(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.reviewed)
    }
    pub(crate) fn conflict_details(&self) -> Option<(&str, &str, &str)> {
        let a = self
            .active
            .as_ref()
            .filter(|a| a.reviewed && a.draft.hash != a.disk_hash)?;
        let end = page_end(&a.disk, a.review_start);
        Some((&a.draft.hash, &a.disk_hash, &a.disk[a.review_start..end]))
    }
    // A keystroke can open the conflict review but never confirm replacement.
    pub(super) fn save_shortcut(&mut self, visible: &str) -> SaveShortcut {
        if self.stale() {
            return SaveShortcut::Reload;
        }
        if !self.current_dirty(visible) {
            return SaveShortcut::Clean;
        }
        if self.conflict() {
            if !self.reviewed() {
                self.review();
            }
            return SaveShortcut::Review;
        }
        SaveShortcut::Save
    }

    pub(crate) fn save_text(
        &mut self,
        visible: &str,
        replace: bool,
    ) -> Result<String, &'static str> {
        self.flush(visible)?;
        if self.stale() {
            return Err("Reload the current saved file before saving.");
        }
        if self.conflict() && !(replace && self.reviewed()) {
            return Err("Review the newer saved file before replacing it.");
        }
        Ok(self
            .active
            .as_ref()
            .ok_or("Open a file first.")?
            .draft
            .text
            .clone())
    }
    pub(crate) fn discard_current(&mut self) -> Option<String> {
        let a = self.active.take()?;
        Some(self.open(&a.key.0, &a.key.1, a.disk.to_string(), a.disk_hash, true))
    }
    pub(crate) fn parked_files(&self) -> impl Iterator<Item = (&String, &String, bool)> {
        self.parked
            .keys()
            .map(|k| (&k.0, &k.1, self.discard.as_ref() == Some(k)))
    }
    pub(crate) fn discard_parked(&mut self, site: String, file: String) {
        let key = (site, file);
        if self.discard.as_ref() == Some(&key) {
            self.parked.remove(&key);
            self.discard = None;
        } else if self.parked.contains_key(&key) {
            self.discard = Some(key);
        }
    }
    pub(crate) fn other_dirty(&self) -> usize {
        self.parked.len()
    }
}

#[cfg(test)]
mod sites_save_shortcut_tests {
    use super::{Buffers, SaveShortcut, PAGE_BYTES};

    #[test]
    fn replacement_identity_is_invalidated_when_same_file_reopens() {
        let mut buffers = Buffers::default();
        buffers.open("one", "index.html", "same".into(), "v1".into(), false);
        let first = buffers.active_identity().unwrap();
        assert!(buffers.is_active_identity(&first));
        buffers.open("one", "index.html", "same".into(), "v1".into(), false);
        assert!(!buffers.is_active_identity(&first));
        assert!(buffers.is_active_identity(&buffers.active_identity().unwrap()));
    }

    #[test]
    fn stale_undo_identity_does_not_follow_a_file_round_trip() {
        use super::SourceAction;
        let mut buffers = Buffers::default();
        let first = buffers.open("one", "a.css", "a".into(), "v1".into(), false);
        let hit = buffers.search(&first, 0..1, "a", "b", SourceAction::Replace).unwrap();
        let old = buffers.active_identity().unwrap();
        buffers.park(&hit.page).unwrap();
        buffers.open("one", "b.css", "a".into(), "v1".into(), false);
        let other = buffers.search("a", 0..1, "a", "c", SourceAction::Replace).unwrap();
        assert!(!buffers.is_active_identity(&old));
        buffers.park(&other.page).unwrap();
        let reopened = buffers.open("one", "a.css", "a".into(), "v1".into(), false);
        assert_eq!(reopened, "b");
        assert!(!buffers.is_active_identity(&old));
        assert!(!buffers.replacement_available());
    }

    #[test]
    fn save_shortcut_handles_dirty_pages_and_stale_files() {
        let mut buffers = Buffers::default();
        let first = buffers.open("one", "index.html", "a".repeat(PAGE_BYTES + 2), "v1".into(), false);
        assert_eq!(buffers.save_shortcut(&first), SaveShortcut::Clean);
        let last = buffers.page("edited", true).unwrap();
        assert_eq!(buffers.save_shortcut(&last), SaveShortcut::Save);
        assert_eq!(buffers.save_text(&last, false).unwrap(), "editedaa");
        buffers.invalidate_review();
        assert_eq!(buffers.save_shortcut(&last), SaveShortcut::Reload);
        assert!(buffers.save_text(&last, false).is_err());
    }

    #[test]
    fn repeated_save_only_opens_review_and_keeps_the_review_position() {
        let mut buffers = Buffers::default();
        buffers.open("one", "styles.css", "old".into(), "v1".into(), false);
        buffers.park("mine").unwrap();
        let visible = buffers.open("one", "styles.css", "b".repeat(PAGE_BYTES + 5), "v2".into(), false);
        assert_eq!(visible, "mine");
        assert_eq!(buffers.save_shortcut(&visible), SaveShortcut::Review);
        buffers.move_review(true);
        assert_eq!(buffers.save_shortcut(&visible), SaveShortcut::Review);
        assert_eq!(buffers.review_bounds().unwrap().0, PAGE_BYTES);
        assert!(buffers.save_text(&visible, false).is_err());
        assert_eq!(buffers.full(), Some("mine"));
    }
}
