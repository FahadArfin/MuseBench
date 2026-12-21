use super::*;
use crate::ordinary_code_actor::{LocalSitesActor, SitesTicket};
use crate::ordinary_code_view::sites::{LaunchManifest, Version as Choice, valid_version, next_version_number, version_matches};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{assets::IconName, component::Icon};
use musebench_bridge::HostError;
use musebench_platform::ordinary_profile::SiteLaunchPreferences;

type Selection = (String, String, String);
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResultView {
    id: String,
    revision: String,
    draft_hash: String,
    value: SiteLaunchPreferences,
    warning: bool,
    versions: Vec<Choice>,
}
pub(super) struct LaunchUi {
    pub(super) current: Option<Selection>,
    pub(super) ticket: Option<SitesTicket>,
    saved: Option<SiteLaunchPreferences>,
    value: SiteLaunchPreferences,
    versions: Vec<Choice>,
    domain: Entity<InputState>,
    version_filter: Entity<InputState>,
    _watch: Subscription,
    _version_filter_watch: Subscription,
    initial: Option<Choice>,
    inspecting: Option<Choice>,
    manifest: Option<LaunchManifest>,
    file_notice: String,
    saving: bool,
    capture_after_save: Option<String>,
    capturing: bool,
    stale: bool,
    unknown: bool,
    notice: String,
}
impl LaunchUi {
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let domain = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("www.example.com")
                .validate(|v, _| v.encode_utf16().count() <= 253)
        });
        let watch = cx.subscribe_in(&domain, w, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(sites) = this.sites.as_mut() {
                    let l = &mut sites.launch;
                    if !l.stale && !l.unknown && l.ticket.is_none() && !l.capturing
                        && l.saved.as_ref().is_some_and(|value| value.domain.as_str() != l.domain.read(cx).value().as_ref())
                    {
                        l.notice.clear();
                    }
                }
                cx.notify()
            }
        });
        let version_filter = cx.new(|cx| InputState::new(w,cx).placeholder("Filter saved versions")
            .validate(|s,_| s.encode_utf16().count() <= 160 && !s.chars().any(char::is_control)));
        let version_filter_watch = cx.subscribe_in(&version_filter,w,|_,_,event,_,cx| {
            if matches!(event,InputEvent::Change) { cx.notify(); }
        });
        Self {
            current: None,
            ticket: None,
            saved: None,
            value: Default::default(),
            versions: Vec::new(),
            domain,
            version_filter,
            _watch: watch,
            _version_filter_watch: version_filter_watch,
            initial: None,
            inspecting: None,
            manifest: None,
            file_notice: String::new(),
            saving: false,
            capture_after_save: None,
            capturing: false,
            stale: false,
            unknown: false,
            notice: String::new(),
        }
    }
    fn edited(&self, cx: &App) -> SiteLaunchPreferences {
        let mut value = self.value.clone();
        value.domain = self.domain.read(cx).value().to_string();
        value
    }
    pub(super) fn dirty(&self, w: &mut Window, cx: &mut App) -> bool {
        self.current.is_some()
            && (self
                .domain
                .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                || self.version_filter.update(cx, |s,cx| s.marked_text_range(w,cx).is_some())
                || self.saved.as_ref().is_some_and(|s| *s != self.edited(cx)))
    }
    fn read(&mut self, actor: &LocalSitesActor, selection: Selection, initial: Option<Choice>) {
        if self.unknown || self.ticket.is_some() || self.capturing {
            return;
        }
        self.current = Some(selection.clone());
        self.saved = None;
        self.versions.clear();
        self.value = SiteLaunchPreferences::default();
        self.initial = initial;
        self.inspecting = None;
        self.manifest = None;
        self.file_notice.clear();
        self.capture_after_save = None;
        self.stale = false;
        self.saving = false;
        match actor.launch_setup(selection, None) {
            Ok(ticket) => {
                self.ticket = Some(ticket);
                self.notice = "Reading launch preferences…".into();
            }
            Err(_) => {
                self.stale = true;
                self.notice = "Could not read the selected site. Reopen its current draft.".into();
            }
        }
    }

    pub(super) fn hosting_ready(&self, cx: &App) -> bool {
        self.current.is_some() && self.ticket.is_none() && !self.capturing
            && !self.stale && !self.unknown
            && self.saved.as_ref().is_some_and(|saved| *saved == self.edited(cx))
    }

    /// Only a saved, reviewed planned version may enter a historical hosting
    /// review. The hosting owner independently verifies the immutable bundle.
    pub(super) fn hosting_planned_version(&self, cx: &App) -> Option<Choice> {
        if !self.hosting_ready(cx) || !self.checked() { return None; }
        self.selected().filter(|row| valid_version(row)).cloned()
    }

    fn selected(&self) -> Option<&Choice> {
        self.versions.iter().find(|v| v.id == self.value.version_id)
    }

    fn checked(&self) -> bool {
        self.value.version_id.is_empty() || self.manifest.as_ref()
            .is_some_and(|m| self.selected() == Some(&m.version))
    }

    fn inspect(&mut self, actor: &LocalSitesActor) {
        if self.ticket.is_some() || self.capturing || self.stale || self.unknown { return; }
        self.manifest = None;
        self.file_notice.clear();
        let Some(version) = self.selected().cloned() else { return };
        let Some((id, revision, hash)) = &self.current else { return };
        let query = serde_json::json!({"operation":"compareVersion","id":id,"revision":revision,
            "draftHash":hash,"versionId":version.id,"versionHash":version.hash});
        match actor.request(query) {
            Ok(ticket) => {
                self.ticket = Some(ticket);
                self.inspecting = Some(version);
                self.file_notice = "Checking the saved version files…".into();
            }
            Err(_) => self.file_notice = "Could not open these files. Check the saved version again.".into(),
        }
    }

    pub(super) fn poll(
        &mut self,
        site: &mut SitesUi,
        actor: &LocalSitesActor,
        active: bool,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let current = site.launch_selection();
        if self.capturing {
            if site.busy() { return false; }
            self.capturing = false;
            if !active {
                self.stale = true;
                self.notice = "Close setup and check the saved versions before continuing.".into();
                return true;
            }
            let created = self.current.as_ref()
                .and_then(|before| site.captured_launch_version(before, &self.versions));
            if let (Some(version), Some(selection)) = (created, current) {
                self.read(actor, selection, Some(version));
            } else {
                self.stale = true;
                self.unknown = site.unknown;
                self.notice = if site.unknown {
                    "Setup was saved. The version save could not be confirmed. Reopen Sites before trying again."
                } else {
                    "Setup was saved. Could not create a version. Close setup and check the saved draft."
                }.into();
            }
            return true;
        }
        let Some(done) = self.ticket.as_ref().and_then(SitesTicket::poll) else {
            return false;
        };
        self.ticket = None;
        let Some(expected) = self.current.clone() else {
            return true;
        };
        if let Some(version) = self.inspecting.take() {
            self.manifest = if current.as_ref() == Some(&expected) && self.selected() == Some(&version) {
                done.ok().and_then(|value| LaunchManifest::read(site, version, &self.versions, value))
            } else { None };
            self.file_notice = if self.manifest.is_some() { String::new() } else {
                "The saved files could not be verified. Check again, choose another version or clear the selection.".into()
            };
            return true;
        }
        let capture = self.capture_after_save.take();
        let data = done.and_then(|v| {
            serde_json::from_value::<ResultView>(v).map_err(|_| HostError::UnknownOutcome)
        });
        match data {
            Ok(r)
                if current.as_ref() == Some(&expected)
                    && (&r.id, &r.revision, &r.draft_hash)
                        == (&expected.0, &expected.1, &expected.2)
                    && r.versions.len() <= 30 && r.versions.iter().enumerate().all(|(i, row)|
                        valid_version(row) && r.versions[..i].iter().all(|other| other.id != row.id))
                    && self.initial.as_ref().is_none_or(|row| r.versions.contains(row))
                    && (!self.saving || self.versions == r.versions) =>
            {
                self.domain
                    .update(cx, |s, cx| s.set_value(r.value.domain.clone(), w, cx));
                self.value = r.value.clone();
                self.saved = Some(r.value);
                self.versions = r.versions;
                self.stale = false;
                let preselected = self.initial.take();
                self.notice = if r.warning {
                    "Saved launch preferences could not be loaded. You can save a new local setup."
                } else if self.saving {
                    "Preferences saved on this computer. Nothing was published."
                } else if preselected.is_some() {
                    "Review this version, then save setup to keep the selection."
                } else {
                    ""
                }
                .into();
                if let Some(row) = preselected { self.value.version_id = row.id; }
                if let Some(name) = capture {
                    self.capturing = active && self.saving
                        && site.version_label.read(cx).value().as_ref() == name.as_str()
                        && site.capture_launch_version(actor, &expected, &self.versions, w, cx);
                    self.notice = if self.capturing {
                        "Preferences saved. Capturing the saved draft…"
                    } else {
                        "Preferences saved. No version was created. Check the draft and version name."
                    }.into();
                } else if !self.saving && active {
                    self.inspect(actor);
                } else if !self.saving && self.selected().is_some() {
                    self.file_notice = "Check the selected files before saving setup.".into();
                }
            }
            Err(HostError::UnknownOutcome | HostError::Disconnected) if self.saving => {
                self.unknown = true;
                self.notice =
                    "The save outcome is uncertain. Reopen the workspace to check the preferences."
                        .into();
            }
            Ok(_) | Err(HostError::Stale | HostError::Conflict) => {
                self.stale = true;
                self.notice =
                    "The site or its preferences changed. Reload the saved setup before editing."
                        .into();
            }
            Err(_) => {
                if !self.saving { self.stale = true; }
                self.notice=if self.saving{"The setup could not be saved. Enter a domain such as www.example.com, or leave it empty."}else{"Launch preferences could not be loaded."}.into();
            }
        }
        self.saving = false;
        true
    }
}
impl OrdinaryStartupView {
    pub(super) fn launch_read(&mut self, initial: Option<Choice>, w: &mut Window, cx: &mut Context<Self>) {
        if self.site_actions_blocked() || self.preview_active() { return; }
        let Some(sites) = self.sites.as_mut() else {
            return;
        };
        if sites.released || sites.ui.busy() || sites.ui.composing(w, cx) || sites.launch.ticket.is_some()
            || sites.launch.domain.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
            || sites.launch.version_filter.update(cx, |s,cx| s.marked_text_range(w,cx).is_some())
            || sites.launch.capturing || sites.launch.unknown
            || sites.launch.current.is_some() && !sites.launch.stale {
            return;
        }
        if let Some(target) = sites.ui.launch_selection() {
            sites.launch.domain.update(cx, |field, cx| field.set_value("", w, cx));
            sites.launch.version_filter.update(cx, |field,cx| field.set_value("",w,cx));
            sites.launch.read(&sites.owner, target, initial);
            cx.notify();
        }
    }
    pub(super) fn site_setup_button(&self, cx: &mut Context<Self>) -> Div {
        let Some(sites) = self
            .sites
            .as_ref()
            .filter(|s| s.ui.launch_selection().is_some())
        else {
            return div();
        };
        div().child(
            Button::new("ordinary.sites.launch.open")
                .ghost()
                .icon(Icon::new(IconName::Share2))
                .label("Launch preferences")
                .on_activate(
                    sites.ui.busy() || self.closing || self.opening || sites.launch.unknown,
                    cx.listener(|this, _, w, cx| this.launch_read(None, w, cx)),
                ),
        )
    }
    fn save_launch_setup(&mut self, capture: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.site_actions_blocked() || self.preview_active() { return; }
        let Some(sites) = self.sites.as_mut() else { return; };
        let l = &mut sites.launch;
        if sites.released || l.ticket.is_some() || l.capturing || l.unknown || l.stale || l.saved.is_none()
            || !l.checked() || sites.ui.busy() || sites.ui.composing(w, cx)
            || l.domain.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
            || l.version_filter.update(cx, |s,cx| s.marked_text_range(w,cx).is_some())
        {
            return;
        }
        let Some(id) = l.current.clone()
            .filter(|t| Some(t) == sites.ui.launch_selection().as_ref()) else { return; };
        if capture && (l.versions.len() >= 30 || next_version_number(&l.versions).is_none() || l.versions.first().is_some_and(|v| v.hash == id.2)
            || sites.ui.launch_info(cx).is_none_or(|d| !d.can_capture()))
        {
            return;
        }
        let version_name = capture.then(|| sites.ui.version_label.read(cx).value().to_string());
        if version_name.as_ref().is_some_and(|s| s.chars().any(char::is_control)) {
            l.notice = "Use a version name without control characters.".into();
            cx.notify();
            return;
        }
        match sites.owner.launch_setup(id, Some(l.edited(cx))) {
            Ok(t) => {
                l.ticket = Some(t);
                l.saving = true;
                l.capture_after_save = version_name;
                l.notice = "Saving launch preferences…".into();
            }
            Err(_) => l.notice = "The saved site is unavailable.".into(),
        }
        cx.notify();
    }

