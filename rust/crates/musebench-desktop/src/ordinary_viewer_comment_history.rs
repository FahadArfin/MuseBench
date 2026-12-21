//! Per-viewer inverse edits. Only changed rows are retained, never document
//! contents or handles. Replacing the snapshot also replaces this history.
use super::FileComment;
use std::collections::VecDeque;

pub(super) const LIMIT: usize = 50;

pub(super) enum Change {
    Insert(usize, FileComment),
    Delete(usize),
    Edit(usize, FileComment),
}

impl Change {
    fn apply(self, rows: &mut Vec<FileComment>) -> Option<Self> {
        match self {
            Self::Insert(i, row) if i <= rows.len() && rows.len() < LIMIT && row.validate() => {
                rows.insert(i, row);
                Some(Self::Delete(i))
            }
            Self::Delete(i) if i < rows.len() => Some(Self::Insert(i, rows.remove(i))),
            Self::Edit(i, row) if row.validate() => {
                let old = rows.get_mut(i)?;
                if (old.page, old.x, old.y) != (row.page, row.x, row.y) {
                    return None;
                }
                Some(Self::Edit(i, std::mem::replace(old, row)))
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    pub(super) revision: u64,
}

impl History {
    pub(super) fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn change(&mut self, rows: &mut Vec<FileComment>, change: Change) -> bool {
        let Some(inverse) = change.apply(rows) else { return false };
        if self.undo.len() == LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(inverse);
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub(super) fn available(&self, redo: bool) -> bool {
        if redo { !self.redo.is_empty() } else { !self.undo.is_empty() }
    }

    pub(super) fn step(&mut self, rows: &mut Vec<FileComment>, redo: bool) -> bool {
        let next = if redo { self.redo.pop() } else { self.undo.pop_back() };
        let Some(change) = next else { return false };
        let Some(inverse) = change.apply(rows) else {
            // Never replay another index-based edit after a disagreement.
            self.clear();
            return false;
        };
        if redo { self.undo.push_back(inverse); } else { self.redo.push(inverse); }
        self.revision = self.revision.wrapping_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(page: u32, note: &str) -> FileComment {
        FileComment { page, x: 0.25, y: 0.75, note: note.into(), quote: Some("passage".into()) }
    }

    #[test]
    fn viewer_comment_history_preserves_order_quotes_and_coordinates() {
        let (mut history, mut rows) = (History::default(), vec![]);
        assert!(history.change(&mut rows, Change::Insert(0, row(2, "A"))));
        assert!(history.change(&mut rows, Change::Insert(1, row(1, "B"))));
        let mut edited = row(2, "updated");
        edited.quote = None;
        assert!(history.change(&mut rows, Change::Edit(0, edited)));
        assert!(history.change(&mut rows, Change::Delete(0)));
        assert_eq!(rows[0].note, "B");
        assert!(history.step(&mut rows, false));
        assert_eq!(rows[0].note, "updated");
        assert!(history.step(&mut rows, false));
        assert_eq!(rows[0].quote.as_deref(), Some("passage"));
        assert_eq!((rows[0].page, rows[0].x, rows[0].y), (2, 0.25, 0.75));
        assert!(history.step(&mut rows, true));
        assert!(rows[0].quote.is_none());
        assert!(history.step(&mut rows, true));
        assert_eq!(rows[0].note, "B");
        assert!(!history.available(true));
    }

    #[test]
    fn viewer_comment_history_rejects_invalid_changes_and_clears_redo_on_branch() {
        let (mut history, mut rows) = (History::default(), vec![]);
        assert!(history.change(&mut rows, Change::Insert(0, row(1, "first"))));
        assert!(!history.change(&mut rows, Change::Edit(0, row(2, "moved"))));
        assert!(history.step(&mut rows, false));
        assert!(rows.is_empty());
        assert!(!history.change(&mut rows, Change::Insert(0, row(1, " "))));
        assert!(history.available(true));
        assert!(history.change(&mut rows, Change::Insert(0, row(3, "second"))));
        assert!(!history.available(true));
        for i in 1..LIMIT {
            assert!(history.change(&mut rows, Change::Insert(i, row(1, "more"))));
        }
        assert!(!history.change(&mut rows, Change::Insert(LIMIT, row(1, "overflow"))));
        assert!(history.change(&mut rows, Change::Delete(0)));
        assert_eq!(history.undo.len(), LIMIT);
        let revision = history.revision;
        history.clear();
        assert_ne!(history.revision, revision);
        assert!(!history.available(false) && !history.available(true));
    }
}
