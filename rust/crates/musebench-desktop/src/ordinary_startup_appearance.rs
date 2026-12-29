use super::*;
use gpui_kit::component::Selectable;
use crate::settings_destination::{apply_appearance_preferences, SystemContrast};
use musebench_platform::ordinary_profile::{AppearanceError, SavedAppearance};
#[path = "ordinary_startup_chat_defaults.rs"]
mod chat_defaults;
#[path="ordinary_notification_controls.rs"]
mod alert_controls;
#[path = "ordinary_storage_report.rs"]
mod storage;
include!("ordinary_settings_preference_export.rs");
include!("ordinary_settings_preferences.rs");

// Keep the control names and actions on the original buttons while giving each
// preference a consistent label, description, and compact control area.
fn preference_heading(id: &'static str, title: &'static str, cx: &App) -> Stateful<Div> {
    div().id(id).role(Role::Heading).text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground)
        .pt_3().pb_1().child(title)
}

fn preference_row(
    title: &'static str,
    description: &'static str,
    controls: impl IntoElement,
    cx: &App,
) -> Div {
    div().w_full().min_w_0().flex().flex_wrap().items_center().justify_between()
        .gap_3().py(px(14.)).border_b_1().border_color(cx.theme().border)
        .child(div().flex_1().min_w(px(150.)).flex().flex_col().gap_1()
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground).child(title))
            .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .child(description)))
        .child(div().flex_none().child(controls))
}

fn segment_surface(cx: &App) -> Div {
    div().flex().items_center().gap(px(2.)).p(px(3.)).rounded(px(13.))
        .bg(cx.theme().muted)
}

fn segment_button(button: Button, selected: bool, cx: &App) -> Button {
    let theme = cx.theme();
    button.ghost().compact().rounded(px(10.)).selected(selected).toggled(selected)
        .border_1().border_color(if selected { theme.border } else { theme.muted })
        .bg(if selected { theme.background } else { theme.muted })
        .text_color(if selected { theme.foreground } else { theme.muted_foreground })
}

fn preference_choice_label(key: &str, value: &str) -> &'static str {
    match (key, value) {
        ("theme", "dark") => "Dark", ("theme", "light") => "Light", ("theme", "system") => "System",
        ("size", "small") => "Small", ("size", "medium") => "Medium", ("size", "large") => "Large",
        ("font", "system") => "System", ("font", "mono") => "Monospace",
        ("transcript", "narrow") => "Narrow", ("transcript", "wide") => "Wide",
        ("sidebar", "show") => "Show", ("sidebar", "hide") => "Hide",
        ("enterToSend", "on") => "Enter", ("enterToSend", "off") => "Ctrl+Enter",
        ("autoPreviewFiles", "on") => "Automatic", ("autoPreviewFiles", "off") => "Manual",
        ("showPredictions", "on") => "Show", ("showPredictions", "off") => "Hide",
        ("musePredictions", "on") => "Muse", ("musePredictions", "off") => "Local only",
        (_, "on") => "On", (_, "off") => "Off",
        _ => "Default",
    }
}

