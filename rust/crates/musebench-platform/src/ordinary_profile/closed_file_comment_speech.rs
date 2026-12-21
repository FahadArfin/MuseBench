use super::super::super::dictation_recovery_store::{
    DictationRecoveryStore, RecoveryError, RecoveryRead,
};
use std::sync::{Mutex, MutexGuard, TryLockError};

// Speech recovery runs on a background worker. Brief contention should not
// discard a recognized segment, but an unavailable owner must not stall it
// indefinitely on the mutex. Filesystem calls can still block in the OS;
// check the deadline again after those calls before publishing or committing.
fn check_deadline(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline { Err(Stale) } else { Ok(()) }
}

fn lock_until<T>(mutex: &Mutex<T>, deadline: Instant) -> Result<MutexGuard<'_, T>> {
    loop {
        let now = Instant::now();
        if now >= deadline { return Err(Stale); }
        match mutex.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err(Stale),
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(deadline.saturating_duration_since(now).min(std::time::Duration::from_millis(10)));
            }
        }
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn speech_deadline_rejects_expired_work() {
        assert!(check_deadline(Instant::now()).is_err());
        assert!(check_deadline(Instant::now() + std::time::Duration::from_secs(1)).is_ok());
    }

    #[::core::prelude::v1::test]
    fn speech_lock_stops_at_deadline_and_recovers_after_release() {
        let mutex = Mutex::new(7);
        let held = mutex.lock().unwrap();
        assert!(lock_until(&mutex, Instant::now()).is_err());
        drop(held);
        assert_eq!(*lock_until(&mutex, Instant::now() + std::time::Duration::from_secs(1)).unwrap(), 7);
    }
}

pub struct FileCommentSpeech {
    folder: Arc<Mutex<OrdinaryProjectDocuments>>,
    _source: File,
    tag: [u8; 32],
    store: DictationRecoveryStore,
    observed: RecoveryRead,
}
pub struct FileCommentInsertion {
    text: String,
    tag: [u8; 32],
    remaining: Option<String>,
    original: String,
}
impl FileCommentInsertion {
    pub fn text(&self) -> &str {
        &self.text
    }
}
fn speech_error(e: RecoveryError) -> ColdComposerError {
    match e {
        RecoveryError::Conflict => Stale,
        RecoveryError::Unknown => Unknown,
        _ => Unsupported,
    }
}
fn space(ch: char) -> bool {
    ch == '\u{feff}' || ch.is_whitespace() && ch != '\u{85}'
}
fn gap(before: &str, after: &str) -> &'static str {
    if before.chars().last().is_some_and(|c| !space(c))
        && after.chars().next().is_some_and(|c| !space(c))
    {
        " "
    } else {
        ""
    }
}
impl FileCommentSpeech {
    pub fn open(
        folder: Arc<Mutex<OrdinaryProjectDocuments>>,
        source: &DocumentCommentSource,
        revision: &str,
        index: usize,
        page: u32,
        deadline: Instant,
    ) -> Result<Self> {
        if index >= 50 || !(1..=100_000).contains(&page) {
            return Err(Unsupported);
        }
        let (file, tag, store, observed) = {
            let doc = lock_until(&folder, deadline)?;
            let (file, path) = doc.hold_comment_source(source, revision, deadline)?;
            let ident = serde_json::to_vec(&(
                "file-comment",
                &doc.project,
                &doc.task,
                path,
                revision,
                index,
                page,
            ))
            .map_err(|_| Unsupported)?;
            let tag: [u8; 32] = Sha256::digest(ident).into();
            let store =
                DictationRecoveryStore::open(doc.roots.profile.clone()).map_err(speech_error)?;
            let observed = store.read_comment(&tag).map_err(speech_error)?;
            check_deadline(deadline)?;
            (file, tag, store, observed)
        };
        Ok(Self {
            folder,
            _source: file,
            tag,
            store,
            observed,
        })
    }
    fn hold_target(&self, deadline: Instant) -> Result<File> {
        let doc = lock_until(&self.folder, deadline)?;
        let db = database_file(&doc.roots, 1)?;
        if file_identity(&db)? != doc.db_id {
            return Err(Stale);
        }
        doc.verify(deadline)?;
        check_deadline(deadline)?;
        Ok(db)
    }
    pub fn has_text(&self) -> bool {
        self.observed.text().is_some()
    }
    pub fn admit(&self, deadline: Instant) -> Result<()> {
        let _db = self.hold_target(deadline)?;
        if self.has_text()
            || !self
                .store
                .capture_room(&self.observed)
                .map_err(speech_error)?
        {
            return Err(Unsupported);
        }
        Ok(())
    }
    fn replace(&mut self, requested: Option<&str>, deadline: Instant) -> Result<()> {
        let _db = self.hold_target(deadline)?;
        check_deadline(deadline)?;
        self.store
            .commit_target(&self.observed, requested)
            .map_err(speech_error)?;
        self.observed = self.store.read_comment(&self.tag).map_err(|_| Unknown)?;
        if self.observed.text() != requested {
            return Err(Unknown);
        }
        Ok(())
    }
    pub fn retain(&mut self, speech: &str, deadline: Instant) -> Result<()> {
        if speech.is_empty() || speech.contains('\0') {
            return Err(Unsupported);
        }
        let prior = self.observed.text().unwrap_or("");
        let separator=gap(prior,speech);
        if prior.encode_utf16().count()+separator.len()+speech.encode_utf16().take(131073).count()>131072 {
            return Err(Unsupported);
        }
        let next=format!("{prior}{separator}{speech}");
        self.replace(Some(&next), deadline)
    }
    pub fn insertion(&self, before: &str) -> Option<FileCommentInsertion> {
        let words = self.observed.text()?;
        let gap = gap(before, words);
        let budget = 4000usize.checked_sub(before.encode_utf16().take(4001).count() + gap.len())?;
        let mut units = 0;
        let mut end = 0;
        for ch in words.chars() {
            units += ch.len_utf16();
            if units > budget {
                break;
            }
            end += ch.len_utf8();
        }
        if end == 0 {
            return None;
        }
        Some(FileCommentInsertion {
            tag: self.tag,
            text: format!("{before}{gap}{}", &words[..end]),
            remaining: (end < words.len()).then(|| words[end..].into()),
            original: words.into(),
        })
    }
    pub fn acknowledge(
        &mut self,
        insert: FileCommentInsertion,
        displayed: &str,
        deadline: Instant,
    ) -> Result<()> {
        if self.tag != insert.tag
            || displayed != insert.text
            || self.observed.text() != Some(&*insert.original)
        {
            return Err(Stale);
        }
        self.replace(insert.remaining.as_deref(), deadline)
    }
}
