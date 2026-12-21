impl OrdinaryStartupView {
    pub(crate) fn show_message_document(
        &mut self,
        selected: Selection,
        message: String,
        revision: String,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(task) = selected.task_id.clone() else {
            return;
        };
        if self.message_document_busy()
            || self.section != Section::Code
            || self.selected.as_ref() != Some(&selected)
            || self.saved.sidebar.active.as_ref() != Some(&selected)
            || !self
                .messages
                .iter()
                .any(|m| m.contains_preview(&message, &revision, index))
        {
            return;
        }
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let saved_generation = self.saved.generation.clone();
        let project = selected.project_id.clone();
        let (serial, live) = self.begin_project_document_viewer(true, w, cx);
        let job=cx.background_executor().spawn(async move {
            let budget=Deadline::new(live).with_profile(profile.clone());
            budget.check()?;
            let (owner,file)=OrdinaryProjectDocuments::open_message_link(profile,&project,&task,&message,&revision,index,budget.until)
                .map_err(|error|{
                    #[cfg(test)] eprintln!("message-document-open: {error:?}");
                    let _=error;
                    "The linked file or its saved message changed, or the file is unavailable in this project."
                })?;
            let snapshot=Snapshot::from_held(file,&budget).inspect_err(|error|{
                #[cfg(test)] eprintln!("message-document-snapshot: {error}");
                let _=error;
            })?;
            owner.verify(budget.until).map_err(|error|{
                #[cfg(test)] eprintln!("message-document-recheck: {error:?}");
                let _=error;
                STALE
            })?;
            Ok::<_,&'static str>((Arc::new(Mutex::new(owner)),Arc::new(snapshot)))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let current = !this.closing && this.section == Section::Code
                    && this.selected.as_ref() == Some(&selected)
                    && this.saved.sidebar.active.as_ref() == Some(&selected)
                    && same_project_open_owner(&expected_profile, &this.saved.profile,
                        &saved_generation, &this.saved.generation);
                let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial) else {
                    return;
                };
                v.pending = false;
                match result {
                    Ok((owner, doc)) if current => {
                        v.project.as_mut().unwrap().owner = Some(owner);
                        v.snapshot = Some(doc);
                        this.show_document_page(0, 2, cx);
                    }
                    Ok(_) => v.notice = STALE.into(),
                    Err(reason) => v.notice = reason.into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
