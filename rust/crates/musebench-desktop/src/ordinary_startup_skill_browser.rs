use super::*;

fn estimate(value: Option<u64>, units: &str) -> String {
    value.map_or_else(|| "not reported".into(), |n| format!("{n} {units}"))
}

fn summary(data: &SavedSkills) -> String {
    let enabled = data.rows.iter().filter(|r| r.activation == "on").count();
    let manual = data.rows.iter().filter(|r| r.activation == "user-only").count();
    let disabled = data.rows.len() - enabled - manual;
    let known = data.rows.iter().filter(|r| r.startup_tokens.is_some()).count();
    let notes = data.diagnostics + data.rows.iter().map(|r| r.diagnostics).sum::<usize>();
    let total = data.rows.iter().filter_map(|r| r.startup_tokens)
        .try_fold(0_u64, u64::checked_add).filter(|&n| n <= 9_007_199_254_740_991)
        .filter(|_| known > 0 || data.rows.is_empty() && data.omitted == 0);
    let partial = if known < data.rows.len() || data.omitted > 0 || total.is_none() { " · partial" } else { "" };
    format!("{enabled} enabled · {manual} manual · {disabled} disabled · {notes} loader notes\nStartup estimate {}{partial} · {known}/{} reported · {} omitted",
        estimate(total, "tokens"), data.rows.len(), data.omitted)
}

