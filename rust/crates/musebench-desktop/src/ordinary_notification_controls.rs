use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
#[path = "ordinary_notification_wav.rs"]
mod wav;

pub(super) struct Volume {
    slider: Entity<SliderState>,
    _events: Subscription,
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn prepare_alert_volume(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self
            .appearance
            .review
            .as_ref()
            .map_or(52, |r| r.value.alert_volume());
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(f32::from(value))
        });
        let events = cx.subscribe_in(&slider, w, |v, source, event, w, cx| {
            if v.selected_settings_category() != Some("notifications")
                || !v
                    .appearance
                    .volume
                    .as_ref()
                    .is_some_and(|s| &s.slider == source)
            {
                return;
            }
            cx.notify();
            let SliderEvent::Release(level) = event else {
                return;
            };
            let Some(review) = v.appearance.review.clone() else {
                return;
            };
            if review.value.notification_tone == "system" || v.appearance.writing || v.busy() {
                return;
            }
            let mut next = review.value.clone();
            next.notification_volume = Some(level.start().round().clamp(0., 100.) as u8);
            v.commit_appearance(review, next, "notificationIntensity", w, cx);
        });
        self.appearance.volume = Some(Volume {
            slider,
            _events: events,
        });
    }

    fn pick_alert_sound(
        &mut self,
        review: Arc<SavedAppearance>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.appearance.writing
            || self.selected_settings_category() != Some("notifications")
        {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a WAV sound".into()),
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=match picker.await{
                Ok(Ok(None))=>return,
                Ok(Ok(Some(paths))) if paths.len()==1=>{
                    cx.background_executor().spawn(async move{wav::load(&paths[0])}).await
                }
                _=>None,
            };
            let _=this.update_in(cx,|v,w,cx|{
                if v.selected_settings_category()!=Some("notifications")||v.busy()||v.appearance.writing
                    || !v.appearance.review.as_ref().is_some_and(|r|Arc::ptr_eq(r,&review)){return;}
                let Some(pcm)=result else{
                    v.appearance.message="Couldn’t load that sound. Choose a 16-bit PCM WAV, mono or stereo, up to 3 seconds.".into();
                    cx.notify();return;
                };
                let mut next=review.value.clone();
                next.notification_pcm=pcm;
                next.notification_tone="custom".into();
                v.commit_appearance(review,next,"notificationTone",w,cx);
            });
        }).detach();
    }
    pub(super) fn alert_controls(
        &self,
        review: &Arc<SavedAppearance>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let prefs = &review.value;
        let blocked = busy || self.appearance.writing;
        let system = prefs.notification_tone == "system";
        let has_clip = !prefs.notification_pcm.is_empty();
        let mut choices = div().flex().items_center().flex_wrap().gap_1();
        for (tone, label) in [
            ("system", "Windows"),
            ("bell", "Bell"),
            ("ripple", "Ripple"),
            ("pulse", "Pulse"),
            ("custom", "Custom"),
        ] {
            if tone == "custom" && !has_clip {
                continue;
            }
            let current = prefs.notification_tone == tone;
            let saved = review.clone();
            choices = choices.child(
                segment_button(
                    Button::new(SharedString::from(format!(
                        "ordinary.settings.notificationTone.{tone}"
                    ))),
                    current,
                    cx,
                )
                .label(label)
                .on_activate(
                    blocked,
                    cx.listener(move |v, _, w, cx| {
                        if !current && v.selected_settings_category() == Some("notifications") {
                            let mut next = saved.value.clone();
                            next.notification_tone = tone.into();
                            v.commit_appearance(saved.clone(), next, "notificationTone", w, cx);
                        }
                    }),
                ),
            );
        }
        let saved = review.clone();
        let mut files = div().flex().flex_wrap().items_center().gap_2().child(
            Button::new("ordinary.settings.notification.import")
                .outline()
                .compact()
                .label(if has_clip {
                    "Replace WAV"
                } else {
                    "Choose WAV…"
                })
                .on_activate(
                    blocked,
                    cx.listener(move |v, _, w, cx| v.pick_alert_sound(saved.clone(), w, cx)),
                ),
        );
        if has_clip {
            let saved = review.clone();
            files = files.child(
                Button::new("ordinary.settings.notification.remove")
                    .ghost()
                    .compact()
                    .label("Remove")
                    .on_activate(
                        blocked,
                        cx.listener(move |v, _, w, cx| {
                            if v.selected_settings_category() != Some("notifications") {
                                return;
                            }
                            let mut next = saved.value.clone();
                            next.notification_pcm = Arc::default();
                            if next.notification_tone == "custom" {
                                next.notification_tone = "bell".into();
                            }
                            v.commit_appearance(saved.clone(), next, "notificationTone", w, cx);
                        }),
                    ),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .justify_between()
                    .py_2()
                    .gap_2()
                    .child("Sound")
                    .child(choices),
            )
            .child(preference_row(
                "Custom sound",
                "16-bit PCM WAV · Up to 3 seconds · Saved on this device",
                files,
                cx,
            ));
        if let Some(volume) = &self.appearance.volume {
            let level = volume.slider.read(cx).value().start().round() as u8;
            let saved = review.clone();
            let controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(
                    div().w(px(164.)).child(
                        Slider::new(&volume.slider)
                            .horizontal()
                            .disabled(blocked || system)
                            .accessibility_label("Notification volume"),
                    ),
                )
                .child(div().w(px(42.)).text_sm().child(if system {
                    "—".to_owned()
                } else {
                    format!("{level}%")
                }))
                .child(
                    Button::new("ordinary.settings.notification.preview")
                        .compact()
                        .label("Preview")
                        .on_activate(
                            blocked || system || level == 0,
                            cx.listener(move |v, _, w, _| {
                                if w.is_window_active()
                                    && v.selected_settings_category() == Some("notifications")
                                    && v.appearance
                                        .review
                                        .as_ref()
                                        .is_some_and(|r| Arc::ptr_eq(r, &saved))
                                {
                                    let mut preview = saved.value.clone();
                                    preview.notification_volume = Some(level);
                                    musebench_platform::windows_run_notifications::play_tone(
                                        &preview,
                                    );
                                }
                            }),
                        ),
                );
            panel = panel.child(preference_row(
                "Volume",
                if system {
                    "Windows manages this sound. Pick another tone to adjust volume."
                } else if level == 0 {
                    "Muted"
                } else {
                    "Applies only to MuseBench alerts."
                },
                controls,
                cx,
            ));
        }
        panel
    }
}
