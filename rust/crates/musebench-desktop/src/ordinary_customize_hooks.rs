//! The visible draft and its review belong to one inspected project and task.
//! Neither opening this editor nor loading a template executes a command.
use super::*;
use musebench_platform::ordinary_profile::{
    HookPreset, ProjectHook, SavedHookPresets, validate_project_hooks,
};

#[path = "ordinary_customize_hook_jobs.rs"]
mod jobs;
#[path = "ordinary_customize_hook_view.rs"]
mod view;

const BEFORE_PROMPT: &str = "UserPromptSubmit";
const BEFORE_FINISH: &str = "Stop";
const MAX_HOOKS: usize = 6;
const MAX_PRESETS: usize = 20;

fn event_label(event: &str) -> &'static str {
    if event == BEFORE_PROMPT {
        "Before prompt"
    } else {
        "Before finish"
    }
}

// The native directory contains display metadata only. Keep its stable IDs,
// commands and defaults in sync with the two shared extension catalogs.
fn starter(entry: &Entry) -> Option<ProjectHook> {
    let (event, command) = match entry.id.as_str() {
        "hook:project-checks" => (BEFORE_FINISH, "npm.cmd test"),
        "hook:git-changes" => (BEFORE_FINISH, "git diff --stat"),
        "hook:prompt-context" => (BEFORE_PROMPT, "git status --short"),
        "hook:whitespace" => (BEFORE_FINISH, "git diff --check"),
        "hook:staged-check" => (BEFORE_FINISH, "git diff --cached --check"),
        "hook:changed-files" => (BEFORE_FINISH, "git diff --name-only"),
        "hook:change-size" => (BEFORE_FINISH, "git diff --numstat"),
        "hook:branch-context" => (BEFORE_PROMPT, "git branch --show-current"),
        "hook:last-commit" => (BEFORE_PROMPT, "git log -1 --oneline"),
        _ => return None,
    };
    Some(ProjectHook {
        id: entry.id.replace(':', "-"),
        event: event.into(),
        command: command.into(),
        timeout: 10,
        enabled: true,
    })
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    selection: Selection,
    root: Option<String>,
    generation: String,
}
impl Target {
    fn current(view: &OrdinaryStartupView) -> Option<Self> {
        if view.closing
            || view.section != Section::Appearance
            || !view.customize.hook_private()
            || view.selected != view.saved.sidebar.active
        {
            return None;
        }
        Some(Self {
            selection: view.selected.clone()?,
            root: view.saved.sidebar.active_project_root.clone(),
            generation: view.saved.generation.clone(),
        })
    }
}

struct Field {
    input: Entity<InputState>,
    _watch: Subscription,
}
impl Field {
    fn new(value: &str, limit: usize, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(move |s, _| s.encode_utf16().count() <= limit && !s.contains(['\0', '\n', '\r']))
        });
        input.update(cx, |v, cx| v.set_value(value.to_owned(), window, cx));
        let watch = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) && !this.customize.pending {
                if let Some(editor) = this.customize.hooks.as_mut() {
                    editor.invalidate();
                    this.customize.hook_revision = this.customize.hook_revision.wrapping_add(1);
                    this.customize.notice.clear();
                    cx.notify();
                }
            }
        });
        Self { input, _watch: watch }
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
}

struct Row {
    id: Field,
    command: Field,
    timeout: Field,
    event: String,
    enabled: bool,
}
impl Row {
    fn new(hook: &ProjectHook, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        Self {
            id: Field::new(&hook.id, 80, window, cx),
            command: Field::new(&hook.command, 1500, window, cx),
            timeout: Field::new(&hook.timeout.to_string(), 2, window, cx),
            event: hook.event.clone(),
            enabled: hook.enabled,
        }
    }

    fn draft(&self, cx: &App) -> ProjectHook {
        ProjectHook {
            id: self.id.text(cx),
            command: self.command.text(cx),
            timeout: self.timeout.text(cx).parse().unwrap_or(0),
            event: self.event.clone(),
            enabled: self.enabled,
        }
    }
}

