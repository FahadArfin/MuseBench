use super::*;
use musebench_platform::ordinary_profile::SavedChatNavigation;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_CHATS: usize = 4;
#[cfg(test)]
mod tests {
    include!("ordinary_startup_background_chats_test.rs");
}

struct Parked {
    owner: Selection,
    label: String,
    cli: LocalCli,
}

#[derive(Default)]
pub(in crate::ordinary_startup_view) struct BackgroundChats {
    parked: Vec<Parked>,
    next_connection: u64,
    // A Settings probe has no chat owner and must survive selection swaps.
    pub(super) version_cleanup_unknown: bool,
    closing: bool,
    recovery_review: bool,
    pub(in crate::ordinary_startup_view) recovery_pending: bool,
    recovery_notice: Option<String>,
}

impl LocalCli {
    fn can_park(&self) -> bool {
        self.picker.is_none()
            && !self.checking_version
            && self.owner.is_some()
            && (!self.running || self.turn.active())
            && self
                .navigation
                .as_ref()
                .is_some_and(SavedChatNavigation::is_active)
    }
    fn retained(&self) -> bool {
        self.turn.active() || self.live.connected() || self.uncertain || self.access.is_some() || self.disconnect_draft.is_some()
    }
    pub(in crate::ordinary_startup_view) fn holds_process(&self) -> bool {
        self.turn.active() || self.live.connected()
    }
}

impl BackgroundChats {
    pub(super) fn parked_clients(&mut self) -> impl Iterator<Item = &mut LocalCli> {
        self.parked.iter_mut().map(|slot| &mut slot.cli)
    }

