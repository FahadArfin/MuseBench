use super::*;
use crate::ordinary_payload::OrdinaryPayload;
use gpui_kit::component::Icon;

#[cfg(test)]
#[path = "ordinary_settings_routes_test.rs"]
mod tests;

#[path = "ordinary_startup_mobile.rs"]
pub(super) mod mobile;
#[path = "ordinary_startup_desktop_assist.rs"]
mod desktop_assist;
#[path = "ordinary_startup_usage_analytics.rs"]
mod analytics;

#[path = "ordinary_settings_search.rs"]
mod search;
#[path = "ordinary_settings_project_backups.rs"]
mod project_backups;
pub(super) use project_backups::{identity as backup_label, preview as backup_preview};
use search::CATEGORIES;
fn catalog(id: &str) -> bool {
    matches!(id, "skills" | "connectors" | "plugins" | "mcp" | "hooks")
}

pub(super) fn setting_group(icon: ShellIcon, title: &'static str, cx: &App) -> Div {
    div().flex().flex_col().min_w_0().gap_3().p_4().rounded(px(17.))
        .border_1().border_color(cx.theme().border).bg(cx.theme().sidebar)
        .child(div().flex().items_center().gap_3()
            .child(div().size(px(32.)).rounded(px(11.)).flex().items_center().justify_center()
                .bg(cx.theme().primary.opacity(0.12))
                .child(Icon::new(icon).size(px(18.)).text_color(cx.theme().primary)))
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title)))
}

fn settings_description(id: &str) -> Option<&'static str> {
    Some(match id {
        "general" => "Appearance, chat preferences and storage",
        "notifications" => "Choose when MuseBench sends desktop notifications.",
        "voice" => "Review dictation and microphone settings.",
        "shortcuts" => "Browse keyboard shortcuts for the workspace.",
        "skills" => "Review and manage skills available to Muse Code.",
        "connectors" => "Explore connected services and integrations.",
        "plugins" => "Review installed plugins and available extensions.",
        "mcp" => "Review configured Model Context Protocol servers.",
        "hooks" => "Review project events and automation hooks.",
        "connections" => "Review connections to external services.",
        "code" => "Model, reasoning and approvals",
        "memory" => "Manage instructions for future Muse Code requests.",
        "connection" => "Inspect the local Muse CLI connection and diagnostics.",
        "mobile" => "Review paired mobile devices and connection controls.",
        "control" => "Review application control access and permissions.",
        "desktop" => "Review approved desktop applications and access.",
        "account" => "Profile and sign-in",
        "billing" => "Subscription, API credits and voice usage",
        "updates" => "Review the installed version and available updates.",
        "about" => "View information about MuseBench.",
        _ => return None,
    })
}

