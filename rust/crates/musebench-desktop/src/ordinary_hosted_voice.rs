use super::*;
use gpui_kit::component::Icon;
use std::rc::Rc;

#[derive(Default)]
pub(super) struct HostedVoice {
    pending: Option<Rc<()>>,
    challenge: Option<(String, String)>,
    disconnecting: bool,
    message: Option<&'static str>,
}

impl HostedVoice {
    fn owns(&self, ticket: &Rc<()>) -> bool {
        self.pending.as_ref().is_some_and(|p| Rc::ptr_eq(p, ticket))
    }

    pub(super) fn finish(&mut self, message: Option<&'static str>) {
        self.pending = None;
        self.challenge = None;
        self.message = message;
    }
}

enum Origin {
    Composer(std::rc::Weak<VoiceStart>),
    Account,
    Voice,
}

impl Origin {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        if v.closing {
            return false;
        }
        match self {
            Self::Composer(request) => v
                .composer
                .voice
                .quick
                .as_ref()
                .is_some_and(|q| request.ptr_eq(&Rc::downgrade(q)) && v.voice_start_current(q)),
            Self::Account => v.voice_onboarding_visible(),
            Self::Voice => v.selected_settings_category() == Some("voice"),
        }
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn hosted_voice_selected(&self) -> bool {
        self.saved.profile.hosted_voice_active() && self.saved.profile.voice_keywords().is_err()
    }

    pub(in crate::ordinary_startup_view) fn hosted_voice_pending(&self) -> bool {
        let state = &self.composer.voice.hosted;
        state.pending.is_some() || state.disconnecting
    }

    pub(in crate::ordinary_startup_view) fn cancel_voice_login(&mut self) {
        self.composer.voice.hosted.finish(None);
    }

