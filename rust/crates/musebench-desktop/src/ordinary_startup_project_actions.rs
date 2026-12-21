use super::*;
#[path="ordinary_startup_project_apps.rs"]
mod apps;
#[path = "ordinary_startup_action_history.rs"]
mod history;
use gpui_kit::component::{
    input::{Input, InputState, Textarea, TextareaState},

};
use musebench_platform::ordinary_profile::{
    ColdComposerError, ProjectActionCommands, ProjectActionInput, SavedProjectActions,
};

struct Editor {
    original: ProjectActionInput,
    name: Entity<InputState>,
    cwd: Entity<InputState>,
    timeout: Entity<InputState>,
    commands: [Entity<TextareaState>; 3],
}
const PLATFORMS: [(&str, &str); 3] = [
    ("win32", "Windows command"),
    ("darwin", "macOS command"),
    ("linux", "Linux command"),
];
impl Editor {
    fn new(
        definition: ProjectActionInput,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let mut field = |label: &'static str, value: String, max: usize| {
            let state = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(label)
                    .validate(move |v, _| v.encode_utf16().count() <= max)
            });
            state.update(cx, |s, cx| s.set_value(value, w, cx));
            state
        };
        let name = field("Action name", definition.name.clone(), 80);
        let cwd = field("Working folder", definition.cwd.clone(), 1000);
        let timeout = field(
            "Time limit in seconds",
            definition.timeout_seconds.to_string(),
            3,
        );
        let commands = PLATFORMS.map(|(platform, label)| {
            let state = cx.new(|cx| TextareaState::new(w, cx).placeholder(label));
            state.update(cx, |v, cx| {
                v.set_value(
                    definition
                        .commands
                        .get(platform)
                        .unwrap_or_default()
                        .to_string(),
                    w,
                    cx,
                )
            });
            state
        });
        name.read(cx).focus_handle(cx).focus(w, cx);
        Self {
            original: definition,
            name,
            cwd,
            timeout,
            commands,
        }
    }
    fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        [&self.name, &self.cwd, &self.timeout]
            .iter()
            .any(|s| s.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()))
            || self
                .commands
                .iter()
                .any(|s| s.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()))
    }
    fn dirty(&self, cx: &App) -> bool {
        self.name.read(cx).value().as_ref() != self.original.name
            || self.cwd.read(cx).value().as_ref() != self.original.cwd
            || self.timeout.read(cx).value().as_ref() != self.original.timeout_seconds.to_string()
            || self
                .commands
                .iter()
                .zip(PLATFORMS)
                .any(|(s, (platform, _))| {
                    s.read(cx).value().as_ref()
                        != self.original.commands.get(platform).unwrap_or_default()
                })
    }
    fn values(&self, cx: &App) -> Option<ProjectActionInput> {
        let mut out = self.original.clone();
        out.name = self.name.read(cx).value().to_string();
        out.cwd = self.cwd.read(cx).value().to_string();
        out.timeout_seconds = self.timeout.read(cx).value().parse().ok()?;
        for (state, (key, _)) in self.commands.iter().zip(PLATFORMS) {
            out.commands
                .set(key, state.read(cx).value().to_string())
                .ok()?;
        }
        Some(out)
    }
}
#[derive(Default)]
pub(super) struct ProjectActions {
    owner: Option<Selection>,
    generation: Option<String>,
    request: Option<Arc<()>>,
    review: Option<Arc<SavedProjectActions>>,
    apps: Option<apps::Picker>,
    editor: Option<Editor>,
    history: Option<history::ActionHistory>,
    pub(super) pending: bool,
}
impl OrdinaryStartupView {
    pub(super) fn action_edit_allows_navigation(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.project_actions.pending
            || self
                .project_actions
                .editor
                .as_ref()
                .is_some_and(|e| e.dirty(cx) || e.composing(w, cx))
        {
            self.section = Section::Code;
            self.status = if self.project_actions.pending {
                "Waiting for the project action."
            } else {
                "Save or cancel the edited project action first."
            }
            .into();
            cx.notify();
            return false;
        }
        self.project_actions = Default::default();
        true
    }
    pub(super) fn load_named_actions(
        &mut self,
        save: Option<ProjectActionInput>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.project_apps_private() {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref() && s.task_id.is_some())
        else {
            return;
        };
        let before = self.project_actions.review.clone();
        let writing = save.is_some();
        if !writing && self.project_actions.editor.as_ref().is_some_and(|e| e.dirty(cx) || e.composing(w, cx)) {
            self.status = "Save or cancel the edited project action first.".into();
            cx.notify();
            return;
        }
        if writing && (before.is_none() || self.project_actions.owner.as_ref() != Some(&owner)) {
            return;
        }
        self.project_actions.pending = true;
        self.project_actions.owner = Some(owner.clone());
        self.project_actions.history = None;
        let generation = self.saved.generation.clone();
        self.project_actions.generation = Some(generation.clone());
        let request = Arc::new(());
        self.project_actions.request = Some(request.clone());
        let profile = self.saved.profile.clone();
        let history_generation = generation.clone();
        let source = owner.clone();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let result = if let Some(change) = save {
                before.ok_or(ColdComposerError::Stale)
                    .and_then(|manifest| manifest.save(change, deadline))
            } else {
                SavedProjectActions::inspect(
                    profile.clone(),
                    &source.project_id,
                    source.task_id.as_deref(),
                    deadline,
                )
            };
            let history = history::ActionHistory::inspect(profile, source, history_generation);
            (result, history)
        });
        cx.spawn_in(w,async move|this,cx|{
            let (result, history)=job.await;
            let _=this.update(cx,|this,cx|{
                if !this.project_actions.request.as_ref().is_some_and(|current| Arc::ptr_eq(current, &request))
                    || this.project_actions.generation.as_ref() != Some(&generation)
                    || this.project_actions.owner.as_ref() != Some(&owner) { return; }
                this.project_actions.pending=false;
                if this.saved.generation != generation || this.selected.as_ref()!=Some(&owner) || this.saved.sidebar.active.as_ref()!=Some(&owner){
                    this.project_actions=Default::default();cx.notify();return;
                }
                this.project_actions.history = history.filter(|h| h.current(this));
                match result{
                    Ok(review)=>{
                        this.project_actions.review=Some(Arc::new(review));this.project_actions.editor=None;
                        if writing {this.status="Project action saved.".into();}
                    }
                    Err(e)=>{
                        if e!=ColdComposerError::Unsupported || !writing {this.project_actions.review=None;}
                        this.status=match e{ColdComposerError::Stale=>"Project actions or the selected folder changed. Refresh the list before saving.",
                            ColdComposerError::Unknown=>"The save outcome is uncertain. Refresh the list before editing.",
                            ColdComposerError::Unsupported if writing=>"Check the action name, relative folder, commands and time limit.",
                            _=>"Project actions are unavailable. Check the selected project's .musebench/actions.json."}.into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn edit_action(
        &mut self,
        definition: Option<ProjectActionInput>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.project_apps_private()
            || self.project_actions.review.is_none()
            || self.project_actions.owner != self.selected
        {
            return;
        }
        let definition = if let Some(row) = definition {
            row
        } else {
            let mut bytes = [0u8; 16];
            if getrandom::fill(&mut bytes).is_err() {
                return;
            }
            bytes[6] = (bytes[6] & 15) | 64;
            bytes[8] = (bytes[8] & 63) | 128;
            let n = u128::from_be_bytes(bytes);
            ProjectActionInput {
                id: format!(
                    "action-{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                    n >> 96,
                    (n >> 80) & 65535,
                    (n >> 64) & 65535,
                    (n >> 48) & 65535,
                    n & 0xffffffffffff
                ),
                name: String::new(),
                cwd: ".".into(),
                commands: ProjectActionCommands::default(),
                timeout_seconds: 120,
            }
        };
        self.project_actions.editor = Some(Editor::new(definition, w, cx));
        cx.notify();
    }
    pub(super) fn project_action_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut pane = div().flex().flex_col().gap_2();
        let state = &self.project_actions;
        // The folder launcher has its own saved-project review. Keep all named
        // action controls behind their original selected-chat and manifest gates.
        if state.editor.is_none() {
            pane = self.project_app_controls(busy, cx);
            if state.apps.is_some() {
                return pane;
            }
        }
        if self.selected.as_ref().is_none_or(|s| s.task_id.is_none())
            || self.selected != self.saved.sidebar.active
        {
            return pane;
        }
        let open = state.owner.is_some() && state.owner == self.selected;
        pane = pane.child(
            Button::new("ordinary.actions.open")
                .label(if open {
                    "Hide project actions"
                } else {
                    "Project actions"
                })
                .on_activate(
                    busy || state.editor.is_some(),
                    cx.listener(move |this, _, w, cx| {
                        if this.busy() || this.project_apps_private() {
                            return;
                        }
                        if open {
                            this.project_actions = Default::default();
                            cx.notify();
                        } else {
                            this.load_named_actions(None, w, cx);
                        }
                    }),
                ),
        );
        if !open {
            return pane;
        }
        if let Some(e) = &state.editor {
            pane = pane
                .child("Action name")
                .child(Input::new(&e.name).aria_label("Action name").disabled(busy))
                .child("Working folder")
                .child(
                    Input::new(&e.cwd)
                        .aria_label("Working folder")
                        .disabled(busy),
                )
                .child("Time limit in seconds")
                .child(
                    Input::new(&e.timeout)
                        .aria_label("Time limit in seconds")
                        .disabled(busy),
                );
            for (field, (_, label)) in e.commands.iter().zip(PLATFORMS) {
                pane = pane
                    .child(label)
                    .child(Textarea::new(field).aria_label(label).disabled(busy));
            }
            pane = pane.child("Saved to .musebench/actions.json").child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("ordinary.actions.cancel")
                            .label("Cancel editing")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| {
                                    this.project_actions.editor = None;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.actions.save")
                            .label("Save action")
                            .on_activate(
                                busy || state.review.is_none(),
                                cx.listener(|this, _, w, cx| {
                                    let Some(editor) = &this.project_actions.editor else {
                                        return;
                                    };
                                    if editor.composing(w, cx) {
                                        return;
                                    }
                                    if let Some(change) = editor.values(cx) {
                                        this.load_named_actions(Some(change), w, cx);
                                    } else {
                                        this.status =
                                            "Choose a time limit from 1 to 600 seconds.".into();
                                        cx.notify();
                                    }
                                }),
                            ),
                    ),
            );
            return self.action_history_controls(pane, busy, cx);
        }
        pane = pane.child(
            Button::new("ordinary.actions.refresh")
                .label("Refresh project actions")
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| this.load_named_actions(None, w, cx)),
                ),
        );
        let Some(review) = &state.review else {
            return self.action_history_controls(pane, busy, cx);
        };
        pane = pane.child(
            Button::new("ordinary.actions.add")
                .label("Add project action")
                .on_activate(
                    busy || review.actions().len() >= 50,
                    cx.listener(|this, _, w, cx| this.edit_action(None, w, cx)),
                ),
        );
        for action in review.actions() {
            let definition = action.definition.clone();
            let id = action.id.clone();
            let selected = review.clone();
            let mut row = div().flex().gap_2().child(
                Button::new(SharedString::from(format!("ordinary.actions.edit.{id}")))
                    .label(format!("Edit {}", action.name))
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            this.edit_action(Some(definition.clone()), w, cx)
                        }),
                    ),
            );
            if action.command.is_some() {
                row = row.child(
                    Button::new(SharedString::from(format!("ordinary.actions.run.{id}")))
                        .label(format!("Review {}", action.name))
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, w, cx| {
                                this.choose_named_check(selected.clone(), id.clone(), w, cx)
                            }),
                        ),
                );
            } else {
                row = row.child("No Windows command");
            }
            pane = pane.child(row);
        }
        self.action_history_controls(pane, busy, cx)
    }
}
