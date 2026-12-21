use super::super::{
    dictation_recovery_store::{DictationRecoveryStore, RecoveryError, RecoveryRead},
    ordinary_appearance_store::{renderer_speech::RendererSpeech, AppearanceError},
};
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechRecoverySource {
    Native,
    Renderer,
}

enum Source {
    Native(DictationRecoveryStore, RecoveryRead),
    Renderer(RendererSpeech),
}
pub struct SavedSpeechReview {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: String,
    source: Source,
    inserted: Option<Insertion>,
}
struct Insertion {
    draft: String,
    mode: String,
    remaining: Option<String>,
}

fn recovery_error(error: RecoveryError) -> ColdComposerError {
    match error {
        RecoveryError::Conflict => Stale,
        RecoveryError::Unknown => Unknown,
        _ => Unsupported,
    }
}
fn renderer_error(error: AppearanceError) -> ColdComposerError {
    match error {
        AppearanceError::Conflict => Stale,
        AppearanceError::Unknown => Unknown,
        _ => Unsupported,
    }
}
fn space(c: char) -> bool {
    c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()
}
fn separator(before: &str, words: &str) -> &'static str {
    if before.chars().last().is_some_and(|c| !space(c))
        && words.chars().next().is_some_and(|c| !space(c))
    {
        " "
    } else {
        ""
    }
}

