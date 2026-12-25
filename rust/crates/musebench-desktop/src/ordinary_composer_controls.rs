use gpui_kit::component::{
    Disableable as _,
    menu::{DropdownMenu as _, PopupMenuItem},
};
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

use gpui_kit::{base::Popover, component::slider::{Slider, SliderEvent, SliderState}};

struct EffortPicker {
    slider: Entity<SliderState>,
    _events: Subscription,
    scope: std::rc::Rc<()>,
}

fn effort_stops(current: &str) -> Vec<(&'static str, &'static str)> {
    EFFORTS.into_iter().filter(|(key, _)| {
        !matches!(*key, "none" | "minimal") || *key == current
    }).collect()
}

impl OrdinaryStartupView {
    fn chat_control_row(&self, row: Div, locked: bool, cx: &mut Context<Self>) -> Div {
        let Some(owner) = self.composer.owner.as_ref() else {
            return row.child(div().flex_1());
        };
        let Some((approval, reasoning)) = owner.chat_controls() else {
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
        let access = if approval != "ask" {
            "Review access"
        } else if restricted {
            "Restricted"
        } else {
            "Ask first"
        }.to_owned();
        let effort = EFFORTS
            .iter()
            .find(|(v, _)| *v == reasoning)
            .map_or("Reasoning", |v| v.1);
        let mut row = row;
        for (access_menu, id, icon, title, hint) in [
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
                effort.to_owned(),
                "Requested reasoning for this chat",
            ),
        ] {
            let button = Button::new(id)
                .ghost()
                .compact()
                .rounded(px(14.)).px_2().bg(cx.theme().muted_foreground.opacity(0.09))
                .icon(icon)
                .label(title.clone())
                .accessibility_label(format!("{hint}: {title}"))
                .tooltip(hint);
            if !access_menu {
                row = row.child(div().flex_1());
            }
            if locked || self.muse_requires_recovery() {
                row = row.child(button.disabled(true));
                continue;
            }
            let target = self.selected.clone();
            let scope = self.composer.selection_scope.clone();
            let view = cx.entity().downgrade();
            if !access_menu {
                let expected = reasoning.clone();
                let stops = effort_stops(&expected);
                let Some(index) = stops.iter().position(|(key, _)| *key == expected) else {
                    row = row.child(button.disabled(true));
                    continue;
                };
                let picker = self.composer.effort_picker.as_ref()
                    .filter(|p| std::rc::Rc::ptr_eq(&scope, &p.scope));
                let slider = picker.map(|p| p.slider.clone());
                let last = stops.len() - 1;
                let mut panel = div().w(px(264.)).rounded(px(16.)).border_1()
                    .border_color(cx.theme().border).bg(cx.theme().popover).shadow_lg()
                    .p_3().flex().flex_col().gap_2();
                if let Some(slider) = slider {
                    let active = (slider.read(cx).value().start().round() as usize).min(last);
                    let hot = match stops[active].0 {
                        "ultra" => 0xff604c, "max" => 0xffae48, "xhigh" => 0xad87ff,
                        _ => 0x399bff,
                    };
                    let label = div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(hot)).child(stops[active].1);
                    let motion = cx.theme().motion.duration_normal;
                    let title = if motion.is_zero() { label.into_any_element() } else {
                        label.with_animation(("effort.label", active), Animation::new(motion)
                            .with_easing(|t| 1. - (1. - t).powi(3)),
                            |el, t| el.relative().top(px(4. * (1. - t))).opacity(t)).into_any_element()
                    };
                    let mut header = div().flex().items_center().justify_between().w_full();
                    for (i, icon) in [(active.saturating_sub(1), ShellIcon::ChevronLeft),
                                      ((active + 1).min(last), ShellIcon::ChevronRight)] {
                        let source = slider.clone();
                        header = header.child(Button::new(("effort.step", i)).ghost().compact()
                            .icon(icon).rounded_full().accessibility_label(stops[i].1)
                            .on_activate(i == active, cx.listener(move |s, _, _, cx| {
                                if s.composer.effort_picker.as_ref().is_some_and(|p| p.slider == source) {
                                    source.update(cx, |_, cx| cx.emit(SliderEvent::Release((i as f32).into())));
                                }
                            })));
                    }
                    let header = div().relative().flex().items_center().justify_center()
                        .h(px(28.)).child(title).child(header.absolute().inset_0());
                    // One short ignition sweep, keyed to the selected gear. No looping animation.
                    let mut meter = div().flex().items_end().justify_between().h(px(30.)).w_full();
                    let lit = (active + 1) * 36 / stops.len();
                    for n in 0..36usize {
                        let h = 7. + 22. * (n as f32 / 35.).powf(1.6);
                        let color = match n {
                            0..=11 => 0x3198ff, 12..=17 => 0x48cfff, 18..=23 => 0xad87ff,
                            24..=29 => 0xffae48, _ => 0xff604c,
                        };
                        let tick = div().w(px(4.)).rounded(px(2.)).h(px(h));
                        meter = if n >= lit {
                            meter.child(tick.bg(cx.theme().muted_foreground.opacity(0.22)))
                        } else if motion.is_zero() {
                            meter.child(tick.bg(rgb(color)))
                        } else {
                            meter.child(tick.bg(rgb(color)).with_animation(("effort.rev", active * 36 + n),
                                Animation::new(motion), move |el, t| {
                                    let rise = (t * 2. - n as f32 / lit as f32).clamp(0., 1.);
                                    el.h(px(h * (0.35 + 0.65 * rise))).opacity(0.4 + 0.6 * rise)
                                }))
                        };
                    }
                    // Match the native slider's endpoints to the first and last thumb centers.
                    let fraction = active as f32 / last as f32;
                    let mut rail = div().relative().h(px(24.)).w_full().rounded_full()
                        .bg(cx.theme().muted_foreground.opacity(0.18))
                        .child(div().absolute().left_0().top_0().h_full().rounded_full()
                            .w(px(24. + 212. * fraction)).bg(rgb(hot)));
                    for i in 0..=last {
                        rail = rail.child(div().absolute().top(px(10.))
                            .left(px(10. + 212. * i as f32 / last as f32))
                            .size(px(4.)).rounded_full().bg(rgba(0xffffff90)));
                    }
                    rail = rail.child(div().absolute().top(px(1.)).left(px(1. + 212. * fraction))
                        .size(px(22.)).rounded_full().bg(rgb(0xffffff)).shadow_md())
                        .child(div().absolute().inset_0().px(px(12.)).opacity(0.01)
                            .child(Slider::new(&slider).horizontal()
                                .accessibility_label("Requested reasoning for this chat")));
                    panel = panel.child(header).child(meter).child(rail);
                }
                row = row.child(Popover::new("composer.effort.popup").anchor(Anchor::BottomRight)
                    .offset(px(8.)).open(picker.is_some()).trigger(button)
                    .on_open_change(cx.listener(move |v, open: &bool, w, cx| {
                        v.composer.effort_picker = None;
                        if *open && std::rc::Rc::ptr_eq(&scope, &v.composer.selection_scope) {
                            let slider = cx.new(|_| SliderState::new().min(0.).max(last as f32)
                                .step(1.).default_value(index as f32));
                            let bound = target.clone();
                            let original = expected.clone();
                            let options = stops.clone();
                            let events = cx.subscribe_in(&slider, w, move |s, source, event, w, cx| {
                                if !s.composer.effort_picker.as_ref().is_some_and(|p|
                                    p.slider == *source && std::rc::Rc::ptr_eq(&p.scope, &s.composer.selection_scope)
                                ) { return; }
                                cx.notify();
                                let SliderEvent::Release(level) = event else { return; };
                                let key = options[(level.start().round() as usize).min(last)].0;
                                s.composer.effort_picker = None;
                                if key == original || !w.is_window_active() || s.section != Section::Code
                                    || s.busy() || s.closing || s.opening || s.cli_target() != bound
                                    || s.composer.bound != bound || s.local_cli.connected_muse()
                                    || s.composer_restricted() != restricted || s.composer.close_review
                                    || s.composer.state != State::Ready || s.muse_requires_recovery()
                                    || s.composer.composing(w, cx) || s.composer.owner.as_ref()
                                        .and_then(|o| o.chat_controls()).is_none_or(|(_, r)| r != &original)
                                { return; }
                                s.save_chat_control(SavedOptionChange::Reasoning(key.into()), cx);
                            });
                            v.composer.effort_picker = Some(EffortPicker { slider, _events: events, scope: scope.clone() });
                        }
                        cx.notify();
                    })).content(move |_, _, _| panel));
                continue;
            }
            let current = approval.clone();
            row = row.child(button.dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let mut menu = menu.min_w(px(270.));
                let choices = [
                    ("ask", "Ask first", "Confirm actions", ShellIcon::LockKeyhole),
                    ("restricted", "Restricted", "Sandboxed commands", ShellIcon::Terminal),
                    ("full", "Full access", if restricted {
                        "Disconnect to review · No sandbox"
                    } else {
                        "Review first · No sandbox"
                    }, ShellIcon::Globe),
                ];
                for (key, label, detail, icon) in choices {
                    // Approval policy and command isolation are independent.
                    if key == "restricted" {
                        menu = menu.separator();
                    }
                    let checked = current == key || (key == "restricted" && restricted);
                    let view = view.clone();
                    let target = target.clone();
                    let scope = scope.clone();
                    let expected = current.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let tone = if key == "full" { rgb(0xef903b).into() }
                                else if checked { cx.theme().primary } else { cx.theme().foreground };
                            div().flex().items_center().gap_3().w_full().py_2().px_1()
                                .child(div().flex().items_center().justify_center().rounded(px(10.))
                                    .size(px(32.)).bg(tone.opacity(0.11))
                                    .child(gpui_kit::component::Icon::new(icon.clone()).size(px(17.)).text_color(tone)))
                                .child(div().flex().flex_col().flex_1()
                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(tone).child(label))
                                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(detail)))
                        })
                            .checked(checked)
                            .on_click(move |_, w, cx| {
                                if checked {
                                    return;
                                }
                                let _ = view.update(cx, |s, cx| {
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
                                        s.save_chat_control(
                                            SavedOptionChange::Approval(key.into()),
                                            cx,
                                        );
                                    }
                                });
                            }),
                    );
                }
                menu
            }));
        }
        row
    }

    fn save_chat_control(&mut self, change: SavedOptionChange, cx: &mut Context<Self>) {
        let Some(owner) = self.composer.owner.take() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let bound = self.composer.bound.clone();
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
            let (profile,owner,result)=job.await;
            let _=this.update(cx,|s,cx|{
                if s.composer.state!=State::Saving || s.composer.bound!=bound || !std::sync::Arc::ptr_eq(&s.saved.profile,&profile) {return;}
                match result {
                    Ok(next) if next.view()==owner.view() => {
                        s.bind_saved_draft(next);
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
