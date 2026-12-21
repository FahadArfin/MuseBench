impl OrdinaryStartupView {
    pub(super) fn connection_image_controls(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if !self.local_cli.live.images.enabled { return panel; }
        let attempt = self.local_cli.attempt;
        panel.child(div().flex().items_center().gap_2().flex_wrap()
            .child("Each request needs review. Open the chat browser to enable page requests.")
            .child(Button::new("ordinary.saved.cli.images.stop").label("Disable image and browser requests")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if v.local_cli.attempt == attempt {
                        v.local_cli.live.images.disable();
                        cx.notify();
                    }
                }))))
    }

    pub(in crate::ordinary_startup_view) fn chat_image_approval(&self, cx: &mut Context<Self>) -> Option<Div> {
        let images = &self.local_cli.live.images;
        let review = images.review.as_ref()?;
        let attempt = self.local_cli.attempt;
        let serial = images.serial;
        if !self.image_review_current(attempt, serial) { return None; }
        let prompt = match review.request.action() {
            ChatImageAction::List => "Muse requests an image list for this chat, including drafts and queued images.".to_owned(),
            ChatImageAction::Chat(_) => "Muse requests one of the images in this chat.".to_owned(),
            ChatImageAction::Project(path) => format!("Muse requests an image from this project · {}", visible(path)),
            _ => return None,
        };
        let mut panel = div().flex().flex_col().flex_none().gap_2().p_2().min_w_0()
            .border_1().rounded_md().border_color(cx.theme().border)
            .child(div().id("ordinary.saved.cli.images.title").role(Role::Heading).child("Review a Muse image request"))
            .child(div().id("ordinary.saved.cli.images.request").role(Role::Status)
                .max_h(px(52.)).overflow_y_scroll().aria_label(prompt.clone()).child(prompt));
        let mut actions = div().flex().flex_wrap().gap_2().items_center()
            .child(Button::new("ordinary.saved.cli.images.decline").label("Decline")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if v.local_cli.attempt == attempt && v.local_cli.live.images.serial == serial {
                        v.cancel_image_request();
                        cx.notify();
                    }
                })));
        if let Some(preview) = &review.preview {
            let mut body = div().id("ordinary.saved.cli.images.detail").role(Role::Group)
                .aria_label("Information to share").max_h(px(245.)).overflow_y_scroll()
                .flex().flex_col().gap_1();
            if let Some(photo) = &preview.photo {
                body = body.child(div().id("ordinary.saved.cli.images.photo").role(Role::Image)
                    .aria_label(preview.lines[0].clone()).h(px(180.)).w_full().flex_none()
                    .child(img(photo.clone()).size_full().object_fit(ObjectFit::Contain)));
            }
            for line in &preview.lines {
                body = body.child(div().flex_none().child(line.clone()));
            }
            panel = panel.child(body);
            actions = actions.child(Button::new("ordinary.saved.cli.images.share")
                .label(if preview.photo.is_some() { "Share this image once" } else { "Share this list once" })
                .on_activate(false, cx.listener(move |v, _, w, cx| v.share_image_once(attempt, serial, w, cx))));
        } else if review.loading {
            actions = actions.child("Preparing a local preview…");
        } else {
            actions = actions.child(Button::new("ordinary.saved.cli.images.inspect").label("Preview locally")
                .on_activate(false, cx.listener(move |v, _, w, cx| v.prepare_image_request(attempt, serial, w, cx))))
                .child("Previewing sends nothing to Muse.");
        }
        Some(panel.child(actions))
    }
}
