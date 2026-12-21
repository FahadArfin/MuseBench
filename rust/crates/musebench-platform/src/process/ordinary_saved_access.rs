use super::*;
use crate::{
    ordinary_profile::{ExecConfig, OrdinaryMspReview, SavedExecResult, SavedExecReview},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::atomic::{AtomicBool, Ordering};

/// The original exec connection has no idle child. Retain the exact reviewed
/// binary, workspace and restricted config so a subsequent send can verify
/// those same authorities again before starting its independent Windows Job.
pub struct SavedRestrictedConnection {
    profile: Arc<OrdinaryProfile>,
    image: Arc<VerifiedMuseExecutable>,
    config: Arc<ExecConfig>,
    active: Arc<AtomicBool>,
    connection_id: String,
    access_gate: std::sync::Mutex<()>,
    pub(crate) access_request_ids: std::sync::Mutex<std::collections::BTreeSet<String>>,
    project: String,
    task: String,
    root: String,
    selection: String,
}

impl SavedRestrictedConnection {
    pub fn connect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        deadline: Instant,
    ) -> Result<Self, ProcessError> {
        Self::connect_with_readiness(profile, project, task, image, selection, deadline, |_| ())
    }

    /// Report a fixed readiness failure candidate while each local probe is
    /// pending. A confirmed readiness result clears that candidate.
    pub fn connect_with_readiness(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        deadline: Instant,
        mut readiness_failure: impl FnMut(Option<&'static str>),
    ) -> Result<Self, ProcessError> {
        if deadline <= Instant::now()
            || deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(30)
        {
            return Err(ProcessError::Rejected);
        }
        let review = OrdinaryMspReview::load_restricted(profile.clone(), project, task, deadline)
            .map_err(|_| ProcessError::Rejected)?;
        review
            .require_disconnected_exec(deadline)
            .map_err(|_| ProcessError::Rejected)?;
        let root = review.workspace_root().to_string();
        let roots = OrdinaryWorker::bootstrap_roots(profile.clone())?;
        let workspace = roots
            .model_workspace(&root)
            .map_err(|_| ProcessError::Rejected)?;
        let config = ExecConfig::acquire(&roots, workspace).map_err(|_| ProcessError::Rejected)?;
        let current = || {
            image.is_current_for(selection)
                && config.revalidate().is_ok()
                && roots.revalidate().is_ok()
        };
        use broker_bootstrap::muse_version_job as job;
        let readiness = job::exec_readiness_with_progress(
            &image,
            selection,
            config.cli(),
            config.cwd(),
            deadline,
            current,
            |stage| readiness_failure(Some(job::readiness_failure(stage))),
        );
        if readiness.is_ok() || !current() {
            readiness_failure(None);
        }
        readiness?;
        review
            .require_disconnected_exec(deadline)
            .map_err(|_| ProcessError::Rejected)?;
        if !current() {
            return Err(ProcessError::Rejected);
        }
        // The original exec runtime creates this connection UUID only after its
        // sandbox, configuration and echo probes succeed. It is never a durable CLI session.
        let connection_id = ::windows::core::GUID::new().map_err(|_| ProcessError::Rejected)?;
        Ok(Self {
            connection_id: format!("{connection_id:?}").to_ascii_lowercase(),
            access_gate: Default::default(),
            access_request_ids: Default::default(),
            profile,
            image,
            config: Arc::new(config),
            active: Arc::new(AtomicBool::new(true)),
            project: project.into(),
            task: task.into(),
            root,
            selection: selection.into(),
        })
    }
    pub(crate) fn grants_task(
        &self,
        profile: &Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
    ) -> bool {
        Arc::ptr_eq(&self.profile, profile)
            && self.project == project
            && self.task == task
            && self.active.load(Ordering::Acquire)
            && self.image.owns_selection(&self.selection)
            && self.config.revalidate().is_ok()
    }
    pub(crate) fn goal_connected(&self)->bool {
        self.active.load(Ordering::Acquire) && self.image.owns_selection(&self.selection)
    }
    pub(crate) fn matches_goal(
        &self,
        profile: &Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        root: &str,
    ) -> bool {
        Arc::ptr_eq(profile, &self.profile)
            && self.project == project
            && self.task == task
            && self.root == root
            && self.active.load(Ordering::Acquire)
            && self.image.owns_selection(&self.selection)
            && self.image.check_committed_identity().is_ok()
            && self.config.revalidate().is_ok()
    }
    pub fn is_connected(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub(super) fn grants_temporary_chat(
        &self,
        target: &crate::ordinary_profile::TemporaryChatTarget,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
    ) -> bool {
        self.selection == selection && Arc::ptr_eq(image, &self.image)
            && self.matches_goal(target.profile(), target.project(), target.task(), target.root())
    }
    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }
    pub(crate) fn access_source(
        &self,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<OrdinaryMspReview, ProcessError> {
        if self.project != project || self.task != task {
            return Err(ProcessError::Rejected);
        }
        self.with_idle_access(|| {
            let source = OrdinaryMspReview::read_restricted_access(self.profile.clone(), project, task, deadline)
                .map_err(|_| ProcessError::Rejected)?;
            if source.workspace_root() != self.root {
                return Err(ProcessError::Rejected);
            }
            source
                .require_disconnected_exec(deadline)
                .map_err(|_| ProcessError::Rejected)?;
            Ok(source)
        })
    }
    pub(crate) fn with_idle_access<T>(
        &self,
        action: impl FnOnce() -> Result<T, ProcessError>,
    ) -> Result<T, ProcessError> {
        let _gate = self
            .access_gate
            .try_lock()
            .map_err(|_| ProcessError::Rejected)?;
        let current = || {
            self.active.load(Ordering::Acquire)
                && self.image.owns_selection(&self.selection)
                && self.image.check_committed_identity().is_ok()
                && self.config.revalidate().is_ok()
        };
        if !current() {
            return Err(ProcessError::Rejected);
        }
        let value = action()?;
        if !current() {
            return Err(ProcessError::Rejected);
        }
        Ok(value)
    }
    pub fn disconnect(&self) {
        self.active.store(false, Ordering::Release);
    }
    pub fn run(
        &self,
        mut review: SavedExecReview,
        cancel: &AtomicBool,
        mut progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        // The explicit selected Chat is authorized through the one-shot review
        // only; existing connected and queue-sequence authorities stay unchanged.
        if review.queued_chat_position().is_some() {
            return Err(SavedTurnError::Invalid);
        }
        let _gate = self
            .access_gate
            .try_lock()
            .map_err(|_| SavedTurnError::Stale)?;
        let input = review.input();
        if !Arc::ptr_eq(&self.profile, &review.profile())
            || self.project != input.project_id
            || self.task != input.task_id
            || self.root != input.workspace_root
            || !self.active.load(Ordering::Acquire)
            || !self.image.owns_selection(&self.selection)
            || self.config.revalidate().is_err()
        {
            return Err(SavedTurnError::Stale);
        }
        review.admit_connected_draft(self)?;
        progress(SavedTurnProgress::Checking);
        let active = self.active.clone();
        let image = self.image.clone();
        let selection = self.selection.clone();
        let current =
            Box::new(move || active.load(Ordering::Acquire) && image.owns_selection(&selection));
        let result = OrdinaryWorker::run_ready_saved_turn(
            review,
            self.image.clone(),
            self.config.clone(),
            false,
            Some(current),
            cancel,
            progress,
        );
        if matches!(result, Err(SavedTurnError::Unconfirmed))
            || result.as_ref().is_ok_and(|r| !r.cleanup_confirmed || r.result == "unknown")
        {
            self.disconnect();
        }
        result
    }
}