    fn connect_voice_account(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hosted_voice_pending()
            || self.voice_in_progress()
            || self.saved.profile.voice_ready()
        {
            return;
        }
        let origin = if self.voice_onboarding_visible() {
            Origin::Account
        } else if self.selected_settings_category() == Some("voice") {
            Origin::Voice
        } else if let Some(q) = &self.composer.voice.quick {
            Origin::Composer(Rc::downgrade(q))
        } else {
            return;
        };
        if !origin.current(self) {
            return;
        }
        let ticket = Rc::new(());
        let state = &mut self.composer.voice.hosted;
        state.finish(None);
        state.pending = Some(ticket.clone());
        let profile = self.saved.profile.clone();
        let worker = profile.clone();
        let login = cx
            .background_executor()
            .spawn(async move { worker.begin_hosted_voice() });
        cx.spawn_in(w, async move |view, cx| {
            let current = |v: &OrdinaryStartupView| {
                v.composer.voice.hosted.owns(&ticket)
                    && Arc::ptr_eq(&profile, &v.saved.profile)
                    && origin.current(v)
            };
            let result = login.await;
            let opened = view
                .update_in(cx, |v, _, cx| {
                    if !current(v) {
                        if v.composer.voice.hosted.owns(&ticket) {
                            v.cancel_voice_login();
                        }
                        cx.notify();
                        return false;
                    }
                    let state = &mut v.composer.voice.hosted;
                    match &result {
                        Ok(login) => {
                            state.challenge = Some((login.url.clone(), login.user_code.clone()));
                            cx.open_url(&login.url);
                        }
                        Err(error) => state.finish(Some(*error)),
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            let Ok(login) = result else { return };
            if !opened {
                return;
            }
            let deadline = Instant::now() + Duration::from_secs(300);
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if !view
                    .update_in(cx, |v, _, cx| {
                        let owned = current(v);
                        if v.composer.voice.hosted.owns(&ticket)
                            && (!owned || Instant::now() >= deadline)
                        {
                            v.composer
                                .voice
                                .hosted
                                .finish(owned.then_some("Sign-in expired. Try again."));
                            cx.notify();
                            return false;
                        }
                        owned
                    })
                    .unwrap_or(false)
                {
                    return;
                }
                let worker = profile.clone();
                let challenge = login.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { worker.poll_hosted_voice(&challenge) })
                    .await;
                if matches!(result, Ok(false)) {
                    continue;
                }
                let accepted = view
                    .update_in(cx, |v, _, cx| {
                        if !current(v) || Instant::now() >= deadline {
                            if v.composer.voice.hosted.owns(&ticket) {
                                v.composer
                                    .voice
                                    .hosted
                                    .finish(Some("Sign-in expired. Try again."));
                                cx.notify();
                            }
                            return false;
                        }
                        v.composer.voice.hosted.finish(result.err());
                        if result.is_ok() {
                            // A browser round trip must never start recording in the background.
                            v.composer.voice.quick = None;
                            v.composer.voice.setup = None;
                            v.composer.voice.setup_notice.clear();
                            v.composer.voice.agent_calls = false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !accepted && result == Ok(true) {
                    cx.background_executor()
                        .spawn(async move {
                            profile.cancel_hosted_voice_login(&login);
                        })
                        .detach();
                }
                return;
            }
        })
        .detach();
        cx.notify();
    }

    fn disconnect_voice_account(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hosted_voice_pending() || self.voice_in_progress() {
            return;
        }
        let state = &mut self.composer.voice.hosted;
        state.finish(None);
        state.disconnecting = true;
        self.composer.voice.agent_calls = false;
        self.composer.voice.headset_ok = false;
        self.composer.voice.quick = None;
        let profile = self.saved.profile.clone();
        let worker = profile.clone();
        let job = cx
            .background_executor()
            .spawn(async move { worker.disconnect_hosted_voice() });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |v, _, cx| {
                if Arc::ptr_eq(&profile, &v.saved.profile) {
                    let state = &mut v.composer.voice.hosted;
                    state.disconnecting = false;
                    state.message = result.err();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn hosted_voice_panel(
        &self,
        connected: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.composer.voice.hosted;
        let pending = state.pending.is_some();
        let muted = cx.theme().muted_foreground;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .rounded_full()
                    .bg(cx.theme().primary.opacity(0.12))
                    .text_color(cx.theme().primary)
                    .child(Icon::new(ShellIcon::Mic).size(px(17.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(130.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Voice & dictation"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child(if pending {
                                "Confirm the code in your browser"
                            } else if connected {
                                "Connected · Separate from Muse Code"
                            } else {
                                "MuseBench hosted · No API key needed"
                            }),
                    ),
            );
        if pending {
            if let Some((url, code)) = &state.challenge {
                let dest = url.clone();
                row = row.child(
                    Button::new("voice.hosted.code")
                        .rounded_full()
                        .label(code.clone())
                        .icon(ShellIcon::ExternalLink)
                        .tooltip("Reopen voice sign-in")
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                if v.composer
                                    .voice
                                    .hosted
                                    .challenge
                                    .as_ref()
                                    .is_some_and(|(url, _)| url == &dest)
                                {
                                    cx.open_url(&dest);
                                }
                            }),
                        ),
                );
            }
            row = row.child(
                Button::new("voice.hosted.cancel")
                    .rounded_full()
                    .ghost()
                    .label("Cancel")
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            v.cancel_voice_login();
                            cx.notify();
                        }),
                    ),
            );
        } else if connected || state.disconnecting {
            row = row.child(
                Button::new("voice.hosted.disconnect")
                    .rounded_full()
                    .ghost()
                    .label("Sign out")
                    .accessibility_label("Sign out of hosted voice")
                    .on_activate(
                        busy || state.disconnecting || self.voice_in_progress(),
                        cx.listener(|v, _, w, cx| v.disconnect_voice_account(w, cx)),
                    ),
            );
        } else {
            row = row.child(
                Button::new("voice.hosted.login")
                    .rounded_full()
                    .primary()
                    .label("Sign in for voice")
                    .tooltip("Sign in with Facebook · Separate from Muse Code")
                    .on_activate(
                        busy || self.voice_in_progress(),
                        cx.listener(|v, _, w, cx| v.connect_voice_account(w, cx)),
                    ),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(18.))
            .p_3()
            .bg(cx.theme().muted)
            .child(row)
            .children(state.message.map(|s| div().text_sm().child(s)))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn canceled_voice_sign_in_cannot_finish_over_a_new_session() {
    let mut state = HostedVoice::default();
    let first = Rc::new(());
    state.pending = Some(first.clone());
    state.challenge = Some(("https://example.com/".to_owned(), "CODE".to_owned()));
    assert!(state.owns(&first));
    state.finish(None);
    assert!(state.challenge.is_none());
    let second = Rc::new(());
    state.pending = Some(second.clone());
    assert!(!state.owns(&first));
    assert!(state.owns(&second));
    state.finish(Some("Expired"));
    assert!(!state.owns(&second));
    assert_eq!(state.message, Some("Expired"));
}
