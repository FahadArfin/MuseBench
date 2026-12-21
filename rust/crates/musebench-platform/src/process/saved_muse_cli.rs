use super::*;
use crate::ordinary_profile::ExecConfig;
use crate::windows_services::VerifiedMuseExecutable;

pub enum SavedCliCheck {
    RestrictedStartup,
    ReviewedInteractiveCapabilities,
    ReviewedModels,
    ReviewedSavedInventory(SavedMspReview),
}

pub enum SavedCliDiagnostic {
    RestrictedStartup,
    Interactive(MspCapabilityReceipt),
    Models(serde_json::Value,Option<crate::ordinary_profile::SavedRunOptions>),
    Inventory(musebench_core::msp_inventory::Inventory),
}

pub struct SavedMspReview {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: String,
    root: String,
    session: String,
}

impl OrdinaryWorker {
    pub fn review_saved_msp(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Option<SavedMspReview>, ProcessError> {
        let roots = Self::bootstrap_roots(profile.clone())?;
        let Some(root) = roots
            .saved_probe_root(project, task, deadline)
            .map_err(|_| ProcessError::Rejected)?
        else {
            return Ok(None);
        };
        let Some(session) = roots
            .saved_msp_session(project, task, &root, deadline)
            .map_err(|_| ProcessError::Rejected)?
        else {
            return Ok(None);
        };
        Ok(Some(SavedMspReview {
            profile,
            project: project.to_owned(),
            task: task.to_owned(),
            root,
            session,
        }))
    }

    /// Runs finite checks against the user's pinned selection without a controller
    /// subprocess. Opening a live session requires a separate admission.
    pub fn check_saved_cli(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        image: &VerifiedMuseExecutable,
        selection: &str,
        check: SavedCliCheck,
        package_image: &Path,
        deadline: Instant,
    ) -> Result<SavedCliDiagnostic, ProcessError> {
        Self::check_saved_cli_with_readiness(profile, project, task, image, selection, check,
            package_image, deadline, |_| ())
    }

    /// The diagnostic caller receives fixed notices only while a local
    /// readiness probe is pending. Successful readiness clears the notice.
    pub fn check_saved_cli_with_readiness(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        image: &VerifiedMuseExecutable,
        selection: &str,
        check: SavedCliCheck,
        package_image: &Path,
        deadline: Instant,
        mut readiness_failure: impl FnMut(Option<&'static str>),
    ) -> Result<SavedCliDiagnostic, ProcessError> {
        if !image.is_current_for(selection)
            || deadline <= Instant::now()
            || deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(30)
        {
            return Err(ProcessError::Rejected);
        }
        let roots = Self::bootstrap_roots(profile.clone())?;
        let selected = || {
            roots
                .saved_probe_root(project, task, deadline)
                .map_err(|_| ProcessError::Rejected)?
                .ok_or(ProcessError::Rejected)
        };
        let root = selected()?;
        let config = if matches!(&check, SavedCliCheck::RestrictedStartup) {
            ExecConfig::acquire_local_diagnostic(&roots, &root)
        } else {
            let workspace = roots
                .model_workspace(&root)
                .map_err(|_| ProcessError::Rejected)?;
            ExecConfig::acquire(&roots, workspace)
        }.map_err(|_| ProcessError::Rejected)?;
        let current = || {
            roots.revalidate().is_ok()
                && config.revalidate().is_ok()
                && image.is_current_for(selection)
        };
        if !current() {
            return Err(ProcessError::Rejected);
        }
        use broker_bootstrap::muse_version_job as job;
        let result = match check {
            SavedCliCheck::RestrictedStartup => {
                let readiness = job::exec_readiness_with_progress(
                    image,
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
                SavedCliDiagnostic::RestrictedStartup
            }
            SavedCliCheck::ReviewedSavedInventory(review) => {
                if !Arc::ptr_eq(&profile, &review.profile)
                    || review.project != project
                    || review.task != task
                    || review.root != root
                {
                    return Err(ProcessError::Rejected);
                }
                // The caller holds the validated package for this whole operation.
                let image_path =
                    fs::canonicalize(package_image).map_err(|_| ProcessError::Rejected)?;
                if image_path
                    != fs::canonicalize(
                        std::env::current_exe().map_err(|_| ProcessError::Rejected)?,
                    )
                    .map_err(|_| ProcessError::Rejected)?
                {
                    return Err(ProcessError::Rejected);
                }
                let read_session = || {
                    roots
                        .saved_msp_session(project, task, &root, deadline)
                        .map_err(|_| ProcessError::Rejected)
                };
                let session = review.session;
                if read_session()?.as_deref() != Some(session.as_str()) {
                    return Err(ProcessError::Rejected);
                }
                let still_selected = || {
                    selected().ok().as_deref() == Some(root.as_str())
                        && read_session().ok().flatten().as_deref() == Some(session.as_str())
                };
                let inventory = job::read_saved_inventory(
                    image,
                    selection,
                    config.cli(),
                    config.cwd(),
                    &image_path,
                    &session,
                    deadline,
                    current,
                    still_selected,
                )?;
                if !still_selected() {
                    return Err(ProcessError::Rejected);
                }
                SavedCliDiagnostic::Inventory(inventory)
            }
            SavedCliCheck::ReviewedModels => {
                // This finite exchange never opens or resumes a chat and uses
                // only the catalog protocol on the selected, verified image.
                let reviewed=crate::ordinary_profile::OrdinarySavedNavigation::review_run_options(
                    profile.clone(),project,task,deadline
                ).ok();
                if selected()?!=root{return Err(ProcessError::Rejected);}
                let (mut handshake,catalog)=job::catalog(
                    image,selection,config.cli(),config.cwd(),deadline,current,|io|io.read_model_catalog()
                )?;
                handshake.eof().and_then(|_|handshake.finish(true)).map_err(|_|ProcessError::Rejected)?;
                let mut projected=catalog.code_projection().map_err(|_|ProcessError::Rejected)?;
                projected["source"]=serde_json::json!(catalog.receipt_source());
                SavedCliDiagnostic::Models(projected,reviewed)
            }
            SavedCliCheck::ReviewedInteractiveCapabilities => {
                SavedCliDiagnostic::Interactive(job::read_interactive_capabilities(
                    image,
                    selection,
                    config.cli(),
                    config.cwd(),
                    deadline,
                    current,
                )?)
            }
        };
        if !current() || selected()? != root {
            return Err(ProcessError::Rejected);
        }
        Ok(result)
    }
}
