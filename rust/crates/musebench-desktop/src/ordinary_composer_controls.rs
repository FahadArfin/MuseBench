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
            let current = if access_menu {
                approval.clone()
            } else {
                reasoning.clone()
            };
            let anchor = if access_menu {
                Anchor::BottomLeft
            } else {
                Anchor::BottomRight
            };
            row = row.child(button.dropdown_menu_with_anchor(anchor, move |menu, _, _| {
                let mut menu = menu.min_w(px(225.)).label(if access_menu {
                    "Muse CLI requires approval"
                } else {
                    "Reasoning · this chat"
                });
                let choices: &[(&'static str, &'static str)] = if access_menu {
                    &[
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
                    ]
                } else {
                    &EFFORTS
                };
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
                                            .is_none_or(|(a, r)| {
                                                if access_menu {
                                                    a != &expected
                                                } else {
                                                    r != &expected
                                                }
                                            })
                                    {
                                        return;
                                    }
                                    if matches!(key, "restricted" | "full") {
                                        s.review_composer_access(key == "full", w, cx);
                                    } else {
                                        s.save_chat_control(
                                            if access_menu {
                                                SavedOptionChange::Approval(key.into())
                                            } else {
                                                SavedOptionChange::Reasoning(key.into())
                                            },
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
