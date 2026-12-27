use crate::ordinary_startup_view::composer::voice::{read_voice_key_file, suggested_key_path};

pub(in super::super) struct SignIn {
    from_chat: bool,
    connected: bool,
    voice_saved: bool,
    voice_paused: bool,
    key_options: bool,
    suggestion: Option<std::path::PathBuf>,
    pending: Option<Arc<()>>,
    error: Option<&'static str>,
}

impl OrdinaryStartupView {
    pub(super) fn begin_code_sign_in(&mut self, from_chat: bool, cx: &mut Context<Self>) {
        let pane = &mut self.settings_routes.payer;
        if pane.writing || pane.onboarding.is_some() {
            return;
        }
        pane.input = None;
        pane.onboarding = Some(SignIn {
            from_chat,
            connected: false,
            key_options: false,
            voice_saved: self.saved.profile.voice_keywords().is_ok(),
            voice_paused: self
                .saved
                .profile
                .voice_budget_status()
                .is_ok_and(|b| b.cap_dollars == 0),
            suggestion: {
                #[cfg(all(test, feature = "standalone", debug_assertions))]
                if std::env::var("MB_TEST_FEATURES").as_deref() == Ok("enter-signed-out") {
                    Some(std::env::current_dir().unwrap().join("fixture-voice.txt"))
                } else {
                    suggested_key_path()
                }
                #[cfg(not(all(test, feature = "standalone", debug_assertions)))]
                suggested_key_path()
            },
            pending: None,
            error: None,
        });
        cx.notify();
    }