fn settings_model_route_allowed(category: Option<&str>, has_target: bool, blocked: bool) -> bool {
    category == Some("code") && has_target && !blocked
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn settings_model_route_requires_current_code_page_and_selected_chat() {
    assert!(settings_model_route_allowed(Some("code"), true, false));
    assert!(!settings_model_route_allowed(Some("code"), false, false));
    assert!(!settings_model_route_allowed(Some("code"), true, true));
    assert!(!settings_model_route_allowed(Some("data"), true, false));
    assert!(!settings_model_route_allowed(None, true, false));
}

#[derive(Clone, Copy)]
struct SettingsReturnFocus {
    same_owner: bool,
    at_destination: bool,
    region_available: bool,
    foreground: bool,
    focus_unchanged: bool,
    blocked: bool,
    composing: bool,
}

impl SettingsReturnFocus {
    fn allowed(self) -> bool {
        self.same_owner && self.at_destination && self.region_available && self.foreground
            && self.focus_unchanged && !self.blocked && !self.composing
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn settings_return_focus_respects_owner_focus_and_composition() {
    let valid = SettingsReturnFocus {
        same_owner: true, at_destination: true, region_available: true,
        foreground: true, focus_unchanged: true, blocked: false, composing: false,
    };
    assert!(valid.allowed());
    for ineligible in [
        SettingsReturnFocus { same_owner: false, ..valid },
        SettingsReturnFocus { at_destination: false, ..valid },
        SettingsReturnFocus { region_available: false, ..valid },
        SettingsReturnFocus { foreground: false, ..valid },
        SettingsReturnFocus { focus_unchanged: false, ..valid },
        SettingsReturnFocus { blocked: true, ..valid },
        SettingsReturnFocus { composing: true, ..valid },
    ] {
        assert!(!ineligible.allowed());
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Overview,
    Category(&'static str),
    Customize(&'static str),
}
// Keep catalog return paths separate from the arrows' chronological history.
#[derive(Clone)]
struct Visit {
    page: Page,
    origin: Vec<Page>,
}

#[derive(Default)]
struct PageHistory {
    back: Vec<Visit>,
    forward: Vec<Visit>,
}
impl PageHistory {
    fn record(&mut self, current: Visit, destination: Page) {
        if current.page == destination { return; }
        if self.back.len() == 32 { self.back.remove(0); }
        self.back.push(current);
        self.forward.clear();
    }

    fn target(&self, forward: bool) -> Option<&Visit> {
        if forward { self.forward.last() } else { self.back.last() }
    }

    fn moved(&mut self, forward: bool, current: Visit) {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if from.pop().is_some() { to.push(current); }
    }
}

#[derive(Default)]
pub(super) struct SettingsRoutes {
    history: PageHistory,
    page: Page,
    previous: Vec<Page>,
    search: Option<search::Search>,
    code_summary: CodeSettingsSummary,
    project_backups: project_backups::Pane,
    mobile: mobile::MobilePane,
    desktop: desktop_assist::DesktopAssistPane,
    analytics: analytics::AnalyticsPane,
    account: analytics::account::AccountPane,
    payer: analytics::payer::PayerPane,
    #[cfg(feature = "standalone")]
    statement: analytics::statement::StatementPane,
}
#[derive(Default)]
struct CodeSettingsSummary {
    ticket: Option<Arc<()>>,
    model: Option<(Selection, Option<String>)>,
    failed: bool,
}

impl SettingsRoutes {
    pub(super) fn stop_billing_read(&mut self) -> bool {
        self.payer.cancel_login(true) || (!self.payer.writing && self.account.stop_for_close())
    }
    pub(super) fn cancel_login_for_navigation(&mut self) -> bool { self.payer.cancel_login(false) }
    pub(super) fn private_input_visible(&self) -> bool {
        self.page == Page::Category("general") && self.project_backups.private()
            || self.page == Page::Category("mobile") && self.mobile.secret_visible()
            || self.page == Page::Category("billing") && self.payer.private_input_visible()
    }
    pub(super) fn policy_writing(&self) -> bool { self.mobile.writing || self.desktop.writing || self.payer.writing }
    pub(super) fn reset(&mut self) {
        self.page = Page::Overview;
        self.previous.clear();
        self.history = PageHistory::default();
        self.search = None;
        self.code_summary = Default::default();
        self.project_backups.reset();
        self.mobile.leave();
        self.desktop.leave();
        self.account.leave();
        self.payer.leave();
        #[cfg(feature = "standalone")]
        self.statement.leave();
        self.analytics.leave();
    }
    fn enter(&mut self, page: Page, current: Page) {
        if let Some(search) = &mut self.search { search.collapse(); }
        self.code_summary = Default::default();
        if current == Page::Category("general") && page != current { self.project_backups.reset(); }
        if current == Page::Category("mobile") && page != current { self.mobile.leave(); }
        if current == Page::Category("billing") && page != current {
            self.account.leave();
            self.payer.leave();
            self.analytics.leave();
            #[cfg(feature = "standalone")]
            self.statement.leave();
        }
        if current == Page::Category("desktop") && page != current { self.desktop.leave(); }
        if matches!(current, Page::Customize(_)) != matches!(page, Page::Customize(_)) {
            if self.previous.len() == 32 {
                self.previous.remove(0);
            }
            self.previous.push(current);
        }
        self.page = page;
    }
}

impl OrdinaryStartupView {
    pub(super) fn read_code_settings_summary(&mut self, w:&mut Window, cx:&mut Context<Self>) {
        if self.selected_settings_category()!=Some("code") || self.busy() || self.closing || self.opening {
            return;
        }
        let Some(target)=self.selected.as_ref().filter(|s|self.saved.sidebar.active.as_ref()==Some(*s)).cloned() else {
            self.settings_routes.code_summary=Default::default();
            return;
        };
        let Some(task)=target.task_id.clone() else{return;};
        let profile=self.saved.profile.clone();
        let source=profile.clone();
        let project=target.project_id.clone();
        let ticket=Arc::new(());
        self.settings_routes.code_summary=CodeSettingsSummary {ticket:Some(ticket.clone()),..Default::default()};
        let job=cx.background_executor().spawn(async move {
            musebench_platform::ordinary_profile::OrdinarySavedNavigation::review_run_options(
                source,&project,&task,Instant::now()+Duration::from_secs(8)
            ).map(|review|review.model)
        });
        cx.spawn_in(w,async move |view,cx|{
            let result=job.await;
            let _=view.update_in(cx,|v,_,cx|{
                if !v.settings_routes.code_summary.ticket.as_ref().is_some_and(|t|Arc::ptr_eq(t,&ticket)) {
                    return;
                }
                v.settings_routes.code_summary.ticket=None;
                if v.selected_settings_category()!=Some("code")
                    || !Arc::ptr_eq(&v.saved.profile,&profile)
                    || v.selected.as_ref()!=Some(&target)
                    || v.saved.sidebar.active.as_ref()!=Some(&target) {
                    cx.notify();
                    return;
                }
                let state=&mut v.settings_routes.code_summary;
                match result {
                    Ok(model)=>state.model=Some((target,model)),
                    Err(_)=>state.failed=true,
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn code_execution_summary(&self,state:&CodeSettingsSummary,busy:bool,cx:&mut Context<Self>)->Div {
        let current=state.model.as_ref().filter(|(owner,_)|self.selected.as_ref()==Some(owner)
            && self.saved.sidebar.active.as_ref()==Some(owner));
        let model=if let Some((_,model))=current {
            match model.as_deref() {
                Some(id) if !id.is_empty() && id.chars().count()<=160 && !id.chars().any(char::is_control)=>id.to_owned(),
                Some(_)=>"Model identifier unavailable".into(),
                None=>"Muse provider default".into(),
            }
        }else if state.ticket.is_some() {
            "Reading selected chat…".into()
        }else if state.failed {
            "Could not verify saved model".into()
        }else{
            "Select a saved Code chat".into()
        };
        let target = self.cli_target();
        let profile = self.saved.profile.clone();
        div().flex().flex_wrap().items_center().gap_2()
            .child(div().id("ordinary.settings.code.model").flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Model"))
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(model)))
            .child(Button::new("ordinary.settings.code.execution.models").rounded_full()
                .label("Choose model")
                .on_activate(!settings_model_route_allowed(self.selected_settings_category(), target.is_some(),
                    busy || self.closing || self.opening || self.has_full_view()),
                    cx.listener(move |v,_,w,cx| {
                        if !Arc::ptr_eq(&v.saved.profile, &profile) || v.cli_target() != target { return; }
                        if settings_model_route_allowed(v.selected_settings_category(), target.is_some(),
                            v.busy() || v.closing || v.opening || v.has_full_view()) {
                            v.open_settings_connection(w,cx);
                        }
                    })))

    }

    fn actual_settings_page(&self) -> Page {
        match self.settings_routes.page {
            Page::Category(id) if catalog(id) => {
                Page::Category(self.customize.shown_tab().unwrap_or(id))
            }
            Page::Customize(id) => Page::Customize(self.customize.shown_tab().unwrap_or(id)),
            other => other,
        }
    }
    pub(super) fn voice_onboarding_visible(&self) -> bool {
        self.selected_settings_category() == Some("billing")
            && self.settings_routes.payer.onboarding.is_some()
            && !self.settings_routes.payer.private_input_visible()
    }
    pub(super) fn selected_settings_category(&self) -> Option<&'static str> {
        if self.section != Section::Appearance {
            return None;
        }
        match self.actual_settings_page() {
            Page::Category(id) => Some(id),
            _ => None,
        }
    }
    pub(super) fn selected_customize_tab(&self) -> Option<&'static str> {
        if self.section != Section::Appearance {
            return None;
        }
        match self.actual_settings_page() {
            Page::Customize(id) => Some(id),
            _ => None,
        }
    }
    fn supported_category(&self, id: &str) -> bool {
        match id {
            "updates" | "about" => matches!(&self.saved.inputs, OrdinaryPayload::Native(_)),
            "connection" | "control" => false,
            "account" | "desktop" | "billing" | "connections" => cfg!(feature = "standalone"),
            _ => true,
        }
    }
    fn settings_visit(&self) -> Visit {
        Visit { page: self.actual_settings_page(), origin: self.settings_routes.previous.clone() }
    }

    fn step_settings(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Appearance { return false; }
        let Some(target) = self.settings_routes.history.target(forward).cloned() else { return false; };
        let current = self.settings_visit();
        if !self.apply_settings_page(target.page, w, cx) { return false; }
        self.settings_routes.previous = target.origin;
        self.settings_routes.history.moved(forward, current);
        true
    }

    fn show_settings_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = if self.section == Section::Appearance {
            self.settings_visit()
        } else {
            Visit { page: Page::Overview, origin: Vec::new() }
        };
        if !self.apply_settings_page(page, w, cx) { return false; }
        self.settings_routes.history.record(current, page);
        true
    }

    fn apply_settings_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.settings_routes.payer.cancel_login(false) { cx.notify(); return false; }
        if self.customize.pending || self.settings_routes.payer.writing {
            return false;
        }
        if self.busy() && (!matches!(page,Page::Overview | Page::Category("billing")) || self.billing_activity_blocks_navigation(cx)) { return false; }
        let inside = self.section == Section::Appearance;
        let current = self.actual_settings_page();
        if !self.navigate_local_section(Section::Appearance, w, cx) {
            return false;
        }
        if inside {
            self.settings_routes.enter(page, current);
        } else {
            self.settings_routes.page = page;
        }
        match page {
            Page::Category(id) | Page::Customize(id) if catalog(id) => {
                self.customize.select_tab(id);
            }
            _ => self.customize.close(),
        }
        if page == Page::Category("billing") { self.open_billing_overview(w,cx); }
        if page == Page::Category("mobile") { self.load_mobile_devices(w,cx); }
        if page == Page::Category("notifications") { self.prepare_alert_volume(w,cx); }
        if page == Page::Category("desktop") { self.load_desktop_assist(w,cx); }
        if page == Page::Category("code") { self.read_code_settings_summary(w,cx); }
        if page == Page::Category("memory") {
            self.read_settings_memory(w, cx);
        }
        if page == Page::Overview {
            if let Some(search) = &self.settings_routes.search { search.focus(w, cx); }
        } else {
            if let (Page::Category(id), Some(search)) = (page, &self.settings_routes.search) {
                search.reveal_category(id, w, cx);
            }
            self.keyboard.settings.focus(w, cx);
        }
        cx.notify();
        true
    }
    pub(super) fn select_settings_category(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = match id {
            "customize" => "skills",
            "data" => "general", // Compatibility for saved settings links.
            other => other,
        };
        let Some(category) = CATEGORIES.iter().find(|category| category.id == id) else {
            return false;
        };
        self.supported_category(category.id) && self.show_settings_page(Page::Category(category.id), w, cx)
    }
    pub(super) fn select_customize_tab(
        &mut self,
        tab: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        catalog(tab) && self.show_settings_page(Page::Customize(tab), w, cx)
    }
    pub(super) fn settings_overview(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.show_settings_page(Page::Overview, w, cx)
    }
    pub(super) fn close_settings_reveals_personal(&self) -> bool {
        self.section == Section::Appearance
            && self.settings_routes.previous.is_empty()
            && self.keyboard.settings_return() == Section::Personal
    }
    pub(super) fn close_settings_route(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Appearance { return false; }
        let Some(prior) = self.settings_routes.previous.last().copied() else {
            return self.exit_settings(w, cx);
        };
        let mut origin = self.settings_routes.previous.clone();
        origin.pop();
        if !self.show_settings_page(prior, w, cx) { return false; }
        self.settings_routes.previous = origin;
        true
    }
    fn exit_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Appearance || self.customize.pending || self.settings_routes.payer.writing {
            return false;
        }
        if self.settings_routes.cancel_login_for_navigation() { cx.notify(); return false; }
        let previous = self.keyboard.settings_return();
        // Only Settings-owned focus is eligible; a separately focused popup,
        // browser or navigation control must retain its own focus.
        let prior = self.keyboard.section_content.contains_focused(w, cx)
            .then(|| w.focused(cx)).flatten();
        let expected_profile = self.saved.profile.clone();
        let expected_generation = self.saved.generation.clone();
        let restored = self.navigate_local_section(previous, w, cx);
        if restored && previous == Section::Code {
            self.keyboard.history.focus(w, cx);
        } else if restored {
            if let Some(prior) = prior {
                cx.defer_in(w, move |view, w, cx| {
                    let focus_unchanged = w.focused(cx).as_ref().is_none_or(|current| *current == prior);
                    let composing = shortcuts::native_composition() || view.composer.composing(w,cx)
                        || view.prompt_queue.composing(w,cx) || view.local_cli.composing(w,cx);
                    let restore = SettingsReturnFocus {
                        same_owner: Arc::ptr_eq(&expected_profile, &view.saved.profile)
                            && expected_generation == view.saved.generation,
                        at_destination: view.section == previous,
                        region_available: view.native_section_focus_label().is_some(),
                        foreground: shortcuts::foreground_workspace_focus(w),
                        focus_unchanged,
                        blocked: view.busy() || view.closing || view.opening || view.has_full_view()
                            || view.private_workspace_visible(cx) || view.navigation.reviewing_navigation()
                            || view.finance.modal_active() || view.document_viewer.is_some()
                            || view.feedback.is_some() || view.project_preview.active() || view.session_browser_open(),
                        composing,
                    };
                    if restore.allowed() {
                        view.keyboard.section_navigation.focus(w,cx);
                    }
                });
            }
        }
        restored
    }
    pub(super) fn route_catalog_button(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.actual_settings_page() {
            Page::Customize(_) => {
                self.close_settings_route(w, cx);
            }
            Page::Category(id) if catalog(id) => {
                self.settings_overview(w, cx);
            }
            _ => {
                self.select_customize_tab("skills", w, cx);
            }
        }
    }
    fn open_settings_connection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.cli_target().is_some() && self.navigate_local_section(Section::Code, w, cx) {
            self.local_cli.show_connection();
            cx.notify();
        }
    }

    #[cfg(feature = "standalone")]
    fn account_settings_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        use musebench_core::personal::PersonalDestination::{Bot, Chat};
        let mut panel = div().flex().flex_col().gap_2()
            .child(div().flex().items_center().gap_2().pb_3().border_b_1().border_color(cx.theme().border)
                .child(workspace_rail::meta_mark(26.))
                .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Muse Code"))
                .child(Button::new("account.muse.signin").primary().rounded_full().label("Sign-in & voice")
                    .on_activate(busy,cx.listener(|v,_,w,cx|v.open_chat_account(true,w,cx)))))
            .child(div().flex().flex_wrap().items_center().gap_2().pb_3().border_b_1().border_color(cx.theme().border)
                .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Local profile"))
                .child(Button::new("ordinary.settings.account.activity").rounded_full()
                    .label("View profile")
                    .on_activate(busy, cx.listener(|this, _, w, cx| {
                        if this.selected_settings_category() == Some("account")
                            && this.navigate_local_section(Section::Profile, w, cx)
                        {
                            this.read_profile_activity(w, cx);
                        }
                    })))
                .child(Button::new("ordinary.settings.account.local-profile").ghost().rounded_full()
                    .label("Edit via Meta AI")
                    .on_activate(busy, cx.listener(|this, _, w, cx| {
                        if this.selected_settings_category() == Some("account")
                            && this.navigate_local_section(Section::Personal, w, cx)
                        {
                            this.personal_browser.show_section(true, cx);
                            this.check_local_profile_account(w, cx);
                        }
                    }))));
        for (id, title, label, destination) in [
            (
                "ordinary.settings.account.muse",
                "Muse AI",
                "Open Muse",
                Bot,
            ),
            (
                "ordinary.settings.account.meta",
                "Meta AI Chat",
                "Open Meta AI",
                Chat,
            ),
        ] {
            panel = panel.child(div().flex().items_center().gap_2().py_2().border_b_1().border_color(cx.theme().border).child(div().flex_1().child(title)).child(
                Button::new(id).rounded_full().label(label).on_activate(
                    busy,
                    cx.listener(move |this, _, w, cx| {
                        if this.selected_settings_category() == Some("account")
                            && this.navigate_local_section(Section::Personal, w, cx)
                        {
                            this.personal_browser.show_section(true, cx);
                            this.select_personal(destination, w, cx);
                        }
                    }),
                ),
            ));
        }
        if self.saved.profile.hosted_voice_active() {
            panel = panel.child(self.hosted_voice_panel(true, busy, cx));
        }
        panel.child(div().id("ordinary.settings.account.logout").role(Role::Group)
            .aria_label("Sign-out guidance").pt_3().flex().flex_col().gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Sign out"))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Sign out of each app separately. For Muse Code, disconnect active sessions first."))
            .child(div().flex().items_center().gap_2()
                .child(div().flex_1().child("Run in your terminal"))
                .child(div().id("ordinary.settings.account.logout.command").role(Role::Label)
                    .rounded_md().px_3().py_1().bg(cx.theme().muted).child("muse logout"))))
    }

    pub(super) fn render_settings_route(
        &self,
        frame: &read_control::Frame,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = self.actual_settings_page();
        if matches!(page, Page::Category("billing")) && self.settings_routes.payer.onboarding.is_some() {
            return self.render_code_sign_in(busy, cx);
        }
        let blocked = self.customize.pending || self.settings_routes.payer.writing;
        let mut arrows = div().flex().items_center().gap_1();
        for (forward, id, icon, label) in [
            (false, "ordinary.settings.back", ShellIcon::ArrowLeft, "Back"),
            (true, "ordinary.settings.forward", ShellIcon::ArrowRight, "Forward"),
        ] {
            let unavailable = self.settings_routes.history.target(forward).is_none();
            arrows = arrows.child(Button::new(id).ghost().compact().size(px(28.)).icon(icon)
                .tooltip(label).accessibility_label(label)
                .on_activate(blocked || unavailable, cx.listener(move |view, _, w, cx| {
                    view.step_settings(forward, w, cx);
                })));
        }
        let directory = matches!(page, Page::Customize(_));
        let header = div().flex().items_center().gap_3().px_4().h(px(52.)).flex_shrink_0()
            .border_b_1().border_color(cx.theme().border)
            .child(Icon::new(if directory { ShellIcon::Puzzle } else { ShellIcon::Settings })
                .size(px(19.)).text_color(cx.theme().primary))
            .child(div().id("ordinary.settings.title").role(Role::Heading).flex_1()
                .text_size(px(17.)).font_weight(FontWeight::SEMIBOLD)
                .child(if directory { "Extensions" } else { "Settings" }))
            .child(arrows)
            .child(div().w(px(1.)).h(px(16.)).bg(cx.theme().border))
            .child(Button::new("ordinary.settings.close").ghost().compact().size(px(30.)).rounded_full()
                .icon(ShellIcon::X).tooltip("Close settings").accessibility_label("Close settings")
                .on_activate(blocked, cx.listener(|view, _, w, cx| { view.exit_settings(w, cx); })));
        let sidebar = (!directory).then(|| div().w(px(210.)).flex_shrink_0().min_h_0().flex().flex_col()
            .p_3().border_r_1().border_color(cx.theme().border).bg(cx.theme().sidebar)
            .child(self.settings_directory(busy, cx).flex_1()));
        let content_id = match page {
            Page::Overview => "ordinary.settings.content.overview".to_owned(),
            Page::Category(id) => format!("ordinary.settings.content.{id}"),
            Page::Customize(id) => format!("ordinary.settings.content.customize.{id}"),
        };
        // Keep the browse position while an item or its installer is open.
        let content_id = match page {
            Page::Category(id) | Page::Customize(id) if catalog(id) =>
                format!("{content_id}.{}", self.customize.catalog_view()),
            _ => content_id,
        };
        let body = div().id(SharedString::from(content_id)).flex_1().min_w_0().min_h_0().overflow_y_scroll()
            .child(div().w_full().flex().justify_center().px_4().py_6()
                .child(div().w_full().max_w(px(if directory { 980. } else { 820. })).min_w_0()
                    .child(self.render_settings_page_content(frame, busy, cx))));
        div().flex_1().min_w_0().min_h_0().flex().flex_col()
            .bg(cx.theme().background).text_color(cx.theme().foreground)
            .child(header)
            .child(div().flex_1().min_h_0().min_w_0().flex().children(sidebar).child(body))
    }

    fn render_settings_page_content(
        &self,
        frame: &read_control::Frame,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = self.actual_settings_page();
        let title = match page {
            Page::Overview => "Overview",
            Page::Customize(id) | Page::Category(id) => CATEGORIES
                .iter()
                .find(|category| category.id == id)
                .map_or("Settings", |category| category.display_label()),
        };
        let heading = div()
            .id("ordinary.settings.category.heading")
            .track_focus(&self.keyboard.settings)
            .role(Role::Heading)
            .text_size(px(23.)).font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground)
            .child(title);
        let mut title_row = div().flex().items_center().justify_between().child(heading);
        if matches!(page, Page::Category("general" | "notifications" | "voice" | "code")) {
            title_row = title_row.child(self.preference_reload(busy, cx));
        }
        if let Page::Customize(_) = page {
            return div().track_focus(&self.keyboard.settings).child(self.customize_controls(busy, cx));
        }
        let mut panel = div().min_w_0().flex().flex_col().gap_4().child(title_row);
        if let Page::Category(id) = page {
            return match id {
                "general" => {
                    let panel=panel.child(self.render_saved_appearance(false,busy,cx));
                    #[cfg(feature="standalone")] let panel=panel.child(self.background_settings(busy,cx));
                    panel.child(self.general_chat_preferences(busy, cx))
                },
                "notifications" => panel.child(self.render_notification_preferences(busy, cx)),
                "shortcuts" => panel.child(setting_group(ShellIcon::Keyboard, "Key bindings", cx).child(shortcuts::shortcut_reference(
                    self.appearance
                        .review
                        .as_ref()
                        .is_none_or(|s| s.value.enter_to_send),
                    &self.keyboard,
                    cx,
                ))),
                "voice" => panel.child(self.render_voice_settings(busy, cx)),
                "code" => {
                    let panel = if self.appearance.review.is_none() {
                        panel.child(self.preference_status("ordinary.settings.code.status", busy, cx))
                    } else {
                        panel
                    };
                    let panel = panel.child(setting_group(ShellIcon::CodeXml, "Current chat", cx)
                        .child(self.code_execution_summary(&self.settings_routes.code_summary, busy, cx)));
                    if let Some(review) = &self.appearance.review {
                        panel.child(setting_group(ShellIcon::SlidersHorizontal, "New chat defaults", cx).child(self.render_new_chat_defaults(
                            &review.value.chat_defaults, busy, cx,
                        )))
                    } else {
                        panel
                    }
                }
                "memory" => {
                    if self.selected == self.saved.sidebar.active {
                        panel.child(setting_group(ShellIcon::Brain, "Workspace instructions", cx).child(self.render_guidance(cx)))
                    } else {
                        panel.child("Reopen the selected workspace to edit its instructions.")
                    }
                }
                "mobile" => panel.child(setting_group(ShellIcon::Smartphone, "Device pairing", cx).child(self.render_mobile_devices(busy,cx))),
                "desktop" => panel.child(setting_group(ShellIcon::Monitor, "App permissions", cx).child(self.render_desktop_assist(busy,cx))),
                "billing" => {
                    let billing_busy = busy && self.billing_activity_blocks_navigation(cx);
                    panel.child(self.analytics_panel(billing_busy,cx))
                },
                #[cfg(feature="standalone")]
                "connections" => panel.child(self.settings_connections_controls(busy, cx)),
                "control" => panel.child(self.control_settings(frame, cx)),
                "updates" | "about" => panel.child(setting_group(search::category_icon(id), if id == "updates" { "Release channel" } else { "MuseBench" }, cx).child(self.native_update_settings(Some(id), cx))),
                #[cfg(feature = "standalone")]
                "account" => panel.child(self.account_settings_controls(busy, cx)),
                "connection" => {
                    let connection = self.cli_target().is_some();
                    panel.child(self.cli_execution_summary())
                        .child(self.version_check_controls(busy, cx))
                        .child("Open Muse connection to check local CLI startup, inspect the host, or separately review sign-in and billing. Choose Check local Muse CLI for the local startup diagnostic.")
                        .child(if connection { "The checks use the selected saved Muse chat in Code." } else { "Select a saved Muse chat in Code to open its connection." })
                        .child(
                        Button::new("ordinary.settings.connection.open")
                            .label("Open Muse connection")
                            .on_activate(
                                busy || !connection,
                                cx.listener(|this, _, w, cx| this.open_settings_connection(w, cx)),
                            ),
                    )
                }
                _ if catalog(id) => panel.child(self.customize_controls(busy, cx)),
                _ => panel,
            };
        }

        for (group, ids) in [("Workspace", ["general", "code"]), ("Account & data", ["account", "billing"])] {
            let heading_id = if group == "Workspace" { "ordinary.settings.quick-access" } else { "ordinary.settings.overview.account-data" };
            let mut section = div().flex().flex_col().gap_1().p_3().rounded(px(16.)).border_1().border_color(cx.theme().border)
                .child(div().id(heading_id).px_2().role(Role::Heading).pb_1()
                    .text_sm().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().muted_foreground).child(group));
            for id in ids {
                if !self.supported_category(id) { continue; }
                let Some(category) = CATEGORIES.iter().find(|category| category.id == id) else { continue; };
                let row = div().w_full().flex().items_center().gap_3()
                    .child(Icon::new(search::category_icon(id)).size(px(18.)).text_color(cx.theme().primary))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(cx.theme().foreground).child(category.display_label()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(settings_description(id).unwrap_or_default())))
                    .child(Icon::new(ShellIcon::ChevronRight).size(px(16.)).text_color(cx.theme().muted_foreground));
                section = section.child(div()
                    .child(Button::new(SharedString::from(format!("ordinary.settings.quick.{id}")))
                        .ghost().w_full().h(px(58.)).px_2().rounded(px(7.))
                        .accessibility_label(category.display_label()).child(row)
                        .on_activate(busy || self.customize.pending, cx.listener(move |view, _, w, cx| {
                            view.select_settings_category(id, w, cx);
                        }))));
            }
            panel = panel.child(section);
        }
        if self.saved.inputs.worker().is_some() {
            panel = panel.child(Button::new("ordinary.settings.full")
                .label("Open full Settings").on_activate(busy, cx.listener(|view, _, w, cx| {
                    view.open_group(Some(ToolGroup::Appearance), w, cx);
                })));
        }
        panel
    }
}
