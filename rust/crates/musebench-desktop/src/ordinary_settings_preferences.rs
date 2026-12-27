impl OrdinaryStartupView {
    // A button from an earlier render must not replay its toggle against a
    // newer revision. SavedAppearance also checks the on-disk envelope.
    pub(super) fn save_reviewed_preference(
        &mut self,
        reviewed: &Arc<SavedAppearance>,
        key: &'static str,
        value: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Appearance || self.appearance.writing
            || !self.appearance.review.as_ref().is_some_and(|current| Arc::ptr_eq(current, reviewed))
        {
            return;
        }
        let category = self.selected_settings_category();
        let allowed = match key {
            "suggestionSource" => category == Some("general"),
            "windowsDictation" => category == Some("voice"),
            "notifyCompletion" | "notifyAttention" | "notificationSound" | "notificationTone" | "notificationIntensity" => {
                category == Some("notifications")
            }
            "defaultReasoning" | "defaultApproval" => category == Some("code") || category.is_none(),
            _ => category == Some("general") || category.is_none(),
        };
        if allowed && self.selected_customize_tab().is_none() {
            self.save_saved_appearance(key, value, w, cx);
        }
    }

    fn reload_saved_preferences(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.closing || self.opening || self.has_full_view()
            || self.section != Section::Appearance || self.selected_customize_tab().is_some()
            || !matches!(self.selected_settings_category(),
                None | Some("notifications" | "voice" | "general" | "code"))
        {
            return;
        }
        let profile = self.saved.profile.clone();
        let source = profile.clone();
        self.appearance.writing = true;
        self.appearance.message = "Reading saved preferences…".into();
        let job = cx.background_executor().spawn(async move { SavedAppearance::read(source) });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |view, w, cx| {
                view.appearance.writing = false;
                if !Arc::ptr_eq(&profile, &view.saved.profile) || view.closing || view.has_full_view() {
                    return;
                }
                match result {
                    Ok(review) => {
                        view.appearance.review = Some(Arc::new(review));
                        view.appearance.message = "Loaded the saved preferences for this profile.".into();
                        view.appearance.apply(w, cx);
                        if view.selected_settings_category()==Some("notifications"){view.prepare_alert_volume(w,cx);}
                    }
                    Err(error) => {
                        view.appearance.review = None;
                        view.appearance.message = match error {
                            AppearanceError::Invalid => "The saved preference file is invalid. It was left unchanged.",
                            _ => "Preferences could not be read. Try again when the profile is available.",
                        }.into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn preference_reload(&self, busy: bool, cx: &mut Context<Self>) -> Button {
        Button::new("ordinary.settings.preferences.reload")
            .ghost().compact().rounded_full().icon(ShellIcon::RefreshCw)
            .tooltip("Reload saved preferences").accessibility_label("Reload saved preferences")
            .on_activate(busy || self.appearance.writing, cx.listener(|v, _, w, cx| {
                if v.selected_settings_category() == Some("code") && v.cli_target().is_some() {
                    v.read_code_settings_summary(w, cx);
                }
                v.reload_saved_preferences(w, cx);
            }))
    }

    pub(super) fn preference_status(
        &self,
        status_id: &'static str,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_wrap().items_center().gap_2();
        if self.section != Section::Appearance {
            row = row.child(self.preference_reload(busy, cx));
        }
        let message = if self.appearance.message.is_empty() && self.appearance.review.is_none() {
            "Saved preferences are unavailable for this profile."
        } else {
            self.appearance.message.as_str()
        };
        if !message.is_empty() {
            row = row.child(div().id(status_id).role(Role::Status)
                .aria_label(message.to_owned()).text_size(px(12.))
                .text_color(cx.theme().muted_foreground).child(message.to_owned()));
        }
        row
    }

    pub(super) fn general_chat_preferences(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut panel = div().id("ordinary.settings.privacy").role(Role::Group)
            .aria_label("Chat preferences and storage").flex().flex_col().gap_2();
        if let Some(review) = &self.appearance.review {
            let value = &review.value;
            let mut options = segment_surface(cx);
            for (id, label, source, selected) in [
                ("ordinary.settings.privacy.predictions.off", "Off", "off", !value.show_predictions && !value.muse_predictions),
                ("ordinary.settings.privacy.predictions.local", "Local only", "local", value.show_predictions && !value.muse_predictions),
                ("ordinary.settings.privacy.predictions.muse", "Use Muse", "muse", value.show_predictions && value.muse_predictions),
            ] {
                let reviewed = review.clone();
                options = options.child(segment_button(Button::new(id).accessibility_id(id), selected, cx)
                    .label(label)
                    .on_activate(busy, cx.listener(move |view, _, w, cx| {
                        view.save_reviewed_preference(&reviewed, "suggestionSource", source, w, cx);
                    })));
            }
            panel = panel.child(div().id("ordinary.settings.privacy.predictions").role(Role::Group)
                .aria_label("Follow-up suggestion source")
                .child(preference_row("Follow-up suggestions", "Muse suggestions can use your allowance.", options, cx)));
            if !value.show_predictions && value.muse_predictions {
                panel = panel.child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                    .child("Suggestions are hidden. Muse assistance is still selected for the next time you enable them."));
            }
        }
        panel = panel.child(div().text_sm().text_color(cx.theme().muted_foreground)
            .child("Code chats are stored locally. Messages to Muse may include selected project context."));
        let expanded = self.appearance.exports_open;
        panel=panel.child(Button::new("ordinary.settings.privacy.exports")
            .ghost().w_full().h(px(42.)).accessibility_label("Storage, exports and backups")
            .child(div().w_full().flex().items_center().justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Storage, exports and backups"))
                .child(gpui_kit::component::Icon::new(if expanded {ShellIcon::ChevronDown} else {ShellIcon::ChevronRight}).size(px(16.))))
            .on_activate(busy || self.settings_routes.private_input_visible() || self.history_tools.dataset_private(),cx.listener(move|v,_,_,cx|{
                if v.selected_settings_category()==Some("general") && !v.settings_routes.private_input_visible()
                    && !v.history_tools.dataset_private() && v.appearance.exports_open==expanded {
                    v.appearance.exports_open=!expanded;
                    cx.notify();
                }
            })));
        if !expanded {return panel;}
        panel=panel
            .child(self.storage_panel(busy, cx))
            .child(self.settings_data_controls(busy, cx))
            .child(self.project_backup_controls(busy, cx));
        if let Some(review) = &self.appearance.review {
            let shown = self.appearance.export_details;
            panel = panel.child(Button::new("ordinary.settings.privacy.preferences.summary")
                .ghost().compact()
                .label(if shown { "Hide preference export details" } else { "Review preference export" })
                .toggled(shown)
                .on_activate(busy, cx.listener(move |view, _, _, cx| {
                    if view.selected_settings_category() == Some("general") {
                        view.appearance.export_details = !shown;
                        cx.notify();
                    }
                })));
            if shown {
                let p = &review.value;
                let on = |flag| if flag { "on" } else { "off" };
                let details = div().id("ordinary.settings.privacy.export.fields")
                    .role(Role::Group).aria_label("Preferences included in this export")
                    .flex().flex_col().gap_1().p_2().rounded_md().border_1().border_color(cx.theme().border)
                    .child(format!("{} theme · {} text · {} font · {} transcript",
                        p.theme, p.text_size, p.font, if p.wide_transcript { "wide" } else { "narrow" }))
                    .child(format!("Reduce motion {} · Sidebar {}", on(p.reduced_motion),
                        if p.sidebar_collapsed { "hidden" } else { "shown" }))
                    .child(format!("Enter to send {} · Follow-up suggestions {} · Automatic file previews {}",
                        on(p.enter_to_send), on(p.show_predictions), on(p.auto_preview_files)))
                    .child(format!("Completion alerts {} · Attention alerts {} · Sound {}",
                        on(p.notify_completion), on(p.notify_attention), on(p.notification_sound)))
                    .child("Export preferences uses the compatible format and excludes new-chat defaults.")
                    .child(format!("Export preferences including new-chat reasoning also includes the reviewed new-chat reasoning level: {}. Older native versions may not support this format.", p.chat_defaults.reasoning))
                    .child("Both exports exclude conversations, instructions, account credentials, Muse-assisted prediction permission and the default approval setting.");
                panel = panel.child(details);
            }
        }
        panel
    }
}