    fn import_voice_key(&mut self, suggested: bool, w: &mut Window, cx: &mut Context<Self>) {
        let pane = &mut self.settings_routes.payer;
        let Some(flow) = pane.onboarding.as_mut() else {
            return;
        };
        if pane.writing || flow.pending.is_some() || flow.voice_saved || !flow.key_options {
            return;
        }
        let path = flow.suggestion.clone();
        let picker = if suggested {
            None
        } else {
            Some(cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Choose a Meta API key (.txt)".into()),
            }))
        };
        let token = Arc::new(());
        flow.pending = Some(token.clone());
        flow.error = None;
        cx.notify();
        let profile = self.saved.profile.clone();
        cx.spawn_in(w, async move |view, cx| {
            let path = match picker {
                Some(p) => p
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .and_then(|mut files| files.pop()),
                None => path,
            };
            let key = cx
                .background_executor()
                .spawn(async move { path.map(|file| read_voice_key_file(&file)) })
                .await;
            let _ = view.update_in(cx, |v, _, cx| {
                let Some(flow) = v.settings_routes.payer.onboarding.as_mut() else {
                    return;
                };
                if !flow
                    .pending
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                    || !Arc::ptr_eq(&profile, &v.saved.profile)
                    || v.closing
                {
                    return;
                }
                flow.pending = None;
                cx.notify();
                let Some(key) = key else { return };
                if profile.voice_keywords().is_ok() {
                    flow.voice_saved = true;
                    return;
                }
                let raw = key
                    .as_ref()
                    .map(|s| s.trim_start_matches('\u{feff}').trim())
                    .unwrap_or("");
                if !raw.starts_with("LLM_") {
                    flow.error = Some("Choose a .txt file containing only your Meta API key.");
                    return;
                }
                match profile.save_voice_key(raw, "") {
                    Ok(()) => {
                        flow.voice_saved = true;
                        flow.key_options = false;
                    }
                    Err(msg) => flow.error = Some(msg),
                }
            });
        })
        .detach();
    }

    pub(in super::super) fn render_code_sign_in(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.settings_routes.payer;
        let Some(flow) = &pane.onboarding else {
            return div();
        };
        let account = &self.settings_routes.account;
        let pending = flow.pending.is_some();
        let blocked = busy || pane.writing || pending || account.running() || pane.reading || self.hosted_voice_pending();
        let muted = cx.theme().muted_foreground;
        let accent = cx.theme().primary;
        let verified = account.payer_cli().is_some();
        let checking = pane.reading || account.running();
        let cancelling = pane.login.is_some() && pane.current.as_ref().is_some_and(|active| !active.load(Ordering::Acquire));
        let title = if flow.connected {
            "You’re signed in"
        } else if cancelling {
            "Closing sign-in"
        } else if pane.login.as_ref().is_some_and(|p| p.login_url.is_some() || p.user_code.is_some()) {
            "Continue in your browser"
        } else if pane.login.is_some() {
            "Preparing sign-in"
        } else if account.sign_in_blocked() {
            "Reopen MuseBench"
        } else if !checking && !verified && pane.review.is_some() {
            "Locate Muse Code"
        } else {
            "Sign in to Muse Code"
        };
        let subtitle = if flow.connected {
            if flow.from_chat {
                "Return to chat to send your saved draft."
            } else {
                "Your Muse Code account is connected."
            }
        } else if cancelling {
            "Waiting for Muse Code to close the request."
        } else if let Some(progress) = &pane.login {
            if progress.user_code.is_some() {
                "Enter this code on Meta’s sign-in page, then return here."
            } else if progress.login_url.is_some() {
                "Finish signing in with Meta, then return here."
            } else {
                pane.notice.as_str()
            }
        } else if account.sign_in_blocked() {
            "The last account check didn’t close cleanly. Restart before signing in again."
        } else if !checking && !verified && pane.review.is_some() {
            if account.selection_notice().is_empty() {
                "Choose the Muse Code app installed on this computer."
            } else {
                account.selection_notice()
            }
        } else if pane.using_api() {
            "Signing in switches Code from API billing to your account."
        } else if flow.from_chat {
            "Your draft is saved. You decide when to send it."
        } else {
            "Use your Meta account for Muse Code."
        };
        let back = if flow.from_chat {
            "Back to chat"
        } else {
            "Back to settings"
        };
        let mut card = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .max_w(px(456.))
            .p_5()
            .rounded(px(26.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .gap_3()
            .child(
                div().flex().items_center().justify_center()
                    .size(px(72.)).rounded_full().bg(accent.opacity(0.10))
                    .child(if flow.connected {
                        Icon::new(ShellIcon::CircleCheck).size(px(34.)).text_color(accent).into_any_element()
                    } else {
                        workspace_rail::meta_mark(46.).into_any_element()
                    }),
            )
            .child(
                div()
                    .text_size(px(26.))
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(muted)
                    .child(subtitle.to_owned()),
            );
        if let Some(progress) = &pane.login {
            if let Some(code) = &progress.user_code {
                card = card.child(
                    div()
                        .px_5()
                        .py_2()
                        .rounded(px(14.))
                        .bg(accent.opacity(0.10))
                        .text_size(px(23.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(code.clone()),
                );
            }
            if let Some(dest) = progress.login_url.clone() {
                card = card.child(
                    Button::new("auth.open")
                        .primary()
                        .rounded_full()
                        .w_full()
                        .h(px(42.))
                        .label("Open sign-in page")
                        .icon(ShellIcon::ExternalLink)
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                if v.settings_routes
                                    .payer
                                    .login
                                    .as_ref()
                                    .and_then(|p| p.login_url.as_ref())
                                    == Some(&dest)
                                {
                                    cx.open_url(&dest);
                                }
                            }),
                        ),
                );
            }
            card = card.child(
                Button::new("auth.cancel")
                    .ghost()
                    .rounded_full()
                    .label("Cancel sign-in")
                    .on_activate(
                        cancelling,
                        cx.listener(|v, _, _, cx| {
                            v.settings_routes.payer.cancel_login(false);
                            cx.notify();
                        }),
                    ),
            );
        } else {
            if !pane.notice.is_empty() && !pane.reading && !account.sign_in_blocked() {
                card = card.child(div().w_full().rounded(px(12.)).p_3()
                    .bg(cx.theme().muted).text_sm().text_center().child(pane.notice.clone()));
            }
            if !flow.connected && !account.sign_in_blocked() {
                let retry = pane.review.is_none();
                let label = if checking {
                    "Checking Muse Code…"
                } else if retry {
                    "Check billing again"
                } else if !verified {
                    "Choose Muse Code"
                } else {
                    "Continue with Meta"
                };
                card = card.child(
                    Button::new("auth.continue")
                        .primary()
                        .rounded_full()
                        .w_full()
                        .h(px(44.))
                        .label(label)
                        .on_activate(
                            blocked,
                            cx.listener(move |v, _, w, cx| {
                                // A completed lookup must never turn a retry or picker
                                // click into consent to start a browser login.
                                if v.settings_routes.payer.onboarding.is_none()
                                    || v.settings_routes.account.sign_in_blocked()
                                    || v.settings_routes.account.running()
                                    || v.settings_routes.payer.review.is_none() != retry
                                    || v.settings_routes.account.payer_cli().is_some() != verified
                                {
                                    return;
                                }
                                if retry {
                                    v.load_payer(cx);
                                } else if !verified {
                                    v.pick_login_cli(w, cx);
                                } else {
                                    v.change_payer(Action::Login, w, cx);
                                }
                            }),
                        ),
                );
                if !verified && !checking && !retry {
                    card = card.child(
                        Button::new("auth.find-installed")
                            .ghost()
                            .rounded_full()
                            .label("Check installation again")
                            .on_activate(blocked, cx.listener(|v, _, w, cx| {
                                if v.settings_routes.payer.onboarding.is_some()
                                    && v.settings_routes.account.payer_cli().is_none()
                                {
                                    v.discover_billing_cli(w, cx);
                                }
                            })),
                    );
                }
            }
            let saved = flow.voice_saved;
            let hosted = !saved && self.saved.profile.hosted_voice_available() && !flow.key_options;
            let header = div();
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            let header = header.on_children_prepainted(
                crate::ordinary_startup_view::local_cli::private_window::chat_enter::remember_setup,
            );
            let mut audio = div()
                .flex()
                .flex_col()
                .w_full()
                .gap_3()
                .rounded(px(18.))
                .p_4()
                .bg(cx.theme().muted)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    header
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(36.))
                                .rounded_full()
                                .bg(cx.theme().primary.opacity(0.12))
                                .text_color(cx.theme().primary)
                                .child(Icon::new(ShellIcon::Mic).size(px(18.))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Voice & dictation"),
                                )
                                .child(div().text_size(px(12.)).text_color(muted).child(
                                    if saved {
                                        "Key saved on this device"
                                    } else {
                                        "Optional · Separate Meta API credits"
                                    },
                                )),
                        )
                        .child(if saved {
                            Icon::new(ShellIcon::Check)
                                .text_color(cx.theme().primary)
                                .into_any_element()
                        } else {
                            Button::new("auth.voice")
                                .rounded_full()
                                .compact()
                                .label(if flow.key_options { "Hide" } else { "Set up" })
                                .on_activate(
                                    blocked,
                                    cx.listener(|v, _, _, cx| {
                                        if let Some(flow) = &mut v.settings_routes.payer.onboarding
                                        {
                                            flow.key_options = !flow.key_options;
                                            cx.notify();
                                        }
                                    }),
                                )
                                .into_any_element()
                        }),
                );
            if saved && flow.voice_paused {
                audio = audio
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("Voice is paused. Enabling it uses separate Meta API credits."),
                    )
                    .child(
                        Button::new("auth.voice.cap")
                            .rounded_full()
                            .label("Enable voice with a $5 cap")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, _, cx| {
                                    let Some(flow) = v.settings_routes.payer.onboarding.as_mut()
                                    else {
                                        return;
                                    };
                                    if !flow.voice_saved || !flow.voice_paused {
                                        return;
                                    }
                                    match v.saved.profile.voice_budget_status().and_then(|b| {
                                        if b.cap_dollars == 0 {
                                            v.saved.profile.set_voice_budget_cap(5).map(|_| ())
                                        } else {
                                            Ok(())
                                        }
                                    }) {
                                        Ok(()) => {
                                            flow.voice_paused = false;
                                            flow.error = None;
                                        }
                                        Err(e) => flow.error = Some(e),
                                    }
                                    cx.notify();
                                }),
                            ),
                    );
            }
            if !saved && flow.key_options {
                audio = audio.child(div().text_sm().text_color(muted).child(
                    "Save a key in Windows Credential Manager. Code billing stays separate.",
                ));
                if flow.suggestion.is_some() {
                    audio = audio.child(
                        Button::new("auth.downloads")
                            .rounded_full()
                            .primary()
                            .label("Use key from Downloads")
                            .tooltip("Downloads / meta api key.txt")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, w, cx| v.import_voice_key(true, w, cx)),
                            ),
                    );
                }
                let mut links = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        Button::new("auth.file")
                            .rounded_full()
                            .icon(ShellIcon::FolderOpen)
                            .label("Choose file")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, w, cx| v.import_voice_key(false, w, cx)),
                            ),
                    );
                #[cfg(feature = "standalone")]
                {
                    links = links.child(
                        Button::new("auth.keys")
                            .rounded_full()
                            .ghost()
                            .label("Get a key")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, _, cx| {
                                    use crate::webview::billing::{BillingWindows, Destination};
                                    let windows = v.billing_windows.get_or_insert_with(|| {
                                        BillingWindows::new(v.saved.profile.clone())
                                    });
                                    if let Err(msg) = windows.open(Destination::ApiKeys, cx) {
                                        v.settings_routes.payer.notice = msg;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                }
                audio = audio.child(links);
            }
            if let Some(error) = flow.error {
                audio = audio.child(div().text_sm().child(error));
            }
            if hosted {
                audio = self.hosted_voice_panel(self.saved.profile.hosted_voice_active(), blocked, cx);
            }
            #[cfg(all(test,feature="standalone",debug_assertions))]
            let audio = audio.on_children_prepainted(crate::ordinary_startup_view::local_cli::private_window::chat_enter::remember_import);
            let button = Button::new("auth.back")
                .rounded_full()
                .w_full()
                .h(px(40.))
                .label(back);
            let button = if flow.connected {
                button.primary()
            } else {
                button.ghost()
            };
            card = card.child(audio).child(button.on_activate(
                pane.writing,
                cx.listener(|v, _, w, cx| {
                    let Some(flow) = v.settings_routes.payer.onboarding.take() else {
                        return;
                    };
                    v.cancel_voice_login();
                    if flow.from_chat {
                        if v.exit_settings(w, cx) && v.section == Section::Code {
                            if let Some(input) = v.composer.focus_input(cx) {
                                input.focus(w, cx);
                            }
                        }
                    } else {
                        cx.notify();
                    }
                }),
            ));
        }
        #[cfg(all(test, feature = "standalone", debug_assertions))]
        let card = card.on_children_prepainted(
            crate::ordinary_startup_view::local_cli::private_window::chat_enter::remember_back,
        );
        div().flex_1().min_h_0().min_w_0().flex().flex_col().child(
            div()
                .id("auth.scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .min_h_full()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .items_center()
                        .px_5()
                        .py_6()
                        .child(card.flex_shrink_0()),
                ),
        )
    }
}
