use super::*;

#[path = "ordinary_mcp_filters.rs"]
mod filters;
use filters::{Lists, Query};

fn public_tools(row:&ServerRow)->Option<Lists> {
    let draft=row.details.as_ref()?;
    if !row.supported || name_of(draft)!=row.name || !displayable(draft) {return None;}
    Lists::read(row.options_json.as_deref())
}

fn config_state(row:&ServerRow)->&'static str {
    if !row.supported {"unsupported"}
    else if row.conflicted {"conflict"}
    else if !row.enabled {"disabled"}
    else if !row.approved {"unreviewed"}
    else {"reviewed"}
}

fn discovery_note(row:&ServerRow)->&'static str {
    match config_state(row) {
        "unsupported"=>"Tool filters are withheld because this configuration cannot be inspected safely.",
        "conflict"=>"Multiple settings use this name. Check the project and profile definitions before relying on either.",
        "disabled"=>"This profile entry is disabled. A matching tool name here only describes saved settings.",
        "unreviewed"=>"The enabled configuration still needs an access review. A listed name does not grant access.",
        _=>"This configuration is enabled and reviewed. In a connected Code session, use Read connected tool servers to check the server and sign-in status. That report does not list callable tools.",
    }
}

fn heading(id: &'static str, text: impl Into<String>) -> Stateful<Div> {
    let text: String = text.into();
    div().id(id).role(Role::Heading).child(text)
}

fn status(row: &ServerRow) -> String {
    if !row.supported {
        return format!(
            "{} · Unsupported configuration",
            if row.enabled { "Enabled" } else { "Disabled" }
        );
    }
    format!(
        "{} · {} · {} · {}",
        row.transport,
        if row.enabled { "Enabled" } else { "Disabled" },
        if row.required { "Required" } else { "Optional" },
        if row.conflicted {
            "Conflicting settings"
        } else if row.approved {
            "Reviewed"
        } else {
            "Needs review"
        }
    )
}

// The command and every argument remain separate. The complete text, including
// long paths and trailing arguments, is available in a scrollable review.
fn details(draft: &ServerDraft, cx: &App) -> Div {
    definition_details(draft, false, cx)
}

fn definition_details(draft: &ServerDraft, replacement: bool, cx: &App) -> Div {
    let mut panel = div().flex().flex_col().gap_1().min_w_0();
    let text = match draft {
        ServerDraft::Https { url, .. } => {
            panel = panel.child(recipes::sign_in_note(draft)).child("HTTPS endpoint");
            url.clone()
        }
        ServerDraft::Stdio { command, args, .. } => {
            panel = panel.child("Local stdio · executable and ordered arguments")
                .child("Arguments are shown as JSON strings. Quotes and escapes identify their exact boundaries.");
            let mut text = format!("Executable · {command}\nArguments · {}", args.len());
            for (i, arg) in args.iter().enumerate() {
                let Ok(value) = serde_json::to_string(arg) else {
                    return panel.child("Argument display unavailable.");
                };
                text.push_str(&format!("\n{} · {value}", i + 1));
            }
            text
        }
    };
    panel.child(
        div()
            .id(if replacement { "settings.customize.mcp.new-definition" } else { "settings.customize.mcp.configuration" })
            .role(Role::Group)
            .aria_label(if replacement { "Proposed MCP server configuration" } else { "Complete MCP server configuration" })
            .p_2()
            .border_1()
            .border_color(cx.theme().border)
            .max_h(px(300.))
            .overflow_scroll()
            .child(
                div()
                    .id(if replacement { "settings.customize.mcp.new-definition.text" } else { "settings.customize.mcp.configuration.text" })
                    .role(Role::Label)
                    .aria_value(text.clone())
                    .child(text),
            ),
    )
}

// Keep long JSON values (including absolute working folders) available
// in full in both the saved and proposed versions of an access review.
fn option_details(lines: &[String], proposed: bool) -> Stateful<Div> {
    let text = lines.join("\n");
    div()
        .id(if proposed { "settings.customize.mcp.next-options" } else { "settings.customize.mcp.current-options" })
        .role(Role::Group)
        .aria_label(if proposed { "Proposed MCP options" } else { "Saved MCP options" })
        .min_w_0()
        .max_h(px(240.))
        .overflow_scroll()
        .child(div()
            .id(if proposed { "settings.customize.mcp.next-options.text" } else { "settings.customize.mcp.current-options.text" })
            .role(Role::Label)
            .aria_value(text.clone())
            .child(text))
}

