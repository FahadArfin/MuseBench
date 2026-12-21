use super::*;
use crate::ordinary_profile::ExecConfig;
use crate::windows_services::VerifiedMuseExecutable;

impl OrdinaryWorker {
    /// Identity and permission-profile diagnostics only. The caller must carry
    /// a distinct Full access gesture and the current window's executable grant.
    /// Any later interactive session needs a separately verified source owner.
    pub fn read_explicit_msp_capabilities(
        &self,
        image: &VerifiedMuseExecutable,
        selection: &str,
        project: &str,
        explicit_full_access: bool,
        deadline: Instant,
    ) -> Result<MspCapabilityReceipt, ProcessError> {
        if !explicit_full_access
            || self.failed
            || self.closed
            || deadline <= Instant::now()
            || deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(30)
        {
            return Err(ProcessError::Rejected);
        }
        let job = self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        let roots = self.roots.as_ref().ok_or(ProcessError::Disconnected)?;
        let workspace = roots
            .model_workspace(project)
            .map_err(|_| ProcessError::Rejected)?;
        let config = ExecConfig::acquire(roots, workspace).map_err(|_| ProcessError::Rejected)?;
        let current =
            || job.identity_snapshot().ok() == Some(self.root) && config.revalidate().is_ok();
        if !current() {
            return Err(ProcessError::Rejected);
        }
        let receipt = broker_bootstrap::muse_version_job::read_interactive_capabilities(
            image,
            selection,
            config.cli(),
            config.cwd(),
            deadline,
            current,
        )?;
        if !current() {
            return Err(ProcessError::Rejected);
        }
        Ok(receipt)
    }
}
