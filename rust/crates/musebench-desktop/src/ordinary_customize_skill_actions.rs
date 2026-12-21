#[path = "ordinary_customize_skill_picker.rs"]
mod skill_picker;

#[derive(Default)]
pub(super) struct SkillsEditor {
    draft: Option<SkillForm>,
    request: Option<ReviewSkill>,
    unknown: bool,
}

struct SkillForm {
    name: Entity<InputState>,
    description: Entity<InputState>,
    instructions: Entity<TextareaState>,
    origin_warning: Option<&'static str>,
}
enum SkillChange {
    Install(PreparedSkill),
    Activation { id: String, scope: String, previous: &'static str, next: &'static str },
}
struct ReviewSkill {
    stamp: Arc<()>,
    change: SkillChange,
    files_reviewed: bool,
    support: Option<usize>,
}
impl ReviewSkill {
    fn new(change: SkillChange) -> Self {
        Self { stamp: Arc::new(()), change, files_reviewed: false, support: None }
    }
    fn ready(&self) -> bool {
        self.files_reviewed || !matches!(&self.change,
            SkillChange::Install(skill) if skill.imported_files().is_some())
    }
    fn approved(&self, stamp: &Arc<()>) -> bool {
        self.ready() && Arc::ptr_eq(&self.stamp, stamp)
    }
}

impl Customize {
    pub(in crate::ordinary_startup_view) fn skill_edits(&self, cx: &App) -> bool {
        self.skills_editor.request.is_some() || self.skills_editor.draft.as_ref().is_some_and(|form|
            !form.name.read(cx).value().is_empty() || !form.description.read(cx).value().is_empty()
                || !form.instructions.read(cx).value().is_empty())
    }
    pub(in crate::ordinary_startup_view) fn skill_private(&self) -> bool {
        self.skills_editor.draft.is_some() || self.skills_editor.request.is_some()
    }
}

impl OrdinaryStartupView {
    fn skill_owner_active(&self) -> bool {
        !self.closing && !self.opening && self.section == Section::Appearance
            && self.customize.shown_tab() == Some("skills") && self.selected == self.saved.sidebar.active
            && self.customize.owner.as_ref().is_some_and(|(target,_)| *target == self.selected)
    }

    fn review_new_skill(&mut self, template: Option<&'static str>, cx: &mut Context<Self>) {
        if self.busy() || !self.skill_owner_active() || self.customize.skills_editor.unknown
            || self.customize.skills_editor.request.is_some() || shortcuts::native_composition() { return; }
        let source = if let Some(id) = template {
            if self.customize.skills_editor.draft.is_some() { return; }
            SkillDraftSource::Pack(id.into())
        } else {
            let Some(form) = &self.customize.skills_editor.draft else { return };
            let name = form.name.read(cx).value().trim().to_string();
            let description = form.description.read(cx).value().trim().to_string();
            let instructions = form.instructions.read(cx).value().trim().to_string();
            if !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || description.is_empty() || description.encode_utf16().count() > 500
                || instructions.is_empty() || instructions.encode_utf16().count() > 20_000 {
                self.customize.notice = "Use a lowercase skill name starting with a letter, a short description, and up to 20,000 characters of instructions.".into();
                cx.notify();
                return;
            }
            SkillDraftSource::Custom {name, description, instructions}
        };
        self.prepare_skill_review(source, cx);
    }

