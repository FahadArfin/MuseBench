//! Bounded draft snapshots for the native rich-text editor.
use super::Draft;
use std::{collections::VecDeque, ops::Range};

const MAX_STEPS: usize = 64;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Snapshot {
    pub draft: Draft,
    pub selection: Range<usize>,
    pub reversed: bool,
}

impl Snapshot {
    fn bytes(&self) -> usize {
        self.draft.history_bytes().saturating_add(std::mem::size_of::<Self>())
    }
}

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
    bytes: usize,
    // A missing intermediate state makes older snapshots unsafe to apply.
    blocked: bool,
}

impl History {
    pub(super) fn record(&mut self, before: Snapshot) {
        if self.blocked { return; }
        let size = before.bytes();
        if size > MAX_BYTES {
            self.blocked = true;
            return;
        }
        for snapshot in self.redo.drain(..) {
            self.bytes = self.bytes.saturating_sub(snapshot.bytes());
        }
        self.undo.push_back(before);
        self.bytes = self.bytes.saturating_add(size);
        while self.undo.len() + self.redo.len() > MAX_STEPS || self.bytes > MAX_BYTES {
            if let Some(old) = self.undo.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.bytes());
            } else { break; }
        }
    }

    pub(super) fn step(&mut self, redo: bool, current: Snapshot) -> Option<Snapshot> {
        if self.blocked { return None; }
        let size = current.bytes();
        if size > MAX_BYTES { return None; }
        let source = if redo { &mut self.redo } else { &mut self.undo };
        let next = source.pop_back()?;
        self.bytes = self.bytes.saturating_sub(next.bytes());
        let target = if redo { &mut self.undo } else { &mut self.redo };
        target.push_back(current);
        self.bytes = self.bytes.saturating_add(size);
        // Keep the newly saved inverse state; discard only the most distant
        // history while meeting both bounds.
        while self.undo.len() + self.redo.len() > MAX_STEPS || self.bytes > MAX_BYTES {
            let old = if redo { self.redo.pop_front().or_else(|| self.undo.pop_front()) }
                else { self.undo.pop_front().or_else(|| self.redo.pop_front()) };
            if let Some(old) = old { self.bytes = self.bytes.saturating_sub(old.bytes()); }
            else { break; }
        }
        Some(next)
    }

    pub(super) fn available(&self, redo: bool) -> bool {
        !self.blocked && !(if redo { &self.redo } else { &self.undo }).is_empty()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn rich_delete_undo_redo_preserves_unicode_mixed_marks_colors_and_selection() {
    use musebench_core::work::creative_edit::controls::document::Document;
    use serde_json::json;

    let data = json!({
        "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
            "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":true},
        "blocks":[{"id":"intro","type":"paragraph","runs":[
            {"text":"A🧭","bold":true,"color":"#123456"},
            {"text":"界Z","italic":true,"highlight":"#FFFF00"}
        ]}]
    });
    let document = Document::read(&data, 0).unwrap();
    let mut draft = Draft::open(&document.blocks[0].fields).unwrap();
    let initial_spans = draft.spans().into_iter()
        .map(|span| (span.bytes, span.marks, span.colors)).collect::<Vec<_>>();
    assert_eq!(draft.text(), "A🧭界Z");
    assert_eq!(initial_spans.len(), 2);
    assert_eq!(initial_spans[0].2.foreground, Some(0x123456));
    assert_eq!(initial_spans[1].2.highlight, Some(0xFFFF00));

    let selection = 1.."A🧭界".len();
    let mut history = History::default();
    history.record(Snapshot { draft: draft.clone(), selection: selection.clone(), reversed: true });
    draft.input("AZ", selection.start).unwrap();
    let after_spans = draft.spans().into_iter()
        .map(|span| (span.bytes, span.marks, span.colors)).collect::<Vec<_>>();
    assert_eq!(draft.text(), "AZ");
    assert_eq!(after_spans.len(), 2);
    assert_eq!(after_spans[0].1, initial_spans[0].1);
    assert_eq!(after_spans[0].2, initial_spans[0].2);
    assert_eq!(after_spans[1].1, initial_spans[1].1);
    assert_eq!(after_spans[1].2, initial_spans[1].2);

    let restored = history.step(false, Snapshot {
        draft: draft.clone(), selection: 1..1, reversed: false,
    }).unwrap();
    assert_eq!(restored.draft.text(), "A🧭界Z");
    assert_eq!(restored.selection, selection);
    assert!(restored.reversed);
    assert_eq!(restored.draft.spans().into_iter()
        .map(|span| (span.bytes, span.marks, span.colors)).collect::<Vec<_>>(), initial_spans);

    let redone = history.step(true, restored).unwrap();
    assert_eq!(redone.draft.text(), "AZ");
    assert_eq!(redone.selection, 1..1);
    assert!(!redone.reversed);
    assert_eq!(redone.draft.spans().into_iter()
        .map(|span| (span.bytes, span.marks, span.colors)).collect::<Vec<_>>(), after_spans);
}
