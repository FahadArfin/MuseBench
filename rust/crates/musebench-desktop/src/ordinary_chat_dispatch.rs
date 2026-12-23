// Kept on the connected session. Only committed updates can refresh commands.
#[derive(Default)]
pub(in crate::ordinary_startup_view::local_cli) struct Dispatch {
    turn: String,
    version: u64,
    clipped: bool,
    agents_open: bool,
    commands_open: bool,
    detail: Option<String>,
    commands: Vec<CommandStep>,
}

struct CommandStep {
    id: String,
    text: String,
    status: String,
    detail: String,
    output: String,
    clipped: bool,
}

impl Dispatch {
    pub(in crate::ordinary_startup_view::local_cli) fn update<'a>(
        &mut self,
        turn: &str,
        version: u64,
        clipped: bool,
        rows: impl Iterator<Item = &'a serde_json::Value>,
    ) {
        if self.turn == turn && version <= self.version {
            return;
        }
        if self.turn != turn {
            self.turn = turn.to_owned();
            self.commands_open = false;
            self.detail = None;
        }
        self.version = version;
        self.clipped = clipped;
        self.commands = rows
            .take(120)
            .filter_map(|r| {
                let field = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
                Some(CommandStep {
                    id: r["id"].as_str()?.to_owned(),
                    text: field("subject"),
                    status: field("status"),
                    detail: field("detail"),
                    output: field("output"),
                    clipped: r["truncated"] == true,
                })
            })
            .collect();
        if !self
            .commands
            .iter()
            .any(|c| Some(&c.id) == self.detail.as_ref())
        {
            self.detail = None;
        }
    }

    fn command_summary(&self) -> String {
        let count = self.commands.len();
        let running = self
            .commands
            .iter()
            .filter(|c| c.status == "working")
            .count();
        let failed = self
            .commands
            .iter()
            .filter(|c| c.status == "failed")
            .count();
        let waiting = self
            .commands
            .iter()
            .filter(|c| c.status == "waiting")
            .count();
        let word = if count == 1 { "command" } else { "commands" };
        let mut text = if self.commands.iter().all(|c| c.status == "completed") {
            format!("Ran {count} {word}")
        } else if running == count {
            format!("Running {count} {word}")
        } else {
            let mut s = format!("{count} {word}");
            if running > 0 {
                s.push_str(&format!(" · {running} running"));
            }
            if waiting > 0 {
                s.push_str(&format!(" · {waiting} waiting"));
            }
            if failed > 0 {
                s.push_str(&format!(" · {failed} failed"));
            }
            if self
                .commands
                .iter()
                .any(|c| matches!(c.status.as_str(), "cancelled" | "interrupted"))
            {
                s.push_str(" · stopped");
            }
            s
        };
        if self.clipped {
            text.push_str(" · partial");
        }
        text
    }
}

