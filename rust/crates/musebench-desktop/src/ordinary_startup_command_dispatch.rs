//! Only reviewed, named routes are reachable here. Command arguments are
//! draft content, search terms or closed choices, never executable strings.
use super::*;
use crate::ordinary_startup_view::reply_actions;
use musebench_platform::ordinary_profile::{SavedGuidanceField, SavedTranscriptSource};

fn join(prefix: &str, text: &str) -> String {
    match (prefix.is_empty(), text.is_empty()) {
        (true, _) => text.into(),
        (_, true) => prefix.into(),
        _ => format!("{prefix}\n{text}"),
    }
}

fn short_text(text: &str, limit: usize) -> bool {
    !text.chars().any(char::is_control) && text.encode_utf16().take(limit + 1).count() <= limit
}

impl OrdinaryStartupView {
    // Recheck open forms before saving and when a save finishes. A draft
    // typed in a second control must never be replaced by a delayed command.
    pub(super) fn command_destination_available(&mut self, id: &str, args: &str, cx: &mut Context<Self>) -> bool {
        if matches!(id, "new" | "side" | "fork" | "worktree") && self.navigation.reviewing_navigation() {
            self.command_notice("Finish the open project or chat form first.", cx);
            return false;
        }
        if id == "new" && !args.is_empty() {
            let existing = self.navigation.request.read(cx).value();
            if !existing.is_empty() && existing.as_ref() != args {
                self.command_notice("Finish the existing new-chat request before preparing another one.", cx);
                return false;
            }
        }
        if matches!(id, "resume" | "rename") && self.chat_library.is_open() {
            self.command_notice("Finish the open chat search or rename first.", cx);
            return false;
        }
        if !matches!(id, "settings" | "shortcuts" | "customize" | "plugins" | "mcp" | "hooks"
            | "skills" | "workflows" | "usage" | "logout" | "project" | "tasks" | "theme"
            | "pet" | "exit" | "copy" | "init" | "recap" | "feedback" | "resume" | "rename")
            && self.selected != self.saved.sidebar.active
        {
            self.command_notice("Open this saved chat before using that command.", cx);
            return false;
        }
        true
    }

    pub(in super::super::super) fn set_command_draft(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.composer.commands = Menu::default();
        self.composer.status.clear();
        self.composer.input.update(cx, |input, cx| {
            input.replace_all(text.to_owned(), w, cx);
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
            input.focus(w, cx);
            w.notify_text_selection_changed(input.presentation().focus_handle());
        });
        cx.notify();
    }

