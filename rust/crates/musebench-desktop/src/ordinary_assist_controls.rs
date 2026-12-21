impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn stop_desktop_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        let tools = &mut self.local_cli.live.desktop;
        if !tools.connected || tools.stopped { return false; }
        tools.stop();
        cx.notify();
        true
    }

    pub(super) fn desktop_connection_choice(&self, row: Div, disabled: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.local_cli.live.desktop;
        if !state.allowed {
            return row.child("Desktop Assist is off or unavailable. Review Desktop Assist in Settings.");
        }
        let opt_in = state.opt_in;
        let target = self.cli_target();
        let row = row.child(Button::new("ordinary.saved.cli.desktop.enable")
            .label(if opt_in { "Remove Desktop Assist from this connection" } else { "Allow Desktop Assist requests" })
            .on_activate(disabled || target.is_none(), cx.listener(move |v, _, _, cx| {
                let Some(owner) = target.as_ref() else { return };
                if !v.busy() && !v.closing && v.cli_target().as_ref() == Some(owner)
                    && v.local_cli.review.as_ref() == Some(&(owner.clone(), Check::Connect))
                    && v.local_cli.live.review.as_ref().is_some_and(|r| r.can_review_extensions())
                    && v.local_cli.live.desktop.allowed
                {
                    v.local_cli.live.desktop.opt_in = !opt_in;
                    cx.notify();
                }
            })));
        if opt_in {
            row.child("Review each app list, window title, control or screenshot. Launch, focus and input requests start off. Turn them on separately in this chat.")
        } else { row }
    }

    pub(in crate::ordinary_startup_view) fn desktop_read_controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let attempt = self.local_cli.attempt;
        let assist = &self.local_cli.live.desktop;
        if !assist.connected || self.section != Section::Code { return None; }
        let stopped = assist.stopped;
        let serial = assist.serial;
        let mut heading = div().flex().flex_wrap().gap_2().items_center()
            .child(div().id("ordinary.saved.cli.desktop.title").role(Role::Status)
                .child(if stopped { "Desktop Assist stopped" } else if assist.pending() { "Review Desktop Assist" }
                    else if assist.allow_input || assist.allow_pointer { "Desktop Assist · reviewed input requests" }
                    else if assist.allow_buttons { "Desktop Assist · reviewed button requests" }
                    else if assist.allow_focus { "Desktop Assist · reviewed focus requests" }
                    else if assist.allow_launch { "Desktop Assist · reviewed launch requests" }
                    else { "Desktop Assist · read-only requests" }))
            .child(Button::new("ordinary.saved.cli.desktop.stop")
                .label(if stopped { "Resume requests" } else { "Stop immediately" })
                .on_activate(false, cx.listener(move |v, _, w, cx| {
                    if v.local_cli.attempt != attempt || !v.local_cli.live.desktop.connected { return; }
                    if stopped {
                        if w.is_visible() && w.is_window_active() && v.tool_review_available(attempt) {
                            v.local_cli.live.desktop.stopped = false;
                        }
                    } else {
                        v.local_cli.live.desktop.stop();
                    }
                    cx.notify();
                })));
        if !stopped && !assist.pending() {
            heading = self.desktop_action_choices(heading, attempt, serial, cx);
        }
        let Some(review) = &assist.review else { return Some(heading) };
        if !self.assist_current(attempt, serial) { return Some(heading); }
        if review.shortcut_shown { heading = heading.child("Ctrl+Alt+Esc to stop"); }
        heading = heading.child(Button::new("ordinary.saved.cli.desktop.decline").label(if review.sending { "Stop request" } else { "Decline" })
            .on_activate(false, cx.listener(move |v, _, _, cx| v.decline_desktop_read(attempt, serial, cx))));
        let mut panel = div().flex_none().flex().flex_col().gap_2().min_w_0().p_2()
            .border_1().border_color(cx.theme().border).rounded_md()
            .child(heading)
            .child(div().id("ordinary.saved.cli.desktop.purpose").role(Role::Group)
                .aria_label(review.description.clone()).max_h(px(80.)).overflow_y_scroll()
                .child(review.description.clone()));
        if let Some(preview) = &review.preview {
            let mut body = div().id(format!("ordinary.saved.cli.desktop.preview.{serial}"))
                .role(Role::Group).aria_label(if changes_desktop(review.request.action()) { "Action to approve" } else { "Information to send to Muse" })
                .flex().flex_col().gap_1().max_h(px(265.)).overflow_scroll();
            for text in &preview.labels { body = body.child(div().flex_none().child(text.clone())); }
            if let Some(photo) = &preview.image {
                body = body.child(div().id("ordinary.saved.cli.desktop.picture").role(Role::Image)
                    .aria_label("Selected window screenshot").flex_none()
                    .child(img(photo.clone())
                        .w(px(preview.image_size().0 as f32))
                        .h(px(preview.image_size().1 as f32))));
            }
            let once = match review.request.action() {
                Action::Apps => "Share this app list once",
                Action::Windows(_) => "Share these windows once",
                Action::Inspect(_) => "Share these controls once",
                Action::Capture(_) => "Share this screenshot once",
                Action::Focus {..} => "Focus this window once",
                Action::Launch {..} => "Start this program once",
                Action::Invoke {..} => "Focus and press this button once",
                Action::Type {..} => "Focus and replace all field text once",
                Action::Key {..} => "Focus and send this key once",
                Action::Point {..} => "Focus and click here once",
                Action::Scroll {..} => "Focus and scroll here once",
                Action::Drag {..} => "Focus and drag once",
                _ => return None,
            };
            let need_stop = changes_desktop(review.request.action()) && !review.shortcut_shown;
            if need_stop { panel = panel.child("To approve an action, Ctrl+Alt+Esc must be available to stop it."); }
            panel = panel.child(body).child(Button::new("ordinary.saved.cli.desktop.share").label(once)
                .on_activate(need_stop, cx.listener(move |v, _, w, cx| v.approve_desktop_read(attempt, serial, w, cx))));
        } else if review.preparing || review.sending {
            panel = panel.child(if review.preparing { "Preparing a local preview…" } else { "Confirming the window and permissions…" });
        } else {
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(Button::new("ordinary.saved.cli.desktop.preview-local")
                    .label(if matches!(review.request.action(), Action::Capture(_)) { "Capture for local review" }
                        else { "Preview locally" })
                    .on_activate(false, cx.listener(move |v, _, w, cx| v.prepare_desktop_read(attempt, serial, w, cx))))
                .child("You can decline after previewing."));
        }
        Some(panel)
    }
}
