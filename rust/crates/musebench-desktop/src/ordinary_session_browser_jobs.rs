impl OrdinaryStartupView {
    pub(super) fn browser_input_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = &self.session_browser;
        if !b.requests_enabled { return None; }
        let enabled = b.input_enabled;
        let signal = b.status.clone();
        let controls=b.controls.clone();
        let consent=b.consent.clone();
        let target=b.visible_target;
        let authority=self.browser_consent_stamp();
        let epoch=b.status.borrow().epoch;
        Some(Button::new("ordinary.browser.input.consent")
            .label(if enabled { "Stop page input" } else { "Review page input" })
            .on_activate(!enabled && (b.request.is_some() || !self.request_page_ready() || target.is_none() || authority.is_none()), cx.listener(move |v, _, w, cx| {
                if !Rc::ptr_eq(&signal, &v.session_browser.status)
                    || !Rc::ptr_eq(&controls,&v.session_browser.controls)
                    || !Rc::ptr_eq(&consent,&v.session_browser.consent)
                    || v.session_browser.input_enabled != enabled { return; }
                if enabled {
                    v.session_browser.revoke_input_consent();
                    v.finish_browser_review("Page input stopped. Inspect the page before retrying any action.", cx);
                } else if v.session_browser.requests_enabled && v.consent_context_current(w,cx,target,&authority,epoch)
                {
                    v.session_browser.input_enabled = true;
                    v.session_browser.consent=Rc::new(());
                    v.session_browser.message = "Muse can request clicks, typing, scrolling and keys. Each action needs your review.".into();
                    cx.notify();
                }
            })).into_any_element())
    }

    fn preview_browser_action(&mut self, ticket: Arc<AtomicBool>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_browser(&ticket) || !self.review_valid(w, cx) { return; }
        let b = &mut self.session_browser;
        let Some(r) = b.request.as_mut() else { return };
        if r.capturing || r.preview.is_some() || r.submitting { return; }
        if matches!(r.request.action(), Action::BrowserCapture) { return self.preview_page(ticket, w, cx); }
        let Some(web) = b.web.clone() else { return };
        let Some(bounds) = notes::geometry(web.read(cx)) else { return };
        let entries = if input_action(r.request.action()) {
            if !b.input_enabled || b.elements.as_ref().is_none_or(|e| !e.accepts(&r.request, bounds)) {
                self.finish_browser_review("This reference expired. Inspect the page again.", cx);
                return;
            }
            b.elements.clone()
        } else { None };
        let action = r.request.action().clone();
        let site = r.page.clone();
        let session = r.request.session_id().to_owned();
        let turn = r.request.turn_id().to_owned();
        let raw = web.read(cx).raw().webview();
        r.capturing = true;
        cx.spawn_in(w, async move |view, cx| {
            let page = Page::new(raw, view.clone(), cx, ticket.clone(), bounds, false);
            let preview = if let Some(entries) = entries {
                preview_input(&page, &action, &site, &entries).await
            } else {
                read_elements(&page, &action, site, session, turn, bounds).await
            };
            let _ = view.update_in(cx, |v, w, cx| {
                if !v.pending_browser(&ticket) { return; }
                let Some(result) = preview.ok().filter(|_| v.review_valid(w, cx)
                    && notes::geometry(web.read(cx)) == Some(bounds)) else {
                    v.finish_browser_review("The requested elements could not be verified. Inspect the current page again.", cx);
                    return;
                };
                if web.read(cx).set_visible(false).is_err() {
                    v.finish_browser_review("This preview could not be opened.", cx);
                    return;
                }
                if let Some(r) = &mut v.session_browser.request {
                    r.capturing = false;
                    r.preview = Some(result.preview);
                    r.target = result.target;
                    r.staged = result.staged;
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn submit_browser_input(&mut self, ticket: Arc<AtomicBool>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_browser(&ticket) || !self.review_valid(w, cx) { return; }
        let b = &mut self.session_browser;
        let Some(web) = b.web.as_ref() else { return };
        let Some(r) = b.request.as_mut() else { return };
        if r.submitting || r.capturing || r.preview.is_none() || r.approved_until.is_none() || !input_action(r.request.action()) { return; }
        let Some(bounds) = notes::geometry(web.read(cx)) else { return };
        if !b.input_enabled || b.elements.as_ref().is_none_or(|entries| !entries.accepts(&r.request, bounds)) {
            self.finish_browser_review("The page changed. Nothing was submitted.", cx);
            return;
        }
        // Consume the whole reference set before the first protocol write.
        // An uncertain action must never be retried with the same IDs.
        b.elements = None;
        b.status.borrow_mut().elements_live = None;
        let Some(approved) = r.preview.take() else { return };
        r.approved_until=None;
        let raw = web.read(cx).raw().webview();
        let target = r.target.take();
        let action = r.request.action().clone();
        r.submitting = true;
        cx.spawn_in(w, async move |view, cx| {
            let page = Page::new(raw, view.clone(), cx, ticket.clone(), bounds, true);
            let outcome = input::submit(&page, &action, target.as_ref()).await;
            let _ = view.update_in(cx, |v, w, cx| {
                if !v.pending_browser(&ticket) { return; }
                let confirmed = outcome.is_ok() && v.review_valid(w, cx)
                    && v.session_browser.web.as_ref().and_then(|web| notes::geometry(web.read(cx))) == Some(bounds);
                let b = &mut v.session_browser;
                let Some(r) = b.request.take() else { return };
                b.status.borrow_mut().notes_live = None;
                if r.live.swap(false, Ordering::AcqRel) && confirmed {
                    r.request.respond(Ok(approved.value));
                    b.message = "Sent the approved input. A new inspection is required for more input.".into();
                } else {
                    r.request.respond(Err("The action was not confirmed. Inspect the current page before retrying."));
                    b.message = "The action was not confirmed. Check the page before trying again.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