// Matches the original appendDictation UTF-16 boundary, including a pair at the limit.
fn append_draft(before: &str, words: &str) -> Option<(String, Option<String>)> {
    if before.contains('\0') || words.contains('\0') {
        return None;
    }
    let gap = separator(before, words);
    let budget = 16_000usize.checked_sub(before.encode_utf16().count() + gap.len())?;
    let mut units = 0;
    let mut end = 0;
    for c in words.chars() {
        units += c.len_utf16();
        if units > budget {
            break;
        }
        end += c.len_utf8();
    }
    if end == 0 {
        return None;
    }
    Some((
        format!("{before}{gap}{}", &words[..end]),
        (end < words.len()).then(|| words[end..].to_owned()),
    ))
}
impl OrdinarySavedComposer {
    fn confirm_speech_draft(&self, deadline: Instant) -> Result<()> {
        if self.poisoned {
            return Err(Unknown);
        }
        self.roots.check_project_workspace(&self.workspace)?;
        let (id, stamp, epoch, basis) =
            read_closed(&self.roots, &self.project, &self.task, deadline)?;
        if id != self.file || epoch != self.epoch || stamp != self.stamp || basis != self.basis {
            return Err(Stale);
        }
        Ok(())
    }
    pub fn review_speech(
        &self,
        source: SpeechRecoverySource,
        deadline: Instant,
    ) -> Result<SavedSpeechReview> {
        self.confirm_speech_draft(deadline)?;
        let profile = self.roots.profile.clone();
        let source = match source {
            SpeechRecoverySource::Native => {
                let store =
                    DictationRecoveryStore::open(profile.clone()).map_err(recovery_error)?;
                let read = store
                    .read_target(&self.project, Some(&self.task))
                    .map_err(recovery_error)?;
                Source::Native(store, read)
            }
            SpeechRecoverySource::Renderer => Source::Renderer(
                RendererSpeech::read(profile.clone(), &self.project, &self.task)
                    .map_err(renderer_error)?,
            ),
        };
        Ok(SavedSpeechReview {
            profile,
            project: self.project.clone(),
            task: self.task.clone(),
            source,
            inserted: None,
        })
    }
}
impl SavedSpeechReview {
    pub fn text(&self) -> Option<&str> {
        match &self.source {
            Source::Native(_, read) => read.text(),
            Source::Renderer(row) => row.text.as_deref(),
        }
    }
    pub fn inserted(&self) -> bool {
        self.inserted.is_some()
    }
    pub fn remaining_units(&self) -> usize {
        self.inserted
            .as_ref()
            .and_then(|i| i.remaining.as_deref())
            .map_or(0, |v| v.encode_utf16().count())
    }
    pub fn source(&self) -> SpeechRecoverySource {
        match self.source {
            Source::Native(..) => SpeechRecoverySource::Native,
            Source::Renderer(_) => SpeechRecoverySource::Renderer,
        }
    }
    fn current(&self) -> Result<()> {
        match &self.source {
            Source::Native(store, read) => store
                .matches_read(read)
                .map_err(recovery_error)?
                .then_some(())
                .ok_or(Stale),
            Source::Renderer(row) => row.check(self.profile.clone()).map_err(renderer_error),
        }
    }
    fn target(&self, composer: &OrdinarySavedComposer, deadline: Instant) -> Result<()> {
        if self.project != composer.project
            || self.task != composer.task
            || !Arc::ptr_eq(&self.profile, &composer.roots.profile)
        {
            return Err(Stale);
        }
        composer.confirm_speech_draft(deadline)?;
        self.current()
    }
    /// Keep the reviewed SQLite file closed to writers until the separate
    /// recovery slot has finished its compare-before-replace operation.
    fn hold_target(&self, composer: &OrdinarySavedComposer, deadline: Instant) -> Result<File> {
        self.target(composer, deadline)?;
        let file = database_file(&composer.roots, 1)?;
        if file_identity(&file)? != composer.file
            || database_stamp(&file)? != composer.stamp
            || composer
                .roots
                .handles
                .code_write_epoch
                .load(Ordering::Acquire)
                != composer.epoch
        {
            return Err(Stale);
        }
        clean(&composer.roots)?;
        composer
            .roots
            .check_project_workspace(&composer.workspace)?;
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        Ok(file)
    }
    fn replace(&mut self, next: Option<&str>) -> Result<()> {
        match &mut self.source {
            Source::Native(store, read) => {
                store.commit_target(read, next).map_err(recovery_error)?;
                *read = store
                    .read_target(&self.project, Some(&self.task))
                    .map_err(|_| Unknown)?;
                if read.text() != next {
                    return Err(Unknown);
                }
            }
            Source::Renderer(row) => row
                .replace(self.profile.clone(), next)
                .map_err(renderer_error)?,
        }
        self.inserted = None;
        Ok(())
    }
    pub fn admit_capture(&self, composer: &OrdinarySavedComposer, deadline: Instant) -> Result<()> {
        self.target(composer, deadline)?;
        match &self.source {
            Source::Native(store, read)
                if !self.inserted() && store.capture_room(read).map_err(recovery_error)? =>
            {
                Ok(())
            }
            _ => Err(Unsupported),
        }
    }
    pub fn retain_text(
        &mut self,
        composer: &OrdinarySavedComposer,
        words: &str,
        deadline: Instant,
    ) -> Result<()> {
        if self.source() != SpeechRecoverySource::Native
            || self.inserted()
            || words.is_empty()
            || words.contains('\0')
        {
            return Err(Unsupported);
        }
        let _database = self.hold_target(composer, deadline)?;
        let prior = self.text().unwrap_or("");
        if words.encode_utf16().take(262145).count()
            + prior.encode_utf16().count()
            + separator(prior, words).len()
            > 262144
        {
            return Err(Unsupported);
        }
        self.replace(Some(&format!("{prior}{}{words}", separator(prior, words))))
    }
    pub fn insert(
        &mut self,
        composer: &mut OrdinarySavedComposer,
        before: &str,
        mode: &str,
        deadline: Instant,
    ) -> Result<()> {
        if self.inserted() || !matches!(mode, "chat" | "plan") {
            return Err(Unsupported);
        }
        self.target(composer, deadline)?;
        let (draft, remaining) =
            append_draft(before, self.text().ok_or(Unsupported)?).ok_or(Unsupported)?;
        composer.write_fenced(
            deadline,
            |db, basis, project, task| write_saved_text(db, basis, project, task, &draft, mode),
            || self.current(),
        )?;
        if composer.view().text != draft || composer.view().mode != mode {
            return Err(Unknown);
        }
        // Publication across the SQLite composer and the recovery file is deliberately
        // two explicit changes. A crash after this save leaves every original word reviewable.
        self.inserted = Some(Insertion {
            draft,
            mode: mode.into(),
            remaining,
        });
        Ok(())
    }
    pub fn retire_inserted(
        &mut self,
        composer: &OrdinarySavedComposer,
        deadline: Instant,
    ) -> Result<()> {
        let _database = self.hold_target(composer, deadline)?;
        let saved = self.inserted.as_ref().ok_or(Unsupported)?;
        if composer.view().text != saved.draft || composer.view().mode != saved.mode {
            return Err(Stale);
        }
        let remaining = saved.remaining.clone();
        self.replace(remaining.as_deref())
    }
    pub fn discard(&mut self, composer: &OrdinarySavedComposer, deadline: Instant) -> Result<()> {
        let _database = self.hold_target(composer, deadline)?;
        if self.text().is_none() {
            return Err(Unsupported);
        }
        self.replace(None)
    }
}
