use super::*;
use crate::process::broker_bootstrap::muse_version_job::interactive_msp_job::{self, Owned};
use crate::{
    artifact::validate_native_only_if_present, ordinary_profile::ExecConfig,
    windows_services::VerifiedMuseExecutable,
};

impl OrdinaryWorker {
    /// The window supplies its explicitly reviewed installed CLI selection and
    /// the durable opening command. Any session mismatch is denied before launch.
    pub fn open_admitted_interactive(
        admission: &crate::ordinary_profile::OrdinaryMspAdmission,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        explicit_full_access: bool,
        package_image: &Path,
        deadline: Instant,
    ) -> Result<InteractiveMspSession, InteractiveOpenError> {
        Self::open_admitted_interactive_with_images(
            admission, image, selection, explicit_full_access, package_image, deadline, false,
        )
    }

    pub fn open_admitted_interactive_with_images(
        admission: &crate::ordinary_profile::OrdinaryMspAdmission,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        explicit_full_access: bool,
        package_image: &Path,
        deadline: Instant,
        enable_chat_images: bool,
    ) -> Result<InteractiveMspSession, InteractiveOpenError> {
        Self::open_admitted_interactive_with_tools(
            admission, image, selection, explicit_full_access, package_image, deadline,
            enable_chat_images, false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_admitted_interactive_with_tools(
        admission: &crate::ordinary_profile::OrdinaryMspAdmission,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        explicit_full_access: bool,
        package_image: &Path,
        deadline: Instant,
        enable_chat_images: bool,
        enable_desktop: bool,
    ) -> Result<InteractiveMspSession, InteractiveOpenError> {
        Self::open_admitted_interactive_reviewed(
            admission, image, selection, explicit_full_access, package_image, deadline,
            enable_chat_images, enable_desktop, None,
        )
    }

    /// Only the ordinary connection review can consume this one-use grant.
    /// Restricted runs and background probes never receive project commands.
    #[allow(clippy::too_many_arguments)]
    pub fn open_admitted_interactive_reviewed(
        admission: &crate::ordinary_profile::OrdinaryMspAdmission,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        explicit_full_access: bool,
        package_image: &Path,
        deadline: Instant,
        enable_chat_images: bool,
        enable_desktop: bool,
        hooks: Option<crate::ordinary_profile::ReviewedSessionExtensions>,
    ) -> Result<InteractiveMspSession, InteractiveOpenError> {
        Self::open_admitted_interactive_with_workspace(
            admission, image, selection, explicit_full_access, package_image, deadline,
            enable_chat_images, enable_desktop, hooks, None, false,
        )
    }

    /// Workspace access is a fresh, explicit grant for this one connection.
    /// A retained session, persisted preferences or an inventory read cannot create it.
    pub fn open_admitted_interactive_with_workspace(
        admission: &crate::ordinary_profile::OrdinaryMspAdmission,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        explicit_full_access: bool,
        package_image: &Path,
        deadline: Instant,
        enable_chat_images: bool,
        enable_desktop: bool,
        hooks: Option<crate::ordinary_profile::ReviewedSessionExtensions>,
        workspace_toolset: Option<musebench_core::workspace_mcp::Toolset>,
        enable_discovery: bool,
    ) -> Result<InteractiveMspSession, InteractiveOpenError> {
        if (enable_discovery || workspace_toolset.is_some()) && admission.saved_session_id().is_some() {
            return Err(ProcessError::Rejected.into());
        }
        admission
            .assert_current(deadline)
            .map_err(|_| ProcessError::Rejected)?;
        let profile = admission.profile();
        let project = admission.project();
        let task = admission.task();
        let retained = admission.saved_session_id();
        let command_id = admission.command_id();
        let short = |s: &str| {
            !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
        };
        if !explicit_full_access
            || !short(project)
            || !short(task)
            || retained.is_some_and(|s| !short(s))
            || !musebench_core::msp_open::valid_command_id(command_id)
            || deadline <= Instant::now()
            || deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(30)
            || !image.is_current_for(selection)
        {
            return Err(ProcessError::Rejected.into());
        }
        let helper = std::fs::canonicalize(package_image).map_err(|_| ProcessError::Rejected)?;
        let current = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .map_err(|_| ProcessError::Rejected)?;
        if helper != current {
            return Err(ProcessError::Rejected.into());
        }
        let package = match validate_native_only_if_present(&helper, None)
            .map_err(|_| ProcessError::Rejected)?
        {
            Some(pkg) => interactive_msp_job::Package::Native(pkg),
            None => {
                use crate::artifact::{
                    validate_launch, LaunchValidation, ValidatedOrdinaryCodeInputs,
                };
                let LaunchValidation::Packaged(pkg) =
                    validate_launch(&helper, &[]).map_err(|_| ProcessError::Rejected)?
                else {
                    return Err(ProcessError::Rejected.into());
                };
                interactive_msp_job::Package::Full(
                    ValidatedOrdinaryCodeInputs::from_package(pkg)
                        .map_err(|_| ProcessError::Rejected)?,
                )
            }
        };
        let roots = Self::bootstrap_roots(profile.clone())?;
        if (enable_chat_images || enable_desktop || enable_discovery || workspace_toolset.is_some()) && (!cfg!(feature = "standalone-image")
            || !matches!(&package, interactive_msp_job::Package::Native(_)))
        {
            return Err(ProcessError::Rejected.into());
        }
        let root = roots
            .saved_probe_root(project, task, deadline)
            .map_err(|_| ProcessError::Rejected)?
            .ok_or(ProcessError::Rejected)?;
        let seeded = roots
            .interactive_msp_seeded(project, task, &root, retained, deadline)
            .map_err(|_| ProcessError::Rejected)?
            .ok_or(ProcessError::Rejected)?;
        if root != admission.workspace_root() {
            return Err(ProcessError::Rejected.into());
        }
        let opening_fence = admission.opening_fence();
        let confirmed_fence = admission.confirmed_fence();
        let workspace = roots
            .model_workspace(&root)
            .map_err(|_| ProcessError::Rejected)?;
        if (hooks.is_some() || enable_chat_images || enable_desktop || enable_discovery || workspace_toolset.is_some()) && (!admission.accepts_extension_review() || !cfg!(feature = "standalone-image")
            || !matches!(&package, interactive_msp_job::Package::Native(_))) {
            return Err(ProcessError::Rejected.into());
        }
        let mut hooks = hooks;
        if let Some(grant) = &mut hooks {
            grant.verify_plugin_programs(&roots, &workspace, project, task, &image, selection, deadline)
                .map_err(|_| ProcessError::Rejected)?;
            admission.assert_current(deadline).map_err(|_| ProcessError::Rejected)?;
        }
        let config = ExecConfig::acquire_reviewed(&roots, workspace, project, task, hooks)
            .map_err(|_| ProcessError::Rejected)?;
        admission
            .claim_opening()
            .map_err(|_| ProcessError::Rejected)?;
        interactive_msp_job::launch(
            Owned {
                profile: profile.data_dir().to_owned(),
                opening_current: Box::new(move |until| opening_fence(until).is_ok()),
                confirmed_current: Arc::new(confirmed_fence),
                enable_chat_images,
                enable_desktop,
                workspace_toolset,
                enable_discovery,
                project: project.into(),
                task: task.into(),
                root,
                retained: retained.map(str::to_owned),
                seeded,
                command: command_id.into(),
                selection: selection.into(),
                helper,
                package,
                image,
                config,
                roots,
            },
            deadline,
        )
    }
}
