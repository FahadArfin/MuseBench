use super::*;
use crate::ordinary_profile::{ExecConfig, SavedScheduleOccurrence};
use crate::windows_services::VerifiedMuseExecutable;
use std::sync::atomic::{AtomicU8, Ordering};

/// The file picker admits the initial connection. Later occurrences use only the
/// committed image/config on this native session and this one reviewed schedule.
type ScheduleCurrent = Box<dyn Fn() -> bool + Send + Sync>;

pub struct SavedScheduleProcess {
    image: Arc<VerifiedMuseExecutable>,
    config: Arc<ExecConfig>,
    profile: Arc<OrdinaryProfile>,
    id: String,
    project: String,
    root: String,
    selection: String,
    spec: Value,
    state: Arc<AtomicU8>,
}
impl SavedScheduleProcess {
    pub(crate) fn acquire(
        profile: Arc<OrdinaryProfile>,
        id: &str,
        project: &str,
        root: &str,
        spec: &musebench_core::schedules_protocol::ScheduleSpec,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        deadline: Instant,
        mut readiness_failed: impl FnMut(&'static str),
        mut progress: impl FnMut(&'static str),
    ) -> Result<Self, SavedTurnError> {
        if spec.full_access
            || spec.run_options.approval != "ask"
            || spec.project_id != project
            || !image.is_current_for(selection)
        {
            return Err(SavedTurnError::Invalid);
        }
        let roots = OrdinaryWorker::bootstrap_roots(profile.clone())
            .map_err(|_| SavedTurnError::Invalid)?;
        let workspace = roots
            .model_workspace(root)
            .map_err(|_| SavedTurnError::Invalid)?;
        let config =
            Arc::new(ExecConfig::acquire(&roots, workspace).map_err(|_| SavedTurnError::Invalid)?);
        let current = || image.is_current_for(selection) && config.revalidate().is_ok();
        let mut failure = "Muse CLI startup readiness could not be verified.";
        let ready = broker_bootstrap::muse_version_job::exec_readiness_with_progress(
            &image,
            selection,
            config.cli(),
            config.cwd(),
            deadline,
            current,
            |stage| {
                progress(stage);
                // Existing readiness reports only fixed probe labels. Retain
                // the last attempted stage, never paths or subprocess output.
                failure = match stage {
                    "Checking the selected Muse CLI version…" =>
                        "The selected Muse CLI version or executable could not be verified.",
                    "Checking Windows sandbox readiness…" =>
                        "Windows sandbox readiness could not be verified.",
                    "Checking managed Muse settings…" =>
                        "Managed Muse settings could not be verified.",
                    "Checking restricted command execution…" =>
                        "The restricted Muse command readiness probe could not be verified.",
                    _ => "Muse CLI startup readiness could not be verified.",
                };
            },
        );
        if let Err(err) = ready {
            readiness_failed(failure);
            return Err(if err == ProcessError::CleanupUnknown {
                SavedTurnError::Unconfirmed
            } else {
                SavedTurnError::Invalid
            });
        }
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        Ok(Self {
            image,
            config,
            profile,
            id: id.into(),
            project: project.into(),
            root: root.into(),
            selection: selection.into(),
            spec: serde_json::to_value(spec).map_err(|_| SavedTurnError::Invalid)?,
            state: Arc::new(AtomicU8::new(1)),
        })
    }
    pub(crate) fn valid(&self) -> bool {
        self.state.load(Ordering::Acquire) == 1
            && self.image.owns_selection(&self.selection)
            && self.image.check_committed_identity().is_ok()
            && self.config.revalidate().is_ok()
    }
    pub(crate) fn disable(&self) {
        self.state.store(0, Ordering::Release);
    }
    pub(crate) fn parts(
        &self,
        occurrence: &SavedScheduleOccurrence,
    ) -> Result<
        (
            Arc<VerifiedMuseExecutable>,
            Arc<ExecConfig>,
            ScheduleCurrent,
        ),
        SavedTurnError,
    > {
        if !Arc::ptr_eq(&self.profile, &occurrence.profile())
            || self.id != occurrence.id()
            || self.project != occurrence.project_id()
            || self.root != occurrence.root()
            || serde_json::to_value(occurrence.spec()).ok().as_ref() != Some(&self.spec)
            || !self.valid()
        {
            return Err(SavedTurnError::Stale);
        }
        let image = self.image.clone();
        let active = self.state.clone();
        let selection = self.selection.clone();
        let occurrence = occurrence.clone();
        let until = occurrence.deadline_ms();
        let deadline = schedule_deadline(Instant::now(), wall_millis(), until)?;
        Ok((
            self.image.clone(),
            self.config.clone(),
            Box::new(move || {
                let now = wall_millis();
                let current = active.load(Ordering::Acquire) == 1
                    && image.owns_selection(&selection)
                    && Instant::now() < deadline
                    && now < until;
                if current {
                    occurrence.observe_time(now);
                }
                current
            }),
        ))
    }
}
fn wall_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(i64::MAX)
}

// A corrupt or unrepresentable saved deadline must fail closed, not panic
// while an occurrence still owns its process authority.
fn schedule_deadline(now: Instant, wall: i64, until: i64) -> Result<Instant, SavedTurnError> {
    let remaining = until.saturating_sub(wall);
    if remaining <= 0 { return Err(SavedTurnError::Stale); }
    now.checked_add(Duration::from_millis(remaining as u64)).ok_or(SavedTurnError::Stale)
}

#[cfg(test)]
#[test]
fn schedule_deadline_rejects_expired_and_unrepresentable_time() {
    let now = Instant::now();
    assert!(matches!(schedule_deadline(now, 100, 100), Err(SavedTurnError::Stale)));
    assert!(matches!(schedule_deadline(now, 100, 99), Err(SavedTurnError::Stale)));
    assert_eq!(schedule_deadline(now, 100, 101).unwrap(), now + Duration::from_millis(1));
    let huge = Duration::from_millis(i64::MAX as u64);
    if now.checked_add(huge).is_none() {
        assert!(matches!(schedule_deadline(now, 0, i64::MAX), Err(SavedTurnError::Stale)));
    }
}
