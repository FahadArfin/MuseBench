impl OrdinaryStartupView {
    fn decline_page_button(&self, r: &Review, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ticket = r.live.clone();
        Button::new("ordinary.browser.review.decline").label("Decline")
            .on_activate(false, cx.listener(move |v, _, _, cx| {
                if v.pending_browser(&ticket) && v.session_browser.request.as_ref().is_some_and(|r|!r.submitting) {
                    v.finish_browser_review("Declined. Nothing was shared.", cx);
                }
            }))
    }

    pub(super) fn browser_capture_prompt(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let r = self.session_browser.request.as_ref()?;
        if r.approved_until.is_some() {
            return Some(div().id("ordinary.browser.review.placement").flex().gap_2().items_center()
                .child("Waiting for the verified browser viewport…")
                .child(self.decline_page_button(r,cx)));
        }
        if r.preview.is_some(){return None;}
        let ticket = r.live.clone();
        if r.submitting {
            return Some(div().id("ordinary.browser.review.dispatch").flex().gap_2().items_center().child("Sending the approved input…")
                .child(Button::new("ordinary.browser.review.stop-input").label("Stop")
                    .on_activate(false, cx.listener(move |v, _, _, cx| {
                        if v.pending_browser(&ticket) {
                            v.session_browser.revoke_input_consent();
                            v.finish_browser_review("Stopped. The page may already have received the action. Check the result before continuing.", cx);
                        }
                    }))));
        }
        let notice = match r.request.action() {
            Action::BrowserCapture => "Muse requests a screenshot of this page.".to_string(),
            Action::BrowserDom => "Muse requests up to 40 visible elements.".to_string(),
            Action::BrowserInspect {x,y} => format!("Muse requests an element at {:.1}%, {:.1}%.", x*100., y*100.),
            Action::BrowserClick {..} => "Muse requests a click.".into(),
            Action::BrowserType {..} => "Muse requests text entry.".into(),
            Action::BrowserKey {..} => "Muse requests a key press.".into(),
            Action::BrowserScroll {..} => "Muse requests scrolling.".into(),
            _ => return None,
        };
        Some(div().id("ordinary.browser.review.capture").role(Role::Group)
            .aria_label(notice.clone())
            .flex().flex_wrap().gap_2().items_center()
            .child(notice)
            .child(self.decline_page_button(r, cx))
            .child(Button::new("ordinary.browser.review.preview")
                .label(if r.capturing { "Preparing preview…" } else { "Preview locally" })
                .on_activate(r.capturing, cx.listener(move |v, _, w, cx| v.preview_browser_action(ticket.clone(), w, cx)))))
    }

    pub(super) fn browser_review_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let r = self.session_browser.request.as_ref().filter(|r|r.covers_viewport())?;
        let preview = r.preview.as_ref()?;
        let label = match r.request.action() {
            Action::BrowserStatus => "Share status once",
            Action::BrowserNavigate(_) => "Navigate once",
            Action::BrowserCapture => "Share this image once",
            Action::BrowserDom | Action::BrowserInspect { .. } => "Share these details once",
            Action::BrowserScroll {..} => "Scroll once",
            Action::BrowserClick {..} => "Click once",
            Action::BrowserType {..} => "Insert this text once",
            Action::BrowserKey {..} => "Send this key once",
            _ => return None,
        };
        let approve = r.live.clone();
        let stop = r.live.clone();
        let mut body = div().flex().flex_col().min_h_0().min_w_0().flex_1().gap_2().p_2()
            .child(div().id("ordinary.browser.review.heading").role(Role::Heading)
                .child("Review a Muse browser request"))
            .child(div().id("ordinary.browser.review.details").max_h(px(if preview.pixels.is_some(){190.}else{510.})).min_h_0().overflow_y_scroll()
                .aria_label(preview.description.clone()).child(preview.description.clone()));
        if let Some(photo) = preview.pixels.as_ref() {
            body = body.child(div().id("ordinary.browser.review.photo").role(Role::Image)
                .aria_label("Page image to share").flex_1().min_h_0().w_full()
                .child(img(photo.clone()).size_full().object_fit(ObjectFit::Contain)));
        }
        Some(body.child(div().flex().flex_wrap().gap_2().items_center()
            .child(self.decline_page_button(r, cx))
            .child(Button::new("ordinary.browser.review.stop").label("Stop Muse requests")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if v.pending_browser(&stop) {
                        v.session_browser.revoke_request_consent();
                        v.finish_browser_review("Muse requests stopped for this browser.", cx);
                    }
                })))
            .child(Button::new("ordinary.browser.review.approve").label(label)
                .on_activate(!approve.load(Ordering::Acquire), cx.listener(move |v, _, w, cx| v.approve_page(&approve, w, cx))))))
    }
}