impl OrdinaryStartupView {
    fn select_skill_row(&mut self, index: usize, details: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.composer.skills.review.as_mut() else { return };
        review.index = index;
        review.details = details;
        self.composer.skills.query.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    pub(in super::super) fn skill_key(&mut self, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if key.modifiers.alt || key.modifiers.platform || key.modifiers.control || key.modifiers.shift
            || !matches!(key.key.as_str(), "escape" | "up" | "down" | "pageup" | "pagedown" | "enter")
        { return false; }
        let serial = self.composer.skills.serial;
        if !self.skill_action_current(serial, w, cx) { return false; }
        let Some(review) = self.composer.skills.review.as_ref() else { return false };
        let rows = self.skill_catalog().map(|c| c.matches(&review.query, false)).unwrap_or_default();
        let n = rows.len();
        let i = review.index.min(n.saturating_sub(1));
        match key.key.as_str() {
            "escape" if review.details => self.select_skill_row(i, false, w, cx),
            "escape" => self.dismiss_skills(w, cx),
            "up" if n > 0 => self.select_skill_row((i + n - 1) % n, review.details, w, cx),
            "down" if n > 0 => self.select_skill_row((i + 1) % n, review.details, w, cx),
            "pageup" if n > 0 => self.select_skill_row(i.saturating_sub(PAGE), false, w, cx),
            "pagedown" if n > 0 => self.select_skill_row((i + PAGE).min(n - 1), false, w, cx),
            "enter" if n > 0 && review.details => self.insert_skill(serial, rows[i], w, cx),
            "enter" if n > 0 => self.select_skill_row(i, true, w, cx),
            "enter" => self.command_notice("Choose the CLI to inspect skills or change the search text.", cx),
            _ => return false,
        }
        true
    }

    pub(in super::super::super) fn skill_picker(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = &self.composer.skills;
        let review = state.review.as_ref()?;
        let serial = state.serial;
        let catalog = self.skill_catalog();
        let mut panel = div().id("ordinary.skill.browser").absolute().bottom(relative(1.0))
            .left_0().right_0().mb_1().p_2().rounded_md().border_1()
            .bg(cx.theme().background).text_color(cx.theme().foreground).border_color(cx.theme().border)
            .flex().flex_col().gap_1().occlude().role(Role::Group).aria_label("Installed Muse skills");
        let toolbar = div().flex().flex_wrap().items_center().gap_1().child("Muse skills")
            .child(Button::new("ordinary.skill.inspect")
                .label(if catalog.is_some() { "Refresh from CLI…" } else { "Choose CLI and inspect…" })
                .on_activate(self.busy(), cx.listener(move |v, _, w, cx| v.inspect_composer_skills(serial, w, cx))))
            .child(Button::new("ordinary.skill.manage").label("Manage skills")
                .on_activate(self.busy(), cx.listener(move |v, _, w, cx| v.manage_skills(serial, w, cx))))
            .child(Button::new("ordinary.skill.dismiss").label("Close")
                .on_activate(false, cx.listener(move |v, _, w, cx| {
                    if v.composer.skills.serial == serial { v.dismiss_skills(w, cx); }
                })));
        panel = panel.child(toolbar).child(Input::new(&state.query).aria_label("Search installed skills"));
        let Some(data) = catalog else {
            return Some(panel.child("Choose the official Muse CLI to list installed skills for this project. Workspace trust stays off. No request is sent."));
        };
        let rows = data.matches(&review.query, false);
        let n = rows.len();
        let pos = review.index.min(n.saturating_sub(1));
        let mut body = div().id("ordinary.skill.results").max_h(px(220.)).overflow_y_scroll()
            .flex().flex_col().gap_1();
        let Some(&i) = rows.get(pos) else {
            return Some(panel.child(summary(&data.data)).child(if data.data.rows.is_empty() {
                "No installed skills were reported."
            } else { "No matching skills." }));
        };
        let row = &data.data.rows[i];
        let progress = format!("{} of {n} · {} · {}", pos + 1, row.title, row.scope);
        panel = panel.child(div().id("ordinary.skill.current").role(Role::Status)
            .aria_label(progress.clone()).child(progress));
        if review.details {
            let controls = div().flex().gap_1().flex_wrap()
                .child(Button::new("ordinary.skill.back").label("Back to skills")
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if v.skill_action_current(serial, w, cx) { v.select_skill_row(pos, false, w, cx); }
                    })))
                .child(Button::new("ordinary.skill.insert").label("Use skill in draft")
                    .on_activate(self.busy() || row.unavailable_reason.is_some(),
                        cx.listener(move |v, _, w, cx| v.insert_skill(serial, i, w, cx))));
            panel = panel.child(controls);
            if let Some(reason) = row.unavailable_reason { panel = panel.child(reason); }
            body = body.child(row.id.clone())
                .child(row.description.clone())
                .child(format!("Source · {} · {} · {} loader notes", row.scope, row.activation, row.diagnostics))
                .child(format!("Startup · {} · {}", estimate(row.startup_tokens, "tokens"), estimate(row.startup_bytes, "bytes")))
                .child(format!("When used · {} · {}", estimate(row.invocation_tokens, "tokens"), estimate(row.invocation_bytes, "bytes")))
                .child("Estimates describe catalog context and instructions. Actual context and billed usage can differ.")
                .child("Only the skill ID is added to the request. Muse determines whether to load it when you send.");
        } else {
            let start = pos / PAGE * PAGE;
            let mut controls = div().flex().items_center().flex_wrap().gap_1();
            for (id, label, next) in [
                ("ordinary.skill.previous", "Previous", start.checked_sub(PAGE)),
                ("ordinary.skill.next", "Next", (start + PAGE < n).then_some(start + PAGE)),
            ] {
                let Some(next) = next else { continue };
                let query = review.query.clone();
                controls = controls.child(Button::new(id).label(label).on_activate(false, cx.listener(move |v, _, w, cx| {
                    if v.skill_action_current(serial, w, cx) && v.composer.skills.review.as_ref().is_some_and(|r| r.query == query) {
                        v.select_skill_row(next, false, w, cx);
                    }
                })));
            }
            panel = panel.child(controls.child("↑ ↓ choose · Enter to review · Esc to close"));
            if review.query.is_empty() && start == 0 {
                let mut shortcuts = div().flex().flex_wrap().gap_1();
                let mut seen = std::collections::BTreeSet::new();
                for (index, &at) in rows.iter().enumerate() {
                    let entry = &data.data.rows[at];
                    let Some(label) = featured(&entry.name) else { continue };
                    if entry.unavailable_reason.is_some() || !seen.insert(label) { continue; }
                    shortcuts = shortcuts.child(Button::new(("ordinary.skill.shortcut", at)).label(label)
                        .on_activate(false, cx.listener(move |v, _, w, cx| {
                            if v.skill_action_current(serial, w, cx)
                                && v.composer.skills.review.as_ref().is_some_and(|r| r.query.is_empty())
                            {
                                v.select_skill_row(index, true, w, cx);
                            }
                        })));
                }
                if !seen.is_empty() { body = body.child(shortcuts); }
            }
            for (index, &at) in rows.iter().enumerate().skip(start).take(PAGE) {
                let row = &data.data.rows[at];
                let query = review.query.clone();
                let state = if row.unavailable_reason.is_some() { "Unavailable" }
                    else if row.activation == "user-only" { "On request" } else { "Enabled" };
                let label = format!("{:.38} · {:.18} · {state}", row.title, row.scope);
                body = body.child(Button::new(("ordinary.skill.row", at)).label(label).selected(index == pos)
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if v.skill_action_current(serial, w, cx) && v.composer.skills.review.as_ref().is_some_and(|r| r.query == query) {
                            v.select_skill_row(index, true, w, cx);
                        }
                    })));
            }
            body = body.child(summary(&data.data));
        }
        Some(panel.child(body))
    }
}
