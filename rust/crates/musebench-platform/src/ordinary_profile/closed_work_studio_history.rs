//! Undo and redo retain authored document content only for this editor process.
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone)]
struct Entry {
    bytes: Arc<[u8]>,
    cost: usize,
}
impl Entry {
    fn new(bytes: Vec<u8>) -> Self {
        // History accounting must never panic after a save has committed. Keep
        // the original bytes even if an unexpected caller provides invalid UTF-8.
        let cost = match std::str::from_utf8(&bytes) {
            Ok(text) => text.encode_utf16().count().saturating_mul(2),
            Err(_) => bytes.len().saturating_mul(2),
        };
        Self {
            bytes: bytes.into(),
            cost,
        }
    }
}

#[derive(Default)]
struct Stack(VecDeque<Entry>);
impl Stack {
    fn cost(&self) -> usize {
        self.0.iter().map(|e| e.cost).sum()
    }
    fn push(&mut self, entry: Entry) {
        self.0.push_back(entry);
        while self.0.len() > 1 && (self.0.len() > 50 || self.cost() > 16 * 1024 * 1024) {
            self.0.pop_front();
        }
    }
}

struct Session {
    item: String,
    revision: u64,
    hash: String,
    undo: Stack,
    redo: Stack,
}
#[derive(Default)]
pub(super) struct History(VecDeque<Session>);
impl History {
    pub(super) fn viewed(&mut self, id: &str, revision: u64, hash: &str) -> (bool, bool) {
        let Some(i) = self.0.iter().position(|s| s.item == id) else {
            return (false, false);
        };
        let s = self.0.remove(i).unwrap();
        if s.revision != revision || s.hash != hash {
            return (false, false);
        }
        let flags = (!s.undo.0.is_empty(), !s.redo.0.is_empty());
        self.0.push_back(s);
        flags
    }
    pub(super) fn target(
        &self,
        id: &str,
        revision: u64,
        hash: &str,
        redo: bool,
    ) -> Option<Arc<[u8]>> {
        let s = self
            .0
            .iter()
            .find(|s| s.item == id && s.revision == revision && s.hash == hash)?;
        let stack = if redo { &s.redo } else { &s.undo };
        stack.0.back().map(|e| e.bytes.clone())
    }
    pub(super) fn committed(
        &mut self,
        id: &str,
        revision: u64,
        hash: String,
        before: Vec<u8>,
        step: Option<bool>,
    ) {
        let mut s = self
            .0
            .iter()
            .position(|s| s.item == id)
            .and_then(|i| self.0.remove(i))
            .unwrap_or_else(|| Session {
                item: id.into(),
                revision,
                hash: String::new(),
                undo: Stack::default(),
                redo: Stack::default(),
            });
        let entry = Entry::new(before);
        match step {
            None => {
                s.undo.push(entry);
                s.redo.0.clear();
            }
            Some(true) => {
                s.redo.0.pop_back();
                s.undo.push(entry);
            }
            Some(false) => {
                s.undo.0.pop_back();
                s.redo.push(entry);
            }
        }
        s.revision = revision;
        s.hash = hash;
        self.0.push_back(s);
        while self.0.len() > 1
            && (self.0.len() > 8
                || self
                    .0
                    .iter()
                    .map(|s| s.undo.cost() + s.redo.cost())
                    .sum::<usize>()
                    > 64 * 1024 * 1024)
        {
            self.0.pop_front();
        }
    }
}

#[cfg(test)]
mod entry_tests {
    use super::Entry;

    #[test]
    fn invalid_utf8_history_does_not_panic_or_change_bytes() {
        let entry = Entry::new(vec![0xff, 0x61]);
        assert_eq!(&*entry.bytes, &[0xff, 0x61]);
        assert_eq!(entry.cost, 4);
    }
}