enum Prompt {
    Discard,
    Replace(String, Vec<ProjectHook>),
    Delete(String),
}

pub(super) struct Editor {
    target: Target,
    root: String,
    owner: Option<SavedCustomize>,
    saved: Vec<ProjectHook>,
    rows: Vec<Row>,
    reviewed: Option<Vec<ProjectHook>>,
    presets: Option<SavedHookPresets>,
    preset_id: Option<String>,
    preset_name: Field,
    prompt: Option<Prompt>,
}

impl Editor {
    fn changed(&self, cx: &App) -> bool {
        self.rows
            .iter()
            .map(|row| row.draft(cx))
            .ne(self.saved.iter().cloned())
    }

    fn selected(&self) -> Option<&HookPreset> {
        let id = self.preset_id.as_ref()?;
        self.presets.as_ref()?.items().iter().find(|p| &p.id == id)
    }

    fn name_changed(&self, cx: &App) -> bool {
        self.preset_name.text(cx) != self.selected().map_or("", |p| p.name.as_str())
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.changed(cx) || self.name_changed(cx)
    }

    fn validated(&self, cx: &App) -> Result<Vec<ProjectHook>, String> {
        let draft: Vec<_> = self.rows.iter().map(|row| row.draft(cx)).collect();
        for (i, item) in draft.iter().enumerate() {
            let n = i + 1;
            if !item.id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                || !item
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err(format!(
                    "Hook {n} needs a name starting with a letter or digit. Use A–Z, a–z, 0–9, hyphens and underscores."
                ));
            }
            if draft[..i].iter().any(|p| p.id == item.id) {
                return Err(format!("Choose a unique name for hook {n}."));
            }
            if !(1..=30).contains(&item.timeout) {
                return Err(format!("Set hook {n} to a whole number of seconds from 1 to 30."));
            }
        }
        validate_project_hooks(draft)
            .map_err(|_| "Enter one nonempty line per command, up to 1,500 characters.".into())
    }

    fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.rows
            .iter()
            .flat_map(|r| [&r.id, &r.command, &r.timeout])
            .chain([&self.preset_name])
            .any(|f| {
                f.input
                    .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            })
    }

    fn invalidate(&mut self) {
        self.reviewed = None;
        self.prompt = None;
    }

    fn replace(&mut self, hooks: &[ProjectHook], w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        self.invalidate();
        self.rows = hooks.iter().map(|hook| Row::new(hook, w, cx)).collect();
    }

    fn select(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        self.invalidate();
        self.preset_id = id;
        let name = self.selected().map_or("", |p| p.name.as_str());
        self.preset_name = Field::new(name, 80, w, cx);
    }

    fn load(
        &mut self,
        name: String,
        hooks: Vec<ProjectHook>,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> String {
        self.invalidate();
        if self.changed(cx) {
            self.prompt = Some(Prompt::Replace(name, hooks));
            return "Confirm replacement of the unsaved commands in the draft.".into();
        }
        self.replace(&hooks, w, cx);
        format!("Loaded {name} into the draft. Project hooks are unchanged.")
    }
}

