use super::*;

#[path = "ordinary_hook_diagnostics.rs"]
mod diagnostics;

fn heading(key: &str, label: impl Into<String>) -> Stateful<Div> {
    let label: String = label.into();
    div()
        .id(SharedString::from(format!("settings.customize.hooks.{key}")))
        .role(Role::Heading)
        .child(label)
}

fn summary(panel: Div, section: &str, hooks: &[ProjectHook]) -> Div {
    if hooks.is_empty() {
        return panel.child("No project hooks.");
    }
    hooks.iter().enumerate().fold(panel, |panel, (i, item)| {
        // Keep the stored and editable command exact. Surface control and
        // direction marks explicitly in the review so they cannot hide text.
        let mut command = String::new();
        for ch in item.command.chars() {
            if ch.is_control() || matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') {
                command.extend(ch.escape_unicode());
            } else {
                command.push(ch);
            }
        }
        let mut panel = panel;
        if command != item.command {
            panel = panel.child("This command contains hidden characters. The review shows them as Unicode escapes.");
        }
        panel.child(format!("{} · {} · {} s · {}", item.id, event_label(&item.event), item.timeout,
            if item.enabled { "Enabled" } else { "Disabled" }))
            .child(div().id(SharedString::from(format!("settings.customize.hooks.{section}.{i}")))
                .role(Role::Label).aria_value(command.clone()).child(command))
    })
}

struct Controls {
    busy: bool,
    revision: u64,
}
impl Controls {
    fn button(
        &self,
        key: &str,
        label: impl Into<String>,
        disabled: bool,
        action: HookAction,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let label: String = label.into();
        let revision = self.revision;
        Button::new(SharedString::from(format!("settings.customize.hooks.{key}")))
            .label(label)
            .on_activate(
                self.busy || disabled,
                cx.listener(move |this, _, w, cx| {
                    if this.customize.hook_revision != revision || this.busy() {
                        return;
                    }
                    // A queued invoke must not be applied to a different row or
                    // preset after a remove, replacement, refresh or new review.
                    this.customize.hook_revision = revision.wrapping_add(1);
                    this.hook_action(action, w, cx);
                }),
            )
    }

