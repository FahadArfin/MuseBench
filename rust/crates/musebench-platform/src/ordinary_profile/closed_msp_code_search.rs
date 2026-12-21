use super::*;
use musebench_core::ordinary_code_protocol::OrdinaryCodeHistoryFindParams;
use serde_json::value::{RawValue, to_raw_value};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write as _,
};

/// Only digests of issued owner/query/cursor combinations remain on the session.
#[derive(Default)]
pub(crate) struct FindCursors {
    issued: VecDeque<String>,
}
impl FindCursors {
    fn remember(&mut self, key: String) {
        if self.issued.contains(&key) {
            return;
        }
        if self.issued.len() == 128 {
            self.issued.pop_front();
        }
        self.issued.push_back(key);
    }
}

enum CursorLeaseError { Busy, Poisoned }

fn cursor_lease(lock: &std::sync::Mutex<FindCursors>)
    -> std::result::Result<std::sync::MutexGuard<'_, FindCursors>, CursorLeaseError>
{
    lock.try_lock().map_err(|error| match error {
        std::sync::TryLockError::WouldBlock => CursorLeaseError::Busy,
        std::sync::TryLockError::Poisoned(_) => CursorLeaseError::Poisoned,
    })
}

#[cfg(test)]
mod cursor_lease_tests {
    use super::*;

    #[test]
    fn concurrent_history_search_does_not_wait_for_cursor_lease() {
        let lock = std::sync::Mutex::new(FindCursors::default());
        let lease = cursor_lease(&lock).ok().unwrap();
        assert!(matches!(cursor_lease(&lock), Err(CursorLeaseError::Busy)));
        drop(lease);
        assert!(cursor_lease(&lock).is_ok());
    }
}

pub(super) struct SavedFindResult {
    display: Value,
    wire: Box<RawValue>,
}
impl Serialize for SavedFindResult {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.wire.serialize(serializer)
    }
}
impl SavedFindResult {
    fn new(display: Value) -> Option<Self> {
        let hit = if let Some(hit) = display["hit"].as_object() {
            let units: Vec<u16> = serde_json::from_value(hit.get("excerptUnits")?.clone()).ok()?;
            if units.len() > 1200 {
                return None;
            }
            let mut fields = BTreeMap::new();
            for (k, v) in hit {
                if k != "excerpt" && k != "excerptUnits" {
                    fields.insert(k.as_str(), to_raw_value(v).ok()?);
                }
            }
            // JS slice uses UTF-16 units. Escaped units preserve an isolated
            // surrogate at an excerpt boundary even though Rust str cannot.
            let mut encoded = String::with_capacity(units.len() * 6 + 2);
            encoded.push('"');
            for unit in units {
                write!(&mut encoded, "\\u{unit:04x}").ok()?;
            }
            encoded.push('"');
            fields.insert("excerpt", RawValue::from_string(encoded).ok()?);
            Some(fields)
        } else if display["hit"].is_null() {
            None
        } else {
            return None;
        };
        #[derive(Serialize)]
        struct Wire<'a> {
            coverage: &'a str,
            wrapped: bool,
            hit: Option<BTreeMap<&'a str, Box<RawValue>>>,
        }
        let wire = to_raw_value(&Wire {
            coverage: display["coverage"].as_str()?,
            wrapped: display["wrapped"].as_bool()?,
            hit,
        })
        .ok()?;
        Some(Self { display, wire })
    }
}

impl RetainedCodeRead<'_> {
    fn cursor_key(&self, query: &str, message: &str, offset: u64) -> String {
        let source = &self.saved.source;
        let stamp = &source.stamp;
        digest(
            &json!([
                source.epoch,
                stamp.modified,
                stamp.bytes,
                stamp.counter,
                self.generation(),
                query,
                message,
                offset
            ])
            .to_string(),
        )
    }
    pub(super) fn find(
        &self,
        wire: &Value,
        deadline: Instant,
    ) -> std::result::Result<Outcome, ProcessError> {
        musebench_core::ordinary_code_protocol::validate_request_value(wire)
            .map_err(|_| ProcessError::Rejected)?;
        let input: OrdinaryCodeHistoryFindParams =
            serde_json::from_value(wire["params"].clone()).map_err(|_| ProcessError::Rejected)?;
        let stale = || Outcome::Error {
            code: "stale",
            message: "The chat, search result or cursor changed.",
        };
        if input.project_id != self.saved.project_id() || input.task_id != self.saved.task_id() {
            return Ok(stale());
        }
        // Do not wait behind another search holding the cursor lease. The
        // caller can retry with a fresh search after the current read ends.
        let mut cursors = match cursor_lease(&self.saved.find_cursors) {
            Ok(cursors) => cursors,
            Err(CursorLeaseError::Busy) => return Ok(Outcome::Error {
                code: "unavailable",
                message: "Another history search is in progress. Try again.",
            }),
            Err(CursorLeaseError::Poisoned) => return Err(ProcessError::Rejected),
        };
        if let Some(cursor) = &input.cursor {
            if !cursors.issued.contains(&self.cursor_key(
                &input.query,
                &cursor.message_id,
                cursor.offset,
            )) {
                return Ok(stale());
            }
        }
        let value = crate::ordinary_profile::OrdinarySavedTranscript::find(
            self.saved.source.roots.profile.clone(),
            &input,
            deadline,
        );
        if self.current(deadline).is_err() {
            return Ok(stale());
        }
        let result = match value {
            Err(ColdComposerError::Stale) => return Ok(stale()),
            Ok(value) => SavedFindResult::new(value),
            Err(_) => None,
        };
        let Some(found) = result else {
            return Ok(Outcome::Error {
                code: "unavailable",
                message: "The original saved history could not be read.",
            });
        };
        if let Some(id) = found.display["hit"]["messageId"].as_str() {
            let offset = found.display["hit"]["offset"]
                .as_u64()
                .ok_or(ProcessError::Rejected)?;
            cursors.remember(self.cursor_key(&input.query, id, offset));
        }
        Ok(Outcome::Result(PublicRead::History(found)))
    }
    pub fn find_chat_history(
        mut self,
        params: &OrdinaryCodeHistoryFindParams,
        deadline: Instant,
    ) -> std::result::Result<Value, ProcessError> {
        self.negotiate(HISTORY_GRANT, deadline)?;
        let read = desktop_request(
            "find",
            HISTORY,
            serde_json::to_value(params).map_err(|_| ProcessError::Rejected)?,
            self.generation(),
        );
        match self.request(&read, deadline)?.outcome {
            Outcome::Result(PublicRead::History(value)) => Ok(value.display),
            _ => Err(ProcessError::Rejected),
        }
    }
}