    fn select(&mut self, selected: &mut LocalCli, next: Option<&Selection>, label: String) {
        if selected.owner.as_ref() == next && selected.retained() {
            return;
        }
        let restored = next
            .and_then(|target| self.parked.iter().position(|slot| &slot.owner == target))
            .map(|i| self.parked.remove(i).cli)
            .unwrap_or_default();
        let previous = std::mem::replace(selected, restored);
        if let Some(owner) = previous.owner.clone().filter(|_| previous.retained()) {
            // Idle verified executable selections can be reacquired. A running process or
            // an unresolved outcome keeps its slot until its own receipt is observed.
            if self.parked.len() >= MAX_CHATS {
                if let Some(i) = self
                    .parked
                    .iter()
                    .position(|s| !s.cli.holds_process() && !s.cli.uncertain && s.cli.disconnect_draft.is_none())
                {
                    self.parked.remove(i);
                } else if !previous.holds_process() && !previous.uncertain && previous.disconnect_draft.is_none() {
                    return;
                }
            }
            self.parked.push(Parked {
                owner,
                label,
                cli: previous,
            });
        }
    }
    fn runtime_mut<'a>(
        &'a mut self,
        selected: &'a mut LocalCli,
        owner: &Selection,
    ) -> Option<&'a mut LocalCli> {
        if selected.owner.as_ref() == Some(owner) {
            Some(selected)
        } else {
            self.parked
                .iter_mut()
                .find(|slot| slot.owner == *owner)
                .map(|slot| &mut slot.cli)
        }
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn invalidate_cli_account_snapshots(&mut self) {
        // Billing settings can change the payer or authentication while
        // another chat retains its previous diagnostic in the background.
        for cli in std::iter::once(&mut self.local_cli).chain(
            self.background_chats.parked.iter_mut().map(|slot| &mut slot.cli),
        ) {
            if let Some((_, snapshot, _)) = cli.account_expiry.take() {
                if cli.notice == snapshot {
                    cli.notice = "Sign-in and billing snapshot cleared. Run the check again after reviewing billing settings.".into();
                }
            }
        }
    }

    pub(in crate::ordinary_startup_view) fn billing_activity_blocks_navigation(&self, cx: &mut Context<Self>) -> bool {
        self.closing || self.opening || self.document_viewer.is_some() || self.project_preview.active() || self.busy_behind_document(false)
            || self.settings_routes.policy_writing() || self.schedule_runtime.present()
            || self.billing_connections_idle(cx) != Ok(true)
    }

    fn billing_connections_idle(&self, cx: &mut Context<Self>) -> Result<bool, ()> {
        if self.background_chats.version_cleanup_unknown || self.temporary_chat.busy() || self.background_chats.closing || self.background_chats.recovery_pending {
            return Err(());
        }
        let mut idle = true;
        for cli in std::iter::once(&self.local_cli).chain(self.background_chats.parked.iter().map(|slot| &slot.cli)) {
            if cli.live.billing_shutdown_pending() {
                idle = false;
            } else if cli.uncertain || cli.transitioning() || cli.turn.active() || cli.live.billing_change_blocked(cx) {
                return Err(());
            }
        }
        Ok(idle)
    }

    /// Refuse a payer change before disturbing any live turn. Once every owner is
    /// idle, release the selected and parked connections using their normal shutdown.
    pub(in crate::ordinary_startup_view) fn drain_idle_billing_connections(
        &mut self, cx: &mut Context<Self>,
    ) -> Result<bool, ()> {
        if !self.billing_connections_idle(cx)? { return Ok(false); }
        self.invalidate_cli_account_snapshots();
        let mut peers = Vec::new();
        for cli in std::iter::once(&mut self.local_cli).chain(self.background_chats.parked.iter_mut().map(|slot| &mut slot.cli)) {
            if cli.access.take().is_some() { cli.last_completed = None; }
            if cli.live.connected() { peers.push(cli.attempt); }
        }
        for &attempt in &peers { self.close_background_connection(attempt, cx); }
        Ok(peers.is_empty())
    }
    pub(super) fn next_connection_attempt(&mut self) -> Option<u64> {
        let next = self.background_chats.next_connection.checked_add(1)?;
        self.background_chats.next_connection = next;
        Some(next)
    }
    pub(in crate::ordinary_startup_view) fn held_chat_activity(&self) -> Vec<serde_json::Value> {
        std::iter::once(&self.local_cli).chain(self.background_chats.parked.iter().map(|slot|&slot.cli))
            .filter(|cli|cli.holds_process()).filter_map(|cli|{
                let owner=cli.owner.as_ref()?;
                let task=owner.task_id.as_deref()?;
                let binding=cli.navigation.as_ref().and_then(SavedChatNavigation::active_binding)
                    .filter(|b|b.project==owner.project_id && b.task==task);
                let run=binding.as_ref().and_then(|b|b.prompt.as_deref());
                let pending=cli.live.pending_kind();
                let status=if run.is_none(){None}else if pending.is_some(){Some("waiting")}
                    else if cli.turn.accepted(){Some("working")}else{None};
                Some(serde_json::json!({"projectId":owner.project_id,"taskId":task,"runId":run,"status":status,"pendingKind":pending,
                    "selected":self.selected.as_ref()==Some(owner)}))
            }).collect()
    }
    pub(in crate::ordinary_startup_view) fn background_writes_active(&self) -> bool {
        self.background_chats
            .parked
            .iter()
            .any(|slot| slot.cli.holds_process())
    }
    pub(in crate::ordinary_startup_view) fn selected_chat_busy(&self) -> bool {
        self.background_transitioning() || self.busy_with_cli(self.local_cli.busy())
    }
    pub(in crate::ordinary_startup_view) fn document_draft_busy(&self)->bool{
        self.background_transitioning() || self.busy_behind_document(self.local_cli.busy())
    }
    pub(in crate::ordinary_startup_view) fn chat_selection_busy(&self) -> bool {
        self.background_transitioning()
            || self.busy_with_cli(self.local_cli.busy() && !self.local_cli.can_park())
    }
    fn background_transitioning(&self) -> bool {
        self.background_chats.closing
            || self.background_chats.parked.iter().any(|slot| {
                slot.cli.holds_process()
                    && !slot
                        .cli
                        .navigation
                        .as_ref()
                        .is_some_and(SavedChatNavigation::is_active)
            })
    }
    pub(super) fn new_chat_process_available(&self) -> bool {
        if self.background_chats.version_cleanup_unknown { return false; }
        self.background_chats
            .parked
            .iter()
            .filter(|slot| slot.cli.holds_process() || slot.cli.uncertain)
            .count()
            < MAX_CHATS
    }
    pub(in crate::ordinary_startup_view) fn navigation_owners(&self) -> Vec<SavedChatNavigation> {
        std::iter::once(&self.local_cli)
            .chain(self.background_chats.parked.iter().map(|slot| &slot.cli))
            .filter_map(|cli| cli.navigation.as_ref())
            .filter(|owner| owner.is_active())
            .cloned()
            .collect()
    }
    fn chat_label(&self, owner: &Selection) -> String {
        let project = self
            .saved
            .sidebar
            .projects
            .iter()
            .find(|p| p.id == owner.project_id)
            .map(|p| p.name.as_str())
            .unwrap_or(&owner.project_id);
        let task = owner.task_id.as_deref().unwrap_or("");
        let name = self
            .saved
            .sidebar
            .known_tasks()
            .find(|t| t.project_id == owner.project_id && t.id == task)
            .map(|t| t.title.as_str())
            .unwrap_or(task);
        format!("{project} · {name}")
    }
    pub(in crate::ordinary_startup_view) fn select_chat_cli(&mut self, next: Option<&Selection>) {
        let label = self
            .local_cli
            .owner
            .as_ref()
            .map(|owner| self.chat_label(owner))
            .unwrap_or_default();
        self.background_chats
            .select(&mut self.local_cli, next, label)
    }
    pub(super) fn task_runtime_mut(&mut self, owner: &Selection) -> Option<&mut LocalCli> {
        self.background_chats
            .runtime_mut(&mut self.local_cli, owner)
    }
    pub(super) fn turn_runtime_mut(
        &mut self,
        owner: &Selection,
        run: &Arc<AtomicBool>,
    ) -> Option<&mut LocalCli> {
        self.task_runtime_mut(owner)
            .filter(|cli| cli.turn.matches(run))
    }
    pub(super) fn connection_runtime_mut(&mut self, attempt: u64) -> Option<&mut LocalCli> {
        if self.local_cli.attempt == attempt && self.local_cli.live.connected() {
            return Some(&mut self.local_cli);
        }
        self.background_chats
            .parked
            .iter_mut()
            .find(|slot| slot.cli.attempt == attempt && slot.cli.live.connected())
            .map(|s| &mut s.cli)
    }
    pub(super) fn parked_connections(&self) -> Vec<u64> {
        self.background_chats
            .parked
            .iter()
            .filter(|s| s.cli.live.connected())
            .map(|s| s.cli.attempt)
            .collect()
    }
    /// Sessions belong to their saved chat, even after the user moves to another project.
    pub(in crate::ordinary_startup_view) fn project_agent_panel(
        &self, project: &str, cx: &mut Context<Self>,
    ) -> Div {
        use gpui_kit::component::Icon;
        let current = self.local_cli.owner.as_ref()
            .filter(|owner| self.selected.as_ref() == Some(*owner))
            .map(|owner| (owner, &self.local_cli));
        let parked = self.background_chats.parked.iter().map(|s| (&s.owner, &s.cli));
        let mut rows = div().flex().flex_col().gap_1();
        let (mut count, mut running, mut attention) = (0, 0, 0);
        for (owner, cli) in current.into_iter().chain(parked) {
            let Some(task) = owner.task_id.as_deref() else { continue };
            if owner.project_id != project || cli.owner.as_ref() != Some(owner)
                || !(cli.holds_process() || cli.uncertain || cli.disconnect_draft.is_some()
                    || cli.live.needs_attention() || cli.running) {
                continue;
            }
            count += 1;
            let needs_review = cli.uncertain || cli.disconnect_draft.is_some() || cli.live.needs_attention();
            let active = cli.turn.active() || cli.live.running_turn();
            if active { running += 1; }
            if needs_review { attention += 1; }
            let status = if cli.disconnect_draft.is_some() { "Recover draft" }
                else if cli.uncertain { "Needs review" }
                else if cli.live.needs_attention() { "Waiting for you" }
                else if active { "Running" }
                else if cli.running { "Working" }
                else if cli.live.initialized() { "Connected" }
                else { "Session paused" };
            let name = self.saved.sidebar.known_tasks()
                .find(|row| row.project_id == project && row.id == task)
                .map(|row| row.title.clone()).filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| format!("Project chat {count}"));
            let details = cli.live.project_agent_summary(project, task);
            let label = match &details {
                Some(summary) => format!("Open {name} · {status} · {summary}"),
                None => format!("Open {name} · {status}"),
            };
            let mut text = div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_sm().child(name));
            if let Some(summary) = details {
                text = text.child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .whitespace_nowrap().overflow_hidden().text_ellipsis().child(summary));
            }
            let target = owner.clone();
            let task_id = task.to_owned();
            let generation = self.saved.generation.clone();
            let profile = Arc::downgrade(&self.saved.profile);
            let body = div().flex().items_center().w_full().min_w_0().gap_2()
                .child(text)
                .child(div().flex_none().rounded_md().px_2().py_1().bg(cx.theme().muted).text_xs()
                    .text_color(if needs_review || active { cx.theme().primary } else { cx.theme().muted_foreground })
                    .child(status))
                .child(Icon::new(ShellIcon::ChevronRight).size(px(15.)).text_color(cx.theme().muted_foreground));
            rows = rows.child(Button::new(SharedString::from(format!("ordinary.project.agent.{task}")))
                .ghost().w_full().h(px(58.)).rounded_lg().px_2()
                .accessibility_label(label.clone()).tooltip(label).child(body)
                .on_activate(self.chat_selection_busy(), cx.listener(move |v, _, w, cx| {
                    if v.section != Section::Overview || v.closing || v.saved.generation != generation
                        || !profile.ptr_eq(&Arc::downgrade(&v.saved.profile))
                        || v.overview.project != target.project_id
                        || !(v.local_cli.owner.as_ref() == Some(&target)
                            || v.background_chats.parked.iter().any(|slot| slot.owner == target)) {
                        return;
                    }
                    v.navigate_saved(navigation::Action::Task(target.project_id.clone(), task_id.clone()), w, cx);
                })));
            if let Some(roster) = cli.hub_roster(owner,cx) {
                rows=rows.child(roster);
            }
        }
        let summary = if count == 0 {
            "No active sessions".to_owned()
        } else {
            format!("{running} running · {attention} need attention")
        };
        let mut card = div().w_full().min_w_0().flex().flex_col().gap_2().p_4()
            .rounded_xl().border_1().border_color(cx.theme().border)
            .child(div().flex().items_center().justify_between().flex_wrap().gap_2()
                .child(div().id("ordinary.project.agents.title").role(Role::Heading)
                    .aria_label("Agents").font_weight(FontWeight::SEMIBOLD).child("Agents"))
                .child(div().id("ordinary.project.agents.status").role(Role::Status)
                    .aria_value(summary.clone()).text_sm().text_color(cx.theme().muted_foreground).child(summary)));
        if count == 0 {
            card = card.child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Connect Muse in a project chat to follow its progress here."));
        } else {
            card = card.child(rows).child(div().text_xs().text_color(cx.theme().muted_foreground)
                .child("Agent lists are snapshots. Open a chat to inspect results or respond to requests."));
        }
        card
    }

    pub(in crate::ordinary_startup_view) fn background_chat_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut group = div().flex().flex_col().gap_1();
        for slot in &self.background_chats.parked {
            if !slot.cli.holds_process() && !slot.cli.uncertain && slot.cli.notice.is_empty() && slot.cli.disconnect_draft.is_none() {
                continue;
            }
            let owner = slot.owner.clone();
            let Some(id) = owner.task_id.clone() else {
                continue;
            };
            let project = owner.project_id.clone();
            let status = if slot.cli.disconnect_draft.is_some() {
                "Recover text"
            } else if slot.cli.uncertain {
                "Needs review"
            } else if slot.cli.live.needs_attention() {
                "Waiting for you"
            } else if slot.cli.turn.active() || slot.cli.live.running_turn() {
                "Running"
            } else if slot.cli.live.connected() {
                "Connected"
            } else {
                "Finished"
            };
            let mut row = div().flex().flex_wrap().gap_1().child(
                Button::new(SharedString::from(format!("ordinary.background.open.{id}")))
                    .label(format!("{status} · {}", slot.label))
                    .on_activate(
                        self.chat_selection_busy(),
                        cx.listener(move |this, _, w, cx| {
                            this.navigate_saved(
                                navigation::Action::Task(project.clone(), id.clone()),
                                w,
                                cx,
                            )
                        }),
                    ),
            );
            if let Some(cancel) = slot.cli.turn.stop_signal() {
                let task = owner.task_id.as_deref().unwrap_or("");
                row = row.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.background.stop.{task}"
                    )))
                    .label(format!("Stop run in {}", slot.label))
                    .on_activate(
                        cancel.load(Ordering::Acquire),
                        cx.listener(move |this, _, _, cx| {
                            if let Some(cli) = this.turn_runtime_mut(&owner, &cancel) {
                                cancel.store(true, Ordering::Release);
                                cli.notice = "Stopping the Muse run…".into();
                                cx.notify();
                            }
                        }),
                    ),
                );
            }
            if slot.cli.live.connected() {
                let attempt = slot.cli.attempt;
                let action = if slot.cli.live.running_turn() {
                    "Stop Muse in"
                } else {
                    "Disconnect Muse in"
                };
                row = row.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.background.disconnect.{attempt}"
                    )))
                    .label(format!("{action} {}", slot.label))
                    .on_activate(
                        slot.cli.running,
                        cx.listener(move |this, _, _, cx| {
                            this.close_background_connection(attempt, cx)
                        }),
                    ),
                );
            }
            group = group.child(row);
        }
        if self.saved.inputs.worker().is_none() {
            if let Some(notice) = &self.background_chats.recovery_notice {
                group = group.child(
                    div()
                        .id("ordinary.background.recovery.notice")
                        .role(Role::Status)
                        .child(notice.clone()),
                );
            }
            if self.background_chats.recovery_review {
                group=group.child("Check interrupted draft runs in this workspace. A run whose result could not be confirmed will keep that status. No prompt will be sent.")
                    .child(Button::new("ordinary.background.recovery.confirm").label("Check saved interrupted runs")
                        .on_activate(self.busy(),cx.listener(|this,_,_,cx|this.check_interrupted_chats(cx))))
                    .child(Button::new("ordinary.background.recovery.cancel").label("Cancel")
                        .on_activate(self.background_chats.recovery_pending,cx.listener(|this,_,_,cx|{this.background_chats.recovery_review=false;cx.notify();})));
            } else if !self.saved.sidebar.projects.is_empty() || self.saved.sidebar.active.is_some() {
                group = group.child(
                    Button::new("ordinary.background.recovery.review")
                        .ghost().w_full().accessibility_label("Review interrupted chats…")
                        .child(div().flex().items_center().gap_2().w_full().min_w_0()
                            .child(gpui_kit::component::Icon::new(ShellIcon::Clock3).size(px(16.)))
                            .child(div().min_w_0().text_ellipsis().child("Review interrupted chats…")))
                        .tooltip("Review interrupted chat runs…")
                        .on_activate(
                            self.busy(),
                            cx.listener(|this, _, _, cx| {
                                this.background_chats.recovery_review = true;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        group
    }
    fn check_interrupted_chats(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.closing || !self.background_chats.recovery_review {
            return;
        }
        self.background_chats.recovery_pending = true;
        self.background_chats.recovery_notice = None;
        let profile = self.saved.profile.clone();
        let job = cx.background_executor().spawn(async move {
            musebench_platform::ordinary_profile::SavedExecReview::recover_background_drafts(
                profile,
                Instant::now() + Duration::from_secs(10),
            )
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                this.background_chats.recovery_pending=false;
                this.background_chats.recovery_review=false;
                this.background_chats.recovery_notice=Some(match result{
                    Ok(0)=>"No interrupted draft runs needed recovery.".into(),
                    Ok(n)=>format!("Recovered {n} interrupted draft runs. Open their chats to review the recorded outcomes."),
                    Err(_)=>"The saved runs could not all be verified. Check the affected chat and its last saved run.".into(),
                });
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(in crate::ordinary_startup_view) fn review_disconnected_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.local_cli.checkpoint.as_ref().is_some_and(|c| c.saving()) {
            self.status = "Wait for Muse text recovery to finish before closing.".into();
            cx.notify();
            return true;
        }
        let message = if self.local_cli.disconnect_draft.is_some() {
            "Copy or insert the recovered Muse text and discard its recovery copy before closing.".to_owned()
        } else if let Some(slot) = self.background_chats.parked.iter().find(|s| s.cli.disconnect_draft.is_some()) {
            format!("Review disconnected Muse text in {} before closing.", slot.label)
        } else {
            return false;
        };
        self.status = format!("Open Code to review recovered text. {message}");
        cx.notify();
        true
    }
    pub(in crate::ordinary_startup_view) fn request_background_shutdown(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .background_chats
            .parked
            .iter()
            .any(|s| s.cli.holds_process())
        {
            return false;
        }
        if !self.background_chats.closing {
            self.background_chats.closing = true;
            if let Some(cancel) = self.local_cli.turn.stop_signal() {
                cancel.store(true, Ordering::Release);
            }
            for slot in &mut self.background_chats.parked {
                if let Some(cancel) = slot.cli.turn.stop_signal() {
                    cancel.store(true, Ordering::Release);
                }
            }
            self.close_parked_sessions(cx);
            cx.spawn_in(w, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let waiting = this
                    .update_in(cx, |this, w, cx| {
                        if this
                            .background_chats
                            .parked
                            .iter()
                            .any(|s| s.cli.holds_process())
                            || this.local_cli.turn.active()
                        {
                            this.close_parked_sessions(cx);
                            return true;
                        }
                        this.background_chats.closing = false;
                        if this.allow_native_close(w, cx) {
                            w.remove_window();
                        }
                        false
                    })
                    .unwrap_or(false);
                if !waiting {
                    break;
                }
            })
            .detach();
        }
        self.status = "Stopping the background chats and saving their results…".into();
        cx.notify();
        true
    }
}
