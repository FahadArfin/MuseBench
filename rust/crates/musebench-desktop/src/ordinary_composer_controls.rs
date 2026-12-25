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
        matches!(*key, "low" | "medium" | "high") || *key == current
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
        let ask = match approval.as_str() {
            "auto" => "Auto-review",
            "never" => "No prompts",
            _ => "Ask first",
        };
        let access = if restricted {
            format!("Restricted · {ask}")
        } else {
            format!("Access · {ask}")
        };
        let access = if approval != "ask" {
            "Access · Review required".to_owned()
        } else {
            access
        };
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
                .rounded(px(14.))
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
                    .border_color(cx.theme().border).bg(cx.theme().background).shadow_lg()
                    .p_3().flex().flex_col().gap_2();
                if let Some(slider) = slider {
                    let active = (slider.read(cx).value().start().round() as usize).min(last);
                    let label = div().text_sm().font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().primary).child(stops[active].1);
                    let motion = cx.theme().motion.duration_normal;
                    let title = if motion.is_zero() { label.into_any_element() } else {
                        label.with_animation(("effort.label", active), Animation::new(motion)
                            .with_easing(|t| 1. - (1. - t).powi(3)),
                            |el, t| el.relative().top(px(4. * (1. - t))).opacity(t)).into_any_element()
                    };
                    let mut labels = div().flex().items_center().justify_between().w_full();
                    for (i, &(_, name)) in stops.iter().enumerate() {
                        let source = slider.clone();
                        labels = labels.child(Button::new(("effort.stop", i)).ghost().compact().px_1()
                            .label(name).selected(i == active)
                            .on_activate(false, cx.listener(move |s, _, _, cx| {
                                if s.composer.effort_picker.as_ref().is_some_and(|p| p.slider == source) {
                                    source.update(cx, |_, cx| cx.emit(SliderEvent::Release((i as f32).into())));
                                }
                            })));
                    }
                    panel = panel.child(div().flex().justify_between().items_center()
                        .child(div().text_sm().child("Reasoning")).child(title))
                        .child(div().px_2().child(Slider::new(&slider).horizontal()
                            .accessibility_label("Reasoning for this chat")))
                        .child(labels);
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
                let mut menu = menu.min_w(px(225.)).label("Muse CLI requires approval");
                let choices: &[(&'static str, &'static str)] = &[
                        ("ask", "Ask for approval"),
                        ("auto", "Auto-review"),
                        ("never", "No approval prompts"),
                        ("restricted", "Review restricted access…"),
                        (
                            "full",
                            if restricted {
                                "Disconnect & review Full access…"
                            } else {
                                "Review Full access…"
                            },
                        ),
                ];
                for &(key, label) in choices {
                    if key == "restricted" {
                        menu = menu.separator().label("Command access");
                    }
                    let unavailable = matches!(key, "auto" | "never");
                    let checked = current == key || (key == "restricted" && restricted);
                    let view = view.clone();
                    let target = target.clone();
                    let scope = scope.clone();
                    let expected = current.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(checked)
                            .disabled(unavailable)
                            .on_click(move |_, w, cx| {
                                if checked || unavailable {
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
        assert!(choices.len() <= 4);
        assert!(choices.iter().any(|choice| choice.0 == key));
    }
    assert_eq!(effort_stops("medium"), EFFORTS[2..5]);
}
