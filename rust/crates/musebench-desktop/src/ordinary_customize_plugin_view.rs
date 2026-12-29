use super::*;
use gpui_kit::{assets::IconName, component::Icon};

fn heading(id: &'static str, text: impl Into<String>) -> Stateful<Div> {
    let text: String = text.into();
    div().id(id).role(Role::Heading).child(text)
}

fn package_icon(cx: &App) -> Div {
    div().size(px(36.)).flex_none().rounded_lg().bg(cx.theme().muted)
        .flex().items_center().justify_center()
        .child(Icon::new(IconName::Puzzle).size(px(20.))
            .text_color(cx.theme().muted_foreground))
}

fn kind(row: &PluginCapabilityRow) -> &'static str {
    match row.kind {
        "mcp_server" => "MCP server",
        "hook" => "Hook",
        _ => "Capability",
    }
}

fn decision_state(row: &PluginCapabilityRow) -> String {
    let native = if row.definition_hash.is_none() {
        "No saved CLI decision"
    } else if row.enabled {
        "Enabled in CLI settings"
    } else {
        "Disabled in CLI settings"
    };
    let app = if !row.grant_present {
        "No app grant"
    } else if row.grant_matches {
        "Saved fingerprints match"
    } else {
        "Grant does not match the saved state"
    };
    format!("{native} · {app}")
}

fn evidence(row: &PluginCapabilityRow, revision: &str, cx: &App) -> Div {
    let mut panel = div().flex().flex_col().gap_1().min_w_0()
        .child(heading("settings.customize.plugins.identity", format!("{} · {}", kind(row), row.capability_id)))
        .child(format!("Plugin · {}", row.plugin_id))
        .child(format!("Package source · {}", row.origin))
        .child(format!("Capability ID · {}", row.stable_id))
        .child(decision_state(row))
        .child(if !row.installed {
            "No matching installed package was found."
        } else if row.plugin_enabled {
            "The installed plugin is marked enabled."
        } else {
            "The installed plugin is marked disabled."
        });
    if row.definition_hash.is_none() {
        panel = panel.child("An app grant remains without a corresponding CLI decision.");
    }
    if row.grant_present {
        panel = panel.child(if row.grant_path_matches {
            "The grant points to the current CLI settings file."
        } else {
            "The grant’s settings path differs from this profile."
        });
    }
    let inventory = if revision == "absent" { None } else { Some(revision) };
    let hashes = [
        ("Installed inventory", inventory),
        ("Package", row.package_hash.as_deref()),
        ("Inventory entry and package", row.entry_hash.as_deref()),
        ("Definition recorded by CLI", row.definition_hash.as_deref()),
        ("Saved CLI decision", row.record_hash.as_deref()),
        ("Inventory entry recorded in grant", row.grant_entry_hash.as_deref()),
        ("Decision recorded in grant", row.grant_record_hash.as_deref()),
    ].into_iter()
        .map(|(label, digest)| format!("{label} · {}", digest.unwrap_or("Unavailable")))
        .collect::<Vec<_>>().join("\n");
    panel
        .child("SHA-256 fingerprints")
        .child(div().id("settings.customize.plugins.hashes").role(Role::Group)
            .aria_label("Saved plugin SHA-256 fingerprints")
            .p_2().border_1().border_color(cx.theme().border).max_h(px(260.)).overflow_scroll()
            .child(div().id("settings.customize.plugins.hashes.text").role(Role::Label)
                .aria_value(hashes.clone()).child(hashes)))
        .child("These fingerprints compare saved records. They cannot establish which command will run or whether a plugin is active.")
}

struct Controls<'a> {
    pane: &'a Pane,
    busy: bool,
}
include!("ordinary_customize_plugin_directory.rs");

