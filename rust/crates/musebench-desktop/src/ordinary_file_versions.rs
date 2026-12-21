impl OrdinaryStartupView {
    fn read_file_versions(&mut self, key: ChangeKey, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.current_changes_mut(key).filter(|b| b.is_selected(i)) else { return };
        let Some(task) = b.owner.task_id.clone() else { return };
        let project = b.owner.project_id.clone();
        let path = b.index.files[i].path.clone();
        let version = b.version;
        let target = if key.capture { self.reports.reply.clone() } else { None };
        let profile = self.saved.profile.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            let versions = OrdinarySavedReports::file_history(profile.clone(), &project, &task, &path, deadline)
                .map_err(|_| "The file history could not be verified. Refresh the comparison.".to_string())?;
            if target.is_some_and(|r| !r.matches(profile, &task, Instant::now() + READ_BUDGET)) {
                return Err("The selected reply changed. Reopen its file review.".to_string());
            }
            Ok(versions)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                if let Some(browser) = v.current_changes_mut(key)
                    .filter(|b| b.version == version && b.is_selected(i))
                {
                    browser.versions = Some(result);
                    browser.version = browser.version.wrapping_add(1);
                }
                cx.notify();
            });
        }).detach();
    }
}

fn file_version_choices(
    b: &ChangeBrowser, i: usize, busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let panel = div().flex().flex_col().gap_1();
    let versions = match b.versions.as_ref() {
        None => return panel,
        Some(Err(reason)) => return panel.child(reason.clone()),
        Some(Ok(versions)) if versions.is_empty() => {
            return panel.child("No retained prompts changed this file in this project.");
        }
        Some(Ok(versions)) => versions,
    };
    let mut list = div().id(b.id("versions.list")).role(Role::Group)
        .aria_label("Captured versions of this file").max_h(px(210.)).overflow_y_scroll()
        .flex().flex_col().gap_1();
    for (position, (run, revision)) in versions.iter().enumerate() {
        let selected = b.capture.as_ref().is_some_and(|(id, rev)| id == &run.id && rev == revision);
        let name = if run.prompt.is_empty() { &run.id } else { &run.prompt };
        let time = if run.time.is_empty() { "Saved prompt" } else { &run.time };
        let label = format!("{time} · {} · {name}", run.status);
        list = list.child(change_button(b, &format!("versions.{position}"), label,
            ChangeAction::OpenVersion(i, position), busy || selected, cx).selected(selected));
    }
    panel.child("Open a prompt to compare this file before and after that run.").child(list)
}