fn row_details(row: &ServerRow, cx: &App) -> Div {
    let mut panel = div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w_0()
        .child(heading(
            "settings.customize.mcp.selected",
            format!("Server · {}", row.name),
        ))
        .child(status(row))
        .child(discovery_note(row))
        .child(format!("Inspected configuration · SHA-256 {}", row.revision));
    if row.conflicted {
        panel = panel
            .child("This name conflicts with another configuration. Approval and enabling are unavailable.");
    }
    if !row.supported {
        panel = panel.child("Unsupported configurations can still block native Muse runs when disabled.");
    }
    if let Some(draft) = row
        .details
        .as_ref()
        .filter(|d| name_of(d) == row.name && displayable(d))
    {
        panel = panel.child(details(draft, cx));
        if let Some(lists)=public_tools(row) {
            panel=panel.child(lists.description());
        }
        if !row.options.is_empty() {
            panel = panel.child(option_details(&row.options, false))
                .child("These settings go to Muse CLI. Verify the tools offered after connection.");
        }
    } else {
        panel = panel.child("The exact configuration is unsupported or contains private fields. Its address and arguments are withheld. You cannot enable or approve it here.");
    }
    panel
}

// The official CLI accepts separate mcp/login-or-logout/server arguments.
// Display the command only for an exact validated, reviewed HTTPS entry and
// an identifier that cannot introduce shell syntax or another CLI argument.
fn oauth_cli_guidance(row: &ServerRow) -> Option<Stateful<Div>> {
    if !row.supported || row.conflicted || !row.approved {
        return None;
    }
    let draft = row.details.as_ref()?;
    if name_of(draft) != row.name || !displayable(draft) {
        return None;
    }
    let ServerDraft::Https { name, url } = draft.validated().ok()? else {
        return None;
    };
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_alphanumeric()
        || !bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-'))
    {
        return None;
    }
    // These are the exact public documentation recipe endpoints shipped by
    // Customize. A matching display name on another URL is not an exception.
    if matches!(url.as_str(), "https://developers.openai.com/mcp"
        | "https://docs.mcp.cloudflare.com/mcp" | "https://learn.microsoft.com/api/mcp")
    {
        return None;
    }
    let login = format!("muse mcp login \"{name}\"");
    let logout = format!("muse mcp logout \"{name}\"");
    Some(div().id("settings.customize.mcp.oauth").role(Role::Group)
        .aria_label(format!("Official CLI sign-in and sign-out for {name}"))
        .flex().flex_col().gap_1()
        .child(format!("OAuth for {name}"))
        .child("If the server supports OAuth, run the sign-in command yourself in the official Muse CLI, using the same profile and project context. Refresh and review this configuration if it changes.")
        .child(div().id("settings.customize.mcp.oauth.login").role(Role::Label)
            .aria_label("Sign-in command").aria_value(login.clone()).child(login))
        .child("Sign out removes the saved OAuth credentials for this named server from the official CLI.")
        .child(div().id("settings.customize.mcp.oauth.logout").role(Role::Label)
            .aria_label("Sign-out command").aria_value(logout.clone()).child(logout))
        .child("The displayed command text does not execute. Check the sign-in state using Read connected tool servers in a connected Code session.")
        .children((!row.enabled).then_some("This server is disabled. Review enabling it separately.")))
}

fn impact(local: bool) -> &'static str {
    if local {
        "A future Muse run may start this program with your user permissions. Check the executable, its source and every argument."
    } else {
        "A future Muse run may send data to this HTTPS endpoint. Check the host and the complete path."
    }
}