    pub(super) fn site_setup_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sites = self.sites.as_ref().unwrap();
        let launch = &sites.launch;
        let pending = launch.ticket.is_some() || launch.capturing || sites.ui.busy();
        let current = sites.ui.launch_selection() == launch.current;
        let draft = current.then(|| sites.ui.launch_info(cx)).flatten();
        let disabled =
            pending || !current || launch.saved.is_none() || launch.stale || launch.unknown || self.closing;
        let mut area = div()
            .id("ordinary.sites.launch")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_4()
            .px_4()
            .py_4()
            .child(div().flex().flex_col().gap_1()
                .child(div().id("ordinary.sites.launch.heading").role(Role::Heading)
                    .text_2xl().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground)
                    .child("Sharing and publishing"))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child("Saving these local preferences does not publish files or change visitor access.")));
        area = area.child(div().text_sm().text_color(cx.theme().muted_foreground)
            .child("Imported sites may include local launch plans. Review them before setting up hosting."));
        if let Some(draft) = &draft {
            let mut preview = div().flex().flex_col().gap_2().p_3().rounded_xl()
                .border_1().border_color(cx.theme().border).bg(cx.theme().muted)
                .child(div().id("ordinary.sites.launch.preview").role(Role::Heading)
                    .text_sm().text_color(cx.theme().muted_foreground).child("Sharing preview"))
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(draft.title.clone()))
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(
                    if draft.description.trim().is_empty() {
                        "Add a description in Site settings to introduce the site.".to_owned()
                    } else { draft.description.clone() }));
            if draft.may_be_hosted {
                preview = preview.child(div().text_sm().child("This site may have an existing hosting connection. Its address and permissions will stay unchanged."));
            }
            area = area.child(preview);
        }
        let mut access = div().flex().flex_col().gap_2()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Planned access"));
        let mut choices = div().flex().flex_wrap().gap_2();
        for (audience, label) in [
            ("private", "Only me"),
            ("unlisted", "Anyone with the link"),
            ("public", "Public"),
        ] {
            choices = choices.child(
                Button::new(format!("ordinary.sites.launch.access.{audience}"))
                    .outline()
                    .label(if launch.value.audience == audience {
                        format!("{label} · selected")
                    } else {
                        label.to_owned()
                    })
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, _, cx| {
                            let l = &mut this.sites.as_mut().unwrap().launch;
                            l.value.audience = audience.into();
                            if audience != "public" {
                                l.value.discoverable = false;
                            }
                            l.notice.clear();
                            cx.notify();
                        }),
                    ),
            );
        }
        area = area.child(access.child(choices));
        area = area.child(div().flex().flex_col().gap_2()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Custom domain"))
            .child(
                Input::new(&launch.domain)
                    .aria_label("Planned custom domain")
                    .disabled(disabled),
            )
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Optional. Enter a domain such as www.example.com. Saving does not reserve it or change DNS."))
            .child(
                Button::new("ordinary.sites.launch.discovery")
                    .ghost()
                    .label(if launch.value.discoverable {
                        "Allow search engine discovery · on"
                    } else {
                        "Allow search engine discovery · off"
                    })
                    .on_activate(
                        disabled || launch.value.audience != "public",
                        cx.listener(|this, _, _, cx| {
                            let l = &mut this.sites.as_mut().unwrap().launch;
                            l.value.discoverable = !l.value.discoverable;
                            l.notice.clear();
                            cx.notify();
                        }),
                    ),
            ));
        let mut versions = div().flex().flex_col().gap_2()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("Planned version"));
        if !launch.value.version_id.is_empty()
            && !launch
                .versions
                .iter()
                .any(|r| r.id == launch.value.version_id)
        {
            versions = versions.child(
                "The previously selected version is unavailable. Clear the planned version or choose another saved version before saving setup.",
            );
        }
        let clear = launch.value.version_id.is_empty();
        let clear_owner = launch.current.clone();
        let clear_version = launch.value.version_id.clone();
        versions = versions.child(
            Button::new("ordinary.sites.launch.version.none")
                .label(if clear {
                    "Choose a saved version · selected"
                } else {
                    "Clear planned version"
                })
                .on_activate(
                    disabled || clear,
                    cx.listener(move |this, _, w, cx| {
                        let Some(sites) = this.sites.as_mut() else { return; };
                        let l = &mut sites.launch;
                        if l.current != clear_owner || sites.ui.launch_selection() != clear_owner
                            || l.value.version_id != clear_version || l.ticket.is_some() || l.capturing
                            || l.unknown || l.stale || l.saved.is_none()
                            || l.version_filter.update(cx, |s,cx|s.marked_text_range(w,cx).is_some()) { return; }
                        l.value.version_id.clear();
                        l.manifest = None;
                        l.file_notice.clear();
                        l.notice.clear();
                        cx.notify();
                    }),
                ),
        );
        let query = launch.version_filter.read(cx).value().to_string();
        let shown = launch.versions.iter().filter(|row|version_matches(row,&query)).count();
        if launch.saved.is_some() {
            versions = versions.child(Input::new(&launch.version_filter).aria_label("Filter planned versions by label or number").disabled(disabled))
                .child(format!("{} of 30 saved version slots in use · {shown} shown",launch.versions.len()));
        }
        if !query.is_empty() {
            let expected = launch.current.clone();
            versions = versions.child(Button::new("ordinary.sites.launch.version.filter.clear").label("Clear planned version filter")
                .on_activate(disabled,cx.listener(move |this,_,w,cx| {
                    let Some(sites) = this.sites.as_mut() else { return; };
                    let l = &mut sites.launch;
                    if l.current != expected || sites.ui.launch_selection() != expected
                        || l.ticket.is_some() || l.capturing || l.unknown || l.stale || l.saved.is_none()
                        || l.version_filter.update(cx, |s,cx|s.marked_text_range(w,cx).is_some()) { return; }
                    l.version_filter.update(cx, |field,cx|field.set_value("",w,cx));
                    cx.notify();
                })));
        }
        let planned = launch.selected();
        let draft_version = launch.current.as_ref().and_then(|(_,_,hash)| launch.versions.iter().find(|row| &row.hash == hash));
        if let Some(row) = planned.or(draft_version) {
            let row = row.clone();
            let expected = launch.current.clone();
            let revealed = shown == 1 && version_matches(&row,&query);
            let label = if planned.is_some() { "Reveal planned version" } else { "Reveal current draft version" };
            versions = versions.child(Button::new("ordinary.sites.launch.version.filter.reveal")
                .label(format!("{label} {}",row.number))
                .on_activate(disabled || revealed,cx.listener(move |this,_,w,cx| {
                    let Some(sites) = this.sites.as_mut() else { return; };
                    let l = &mut sites.launch;
                    if l.current != expected || sites.ui.launch_selection() != expected
                        || l.ticket.is_some() || l.capturing || l.unknown || l.stale || l.saved.is_none()
                        || !l.versions.contains(&row)
                        || l.version_filter.update(cx, |s,cx|s.marked_text_range(w,cx).is_some()) { return; }
                    l.version_filter.update(cx, |field,cx|field.set_value(format!("v{}",row.number),w,cx));
                    cx.notify();
                })));
        }
        if shown == 0 && !launch.versions.is_empty() {
            versions = versions.child("No saved versions match this filter.");
        }
        let mut version_choices = div().flex().flex_wrap().gap_2();
        for row in launch.versions.iter().filter(|row| version_matches(row,&query)) {
            let id = row.id.clone();
            let reviewed_row = row.clone();
            let expected = launch.current.clone();
            let label = row
                .label
                .as_deref()
                .map(|s| s.chars().flat_map(char::escape_debug).collect::<String>())
                .unwrap_or_else(|| format!("Version {}", row.number));
            let selected = launch.value.version_id == id;
            version_choices = version_choices.child(
                Button::new(format!("ordinary.sites.launch.version.{id}"))
                    .outline()
                    .label(format!(
                        "{label} · v{}{}",
                        row.number,
                        if selected { " · selected" } else { "" }
                    ))
                    .on_activate(
                        disabled || selected,
                        cx.listener(move |this, _, w, cx| {
                            let Some(sites) = this.sites.as_mut() else { return; };
                            let l = &mut sites.launch;
                            if l.current != expected || sites.ui.launch_selection() != expected
                                || l.ticket.is_some() || l.capturing || l.stale || l.unknown || l.saved.is_none()
                                || !l.versions.contains(&reviewed_row)
                                || l.version_filter.update(cx, |s,cx|s.marked_text_range(w,cx).is_some()) {
                                return;
                            }
                            l.value.version_id = id.clone();
                            l.notice.clear();
                            l.inspect(&sites.owner);
                            cx.notify();
                        }),
                    ),
            );
        }
        area = area.child(versions.child(version_choices));
        let mut checklist = div().flex().flex_col().gap_2().p_3().rounded_lg()
            .border_1().border_color(cx.theme().border)
            .child(div().id("ordinary.sites.launch.checklist").role(Role::Heading)
                .text_lg().font_weight(FontWeight::SEMIBOLD).child("Launch checklist"));
        if let Some(draft) = &draft {
            checklist = checklist.child("Draft saved locally")
                .child(match draft.unsaved {
                    0 => "All source edits for this site are saved.".to_owned(),
                    1 => "One source file has unsaved edits.".to_owned(),
                    n => format!("{n} source files have unsaved edits."),
                });
            if draft.metadata {
                checklist = checklist.child("The preview shows saved details. Save your Site settings edits before capturing a version.");
            }
            if draft.other_edits {
                checklist = checklist.child("Unsaved edits in other sites stay in this window and are excluded from this version.");
            }
        }
        if let Some(files) = &launch.manifest {
            let total = files.lines.len().div_ceil(8);
            checklist = checklist.child(div().id("ordinary.sites.launch.summary").role(Role::Status).child(files.summary.clone()))
                .child("Only the selected version is included. This review does not run pages or scripts.")
                .child(format!("File comparison · page {} of {total}", files.page + 1));
            for (index, row) in files.lines.iter().enumerate().skip(files.page * 8).take(8) {
                checklist = checklist.child(div().id(SharedString::from(format!("ordinary.sites.launch.files.row.{index}")))
                    .role(Role::Label).aria_value(row.clone()).child(row.clone()));
            }
            if total > 1 {
                for (id, label, next) in [
                    ("previous", "Previous files", files.page.saturating_sub(1)),
                    ("next", "Next files", (files.page + 1).min(total - 1)),
                ] {
                    let version = files.version.id.clone();
                    let page = files.page;
                    checklist = checklist.child(Button::new(format!("ordinary.sites.launch.files.{id}"))
                        .label(label).on_activate(disabled || next == page, cx.listener(move |this, _, _, cx| {
                            if let Some(current) = this.sites.as_mut().and_then(|s| s.launch.manifest.as_mut())
                                .filter(|m| m.version.id == version && m.page == page && next < m.lines.len().div_ceil(8))
                            {
                                current.page = next;
                                cx.notify();
                            }
                        })));
                }
            }
        } else if clear {
            checklist = checklist.child("Choose a saved version for the launch plan.");
        }
        if !launch.file_notice.is_empty() {
            checklist = checklist.child(div().id("ordinary.sites.launch.files.notice").role(Role::Status)
                .child(launch.file_notice.clone()));
            if launch.inspecting.is_none() && launch.selected().is_some() {
                checklist = checklist.child(Button::new("ordinary.sites.launch.files.check").label("Check files again")
                    .on_activate(disabled, cx.listener(|this, _, _, cx| {
                        let sites = this.sites.as_mut().unwrap();
                        sites.launch.inspect(&sites.owner);
                        cx.notify();
                    })));
            }
        }
        if let Some((_, _, hash)) = &launch.current {
            if launch.versions.first().is_some_and(|row| &row.hash == hash) {
                checklist = checklist.child("The newest version matches your saved files.");
            } else if launch.versions.len() >= 30 {
                checklist = checklist.child("All 30 saved version slots are in use.");
            } else if let Some(number) = next_version_number(&launch.versions).filter(|_| launch.saved.is_some()) {
                let blocked = disabled || !launch.checked() || draft.as_ref().is_none_or(|d| !d.can_capture());
                checklist = checklist.child(Input::new(&sites.ui.version_label).aria_label("New version name (optional)").disabled(disabled))
                    .child(Button::new("ordinary.sites.launch.capture")
                        .label(format!("Save setup and create version {number}"))
                        .on_activate(blocked, cx.listener(|this, _, w, cx| this.save_launch_setup(true, w, cx))))
                    .child("The new version will open here for review. Save setup again to keep it as your choice.");
            } else if launch.saved.is_some() && next_version_number(&launch.versions).is_none() {
                checklist = checklist.child("Native version numbering is exhausted. Existing saved versions remain available.");
            }
        }
        area = area.child(checklist);
        if !launch.notice.is_empty() {
            area = area.child(
                div()
                    .id("ordinary.sites.launch.notice")
                    .role(Role::Status)
                    .child(launch.notice.clone()),
            );
        }
        let actions = div().flex().flex_wrap().items_center().gap_2().pt_3()
            .border_t_1().border_color(cx.theme().border).child(
            Button::new("ordinary.sites.launch.save")
                .primary()
                .label("Save setup")
                .on_activate(
                    disabled || !launch.checked(),
                    cx.listener(|this, _, w, cx| this.save_launch_setup(false, w, cx)),
                ),
        )
        .child(Button::new("ordinary.sites.launch.publish").outline().label("Manage Netlify hosting…")
            .on_activate(disabled || !launch.hosting_ready(cx) || sites.ui.dirty(cx),
                cx.listener(|this,_,w,cx| this.hosting_open(w,cx))))
        .child(
            Button::new("ordinary.sites.launch.reload")
                .ghost()
                .label(if launch.saved.as_ref().is_some_and(|s| *s != launch.edited(cx)) {
                    "Discard setup edits and reload"
                } else { "Reload saved setup" })
                .on_activate(
                    pending || launch.unknown || !launch.stale,
                    cx.listener(|this, _, w, cx| this.launch_read(None, w, cx)),
                ),
        )
        .child(
            Button::new("ordinary.sites.launch.close")
                .ghost()
                .label(
                    if launch
                        .saved
                        .as_ref()
                        .is_some_and(|s| *s != launch.edited(cx))
                    {
                        "Discard setup edits and close"
                    } else {
                        "Close launch preferences"
                    },
                )
                .on_activate(
                    pending,
                    cx.listener(|this, _, w, cx| {
                        let sites = this.sites.as_mut().unwrap();
                        if sites.ui.busy() || sites.ui.composing(w, cx) { return; }
                        let launch = &mut sites.launch;
                        if launch.ticket.is_some() || launch.capturing
                            || launch.domain.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                        {
                            return;
                        }
                        launch.current = None;
                        launch.saved = None;
                        launch.manifest = None;
                        launch.versions.clear();
                        cx.notify();
                    }),
                ),
        );
        area.child(actions)
    }
}
