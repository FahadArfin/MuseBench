#[derive(Clone,Copy)]
enum Operation { Go, Back, Forward, Reload, Stop, Hide, Close, Annotate, FindElements, Width(usize) }
// Exclude credentials, query strings, fragments and common auth routes.
// Paths can still contain private identifiers. Always show the exact destination.
fn reviewable_browser_page(raw: &str) -> bool {
    let Some(url) = security::web_url(raw, 512) else { return false };
    let Some(host) = url.domain() else { return false };
    let host = host.trim_end_matches('.');
    url.as_str() == raw && url.scheme() == "https" && url.port().is_none()
        && url.query().is_none() && url.fragment().is_none()
        && host.contains('.') && ![".localhost", ".local", ".internal", ".home", ".lan"]
            .iter().any(|suffix| host.ends_with(suffix))
        && url.path().bytes().all(|b| b.is_ascii_alphanumeric() || b"/._~-".contains(&b))
        && !raw.to_ascii_lowercase().split(['/', '.', '-', '_']).any(|part|
            part.len() > 48 || matches!(part, "oauth" | "oauth2" | "auth" | "authorize" |
                "callback" | "signin" | "login" | "token" | "reset" | "invite" | "sso"))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn session_external_review_excludes_private_destinations() {
    assert!(reviewable_browser_page("https://docs.example.com/start-here"));
    for bad in ["http://example.org/", "https://127.0.0.1/", "https://dev.local/",
        "https://example.org/?key=foo", "https://example.org/#token", "https://example.org/oauth/callback",
        "https://example.org/%61uth", "https://user@example.org/", "https://example.org:444/"] {
        assert!(!reviewable_browser_page(bad));
    }
}

const WIDTHS:[usize;3]=[0,768,390];

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn session_browser_open(&self)->bool {
        self.session_browser.active() || self.session_browser.closing && self.session_browser.owner.is_some()
    }
    pub(in crate::ordinary_startup_view) fn session_browser_retained(&self)->bool {
        self.session_browser.retained()
    }
    fn session_browser_current(&self)->bool{
        self.session_browser.active() && !self.session_browser.restoring && self.session_browser_bound()
    }
    fn session_browser_bound(&self)->bool{
        self.section==Section::Code && !self.closing && !self.opening && !self.session_browser.closing
            && self.document_viewer.is_none() && !self.has_full_view()
            && self.session_browser.owner.is_some() && self.session_browser.owner==self.selected
            && self.selected==self.saved.sidebar.active
            && (!self.project_preview.active() || self.session_browser.retained()
                && self.session_browser.owner.as_ref().is_some_and(|owner|self.project_preview.owned_by(owner)))
    }
    pub(in crate::ordinary_startup_view) fn session_browser_route(&self, w: &Window, cx: &App) -> Option<browser_handoff::BrowserRoute> {
        let pane = &self.session_browser;
        if !self.session_browser_current() || self.project_preview.active()
            || self.temporary_chat.open() || self.context_review_open()
            || pane.external_review.is_some() || pane.requests_enabled || pane.input_enabled
            || pane.elements.is_some() || !pane.settled_document(cx)
            || !reviewable_browser_page(&pane.shown_url)
            || !pane.verified_visible_target(cx)?.window_current(w)
        { return None; }
        let view = pane.web.as_ref()?;
        let native = view.read(cx);
        Some(browser_handoff::BrowserRoute {
            view: view.clone(), controller: native.raw().controller(), navigation: pane.epoch, generation: pane.epoch,
            retained: Some((pane.controls.clone(), pane.consent.clone())), target: pane.focus_scope.as_ref()?.clone(),
        })
    }

    fn browser_reopen_allowed(&self,w:&Window)->bool {
        self.session_browser_bound() && !self.browser_entry_busy() && !self.temporary_chat.open()
            && w.is_window_active() && w.is_visible()
            && !self.plan.open() && !self.organizing() && !self.gallery.open()
            && !self.workspace_tools_open() && !self.project_preview.active()
            && self.feedback.is_none() && !self.context_review_open() && self.palette.is_none()
    }
    pub(in crate::ordinary_startup_view) fn reconcile_session_browser(&mut self,cx:&mut Context<Self>) {
        if self.session_browser.owner.is_some() && !self.session_browser_bound() {
            self.keyboard.browser_handoff = None;
            self.session_browser.close(cx);
        }
    }
    pub(in crate::ordinary_startup_view) fn retain_browser_for_project_preview(&mut self,owner:&Selection,cx:&mut Context<Self>)->bool {
        if self.project_preview.active() || !self.session_browser_retained() || !self.session_browser_bound()
            || self.session_browser.owner.as_ref()!=Some(owner) || self.saved.profile.revalidate().is_err() {return false;}
        let browser=&mut self.session_browser;
        if browser.restoring || browser.requests_enabled || browser.input_enabled
            || browser.request.is_some() || browser.elements.is_some() || browser.external_review.is_some()
            || !browser.settled_document(cx) || !browser.hidden_native(cx) {return false;}
        // Invalidate any old chat controls before mounting the independent
        // project preview. The existing browser watcher keeps checking the
        // retained owner and native visibility for the life of the preview.
        browser.revoke_browser_controls();
        true
    }
    pub(in crate::ordinary_startup_view) fn leave_session_browser(&mut self,cx:&mut Context<Self>)->bool {
        if self.session_browser.owner.is_none() {return true;}
        if self.session_browser.notes.editing() {
            self.status="Finish or discard the browser note first.".into();
            cx.notify();
            return false;
        }
        self.keyboard.browser_handoff = None;
        let ready=self.session_browser.close(cx);
        if !ready {self.status="Closing the chat browser…".into();}
        cx.notify();
        ready
    }
    pub(in crate::ordinary_startup_view) fn session_browser_button(&self,cx:&mut Context<Self>)->Option<AnyElement> {
        if self.session_browser_retained() {
            let signal = self.session_browser.status.clone();
            let token = self.session_browser.controls.clone();
            let owner = self.selected.clone();
            let blocked = !self.session_browser_bound() || self.browser_entry_busy()
                || self.temporary_chat.open() || self.session_browser.closing;
            let close_signal = signal.clone();
            let close_token = token.clone();
            let close_owner = owner.clone();
            return Some(div().flex().flex_wrap().gap_1()
                .child(Button::new("ordinary.browser.reopen").label("Reopen chat browser")
                    .on_activate(blocked, cx.listener(move|v,_,w,cx| {
                        if v.selected == owner && Rc::ptr_eq(&signal, &v.session_browser.status)
                            && Rc::ptr_eq(&token, &v.session_browser.controls) {
                            v.reopen_session_browser(w,cx);
                        }
                    })))
                .child(Button::new("ordinary.browser.close-hidden").label("Close hidden chat browser")
                    .on_activate(!self.session_browser_bound() || self.session_browser.closing,cx.listener(move|v,_,w,cx| {
                        if v.selected != close_owner || !v.session_browser_bound()
                            || !v.session_browser_retained()
                            || !Rc::ptr_eq(&close_signal, &v.session_browser.status)
                            || !Rc::ptr_eq(&close_token, &v.session_browser.controls) {return;}
                        if v.leave_session_browser(cx) {v.status="Chat browser closed.".into();}
                        else {v.watch_session_browser(w,cx);}
                        cx.notify();
                    }))).into_any_element());
        }
        self.session_browser_entry(None,cx)
    }
    fn reopen_session_browser(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        if !self.session_browser_retained() || !self.browser_reopen_allowed(w) {return;}
        if self.composer.needs_review(w,cx) || self.prompt_queue.dirty(w,cx) {
            self.status = "Save or discard the draft before reopening the chat browser.".into();
            cx.notify();
            return;
        }
        if !self.session_browser.restore_for_chat(cx) {
            self.status = "The private chat browser could not be restored.".into();
            self.watch_session_browser(w,cx);
            cx.notify();
            return;
        }
        // The mounted viewport owns the actual rectangle and releases native
        // visibility only after placement and the same owner checks succeed.
        self.watch_session_browser(w,cx);
        cx.notify();
    }
    pub(in crate::ordinary_startup_view) fn session_browser_entry(&self,query:Option<String>,cx:&mut Context<Self>)->Option<AnyElement> {
        let selection=self.selected.clone();
        let target=query.as_deref().and_then(security::explicit_search);
        let (id,label)=if query.is_some() {
            ("ordinary.history.google","Review Google search in chat browser")
        } else { ("ordinary.browser.open","Chat browser") };
        let disabled=self.session_browser.owner.is_some() || (query.is_some() && target.is_none()) || self.browser_entry_busy() || selection.as_ref().is_none_or(|s|s.task_id.is_none())
            || selection!=self.saved.sidebar.active || self.temporary_chat.open();
        let entry = if query.is_none() && !self.chat_tools_expanded {
            use gpui_kit::component::button::ButtonVariants as _;
            Button::new(id).ghost().icon(ShellIcon::Globe).accessibility_label(label)
                .tooltip("Open browser or preview project HTML")
        } else { Button::new(id).label(label) };
        Some(entry.on_activate(disabled,
            cx.listener(move|v,_,w,cx|{
                if let Some(expected)=&query {
                    if target.is_none() || !v.current_chat_query(expected,w,cx) {return;}
                }
                if selection!=v.selected || v.section!=Section::Code || v.browser_entry_busy() || v.temporary_chat.open()
                    || v.session_browser.owner.is_some() || v.selected!=v.saved.sidebar.active || !v.allow_native_navigation(w,cx) {return;}
                let address=cx.new(|cx|InputState::new(w,cx).placeholder("Search or enter a website address")
                    .validate(|s,_|s.encode_utf16().count()<=4096 && !s.chars().any(char::is_control)));
                let watch=cx.subscribe_in(&address,w,|v,field,event,w,cx|{
                    if matches!(event,InputEvent::PressEnter{secondary:false,shift:false})
                        && v.session_browser.field.as_ref().is_some_and(|(input,_)|input==field) {
                        v.session_operation(Operation::Go,w,cx);
                    }
                });
                if let Some(url)=&target {
                    address.update(cx,|input,cx|input.set_value(url.clone(),w,cx));
                }
                address.read(cx).focus_handle(cx).focus(w,cx);
                v.session_browser=SessionBrowser{owner:selection.clone(),field:Some((address,watch)),
                    focus_scope:Some(cx.focus_handle()),..Default::default()};
                v.status="Private chat browser. Searches go to Google. A website opens only when you choose Go.".into();
                cx.notify();
            })).into_any_element())
    }

    fn watch_session_browser(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if self.session_browser.polling {return;}
        self.session_browser.polling=true;
        let signal=self.session_browser.status.clone();
        cx.spawn_in(w,async move|view,cx|{
            let mut delay=16;
            loop {
                cx.background_executor().timer(Duration::from_millis(delay)).await;
                let next=view.update_in(cx,|v,w,cx|{
                    if !Rc::ptr_eq(&signal,&v.session_browser.status) {return None;}
                    if !v.session_browser_bound() {v.session_browser.closing=true;}
                    if v.session_browser_current() {v.reconcile_browser_review(w,cx);}
                    v.sync_browser_handoff(w, cx);
                    let pane=&mut v.session_browser;
                    if pane.tick(&v.saved.profile,w,cx) {
                        if pane.owner.is_none() {
                            v.status=if pane.message.starts_with("Browser closed because") {pane.message.clone()}
                                else {"Returned to chat.".into()};
                        }
                        cx.notify();
                    }
                    // Close drops the controller before Windows finishes the browser process.
                    // Keep ticking until the drain releases the owner and redraws Code.
                    if pane.owner.is_none() || (!pane.closing && pane.web.is_none()
                        && pane.creating.is_none() && !pane.preparing) {
                        pane.polling=false;
                        return None;
                    }
                    Some(if pane.creating.is_some(){16}
                        else if pane.closing && pane.drain.delayed() {350}
                        else if pane.closing {60}
                        else{120})
                });
                let Ok(Some(ms))=next else{break};
                delay=ms;
            }
        }).detach();
    }
    fn session_operation(&mut self,op:Operation,w:&mut Window,cx:&mut Context<Self>) {
        if !self.session_browser_current() || self.session_browser.notes.editing() || self.session_browser.request.is_some() {return;}
        self.session_browser.external_review=None;
        match op {
            Operation::Hide=>{
                let previous=w.focused(cx);
                let restore_focus=previous.is_none() || self.session_browser.focus_scope.as_ref()
                    .is_some_and(|scope|scope.contains_focused(w,cx));
                if self.session_browser.hide_for_chat(cx) {
                    if restore_focus {
                        let view = cx.weak_entity();
                        let token = self.session_browser.controls.clone();
                        let signal = self.session_browser.status.clone();
                        let owner = self.selected.clone();
                        // A next-frame callback runs before drawing. Wait for
                        // the chat composer to be mounted in the focus tree.
                        w.on_next_frame(move |w, _| {
                            w.on_next_frame(move |w,cx| {
                                let _ = view.update(cx, |v,cx| {
                                    if !v.session_browser_retained() || !v.session_browser_bound()
                                        || v.selected!=owner || !Rc::ptr_eq(&signal,&v.session_browser.status)
                                        || !Rc::ptr_eq(&token,&v.session_browser.controls)
                                        || !w.is_visible() || !w.is_window_active() || v.busy()
                                        || !v.can_toggle_chat_focus() || v.temporary_chat.open()
                                        || v.palette.is_some() || native_composition()
                                        || v.composer.composing(w,cx) || v.prompt_queue.composing(w,cx)
                                        || w.focused(cx).is_some_and(|f|Some(&f)!=previous.as_ref())
                                    {return;}
                                    if let Some(focus)=v.composer.focus_input(cx) {
                                        focus.focus(w,cx);
                                        if focus.contains_focused(w,cx) {w.notify_text_selection_changed(&focus);}
                                    }
                                });
                            });
                        });
                    }
                    self.status="Chat browser hidden. Reopen it from this chat.".into();
                } else {
                    self.status="Could not hide the browser. Wait for its current action or close it.".into();
                }
                self.watch_session_browser(w,cx);
                cx.notify();
                return;
            }
            Operation::Close=>{
                if self.leave_session_browser(cx) {self.status="Returned to chat.".into();}
                else {self.watch_session_browser(w,cx);}
                return;
            }
            Operation::Annotate=>{
                if !self.busy() {self.begin_browser_notes(w,cx);}
                return;
            }
            Operation::FindElements=>{
                if !self.busy() && w.is_visible() && w.is_window_active() {self.begin_browser_element_notes(w,cx);}
                return;
            }
            Operation::Width(n) if n<WIDTHS.len()=>{self.session_browser.size=n;cx.notify();return;}
            _=>{}
        }
        let pane=&mut self.session_browser;
        if pane.preparing || pane.creating.is_some() || pane.initial.is_some(){return;}
        let destination=if matches!(op,Operation::Go) {
            let Some((address,_))=&pane.field else{return};
            if address.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
            let Some(target)=security::address(&address.read(cx).value()) else{
                pane.message="Enter a search or an HTTP or HTTPS address without credentials.".into();
                cx.notify();return;
            };
            Some(target)
        }else{None};
        if let Some(view)=&pane.web {
            if !pane.status.borrow().ready(){return;}
            let web=view.read(cx).raw().webview();
            let result=unsafe{match op {
                Operation::Go=>web.Navigate(&HSTRING::from(destination.as_deref().unwrap_or_default())),
                Operation::Reload=>web.Reload(),
                Operation::Stop=>web.Stop(),
                Operation::Back=>web.GoBack(),
                Operation::Forward=>web.GoForward(),
                _=>return,
            }};
            pane.message=if result.is_err(){"The browser could not complete that navigation.".into()}else{String::new()};
            cx.notify();
            return;
        }
        let Some(target)=destination else{return};
        let Some(owner)=pane.owner.clone() else{return};
        let Some(task)=owner.task_id else{return};
        pane.preparing=true;
        pane.message="Preparing an isolated browser for this chat…".into();
        pane.initial=Some((target,Instant::now()));
        let profile=self.saved.profile.clone();
        let signal=pane.status.clone();
        let job=cx.background_executor().spawn(async move{
            PersonalPartition::for_chat(&profile,&owner.project_id,&task)
        });
        cx.spawn_in(w,async move|view,cx|{
            let storage=job.await;
            let _=view.update_in(cx,|v,w,cx|{
                if !Rc::ptr_eq(&signal,&v.session_browser.status){return;}
                v.session_browser.preparing=false;
                if !v.session_browser_current() {
                    v.session_browser.close(cx);
                } else {
                    let pane=&mut v.session_browser;
                    pane.storage=storage.ok().map(Arc::new);
                    if pane.begin(v.saved.profile.clone(),w).is_err(){
                        pane.initial=None;
                        pane.message="The chat’s isolated browser storage is unavailable.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        self.watch_session_browser(w,cx);
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn render_session_browser(&self,cx:&mut Context<Self>)->impl IntoElement {
        let pane=&self.session_browser;
        let mut panel=div().id("ordinary.browser.native.navigation").role(Role::Group)
            .aria_label("Chat browser controls. Ctrl+F6 returns here from an eligible browser page.")
            .flex().flex_1().min_h_0().min_w_0().flex_col().gap_2();
        if let Some(scope)=&pane.focus_scope {
            panel=panel.track_focus(&crate::accessibility::tab_target(scope, true))
                .border_1().border_color(cx.theme().border).focus_visible(|style| style.border_color(cx.theme().ring));
        }
        if pane.closing {return panel.child("Closing the chat browser…");}
        if pane.notes.editing() && !pane.notes.capturing() {return panel.child(self.browser_notes_panel(cx));}
        let Some((address,_))=&pane.field else{return panel;};
        if let Some(prompt)=self.browser_review_panel(cx) {return panel.child(prompt);}
        let state=pane.status.borrow();
        let ready=state.ready() && pane.initial.is_none() && pane.web.is_some();
        let pending=pane.preparing || pane.creating.is_some() || pane.initial.is_some();
        let button=|id:&'static str,label:&'static str,disabled:bool,op:Operation| {
            let signal=pane.status.clone();
            let token=pane.controls.clone();
            Button::new(id).label(label).on_activate(disabled || pane.restoring || pane.notes.editing() || pane.request.is_some(),
                cx.listener(move|v,_,w,cx|{
                    if Rc::ptr_eq(&signal,&v.session_browser.status) && Rc::ptr_eq(&token,&v.session_browser.controls) {
                        v.session_operation(op,w,cx);
                    }
                }))
        };
        let mut bar=div().flex().flex_wrap().gap_1()
            .child(button("ordinary.browser.hide","Hide browser and return to chat",!ready||pending||state.loading||state.failed,Operation::Hide))
            .child(button("ordinary.browser.close","Close browser and return",false,Operation::Close))
            .child(button("ordinary.browser.back","Back",!ready||!state.back,Operation::Back))
            .child(button("ordinary.browser.forward","Forward",!ready||!state.forward,Operation::Forward))
            .child(button("ordinary.browser.go","Go",pending,Operation::Go))
            .child(if state.loading {button("ordinary.browser.stop","Stop",!ready,Operation::Stop)}
                else {button("ordinary.browser.reload","Reload",!ready,Operation::Reload)})
            .child(button("ordinary.browser.annotate","Annotate page",self.busy()||!ready||state.failed||state.loading,Operation::Annotate))
            .child(button("ordinary.browser.elements","Find page elements",self.busy()||!ready||state.failed||state.loading,Operation::FindElements));
        for (i,id,name) in [(0,"ordinary.browser.full","Desktop"),(1,"ordinary.browser.tablet","Tablet"),(2,"ordinary.browser.mobile","Phone")] {
            bar=bar.child(button(id,name,pane.size==i,Operation::Width(i)));
        }
        if ready && !pane.restoring && !state.failed && !state.loading && !pane.notes.editing() && pane.request.is_none()
            && !self.busy() && reviewable_browser_page(&state.url) {
            let signal = pane.status.clone();
            let token = pane.controls.clone();
            let epoch = state.epoch;
            let address = state.url.clone();
            let review = pane.external_review.clone().filter(|r| r.0 == epoch && r.1 == address);
            let label = if review.is_some() { "Open in default browser" } else { "Review external link…" };
            if let Some(current) = review.clone() {
                let cancel = current.clone();
                let cancel_token = token.clone();
                panel = panel.child(div().flex().flex_col().min_w_0()
                    .child("Check the full address for private identifiers. Your browser may use another account and save this address.")
                    .child(div().id("ordinary.browser.external-address").overflow_x_scroll().child(current.1.clone())));
                bar = bar.child(Button::new("ordinary.browser.cancel-external").label("Cancel link")
                    .on_activate(false, cx.listener(move |v, _, _, cx| {
                        if v.session_browser_current() && Rc::ptr_eq(&cancel_token,&v.session_browser.controls)
                            && v.session_browser.external_review.as_ref().is_some_and(|r| Rc::ptr_eq(r, &cancel)) {
                            v.session_browser.external_review = None;
                            cx.notify();
                        }
                    })));
            }
            let id = if review.is_some() { "ordinary.browser.external-confirm" } else { "ordinary.browser.external-review" };
            bar = bar.child(Button::new(id).label(label).on_activate(false, cx.listener(move |v, _, w, cx| {
                if !w.is_visible() || !w.is_window_active() || !v.session_browser_current() || v.busy() { return; }
                let browser = &mut v.session_browser;
                if browser.notes.editing() || browser.request.is_some() || !Rc::ptr_eq(&signal, &browser.status)
                    || !Rc::ptr_eq(&token,&browser.controls) { return; }
                let Some(view) = &browser.web else { return };
                if notes::geometry(view.read(cx)).is_none() { return; }
                let web = view.read(cx).raw().webview();
                if security::current_source(&web).ok().as_ref() != Some(&address) { return; }
                {
                    let status = signal.borrow();
                    if !status.ready() || status.loading || status.failed || status.epoch != epoch || status.url != address { return; }
                }
                if let Some(expected) = &review {
                    if !browser.external_review.as_ref().is_some_and(|r| Rc::ptr_eq(r, expected)) { return; }
                    browser.external_review = None;
                    cx.open_url(&address);
                } else {
                    browser.external_review = Some(Rc::new((epoch, address.clone())));
                }
                cx.notify();
            })));
        }
        if !pane.restoring {
            if let Some(choice)=self.browser_request_button(cx) {bar=bar.child(choice);}
            if let Some(choice)=self.browser_input_button(cx) {bar=bar.child(choice);}
        }
        panel=panel.child(Input::new(address).aria_label("Browser address or search")
            .disabled(pending||pane.restoring||pane.notes.editing()||pane.request.is_some())).child(bar);
        if pane.web.is_none() && !pending && !pane.preparing && pane.creating.is_none() {
            panel = panel.child(div().flex().items_center().gap_2().p_2()
                .child(self.project_preview_button(self.busy(), cx))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child("Open project HTML, then choose Annotate page to mark changes.")));
        }
        let notice=if !pane.message.is_empty(){pane.message.clone()}
            else if pane.notes.capturing() {"Capturing the current page…".into()}
            else if state.failed {"That page could not be loaded.".into()}
            else if state.loading {"Loading page…".into()}
            else if state.url.is_empty() {"This browser is separate from Personal, billing and other chats.".into()}
            else {
                let origin=url::Url::parse(&state.url).ok().map(|u|u.origin().ascii_serialization()).unwrap_or_default();
                format!("{origin}  {}",state.title.chars().take(100).collect::<String>())
            };
        // The viewport must not move in response to a tool prompt. References
        // and captures are scoped to one exact WebView client rectangle.
        let line=div().id("ordinary.browser.request-strip").h(px(46.)).flex_none().overflow_y_scroll();
        if let Some(prompt)=self.browser_capture_prompt(cx) {
            panel=panel.child(line.child(prompt));
        } else if pane.notes.capturing() {
            let signal=pane.status.clone();
            panel=panel.child(line.child(div().flex().gap_2().items_center()
                .child(Button::new("ordinary.browser.cancel-capture").label("Cancel")
                    .on_activate(false,cx.listener(move|v,_,_,cx|{
                        if Rc::ptr_eq(&signal,&v.session_browser.status) && v.session_browser.notes.capturing() {
                            v.cancel_browser_note_capture(cx);
                        }
                    })))
                .child(div().id("ordinary.browser.status").role(Role::Status).aria_label(notice.clone()).child(notice))));
        } else {
            panel=panel.child(line.child(div().id("ordinary.browser.status").role(Role::Status).aria_label(notice.clone()).child(notice)));
        }
        if let Some(view)=pane.web.as_ref().filter(|_|ready) {
            let mut container=div().w_full().min_h_0().h_full().track_focus(&view.read(cx).focus_handle(cx));
            if WIDTHS[pane.size]>0 {container=container.max_w(px(WIDTHS[pane.size] as f32));}
            panel=panel.child(div().flex().flex_1().min_h_0().justify_center().child(container.child(geometry::Viewport{
                owner:cx.weak_entity(),view:view.clone(),signal:pane.status.clone(),token:pane.controls.clone(),
            })));
        }
        panel
    }
}
