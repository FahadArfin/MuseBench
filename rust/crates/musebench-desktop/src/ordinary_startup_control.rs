use super::*;
use gpui_kit::component::ThemeMode;
use musebench_platform::ordinary_profile::{
    OrdinaryControlDestination, OrdinaryControlRead, OrdinaryControlRelay, OrdinaryControlRequest,
    OrdinaryControlScope,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{json, Value};
use std::{cell::RefCell, rc::Rc, sync::Mutex};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic, IsWindowVisible},
};

#[path="ordinary_control_browser_image.rs"]
mod browser_image;
#[path = "ordinary_control_inspection.rs"]
mod shell_accessibility;
#[path = "inspection_projection.rs"]
mod projection;
use projection::{inspect_window, InspectedControl};

#[derive(Default)]
struct Presentation {
    revision: u64,
    paints: u64,
    status: Option<Value>,
    inspection: Option<Value>,
}
impl Presentation {
    fn invalidate(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.inspection = None;
        self.status = None;
    }

    fn accepts_paint(&self, revision: u64) -> bool {
        revision == self.revision && revision != u64::MAX
    }

    fn lookup(&self, read: OrdinaryControlRead) -> Option<Value> {
        let mut v = match read {
            OrdinaryControlRead::AppStatus => self.status.as_ref()?,
            OrdinaryControlRead::InspectUi => self.inspection.as_ref()?,
            OrdinaryControlRead::Diagnostics => return None,
        }
        .clone();
        v["revision"] = json!(self.revision);
        Some(v)
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn private_control_transition_invalidates_prior_layout_and_both_reads() {
    let mut state = Presentation {
        status: Some(json!({"route":"code"})),
        inspection: Some(json!({"controls":[]})),
        ..Default::default()
    };
    let prior = state.revision;
    assert!(state.accepts_paint(prior));
    assert!(state.lookup(OrdinaryControlRead::InspectUi).is_some());
    state.invalidate();
    assert!(state.lookup(OrdinaryControlRead::AppStatus).is_none());
    assert!(state.lookup(OrdinaryControlRead::InspectUi).is_none());
    assert!(!state.accepts_paint(prior));
    assert!(state.accepts_paint(state.revision));
    state.revision = u64::MAX;
    state.invalidate();
    assert!(!state.accepts_paint(u64::MAX));
}

#[derive(Default)]
pub(super) struct Session {
    #[cfg(feature="standalone")]
    tool_grant: Option<std::rc::Rc<std::cell::Cell<bool>>>,
    relay: Option<OrdinaryControlRelay>,
    presentation: Option<Arc<Mutex<Presentation>>>,
    transition: bool,
    scope: OrdinaryControlScope,
    configure: bool,
    include_personal: bool,
    share_chat: bool,
    message: String,
}
impl Session {
    pub(super) fn suspend_document_frame(&self) {
        if let Some(public) = &self.presentation {
            if let Ok(mut state) = public.lock() {
                state.invalidate();
            }
        }
    }
    fn stop(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        #[cfg(feature="standalone")]
        if let Some(lease)=self.tool_grant.take(){lease.set(false);}
        self.presentation.take();
        self.scope = OrdinaryControlScope::ReadOnly;
        self.configure = false;
        self.include_personal = false;
        self.share_chat = false;
        if let Some(relay) = self.relay.take() {
            relay.revoke();
            self.transition = true;
            let stopped = cx.background_executor().spawn(async move {
                drop(relay);
            });
            cx.spawn(async move |this, cx| {
                stopped.await;
                let _ = this.update(cx, |this, cx| {
                    this.app_control.transition = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }
}
pub(super) fn owned_visible(handle: isize) -> bool {
    let hwnd = HWND(handle as *mut _);
    let mut owner = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut owner)) != 0
            && owner == std::process::id()
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
    }
}
// PrintWindow is synchronous. Only one image job may remain outstanding even
// across relay timeouts, revocation or a newly authorized session.
fn bounded_capture(hwnd: isize, deadline: Instant) -> Option<Vec<u8>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    if Instant::now() >= deadline
        || ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return None;
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Release);
        }
    }
    let guard = Release;
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("MuseBench window image".into())
        .spawn(move || {
            let _guard = guard;
            if Instant::now() < deadline && owned_visible(hwnd) {
                let _ = send.try_send(crate::capture_windows::capture_client_jpeg(hwnd).ok());
            }
        })
        .ok()?;
    receive
        .recv_timeout(deadline.checked_duration_since(Instant::now())?)
        .ok()
        .flatten()
}
impl OrdinaryStartupView {
    pub(super) fn show_sidebar_projects(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.navigate_local_section(Section::Code, w, cx) { return false; }
        self.chat_library.dismiss();
        if self.chat_library.is_open() { return false; }
        self.chat_focus = false;
        self.projects_collapsed = false;
        if self.appearance.collapsed() {
            self.save_saved_appearance("sidebar", "show", w, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn navigate_local_section(
        &mut self,
        section: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let billing_route = section == Section::Appearance
            || (self.section == Section::Appearance && section == Section::Code);
        let hub_route=matches!((self.section,section),
            (Section::Code,Section::Overview)|(Section::Overview,Section::Code));
        let blocked = if hub_route {self.chat_selection_busy()}
            else {self.busy() && (!billing_route || self.billing_activity_blocks_navigation(cx))};
        if blocked || self.closing || self.opening || !self.allow_native_navigation(w, cx) {
            return false;
        }
        if section != self.section {
            self.work.revoke_transfer();
            #[cfg(feature="standalone")]
            self.personal_pins_export.revoke();
            self.dismiss_organizer();
            if let Some(pane)=self.spaces.as_mut(){pane.ui.hide_invitation();}
            self.settings_routes.reset(); self.customize.close();
        }
        if section == Section::Appearance { self.prepare_settings_search(w, cx); }
        self.keyboard.section_changed(self.section, section);
        self.section = section;
        if matches!(section, Section::Home) {
            self.read_code_directory(0, None, cx);
        }
        cx.notify();
        true
    }
    fn owns_control_session(&self, public: &Arc<Mutex<Presentation>>) -> bool {
        !self.closing
            && !self.opening
            && !self.has_full_view()
            && self.app_control.relay.as_ref().is_some_and(|r| r.running())
            && self
                .app_control
                .presentation
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, public))
    }

    fn private_text_visible(&self,cx:&App)->bool{
        #[cfg(feature = "standalone")]
        if self.palette.is_some() { return true; }
        self.private_workspace_visible(cx)
    }
    pub(super) fn private_workspace_visible(&self,cx:&App)->bool{
        if self.hosted_voice_pending() { return true; }
        if self.room_visible() || (self.section==Section::Work && self.studio.open) {return true;}
        if self.section == Section::Overview && self.overview.private_review(cx)
            || self.section == Section::Code && (self.navigation.linked.from_hub() || self.overview.handoff.is_some())
        {return true;}
        if self.project_text_editor_private() || self.guidance_private_visible(){return true;}
        if self.section == Section::Finance && self.finance.private_review_visible() { return true; }
        if self.private_action_details_visible() || self.reviewing_image_files() || self.reviewing_paste_text() || self.reply_comparison_private()
            || self.sites.as_ref().is_some_and(|s| s.generation.active() || s.hosting_private()) {return true;}
        if self.section == Section::Work && (self.work.rich_editor_visible() || self.work.image_job_private() || self.work.narration_private()) { return true; }
        if self.section == Section::Spaces
            && self.spaces.as_ref().is_some_and(|pane| pane.archive_private_preview() || pane.recovery_private_preview(cx) || pane.ui.private_discussion_visible(cx)) { return true; }
        if self.reviewing_controller_error() || self.local_guide_open() || self.navigation.private_terminal() {return true;}
        if self.context_review_open() || self.navigation.folder_review.is_some()
            || self.section == Section::Code && self.chat_library.private_library_visible() { return true; }
        #[cfg(feature="standalone")]
        if self.personal_browser.profile_private() || self.personal_browser.history_search_open()
            || (self.section == Section::Personal && self.personal_browser.home_draft_private(cx)) {return true;}
        self.section == Section::Imports || self.temporary_chat.open() || self.gallery.open() || self.session_browser_open() || self.plan.open() || self.project_preview.active() || self.feedback.is_some() || self.workspace_tools_open()
            || self.lesson_source_visible() || self.prompt_queue.private_review_visible() || self.reviewing_question_text()
            || (self.section == Section::PromptShelf && self.shelf.private_review_visible()) || self.reviewing_tool_data() || self.customize.hook_private() || self.customize.skill_private()
            || self.project_apps_private() || self.history_tools.share_private() || self.history_tools.dataset_private() || self.history_tools.recall_active() || self.customize.discovery_private() || self.customize.server_private() || self.customize.plugin_private() || self.customize.inspect_private() || self.reviewing_hook_commands()
            || self.settings_routes.private_input_visible() || self.section==Section::Spaces
            && self.spaces.as_ref().is_some_and(|pane|pane.ui.secret_visible(cx))
    }
    fn capture_scene(&self, cx: &App) -> browser_image::Scene {
        use browser_image::Scene;
        if self.private_text_visible(cx){return Scene::Unavailable;}
        #[cfg(feature = "standalone")]
        if self.section == Section::Personal && self.personal_browser.control_status()["visible"] == true {
            return self.personal_browser.capture_surface(cx).map_or(Scene::Unavailable, Scene::Browser);
        }
        if let Some(sites) = self.sites.as_ref().filter(|state| state.preview.active()) {
            if self.section != Section::Sites { return Scene::Unavailable; }
            return sites.preview.capture_surface(cx).map_or(Scene::Unavailable, Scene::Browser);
        }
        Scene::Shell
    }
    fn owns_control_frame(
        &self,
        public: &Arc<Mutex<Presentation>>,
        hwnd: isize,
        w: &Window,
        cx:&App,
    ) -> bool {
        !self.private_text_visible(cx) && self.document_viewer.is_none() && self.owns_control_session(public) && w.is_visible() && owned_visible(hwnd)
    }
    fn control_navigate(
        &mut self,
        destination: OrdinaryControlDestination,
        _deadline: Instant,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use OrdinaryControlDestination as D;
        let target = match destination {
            D::Settings(category) => return self.select_settings_category(category, w, cx),
            D::Customize(tab) => return self.select_customize_tab(tab, w, cx),
            D::CloseDialog if self.section == Section::Appearance => {
                if self.close_settings_reveals_personal()
                    && !self.app_control.scope.allows_navigation(D::Bot)
                {
                    return false;
                }
                return self.close_settings_route(w, cx);
            }
            D::CloseDialog => return !self.busy(),
            D::Bot | D::Chat | D::Ideas | D::Goals | D::PersonalTool(_) => {
                #[cfg(not(feature = "standalone"))]
                return false;
                #[cfg(feature = "standalone")]
                {
                    Section::Personal
                }
            }
            D::Code => Section::Code,
            D::CodeSchedules
                if self.selected.is_some() && self.selected == self.saved.sidebar.active =>
            {
                Section::Code
            }
            D::CodeSchedules => return false,
            D::Work => Section::Work,
        };
        if !self.navigate_local_section(target, w, cx) {
            return false;
        }
        match destination {
            #[cfg(feature = "standalone")]
            D::PersonalTool(id) => {
                if let Some(lease)=self.app_control.tool_grant.take(){lease.set(false);}
                let lease=std::rc::Rc::new(std::cell::Cell::new(true));
                self.app_control.tool_grant=Some(lease.clone());
                self.personal_browser.show_section(true, cx);
                self.open_personal_tool(id,lease,_deadline,w,cx)
            },
            #[cfg(feature = "standalone")]
            d if d.personal() => {
                let Some(selected) =
                    musebench_core::personal::PersonalDestination::from_id(d.name())
                else {
                    return false;
                };
                self.personal_browser.show_section(true, cx);
                self.select_personal(selected, w, cx);
                self.personal_browser.control_status()["destination"] == d.name()
            }
            D::CodeSchedules => self.show_schedule_list(true, w, cx),
            D::Code if self.schedules_visible() => self.show_schedule_list(false, w, cx),
            _ => true,
        }
    }
    #[cfg(all(test, feature = "standalone"))]
    pub(super) fn enable_private_fixture_control(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy() || self.selected != self.saved.sidebar.active {
            return false;
        }
        let Some(owner) = self.selected.as_ref() else {
            return false;
        };
        let Some(task) = owner.task_id.as_ref() else {
            return false;
        };
        let scope = OrdinaryControlScope::Workspace {
            personal: true,
            chat: Some((owner.project_id.clone(), task.clone())),
        };
        self.enable_control(scope, window, cx);
        self.app_control.transition || self.app_control.relay.is_some()
    }
    fn enable_control(
        &mut self,
        scope: OrdinaryControlScope,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_control.transition
            || self.app_control.relay.is_some()
            || self.has_full_view()
            || self.opening
            || self.closing
            || self.saved.inputs.worker().is_some()
        {
            return;
        }
        let Ok(raw) = HasWindowHandle::window_handle(w) else {
            return;
        };
        let RawWindowHandle::Win32(handle) = raw.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get();
        if !owned_visible(hwnd) {
            return;
        }
        self.app_control.transition = true;
        self.app_control.message.clear();
        let presentation = Arc::new(Mutex::new(Presentation::default()));
        let (sender, receiver) = async_channel::bounded::<(
            OrdinaryControlRequest,
            Instant,
            std::sync::mpsc::SyncSender<Option<Value>>,
        )>(1);
        let browser_sender={
            let (send,receive)=async_channel::bounded::<browser_image::Message>(1);
            let grant=presentation.clone();
            cx.spawn_in(w,async move |this,cx|{
                let mut admitted_capture: Option<(Arc<()>, u64)> = None;
                while let Ok(request)=receive.recv().await {
                    if this.update_in(cx,|this,w,cx|{
                        // Capture only a public painted route, and release pixels
                        // only if that same inspected revision remains current.
                        // A rendered private review revokes the presentation even
                        // if the user leaves it before the final check.
                        let revision = if this.owns_control_frame(&grant,hwnd,w,cx) {
                            grant.lock().ok().and_then(|public| {
                                (public.status.is_some()
                                    && public.inspection.as_ref().and_then(|frame| frame["selection"]["route"].as_str()) == Some(this.control_route()))
                                    .then_some(public.revision)
                            })
                        } else { None };
                        let allowed = match &request {
                            browser_image::Message::Capture(_, ticket, _) => {
                                admitted_capture = revision.map(|revision| (ticket.clone(), revision));
                                revision.is_some()
                            }
                            browser_image::Message::Current(_, ticket, _, _) => {
                                admitted_capture.take().is_some_and(|(admitted, expected)| {
                                    Arc::ptr_eq(&admitted, ticket) && revision == Some(expected)
                                })
                            }
                        };
                        let scene = if allowed { this.capture_scene(cx) } else { browser_image::Scene::Unavailable };
                        browser_image::serve(request,hwnd,scene);
                    }).is_err(){break;}
                }
            }).detach();
            send
        };
        let public = presentation.clone();
        cx.spawn_in(w, async move |this, cx| {
            while let Ok((request, deadline, reply)) = receiver.recv().await {
                #[cfg(feature="standalone")]
                if let Some(value)=this.update_in(cx,|this,_,_|{
                    if this.ordinary_window_open(){return None;}
                    if Instant::now()>=deadline || !this.owns_control_session(&public){return Some(None);}
                    let result=match request{
                        OrdinaryControlRequest::Read(OrdinaryControlRead::AppStatus)=>Some(this.window_status()),
                        OrdinaryControlRequest::Read(OrdinaryControlRead::Diagnostics)=>Some(json!({"responsive":null,"visible":false,"minimized":false,
                            "engine":this.tray_status(),"controllerHasError":this.muse_requires_recovery()})),
                        _=>None,
                    };
                    Some(result)
                }).ok().flatten(){let _=reply.try_send(value);continue;}
                if matches!(request,OrdinaryControlRequest::Read(OrdinaryControlRead::Diagnostics)) {
                    let health=this.update_in(cx,|this,_,_|{
                        if Instant::now()>=deadline || !this.owns_control_session(&public) {return None;}
                        let window=HWND(hwnd as *mut _);
                        let mut owner=0;
                        unsafe {
                            if GetWindowThreadProcessId(window,Some(&mut owner))==0 || owner!=std::process::id() {return None;}
                            Some(json!({"responsive":true,"visible":IsWindowVisible(window).as_bool(),"minimized":IsIconic(window).as_bool(),
                                "controllerHasError":this.muse_requires_recovery(),"scope":"native window and current app-control session"}))
                        }
                    }).ok().flatten();
                    let _=reply.try_send(health);
                    continue;
                }
                let route = this.update_in(cx, |this, w, cx| {
                    if Instant::now() >= deadline || !this.owns_control_frame(&public, hwnd, w,cx) {
                        return None;
                    }
                    if let OrdinaryControlRequest::Navigate(destination) = request {
                        if !this.app_control.scope.allows_navigation(destination) { return None; }
                        if !this.control_navigate(destination, deadline,w,cx) { return None; }
                    }
                    Some(this.control_route())
                }).ok().flatten();
                let mut value = None;
                let mut previous_paint = None;
                if let Some(route) = route {
                    while Instant::now() < deadline {
                        let observed = this.update_in(cx, |this, w, cx| {
                            if !this.owns_control_frame(&public, hwnd, w,cx) || this.control_route() != route {
                                return Err(());
                            }
                            if matches!(request,OrdinaryControlRequest::Navigate(OrdinaryControlDestination::CodeSchedules)) && !this.schedules_loaded() {
                                return Ok(None);
                            }
                            let guard = public.lock().map_err(|_| ())?;
                            if guard.inspection.as_ref().map(|v| v["selection"]["route"].as_str()) != Some(Some(route)) {
                                return Ok(None);
                            }
                            if let OrdinaryControlRequest::Navigate(d)=request {
                                if let OrdinaryControlDestination::Settings(category)|OrdinaryControlDestination::Customize(category)=d {
                                    if guard.inspection.as_ref().and_then(|v|v["selection"]["section"].as_str())!=Some(category) {return Ok(None);}
                                }
                                if d.personal() {
                                    #[cfg(feature="standalone")]
                                    {
                                        if this.personal_browser.control_status()["destination"]!=d.personal_destination() {return Err(());}
                                        if let OrdinaryControlDestination::PersonalTool(tool)=d {
                                            match this.personal_browser.service_result(tool) { Some(true)=>(), Some(false)=>return Err(()), None=>return Ok(None) }
                                        }
                                    }
                                    let Some(status)=guard.status.as_ref() else {return Ok(None)};
                                    let pane=&status["personal"];
                                    if pane["hasError"]==true || pane["authenticating"]==true {return Err(());}
                                    if pane["destination"]!=d.personal_destination() || pane["documentReady"]!=true {return Ok(None);}
                                }
                            }
                            if let Some(status)=guard.status.as_ref() {
                                if status["selectedTaskId"].as_str()!=this.selected.as_ref().and_then(|o|o.task_id.as_deref()) ||
                                   status["selectedProjectId"].as_str()!=this.selected.as_ref().map(|o|o.project_id.as_str()) {
                                    return Ok(None);
                                }
                            }
                            Ok(match request {
                                OrdinaryControlRequest::Read(read) => guard.lookup(read),
                                OrdinaryControlRequest::Screenshot => None,
                                OrdinaryControlRequest::Navigate(_) => {
                                    let mut snapshot = guard.lookup(OrdinaryControlRead::InspectUi).ok_or(())?;
                                    let stable = previous_paint.is_some_and(|(revision, paints)| revision == guard.revision && paints < guard.paints);
                                    snapshot["navigation"] = json!({"committed":true,"visualSettled":stable});
                                    if stable { Some(snapshot) } else {
                                        value = Some(snapshot);
                                        previous_paint = Some((guard.revision,guard.paints));
                                        cx.notify();
                                        None
                                    }
                                }
                            })
                        });
                        match observed {
                            Ok(Ok(Some(frame))) => { value = Some(frame); break; }
                            Ok(Ok(None)) => cx.background_executor().timer(Duration::from_millis(12)).await,
                            _ => { value = None; break; }
                        }
                    }
                }
                let _ = reply.try_send(value);
            }
        })
        .detach();
        let profile = self.saved.profile.clone();
        let retained_scope = scope.clone();
        let task = cx.background_executor().spawn(async move {
            OrdinaryControlRelay::enable_scoped(
                profile, scope,
                Arc::new(move |request, transport_deadline| {
                    let window = |request| {
                        let wait=if matches!(request,OrdinaryControlRequest::Navigate(d) if d.personal()){Duration::from_secs(5)} else {Duration::from_millis(950)};
                        let deadline = transport_deadline.checked_sub(Duration::from_millis(50))?.min(Instant::now()+wait);
                        let timeout = deadline.checked_duration_since(Instant::now())?;
                        let (reply, ready) = std::sync::mpsc::sync_channel(1);
                        sender.try_send((request, deadline, reply)).ok()?;
                        ready.recv_timeout(timeout).ok().flatten()
                    };
                    if matches!(request, OrdinaryControlRequest::Screenshot) {
                        let status=||window(OrdinaryControlRequest::Read(OrdinaryControlRead::AppStatus));
                        let before=status()?;
                        let image=browser_image::capture(hwnd,transport_deadline,&browser_sender)?;
                        let after=status()?;
                        if before["revision"]!=after["revision"] || before["windowGeneration"]!=after["windowGeneration"] {return None;}
                        use base64::Engine;
                        Some(json!({"type":"image","mimeType":"image/jpeg","data":base64::engine::general_purpose::STANDARD.encode(image)}))
                    } else if matches!(request,OrdinaryControlRequest::Read(OrdinaryControlRead::InspectUi)|OrdinaryControlRequest::Navigate(_)) {
                        let mut frame=window(request)?;
                        if let Some(end)=transport_deadline.checked_sub(Duration::from_millis(250)) {
                            if shell_accessibility::extend(hwnd,&mut frame,end.min(Instant::now()+Duration::from_millis(750))) {
                                let after=window(OrdinaryControlRequest::Read(OrdinaryControlRead::AppStatus))?;
                                if frame["revision"]!=after["revision"] || frame["windowGeneration"]!=after["windowGeneration"] {return None;}
                            }
                        }
                        Some(frame)
                    } else {
                        window(request)
                    }
                }),
            )
        });
        cx.spawn(async move |this, cx| {
            let relay = task.await;
            let _ =
                this.update(cx, |this, cx| {
                    this.app_control.transition = false;
                    match relay {
                        Ok(relay) if !this.closing && !this.opening && !this.has_full_view() => {
                            this.app_control.presentation = Some(presentation);
                            this.app_control.scope = retained_scope;
                            this.app_control.relay = Some(relay);
                        }
                        Ok(relay) => {
                            relay.revoke();
                            cx.background_executor()
                                .spawn(async move {
                                    drop(relay);
                                })
                                .detach();
                        }
                        Err(_) => this.app_control.message =
                            "App control could not create a private connection for this profile."
                                .into(),
                    }
                    cx.notify();
                });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn control_settings(&self, frame: &Frame, cx: &mut Context<Self>) -> Div {
        let enabled = self.app_control.relay.as_ref().is_some_and(|r| r.running());
        let pending = self.app_control.transition;
        let label = if enabled
            && matches!(
                self.app_control.scope,
                OrdinaryControlScope::Workspace { .. }
            ) {
            "Disable workspace app control"
        } else if enabled && matches!(self.app_control.scope, OrdinaryControlScope::WindowCapture) {
            "Disable app control and window images"
        } else if enabled
            && matches!(
                self.app_control.scope,
                OrdinaryControlScope::SelectedChat { .. }
            )
        {
            "Disable app control and chat sharing"
        } else if enabled && matches!(self.app_control.scope, OrdinaryControlScope::Navigation) {
            "Disable app control and navigation"
        } else if enabled {
            "Disable read-only app control"
        } else {
            "Enable read-only app control"
        };
        let id = "ordinary.control.toggle";
        let button = Button::new(id).label(label).on_activate(
            pending,
            cx.listener(move |this, _, w, cx| {
                if this.app_control.relay.is_some() {
                    this.app_control.stop(cx);
                    cx.notify();
                } else {
                    this.enable_control(OrdinaryControlScope::ReadOnly, w, cx);
                }
            }),
        );
        let mut form=div().flex().flex_col().gap_2()
            .child(frame.heading(div().id("ordinary.control.heading").role(Role::Heading).aria_label("App control").child("App control"),"ordinary.control.heading","App control"))
            .child("Allow tools running as your Windows account to read this window’s navigation, visible controls, health and saved chat titles until you turn this off or close MuseBench.")
            .child(frame.button(button,id,label.into(),pending,enabled));
        if enabled {
            #[cfg(feature = "standalone")]
            {
                let id = "ordinary.control.copy-connection";
                let label = "Copy app control configuration";
                let copy=Button::new(id).label(label).on_activate(pending,cx.listener(|this,_,_,cx|{
                    if !this.app_control.relay.as_ref().is_some_and(|r|r.running()) {return;}
                    match this.saved.profile.app_control_profile_path(){
                        Ok(profile)=>{
                            let config=json!({"command":this.saved.inputs.app_image(),"args":["--native-app-control-stdio","--data-dir",profile]});
                            if let Ok(text)=serde_json::to_string_pretty(&config) {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                this.app_control.message="App control configuration copied.".into();
                            }
                        }
                        Err(_)=>this.app_control.message="The path to this profile could not be verified.".into(),
                    }
                    cx.notify();
                }));
                form = form.child(frame.button(copy, id, label.into(), pending, false));
            }
            #[cfg(not(feature = "standalone"))]
            {
                form = form.child(
                    "Point the MuseBench stdio client at this profile’s source-data folder.",
                );
            }
        } else {
            let id = "ordinary.control.navigation";
            let label = "Enable app control with local navigation";
            let button = Button::new(id).label(label).on_activate(
                pending,
                cx.listener(|this, _, w, cx| {
                    this.enable_control(OrdinaryControlScope::Navigation, w, cx)
                }),
            );
            form = form
                .child("Also allow tools to open Code, scheduled chats, Work and Settings, and return from Settings.")
                .child(frame.button(button, id, label.into(), pending, false));
            let id = "ordinary.control.capture";
            let label = "Enable app control with window images";
            let capture = Button::new(id).label(label).on_activate(
                pending,
                cx.listener(|this, _, w, cx| {
                    this.enable_control(OrdinaryControlScope::WindowCapture, w, cx)
                }),
            );
            form=form.child("Allow tools to capture this MuseBench window, including any messages or account information on screen.")
                .child(frame.button(capture,id,label.into(),pending,false));
            if let Some(owner) = self
                .selected
                .clone()
                .filter(|o| o.task_id.is_some() && self.saved.sidebar.active.as_ref() == Some(o))
            {
                let id = "ordinary.control.share-chat";
                let label = "Enable app control with selected chat text";
                let button = Button::new(id).label(label).on_activate(
                    pending,
                    cx.listener(move |this, _, w, cx| {
                        if this.selected.as_ref() != Some(&owner)
                            || this.saved.sidebar.active.as_ref() != Some(&owner)
                        {
                            return;
                        }
                        if let Some(task) = owner.task_id.clone() {
                            this.enable_control(
                                OrdinaryControlScope::SelectedChat {
                                    project: owner.project_id.clone(),
                                    task,
                                },
                                w,
                                cx,
                            )
                        }
                    }),
                );
                form = form.child("Allow tools to read saved messages in the currently selected chat while it is selected.")
                    .child(frame.button(button,id,label.into(),pending,false));
            }
        }
        if !enabled {
            form = form.child(self.workspace_control_permissions(pending, frame, cx));
        }
        if !self.app_control.message.is_empty() {
            form = form.child(
                div()
                    .id("ordinary.control.error")
                    .role(Role::Status)
                    .aria_label(self.app_control.message.clone())
                    .child(self.app_control.message.clone()),
            );
        }
        form
    }
    fn workspace_control_permissions(
        &self,
        pending: bool,
        frame: &Frame,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let open = self.app_control.configure;
        let label = if open {
            "Hide workspace permissions"
        } else {
            "Choose combined permissions…"
        };
        let id = "ordinary.control.configure";
        let toggle = Button::new(id).label(label).on_activate(
            pending,
            cx.listener(move |this, _, _, cx| {
                this.app_control.configure = !open;
                if open {
                    this.app_control.include_personal = false;
                    this.app_control.share_chat = false;
                }
                cx.notify();
            }),
        );
        panel = panel.child(frame.button(toggle, id, label.into(), pending, open));
        if !open {
            return panel;
        }
        panel=panel.child("Allow tools to navigate locally and capture the visible MuseBench window. Images include the content on screen.");
        #[cfg(feature = "standalone")]
        {
            let id = "ordinary.control.include-personal";
            let on = self.app_control.include_personal;
            let label = if on {
                "Exclude Personal websites"
            } else {
                "Include Personal websites (Muse and Meta AI)"
            };
            let choice = Button::new(id).label(label).on_activate(
                pending,
                cx.listener(move |this, _, _, cx| {
                    this.app_control.include_personal = !on;
                    cx.notify();
                }),
            );
            panel = panel.child(frame.button(choice, id, label.into(), pending, on));
        }
        let owner = self
            .selected
            .as_ref()
            .filter(|o| Some(*o) == self.saved.sidebar.active.as_ref())
            .and_then(|o| Some((o.project_id.clone(), o.task_id.clone()?)));
        if let Some((_, task)) = &owner {
            if let Some(row) = self.saved.sidebar.known_tasks().find(|r| &r.id == task) {
                let on = self.app_control.share_chat;
                let label = format!(
                    "{} saved text from {}",
                    if on { "Exclude" } else { "Include" },
                    row.title
                );
                let id = "ordinary.control.include-current-chat";
                let choice = Button::new(id).label(label.clone()).on_activate(
                    pending,
                    cx.listener(move |this, _, _, cx| {
                        this.app_control.share_chat = !on;
                        cx.notify();
                    }),
                );
                panel = panel.child(frame.button(choice, id, label, pending, on));
            }
        }
        let id = "ordinary.control.enable-combined";
        let label = "Enable these permissions";
        let enable = Button::new(id).label(label).on_activate(
            pending,
            cx.listener(move |this, _, w, cx| {
                let chat = if this.app_control.share_chat {
                    let current = this
                        .selected
                        .as_ref()
                        .filter(|s| Some(*s) == this.saved.sidebar.active.as_ref())
                        .and_then(|s| Some((s.project_id.clone(), s.task_id.clone()?)));
                    if current.is_none() || current != owner {
                        return;
                    }
                    current
                } else {
                    None
                };
                this.enable_control(
                    OrdinaryControlScope::Workspace {
                        personal: this.app_control.include_personal,
                        chat,
                    },
                    w,
                    cx,
                );
            }),
        );
        panel.child(frame.button(enable, id, label.into(), pending, false))
    }
    fn control_route(&self) -> &'static str {
        match self.section {
            Section::Home => "home",
            Section::Overview => "project",
            Section::Imports => "imports",
            Section::Code if self.schedules_visible() => "codeSchedules",
            Section::Code => "code",
            Section::Appearance if self.selected_customize_tab().is_some() => "customize",
            Section::Appearance => "settings",
            Section::Work => "work",
            Section::Finance => "finance",
            Section::Sites => "sites",
            Section::Spaces => "spaces",
            Section::Profile => "profile",
            Section::Goal => "goal",
            Section::PromptShelf => "promptShelf",
            Section::RunOptions => "runOptions",
            Section::Personal => "personal",
            Section::Guidance => "guidance",
        }
    }
    fn window_status(&self)->Value {
        let clean = |s: &str| {
            s.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(160)
                .collect::<String>()
        };
        let chats=self.saved.sidebar.tasks.iter().take(100).map(|r|json!({"id":clean(&r.id),"projectId":clean(&r.project_id),"title":clean(&r.title),"status":null,"archived":false})).collect::<Vec<_>>();
        #[cfg(feature = "standalone")]
        let personal = self.personal_browser.control_status();
        #[cfg(not(feature = "standalone"))]
        let personal =
            json!({"available":false,"visible":false,"loading":false,"authenticating":false});
        let status = json!({"version":env!("CARGO_PKG_VERSION"),"versionSource":"native-desktop","platform":"win32","arch":if cfg!(target_arch="x86_64"){"x64"}else{std::env::consts::ARCH},"packaged":true,"busy":self.busy(),
            "selectedProjectId":self.selected.as_ref().map(|o|o.project_id.as_str()),"selectedTaskId":self.selected.as_ref().and_then(|r|r.task_id.as_deref()),"runtime":self.local_cli.control_runtime(self.selected.as_ref()),
            "personal":personal,"heldChatActivity":self.held_chat_activity(),
            "chats":chats,"chatsScope":"current-project-unarchived-sidebar","chatsTruncated":self.saved.sidebar.chat_page.as_ref().is_some_and(|page|page.total>100),"windowGeneration":self.saved.generation});
        #[cfg(feature="standalone")]
        {let mut status=status;status["engine"]=self.tray_status();if !self.ordinary_window_open(){status["personal"]=json!({"available":false,"visible":false,"loading":false,"authenticating":false});}status}
        #[cfg(not(feature="standalone"))] {status}
    }
    pub(super) fn control_frame(&self, _window: &Window, cx: &App) -> Frame {
        let Some(public) = self.app_control.presentation.clone() else {
            return Frame(None);
        };
        // A private scene must never leave a previously measured control tree
        // readable, even when no screenshot has been requested.
        if self.closing || self.opening || self.has_full_view() || self.private_text_visible(cx) {
            self.app_control.suspend_document_frame();
            return Frame(None);
        }
        let Ok(state) = public.lock() else { return Frame(None); };
        let revision = state.revision;
        drop(state);
        let route = self.control_route();
        let category = if route == "customize" {
            self.selected_customize_tab()
        } else if route == "settings" {
            self.selected_settings_category()
        } else {
            None
        };
        let status=self.window_status();
        Frame(Some(Rc::new(RefCell::new(FrameData {
            public,
            revision,
            generation: self.saved.generation.clone(),
            route,
            category,
            theme: if cx.theme().mode == ThemeMode::Light {
                "light"
            } else {
                "dark"
            },
            status,
            controls: Vec::new(),
            headings: Vec::new(),
        }))))
    }
}

struct FrameData {
    revision: u64,
    public: Arc<Mutex<Presentation>>,
    generation: String,
    route: &'static str,
    category: Option<&'static str>,
    theme: &'static str,
    status: Value,
    controls: Vec<InspectedControl>,
    headings: Vec<String>,
}
pub(super) struct Frame(Option<Rc<RefCell<FrameData>>>);
impl Frame {
    fn measure(&self, el: impl IntoElement, node: Option<InspectedControl>) -> AnyElement {
        let inner = el.into_any_element();
        match self.0.clone() {
            Some(frame) => Measured { inner, frame, node }.into_any_element(),
            None => inner,
        }
    }
    pub(super) fn button(
        &self,
        el: impl IntoElement,
        id: &str,
        label: String,
        disabled: bool,
        selected: bool,
    ) -> AnyElement {
        if self.0.is_none() {
            return el.into_any_element();
        }
        let mut n = InspectedControl::new(id, "button", &label, true, false);
        n.disabled = disabled;
        n.selected = selected;
        self.measure(el, Some(n))
    }
    pub(super) fn heading(&self, el: impl IntoElement, id: &str, label: &str) -> AnyElement {
        if self.0.is_none() {
            return el.into_any_element();
        }
        self.measure(
            el,
            Some(InspectedControl::new(id, "heading", label, true, false)),
        )
    }
    pub(super) fn root(&self, el: impl IntoElement) -> AnyElement {
        self.measure(el, None)
    }
}
struct Measured {
    inner: AnyElement,
    frame: Rc<RefCell<FrameData>>,
    node: Option<InspectedControl>,
}
impl IntoElement for Measured {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for Measured {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(w, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(w, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(w, cx);
        let mut f = self.frame.borrow_mut();
        let clipped = bounds
            .intersect(&w.content_mask().bounds)
            .intersect(&Bounds::new(point(px(0.), px(0.)), w.viewport_size()));
        let rect = [
            clipped.origin.x,
            clipped.origin.y,
            clipped.size.width,
            clipped.size.height,
        ]
        .map(|v| f32::from(v) as f64);
        if let Some(mut control) = self.node.take() {
            if rect.iter().all(|v| v.is_finite()) && rect[2] > 0. && rect[3] > 0. {
                if control.role == "heading" {
                    f.headings.push(control.label);
                } else {
                    control.bounds = json!({"x":rect[0].round(),"y":rect[1].round(),"width":rect[2].round(),"height":rect[3].round()});
                    f.controls.push(control);
                }
            }
            return;
        }
        let controls = std::mem::take(&mut f.controls);
        let headings = std::mem::take(&mut f.headings);
        let mut inspect = inspect_window(
            &f.generation,
            0,
            headings,
            controls,
            json!({"route":f.route}),
            rect,
        );
        if let Some(category) = f.category {
            inspect["selection"]["section"] = json!(category);
        }
        if f.route == "personal" {
            if let Some(destination) = f.status["personal"]["destination"].as_str() {
                inspect["selection"]["personalDestination"] = json!(destination);
            }
        }
        inspect["theme"] = json!(f.theme);
        inspect["source"] = json!("MuseBench native workspace navigation and App control");
        if let Ok(mut public) = f.public.lock() {
            // Navigation or a private overlay may have invalidated this frame
            // since layout. Never republish controls from that earlier scene.
            if !public.accepts_paint(f.revision) { return; }
            public.paints = public.paints.saturating_add(1);
            if public.status.as_ref() != Some(&f.status)
                || public.inspection.as_ref() != Some(&inspect)
            {
                if let Some(next) = public.revision.checked_add(1) {
                    public.revision = next;
                    public.status = Some(f.status.clone());
                    public.inspection = Some(inspect);
                }
            }
        };
    }
}
