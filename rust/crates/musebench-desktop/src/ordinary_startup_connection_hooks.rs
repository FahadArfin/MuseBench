use super::*;
use musebench_platform::ordinary_profile::ReviewedSessionExtensions;

pub(super) struct HookReview {
    pub(super) grant: ReviewedSessionExtensions,
    stamp: Arc<()>,
    approved: bool,
}

impl HookReview {
    fn requires_extension_approval(&self) -> bool {
        !self.grant.items().is_empty() || !self.grant.server_descriptions().is_empty()
            || !self.grant.inventory_descriptions().is_empty()
    }

    pub(super) fn new(grant: ReviewedSessionExtensions) -> Self {
        Self { grant, stamp: Arc::new(()), approved: false }
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn reviewing_hook_commands(&self) -> bool {
        self.local_cli.live.hooks.is_some()
    }
    pub(in crate::ordinary_startup_view::local_cli) fn unapproved_connection_hooks(&self) -> bool {
        self.local_cli.live.extensions_blocked || self.local_cli.live.hooks.as_ref()
            .is_some_and(|h| (h.requires_extension_approval() && !h.approved)
                || (h.grant.needs_project_trust() && !h.grant.uses_project_instructions()))
    }
    pub(super) fn review_connection_hooks(&self, row: Div, disabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(review) = &self.local_cli.live.hooks else { return row };
        let stamp = review.stamp.clone();
        let owner = self.cli_target();
        let approved = review.approved;
        let mut commands = div().id("ordinary.saved.cli.hooks").role(Role::Group)
            .aria_label("Extensions for this connection").flex().flex_col().gap_2().w_full();
        if let Some((root, fingerprint, files)) = review.grant.project_instructions() {
            let enabled = review.grant.uses_project_instructions();
            let ticket = stamp.clone();
            let target = owner.clone();
            let names = files.iter().map(|(name, _)| image_tools::visible(name)).collect::<Vec<_>>().join("\n");
            commands = commands
                .child(if review.grant.needs_project_trust() {
                    "This project uses MCP settings. Connecting requires workspace trust and separate extension approval. Muse can load the reviewed project instructions and server configuration. Review them under Customize before continuing."
                } else {
                    "Workspace trust is optional. Turning it on lets Muse load previously reviewed instructions and skills for this connection. Their content may influence actions and be shared with the model."
                })
                .child(div().id("ordinary.saved.cli.instructions").role(Role::Group)
                    .aria_label("Saved project instruction review").max_h(px(180.)).overflow_scroll()
                    .child(format!("{}\n{} reviewed files · SHA-256 {fingerprint}\n{names}",
                        image_tools::visible(root), files.len())))
                .child(Button::new("ordinary.saved.cli.instructions.optin")
                    .label(if enabled { "Turn off workspace trust" } else { "Trust this workspace for this connection" })
                    .on_activate(disabled || target.is_none(), cx.listener(move |v, _, w, cx| {
                        let Some(owner) = target.as_ref() else { return };
                        if !w.is_visible() || !w.is_window_active() || v.closing || v.selected_chat_busy()
                            || v.section != Section::Code || v.cli_target().as_ref() != Some(owner)
                            || v.local_cli.review.as_ref() != Some(&(owner.clone(), Check::Connect)) { return; }
                        if let Some(current) = v.local_cli.live.hooks.as_mut().filter(|r|
                            Arc::ptr_eq(&r.stamp, &ticket) && r.grant.uses_project_instructions() == enabled) {
                            current.grant.use_project_instructions(!enabled);
                            current.stamp = Arc::new(());
                            cx.notify();
                        }
                    })));
        }
        if !review.requires_extension_approval() { return row.child(commands); }
        if !review.grant.inventory_descriptions().is_empty() {
            commands = commands
                .child("These installed plugins can contribute content and instructions to Muse. Any executable permissions are shown separately below.")
                .child(div().id("ordinary.saved.cli.inventory").role(Role::Group)
                    .aria_label("Reviewed plugin inventory").p_2().border_1().border_color(cx.theme().border)
                    .max_h(px(220.)).overflow_scroll().child(review.grant.inventory_descriptions().join("\n")));
        }
        if !review.grant.permission_descriptions().is_empty() {
            commands = commands
                .child("These plugin permissions can run programs as your Windows user. Review each definition in Customize. The selected CLI must still confirm every permission before this connection opens.")
                .child(div().id("ordinary.saved.cli.permissions").role(Role::Group)
                    .aria_label("Plugin permissions for this connection").p_2().border_1().border_color(cx.theme().border)
                    .max_h(px(240.)).overflow_scroll().child(review.grant.permission_descriptions().join("\n")));
        }
        if !review.grant.server_descriptions().is_empty() {
            commands = commands.child("These servers can exchange data with remote services or run programs as your Windows user. Review every address, executable and argument.");
            for (index, description) in review.grant.server_descriptions().iter().enumerate() {
                commands = commands.child(div().id(("ordinary.saved.cli.servers.review", index))
                    .role(Role::Group).aria_label("Reviewed MCP server")
                    .p_2().border_1().border_color(cx.theme().border).max_h(px(160.)).overflow_scroll()
                    .child(description.lines().map(image_tools::visible).collect::<Vec<_>>().join("\n")));
            }
        }
        if !review.grant.items().is_empty() {
            commands = commands.child("These saved commands can run as your Windows user. Review every command before allowing it on this connection.");
        }
        for (index, hook) in review.grant.items().iter().enumerate() {
            let event = if hook.event == "UserPromptSubmit" { "Before a prompt" } else { "When Muse stops" };
            let command = image_tools::visible(&hook.command);
            let heading = format!("{event} · {} seconds", hook.timeout);
            commands = commands.child(div().id(("ordinary.saved.cli.hooks.row", index))
                .role(Role::Group).aria_label(format!("{heading} · {command}"))
                .flex_none().flex().flex_col().p_2().border_1().border_color(cx.theme().border)
                .child(heading)
                .child(div().id(("ordinary.saved.cli.hooks.command", index))
                    .overflow_x_scroll().whitespace_nowrap().child(command)));
        }
        row.child(commands.child(Button::new("ordinary.saved.cli.hooks.consent")
            .label(if approved { "Withdraw extension approval" } else { "Allow these extensions for this connection" })
            .on_activate(disabled || owner.is_none(), cx.listener(move |view, _, w, cx| {
                let Some(owner) = owner.as_ref() else { return };
                if !w.is_visible() || !w.is_window_active() || view.closing || view.selected_chat_busy()
                    || view.section != Section::Code || view.cli_target().as_ref() != Some(owner)
                    || view.local_cli.review.as_ref() != Some(&(owner.clone(), Check::Connect)) { return; }
                if let Some(review) = view.local_cli.live.hooks.as_mut().filter(|r| Arc::ptr_eq(&r.stamp, &stamp)) {
                    review.approved = !approved;
                    review.stamp = Arc::new(());
                    cx.notify();
                }
            }))))
    }
}
