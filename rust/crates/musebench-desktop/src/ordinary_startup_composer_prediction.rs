use super::*;
use musebench_platform::{
    ordinary_profile::OrdinaryProfile,
    process::{OrdinaryWorker, SavedTurnError},
    windows_services::VerifiedMuseExecutable,
};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug, PartialEq, Eq, Clone)]
struct Target {
    project: String,
    task: String,
    reply_key: String,
    selection: String,
}

#[derive(Default)]
struct Book {
    attempts: HashSet<(String, String, String)>,
    cache: VecDeque<(String, Option<String>)>,
}

impl Book {
    fn remember(&mut self, key: &str, value: Option<String>) {
        if self.cache.len() == 50 {
            self.cache.pop_front();
        }
        self.cache.push_back((key.to_owned(), value));
    }

    fn predict(
        &mut self,
        target: &Target,
        profile: Arc<OrdinaryProfile>,
        image: &Arc<VerifiedMuseExecutable>,
        cancel: &AtomicBool,
    ) -> Result<Option<String>, SavedTurnError> {
        let deadline = || Instant::now() + READ_BUDGET;
        if cancel.load(Ordering::Acquire) {
            return Ok(None);
        }
        let Ok(owner) =
            OrdinarySavedComposer::open(profile, &target.project, &target.task, deadline())
        else {
            return Ok(None);
        };
        if owner.view().prediction.as_ref().map(|p| p.0.as_str()) != Some(&target.reply_key) {
            return Ok(None);
        }
        let Ok(Some(review)) = owner.review_prediction(deadline()) else {
            return Ok(None);
        };
        if cancel.load(Ordering::Acquire)
            || review.task_id() != target.task
            || review.reply_key() != target.reply_key
        {
            return Ok(None);
        }
        if let Some((_, value)) = self
            .cache
            .iter()
            .find(|(key, _)| key == review.fingerprint())
        {
            return Ok(value.clone());
        }
        if !self.attempts.insert((
            review.task_id().into(),
            review.reply_id().into(),
            review.workspace_root().into(),
        )) {
            return Ok(None);
        }
        let value =
            OrdinaryWorker::run_composer_prediction(&review, image, &target.selection, cancel)?;
        if cancel.load(Ordering::Acquire) || !review.is_current(deadline()) {
            return Ok(None);
        }
        self.remember(review.fingerprint(), value.clone());
        Ok(value)
    }
}

#[derive(Default)]
pub(super) struct Predictions {
    book: Book,
    target: Option<Target>,
    running: Option<Arc<AtomicBool>>,
    done: bool,
    cleanup_unknown: bool,
    suggestion: Option<String>,
}

impl Predictions {
    pub(super) fn rebind(&mut self) {
        if let Some(cancel) = &self.running {
            cancel.store(true, Ordering::Release);
        }
        self.target = None;
        self.done = false;
        self.suggestion = None;
    }

    pub(super) fn stop_for_close(&mut self) -> Option<&'static str> {
        if let Some(cancel) = &self.running {
            cancel.store(true, Ordering::Release);
            self.done = true;
        }
        if self.cleanup_unknown {
            Some("Muse could not confirm prediction cleanup.")
        } else {
            self.running
                .as_ref()
                .map(|_| "Waiting for the Muse prediction process to finish cleanup.")
        }
    }

    pub(super) fn text<'a>(&'a self, key: &str, local: &'a str) -> Option<&'a str> {
        if self
            .target
            .as_ref()
            .is_some_and(|target| target.reply_key == key)
        {
            if !self.done && !self.cleanup_unknown {
                return None;
            }
            if let Some(text) = self.suggestion.as_deref().filter(|v| !v.is_empty()) {
                return Some(text);
            }
        }
        Some(local)
    }
}

impl Drop for Predictions {
    fn drop(&mut self) {
        self.rebind();
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn reconcile_composer_prediction(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let requested = (|| {
            #[cfg(not(feature = "standalone"))]
            if self.full.is_some() {
                return None;
            }
            if !self.appearance.review.as_ref()?.value.muse_predictions {
                return None;
            }
            let selected = self.selected.as_ref()?;
            let (selection, image) = self.local_cli.prediction_image(selected)?;
            if self.composer.has_command(cx) { return None; }
            let (key, _) = self.ready_followup()?;
            Some((
                Target {
                    project: selected.project_id.clone(),
                    task: selected.task_id.clone()?,
                    reply_key: key.into(),
                    selection: selection.into(),
                },
                image.clone(),
            ))
        })();
        let prediction = &mut self.composer.prediction;
        if prediction.target.as_ref() != requested.as_ref().map(|(target, _)| target) {
            prediction.rebind();
            prediction.target = requested.as_ref().map(|(target, _)| target.clone());
        }
        let Some((target, image)) = requested else {
            return;
        };
        if prediction.running.is_some() || prediction.done || prediction.cleanup_unknown {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        prediction.running = Some(cancel.clone());
        let mut book = std::mem::take(&mut prediction.book);
        let profile = self.saved.profile.clone();
        let timer = cx.background_executor().timer(Duration::from_millis(650));
        let work_target = target.clone();
        let work_cancel = cancel.clone();
        let job = cx.background_executor().spawn(async move {
            timer.await;
            let value = book.predict(&work_target, profile, &image, &work_cancel);
            (book, value)
        });
        cx.spawn(async move |this, cx| {
            let (book, value) = job.await;
            let _ = this.update(cx, |view, cx| {
                let prediction = &mut view.composer.prediction;
                prediction.book = book;
                prediction.running = None;
                if value == Err(SavedTurnError::Unconfirmed) {
                    prediction.cleanup_unknown = true;
                    view.status = "Muse could not confirm prediction cleanup.".into();
                }
                if prediction.target.as_ref() == Some(&target) && !cancel.load(Ordering::Acquire) {
                    prediction.done = true;
                    prediction.suggestion = value.ok().flatten();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Book, Predictions, Target};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn composer_prediction_uses_model_without_local_text_and_retires_stale_results() {
        let mut predictions = Predictions::default();
        let target = Target {
            project: "p".into(),
            task: "t".into(),
            selection: "selected-cli".into(),
            reply_key: "assistant:sha".into(),
        };
        let key = target.reply_key.clone();
        predictions.target = Some(target);
        assert_eq!(predictions.text(&key, "Local"), None);
        predictions.done = true;
        predictions.suggestion = Some("Model".into());
        assert_eq!(predictions.text(&key, ""), Some("Model"));
        assert_eq!(predictions.text("other reply", "Local"), Some("Local"));
        predictions.suggestion = Some(String::new());
        assert_eq!(predictions.text(&key, "Local"), Some("Local"));
        let cancel = Arc::new(AtomicBool::new(false));
        predictions.running = Some(cancel.clone());
        assert!(predictions.stop_for_close().is_some());
        assert!(cancel.load(Ordering::Acquire));
        predictions.rebind();
        assert_eq!(predictions.text(&key, "Local"), Some("Local"));
        predictions.running = None;
        assert!(predictions.stop_for_close().is_none());
    }

    #[test]
    fn composer_prediction_cache_retains_fifty_completed_results_including_empty() {
        let mut book = Book::default();
        for i in 0..=50 {
            book.remember(
                &i.to_string(),
                if i == 50 { None } else { Some("result".into()) },
            );
        }
        assert_eq!(book.cache.len(), 50);
        assert_eq!(book.cache.front().unwrap().0, "1");
        assert_eq!(book.cache.back(), Some(&("50".into(), None)));
    }
}
