impl OrdinaryStartupView {
    fn assist_current(&self, attempt: u64, serial: u64) -> bool {
        let live = &self.local_cli.live;
        let assist = &live.desktop;
        self.tool_review_available(attempt) && assist.connected && !assist.stopped && assist.serial == serial
            && assist.review.as_ref().is_some_and(|review| review.live.load(Ordering::Acquire)
                && live.owners.as_ref().is_some_and(|o| belongs(o, &review.request)))
    }

    fn decline_desktop_read(&mut self, attempt: u64, serial: u64, cx: &mut Context<Self>) {
        if self.local_cli.attempt != attempt || self.local_cli.live.desktop.serial != serial { return; }
        let desktop = &mut self.local_cli.live.desktop;
        if desktop.review.as_ref().is_some_and(|r| r.sending && changes_desktop(r.request.action())) {
            self.status = "Stopped the request. The action may already have happened. Check the target app and do not repeat it.".into();
        }
        if desktop.review.as_ref().is_some_and(|review| !review.live.load(Ordering::Acquire) || review.sending) {
            desktop.stop();
        } else {
            desktop.review = None;
        }
        cx.notify();
    }

    fn prepare_desktop_read(&mut self, attempt: u64, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || !self.assist_current(attempt, serial) { return; }
        let assist = &mut self.local_cli.live.desktop;
        let registered_apps = assist.allow_launch;
        let Some(review) = &mut assist.review else { return };
        if review.preparing || review.sending || review.preview.is_some() { return; }
        let directory = std::mem::take(&mut assist.directory);
        let request = review.request.clone();
        let live = review.live.clone();
        let profile = self.saved.profile.clone();
        review.preparing = true;
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(15);
            let current = || live.load(Ordering::Acquire) && request.current() && Instant::now() < until;
            prepare(profile, &request, directory, &current, registered_apps)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if !w.is_visible() || !v.assist_current(attempt, serial) {
                    v.decline_desktop_read(attempt, serial, cx);
                    return;
                }
                let assist = &mut v.local_cli.live.desktop;
                match result {
                    Ok(preview) => {
                        if let Some(review) = &mut assist.review {
                            review.preparing = false;
                            review.preview = Some(preview);
                        }
                    }
                    Err(_) => {
                        assist.revoke();
                        v.status = "Desktop Assist couldn’t safely preview that request. Nothing was shared. Request a fresh list of running apps.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn approve_desktop_read(&mut self, attempt: u64, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || !self.assist_current(attempt, serial) { return; }
        if self.local_cli.live.desktop.review.as_ref().is_some_and(|review| changes_desktop(review.request.action())) {
            self.approve_desktop_action(attempt, serial, w, cx);
            return;
        }
        let Some(review) = self.local_cli.live.desktop.review.as_mut() else { return };
        let Some(preview) = review.preview.take() else { return };
        review.sending = true;
        let request = review.request.clone();
        let live = review.live.clone();
        let job = cx.background_executor().spawn(async move {
            // Check the policy and window again, returning only the original
            // payload. Never capture a second frame on the user's approval.
            if preview.valid_for(&request, &live) { Some((preview.directory, preview.value)) }
            else { None }
        });
        cx.spawn_in(w, async move |view, cx| {
            let validated = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if !w.is_visible() || !w.is_window_active() || !v.assist_current(attempt, serial) {
                    v.decline_desktop_read(attempt, serial, cx);
                    return;
                }
                let assist = &mut v.local_cli.live.desktop;
                let Some(review) = assist.review.take() else { return };
                if !review.live.swap(false, Ordering::AcqRel) {
                    assist.stop();
                    cx.notify();
                    return;
                }
                let request = review.request.clone();
                drop(review);
                if let (Some((directory, value)), Ok(request)) = (validated, Arc::try_unwrap(request)) {
                    assist.directory = directory;
                    request.respond(Ok(value));
                } else {
                    assist.revoke();
                    v.status = "Window or permissions changed. Review a new Desktop Assist request.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