impl Controls<'_> {
    fn inventory(
        &self, review: &PluginCapabilityReview, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        if !cfg!(feature = "standalone") || review.revision == "absent" { return panel; }
        let approved = review.inventory_approved();
        panel = panel.child(heading("settings.customize.plugins.inventory", if approved {
            "Installed inventory reviewed"
        } else { "Inventory review needed" })).child(format!("Inventory SHA-256 · {}", review.revision));
        if let Some(lines) = review.cli_listing() {
            let mut list = div().id("settings.customize.plugins.cli_list").flex().flex_col().gap_2()
                .max_h(px(320.)).overflow_y_scroll()
                .child(format!("{} packages matched the selected CLI", lines.len()));
            for line in lines { list = list.child(div().flex_none().child(line.clone())); }
            panel = panel.child(list);
        }
        if let Some(allow) = self.pane.inventory_change {
            if allow && review.cli_listing().is_none() {
                return panel.child("This comparison expired. Close the review and compare with Muse CLI again.")
                    .child(self.button("inventory.expired", "Close review", false, Control::Close, cx));
            }
            let (text, label) = if allow {
                ("Review every package in the comparison, including packages hidden by search filters. Enabled plugins may supply instructions or other content to Muse. This saves a profile-wide review across chats and restarts. No individual command or server is approved here.", "Trust this inventory")
            } else {
                ("Remove this profile’s inventory review. This leaves all files and saved CLI decisions in place. Existing sessions may continue until disconnected.", "Remove inventory review")
            };
            return panel.child(text)
                .child(self.button("inventory.confirm", label, false, Control::CommitInventory, cx))
                .child(self.button("inventory.cancel", "Cancel and close", false, Control::Close, cx));
        }
        panel = panel.child(Button::new("settings.customize.plugins.list")
            .label("Compare inventory with Muse CLI")
            .on_activate(self.busy, cx.listener(|v, _, w, cx| v.inspect_plugin_with_cli(None, w, cx))));
        if approved {
            panel = panel.child(self.button("inventory.revoke", "Review removal of inventory trust", false, Control::ReviewInventory(false), cx));
        } else if !review.inventory_eligible() {
            panel = panel.child("Saved grants, enabled CLI decisions or unreadable records need separate review before trusting a changed inventory.");
        } else if review.cli_listing().is_some() {
            panel = panel.child("The comparison is valid for ten minutes.")
                .child(self.button("inventory.approve", "Review inventory trust", false, Control::ReviewInventory(true), cx));
        }
        panel
    }

    fn button(
        &self,
        key: &str,
        text: impl Into<String>,
        blocked: bool,
        action: Control,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let text: String = text.into();
        let stamp = self.pane.stamp.clone();
        Button::new(SharedString::from(format!("settings.customize.plugins.{key}"))).rounded_full()
            .label(text)
            .on_activate(self.busy || blocked, cx.listener(move |v, _, w, cx| {
                v.plugin_control(&stamp, action, w, cx);
            }))
    }

    fn pages(&self, packages: bool, count: usize, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let (offset, key, label, to): (usize, &str, &str, fn(usize) -> Control) = if packages {
            (self.package_offset(count), "packages", "plugins", Control::InventoryPage)
        } else {
            (self.pane.capability_offset, "permissions", "decisions", Control::CapabilityPage)
        };
        div().flex().flex_wrap().gap_1()
            .child(format!("{}–{} of {count}", offset + 1, (offset + PAGE).min(count)))
            .child(self.button(&format!("{key}.previous"), format!("Previous {label}"),
                offset == 0, to(offset.saturating_sub(PAGE)), cx))
            .child(self.button(&format!("{key}.more"), format!("More {label}"),
                offset + PAGE >= count, to(offset + PAGE), cx))
    }

    fn confirm(&self, change: &Change, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let (description, label) = match change.decision {
            Decision::Disable if change.row.grant_present => (
                "Disable only this CLI capability and remove its MuseBench grant. Leave the plugin and all other capabilities unchanged.",
                "Disable capability and revoke grant",
            ),
            Decision::Disable => (
                "Disable only this CLI capability. Leave the installed plugin and other saved decisions unchanged.",
                "Disable capability",
            ),
            Decision::Revoke if change.row.enabled => (
                "Remove only the MuseBench grant. This capability will remain enabled in CLI settings and may still be available outside MuseBench.",
                "Revoke app grant only",
            ),
            Decision::Revoke => (
                "Remove only the MuseBench grant. Keep the CLI settings unchanged.",
                "Revoke app grant only",
            ),
        };
        div().flex().flex_col().gap_2().min_w_0()
            .child(heading("settings.customize.plugins.review", "Review this access change"))
            .child(evidence(&change.row, &change.revision, cx))
            .child(description)
            .child("This affects saved settings across the profile. It does not stop programs or change existing sessions.")
            .child(div().flex().flex_wrap().gap_2()
                .child(self.button("commit", label, false, Control::Commit, cx))
                .child(self.button("cancel", "Cancel and close inspection", false, Control::Close, cx)))
    }

    fn capabilities(&self, review: &PluginCapabilityReview, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0()
            .child(heading("settings.customize.plugins.capabilities", "Saved tool and hook decisions"))
            .child("Inspection grants no access. Review each executable or hook command before enabling it.");
        if review.withheld != 0 {
            panel = panel.child(format!("{} entries withheld for privacy or compatibility.", review.withheld));
        }
        if review.rows.is_empty() {
            return panel.child("No saved permissions.");
        }
        if review.rows.len() > PAGE {
            panel = panel.child(self.pages(false, review.rows.len(), cx));
        }
        for (i, row) in review.rows.iter().enumerate().skip(self.pane.capability_offset).take(PAGE) {
            let open = self.pane.selected == Some(i);
            let mut card = div().flex().flex_col().min_w_0().gap_1().p_2().border_1().border_color(cx.theme().border)
                .child(self.button(&format!("decision.{i}"),
                    format!("{} · {} · {} · {}", if open { "Hide details" } else { "Inspect" },
                        row.plugin_id, kind(row), row.capability_id), false, Control::Inspect(i), cx));
            if !open {
                panel = panel.child(card.child(decision_state(row)));
                continue;
            }
            card = card.child(evidence(row, &review.revision, cx));
            let mut actions = div().flex().flex_wrap().gap_1();
            if row.enabled {
                actions = actions.child(self.button("disable", "Review disabling", false,
                    Control::Propose(Decision::Disable), cx));
            }
            if row.installed && cfg!(feature = "standalone") {
                actions = actions.child(self.button(&format!("definition.{i}"), "Inspect current definition with Muse CLI", false,
                    Control::Definition(i), cx));
            }
            if row.grant_present {
                actions = actions.child(self.button("revoke", "Review grant revocation", false,
                    Control::Propose(Decision::Revoke), cx));
            }
            panel = panel.child(card.child(actions));
        }
        panel
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view::customize) fn plugin_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.customize;
        let pane = &state.plugins;
        let controls = Controls { pane, busy: busy || state.pending };
        let mut panel = div().flex().flex_col().min_w_0().gap_2();
        if !state.notice.is_empty() {
            panel = panel.child(div().id("settings.customize.plugins.status")
                .role(Role::Status).child(state.notice.clone()));
        }
        if state.pending || pane.target.is_none() { return panel; }
        if state.manage.active() { return panel.child(self.plugin_manage_controls(busy, cx)); }
        if state.plugin_decision.active() { return panel.child(self.plugin_decision_controls(busy, cx)); }
        if pane.target != Target::current(self) {
            return panel.child("Selection changed. Close this inspection before reviewing another profile.")
                .child(controls.button("stale", "Close previous inspection", false, Control::Close, cx));
        }
        if let Some(change) = &pane.change {
            return panel.child(controls.confirm(change, cx));
        }
        if cfg!(feature = "standalone") && pane.inventory_change.is_none()
            && state.owner.as_ref().is_some_and(|(target, owner)| target == &self.selected && owner.plugins.is_some()) {
            panel = panel.child(self.plugin_manage_controls(busy, cx));
        }
        if let Some(review) = &pane.review {
            panel = panel.child(controls.inventory(review, cx));
            if pane.inventory_change.is_some() { return panel; }
        }
        let Some((target, owner)) = &state.owner else { return panel };
        if target != &self.selected { return panel; }

        if state.inspection.is_some() {
            panel = panel.child(div().flex().child(
                controls.button("close", "Close inspection", false, Control::Close, cx)));
        }
        if owner.plugins.as_ref().is_some_and(|rows| rows.is_empty()) {
            panel = panel.child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("No plugins installed. Review a local package to get started."));
        } else {
            panel = panel.child(heading("settings.customize.plugins.installed", "Installed plugins"))
                .child(controls.installed(self, owner, cx));
        }
        if let Some(review) = pane.review.as_ref().filter(|r| r.withheld > 0 || !r.rows.is_empty()) {
            panel = panel.child(controls.capabilities(review, cx));
        }
        panel
    }
}
