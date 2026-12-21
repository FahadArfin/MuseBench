//! One finite restricted exec admission. There is no background CLI after connect.
use super::*;
use crate::ordinary_profile::ExecConfig;
use crate::windows_services::VerifiedMuseExecutable;
use std::os::windows::io::OwnedHandle;
use std::sync::atomic::{AtomicU8, Ordering};

pub(in crate::process) enum TurnLifetime {
    Worker([OwnedHandle;2]),
    Saved(Box<dyn Fn()->bool + Send + Sync>),
}
pub struct RestrictedTurnOwner {
    pub(in crate::process) image: Arc<VerifiedMuseExecutable>,
    pub(in crate::process) config: Arc<ExecConfig>,
    pub(in crate::process) lifetime: TurnLifetime,
    pub(in crate::process) state: Arc<AtomicU8>,
}
impl Drop for RestrictedTurnOwner {
    fn drop(&mut self) {
        let _ = self
            .state
            .compare_exchange(1, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// Private connection identity held by the ordinary actor, never serialized.
pub struct ExecReadiness {
    image: Arc<VerifiedMuseExecutable>,
    config: Arc<ExecConfig>,
    state: Arc<AtomicU8>, // idle, executing, cleanup unknown, revoked
    owner: (u32, u64),
    generation: String,
    shell_enabled: bool,
}
impl Drop for ExecReadiness {
    fn drop(&mut self) {
        self.state.store(3, Ordering::Release);
    }
}
impl ExecReadiness {
    pub fn shell_enabled(&self) -> bool {
        self.shell_enabled
    }
}
impl OrdinaryWorker {
    /// An explicit profile-owned local version check. Uses the private CLI
    /// home as the working directory and never obtains a billing lease.
    pub fn check_local_cli_version(
        profile: Arc<OrdinaryProfile>,
        executable: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str,
        deadline: Instant,
    ) -> Result<bool, ProcessError> {
        let deadline = deadline.min(Instant::now() + Duration::from_secs(10));
        if Instant::now() >= deadline || !executable.is_current_for(selection) {
            return Err(ProcessError::Rejected);
        }
        let roots = Self::bootstrap_roots(profile)?;
        let env = roots.unbilled_cli_environment().map_err(|_| ProcessError::Rejected)?;
        let current = || roots.revalidate().is_ok() && env.revalidate().is_ok();
        broker_bootstrap::muse_version_job::check_with_current(
            executable, selection, &env, deadline, current,
        )
    }

    pub fn verify_exec_readiness(
        &self,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        project: &str,
        deadline: Instant,
    ) -> Result<ExecReadiness, ProcessError> {
        if self.failed || self.closed {
            return Err(ProcessError::Disconnected);
        }
        let job = self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        if job.identity_snapshot()? != self.root {
            return Err(ProcessError::Disconnected);
        }
        let roots = self.roots.as_ref().ok_or(ProcessError::Disconnected)?;
        let project = roots
            .model_workspace(project)
            .map_err(|_| ProcessError::Rejected)?;
        image
            .checked_application_path(selection)
            .map_err(|_| ProcessError::Rejected)?;
        let config = ExecConfig::acquire(roots, project).map_err(|_| ProcessError::Rejected)?;
        let valid =
            || job.identity_snapshot().ok() == Some(self.root) && config.revalidate().is_ok();
        if !valid() {
            return Err(ProcessError::Rejected);
        }
        let probes = broker_bootstrap::muse_version_job::exec_readiness(
            &image,
            selection,
            config.cli(),
            config.cwd(),
            deadline,
            &valid,
        );
        if matches!(probes, Err(ProcessError::CleanupUnknown)) {
            return Err(ProcessError::CleanupUnknown);
        }
        if job.identity_snapshot()? != self.root {
            return Err(ProcessError::Disconnected);
        }
        let shell_enabled = probes?;
        image
            .checked_application_path(selection)
            .map_err(|_| ProcessError::Rejected)?;
        if !valid() || Instant::now() >= deadline || !image.is_current_for(selection) {
            return Err(ProcessError::Rejected);
        }
        Ok(ExecReadiness {
            image,
            config: Arc::new(config),
            state: Arc::new(AtomicU8::new(0)),
            owner: self.root,
            generation: self.generation.clone(),
            shell_enabled,
        })
    }
    /// The original admission expires. A successful connection instead keeps
    /// its pinned image, workspace and worker. The actor owns the corresponding
    /// task/session registry entry and independently checks the current request.
    pub fn check_exec_readiness(&self, ready: &ExecReadiness) -> bool {
        !self.failed
            && !self.closed
            && ready.state.load(Ordering::Acquire) < 2
            && self.root == ready.owner
            && self.generation == ready.generation
            && self.job.as_ref().and_then(|j| j.identity_snapshot().ok()) == Some(ready.owner)
            && ready.image.check_committed_identity().is_ok()
            && ready.config.revalidate().is_ok()
    }
    pub fn prepare_restricted_turn(
        &self,
        ready: &ExecReadiness,
    ) -> Result<RestrictedTurnOwner, ProcessError> {
        if !self.check_exec_readiness(ready) {
            return Err(ProcessError::Rejected);
        }
        let handles = self
            .job
            .as_ref()
            .ok_or(ProcessError::Disconnected)?
            .retain_live_handles()?;
        ready
            .state
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| ProcessError::Rejected)?;
        Ok(RestrictedTurnOwner {
            image: ready.image.clone(),
            config: ready.config.clone(),
            lifetime: TurnLifetime::Worker(handles),
            state: ready.state.clone(),
        })
    }
}
