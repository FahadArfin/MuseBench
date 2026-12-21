use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};

impl OrdinaryStartupView {
    fn same_skill_request(&self, serial: u64, target: &Selection, generation: &str) -> bool {
        let skills = &self.composer.skills;
        !self.closing && !self.opening && self.section == Section::Code
            && skills.serial == serial && skills.pending && generation == self.saved.generation
            && self.cli_target().as_ref() == Some(target) && self.composer.preview_ready(&self.selected)
            && skills.review.as_ref().is_some_and(|r| &r.owner == target)
    }

    pub(super) fn inspect_composer_skills(&mut self, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.skill_action_current(serial, w, cx) { return; }
        let Some(target) = self.cli_target() else { return };
        let generation = self.saved.generation.clone();
        let Some(request) = serial.checked_add(1) else { return };
        let selection = format!("{generation}-composer-skills-{request}");
        let Ok(mut picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.command_notice("Could not open the Muse CLI picker.", cx);
            return;
        };
        let profile = self.saved.profile.clone();
        let skills = &mut self.composer.skills;
        skills.serial = request;
        skills.pending = true;
        skills.catalog = None;
        if let Some(review) = &mut skills.review {
            review.index = 0;
            review.details = false;
        }
        self.command_notice("Choose the official Muse CLI to inspect installed skills. Workspace trust stays off.", cx);
        cx.spawn_in(w, async move |this, cx| {
            let image = loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(result) = this.update_in(cx, |v, w, cx| {
                    let current = v.same_skill_request(request, &target, &generation);
                    let result = picker.poll(current, w, cx);
                    if matches!(result, FilePoll::Cancelled | FilePoll::Failed) && v.composer.skills.serial == request {
                        v.composer.skills.pending = false;
                        v.command_notice(if matches!(result, FilePoll::Cancelled) {
                            "Skill inspection cancelled. The draft is unchanged."
                        } else { picker.failure_notice() }, cx);
                    }
                    result
                }) else { return };
                match result {
                    FilePoll::Waiting | FilePoll::Verifying => continue,
                    FilePoll::Ready(image) => break image,
                    _ => return,
                }
            };
            let Ok(true) = this.update(cx, |v, cx| {
                if !v.same_skill_request(request, &target, &generation) {
                    if v.composer.skills.serial == request {
                        v.composer.skills.clear();
                        v.command_notice("The chat changed. Inspect its skills again.", cx);
                    }
                    return false;
                }
                v.command_notice("Reading the verified Muse skill catalog…", cx);
                true
            }) else { return };
            let selected = target.clone();
            let job = cx.background_executor().spawn(async move {
                let owner = SavedCustomize::open(profile, &selected.project_id,
                    selected.task_id.as_deref(), Instant::now() + READ_BUDGET)?;
                let skills = owner.skills(&image, &selection, Instant::now() + Duration::from_secs(25))?;
                Ok::<_, ColdComposerError>((owner, skills))
            });
            let result = job.await;
            // The native file grant is needed only for the finite inventory
            // request. A later refresh always obtains its own selection.
            drop(picker);
            let _ = this.update_in(cx, |v, w, cx| {
                let current = v.same_skill_request(request, &target, &generation);
                if v.composer.skills.serial != request { return; }
                v.composer.skills.pending = false;
                if !current {
                    v.composer.skills.clear();
                    v.command_notice("The active chat changed. Inspect its skills again.", cx);
                    return;
                }
                match result {
                    Ok((source, data)) => {
                        v.composer.skills.catalog = Some(Catalog::new(target, generation, request, source, data));
                        v.composer.status.clear();
                    }
                    Err(_) => v.command_notice("This project or its skill inventory could not be verified. Choose the CLI again to retry.", cx),
                }
                if v.skill_action_current(request, w, cx) {
                    v.composer.skills.query.read(cx).focus_handle(cx).focus(w, cx);
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn insert_skill(&mut self, serial: u64, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.skill_action_current(serial, w, cx) { return; }
        let Some(review) = self.composer.skills.review.as_ref().filter(|r| r.details) else { return };
        let Some(catalog) = self.skill_catalog() else { return };
        if catalog.matches(&review.query, false).get(review.index).copied() != Some(index) { return; }
        let Some(row) = catalog.data.rows.get(index).filter(|r| r.unavailable_reason.is_none()) else { return };
        let mut draft = format!("Use the Muse skill \u{60}{}\u{60} for this request.", row.id);
        if !review.draft.is_empty() {
            draft.push_str("\n\n");
            draft.push_str(&review.draft);
        }
        if draft.contains('\0') || draft.encode_utf16().take(16_001).count() > 16_000 {
            self.command_notice("Shorten the draft before adding the skill request. No text was replaced.", cx);
            return;
        }
        let target = catalog.owner.clone();
        let generation = catalog.generation.clone();
        let revision = catalog.revision;
        let Some(source) = self.composer.skills.catalog.as_mut().and_then(|s| s.source.take()) else { return };
        self.composer.skills.pending = true;
        self.command_notice("Checking the selected project and chat…", cx);
        let work = cx.background_executor().spawn(async move {
            let current = source.skill_scope_current(Instant::now() + READ_BUDGET);
            (source, current)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (source, verified) = work.await;
            let _ = this.update_in(cx, |v, w, cx| {
                let current = v.same_skill_request(serial, &target, &generation);
                if v.composer.skills.serial != serial { return; }
                v.composer.skills.pending = false;
                if !current || !verified {
                    v.composer.skills.catalog = None;
                    if let Some(r) = v.composer.skills.review.as_mut() { r.details = false; r.index = 0; }
                    v.command_notice("The reviewed workspace changed. Refresh the skill catalog. The draft is unchanged.", cx);
                    return;
                }
                let Some(data) = v.composer.skills.catalog.as_mut().filter(|d| d.revision == revision) else { return };
                data.source = Some(source);
                if !v.skill_action_current(serial, w, cx) {
                    v.command_notice("The draft or selection changed. Review the skill again.", cx);
                    return;
                }
                v.composer.skills.review = None;
                v.set_command_draft(&draft, w, cx);
                v.command_notice("Skill request added for review. Nothing was sent or loaded.", cx);
            });
        }).detach();
    }
}