    fn prompt(&self, prompt: &Prompt, editor: &Editor, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let (question, label) = match prompt {
            Prompt::Discard => (
                "Discard your unsaved hook commands and preset name?".to_owned(),
                "Discard changes",
            ),
            Prompt::Replace(name, hooks) => (
                format!(
                    "Replace unsaved commands with {name} ({} hooks)? This only changes the draft.",
                    hooks.len()
                ),
                "Replace draft",
            ),
            Prompt::Delete(_) => {
                let name = editor.selected().map_or("", |p| p.name.as_str());
                (
                    format!(
                        "Delete the local preset “{name}”? Your project hooks and draft will stay as they are."
                    ),
                    "Delete preset",
                )
            }
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("settings.customize.hooks.confirmation")
                    .role(Role::Status)
                    .child(question),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.button("confirm", label, false, HookAction::Confirm, cx))
                    .child(self.button("cancel", "Keep editing", false, HookAction::Cancel, cx)),
            )
    }

    fn row(&self, i: usize, row: &Row, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let n = i + 1;
        let (enabled, toggle) = if row.enabled {
            ("Enabled", "Disable")
        } else {
            ("Disabled", "Enable")
        };
        let next_event = if row.event == BEFORE_PROMPT {
            "before finish"
        } else {
            "before prompt"
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(heading(
                &format!("row.{i}"),
                format!("Hook {n} · {} · {enabled}", event_label(&row.event)),
            ))
            .child("Name")
            .child(
                Input::new(&row.id.input)
                    .aria_label(format!("Hook {n} name"))
                    .disabled(self.busy),
            )
            .child("Shell command")
            .child(
                Input::new(&row.command.input)
                    .aria_label(format!("Hook {n} command"))
                    .disabled(self.busy),
            )
            .child("Timeout in seconds (1–30)")
            .child(
                Input::new(&row.timeout.input)
                    .aria_label(format!("Hook {n} timeout"))
                    .disabled(self.busy),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.button(
                        &format!("event.{i}"),
                    format!("Set hook {n} to {next_event}"),
                        false,
                        HookAction::ToggleEvent(i),
                        cx,
                    ))
                    .child(self.button(
                        &format!("enabled.{i}"),
                        format!("{toggle} hook {n}"),
                        false,
                        HookAction::ToggleEnabled(i),
                        cx,
                    ))
                    .child(self.button(
                        &format!("remove.{i}"),
                        format!("Remove hook {n}"),
                        false,
                        HookAction::Remove(i),
                        cx,
                    )),
            )
    }

    fn presets(&self, editor: &Editor, valid: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        use HookAction::*;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(heading("presets", "Reusable presets"));
        let Some(store) = editor.presets.as_ref() else {
            if !self.busy {
                panel = panel.child("Local presets are unavailable. Refresh to inspect them again.");
            }
            return panel;
        };
        let count = store.items().len();
        let modified = editor.name_changed(cx);
        let selected = editor.selected();
        let mut options = div().flex().flex_wrap().gap_1().child(self.button(
            "new",
            "New preset",
            modified || selected.is_none(),
            Select(None),
            cx,
        ));
        for (i, preset) in store.items().iter().enumerate() {
            options = options.child(self.button(
                &format!("preset.{i}"),
                &preset.name,
                modified || editor.preset_id.as_ref() == Some(&preset.id),
                Select(Some(i)),
                cx,
            ));
        }
        panel = panel
            .child(format!(
                "{count} of {MAX_PRESETS} local presets. Loading a preset replaces only the draft."
            ))
            .child(options);
        if let Some(preset) = selected {
            panel = panel
                .child(format!(
                    "Selected preset · {} · {} hooks",
                    preset.name,
                    preset.hooks.len()
                ))
                .child(self.button("load", "Load into draft", false, Load, cx));
        }
        panel = panel.child("Preset name").child(
            Input::new(&editor.preset_name.input)
                .aria_label("Hook preset name")
                .disabled(self.busy),
        );
        let blank = editor.preset_name.text(cx).trim().is_empty();
        let mut actions = div().flex().flex_wrap().gap_1().child(self.button(
            "create",
            "Save draft as new preset",
            !valid || blank || count >= MAX_PRESETS,
            Create,
            cx,
        ));
        if selected.is_some() {
            actions = actions
                .child(self.button("update", "Update preset from draft", !valid || blank, Update, cx))
                .child(self.button("delete", "Delete preset", modified, Delete, cx));
        }
        if modified {
            actions = actions.child(self.button("reset-name", "Revert preset name", false, ResetName, cx));
        }
        panel.child(actions)
    }

    fn draft(&self, editor: &Editor, cx: &mut Context<OrdinaryStartupView>) -> Div {
        use HookAction::*;
        let mut panel = div().flex().flex_col().gap_2()
            .child(editor.root.clone())
            .child("Hooks run as your user account outside the agent sandbox and tool approval flow. Commands can change files or send data. Keep credentials out of commands and review any scripts they call.")
            .child("Before prompt runs when you submit. Before finish runs when Muse tries to finish and can block completion. Cleanup can outlast the timeout, and failures may allow a turn to continue.")
            .child("Each new interactive Muse session needs your approval for enabled commands before launch. Restricted runs may be unavailable until you remove the hooks. Saving here never runs a command.")
            .child(heading("draft", format!("Project draft · {} of {MAX_HOOKS} hooks", editor.rows.len())));
        if let Some(prompt) = &editor.prompt {
            if let Prompt::Replace(_, items) = prompt {
                panel = summary(panel.child(heading("incoming", "Replacement draft")), "incoming", items);
            }
            return panel.child(self.prompt(prompt, editor, cx));
        }
        if editor.rows.is_empty() {
            panel = panel.child("Add a hook, load a preset or choose a recommended starter below.");
        }
        for (i, row) in editor.rows.iter().enumerate() {
            panel = panel.child(self.row(i, row, cx));
        }
        panel = panel.child(self.button("add", "Add hook", editor.rows.len() >= MAX_HOOKS, Add, cx));
        let draft = editor.validated(cx);
        if let Err(message) = &draft {
            panel = panel.child(
                div()
                    .id("settings.customize.hooks.error")
                    .role(Role::Status)
                    .child(message.clone()),
            );
        }
        if editor.owner.is_none() && !self.busy {
            panel = panel.child("Refresh the saved project hooks before reviewing another save.");
        }
        if let Ok(items) = &draft {
            if editor.owner.is_some() && !self.busy && (!items.is_empty() || !editor.saved.is_empty()) {
                let mut audit = div().id("settings.customize.hooks.diagnostics")
                    .role(Role::Group).aria_label("Hook troubleshooting")
                    .flex().flex_col().gap_1().min_w_0()
                    .child(heading("diagnostics.title", "Hook troubleshooting"))
                    .child("Compared by hook name with the last project inspection. This check reads configuration only.");
                for line in diagnostics::describe(&editor.saved, items) {
                    audit = audit.child(line);
                }
                panel = panel.child(audit.child(
                    "Missing a hook? Check its event, save the reviewed draft and review enabled commands when opening a new connection. These settings cannot confirm execution."
                ));
            }
        }
        if editor.changed(cx) {
            panel = summary(
                panel.child(heading("previous", "Last inspected project hooks")),
                "saved",
                &editor.saved,
            );
            if let Ok(items) = &draft {
                panel = summary(
                    panel.child(heading("proposed", "Review the replacement")),
                    "review",
                    items,
                );
                if items.is_empty() {
                    panel = panel.child("Saving will remove all hooks for this project.");
                }
                let reviewed = editor.reviewed.as_ref() == Some(items);
                if reviewed {
                    panel = panel
                        .child("You reviewed this draft. Editing it clears your approval.")
                        .child(self.button("undo-review", "Withdraw approval", false, Cancel, cx));
                } else {
                    panel = panel
                        .child(if items.iter().any(|hook| hook.enabled) {
                            "I reviewed these commands and approve their access as my user account."
                        } else {
                            "I reviewed this change and understand that no project hooks will be enabled."
                        })
                        .child(self.button(
                            "review",
                            "Approve this draft",
                            editor.owner.is_none(),
                            Review,
                            cx,
                        ));
                }
                panel = panel.child(self.button(
                    "save",
                    "Save reviewed hooks",
                    !reviewed || editor.owner.is_none(),
                    Save,
                    cx,
                ));
            }
        }
        panel = panel.child(self.presets(editor, draft.is_ok(), cx));
        if editor.dirty(cx) {
            panel = panel
                .child("Save or discard unsaved changes before leaving Hooks.")
                .child(self.button("discard", "Discard changes…", false, Discard, cx));
        }
        panel.child("Project hooks apply to future Code runs. This setting leaves native project, global and managed hook files alone.")
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view::customize) fn hook_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.customize;
        let buttons = Controls {
            busy: busy || state.pending,
            revision: state.hook_revision,
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading("title", "Project hooks"));
        let target = Target::current(self);
        if let Some(editor) = &state.hooks {
            if target.as_ref() != Some(&editor.target) {
                panel = panel.child("The selection changed. This draft belongs to another project or task.");
                return match &editor.prompt {
                    Some(Prompt::Discard) => panel.child(buttons.prompt(&Prompt::Discard, editor, cx)),
                    _ => panel.child(buttons.button(
                        "clear",
                        "Discard previous draft…",
                        false,
                        HookAction::Discard,
                        cx,
                    )),
                };
            }
        }
        if target.is_none() {
            return panel.child("Open a project to configure its hooks.");
        }
        let label = if state.hooks_dirty(cx) {
            "Refresh saved hooks and keep draft"
        } else if state.hooks.is_some() {
            "Refresh hooks and presets"
        } else {
            "Inspect project hooks"
        };
        panel = panel.child(buttons.button("inspect", label, false, HookAction::Inspect, cx));
        if !state.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("settings.customize.hooks.status")
                    .role(Role::Status)
                    .child(state.notice.clone()),
            );
        }
        if let Some(editor) = &state.hooks {
            panel = panel.child(buttons.draft(editor, cx));
        }
        panel
    }

    pub(in crate::ordinary_startup_view::customize) fn hook_starter(
        &self,
        entry: &'static Entry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(item) = starter(entry) else { return div() };
        let buttons = Controls {
            busy: busy || self.customize.pending,
            revision: self.customize.hook_revision,
        };
        let ready = self
            .customize
            .hooks
            .as_ref()
            .is_some_and(|editor| Target::current(self).as_ref() == Some(&editor.target));
        let mut panel = div().flex().flex_col().gap_1().child(format!(
            "{} · {} s · {}",
            event_label(&item.event),
            item.timeout,
            item.command
        ));
        if !ready {
            panel = panel.child("Inspect project hooks above to use this starter.");
        }
        panel.child(buttons.button(
            "starter",
            "Load starter into draft",
            !ready,
            HookAction::Starter(entry),
            cx,
        ))
    }
}