pub(super) struct Appearance {
    pub(super) review: Option<Arc<SavedAppearance>>,
    pub(super) writing: bool,
    contrast: Option<SystemContrast>,
    system_animations: Option<bool>,
    message: String,
    volume: Option<alert_controls::Volume>,
    exports_open: bool,
    export_details: bool,
    storage: storage::Pane,
}
impl Appearance {
    pub(super) fn new(review: Option<Arc<SavedAppearance>>) -> Self {
        Self {
            review,
            writing: false,
            contrast: SystemContrast::read(),
            system_animations: crate::settings_destination::system_client_area_animations(),
            message: String::new(),
            volume: None,
            exports_open: false,
            export_details: false,
            storage: Default::default(),
        }
    }
    pub(super) fn apply(&self, window: &mut Window, cx: &mut App) {
        let preferences = self
            .review
            .as_ref()
            .map(|r| r.value.as_preferences())
            .unwrap_or_default();
        apply_appearance_preferences(&preferences, window, cx);
    }
    pub(super) fn collapsed(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(|r| r.value.sidebar_collapsed)
    }
    pub(super) fn wide(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(|r| r.value.wide_transcript)
    }
}
impl OrdinaryStartupView {
    pub(super) fn watch_contrast(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let keep = this.update_in(cx, |this, window, cx| {
                if this.has_full_view() || this.closing {
                    return false;
                }
                let contrast = SystemContrast::read();
                let animations=crate::settings_destination::system_client_area_animations();
                if contrast != this.appearance.contrast || animations != this.appearance.system_animations {
                    this.appearance.system_animations=animations;
                    this.appearance.contrast = contrast;
                    this.appearance.apply(window, cx);
                    cx.notify();
                }
                true
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }
    pub(super) fn save_saved_appearance(
        &mut self,
        key: &'static str,
        value: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.closing || self.has_full_view() {
            return;
        }
        let Some(review) = self.appearance.review.clone() else {
            return;
        };
        let Some(next) =
            crate::ordinary_appearance_choices::change(review.value.clone(), key, value)
        else {
            return;
        };
        self.commit_appearance(review, next, key, window, cx);
    }
    pub(super) fn commit_appearance(&mut self, review: Arc<SavedAppearance>,
        next: musebench_platform::ordinary_profile::OrdinaryAppearance, key: &'static str,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.appearance.writing || self.busy() || self.closing || self.has_full_view()
            || !self.appearance.review.as_ref().is_some_and(|r| Arc::ptr_eq(r,&review)) { return; }
        if next == review.value {
            return;
        }
        self.appearance.writing = true;
        let (saving, saved_label) = match key {
            "defaultReasoning" | "defaultApproval" => ("Saving new chat defaults…", "New chat defaults saved."),
            "windowsDictation" | "voiceCall" => ("Saving voice settings…", "Voice settings saved."),
            "notifyCompletion" | "notifyAttention" | "notificationSound" | "notificationTone" | "notificationIntensity" =>
                ("Saving notification preferences…", "Notification preferences saved."),
            "enterToSend" | "showPredictions" | "musePredictions" | "autoPreviewFiles"
                | "suggestionSource" => ("Saving chat preference…", "Chat preference saved."),
            _ => ("Saving appearance…", "Appearance saved."),
        };
        self.appearance.message = saving.into();
        let updated = cx
            .background_executor()
            .spawn(async move { review.save(&next) });
        cx.spawn_in(window,async move|this,cx|{
            let result=updated.await;
            let _=this.update_in(cx,|this,window,cx|{
                this.appearance.writing=false;
                match result{
                    Ok(saved)=>{this.appearance.review=Some(Arc::new(saved));this.appearance.message=saved_label.into();this.appearance.apply(window,cx);}
                    Err(e)=>{this.appearance.review=None;this.appearance.message=match e{
                        AppearanceError::Conflict=>"Saved preferences changed in another window. Reload them and choose your change again.",
                        _=>"The change could not be confirmed. Reload saved preferences before making another change.",
                    }.into();}
                }
                if key == "voiceCall" {this.voice_preferences_finished(window,cx);}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn render_notification_preferences(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_h_0()
            .child(self.preference_status("ordinary.settings.notifications.status", busy, cx));
        let Some(review) = &self.appearance.review else {
            return panel;
        };
        panel = panel.child(preference_heading("ordinary.settings.notifications.heading", "Task alerts", cx))
            .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .child("While MuseBench is in the background"));
        for (key, title, description, enabled) in [
            ("notifyCompletion", "Task completions", "Alert when a Muse Code task finishes.", review.value.notify_completion),
            ("notifyAttention", "Needs attention", "Alert when a task needs your input.", review.value.notify_attention),
            ("notificationSound", "Notification sound", "Play a sound with task alerts.", review.value.notification_sound),
        ] {
            let value = if enabled {"off"} else {"on"};
            let id=SharedString::from(format!("ordinary.settings.notifications.{key}"));
            let reviewed = review.clone();
            let track = div().w(px(34.)).h(px(20.)).rounded_full().p(px(2.))
                .flex().items_center().justify_between()
                .bg(if enabled { cx.theme().primary } else { cx.theme().border });
            let thumb = div().size(px(16.)).rounded_full()
                .bg(if enabled { cx.theme().primary_foreground } else { cx.theme().muted_foreground });
            let track = if enabled { track.justify_end() } else { track.justify_start() }.child(thumb);
            let control = Button::new(id.clone()).accessibility_id(id).ghost().compact()
                .role(Role::Switch).toggled(enabled).accessibility_label(title)
                .child(track).on_activate(busy, cx.listener(move |this, _, w, cx|
                    this.save_reviewed_preference(&reviewed, key, value, w, cx)));
            panel = panel.child(preference_row(title, description, control, cx));
        }
        #[cfg(feature = "standalone")]
        { panel = panel.children(self.completion_snooze_controls(cx)); }
        panel = panel.child(self.alert_controls(review, busy, cx));
        if review.value.notification_sound && !review.value.notify_completion && !review.value.notify_attention {
            panel = panel.child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .child("Turn on a task alert to hear its notification sound."));
        }
        panel
    }
    pub(super) fn render_saved_appearance(
        &self,
        overview: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut panel = div()
            .id("ordinary.appearance.controls")
            .role(Role::Group)
            .aria_label("Appearance and chat settings")
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll();
        panel = panel.child(self.preference_status("ordinary.appearance.status", busy, cx));
        if let Some(current) = &self.appearance.review {
            for (id, title, options) in crate::ordinary_appearance_choices::groups(&current.value)
                .into_iter()
                .chain(crate::ordinary_appearance_choices::composer_groups(&current.value)) {
                let heading = match id {
                    "ordinary.appearance.theme.group" => Some(("ordinary.appearance.heading", "Appearance")),
                    "ordinary.settings.compose.generated" => Some(("ordinary.settings.composer.heading", "Composer")),
                    _ => None,
                };
                if let Some((id, label)) = heading {
                    panel = panel.child(preference_heading(id, label, cx));
                }
                let title = if id == "ordinary.appearance.motion.group" { "Reduce motion" } else { title };
                let description = match id {
                    "ordinary.appearance.theme.group" => "Choose the workspace color theme.",
                    "ordinary.appearance.size.group" => "Adjust text size throughout the workspace.",
                    "ordinary.appearance.font.group" => "Choose the font used in the workspace.",
                    "ordinary.appearance.motion.group" => "Limit animation and transitions.",
                    "ordinary.appearance.transcript.group" => "Set the width of the conversation and composer.",
                    "ordinary.appearance.sidebar.group" => "Choose whether the sidebar opens by default.",
                    "ordinary.settings.compose.generated" => "Open the first linked document after a reply when the composer is empty.",
                    "ordinary.settings.compose.submit" if current.value.enter_to_send => "Enter sends the message. Shift+Enter starts a new line.",
                    "ordinary.settings.compose.submit" => "Enter starts a new line. Ctrl+Enter sends the message.",
                    "ordinary.settings.compose.suggestions" => "Tab inserts the suggested follow-up as an editable draft.",
                    "ordinary.settings.compose.muse-predictions" => "Background Muse requests can use your normal allowance.",
                    _ => "",
                };
                let mut group = segment_surface(cx);
                for (button, label, key, value, selected) in options {
                    let reviewed = current.clone();
                    group = group.child(segment_button(Button::new(button).accessibility_id(button), selected, cx)
                        .label(preference_choice_label(key, value)).accessibility_label(label).on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            this.save_reviewed_preference(&reviewed, key, value, w, cx)
                        }),
                    ));
                }
                panel = panel.child(div().id(id).role(Role::Group).aria_label(title)
                    .child(preference_row(title, description, group, cx)));
            }
            if overview {
                panel = panel.child(self.render_new_chat_defaults(&current.value.chat_defaults, busy, cx));
                panel = panel.child(shortcuts::shortcut_reference(current.value.enter_to_send, &self.keyboard, cx));
            }
        }
        if !overview { return panel; }
        if self.saved.inputs.worker().is_none() {return panel;}
        panel.child(
            Button::new("ordinary.settings.full")
                .label("Open full Settings")
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| {
                        this.open_group(Some(ToolGroup::Appearance), w, cx)
                    }),
                ),
        )
    }
}