struct Controls<'a> {
    pane: &'a Pane,
    auth_uncertain: &'a std::collections::BTreeSet<String>,
    busy: bool,
}
impl Controls<'_> {
    fn button(
        &self,
        key: &str,
        text: impl Into<String>,
        blocked: bool,
        control: Control,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let stamp = self.pane.stamp.clone();
        let text: String = text.into();
        Button::new(SharedString::from(format!("settings.customize.mcp.{key}")))
            .label(text)
            .on_activate(
                self.busy || blocked,
                cx.listener(move |v, _, w, cx| {
                    v.server_control(&stamp, control, w, cx);
                }),
            )
    }

    fn recipe(&self, recipe: &recipes::Recipe, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0()
            .child(heading("settings.customize.mcp.recipe", format!("Recommended server · {}", recipe.title)))
            .child(format!("Profile name · {}", recipe.name));
        if let Ok(draft) = recipe.draft() {
            panel = panel.child(details(&draft, cx));
            if let Some(review) = &self.pane.review {
                if let Some(row) = review.rows.iter().find(|row| row.name.eq_ignore_ascii_case(recipe.name)) {
                    panel = panel.child(if editable(row) && row.details.as_ref() == Some(&draft) {
                        "This endpoint is already configured under this name. Inspect the saved settings and access review."
                    } else {
                        "An existing entry uses this name. Check its address and access before deciding what to do."
                    }).child(self.button("recipe-existing", "Inspect existing server", false, Control::InspectRecipeConflict, cx));
                } else if review.can_add {
                    panel = panel
                        .child("This recommendation uses a fixed HTTPS address. It does not need any credentials in settings.")
                        .child(self.button("recipe-review", "Review profile change", false, Control::Propose(Edit::Add), cx));
                } else {
                    panel = panel.child("The current profile cannot accept another server.");
                }
            } else {
                panel = panel.child(self.button("recipe-refresh", "Inspect profile again", false, Control::Refresh, cx));
            }
        } else {
            panel = panel.child("This recommendation is unavailable for local setup.");
        }
        panel.child(self.button("recipe-cancel", "Cancel setup", false, Control::Discard, cx))
    }

    fn draft(&self, form: &Form, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let local = form.args.is_some();
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        if let Some(row) = form.editing.as_ref().filter(|_| !form.replacing) {
            panel = panel
                .child(heading("settings.customize.mcp.edit", format!("Edit options · {}", row.name)))
                .child(status(row))
                .child("The server address and arguments stay unchanged. Removing an option restores its default. Use {} to clear all optional settings.")
                .child(if form.required {
                    "Required · An unavailable server may prevent Muse from starting."
                } else {
                    "Optional · Muse can start even if the server is unavailable."
                })
                .child(self.button("required", if form.required { "Make optional" } else { "Make required" },
                    false, Control::ToggleRequired, cx));
        } else {
            if let Some(row) = &form.editing {
                panel = panel
                    .child(heading("settings.customize.mcp.edit-definition", format!("Edit connection · {}", row.name)))
                    .child(status(row))
                    .child("Saving removes the previous approval and disables this server. Its name, transport and options stay unchanged.");
            } else {
                panel = panel
                    .child(heading("settings.customize.mcp.new", if local { "Add a local stdio server" } else { "Add an HTTPS server" }))
                    .child("Server name · 1–64 ASCII letters, digits, hyphens or underscores")
                    .child(Input::new(&form.name).aria_label("Server name").disabled(self.busy));
            }
            panel = panel
                .child(if local { "Executable · program name or absolute local path" } else { "HTTPS endpoint · URLs with credentials, queries or fragments are blocked" })
                .child(Input::new(&form.address).aria_label(if local { "Server executable" } else { "MCP endpoint" }).disabled(self.busy));
        }
        if let Some(args) = form.args.as_ref().filter(|_| form.editing.is_none() || form.replacing) {
            panel = panel
                .child("Arguments · JSON array of up to 80 strings, each up to 4,096 characters")
                .child(
                    Textarea::new(args)
                        .aria_label("Server arguments")
                        .disabled(self.busy),
                );
        }
        panel = panel.child("Use the publisher’s instructions. Do not enter API keys, passwords, tokens or variable substitutions.");
        if !form.replacing {
            panel=panel
                .child("Optional JSON settings · enabled_tools and disabled_tools accept lists of tool names. startup_timeout_sec allows up to 300 seconds and tool_timeout_sec up to 3,600 seconds.")
                .child(Textarea::new(&form.options).aria_label("MCP server options as JSON").disabled(self.busy));
            if local {
                if let Some(field) = &form.folder {
                    let available = self.pane.review.as_ref().is_some_and(ServerReview::has_project_folder);
                    let inactive = self.pane.selected().is_none();
                    let empty = field.read(cx).value().is_empty();
                    panel = panel
                        .child(heading("settings.customize.mcp.folder", "Working folder"))
                        .child("Changing or removing the working folder clears approval and disables the server until you review it again.");
                    if available {
                        panel = panel
                            .child("Leave this field empty for the selected project or enter an existing subfolder. Apply it to update the JSON draft.")
                            .child(Input::new(field).aria_label("Subfolder relative to selected project")
                                .disabled(self.busy || inactive))
                            .child(self.button("apply-folder", if empty { "Use project folder" } else { "Use project subfolder" },
                                inactive, Control::WorkingFolder(true), cx));
                    } else {
                        panel = panel.child("Select a supported local project to set a fixed working folder.");
                    }
                    panel = panel.child(self.button("clear-folder", "Restore default folder in draft",
                        inactive || !empty, Control::WorkingFolder(false), cx));
                }
                panel=panel.child("Local framing options · auto, line_delimited_json or content_length")
                    .child(r#"For cwd, use the selected project or a folder inside it, such as "C:\\Projects\\Sample\\tools". A profile server with a fixed folder can block connections in other projects."#)
                    .child("The env object accepts NO_COLOR or DO_NOT_TRACK set to 1, FORCE_COLOR set to 0, TERM set to dumb and UTF-8 locale settings. Use string values.");
            } else {
                panel=panel.child("The headers object accepts Accept-Language such as en-US, Cache-Control set to no-store or no-cache and Pragma set to no-cache.");
            }
        }
        if self.pane.review.is_none() {
            panel = panel.child(self.button(
                "refresh-draft",
                "Refresh and keep draft",
                false,
                Control::Refresh,
                cx,
            ));
        } else if form.editing.is_some() && self.pane.selected().is_none() {
            panel = panel.child("This server changed. Discard the draft and inspect the current settings.");
        } else if form.editing.is_none() && !self.pane.can_add() {
            panel = panel.child("Adding a server is unavailable for the current profile settings.");
        }
        let propose = if form.editing.is_some() {
            self.button("review-edit", "Review changes", self.pane.selected().is_none(),
                Control::Propose(if form.replacing { Edit::ReplaceDefinition } else { Edit::UpdateOptions }), cx)
        } else {
            self.button("review-add", "Review new server", !self.pane.can_add(),
                Control::Propose(Edit::Add), cx)
        };
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(propose)
                .child(self.button("discard", "Discard server draft", false, Control::Discard, cx)),
        )
    }

    fn proposal(&self, action: &ServerAction, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().min_w_0().gap_2().child(heading(
            "settings.customize.mcp.review",
            "Review this profile change",
        ));
        let (effect, confirm) = match action {
            ServerAction::Save(draft) | ServerAction::SaveWithOptions(draft,_) => {
                panel = panel
                    .child(format!("Server · {}", name_of(draft)))
                    .child(details(draft, cx))
                    .child(impact(matches!(draft, ServerDraft::Stdio { .. })));
                if let ServerAction::SaveWithOptions(_,raw)=action {
                    let Ok(lines)=draft.review_options(raw) else {return panel.child("Review the options again.");};
                    if !lines.is_empty() { panel = panel.child(option_details(&lines, true)); }
                    panel=panel.child("Verify the tools offered by Muse CLI after connection.");
                }
                (
                    "Add this server to the CLI profile as optional, enabled and approved.",
                    "Add, enable and approve server",
                )
            }
            _ => {
                let Some(row) = self.pane.selected() else {
                    return panel.child("Inspect this server again.");
                };
                panel = panel.child(row_details(row, cx));
                if matches!(action, ServerAction::Enable(_) | ServerAction::Approve(_)) {
                    panel = panel.child(impact(matches!(row.details, Some(ServerDraft::Stdio { .. }))));
                }
                match action {
                    ServerAction::ReplaceDefinition { draft, .. } => {
                        let local = matches!(draft, ServerDraft::Stdio { .. });
                        panel = panel
                            .child(heading("settings.customize.mcp.proposed", "Proposed connection"))
                            .child(definition_details(draft, true, cx))
                            .child("The name, transport, required setting and options above stay unchanged.")
                            .child(impact(local));
                        if !local {
                            panel = panel.child("Provider credentials stay with the official Muse CLI. Check the destination and its sign-in requirements before enabling.");
                        }
                        ("Remove the previous approval and save this server disabled. Review the new connection separately before enabling it.",
                         "Save disabled and clear approval")
                    }
                    ServerAction::UpdateOptions { options, required, .. } => {
                        let Some(draft) = &row.details else { return panel.child("Inspect this server again."); };
                        let Ok(lines) = draft.review_options(options) else { return panel.child("Review the options again."); };
                        panel = panel
                            .child(heading("settings.customize.mcp.replacement", "Replacement settings"))
                            .child(if *required {
                                "Required · An unavailable server may prevent Muse from starting."
                            } else { "Optional" });
                        panel = if lines.is_empty() { panel.child("No custom options. Use CLI defaults.") }
                            else { panel.child(option_details(&lines, true)) };
                        panel = panel.child(impact(matches!(draft, ServerDraft::Stdio { .. })));
                        let Ok(changed) = row.working_folder_changes(options) else {
                            return panel.child("Inspect the working folder again.");
                        };
                        if changed {
                            ("This changes where the server starts. Clear its approval and save it disabled. Review the new configuration separately before enabling.",
                             "Save disabled and clear approval")
                        } else if row.enabled {
                            ("Keep this server enabled and approve the edited configuration.", "Save and approve settings")
                        } else {
                            ("Keep this server disabled and approve the edited configuration.", "Save, approve and keep disabled")
                        }
                    }
                    ServerAction::Approve(_) if row.enabled => (
                        "Approve this exact configuration for future Muse runs. Keep the enabled setting.",
                        "Approve and keep enabled",
                    ),
                    ServerAction::Approve(_) => (
                        "Approve this exact configuration. The server will remain disabled.",
                        "Approve and keep disabled",
                    ),
                    ServerAction::Enable(_) => (
                        "Enable and approve this exact configuration for future Muse runs.",
                        "Enable and approve server",
                    ),
                    ServerAction::Disable(_) => (
                        "Disable this profile entry for future runs. Running processes will be left alone.",
                        "Disable server",
                    ),
                    ServerAction::Remove(_) => (
                        "Remove this profile entry. This leaves provider credentials, running processes and project declarations alone.",
                        "Remove server from profile",
                    ),
                    ServerAction::Save(_) | ServerAction::SaveWithOptions(..) => unreachable!(),
                }
            }
        };
        panel
            .child(effect)
            .child("This changes local settings only. No server is started or contacted here.")
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.button("commit", confirm, false, Control::Commit, cx))
                    .child(self.button(
                        "back",
                        if self.pane.form.is_some() {
                            "Edit server"
                        } else {
                            "Cancel change"
                        },
                        false,
                        Control::Back,
                        cx,
                    )),
            )
    }

    fn inventory(&self, review: &ServerReview, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().min_w_0().gap_2();
        if review.can_add {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.button(
                        "https",
                        "Add HTTPS server",
                        false,
                        Control::New { local: false },
                        cx,
                    ))
                    .child(self.button(
                        "stdio",
                        "Add local stdio server",
                        false,
                        Control::New { local: true },
                        cx,
                    )),
            );
        } else {
            panel = panel.child("The inspected settings do not allow adding another server here.");
        }
        if review.withheld > 0 {
            panel = panel.child(format!("{} entries withheld from this list.", review.withheld));
        }
        let count = review.rows.len();
        let offset = self.pane.offset;
        if count == 0 {
            return panel.child(if review.withheld == 0 {
                "No servers configured in this profile."
            } else {
                "No entries available for inspection."
            });
        }
        panel = panel.child(format!(
            "Servers {}–{} of {count}",
            offset + 1,
            (offset + PAGE).min(count)
        ));
        for (index, row) in review.rows.iter().enumerate().skip(offset).take(PAGE) {
            let selected = self.pane.selected == Some(index);
            let mut card = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_1()
                .p_2()
                .border_1()
                .border_color(cx.theme().border)
                .child(self.button(
                    &format!("item.{index}"),
                    format!(
                        "{} {}",
                        if selected { "Close details for" } else { "Inspect" },
                        row.name
                    ),
                    false,
                    Control::Inspect(index),
                    cx,
                ));
            if selected {
                let mut actions = div().flex().flex_wrap().gap_1();
                if editable(row) {
                    let label = if matches!(row.details, Some(ServerDraft::Stdio { .. })) {
                        "Edit executable and arguments"
                    } else { "Edit endpoint" };
                    actions = actions.child(self.button("edit-definition", format!("{label} · {}", row.name),
                        false, Control::EditDefinition, cx));
                    actions = actions.child(self.button("edit-options", format!("Edit options · {}", row.name),
                        false, Control::EditOptions, cx));
                }
                for (key, label, op) in [
                    ("approve", "Review access", Edit::Approve),
                    ("enable", "Review enabling", Edit::Enable),
                    ("disable", "Review disabling", Edit::Disable),
                    ("remove", "Review removal", Edit::Remove),
                ] {
                    if self.pane.proposal(op, cx).is_ok() {
                        actions = actions.child(self.button(
                            key,
                            format!("{label} · {}", row.name),
                            false,
                            Control::Propose(op),
                            cx,
                        ));
                    }
                }
                if cfg!(feature = "standalone") {
                    if self.auth_uncertain.contains(&row.name) {
                        actions = actions.child("OAuth outcome unconfirmed. Check the official CLI before reopening this workspace.");
                    } else if Instant::now() >= review.auth_expires_at() {
                        if auth::admitted(row, true) || auth::admitted(row, false) {
                            actions = actions.child("OAuth review expired. Refresh before signing in or out.");
                        }
                    } else {
                        for (login, key, label) in [
                            (true, "oauth-login", "Review CLI sign-in"),
                            (false, "oauth-logout", "Review CLI sign-out"),
                        ] {
                            if auth::admitted(row, login) {
                                actions = actions.child(self.button(key, format!("{label} · {}", row.name),
                                    false, Control::AuthReview(login), cx));
                            }
                        }
                    }
                }
                card = card.child(row_details(row, cx))
                    .children(oauth_cli_guidance(row))
                    .child(actions);
            } else {
                card = card.child(status(row));
            }
            panel = panel.child(card);
        }
        if count > PAGE {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.button(
                        "previous",
                        "Previous servers",
                        offset == 0,
                        Control::Page(offset.saturating_sub(PAGE)),
                        cx,
                    ))
                    .child(self.button(
                        "more",
                        "More servers",
                        offset + PAGE >= count,
                        Control::Page(offset + PAGE),
                        cx,
                    )),
            );
        }
        panel
    }
}

