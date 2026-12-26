use super::*;
use musebench_platform::{
    process::SavedRestrictedConnection, windows_services::VerifiedMuseExecutable,
};

pub(super) struct RestrictedAccess {
    pub(super) connection: Arc<SavedRestrictedConnection>,
    _picker: MuseImagePicker,
}

impl Drop for RestrictedAccess {
    fn drop(&mut self) {
        self.connection.disconnect();
        self._picker.revoke();
    }
}

impl OrdinaryStartupView {
    pub(super) fn restricted_access_controls(
        &self,
        row: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.local_cli.access.is_none() {
            return row.child(
                Button::new("ordinary.saved.cli.access.review")
                    .label("Connect with restricted access…")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, _, cx| {
                            this.review_local_cli(Check::RestrictedAccess, cx)
                        }),
                    ),
            );
        }
        row.child("Restricted access · Chat with shell disabled or read-only Plan")
            .child(Button::new("ordinary.saved.cli.access.verify").label("Verify restricted access")
                .on_activate(disabled || self.local_cli.running,cx.listener(|this,_,_,cx|this.verify_restricted_access(cx))))
            .child(
                Button::new("ordinary.saved.cli.access.disconnect")
                    .label("Disconnect restricted access")
                    .on_activate(
                        self.local_cli.running,
                        cx.listener(|this, _, _, cx| {
                            this.local_cli.access = None;
                            this.local_cli.last_completed = None;
                            this.local_cli.notice =
                                "Restricted Muse connection disconnected.".into();
                            cx.notify();
                        }),
                    ),
            )
    }

    fn verify_restricted_access(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running { return; }
        let Some(owner) = self.cli_target() else { return };
        let Some(task) = owner.task_id.clone() else { return };
        let Some(connection) = self.local_cli.queue_connection() else { return };
        let project = owner.project_id.clone();
        let attempt = self.local_cli.attempt;
        let expected_selection = self.local_cli.selection.clone();
        let expected_connection = connection.clone();
        let profile = self.saved.profile.clone();
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            connection.reviewed_access(&project,&task,deadline)?.confirm(deadline)
        });
        cx.spawn(async move |this,cx| {
            let result = job.await;
            let _ = this.update(cx,|this,cx| {
                if this.local_cli.attempt != attempt || this.local_cli.selection != expected_selection
                    || !Arc::ptr_eq(&profile, &this.saved.profile)
                    || !this.local_cli.queue_connection().as_ref().is_some_and(|c| Arc::ptr_eq(c, &expected_connection)) { return; }
                this.local_cli.running = false;
                if this.cli_target().as_ref()==Some(&owner) {
                    this.local_cli.notice = match result {
                        Ok(access) => format!("Restricted access verified for connection {}.",access.session_id),
                        Err(_) => "The selected project, Muse executable or restricted connection changed.".into()
                    };
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn confirm_restricted_access(
        &self,
        row: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let target = self.cli_target();
        let cancel = target.clone();
        row.child(div().w_full().text_color(cx.theme().muted_foreground)
                .child("Chat runs without a shell. Plans are read-only. Muse checks the Windows sandbox first."))
            .child(Self::access_actions()
                .child(Button::new("ordinary.saved.cli.access.cancel").ghost().rounded_full().label("Cancel")
                    .on_activate(disabled,cx.listener(move |this,_,_,cx|{
                        if this.cli_target() == cancel {
                            this.local_cli.review=None;
                            this.local_cli.composer_access=None;
                            cx.notify();
                        }
                    })))
                .child(Button::new("ordinary.saved.cli.access.confirm").primary().rounded_full().label("Choose Muse CLI")
                    .on_activate(disabled,cx.listener(move |this,_,w,cx|{
                        if this.cli_target() == target { this.select_local_cli(Check::RestrictedAccess,w,cx); }
                    }))))
    }

    pub(super) fn connect_restricted_access(
        &mut self,
        owner: Selection,
        image: VerifiedMuseExecutable,
        picker: MuseImagePicker,
        cx: &mut Context<Self>,
    ) {
        self.connect_restricted_image(owner, Arc::new(image), picker, cx)
    }
    pub(super) fn connect_restricted_image(&mut self, owner:Selection, image:Arc<VerifiedMuseExecutable>, picker:MuseImagePicker, cx:&mut Context<Self>) {
        let Some(task) = owner.task_id.clone() else { return };
        if self.closing || self.opening || self.section != Section::Code
            || self.local_cli.uncertain || self.local_cli.running
            || self.local_cli.owner.as_ref() != Some(&owner) || self.cli_target().as_ref() != Some(&owner) { return; }
        let project = owner.project_id.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_attempt = self.local_cli.attempt;
        let selection = self.local_cli.selection.clone();
        let expected_selection = selection.clone();
        self.local_cli.running = true;
        self.local_cli.notice = "Checking restricted access for the selected chat…".into();
        let cli_version = image.cli_version();
        let retained_image = (selection.clone(), image.clone());
        let job = cx.background_executor().spawn(async move {
            let mut readiness_failure = None;
            let result = SavedRestrictedConnection::connect_with_readiness(
                profile,
                &project,
                &task,
                image,
                &selection,
                Instant::now() + Duration::from_secs(25),
                |reason| readiness_failure = reason,
            );
            (result, readiness_failure)
        });
        cx.spawn(async move |this, cx| {
            let (result, readiness_failure) = job.await;
            let _ = this.update(cx, |this, cx| {
                let same_profile = Arc::ptr_eq(&expected_profile, &this.saved.profile);
                let same_attempt = same_profile && this.local_cli.attempt == expected_attempt
                    && this.local_cli.selection == expected_selection;
                let current = same_attempt && this.local_cli.owner.as_ref() == Some(&owner)
                    && this.cli_target().as_ref() == Some(&owner) && this.section == Section::Code
                    && !this.closing && !this.opening && !this.local_cli.uncertain;
                if same_attempt {
                    this.local_cli.running = false;
                }
                // Cleanup uncertainty belongs to this profile even if the chat
                // or attempt changed. Never clear a newer attempt's running flag.
                if same_profile && matches!(&result, Err(ProcessError::CleanupUnknown)) {
                    this.local_cli.uncertain = true;
                    this.local_cli.notice = "Windows could not confirm that the previous Muse process exited. Reopen the workspace before connecting again.".into();
                    cx.notify();
                    return;
                }
                if !current {
                    // Restricted startup has no idle process after a successful
                    // probe. Revoke any stale admitted connection before drop.
                    if let Ok(connection) = result { connection.disconnect(); }
                    if same_attempt && !this.local_cli.uncertain {
                        this.local_cli.notice = "The selected chat or CLI changed. Review restricted access again.".into();
                        cx.notify();
                    }
                    return;
                }
                match result {
                    Ok(connection) => {
                        this.local_cli.prediction_image = Some(retained_image);
                        this.local_cli.last_completed = None;
                        this.local_cli.composer_access = None;
                        this.local_cli.access = Some(RestrictedAccess { connection: Arc::new(connection), _picker: picker });
                        this.local_cli.notice = format!("Restricted Muse CLI {cli_version} access is ready for this chat.");
                    }
                    Err(error @ (ProcessError::MigrationRecoveryRequired | ProcessError::ProjectCheckRecoveryRequired)) => {
                        this.local_cli.notice = error.to_string();
                    }
                    Err(ProcessError::Rejected) if readiness_failure.is_some() => {
                        this.local_cli.notice = readiness_failure.unwrap_or_default().into();
                    }
                    Err(_) => this.local_cli.notice = "The selected chat, CLI or Windows sandbox could not confirm restricted access. If this chat has an interactive session, review its saved connection first.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
