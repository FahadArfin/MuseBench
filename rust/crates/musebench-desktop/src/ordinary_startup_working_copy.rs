use musebench_platform::ordinary_profile::{SavedProjectImport, SavedWorkingCopy};

fn import_review_current<T: PartialEq, P>(owner: &Option<T>, prior_active: &Option<T>, selected: &Option<T>, active: &Option<T>,
    generation: &str, current_generation: &str, profile: &Arc<P>, current_profile: &Arc<P>) -> bool {
    owner == selected && prior_active == active && generation == current_generation && Arc::ptr_eq(profile, current_profile)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn imported_folder_review_rejects_stale_owner_and_profile() {
    let profile=Arc::new(()); let other=Arc::new(());
    let a=Some("a"); let b=Some("b");
    assert!(import_review_current(&a,&a,&a,&a,"g","g",&profile,&profile));
    assert!(import_review_current(&a,&b,&a,&b,"g","g",&profile,&profile));
    assert!(!import_review_current(&a,&a,&b,&b,"g","g",&profile,&profile));
    assert!(!import_review_current(&a,&a,&a,&b,"g","g",&profile,&profile));
    assert!(!import_review_current(&a,&a,&a,&a,"g","h",&profile,&profile));
    assert!(!import_review_current(&a,&a,&a,&a,"g","g",&profile,&other));
}

impl OrdinaryStartupView {
    fn import_folder_controls(
        &self,
        review: &Arc<SavedProjectImport>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div()
            .id("ordinary.import-folder.files")
            .aria_label("Files to import")
            .max_h(px(240.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (path, bytes) in review.files() {
            list = list.child(format!("{path} · {bytes} bytes"));
        }
        let review = review.clone();
        let cancel_review = review.clone();
        let owner = self.selected.clone();
        let prior_active = self.saved.sidebar.active.clone();
        let generation = self.saved.generation.clone();
        let profile = self.saved.profile.clone();
        let rebind = review.is_rebind();
        let reviewed_project = review.rebind_project_id().map(str::to_owned);
        let rebind_owner_matches = !rebind || self.selected.as_ref().is_some_and(|owner|
            reviewed_project.as_deref() == Some(owner.project_id.as_str()) && self.saved.sidebar.active.as_ref() == Some(owner));
        let mut panel = div().flex().flex_col().gap_2()
            .child(if rebind {"Rebind the selected detached project"}else{"Import a project copy"})
            .child(review.location().to_owned())
            .child(format!("{} files · {} bytes",review.count(),review.bytes()))
            .child("Only the listed files will be copied. Check for private content. Git history, installed dependencies, build output and known secret filenames are excluded.")
            .child("The copy will stay in this profile. No commands run during import. Approval expires after three minutes.");
        if rebind {
            let project = reviewed_project.as_ref()
                .and_then(|id| self.saved.sidebar.projects.iter()
                    .find(|project|&project.id==id)
                    .or_else(||self.saved.sidebar.project_focus.as_ref().filter(|project|&project.id==id)))
                .map(|project|project.name.as_str())
                .unwrap_or("Selected detached project");
            panel = panel
                .child(format!("Project: {project}"))
                .child("The copy combines the selected source files and eligible recovered project files. Conflicting file contents prevent rebinding.")
                .child("Your existing project and chat identities and saved draft ownership are kept. The previous detached folder stays in place and the selected source folder is read-only. Rebinding does not restore repository connections or execution authority.");
            if !rebind_owner_matches { panel=panel.child("The selected project changed. Cancel this review and select the original project again."); }
        }
        panel.child(list)
            .child(Button::new("ordinary.import-folder.confirm").label(if rebind {"Rebind project to listed private copy"}else{"Import listed files"}).on_activate(disabled || !rebind_owner_matches,cx.listener(move|v,_,w,cx|{
                if v.navigation.folder_review.as_ref().is_some_and(|r|Arc::ptr_eq(r,&review)){
                    if v.busy() || v.closing || v.navigation.unknown || !v.navigation_owners().is_empty()
                        || v.local_cli.composing(w,cx)
                        || !import_review_current(&owner,&prior_active,&v.selected,&v.saved.sidebar.active,
                            &generation,&v.saved.generation,&profile,&v.saved.profile)
                        || !v.allow_native_navigation(w,cx) {return;}
                    if rebind && (v.section!=Section::Code || v.navigation.form!=Form::Closed
                        || v.selected.is_none() || v.selected!=v.saved.sidebar.active
                        || v.selected.as_ref().is_none_or(|s|review.rebind_project_id()!=Some(s.project_id.as_str()))
                        || !v.navigation_owners().is_empty() || v.temporary_chat.busy()){return;}
                    v.navigation.folder_review=None;
                    v.navigate_saved(Action::ImportFolder(review.clone()),w,cx);
                }
            })))
            .child(Button::new("ordinary.import-folder.cancel").label(if rebind {"Cancel rebind"}else{"Cancel import"}).on_activate(disabled,cx.listener(move|v,_,_,cx|{
                if !v.navigation.folder_review.as_ref().is_some_and(|r| Arc::ptr_eq(r,&cancel_review)) {return;}
                v.navigation.folder_review=None;
                v.status=if rebind {"Rebind cancelled."}else{"Import cancelled."}.into();
                cx.notify();
            })))
    }
}

impl OrdinaryStartupView {
    fn review_working_copy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.navigation.unknown || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        if !self.navigation_owners().is_empty() {
            self.status = "Finish the active chats before creating a working copy.".into();
            cx.notify();
            return;
        }
        let expected = owner.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let generation = self.saved.generation.clone();
        self.loading = true;
        self.status = "Checking the files for a working copy…".into();
        let job = cx.background_executor().spawn(async move {
            SavedWorkingCopy::review(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                Instant::now() + Duration::from_secs(60),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if this.selected.as_ref() == Some(&expected) && this.selected == this.saved.sidebar.active
                    && Arc::ptr_eq(&expected_profile, &this.saved.profile)
                    && generation == this.saved.generation {
                    match result {
                        Ok(review) => {
                            this.navigation.copy_review = Some(Arc::new(review));
                            this.status = "Review the source files before making a private copy.".into();
                        }
                        Err(_) => {
                            this.status = "Could not verify the project files. Check the folder and finish active sessions before trying again.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn working_copy_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(owner) = self
            .selected
            .as_ref()
            .filter(|s| Some(*s) == self.saved.sidebar.active.as_ref())
        else {
            return div();
        };
        let mut area = div().flex().flex_col().gap_2();
        let Some(review) = self
            .navigation
            .copy_review
            .as_ref()
            .filter(|r| r.matches(&owner.project_id, owner.task_id.as_deref()))
        else {
            return area.child(
                Button::new("ordinary.copy.review")
                    .label("Review working copy…")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, w, cx| this.review_working_copy(w, cx)),
                    ),
            );
        };
        area = area
            .child(format!("{} · working copy", review.name()))
            .child(format!("{} files · {} bytes", review.files().len(), review.bytes()))
            .child("Create a separate project and a disconnected Muse chat using the current request. No commands will run.")
            .child("Git metadata, dependencies and known secret filenames are excluded. Check the list for other private files.");
        let mut list = div()
            .id("ordinary.copy.files")
            .aria_label("Files to copy")
            .max_h(px(180.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (path, bytes) in review.files() {
            list = list.child(format!("{path} · {bytes} bytes"));
        }
        let review = review.clone();
        area.child(list)
            .child(
                Button::new("ordinary.copy.create")
                    .label("Create working copy")
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, w, cx| {
                            if this
                                .navigation
                                .copy_review
                                .as_ref()
                                .is_some_and(|r| Arc::ptr_eq(r, &review))
                            {
                                // Keep the review if navigation is blocked by an active
                                // chat, unsaved work, or another operation.
                                if !this.navigation.writing {
                                    this.navigate_saved(Action::WorkingCopy(review.clone()), w, cx);
                                    if this.navigation.writing {
                                        this.navigation.copy_review = None;
                                    }
                                }
                            }
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.copy.cancel")
                    .label("Cancel")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, _, cx| {
                            this.navigation.copy_review = None;
                            this.status = "Working copy cancelled.".into();
                            cx.notify();
                        }),
                    ),
            )
    }
}
