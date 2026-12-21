use super::*;
use crate::windows_services::VerifiedMuseExecutable;

impl OrdinaryWorker {
    /// Explicit Settings sign-in only. `current` cancels on route exit, native
    /// close or selection change. Keep its generation live until this returns;
    /// only an explicit UI click may open the verified progress link. The fixed
    /// original CLI login command may have its own browser behavior.
    pub fn login_saved_account(
        profile: Arc<OrdinaryProfile>,
        image: &VerifiedMuseExecutable,
        selection: &str,
        review: &crate::ordinary_profile::NativeBillingReview,
        deadline: Instant,
        current: impl Fn() -> bool,
        progress: impl FnMut(NativeAccountLoginProgress),
    ) -> Result<
        crate::ordinary_profile::NativeBillingReview,
        crate::ordinary_profile::NativeBillingError,
    > {
        use crate::ordinary_profile::{NativeBillingError, NativeBillingOwner};
        if deadline <= Instant::now() || !current() || !image.is_current_for(selection) {
            return Err(NativeBillingError::Stale);
        }
        let owner = NativeBillingOwner::open(profile)?;
        let change = owner.begin(review, &current)?;
        let env = change
            .account_environment()
            .map_err(|_| NativeBillingError::Unavailable)?;
        let live = || current() && change.current();
        let result = broker_bootstrap::muse_version_job::login_account(
            image, selection, &env, deadline, &live, progress,
        );
        if matches!(result, Err(ProcessError::CleanupUnknown)) {
            change.unknown();
            return Err(NativeBillingError::Unknown);
        }
        change.invalidate_cli_identity()?;
        result.map_err(|_| NativeBillingError::Unavailable)?;
        // login_account also completed the fixed schema-pinned account/read
        // and required accountLogin on this same retained image/profile.
        if !live() || !image.owns_selection(selection) {
            return Err(NativeBillingError::Invalid);
        }
        drop(env);
        change.commit_account(&current)?;
        owner.review()
    }
    /// Explicit Settings refresh against the held CLI selection and this native
    /// profile's isolated CLI home. No Code project or MSP session is opened.
    pub fn read_saved_account(
        profile: Arc<OrdinaryProfile>,
        image: &VerifiedMuseExecutable,
        selection: &str,
        refresh_usage: bool,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> Result<NativeAccountReceipt, ProcessError> {
        if deadline <= Instant::now() || !current() || !image.is_current_for(selection) {
            return Err(ProcessError::Rejected);
        }
        let roots = Self::bootstrap_roots(profile)?;
        roots
            .check_cli_billing()
            .map_err(|_| ProcessError::Rejected)?;
        let environment = roots
            .cli_environment()
            .map_err(|_| ProcessError::Rejected)?;
        if environment.billing_mode() == crate::ordinary_profile::NativeBillingMode::Api {
            return Err(ProcessError::Rejected);
        }
        let live =
            || current() && roots.check_cli_billing().is_ok() && environment.revalidate().is_ok();
        let result = broker_bootstrap::muse_version_job::read_account(
            image,
            selection,
            &environment,
            refresh_usage,
            deadline,
            live,
        )?;
        if !live() || !image.is_current_for(selection) {
            return Err(ProcessError::Disconnected);
        }
        Ok(result)
    }
}

impl OrdinaryWorker {
    /// Account selection is proved by the fixed stripped-environment sessionless
    /// reader while the payer change reservation excludes every CLI consumer.
    pub fn select_saved_billing_account(
        profile: Arc<OrdinaryProfile>,
        image: &VerifiedMuseExecutable,
        selection: &str,
        review: &crate::ordinary_profile::NativeBillingReview,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> Result<
        crate::ordinary_profile::NativeBillingReview,
        crate::ordinary_profile::NativeBillingError,
    > {
        use crate::ordinary_profile::{NativeBillingError, NativeBillingOwner};
        let owner = NativeBillingOwner::open(profile)?;
        let change = owner.begin(review, &current)?;
        let env = change
            .account_environment()
            .map_err(|_| NativeBillingError::Unavailable)?;
        let live = || current() && change.current();
        let result = broker_bootstrap::muse_version_job::read_account(
            image, selection, &env, false, deadline, live,
        );
        let receipt = match result {
            Ok(value) => value,
            Err(ProcessError::CleanupUnknown) => {
                change.unknown();
                return Err(NativeBillingError::Unknown);
            }
            Err(_) => return Err(NativeBillingError::Unavailable),
        };
        if receipt.state != NativeAccountState::AccountLogin
            || !current()
            || !image.is_current_for(selection)
        {
            return Err(NativeBillingError::Invalid);
        }
        drop(env);
        change.commit_account(&current)?;
        owner.review()
    }
}
