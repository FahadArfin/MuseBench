//! Draft-only undo for cutouts. Each stroke is owned by either the active
//! mask or a history entry. Preview jobs only clone the active mask.
use super::{Selection, Stroke};
use std::collections::VecDeque;

const MAX_EDITS: usize = 2_000;
const MAX_HISTORY_POINTS: usize = 100_000;

enum Change {
    Stroke(Option<Stroke>),
    Reset {
        strokes: Vec<Stroke>,
        points: usize,
        inverted: bool,
    },
    Invert,
    Feather(u32),
}

impl Change {
    // Swapping an entry twice restores the mask and the entry. LIFO order
    // guarantees a committed stroke is always last when we remove it.
    fn swap(&mut self, mask: &mut Selection) {
        match self {
            Self::Stroke(slot) => {
                if let Some(stroke) = slot.take() {
                    mask.points += stroke.points.len();
                    mask.strokes.push(stroke);
                } else {
                    let stroke = mask.strokes.pop().expect("committed cutout stroke");
                    mask.points -= stroke.points.len();
                    *slot = Some(stroke);
                }
            }
            Self::Reset {
                strokes,
                points,
                inverted,
            } => {
                std::mem::swap(strokes, &mut mask.strokes);
                std::mem::swap(points, &mut mask.points);
                std::mem::swap(inverted, &mut mask.inverted);
            }
            Self::Invert => mask.invert(),
            Self::Feather(value) => std::mem::swap(value, &mut mask.feather),
        }
    }
}

pub struct SelectionEditor {
    mask: Selection,
    history: VecDeque<Change>,
    cursor: usize,
    pending: bool,
}

impl SelectionEditor {
    pub fn new(mask: Selection) -> Self {
        Self {
            mask,
            history: VecDeque::new(),
            cursor: 0,
            pending: false,
        }
    }

    pub fn mask(&self) -> &Selection {
        &self.mask
    }

    fn record(&mut self, change: Change) {
        self.history.truncate(self.cursor);
        self.history.push_back(change);
        if self.history.len() > MAX_EDITS {
            self.history.pop_front();
        }
        // Past resets own the only extra point buffers at the branch tip.
        // Undo/redo only transfers existing buffers between owners.
        if matches!(self.history.back(), Some(Change::Reset { .. })) {
            let mut kept = 0;
            for (index, entry) in self.history.iter().enumerate().rev() {
                if let Change::Reset { points, .. } = entry {
                    kept += points;
                    if kept > MAX_HISTORY_POINTS {
                        self.history.drain(..=index);
                        break;
                    }
                }
            }
        }
        self.cursor = self.history.len();
    }

    pub fn begin(&mut self, at: [f64; 2], radius: u32, erase: bool) -> bool {
        if self.pending || !self.mask.begin(at, radius, erase) {
            return false;
        }
        self.pending = true;
        true
    }

    pub fn extend(&mut self, at: [f64; 2]) -> bool {
        self.pending && self.mask.extend(at)
    }

    pub fn finish(&mut self) {
        if std::mem::take(&mut self.pending) {
            self.record(Change::Stroke(None));
        }
    }

    pub fn cancel(&mut self) -> bool {
        if !std::mem::take(&mut self.pending) {
            return false;
        }
        self.mask.undo();
        true
    }

    fn apply(&mut self, mut change: Change) {
        self.finish();
        change.swap(&mut self.mask);
        self.record(change);
    }

    pub fn clear(&mut self, all: bool) {
        if self.mask.count() != 0 || self.mask.inverted() != all {
            self.apply(Change::Reset {
                strokes: Vec::new(),
                points: 0,
                inverted: all,
            });
        }
    }

    pub fn invert(&mut self) {
        self.apply(Change::Invert);
    }

    pub fn set_feather(&mut self, value: u32) {
        let value = value.min(256);
        if value != self.mask.feather() {
            self.apply(Change::Feather(value));
        }
    }

    pub fn can_undo(&self) -> bool {
        self.pending || self.cursor != 0
    }
    pub fn can_redo(&self) -> bool {
        !self.pending && self.cursor < self.history.len()
    }

    pub fn undo(&mut self) -> bool {
        if self.cancel() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.cursor -= 1;
        self.history[self.cursor].swap(&mut self.mask);
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        self.history[self.cursor].swap(&mut self.mask);
        self.cursor += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> SelectionEditor {
        SelectionEditor::new(Selection::new("photo".to_owned(), 16, 16).unwrap())
    }

    fn pixels(editor: &SelectionEditor) -> Vec<u8> {
        editor.mask().raster(16, 16, || true).unwrap()
    }

    #[test]
    fn cutout_history_roundtrips_raster_and_discards_only_committed_branches() {
        let mut e = editor();
        assert!(e.begin([3., 3.], 2, false));
        assert!(e.extend([9., 6.]));
        e.finish();
        let painted = pixels(&e);
        e.set_feather(4);
        e.invert();
        assert!(e.begin([14., 14.], 1, true));
        e.finish();
        let edited = pixels(&e);
        e.clear(true);
        assert_eq!(pixels(&e), vec![255; 256]);
        e.clear(false);
        assert_eq!(pixels(&e), vec![0; 256]);
        assert!(e.undo() && e.undo());
        assert_eq!(pixels(&e), edited);
        assert!(e.undo() && e.undo() && e.undo());
        assert_eq!(pixels(&e), painted);
        assert!(e.begin([4., 4.], 2, false));
        assert!(e.cancel());
        assert!(e.redo() && e.redo() && e.redo());
        assert_eq!(pixels(&e), edited);
        assert!(e.redo() && e.redo());
        assert_eq!(pixels(&e), vec![0; 256]);
        assert!(e.undo());
        e.clear(true);
        assert!(e.can_redo());
        e.invert();
        assert!(!e.can_redo());
    }

    #[test]
    fn cutout_history_limits_survive_clear_and_replay() {
        let mut e = editor();
        for _ in 0..MAX_EDITS + 3 {
            e.invert();
        }
        assert_eq!(e.history.len(), MAX_EDITS);
        for _ in 0..6 {
            assert!(e.begin([1., 1.], 1, false));
            for i in 1..20_000 {
                assert!(e.extend([(i % 2) as f64, 3.]));
            }
            e.finish();
            e.clear(false);
        }
        let mut count = 0;
        while e.undo() {
            count += 1;
        }
        assert_eq!(count, 10);
        assert_eq!(e.mask().count(), 0);
        while e.redo() {}
        assert_eq!(e.mask().count(), 0);
    }
}