impl OrdinaryStartupView {
    fn server_search_matches(&self, review: &ServerReview, needle: &str, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize;
        let filter=Query::parse(needle);
        let matches = review.rows.iter().enumerate().filter_map(|(index,row)| {
            let detail=match filter {
                Query::State(value) if value==config_state(row)=>String::new(),
                Query::State(_)=>return None,
                Query::Tools(..)=>filter.tools(public_tools(row))?,
                Query::General=>{
                    let endpoint = match row.details.as_ref().filter(|d| name_of(d) == row.name && displayable(d)) {
                        Some(ServerDraft::Https { url, .. }) => url.as_str(),
                        Some(ServerDraft::Stdio { command, .. }) => command.as_str(),
                        None => "",
                    };
                    if !installed_match(needle, &[&row.name, &status(row), endpoint]) {return None;}
                    String::new()
                }
            };
            Some((index,row,detail))
        }).collect::<Vec<_>>();
        let count = matches.len();
        let requested_offset = state.server_match_offset;
        let offset = requested_offset.min(count.saturating_sub(1) / PAGE * PAGE);
        let mut panel = div().flex().flex_col().gap_2().min_w_0()
            .child(match filter {
                Query::General=>"Matches names, status and visible endpoints or executables.",
                Query::State(_)=>"Each server appears under its first applicable state: unsupported, conflict, disabled, unreviewed or reviewed.",
                Query::Tools(..)=>"Matches names in visible enabled_tools or disabled_tools only. Open a match to see the full lists.",
            });
        if review.withheld > 0 {
            panel = panel.child(format!("{} withheld entries excluded from search.", review.withheld));
        }
        if count == 0 {
            panel = panel.child(if matches!(filter, Query::Tools(..)) {
                "No visible configuration lists a matching tool. A connected server may still offer it."
            } else {"No configured servers match this search."});
        } else {
            panel = panel.child(format!("Servers {}–{} of {count} matches", offset + 1, (offset + PAGE).min(count)));
        }
        for (index, row, detail) in matches.into_iter().skip(offset).take(PAGE) {
            let stamp = state.servers.stamp.clone();
            let query = needle.to_owned();
            panel = panel.child(Button::new(("settings.customize.mcp.match", index))
                .label(format!("Inspect {} · {}", row.name, status(row)))
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if v.customize.installed_query.read(cx).value().trim().to_lowercase() != query
                        || v.customize.server_match_offset != requested_offset { return; }
                    v.server_control(&stamp, Control::OpenMatch(index), w, cx);
                })));
            if !detail.is_empty() {panel=panel.child(detail);}
        }
        if count > PAGE {
            for (key, label, next, blocked) in [
                ("previous", "Previous matches", offset.saturating_sub(PAGE), offset == 0),
                ("next", "More matches", offset + PAGE, offset + PAGE >= count),
            ] {
                let stamp = state.servers.stamp.clone();
                let query = needle.to_owned();
                panel = panel.child(Button::new(SharedString::from(format!("settings.customize.mcp.search.{key}")))
                    .label(label).on_activate(busy || blocked, cx.listener(move |v, _, _, cx| {
                        if v.busy() || Binding::current(v).is_none()
                            || !Arc::ptr_eq(&stamp, &v.customize.servers.stamp)
                            || v.customize.installed_query.read(cx).value().trim().to_lowercase() != query { return; }
                        v.customize.server_match_offset = next;
                        cx.notify();
                    })));
            }
        }
        panel.child(Button::new("settings.customize.mcp.clear-search").label("Show all configured servers")
            .on_activate(busy, cx.listener(|v, _, w, cx| {
                if v.busy() || Binding::current(v).is_none() { return; }
                v.customize.installed_query.update(cx, |field, cx| {
                    if field.marked_text_range(w, cx).is_none() { field.set_value("", w, cx); }
                });
                cx.notify();
            })))
    }

    pub(in crate::ordinary_startup_view::customize) fn server_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.customize;
        let pane = &state.servers;
        let controls = Controls {
            pane,
            auth_uncertain: &state.mcp_auth_uncertain,
            busy: busy || state.pending || state.confirm,
        };
        let mut panel = div().flex().flex_col().gap_2().min_w_0()
            .child(heading("settings.customize.mcp.title", "CLI profile MCP servers"))
            .child("Profile settings apply across projects. Reviewed means the configuration was approved. Connectivity and sign-in have not been checked.");
        if !state.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("settings.customize.mcp.status")
                    .role(Role::Status)
                    .child(state.notice.clone()),
            );
        }
        if let Some(running) = self.configured_mcp_auth_running(cx) {
            return panel.child(running);
        }
        if state.pending || pane.binding.is_none() {
            return panel;
        }
        if pane.auth.is_some() {
            return panel.child(self.configured_mcp_auth_review(controls.busy, cx));
        }
        if Binding::current(self) != pane.binding {
            panel = panel.child("The selection changed. Inspect the current profile again.");
            if pane.form.is_some() || pane.request.is_some() || pane.recipe.is_some() {
                panel = panel.child(controls.button(
                    "drop-stale",
                    "Discard previous server change",
                    false,
                    Control::Discard,
                    cx,
                ));
            }
            return panel;
        }
        if let Some(request) = &pane.request {
            return panel.child(controls.proposal(request, cx));
        }
        if let Some(recipe) = pane.recipe {
            return panel.child(controls.recipe(recipe, cx));
        }
        if let Some(form) = &pane.form {
            return panel.child(controls.draft(form, cx));
        }
        if let Some(review) = &pane.review {
            if !review.rows.is_empty() {
                panel = panel.child("Search saved settings with tool:read, enabled-tool:read or disabled-tool:read. Use state: followed by unsupported, conflict, disabled, unreviewed or reviewed. These filters do not contact servers or change access.")
                    .child(Input::new(&state.installed_query)
                    .aria_label("Search configured MCP servers").disabled(controls.busy));
                let needle = state.installed_query.read(cx).value().trim().to_lowercase();
                if !needle.is_empty() {
                    return panel.child(self.server_search_matches(review, &needle, controls.busy, cx));
                }
            }
            return panel.child(controls.inventory(review, cx));
        }

        // A public inventory can survive a failed review read. It is never
        // sufficient evidence for any profile mutation.
        if let Some(rows) = state
            .owner
            .as_ref()
            .and_then(|(_, owner)| owner.configured_servers.as_ref())
        {
            panel = panel.child("Read-only inventory · access reviews unavailable");
            for row in rows {
                panel = panel.child(format!(
                    "{} · {} · {}",
                    row.name,
                    row.transport,
                    if row.enabled { "Enabled" } else { "Disabled" }
                ));
                if row.origin.is_some() {
                    panel = panel.child("Endpoint withheld until the settings can be reviewed.");
                }
            }
        }
        panel
    }
}