    fn prepare_skill_review(&mut self, source: SkillDraftSource, cx: &mut Context<Self>) {
        let imported = matches!(&source, SkillDraftSource::Folder(_));
        let attempt = self.customize.attempt;
        let generation = self.saved.generation.clone();
        let Some((target, owner)) = self.customize.owner.take() else { return };
        self.customize.pending = true;
        self.customize.notice = if imported { "Checking the skill folder and hashing its files…" }
            else { "Preparing a local SKILL.md for review…" }.into();
        let job = cx.background_executor().spawn(async move {
            let budget = if imported { Duration::from_secs(20) } else { READ_BUDGET };
            let draft = owner.prepare_skill(source, Instant::now() + budget);
            (owner, draft)
        });
        cx.spawn(async move |view,cx| {
            let (owner,draft) = job.await;
            let _ = view.update(cx, |v,cx| {
                if v.customize.attempt != attempt { return; }
                v.customize.pending = false;
                if !v.closing && v.selected == target && v.saved.sidebar.active == target
                    && v.customize.shown_tab() == Some("skills") && v.saved.generation == generation
                {
                    v.customize.owner = Some((target,owner));
                    match draft {
                        Ok(prepared) => {
                            v.customize.skills_editor.request = Some(ReviewSkill::new(SkillChange::Install(prepared)));
                            v.customize.notice = "Review the skill instructions. Nothing has been installed.".into();
                        }
                        Err(_) if imported => v.customize.notice = "Couldn’t review this folder. Check SKILL.md and the package limits. Links, cloud-only files, hidden or system entries, dotfiles and folders inside the active profile are unavailable.".into(),
                        Err(_) => v.customize.notice = "Couldn’t prepare this skill. Check its fields and the current project.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn confirm_skill(&mut self, stamp: &Arc<()>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.skill_owner_active() || self.customize.skills_editor.unknown
            || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
            || !self.customize.skills_editor.request.as_ref().is_some_and(|r| r.approved(stamp)) { return; }
        let Some(attempt) = self.customize.attempt.checked_add(1) else { return };
        let selection = format!("{}-skill-confirm-{attempt}", self.saved.generation);
        let Ok(mut picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.customize.notice = "Muse CLI selection could not be opened.".into();
            cx.notify();
            return;
        };
        self.customize.attempt = attempt;
        self.customize.pending = true;
        self.customize.notice = "Choose the Muse CLI executable for the reviewed change.".into();
        let target = self.selected.clone();
        let stamp = stamp.clone();
        cx.spawn_in(w, async move |view,cx| {
            let image = loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(poll) = view.update_in(cx, |v,w,cx| {
                    let current = v.skill_owner_active() && v.customize.attempt == attempt && v.selected == target
                        && v.customize.skills_editor.request.as_ref().is_some_and(|r| r.approved(&stamp));
                    let outcome = picker.poll(current,w,cx);
                    if !current || matches!(outcome, FilePoll::Failed | FilePoll::Cancelled) {
                        if v.customize.attempt == attempt {
                            v.customize.pending = false;
                            v.customize.notice = if current && matches!(outcome, FilePoll::Failed) { picker.failure_notice() } else { "Skill change cancelled before running Muse CLI." }.into();
                            cx.notify();
                        }
                        return FilePoll::Cancelled;
                    }
                    outcome
                }) else { return };
                match poll {
                    FilePoll::Waiting | FilePoll::Verifying => continue,
                    FilePoll::Ready(image) => break image,
                    _ => return,
                }
            };
            let Ok(Some((owner, request, catalog))) = view.update(cx, |v,cx| {
                if !v.skill_owner_active() || v.customize.attempt != attempt || v.selected != target
                    || !v.customize.skills_editor.request.as_ref().is_some_and(|r| r.approved(&stamp)) {
                    if v.customize.attempt == attempt {
                        v.customize.pending = false;
                        cx.notify();
                    }
                    return None;
                }
                let (_, owner) = v.customize.owner.take()?;
                let request = v.customize.skills_editor.request.take()?;
                let catalog = v.customize.skills.take();
                v.customize.notice = "Checking the approved skill and applying this change through Muse CLI…".into();
                cx.notify();
                Some((owner,request,catalog))
            }) else { return };
            let job = cx.background_executor().spawn(async move {
                let until = Instant::now() + Duration::from_secs(55);
                let result = match request.change {
                    SkillChange::Install(prepared) => owner.install_prepared_skill(&image, &selection, prepared, until),
                    SkillChange::Activation {id,next,..} => catalog.ok_or(ColdComposerError::Stale)
                        .and_then(|catalog| owner.change_skill_activation(&image, &selection, catalog, &id, next, until)),
                };
                (owner,result)
            });
            let (owner,result) = job.await;
            let _ = view.update(cx, |v,cx| {
                let _grant = picker;
                if v.customize.attempt == attempt { v.customize.pending = false; }
                if v.customize.attempt == attempt && v.selected == target && v.saved.sidebar.active == target
                    && v.customize.shown_tab() == Some("skills") {
                    let state = &mut v.customize;
                    state.owner = Some((target,owner));
                    state.skill_offset = 0;
                    match result {
                        Ok(catalog) => {
                            state.skills = Some(catalog);
                            state.skills_editor = Default::default();
                            state.notice = "Muse CLI confirmed the change in a fresh skill inventory.".into();
                        }
                        Err(ColdComposerError::Unknown) => {
                            state.skills_editor.unknown = true;
                            state.notice = "The change may already be saved. Check the CLI inventory before trying anything else.".into();
                        }
                        Err(ColdComposerError::Stale) => state.notice = "The review expired, the skill already exists, or the selection changed. Review the current inventory.".into(),
                        Err(_) => state.notice = "The selected CLI or skill couldn’t be validated. Review the current skill details.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
