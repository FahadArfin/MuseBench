impl SpacesUi {
    // A blank note is local to the editor. The storage session may still
    // point to the last page the author opened. Never attach that page's
    // identity or discussion to the blank draft when checking for updates.
    fn check_editor_reply(&self, state: &mut Value, purpose: Purpose) -> bool {
        if purpose != Purpose::CheckEdits && !(purpose == Purpose::Save && state["conflict"] == true) {
            return true;
        }
        let Some(before) = self.state.as_ref() else { return false; };
        if !before["snapshot"].is_object()
            || before["activeId"] != state["activeId"]
            || before["snapshot"]["self"] != state["snapshot"]["self"]
            || before["snapshot"]["space"] != state["snapshot"]["space"]
            || before["serial"].as_u64().and_then(|s| s.checked_add(1)) != state["serial"].as_u64()
            || purpose == Purpose::CheckEdits && state["conflict"] != false
        {
            return false;
        }
        if self.new_note && before["page"].is_null() {
            state["page"] = Value::Null;
            state["history"] = json!([]);
            state["discussion"] = json!({"offset":0,"total":0,"items":[]});
        }
        before["page"]["id"] == state["page"]["id"]
            && before["page"]["revision"].as_u64() <= state["page"]["revision"].as_u64()
    }

    fn refresh_editor(&self, state: &Value, full: bool, cx: &App) -> Option<Purpose> {
        if self.unknown || self.membership_stale || self.busy() { return None; }
        if full {
            return (!self.dirty(cx)).then_some(Purpose::Refresh);
        }
        if !self.new_note && !self.dirty(cx) && state["conflict"] != true {
            return Some(Purpose::Refresh);
        }
        (!self.space_form_dirty(cx) && !self.share.reviewing() && self.restore_candidate.is_none())
            .then_some(Purpose::CheckEdits)
    }
}

fn refresh_control<T: SpacesScreen>(
    this: &T, state: &Value, serial: u64, busy: bool, full: bool, cx: &mut Context<T>,
) -> Div {
    let ui = this.spaces_ui();
    let purpose = ui.refresh_editor(state, full, cx);
    let label = match purpose {
        Some(Purpose::CheckEdits) if ui.dirty(cx) => "Check for updates and keep my edits",
        Some(Purpose::CheckEdits) => "Review latest updates",
        _ => "Refresh local space",
    };
    let owner = state["activeId"].clone();
    let page = state["page"]["id"].clone();
    div().child(Button::new("ordinary.spaces.refresh").label(label)
        .on_activate(busy || purpose.is_none(), cx.listener(move |this, _, w, cx| {
            let Some(purpose) = purpose else { return; };
            let ui = this.spaces_ui();
            let Some(state) = ui.state.as_ref() else { return; };
            if this.spaces_blocked() || ui.composing(w, cx)
                || state["serial"] != serial || state["activeId"] != owner
                || state["page"]["id"] != page
                || ui.refresh_editor(state, this.full_spaces(), cx) != Some(purpose)
            {
                return;
            }
            this.start_spaces(json!({"operation":"refresh","serial":serial}), purpose);
            cx.notify();
        })))
}
