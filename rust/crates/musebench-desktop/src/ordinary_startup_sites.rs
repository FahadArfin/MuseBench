use super::*;
use crate::ordinary_code_actor::LocalSitesActor;
use crate::ordinary_code_view::sites_preview::{self, PreviewHost, SitesPreviewUi};
use crate::ordinary_code_view::sites::{SitesControls, SitesRequests, SitesScreen, SitesUi};
use gpui_kit::component::input::InputEvent;

#[path="ordinary_startup_sites_setup.rs"] mod launch_setup;
#[path="ordinary_startup_sites_generation.rs"] mod generation;
#[path="ordinary_startup_sites_export.rs"] mod portable_export;
#[path="ordinary_startup_sites_hosting.rs"] mod hosting;
pub(super) struct StartupSites {
    launch:launch_setup::LaunchUi,
    pub(super) generation: generation::GenerationUi,
    export: portable_export::ExportUi,
    hosting: hosting::HostingUi,
    pub(super) ui: SitesUi,
    owner: LocalSitesActor,
    profile: Arc<OrdinaryProfile>,
    pub(super) preview: SitesPreviewUi,
    polling: bool,
    poll_owner: Arc<()>,
    released: bool,
    _inputs: Vec<Subscription>,
}
impl StartupSites {
    fn new(
        profile: Arc<OrdinaryProfile>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let mut ui = SitesUi::new(window, cx);
        ui.local_editor=true;
        let owner = LocalSitesActor::new(profile.clone());
        let inputs = vec![
            cx.subscribe_in(&ui.search, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }),
            cx.subscribe_in(&ui.work_search, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }),
            cx.subscribe_in(&ui.title, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            }),
            cx.subscribe_in(&ui.description, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }),
            cx.subscribe_in(&ui.text, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            }),
            cx.subscribe_in(&ui.metadata_slug, window, |_,_,event,_,cx| {if matches!(event,InputEvent::Change){cx.notify()}}),
            cx.subscribe_in(&ui.metadata_title, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {cx.notify()}
            }),
            cx.subscribe_in(&ui.metadata_description, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {cx.notify()}
            }),
            cx.subscribe_in(&ui.version_filter, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }),
            cx.subscribe_in(&ui.version_label, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            }),
        ];
        ui.load_list(&owner);
        Self {
            ui,
            owner,
            profile,
            launch:launch_setup::LaunchUi::new(window,cx),
            generation: Default::default(),
            export: Default::default(),
            hosting: hosting::HostingUi::new(window,cx),
            preview: SitesPreviewUi::default(),
            polling: false,
            poll_owner: Arc::new(()),
            released: false,
            _inputs: inputs,
        }
    }
    pub(super) fn hosting_busy(&self) -> bool { self.hosting.busy() }
    pub(super) fn hosting_private(&self) -> bool { self.hosting.active() }
    #[cfg(not(feature = "standalone"))]
    pub(super) fn begin_handoff_release(&mut self) -> Result<(Option<std::thread::JoinHandle<()>>,Arc<()>),()> {
        let (worker,token)=self.owner.begin_export_release().map_err(|_| ())?;
        self.ui.invalidate_image();
        self.hosting.revoke();
        self.generation.stop();
        self.export.revoke();
        // Keep the retired actor mounted until the handoff has settled; this
        // prevents render_sites from creating a replacement during the join.
        self.ui.export_pending=true;
        self.released=true;
        Ok((worker,token))
    }
    #[cfg(not(feature = "standalone"))]
    pub(super) fn owns_handoff_release(&self,token:&Arc<()>) -> bool {
        self.released && self.ui.export_pending && self.owner.owns_export_release(token)
    }
    #[cfg(not(feature = "standalone"))]
    pub(super) fn finish_handoff_release(&mut self,token:&Arc<()>,stopped:bool) {
        if !self.owns_handoff_release(token) {return;}
        if stopped {
            self.owner.finish_export_release(token);
            self.ui.export_pending=false;
        } else {
            // An unconfirmed owner must not be reopened or replaced.
            self.ui.unknown=true;
            self.ui.export_pending=false;
        }
    }
}
impl PreviewHost for OrdinaryStartupView {
    fn can_return_to_editor(&self) -> bool {
        !self.site_actions_blocked() && self.sites.as_ref().is_some_and(|s| !s.released && !s.ui.busy())
    }
    fn sites_preview_ui(&self) -> &SitesPreviewUi { &self.sites.as_ref().expect("initialized Sites panel").preview }
    fn sites_preview_ui_mut(&mut self) -> &mut SitesPreviewUi { &mut self.sites.as_mut().expect("initialized Sites panel").preview }
}
impl SitesScreen for OrdinaryStartupView {
    fn site_state(&self) -> &SitesUi {
        &self.sites.as_ref().expect("initialized Sites panel").ui
    }
    fn site_state_mut(&mut self) -> &mut SitesUi {
        &mut self.sites.as_mut().expect("initialized Sites panel").ui
    }
    fn site_request_parts(&mut self) -> (&mut SitesUi, &dyn SitesRequests) {
        let sites = self.sites.as_mut().expect("initialized Sites panel");
        (&mut sites.ui, &sites.owner)
    }
    fn site_actions_blocked(&self) -> bool {
        self.section != Section::Sites || self.closing || self.opening || self.has_full_view()
            || self.sites.as_ref().is_some_and(|s| s.generation.active() || s.export.reviewing() || s.hosting.active())
    }
    fn has_full_sites(&self) -> bool {
        false
    }
    fn preview_active(&self) -> bool {
        self.sites.as_ref().is_some_and(|sites|sites.preview.active())
    }
    fn open_site_preview(&mut self, selection: (String, String, String)) -> bool {
        let Some(sites) = &mut self.sites else { return false; };
        sites.preview.open_with(selection, |current| sites.owner.preview(current.clone(),
            &self.saved.inputs, self.saved.generation.clone())).is_ok()
    }
    fn prepare_site_version(
        &mut self, version: crate::ordinary_code_view::sites::Version, w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.launch_read(Some(version), w, cx);
    }
}
impl OrdinaryStartupView {
    pub(super) fn review_site_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(sites) = &mut self.sites {
            sites.ui.invalidate_image();
            if sites.hosting.busy() {
                self.section = Section::Sites;
                self.status = "Wait for the current hosting request to finish.".into();
                cx.notify();
                return true;
            }
            if sites.hosting.active() {
                sites.hosting.revoke();
            }
            if sites.generation.busy() {
                sites.generation.stop();
                self.section = Section::Sites;
                self.status = "Finish stopping the Sites build before leaving.".into();
                cx.notify();
                return true;
            }
            if sites.generation.reviewing_controller() {
                sites.generation.dismiss_controller_review(&sites.owner);
                self.section = Section::Sites;
                self.status = "Dismiss the controller review before leaving Sites.".into();
                cx.notify();
                return true;
            }
            sites.generation = Default::default();
            if !sites.ui.export_pending {
                sites.export.revoke();
            }
        }
        if self.sites.as_ref().is_some_and(|s|s.ui.busy()){
            self.section=Section::Sites;
            self.status="Finish the current Sites action before leaving.".into();cx.notify();return true;
        }
        if self.preview_active() {
            self.section = Section::Sites;
            self.status = "Close the saved site preview before leaving.".into();
            cx.notify();
            return true;
        }
        if self
            .sites
            .as_ref()
            .is_some_and(|sites| sites.ui.dirty(cx) || sites.ui.composing(window, cx) || sites.launch.ticket.is_some() || sites.launch.dirty(window,cx))
        {
            self.section = Section::Sites;
            self.status = "Save or discard Sites edits before leaving.".into();
            cx.notify();
            return true;
        }
        false
    }
    pub(super) fn render_sites(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.sites.as_ref().is_none_or(|s| s.released && !s.ui.busy() && !s.ui.unknown) {
            self.sites = Some(StartupSites::new(self.saved.profile.clone(), window, cx));
        }
        let sites = self.sites.as_mut().expect("initialized Sites panel");
        if (sites.ui.busy() || sites.preview.active() || sites.launch.ticket.is_some() || sites.generation.needs_poll()) && !sites.polling {
            sites.polling = true;
            let poll_owner = sites.poll_owner.clone();
            cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                    let pending = view.update_in(cx, |this, window, cx| {
                        if !this.sites.as_ref().is_some_and(|sites| Arc::ptr_eq(&sites.poll_owner, &poll_owner)) { return false; }
                        let usable = !this.site_actions_blocked();
                        let active = usable && !this.preview_active();
                        let same_profile = this.sites.as_ref().is_some_and(|sites| Arc::ptr_eq(&sites.profile, &this.saved.profile));
                        let generation_active = this.section == Section::Sites && !this.closing
                            && !this.opening && !this.has_full_view() && !this.preview_active();
                        let Some(sites) = &mut this.sites else {
                            return false;
                        };
                        let mut changed = sites.ui.poll_folder(&sites.owner, active && same_profile && !sites.released,window,cx);
                        changed |= sites.ui.poll(window, cx);
                        changed |= sites.launch.poll(&mut sites.ui, &sites.owner,
                            active && !sites.released, window, cx);
                        changed |= sites.generation.poll(&mut sites.ui, &sites.owner,
                            generation_active && !sites.released, window, cx);
                        if sites.preview.active() {
                            let selected = sites.ui.preview_owner(cx);
                            changed |= sites.preview.poll(selected, sites.released, window, cx);
                            if !sites.preview.active() {
                                if let Some(message) = sites.preview.completed_message.take() { sites.ui.message = message; }
                                let destination = sites.preview.return_to_editor.take();
                                if sites.preview.parent_close {
                                    sites.preview.parent_close = false;
                                    sites.polling = false;
                                    if this.allow_native_close(window,cx) {window.remove_window();}
                                    return false;
                                }
                                if let Some((owner, target)) = destination {
                                    if usable && !sites.released {
                                        sites.ui.return_from_preview(&sites.owner, owner, target, window, cx);
                                    }
                                }
                            }
                        }
                        sites.polling = sites.ui.busy() || sites.preview.active() || sites.launch.ticket.is_some() || sites.generation.needs_poll();
                        let pending = sites.polling;
                        if changed {
                            cx.notify();
                        }
                        pending
                    });
                    if !matches!(pending, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        if self.preview_active() { return sites_preview::surface(self, cx); }
        let panel = div()
            .id("ordinary.native.sites")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .max_w(px(960.))
            .gap_4()
            .px_6()
            .py_6()
            .bg(cx.theme().background)
            .overflow_y_scroll();
        if self.sites.as_ref().is_some_and(|s|s.hosting.active()) { return self.site_hosting_panel(cx); }
        if self.sites.as_ref().is_some_and(|s|s.launch.current.is_some()){return self.site_setup_panel(cx);}
        if self.sites.as_ref().is_some_and(|s|s.generation.active()) { return self.site_generation_panel(cx); }
        if self.sites.as_ref().is_some_and(|s|s.export.reviewing()) { return self.site_export_panel(cx); }
        let panel = if self.site_state().managing_file() {
            panel
        } else {
            let current = self.selected.as_ref().and_then(|owner| {
                self.saved.sidebar.projects.iter().find(|p| p.id == owner.project_id)
                    .map(|p| (p.id.clone(), p.name.clone()))
            });
            let disabled = self.busy() || self.site_state().dirty(cx) || self.site_state().busy();
            let label = current.as_ref().map(|(_,name)| format!("Open {name} in Muse Code"))
                .unwrap_or_else(|| "Browse Muse Code projects".to_owned());
            let projects = Button::new("ordinary.sites.projects").ghost().icon(ShellIcon::FolderOpen)
                .label(if current.is_some() {"Open project"} else {"Muse Code projects"})
                .accessibility_label(label.clone()).tooltip(label)
                .on_activate(disabled,cx.listener(move |this,_,window,cx| {
                    if this.site_actions_blocked() || this.preview_active() || this.busy() ||
                        this.site_state().busy() || this.site_state().dirty(cx) ||
                        this.site_state().composing(window,cx) { return; }
                    if let Some((id,_))=&current {
                        if this.selected.as_ref().is_some_and(|selected|&selected.project_id==id) {
                            this.open_project_overview(id.clone(),window,cx);
                        }
                    } else {
                        this.navigate_local_section(Section::Projects,window,cx);
                    }
                }));
            panel.child(div().flex().items_center().flex_wrap().justify_between().gap_2()
                .child(div().id("ordinary.native.sites.intro").role(Role::Heading)
                    .text_size(px(30.)).font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground).child("Sites"))
                .child(projects))
        };
        let panel = self.sites_controls(panel, cx);
        if self.site_state().managing_file() { return panel; }
        let tools = div().flex().flex_col().min_w_0().gap_2().pt_3()
            .border_t_1().border_color(cx.theme().border)
            .child(div().id("ordinary.native.sites.tools").role(Role::Heading)
                .text_sm().font_weight(FontWeight::SEMIBOLD).child("Site tools"))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(self.site_generation_button(cx))
                .child(self.site_setup_button(cx)))
            .child(self.site_export_button(cx));
        let panel = if self.site_state().has_saved_sites() { panel.child(tools) } else { panel };
        #[cfg(not(feature = "standalone"))]
        if self.saved.inputs.worker().is_some() {
            return panel.child(
                Button::new("ordinary.native.sites.full").ghost().label("Open full Sites workspace")
                    .on_activate(self.busy(), cx.listener(|this, _, window, cx| {
                        this.open_group(Some(ToolGroup::Sites), window, cx)
                    })),
            );
        }
        panel
    }
}