    pub(super) fn prepare_command(
        &mut self, id: &'static str, line: Line<'_>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.selected.clone() else { return };
        let Line { args, prefix, .. } = line;
        let mut text = prefix.to_owned();
        let mut mode = self.composer.mode.clone();
        let mut args = args;
        // While another chat is writing, allow only actions that stay in
        // this composer and do not mutate shared state.
        if self.busy() && !matches!(id, "plan" | "init" | "recap" | "feedback" | "status" | "pet" | "exit") {
            self.command_notice("Wait for the background chat to finish before using this command.", cx);
            return;
        }
        match id {
            "plan" => {
                if self.cli_target().is_none() {
                    self.command_notice("Plan mode requires an active Muse chat.", cx);
                    return;
                }
                mode = match args.as_str() {
                    "off" => "chat",
                    "" if mode == "plan" => "chat",
                    _ => "plan",
                }.into();
                if !matches!(args.as_str(), "" | "on" | "off") {
                    text = join(prefix, &args);
                }
            }
            "feedback" => {
                // Keep the preceding message in the composer. The report never
                // becomes a Pending command, saved draft or Muse request.
                match self.prepare_local_feedback(&args, w, cx) {
                    Ok(()) => {
                        self.set_command_draft(prefix, w, cx);
                        self.focus_local_feedback(w, cx);
                    }
                    Err(message) => self.command_notice(message, cx),
                }
                return;
            }
            "init" | "recap" => {
                let prompt = if id == "init" {
                    "Inspect this project and propose an AGENTS.md with its build/test commands and coding conventions. Preserve existing instructions."
                } else {
                    "Summarize this conversation. Preserve the objective, decisions, changes and remaining work. Do not change files."
                };
                text = join(prompt, &join(prefix, &args));
            }
            "new" => {
                args = join(prefix, &args);
                if !short_text(&args, 12_000) {
                    self.command_notice("New chat accepts a single line up to 12,000 UTF-16 units.", cx);
                    return;
                }
            }
            "resume" | "mention" if !short_text(&args, 200) => {
                self.command_notice("Use a single search term of up to 200 UTF-16 units.", cx);
                return;
            }
            "side" if !short_text(&args, 16_000) => {
                self.command_notice("Use a single line of up to 16,000 UTF-16 units for the side chat.", cx);
                return;
            }
            "rename" if !short_text(&args, 100) => {
                self.command_notice("Use a single line of up to 100 UTF-16 units for the new name.", cx);
                return;
            }
            "theme" => {
                args.make_ascii_lowercase();
                if catalog::theme(&args).is_none() || self.appearance.review.is_none() {
                    self.command_notice("Choose /theme system, /theme light or /theme dark when appearance settings are available.", cx);
                    return;
                }
            }
            "fast" | "reasoning" | "model" | "approval" if self.cli_target().is_none() => {
                self.command_notice("Open a Muse chat to review run options.", cx);
                return;
            }
            "fast" if matches!(args.as_str(), "on" | "off") => {}
            "reasoning" if matches!(args.as_str(), "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra") => {}
            "approval" if matches!(args.as_str(), "ask" | "auto" | "never") => {}
            "resume" | "mention" | "side" | "rename" => {}
            _ if !args.is_empty() => {
                self.command_notice(format!("Use /{id} on its own and choose an option in the panel. The draft is unchanged."), cx);
                return;
            }
            _ => {}
        }
        if text.encode_utf16().take(16_001).count() > 16_000 || text.contains('\0') {
            self.command_notice("The resulting draft exceeds 16,000 UTF-16 units or contains a null character. Shorten it and try again.", cx);
            return;
        }
        if !self.command_destination_available(id, &args, cx) { return; }
        self.set_command_draft(&text, w, cx);
        self.composer.mode = mode.clone();
        if id == "plan" {
            self.command_notice(if mode == "plan" { "Plan mode selected. Nothing was sent." }
                else { "Chat mode selected. Nothing was sent." }, cx);
            return;
        }
        if matches!(id, "init" | "recap") {
            self.command_notice("Draft prepared for review. Nothing was sent.", cx);
            return;
        }
        let command = Pending { owner, id, args, expected: text, mode };
        if !matches!(id, "status" | "connect" | "disconnect" | "stop" | "approve"
            | "copy" | "pet" | "exit" | "theme" | "tools" | "agents" | "voice")
            && self.composer.needs_review(w, cx)
        {
            self.composer.commands.pending = Some(command);
            self.command_notice("Save your draft before continuing or keep editing.", cx);
            return;
        }
        self.dispatch_command(command, w, cx);
    }

