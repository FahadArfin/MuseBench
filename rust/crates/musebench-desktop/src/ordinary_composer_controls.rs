use gpui_kit::component::Disableable as _;
use musebench_platform::ordinary_profile::SavedOptionChange;

const EFFORTS: [(&str, &str); 8] = [
    ("none", "None"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
    ("ultra", "Ultra"),
];

use gpui_kit::{
    base::Popover,
    component::slider::{Slider, SliderEvent, SliderState},
};

struct EffortPicker {
    slider: Entity<SliderState>,
    _events: Subscription,
    scope: std::rc::Rc<()>,
}

fn effort_stops(current: &str) -> Vec<(&'static str, &'static str)> {
    EFFORTS
        .into_iter()
        .filter(|(key, _)| !matches!(*key, "none" | "minimal") || *key == current)
        .collect()
}

// Only display strings cross the handoff. The new chat supplies its own
// editor, permissions and callbacks once its draft has been verified.
#[derive(Clone, Copy)]
struct ToolbarPreview {
    access: &'static str,
    effort: &'static str,
    send: bool,
}

impl ToolbarPreview {
    fn new(approval: &str, reasoning: &str, restricted: bool, send: bool) -> Self {
        let access = if approval != "ask" {
            "Review access"
        } else if restricted {
            "Restricted"
        } else {
            "Ask first"
        };
        let effort = EFFORTS
            .iter()
            .find(|(v, _)| *v == reasoning)
            .map_or("Reasoning", |v| v.1);
        Self { access, effort, send }
    }

    fn buttons(self, steady: bool, cx: &App) -> [(bool, Button); 2] {
        let Self { access, effort, .. } = self;
        [
            (
                true,
                "composer.access",
                ShellIcon::LockKeyhole,
                access,
                "Approvals and command access",
            ),
            (
                false,
                "composer.effort",
                ShellIcon::Brain,
                effort,
                "Requested reasoning for this chat",
            ),
        ].map(|(access_menu, id, icon, title, hint)| {
            let button = Button::new(id)
                .ghost()
                .compact()
                .rounded(px(14.))
                .px_2()
                .bg(cx.theme().muted_foreground.opacity(0.09))
                .icon(icon)
                .label(title)
                .accessibility_label(format!("{hint}: {title}"))
                .when(steady, |b| b.text_color(cx.theme().foreground))
                .tooltip(hint);
            (access_menu, button)
        })
    }
}

impl OrdinaryStartupView {
    pub(super) fn remember_toolbar(&mut self, cx: &App) {
        self.composer.opening_toolbar = self.composer.owner.as_ref()
            .and_then(|owner| owner.chat_controls())
            .map(|(approval, effort)| ToolbarPreview::new(
                approval, effort, self.composer_restricted(),
                !musebench_core::composer_prediction::blank(&self.composer.input.read(cx).value()),
            ));
    }

    fn chat_control_row(&self, row: Div, locked: bool, cx: &mut Context<Self>) -> Div {
        let controls = match self.composer.owner.as_ref() {
            Some(owner) => owner.chat_controls(),
            None if self.composer.saving_control_for(&self.selected) =>
                self.composer.review_control_labels.as_ref(),
            None if locked && self.composer.state == State::ReadingFiles
                && self.composer.bound == self.selected && self.summary_diff_visible() => {
                self.composer.review_control_labels.as_ref()
            }
            None => return row.child(div().flex_1()),
        };
        let Some((approval, reasoning)) = controls else {
            return row
                .child(
                    Button::new("composer.restore-options")
                        .ghost()
                        .compact()
                        .label("Review chat settings")
                        .on_activate(
                            locked,
                            cx.listener(|s, _, w, cx| s.open_run_options(None, w, cx)),
                        ),
                )
                .child(div().flex_1());
        };
        let restricted = self.composer_restricted();
        let labels = ToolbarPreview::new(approval, reasoning, restricted, false);
        let mut row = row;
        for (access_menu, button) in labels.buttons(self.steady_chat(), cx) {
            if !access_menu {
                row = row.child(div().flex_1());
            }
            if locked || self.muse_requires_recovery() {
                row = row.child(button.disabled(true));
                continue;
            }
            let target = self.selected.clone();
            let scope = self.composer.selection_scope.clone();

            if !access_menu {
                let expected = reasoning.clone();
                let stops = effort_stops(&expected);
                let Some(index) = stops.iter().position(|(key, _)| *key == expected) else {
                    row = row.child(button.disabled(true));
                    continue;
                };
                let picker = self
                    .composer
                    .effort_picker
                    .as_ref()
                    .filter(|p| std::rc::Rc::ptr_eq(&scope, &p.scope));
                let slider = picker.map(|p| p.slider.clone());
                let last = stops.len() - 1;
                let mut panel = div()
                    .w(px(264.))
                    .rounded(px(22.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .shadow_lg()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2();
                if let Some(slider) = slider {
                    let active = (slider.read(cx).value().start().round() as usize).min(last);
                    let hot = match stops[active].0 {
                        "ultra" => 0xff604c,
                        "max" => 0xffae48,
                        "xhigh" => 0xad87ff,
                        "medium" => 0x41c8ee,
                        "high" => 0x818aff,
                        _ => 0x399bff,
                    };
                    let label = div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(hot))
                        .child(stops[active].1);
                    let motion = cx.theme().motion.duration_normal;
                    let title = if motion.is_zero() {
                        label.into_any_element()
                    } else {
                        label
                            .with_animation(
                                ("effort.label", active),
                                Animation::new(motion).with_easing(|t| 1. - (1. - t).powi(3)),
                                |el, t| el.relative().top(px(4. * (1. - t))).opacity(t),
                            )
                            .into_any_element()
                    };
                    let mut header = div().flex().items_center().justify_between().w_full();
                    for (i, icon) in [
                        (active.saturating_sub(1), ShellIcon::ChevronLeft),
                        ((active + 1).min(last), ShellIcon::ChevronRight),
                    ] {
                        let source = slider.clone();
                        header = header.child(
                            Button::new(("effort.step", i))
                                .ghost()
                                .compact()
                                .icon(icon)
                                .rounded_full()
                                .accessibility_label(stops[i].1)
                                .on_activate(
                                    i == active,
                                    cx.listener(move |s, _, _, cx| {
                                        if s.composer
                                            .effort_picker
                                            .as_ref()
                                            .is_some_and(|p| p.slider == source)
                                        {
                                            source.update(cx, |_, cx| {
                                                cx.emit(SliderEvent::Release((i as f32).into()))
                                            });
                                        }
                                    }),
                                ),
                        );
                    }
                    let header = div()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(28.))
                        .child(title)
                        .child(header.absolute().inset_0());
                    // A single track with a brief travelling light on the leading edge.
                    let fraction = active as f32 / last as f32;
                    let x = 212. * fraction;
                    let mut rail = div()
                        .relative()
                        .w_full()
                        .h(px(40.))
                        .rounded_full()
                        .bg(cx.theme().muted_foreground.opacity(0.06));
                    for n in 0..=48usize {
                        let u = n as f32 / 48.;
                        let lit = u <= fraction;
                        let h = if lit {
                            6. + 12. * u.powi(2)
                        } else {
                            4. + 6. * u
                        };
                        let color = match n {
                            0..=9 => 0x399bff,
                            10..=18 => 0x41c8ee,
                            19..=27 => 0x818aff,
                            28..=37 => 0xad87ff,
                            38..=47 => 0xffae48,
                            _ => 0xff604c,
                        };
                        let bar = div()
                            .absolute()
                            .rounded_full()
                            .left(px(11. + 212. * u))
                            .top(px(20. - h / 2.))
                            .w(px(2.))
                            .h(px(h))
                            .bg(if lit {
                                rgb(color).into()
                            } else {
                                cx.theme().muted_foreground.opacity(0.26)
                            });
                        rail = if motion.is_zero() || !lit {
                            rail.child(bar)
                        } else {
                            rail.child(bar.with_animation(
                                ("effort.pulse", active * 50 + n),
                                Animation::new(motion),
                                move |el, t| {
                                    let flash =
                                        (1. - (t - f32::min(0.75, u * 0.75)).abs() * 4.).max(0.);
                                    el.top(px(20. - h / 2. - 4. * flash))
                                        .h(px(h + 8. * flash))
                                        .opacity(0.7 + 0.3 * flash)
                                },
                            ))
                        };
                    }
                    for i in 0..=last {
                        rail = rail.child(
                            div()
                                .absolute()
                                .top(px(17.))
                                .left(px(9. + 212. * i as f32 / last as f32))
                                .size(px(6.))
                                .rounded_full()
                                .bg(cx.theme().foreground.opacity(if i <= active {
                                    0.94
                                } else {
                                    0.5
                                })),
                        );
                    }
                    let halo = div()
                        .absolute()
                        .left(px(x - 6.))
                        .top(px(2.))
                        .size(px(36.))
                        .rounded_full()
                        .bg(rgba((hot << 8) | 0x36));
                    rail = rail
                        .child(halo)
                        .child(
                            div()
                                .absolute()
                                .left(px(x + 1.))
                                .top(px(9.))
                                .size(px(22.))
                                .rounded_full()
                                .bg(rgb(hot))
                                .border_2()
                                .border_color(rgb(0xffffff))
                                .shadow_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(div().size(px(6.)).rounded_full().bg(rgb(0xffffff))),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .opacity(0.01)
                                .child(
                                    Slider::new(&slider)
                                        .horizontal()
                                        .w_full()
                                        .accessibility_label("Requested reasoning for this chat"),
                                ),
                        );
                    panel = panel.child(header).child(rail);
                }
                row = row.child(
                    Popover::new("composer.effort.popup")
                        .anchor(Anchor::BottomRight)
                        .offset(px(8.))
                        .open(picker.is_some())
                        .trigger(button)
                        .on_open_change(cx.listener(move |v, open: &bool, w, cx| {
                            v.composer.effort_picker = None;
                            if *open && std::rc::Rc::ptr_eq(&scope, &v.composer.selection_scope) {
                                v.composer.access_picker = None;
                                let slider = cx.new(|_| {
                                    SliderState::new()
                                        .min(0.)
                                        .max(last as f32)
                                        .step(1.)
                                        .default_value(index as f32)
                                });
                                let bound = target.clone();
                                let original = expected.clone();
                                let options = stops.clone();
                                let events =
                                    cx.subscribe_in(&slider, w, move |s, source, event, w, cx| {
                                        if !s.composer.effort_picker.as_ref().is_some_and(|p| {
                                            p.slider == *source
                                                && std::rc::Rc::ptr_eq(
                                                    &p.scope,
                                                    &s.composer.selection_scope,
                                                )
                                        }) {
                                            return;
                                        }
                                        cx.notify();
                                        let SliderEvent::Release(level) = event else {
                                            return;
                                        };
                                        let key =
                                            options[(level.start().round() as usize).min(last)].0;
                                        s.composer.effort_picker = None;
                                        if key == original
                                            || !w.is_window_active()
                                            || s.section != Section::Code
                                            || s.busy()
                                            || s.closing
                                            || s.opening
                                            || s.cli_target() != bound
                                            || s.composer.bound != bound
                                            || s.local_cli.connected_muse()
                                            || s.composer_restricted() != restricted
                                            || s.composer.close_review
                                            || s.composer.state != State::Ready
                                            || s.muse_requires_recovery()
                                            || s.composer.composing(w, cx)
                                            || s.composer
                                                .owner
                                                .as_ref()
                                                .and_then(|o| o.chat_controls())
                                                .is_none_or(|(_, r)| r != &original)
                                        {
                                            return;
                                        }
                                        s.save_chat_control(
                                            SavedOptionChange::Reasoning(key.into()),
                                            cx,
                                        );
                                    });
                                v.composer.effort_picker = Some(EffortPicker {
                                    slider,
                                    _events: events,
                                    scope: scope.clone(),
                                });
                            }
                            cx.notify();
                        }))
                        .content(move |_, _, _| panel),
                );
                continue;
            }
            let current = approval.clone();
            let open = self
                .composer
                .access_picker
                .as_ref()
                .is_some_and(|p| std::rc::Rc::ptr_eq(p, &scope));
            let mut panel = div()
                .w(px(264.))
                .rounded(px(23.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().popover)
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .shadow_lg();
            let choices = [
                (
                    "ask",
                    "Ask first",
                    "Confirm actions",
                    ShellIcon::LockKeyhole,
                ),
                (
                    "restricted",
                    "Restricted",
                    "Sandboxed commands",
                    ShellIcon::Terminal,
                ),
                (
                    "full",
                    "Full access",
                    if restricted {
                        "Disconnect to review · No sandbox"
                    } else {
                        "Review first · No sandbox"
                    },
                    ShellIcon::Globe,
                ),
            ];
            for (key, label, detail, icon) in choices {
                // Approval policy and command isolation are independent.
                let checked = current == key || (key == "restricted" && restricted);
                let target = target.clone();
                let scope = scope.clone();
                let expected = current.clone();
                let tone = if key == "full" {
                    rgb(0xff9d52).into()
                } else if checked {
                    cx.theme().primary
                } else {
                    cx.theme().foreground
                };
                let mut content = div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .size(px(32.))
                            .bg(tone.opacity(0.12))
                            .child(
                                gpui_kit::component::Icon::new(icon)
                                    .size(px(17.))
                                    .text_color(tone),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tone)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(detail),
                            ),
                    );
                if checked {
                    content = content.child(div().text_color(tone).child("✓"));
                }
                let mut item = Button::new(key)
                    .ghost()
                    .w_full()
                    .h(px(50.))
                    .rounded(px(17.))
                    .accessibility_label(format!("{label} · {detail}"))
                    .selected(checked)
                    .child(content);
                if checked {
                    item = item.bg(tone.opacity(0.08));
                }
                panel = panel.child(item.on_activate(
                    false,
                    cx.listener(move |s, _, w, cx| {
                        s.composer.access_picker = None;
                        cx.notify();
                        if checked || s.muse_requires_recovery() {
                            return;
                        }
                        if !w.is_window_active()
                            || s.section != Section::Code
                            || s.busy()
                            || s.closing
                            || s.opening
                            || s.cli_target() != target
                            || s.composer.bound != target
                            || s.local_cli.connected_muse()
                            || s.composer_restricted() != restricted
                            || s.composer.close_review
                            || s.composer.state != State::Ready
                            || !std::rc::Rc::ptr_eq(&scope, &s.composer.selection_scope)
                            || s.composer.composing(w, cx)
                            || s.composer
                                .owner
                                .as_ref()
                                .and_then(|o| o.chat_controls())
                                .is_none_or(|(a, _)| a != &expected)
                        {
                            return;
                        }
                        if matches!(key, "restricted" | "full") {
                            s.review_composer_access(key == "full", w, cx);
                        } else {
                            s.save_chat_control(SavedOptionChange::Approval(key.into()), cx);
                        }
                    }),
                ));
            }
            row = row.child(
                Popover::new("composer.access.popup")
                    .anchor(Anchor::BottomLeft)
                    .offset(px(8.))
                    .open(open)
                    .trigger(button)
                    .on_open_change(cx.listener(move |s, open: &bool, _, cx| {
                        s.composer.access_picker = None;
                        if *open && std::rc::Rc::ptr_eq(&scope, &s.composer.selection_scope) {
                            s.composer.effort_picker = None;
                            s.composer.access_picker = Some(scope.clone());
                        }
                        cx.notify();
                    }))
                    .content(move |_, _, _| panel),
            );
        }
        row
    }

    pub(in crate::ordinary_startup_view) fn save_chat_control(&mut self, change: SavedOptionChange, cx: &mut Context<Self>) {
        let Some(owner) = self.composer.owner.take() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let bound = self.composer.bound.clone();
        self.composer.control_view = Some(owner.view().clone());
        self.composer.review_control_labels = owner.chat_controls().cloned().map(|(approval, effort)| {
            match &change {
                SavedOptionChange::Reasoning(next) => (approval, next.clone()),
                SavedOptionChange::Approval(next) => (next.clone(), effort),
                _ => (approval, effort),
            }
        });
        self.composer.state = State::Saving;
        let job = cx.background_executor().spawn(async move {
            let result = owner.change_chat_control(
                profile.clone(),
                change,
                Instant::now() + Duration::from_secs(8),
            );
            (profile, owner, result)
        });
        cx.spawn(async move |this,cx| {
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            while crate::ordinary_startup_view::local_cli::private_window::chat_enter::holding_capture() {
                cx.background_executor().timer(std::time::Duration::from_millis(15)).await;
            }
            let (profile,owner,result)=job.await;
            let _=this.update(cx,|s,cx|{
                if s.composer.state!=State::Saving || s.composer.bound!=bound || !std::sync::Arc::ptr_eq(&s.saved.profile,&profile) {return;}
                s.composer.review_control_labels = None;
                s.composer.control_view = None;
                match result {
                    Ok(next) if next.view()==owner.view() => {
                        // Only the settings revision changed. Preserve the input,
                        // selection, predictions, and current attachment previews.
                        s.composer.owner = Some(next);
                        s.composer.state = State::Ready;
                        s.composer.status.clear();
                    }
                    other => {
                        s.composer.owner=Some(owner);
                        s.composer.state=match other {
                            Err(ColdComposerError::Unknown)=>State::Unknown,
                            Err(ColdComposerError::Unsupported)=>State::Ready,
                            _=>State::Stale,
                        };
                        s.composer.status="Couldn’t verify the chat settings. Check the saved values before retrying.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn composer_effort_preserves_saved_levels_without_listing_all_levels() {
    for (key, _) in EFFORTS {
        let choices = effort_stops(key);
        assert!(choices.len() <= 7);
        assert!(choices.iter().any(|choice| choice.0 == key));
    }
    assert_eq!(effort_stops("medium"), EFFORTS[2..]);
}
