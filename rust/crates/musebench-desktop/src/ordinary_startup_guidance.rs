use super::*;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinarySavedGuidance, SavedGuidanceField as Field,
};

pub(super) struct Guidance {
    field: Option<Field>,
    owner: Option<OrdinarySavedGuidance>,
    input: Entity<TextareaState>,
    original: String,
    review: Option<(String, String)>,
    binding: Arc<()>,
    pending: bool,
    uncertain: bool,
    _watch: Subscription,
}
// A late read never replaces an editor that changed owner or gained text.
fn guidance_private(field_open:bool, on_guidance:bool, on_memory:bool)->bool {
    field_open && (on_guidance || on_memory)
}
fn guidance_read_current(field: bool, selection: bool, profile: bool, empty: bool, composing: bool) -> bool {
    field && selection && profile && empty && !composing
}
fn guidance_review_matches(review: Option<&(String, String)>, original: &str, current: &str) -> bool {
    review.is_some_and(|(before, after)| before == original && after == current && before != after)
}
fn title(field: Field) -> &'static str {
    match field {
        Field::Project => "Project instructions",
        Field::Workspace => "Workspace memories",
    }
}
impl Guidance {
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12).placeholder("Instructions"));
        let watch = cx.subscribe_in(&input, window, |view, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if view.guidance.input.entity_id() == field.entity_id() { view.guidance.binding = Arc::new(()); }
                cx.notify();
            }
        });
        Self {
            field: None,
            owner: None,
            input,
            original: String::new(),
            review: None,
            binding: Arc::new(()),
            pending: false,
            uncertain: false,
            _watch: watch,
        }
    }
    pub(super) fn pending(&self) -> bool {
        self.pending
    }
    fn modified(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.field.is_some()
            && (self.input.read(cx).value().as_ref() != self.original
                || self
                    .input
                    .update(cx, |v, cx| v.marked_text_range(window, cx).is_some()))
    }
    fn detach(&mut self) {
        self.owner = None;
        self.field = None;
        self.original.clear();
        self.review = None;
        self.binding = Arc::new(());
    }
}

