use super::*;
use crate::settings_destination::SystemContrast;
use std::time::Instant;
use crate::ordinary_code_actor::AppearanceTicket;
use musebench_platform::ordinary_profile::OrdinaryAppearance;

pub(super) struct AppearanceUi {
    pub current: Option<OrdinaryAppearance>,
    pub ticket: Option<AppearanceTicket>,
    system_contrast: Option<SystemContrast>,
    next_system_check: Instant,
    pub pending_write: bool,
    pending_sidebar: bool,
    pub message: String,
}
impl AppearanceUi {
    pub fn new(actor: &OrdinaryCodeActor) -> Self {
        let ticket = actor.read_appearance().ok();
        let message = if ticket.is_some() {
            "Loading appearance…"
        } else {
            "Appearance is unavailable."
        };
        Self {
            current: None,
            ticket,
            system_contrast: SystemContrast::read(),
            next_system_check: Instant::now(),
            pending_write: false,
            pending_sidebar: false,
            message: message.into(),
        }
    }
}
impl OrdinaryCodeView {
    pub(super) fn conversation_column(
        &self,
        history: impl IntoElement,
        composer: impl IntoElement,
    ) -> Div {
        let wide = self.appearance.current.as_ref().is_some_and(|prefs| prefs.wide_transcript);
        let column = div().w_full().max_w(px(if wide { 1080.0 } else { 800.0 }))
            .min_w_0().min_h_0().flex().flex_col().child(history).child(composer);
        div().w_full().flex_1().min_h_0().flex().justify_center().child(column)
    }

    pub(super) fn poll_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The Windows backend only sends a GPUI appearance callback for light/dark
        // changes. A custom contrast palette can change while that value stays fixed.
        let now = Instant::now();
        let mut palette_changed = false;
        if now >= self.appearance.next_system_check {
            self.appearance.next_system_check = now + Duration::from_secs(2);
            let palette = SystemContrast::read();
            if palette != self.appearance.system_contrast {
                self.appearance.system_contrast = palette;
                let prefs = self.appearance.current.as_ref().map(OrdinaryAppearance::as_preferences).unwrap_or_default();
                crate::settings_destination::apply_appearance_preferences(&prefs, window, cx);
                palette_changed = true;
            }
        }
        let Some(ticket) = self.appearance.ticket.take() else {
            return palette_changed;
        };
        let Some(result) = ticket.poll() else {
            self.appearance.ticket = Some(ticket);
            return palette_changed;
        };
        let writing = self.appearance.pending_write;
        let apply_sidebar = !writing || self.appearance.pending_sidebar;
        self.appearance.pending_write = false;
        self.appearance.pending_sidebar = false;
        match result {
            Ok(value) => {
                if apply_sidebar { self.sidebar_hidden = value.sidebar_collapsed; }
                crate::settings_destination::apply_appearance_preferences(
                    &value.as_preferences(),
                    window,
                    cx,
                );
                self.appearance.current = Some(value);
                self.appearance.message = if writing {
                    "Appearance saved."
                } else {
                    "Appearance loaded."
                }
                .into();
            }
            Err(_) => {
                self.appearance.current = None;
                self.appearance.message = if writing {
                    "Appearance was not confirmed. Reopen to review saved settings."
                } else {
                    "Saved appearance is unavailable. Original settings are preserved."
                }
                .into();
            }
        }
        true
    }
    fn save_appearance_change(&mut self, which: &str, value: &str) {
        if self.closing || self.actor_stopped || self.appearance.ticket.is_some() {
            return;
        }
        let Some(next) = self.appearance.current.clone() else {
            return;
        };
        let Some(next)=crate::ordinary_appearance_choices::change(next,which,value) else{return};
        match self.actor.save_appearance(next) {
            Ok(ticket) => {
                self.appearance.pending_write = true;
                self.appearance.pending_sidebar = which == "sidebar";
                self.appearance.ticket = Some(ticket);
                self.appearance.message = "Saving appearance…".into();
            }
            Err(_) => self.appearance.message = "Appearance change was not admitted.".into(),
        }
    }
    pub(super) fn appearance_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel
            .child(
                div()
                    .id("ordinary.appearance.heading")
                    .role(Role::Heading)
                    .aria_label("Settings")
                    .child("Settings"),
            )
            .child(
                div()
                    .id("ordinary.appearance.status")
                    .role(Role::Status)
                    .aria_label(self.appearance.message.clone())
                    .child(self.appearance.message.clone()),
            );
        panel = self.transcript_control(panel, self.closing || self.stale || self.pending.is_some(), cx);
        let Some(current) = &self.appearance.current else {
            return integration_availability(panel);
        };
        let disabled = self.closing || self.actor_stopped || self.appearance.ticket.is_some();
        for (group_id, group_title, options) in crate::ordinary_appearance_choices::groups(current) {
            let mut row = div()
                .id(group_id)
                .role(Role::Group)
                .aria_label(group_title)
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().child(group_title));
            for (id, title, key, value, selected) in options {
                let label = if selected {
                    format!("{title} (selected)")
                } else {
                    title.into()
                };
                row = row.child(
                    Button::new(id)
                        .label(label)
                        .disabled(disabled || selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_appearance_change(key, value);
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(row);
        }
        integration_availability(panel)
    }
}

fn integration_availability(panel: Stateful<Div>) -> Stateful<Div> {
        panel
            .child(div().id("ordinary.settings.diagnostics.heading").role(Role::Heading)
                .aria_label("Integration availability").child("Integration availability"))
            .child(div().id("ordinary.settings.diagnostics.personal").role(Role::Status)
                .aria_label("Personal and Meta use an offline local fixture. Live accounts are unavailable.")
                .child("Personal and Meta use an offline local fixture. Live accounts are unavailable."))
            .child(div().id("ordinary.settings.diagnostics.runtime").role(Role::Status)
                .aria_label("Model discovery, MSP and workspace tools are unavailable in this ordinary window.")
                .child("Model discovery, MSP and workspace tools are unavailable in this ordinary window."))
            .child(div().id("ordinary.settings.diagnostics.accounts").role(Role::Status)
                .aria_label("Account, credential and external integration settings are unavailable.")
                .child("Account, credential and external integration settings are unavailable."))
}