#[derive(Clone, Copy)]
enum HookAction {
    Inspect,
    Add,
    ToggleEvent(usize),
    ToggleEnabled(usize),
    Remove(usize),
    Starter(&'static Entry),
    Select(Option<usize>),
    ResetName,
    Load,
    Create,
    Update,
    Delete,
    Review,
    Save,
    Discard,
    Confirm,
    Cancel,
}

impl OrdinaryStartupView {
    fn hook_action(&mut self, action: HookAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.closing
            || self.section != Section::Appearance
            || !self.customize.hook_private()
        {
            return;
        }
        let target = Target::current(self);
        if matches!(action, HookAction::Inspect) {
            if let Some(target) = target {
                self.inspect_hooks(target, w, cx);
            }
            return;
        }
        let state = &mut self.customize;
        let Some(editor) = state.hooks.as_mut() else {
            return;
        };
        if target.as_ref() != Some(&editor.target) {
            // Never show or transfer a draft when the current project has changed.
            if matches!(action, HookAction::Discard) {
                editor.invalidate();
                editor.prompt = Some(Prompt::Discard);
            } else if matches!(action, HookAction::Confirm) && matches!(editor.prompt, Some(Prompt::Discard))
            {
                state.hooks = None;
                state.notice.clear();
            } else if matches!(action, HookAction::Cancel) {
                editor.invalidate();
            }
            cx.notify();
            return;
        }
        if editor.composing(w, cx) {
            editor.invalidate();
            state.notice = "Finish composing text before changing hooks.".into();
            cx.notify();
            return;
        }
        state.notice.clear();
        use HookAction::*;
        match action {
            Add if editor.rows.len() < MAX_HOOKS => {
                editor.invalidate();
                let id = (1..=MAX_HOOKS)
                    .map(|n| format!("hook-{n}"))
                    .find(|id| editor.rows.iter().all(|r| r.id.text(cx) != *id));
                let Some(id) = id else { return };
                editor.rows.push(Row::new(
                    &ProjectHook {
                        id,
                        event: BEFORE_PROMPT.into(),
                        command: String::new(),
                        timeout: 5,
                        enabled: true,
                    },
                    w,
                    cx,
                ));
            }
            ToggleEvent(i) | ToggleEnabled(i) | Remove(i) if i < editor.rows.len() => {
                editor.invalidate();
                if matches!(action, Remove(_)) {
                    editor.rows.remove(i);
                } else {
                    let row = &mut editor.rows[i];
                    if matches!(action, ToggleEnabled(_)) {
                        row.enabled = !row.enabled;
                    } else {
                        row.event = if row.event == BEFORE_PROMPT {
                            BEFORE_FINISH
                        } else {
                            BEFORE_PROMPT
                        }
                        .into();
                    }
                }
            }
            Starter(entry) => {
                if state.details.as_deref() != Some(entry.id.as_str()) {
                    return;
                }
                let Some(item) = starter(entry) else { return };
                state.notice = editor.load(entry.title.clone(), vec![item], w, cx);
                state.details = None;
            }
            Select(index) if !editor.name_changed(cx) => {
                let id = match index {
                    Some(i) => {
                        let Some(p) = editor.presets.as_ref().and_then(|s| s.items().get(i)) else {
                            return;
                        };
                        Some(p.id.clone())
                    }
                    None => None,
                };
                editor.select(id, w, cx);
            }
            ResetName => editor.select(editor.preset_id.clone(), w, cx),
            Load => {
                let Some(p) = editor.selected() else { return };
                state.notice = editor.load(p.name.clone(), p.hooks.clone(), w, cx);
            }
            Delete if !editor.name_changed(cx) => {
                let Some(p) = editor.selected() else { return };
                editor.prompt = Some(Prompt::Delete(p.id.clone()));
                editor.reviewed = None;
            }
            Create | Update => {
                self.write_hook_preset(action, w, cx);
                return;
            }
            Review if editor.owner.is_some() && editor.changed(cx) => {
                editor.invalidate();
                match editor.validated(cx) {
                    Ok(items) => editor.reviewed = Some(items),
                    Err(message) => state.notice = message,
                }
            }
            Save => {
                self.save_reviewed_hooks(w, cx);
                return;
            }
            Discard => {
                editor.invalidate();
                editor.prompt = Some(Prompt::Discard);
            }
            Confirm => match editor.prompt.take() {
                Some(Prompt::Discard) => {
                    editor.replace(&editor.saved.clone(), w, cx);
                    editor.select(None, w, cx);
                    state.notice = "Discarded unsaved changes.".into();
                }
                Some(Prompt::Replace(name, hooks)) => {
                    editor.replace(&hooks, w, cx);
                    state.notice = format!("Loaded {name} into the draft. Project hooks are unchanged.");
                }
                Some(Prompt::Delete(id)) if editor.preset_id.as_ref() == Some(&id) => {
                    self.write_hook_preset(Delete, w, cx);
                    return;
                }
                _ => return,
            },
            Cancel => editor.invalidate(),
            _ => return,
        }
        cx.notify();
    }
}