    pub(super) fn dispatch_command(&mut self, p: Pending, w: &mut Window, cx: &mut Context<Self>) {
        let Pending { owner, id, args, .. } = p;
        self.composer.status.clear();
        match id {
            "settings" => { self.settings_overview(w, cx); }
            "workflows" => { self.navigate_local_section(Section::Workflows, w, cx); }
            "customize" => { self.select_customize_tab("skills", w, cx); }
            "skills" | "mcp" | "plugins" | "hooks" => { self.select_customize_tab(id, w, cx); }
            "shortcuts" | "usage" | "logout" => {
                let category = match id { "usage" => "billing", "logout" => "account", _ => "shortcuts" };
                if !self.select_settings_category(category, w, cx) {
                    self.command_notice("This settings panel is unavailable. No account changes were made.", cx);
                }
            }
            "theme" => {
                if let Some(choice) = catalog::theme(&args) {
                    self.save_saved_appearance("theme", choice.id, w, cx);
                }
            }
            "goal" => self.edit_goal(None, w, cx),
            "context" => self.open_guidance(SavedGuidanceField::Project, w, cx),
            "memories" => self.open_guidance(SavedGuidanceField::Workspace, w, cx),
            "reasoning" | "model" | "approval" | "fast" => {
                self.open_run_options(None, w, cx);
                if !args.is_empty() || id == "fast" {
                    self.command_notice("Use chat run options to confirm your choice. No options were changed automatically.", cx);
                }
            }
            "side" | "fork" => self.review_linked_command((id == "side").then_some(args), w, cx),
            "rewind" | "checkpoints" => self.read_checkpoint(None, w, cx),
            "checks" => self.load_named_actions(None, w, cx),
            "review" => self.refresh_saved_source(w, cx),
            "worktree" => self.load_managed_worktrees(w, cx),
            "preview" => self.pick_document(w, cx),
            "tools" => self.open_workspace_tools(owner, w, cx),
            "agents" => self.load_tool_activity(owner, 0, None, cx),
            "export" => self.export_saved_chat(SavedTranscriptSource::VisibleChat, w, cx),
            "copy" => {
                let latest = self.messages.iter().rev().find(|row| row.role == "assistant")
                    .filter(|row| self.after.is_none() && !self.at_search_hit && !row.incomplete_response())
                    .map(|row| (row.id.clone(), row.response_revision().to_owned()));
                if let Some((id, revision)) = latest {
                    self.response_action(&id, &revision, reply_actions::Action::Copy, w, cx);
                } else {
                    self.command_notice("Show the latest messages and select a chat with a complete Muse reply to copy.", cx);
                }
            }
            "status" | "connect" | "disconnect" | "stop" | "approve" => {
                self.local_cli.show_connection();
                let runtime = self.local_cli.control_runtime(Some(&owner));
                let status = runtime["status"].as_str().unwrap_or("unavailable");
                let details = if runtime["needsAttention"] == true { "Review pending requests." }
                    else { "Use the connection controls to make changes." };
                self.command_notice(format!("Muse is {status}. {details}"), cx);
            }
            "new" => {
                if self.allow_native_navigation(w, cx) {
                    if !args.is_empty() {
                        self.navigation.request.update(cx, |field, cx| field.set_value(args, w, cx));
                    }
                    self.navigation.show_new_chat(w, cx);
                }
            }
            "resume" | "rename" => {
                let query = if id == "rename" {
                    self.saved.sidebar.known_tasks()
                        .find(|r| owner.task_id.as_ref() == Some(&r.id) && r.project_id == owner.project_id)
                        .map(|r| r.title.clone()).filter(|q| short_text(q, 200)).unwrap_or_default()
                } else { args.clone() };
                self.chat_library.query.update(cx, |field, cx| field.set_value(query, w, cx));
                if id == "rename" {
                    self.review_chat_rename(owner, args, w, cx);
                } else {
                    self.search_project_chats(w, cx);
                    self.chat_library.focus_search(w, cx);
                }
            }
            "mention" => self.composer.files.show_search(&args, w, cx),
            "sketch" => self.composer.media.show_attachments(),
            "voice" => self.show_draft_voice(w, cx),
            "project" => { self.navigate_local_section(Section::Projects, w, cx); }
            "tasks" => {self.open_project_overview(owner.project_id,w,cx);}
            "imports" => {self.navigate_local_section(Section::Imports,w,cx);}
            "home" => {self.navigate_local_section(Section::Home,w,cx);}
            "pet" => self.command_notice("Desktop companions are managed in Codex. MuseBench has no connected pet service.", cx),
            "exit" => {
                // Route through the same unsaved-work, shutdown and tray policy as the title bar.
                if self.request_native_window_close(w, cx) { w.remove_window(); }
                return;
            }
            _ => self.command_notice("This action is unavailable in the current chat. Nothing was sent.", cx),
        }
        cx.notify();
    }
}