fn agent_summary(states: &[&str]) -> String {
    let n = states.len();
    let word = if n == 1 { "agent" } else { "agents" };
    if states.iter().all(|s| *s == "Done") {
        return format!("{n} {word} finished");
    }
    let mut line = format!("{n} {word}");
    for (names, label) in [
        (&["Working", "Starting"][..], "working"),
        (&["Done"], "done"),
        (&["Failed"], "failed"),
        (&["Stopped"], "stopped"),
        (&["Waiting"], "waiting"),
        (&["Paused"], "paused"),
        (&["Idle"], "idle"),
    ] {
        let count = states.iter().filter(|s| names.contains(*s)).count();
        if count > 0 {
            line.push_str(&format!(" · {count} {label}"));
        }
    }
    line
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn chat_dispatch(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.after.is_some() || !self.agent_inventory_visible() {
            return None;
        }
        let live = &self.local_cli.live;
        let peer = &live.owners.as_ref()?.peer;
        let rows: Vec<_> = live
            .children
            .iter()
            .enumerate()
            .filter(|(_, t)| t.role == "subagent" && t.parent_session == peer.opened().session_id)
            .collect();
        let d = &live.dispatch;
        if rows.is_empty() && d.commands.is_empty() {
            return None;
        }
        let mut bar = div().flex().items_center().flex_wrap().gap_2();
        let mut list = div()
            .id("chat.dispatch.list")
            .min_w_0()
            .overflow_y_scroll()
            .max_h(px(
                (f32::from(w.viewport_size().height) * 0.29).clamp(88., 310.)
            ))
            .ml_3()
            .pl_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_l_1()
            .border_color(cx.theme().border);
        let chevron = |open| {
            if open {
                ShellIcon::ChevronDown
            } else {
                ShellIcon::ChevronRight
            }
        };
        if !rows.is_empty() {
            let states: Vec<_> = rows.iter().map(|(_, t)| status(t)).collect();
            let mut marks = div().flex().items_center().gap_1();
            for state in states.iter().take(3) {
                marks = marks.child(dot(state));
            }
            let label = agent_summary(&states);
            bar = bar.child(
                Button::new("chat.dispatch.agents")
                    .ghost()
                    .compact()
                    .accessibility_label(label.clone())
                    .child(marks)
                    .child(label)
                    .child(gpui_kit::component::Icon::new(chevron(d.agents_open)).size(px(13.)))
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            let state = &mut v.local_cli.live.dispatch;
                            state.agents_open = !state.agents_open;
                            state.commands_open = false;
                            cx.notify();
                        }),
                    ),
            );
            if d.agents_open {
                for (index, t) in rows {
                    let expected = t.clone();
                    let original = peer.clone();
                    let state = status(t);
                    let mut trail = vec![state];
                    if let Some(history) = live
                        .observed_history
                        .rows
                        .get(&key(t))
                        .filter(|h| h.session == t.child_session)
                    {
                        for previous in history.snapshots.iter().rev() {
                            if trail.last().copied() != Some(previous.state.as_str()) {
                                trail.push(&previous.state);
                                if trail.len() == 3 {
                                    break;
                                }
                            }
                        }
                    }
                    trail.reverse();
                    let progress = trail.join(" → ");
                    let name = t.item_id.clone();
                    let row = Button::new(("chat.dispatch.child", index))
                        .ghost()
                        .compact()
                        .w_full()
                        .justify_start()
                        .flex_shrink_0()
                        .child(dot(state))
                        .accessibility_label(format!("{name} · {progress} · Open agent"))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(progress),
                        )
                        .on_activate(
                            false,
                            cx.listener(move |v, _, w, cx| {
                                if !w.is_window_active() || !v.agent_inventory_visible() {
                                    return;
                                }
                                let live = &mut v.local_cli.live;
                                if !live
                                    .owners
                                    .as_ref()
                                    .is_some_and(|o| Arc::ptr_eq(&o.peer, &original))
                                {
                                    return;
                                }
                                let Some(i) = live.children.iter().position(|c| c == &expected)
                                else {
                                    return;
                                };
                                let Some(page) =
                                    floors(live).iter().position(|f| f.indices.contains(&i))
                                else {
                                    return;
                                };
                                live.page = page;
                                live.office_selection = Some(key(&expected));
                                live.room_open = true;
                                live.office = false;
                                if expected.child_session.is_some() {
                                    v.read_connected(
                                        ReadRequest::Inspection(
                                            expected.item_id.clone(),
                                            expected.revision,
                                            None,
                                        ),
                                        cx,
                                    );
                                }
                                cx.notify();
                            }),
                        );
                    list = list.child(row);
                }
            }
        }
        if !d.commands.is_empty() {
            bar = bar.child(
                Button::new("chat.dispatch.commands")
                    .ghost()
                    .compact()
                    .icon(ShellIcon::Terminal)
                    .label(d.command_summary())
                    .child(gpui_kit::component::Icon::new(chevron(d.commands_open)).size(px(13.)))
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            let state = &mut v.local_cli.live.dispatch;
                            state.commands_open = !state.commands_open;
                            state.agents_open = false;
                            cx.notify();
                        }),
                    ),
            );
            if d.commands_open {
                for (i, c) in d.commands.iter().enumerate() {
                    let current = d.detail.as_ref() == Some(&c.id);
                    let verb = match c.status.as_str() {
                        "working" => "Running",
                        "completed" => "Ran",
                        "waiting" => "Waiting",
                        "failed" => "Failed",
                        "cancelled" => "Cancelled",
                        _ => "Interrupted",
                    };
                    let title = if c.text.is_empty() {
                        format!("{verb} · command unavailable")
                    } else {
                        format!("{verb}  {}", c.text)
                    };
                    let id = c.id.clone();
                    let turn = d.turn.clone();
                    list = list.child(
                        Button::new(("chat.dispatch.cmd", i))
                            .ghost()
                            .compact()
                            .w_full()
                            .justify_start()
                            .flex_shrink_0()
                            .icon(ShellIcon::Terminal)
                            .accessibility_label(title.clone())
                            .child(div().flex_1().min_w_0().truncate().child(title))
                            .child(gpui_kit::component::Icon::new(chevron(current)).size(px(12.)))
                            .on_activate(
                                false,
                                cx.listener(move |v, _, _, cx| {
                                    let state = &mut v.local_cli.live.dispatch;
                                    if state.turn == turn {
                                        state.detail = (!current).then(|| id.clone());
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                    if current {
                        let mut detail = div()
                            .min_w_0()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_2()
                            .rounded_lg()
                            .bg(cx.theme().muted)
                            .text_color(cx.theme().foreground);
                        for s in [&c.text, &c.detail, &c.output] {
                            if !s.is_empty() {
                                detail =
                                    detail.child(div().font_family("Consolas").child(s.clone()));
                            }
                        }
                        if c.clipped {
                            detail = detail.child("Partial output");
                        }
                        list = list.child(detail);
                    }
                }
            }
        }
        let mut block = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .pb_1()
            .text_size(px(13.))
            .text_color(cx.theme().muted_foreground)
            .child(bar);
        if d.commands_open || d.agents_open {
            block = block.child(list);
        }
        Some(block.into_any_element())
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn dispatch_counts_and_revisions_follow_reported_activity() {
    assert_eq!(
        agent_summary(&["Working", "Done", "Failed"]),
        "3 agents · 1 working · 1 done · 1 failed"
    );
    assert_eq!(agent_summary(&["Done"]), "1 agent finished");
    assert_eq!(
        agent_summary(&["Waiting", "Paused"]),
        "2 agents · 1 waiting · 1 paused"
    );
    let mut d = Dispatch::default();
    let rows = [serde_json::json!({"id":"a","status":"working","subject":"cargo check"})];
    d.update("a", 1, false, rows.iter());
    assert_eq!(d.command_summary(), "Running 1 command");
    d.commands_open = true;
    let done = [serde_json::json!({"id":"a","status":"completed"})];
    d.update("a", 2, false, done.iter());
    d.update("a", 1, false, rows.iter());
    assert_eq!(d.command_summary(), "Ran 1 command");
    assert!(d.commands_open);
    d.update(
        "a",
        3,
        true,
        [serde_json::json!({"id":"a","status":"failed"})].iter(),
    );
    assert_eq!(d.command_summary(), "1 command · 1 failed · partial");
    d.update("b", 0, false, std::iter::empty());
    assert!(!d.commands_open && d.commands.is_empty());
}