#[derive(Clone)]
struct GuidanceActionBinding {
    field: Field,
    input: Entity<TextareaState>,
    selection: Option<Selection>,
    profile: Arc<OrdinaryProfile>,
    generation: String,
    epoch: Arc<()>,
    original: String,
    text: String,
}
fn guidance_snapshot_matches(before: &str, rendered: &str, current_before: &str, current: &str) -> bool {
    before == current_before && rendered == current
}
fn guidance_save_message(field: Field, saved: &str, current: &str, composing: bool) -> String {
    if saved == current && !composing {format!("{} saved.",title(field))}
    else {format!("Earlier {} saved. Your newer text remains for review.",title(field).to_lowercase())}
}
impl OrdinaryStartupView {
    pub(super) fn guidance_private_visible(&self)->bool {
        guidance_private(self.guidance.field.is_some(), self.section==Section::Guidance,
            self.selected_settings_category()==Some("memory"))
    }
    pub(super) fn guidance_allows_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        closing: bool,
    ) -> bool {
        if self.guidance.pending
            || self.guidance.modified(window, cx)
            || !closing && self.guidance.uncertain
        {
            if self.selected_settings_category()!=Some("memory") { self.section = Section::Guidance; }
            self.status=if self.guidance.pending{"Wait for the guidance editor to finish."}
                else if self.guidance.uncertain{"Close and reopen this workspace to verify the last save. You can copy your text before closing."}
                else{"Save or discard your guidance edits before leaving."}.into();
            cx.notify();
            return false;
        }
        self.guidance.detach();
        true
    }
    pub(super) fn open_guidance(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.selected != self.saved.sidebar.active
            || !self.allow_native_navigation(window, cx)
        {
            return;
        }
        if self.selected.is_none() { return; }
        self.app_control.suspend_document_frame();
        self.section = Section::Guidance;
        self.read_guidance_field(field,window,cx);
    }
    pub(super) fn read_settings_memory(&mut self,window:&mut Window,cx:&mut Context<Self>) {
        if self.selected==self.saved.sidebar.active {
            self.app_control.suspend_document_frame();
            self.read_guidance_field(Field::Workspace,window,cx);
        }
    }
    fn read_guidance_field(&mut self, field:Field, window:&mut Window,cx:&mut Context<Self>) {
        let target = self.selected.clone();
        if target.is_none() && field != Field::Workspace {return;}
        // Never replace text held by an existing editor as a side effect of
        // retrying or reopening a settings route. Discard is a separate action.
        if self.guidance.pending || self.guidance.uncertain
            || self.guidance.field.is_some() && (!self.guidance.input.read(cx).value().is_empty()
                || self.guidance.input.update(cx, |v, cx| v.marked_text_range(window, cx).is_some()))
        {
            self.status = "Copy or explicitly discard the held guidance text and reopen the editor before retrying.".into();
            cx.notify();
            return;
        }
        self.guidance.field = Some(field);
        self.guidance.binding = Arc::new(());
        self.guidance.owner = None;
        self.guidance.pending = true;
        self.guidance.original.clear();
        self.guidance.review = None;
        self.guidance
            .input
            .update(cx, |v, cx| v.set_value("", window, cx));
        self.status = format!("Reading {}…", title(field).to_lowercase());
        let profile = self.saved.profile.clone();
        let requested_profile = profile.clone();
        let requested_target = target.clone();
        let requested_generation = self.saved.generation.clone();
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + READ_BUDGET;
            match target {
                Some(target) => OrdinarySavedGuidance::open(profile, &target.project_id, target.task_id.as_deref(), field, deadline),
                None => OrdinarySavedGuidance::open_empty_workspace(profile, deadline),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.guidance.pending = false;
                let current = guidance_read_current(
                    this.guidance.field == Some(field),
                    this.selected == requested_target && this.saved.sidebar.active == requested_target,
                    Arc::ptr_eq(&this.saved.profile, &requested_profile) && this.saved.generation == requested_generation,
                    this.guidance.input.read(cx).value().is_empty(),
                    this.guidance.input.update(cx, |v, cx| v.marked_text_range(window, cx).is_some()),
                );
                if !current || this.closing || this.opening {
                    this.status = "Guidance review changed; no text was replaced. Reopen the current editor to retry.".into();
                    cx.notify();
                    return;
                }
                match read {
                    Ok(owner) => {
                        this.guidance.original = owner.text().into();
                        this.guidance
                            .input
                            .update(cx, |v, cx| v.set_value(owner.text().to_owned(), window, cx));
                        this.guidance.owner = Some(owner);
                        this.status = match field {
                            Field::Project => "These instructions apply to the selected project.",
                            Field::Workspace if this.selected_settings_category() == Some("memory") => "",
                            Field::Workspace => "These instructions apply across this workspace.",
                        }
                        .into();
                    }
                    Err(ColdComposerError::Stale) => this.status =
                        "Selection changed. Reopen this workspace to review the current guidance."
                            .into(),
                    Err(_) => {
                        this.status =
                            "Saved guidance could not be verified. No saved text was changed. Retry when the profile is available.".into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn guidance_action_current(&self, expected: &GuidanceActionBinding, w: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy() && !self.closing && !self.opening && w.is_visible() && w.is_window_active()
            && (self.section == Section::Guidance || self.selected_settings_category() == Some("memory"))
            && self.guidance.field == Some(expected.field) && self.guidance.input == expected.input
            && self.selected == expected.selection && self.saved.sidebar.active == expected.selection
            && Arc::ptr_eq(&self.saved.profile, &expected.profile) && self.saved.generation == expected.generation
            && Arc::ptr_eq(&self.guidance.binding, &expected.epoch)
            && !super::shortcuts::native_composition()
            && !self.guidance.input.update(cx, |v,cx| v.marked_text_range(w,cx).is_some())
            && guidance_snapshot_matches(&expected.original, &expected.text, &self.guidance.original,
                self.guidance.input.read(cx).value().as_ref())
    }
    fn save_guidance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || super::shortcuts::native_composition()
            || self.guidance.uncertain
            || self.selected != self.saved.sidebar.active
            || self
                .guidance
                .input
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let Some(field) = self.guidance.field else {
            return;
        };
        let text = self.guidance.input.read(cx).value().to_string();
        if text == self.guidance.original || text.encode_utf16().count() > field.limit()
            || field == Field::Workspace && !guidance_review_matches(self.guidance.review.as_ref(), &self.guidance.original, &text)
            || !window.is_visible() || !window.is_window_active() {
            return;
        }
        let Some(mut owner) = self.guidance.owner.take() else {
            return;
        };
        let expected_input=self.guidance.input.clone();
        let expected_selection=self.selected.clone();
        let expected_profile=self.saved.profile.clone();
        let expected_generation=self.saved.generation.clone();
        self.guidance.review = None;
        self.guidance.binding = Arc::new(());
        self.guidance.pending = true;
        self.status = "Saving guidance…".into();
        let write = cx.background_executor().spawn(async move {
            let result = owner.save(&text, Instant::now() + Duration::from_secs(8));
            (owner, result)
        });
        cx.spawn_in(window,async move|this,cx|{
            let (owner,result)=write.await;
            let _=this.update_in(cx,|this,window,cx|{
                this.guidance.pending=false;
                let current = this.guidance.field==Some(field) && this.guidance.input==expected_input
                    && this.selected==expected_selection && this.saved.sidebar.active==expected_selection
                    && Arc::ptr_eq(&this.saved.profile,&expected_profile) && this.saved.generation==expected_generation
                    && !this.closing && !this.opening
                    && (this.section==Section::Guidance || this.selected_settings_category()==Some("memory"));
                if !current {
                    this.guidance.uncertain=true;
                    this.status="The guidance owner changed during saving. Copy any held text and reopen to verify the saved value.".into();
                    cx.notify(); return;
                }
                match result {
                    Ok(())=>{
                        let saved=owner.text().to_owned();
                        let composing=this.guidance.input.update(cx,|v,cx|v.marked_text_range(window,cx).is_some())
                            || super::shortcuts::native_composition();
                        let current=this.guidance.input.read(cx).value();
                        this.status=guidance_save_message(field,&saved,current.as_ref(),composing);
                        // Do not reset the textarea: queued text or IME input may
                        // have arrived after the save started, and set_value clears undo.
                        this.guidance.original=saved;
                        this.guidance.owner=Some(owner);
                        this.composer.detach();
                    }
                    Err(ColdComposerError::Stale)=>this.status="Saved guidance changed after review. Your text is retained. Reopen the editor to review the current value.".into(),
                    Err(ColdComposerError::Unsupported)=>this.status="Saved guidance could not be verified for writing. Your text is retained and was not replaced.".into(),
                    Err(ColdComposerError::Unknown)=>{
                        this.guidance.uncertain=true;this.status="The last save could not be verified. Copy your text, then close and reopen the workspace to check the result.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn guidance_buttons(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().gap_2();
        if self.selected.is_none() || self.selected != self.saved.sidebar.active {
            return panel;
        }
        for (id, field) in [
            ("ordinary.guidance.project", Field::Project),
            ("ordinary.guidance.workspace", Field::Workspace),
        ] {
            panel = panel.child(Button::new(id).label(title(field)).on_activate(
                busy,
                cx.listener(move |this, _, w, cx| this.open_guidance(field, w, cx)),
            ));
        }
        panel
    }
    pub(super) fn render_guidance(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_3();
        let memory = self.selected_settings_category() == Some("memory");
        if let Some(field) = self.guidance.field {
            let label = title(field);
            let text = self.guidance.input.read(cx).value();
            let dirty = text.as_ref() != self.guidance.original;
            let reviewed = guidance_review_matches(self.guidance.review.as_ref(), &self.guidance.original, text.as_ref());
            let save_label = if memory { "Save changes".to_owned() } else { format!("Save {}", label.to_lowercase()) };
            let action = GuidanceActionBinding { field, input: self.guidance.input.clone(), selection: self.selected.clone(),
                profile: self.saved.profile.clone(), generation: self.saved.generation.clone(), epoch: self.guidance.binding.clone(),
                original: self.guidance.original.clone(), text: text.to_string() };
            panel = panel
                .child(
                    div()
                        .id("ordinary.guidance.heading")
                        .role(Role::Heading)
                        .aria_label(label).text_sm().text_color(cx.theme().muted_foreground)
                        .child(if memory { "Applies to every chat in this workspace." } else { label }),
                )
                .child(
                    Textarea::new(&self.guidance.input)
                        .aria_label(label)
                        .readonly(self.guidance.owner.is_none())
                        .disabled(self.guidance.pending),
                )
                ;
            let mut controls = div().flex().items_center().flex_wrap().gap_2();
            if field == Field::Workspace {
                let expected = action.clone();
                if !reviewed {
                controls = controls.child(Button::new("ordinary.guidance.review").primary().rounded_full().label("Review changes")
                    .on_activate(!dirty || text.encode_utf16().count() > field.limit() || self.guidance.pending
                        || self.guidance.owner.is_none(), cx.listener(move |this, _, w, cx| {
                            if !this.guidance_action_current(&expected, w, cx) || this.guidance.uncertain || this.guidance.field != Some(Field::Workspace)
                                || this.guidance.owner.is_none() || this.selected != this.saved.sidebar.active
                                || !w.is_visible() || !w.is_window_active() || super::shortcuts::native_composition()
                                || this.guidance.input.update(cx, |v,cx| v.marked_text_range(w,cx).is_some()) { return; }
                            let after = this.guidance.input.read(cx).value().to_string();
                            let before = this.guidance.original.clone();
                            if before == after || after.encode_utf16().count() > Field::Workspace.limit() { return; }
                            this.guidance.review = Some((before, after));
                            cx.notify();
                        })));
                }
                if let Some((before, after)) = self.guidance.review.as_ref().filter(|_| reviewed) {
                    panel = panel.child(div().id("memory.review.heading").role(Role::Heading).font_weight(FontWeight::SEMIBOLD).child("Review changes"))
                        .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Saved")).child(if before.is_empty() { "(empty)".to_owned() } else { before.clone() })
                        .child(div().text_sm().text_color(cx.theme().primary).child("Proposed")).child(if after.is_empty() { "(empty)".to_owned() } else { after.clone() });
                } else if self.guidance.review.is_some() {
                    panel = panel.child("The draft changed. Review the current text again before saving.");
                }
            }
            let expected_save = action.clone();
            if field != Field::Workspace || reviewed {
            controls = controls.child(
                    Button::new("ordinary.guidance.save").primary().rounded_full()
                        .label(save_label)
                        .on_activate(
                            !dirty
                                || field == Field::Workspace && !reviewed
                                || text.encode_utf16().count() > field.limit()
                                || self.guidance.pending
                                || self.guidance.owner.is_none(),
                            cx.listener(move |this, _, w, cx| {
                                if this.guidance_action_current(&expected_save, w, cx) { this.save_guidance(w, cx); }
                            }),
                        ),
                );
            }
            if !text.is_empty() {
                let expected_field = field;
                let expected_input = self.guidance.input.clone();
                let expected_owner = self.selected.clone();
                let expected_profile = self.saved.profile.clone();
                let expected_generation = self.saved.generation.clone();
                controls = controls.child(Button::new("ordinary.guidance.copy-held").rounded_full().label("Copy")
                    .tooltip("Other apps can read the clipboard").accessibility_label("Copy text to the system clipboard, readable by other apps")
                        .on_activate(self.guidance.pending, cx.listener(move |this, _, w, cx| {
                            if this.guidance.pending || this.guidance.field != Some(expected_field)
                                || this.guidance.input != expected_input || this.selected != expected_owner
                                || this.saved.sidebar.active != expected_owner
                                || !Arc::ptr_eq(&this.saved.profile, &expected_profile)
                                || this.saved.generation != expected_generation || !w.is_visible() || !w.is_window_active()
                                || super::shortcuts::native_composition()
                                || expected_input.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()) { return; }
                            let text = expected_input.read(cx).value().to_string();
                            if text.is_empty() { return; }
                            this.status = if super::feedback::copy_report(text, cx) {
                                "Held guidance copied to the system clipboard."
                            } else { "The system clipboard could not be confirmed." }.into();
                            cx.notify();
                        })));
            }
            if self.guidance.owner.is_none() && !self.guidance.uncertain {
                panel = panel.child("Retry requires an empty field. Copy any draft before discarding it and reopening.")
                    .child(Button::new("ordinary.guidance.retry").rounded_full().label("Retry")
                        .on_activate(self.guidance.pending || !text.is_empty(), cx.listener(move |this, _, w, cx| {
                            if this.guidance.pending || this.guidance.uncertain || this.guidance.owner.is_some()
                                || this.guidance.field != Some(field) || this.selected != this.saved.sidebar.active
                                || !w.is_visible() || !w.is_window_active() || super::shortcuts::native_composition()
                                || !this.guidance.input.read(cx).value().is_empty()
                                || this.guidance.input.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()) { return; }
                            this.read_guidance_field(field, w, cx);
                        })));
            }
            if dirty || self.guidance.uncertain {
                let expected_discard = action.clone();
                controls = controls.child(
                    Button::new("ordinary.guidance.discard").ghost().rounded_full()
                        .label("Discard draft")
                        .on_activate(
                            self.guidance.pending,
                            cx.listener(move |this, _, w, cx| {
                                if !this.guidance_action_current(&expected_discard, w, cx) { return; }
                                this.guidance.review = None;
                                this.guidance.binding = Arc::new(());
                                let old = this.guidance.original.clone();
                                this.guidance
                                    .input
                                    .update(cx, |v, cx| v.set_value(old, w, cx));
                                if !this.guidance.uncertain {
                                    if this.selected_settings_category()==Some("memory") {
                                        this.status="Workspace memory edits discarded.".into();
                                    } else {
                                        this.guidance.detach();
                                        this.section = Section::Code;
                                        this.status = "Guidance editor closed.".into();
                                    }
                                } else {
                                    this.status =
                                        "Close and reopen the workspace to verify the last save."
                                            .into();
                                }
                                cx.notify();
                            }),
                        ),
                );
            }
            let units = text.encode_utf16().count();
            if units > field.limit() { panel = panel.child("Shorten this draft before saving."); }
            controls = controls.child(div().flex_1()).child(div().text_sm()
                .text_color(if units > field.limit() { cx.theme().primary } else { cx.theme().muted_foreground })
                .child(format!("{units} / {}", field.limit())));
            panel = panel.child(controls);
        }
        if !self.guidance.uncertain && self.selected_settings_category()!=Some("memory") {
            panel = panel.child(
                Button::new("ordinary.guidance.close")
                    .label("Back to Code")
                    .on_activate(
                        self.guidance.pending,
                        cx.listener(|this, _, w, cx| {
                            if this.guidance_allows_navigation(w, cx, false) {
                                this.section = Section::Code;
                                this.status = "Saved workspace".into();
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn guidance_privacy_covers_editor_and_memory_route_only_while_open() {
        assert!(guidance_private(true,true,false));
        assert!(guidance_private(true,false,true));
        assert!(!guidance_private(false,true,true));
        assert!(!guidance_private(true,false,false));
    }
    #[::core::prelude::v1::test]
    fn review_requires_exact_before_and_after() {
        let review = Some(("old".to_owned(), "new".to_owned()));
        assert!(guidance_review_matches(review.as_ref(), "old", "new"));
        assert!(!guidance_review_matches(review.as_ref(), "changed", "new"));
        assert!(!guidance_review_matches(review.as_ref(), "old", "newer"));
        assert!(!guidance_review_matches(None, "old", "new"));
    }
    #[::core::prelude::v1::test]
    fn rendered_guidance_actions_reject_changed_text_or_baseline() {
        assert!(guidance_snapshot_matches("old", "draft", "old", "draft"));
        assert!(!guidance_snapshot_matches("old", "draft", "other", "draft"));
        assert!(!guidance_snapshot_matches("old", "draft", "old", "newer"));
    }
    #[::core::prelude::v1::test]
    fn save_notice_distinguishes_newer_and_composing_text() {
        assert_eq!(guidance_save_message(Field::Project,"saved","saved",false),"Project instructions saved.");
        assert!(guidance_save_message(Field::Project,"saved","newer",false).contains("newer text"));
        assert!(guidance_save_message(Field::Workspace,"saved","saved",true).contains("newer text"));
    }
    #[::core::prelude::v1::test]
    fn late_guidance_read_never_replaces_changed_or_composing_text() {
        assert!(guidance_read_current(true, true, true, true, false));
        assert!(!guidance_read_current(false, true, true, true, false));
        assert!(!guidance_read_current(true, false, true, true, false));
        assert!(!guidance_read_current(true, true, false, true, false));
        assert!(!guidance_read_current(true, true, true, false, false));
        assert!(!guidance_read_current(true, true, true, true, true));
    }
}
