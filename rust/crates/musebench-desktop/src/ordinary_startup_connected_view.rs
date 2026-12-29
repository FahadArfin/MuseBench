use super::*;
use super::super::catalog_ui::{self,Model};
use musebench_platform::ordinary_profile::{ColdComposerError,PrimaryModelOptions};
include!("ordinary_startup_model_options.rs");
include!("ordinary_connected_run_controls.rs");
#[path = "ordinary_child_overview.rs"]
pub(super) mod child_overview;

#[derive(Deserialize)]
pub(super) struct Catalog {
    source: String,
    models: Vec<Model>,
    #[serde(skip)]
    token:Arc<()>,
}

enum ReadRequest {
    Access,
    Inventory,
    Roster,
    Models,
    ModelOptions,
    Inspection(String, u64, Option<Arc<()>>),
    Receipts,
}
enum ReadView {
    Access(String),
    Models(Catalog,Option<Arc<PrimaryModelOptions>>),
    Receipts(Vec<SavedChildReceipt>),
    Inventory(Option<(Inventory, String)>),
    Roster(Option<musebench_core::msp_roster::Roster>),
    Inspection(String, u64, ChildInspectionView),
}

// Receipt status describes command admission, not completion of child work.
fn child_receipt_guidance(status: &str) -> &'static str {
    match status {
        "accepted" => "Muse accepted the request. Check the child for its current state and result.",
        "rejected" => "Muse declined the request. Review the child’s current state before deciding what to do next.",
        "submitting" => "The request is being submitted; its outcome is not yet confirmed. Review the child and refresh recorded requests before further action.",
        "unknown" => "The request outcome is unconfirmed. Review the child’s current state and refresh recorded requests before further action. Do not assume the request failed.",
        _ => "Request status is unavailable. Review the child’s current state and refresh recorded requests before further action.",
    }
}

// This summary reads retained local state only; it never probes a provider.
fn monitor_gate(binding: bool, selected: bool, recovering: bool, closed: bool, active_turn: bool) -> &'static str {
    if !binding || !selected { "Session binding is not current. Reopen the connection review." }
    else if closed { "The session has stopped. Reconnect before reading its capabilities." }
    else if recovering { "Session recovery is required before reading connected tool servers." }
    else if active_turn { "An owned turn is active. Model changes require an idle session." }
    else { "Session binding is current and no owned turn is active. Capability reads still require review." }
}

// A delayed inspection belongs to the child session selected when it began.
fn inspection_session_matches(requested: &str, current: Option<&str>, returned: Option<&str>) -> bool {
    !requested.is_empty() && current == Some(requested)
        && returned.is_none_or(|session| session == requested)
}

// Inventory is read-only, but still belongs to one selected, verified peer.
fn inventory_read_current(section_code:bool, closing:bool, uncertain:bool, selected:bool, binding:bool, recovering:bool, stopped:bool) -> bool {
    section_code && !closing && !uncertain && selected && binding && !recovering && !stopped
}

// None also covers a disabled, non-live or unreadable gate. Do not claim
// that the session never held a grant from this lossy observation.
fn workspace_monitor(verified: bool, toolset: Option<musebench_core::workspace_mcp::Toolset>) -> &'static str {
    if !verified { return "Workspace tools: current grant not verified for this view."; }
    match toolset {
        Some(musebench_core::workspace_mcp::Toolset::Navigation) => "Workspace tools: navigation grant retained for this connection.",
        Some(musebench_core::workspace_mcp::Toolset::Analysis) => "Workspace tools: navigation and analysis grant retained for this connection.",
        None => "Workspace tools: no active toolset reported, or status unavailable.",
    }
}

impl OrdinaryStartupView {
    pub(super) fn inspect_roster_child(&mut self, item: String, rev: u64, stamp: Arc<()>, cx: &mut Context<Self>) {
        self.read_connected(ReadRequest::Inspection(item, rev, Some(stamp)), cx);
    }

    fn read_connected(&mut self, request: ReadRequest, cx: &mut Context<Self>) {
        if self.local_cli.running {
            return;
        }
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        let selected_task = self.cli_target().and_then(|target| target.task_id);
        let model_request=matches!(&request,ReadRequest::Models|ReadRequest::ModelOptions);
        if model_request && (self.section!=Section::Code || self.closing || self.local_cli.uncertain
            || owner.needs_recovery || owner.owned_turn.is_some() || owner.peer.terminal().is_some()
            || self.cli_target().as_ref().is_none_or(|target|
                self.local_cli.owner.as_ref()!=Some(target) || target.project_id!=owner.peer.opened().project
                    || target.task_id.as_deref()!=Some(owner.peer.opened().task.as_str()))) {
            return;
        }
        if matches!(&request, ReadRequest::Roster)
            && owner.peer.opened().verified_host_version() != Some(musebench_core::msp_handshake::CURRENT_VERSION) { return; }
        let inspection = match &request {
            ReadRequest::Inspection(id, rev, stamp) => {
                let Some(target) = self.cli_target() else { return; };
                let opened = owner.peer.opened();
                if self.section != Section::Code || self.closing || self.local_cli.uncertain
                    || self.local_cli.owner.as_ref() != Some(&target)
                    || target.project_id != opened.project || target.task_id.as_deref() != Some(opened.task.as_str())
                    || !session_mcp::current(&self.local_cli.live, &opened.session_id)
                    || stamp.as_ref().is_some_and(|stamp| !self.local_cli.live.roster
                        .current_inspection(&self.local_cli.live, stamp, id, *rev))
                    || !self.local_cli.live.children.iter().any(|c|
                        c.item_id == *id && c.revision == *rev && c.parent_session == opened.session_id)
                { return; }
                let Some(child_session) = self.local_cli.live.children.iter().find_map(|child|
                    (child.item_id == *id && child.revision == *rev && child.parent_session == opened.session_id)
                        .then_some(child.child_session.as_deref()).flatten()
                ).filter(|session| !session.is_empty()).map(str::to_owned) else { return; };
                self.local_cli.live.inspection = None;
                Some((target, owner.peer.clone(), stamp.clone(), id.clone(), *rev, child_session))
            }
            _ => None,
        };
        let inventory_target = if matches!(&request, ReadRequest::Inventory | ReadRequest::Roster) {
            let target=self.cli_target();
            let selected=target.as_ref().is_some_and(|target| self.local_cli.owner.as_ref()==Some(target)
                && target.project_id==owner.peer.opened().project && target.task_id.as_deref()==Some(owner.peer.opened().task.as_str()));
            if !inventory_read_current(self.section==Section::Code,self.closing,self.local_cli.uncertain,selected,
                owner.peer.opened().verified_binding(),owner.needs_recovery,
                self.local_cli.live.stopped.is_some() || owner.peer.terminal().is_some()) {return;}
            target
        } else {None};
        let inventory_session = matches!(&request, ReadRequest::Inventory | ReadRequest::Roster)
            .then(|| owner.peer.opened().session_id.clone());
        let inventory_peer = inventory_session.as_ref().map(|_| owner.peer.clone());
        let roster_request = matches!(&request, ReadRequest::Roster);
        if let Some(session) = &inventory_session {
            if owner.needs_recovery || self.local_cli.live.stopped.is_some() { return; }
            if roster_request { self.local_cli.live.roster.begin(session); }
            else { self.local_cli.live.servers.begin(session); }
        }
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        self.local_cli.notice = match request {
            ReadRequest::Access => "Verifying execution access with this Muse session…",
            ReadRequest::Inspection(..) => "Reading child session…",
            ReadRequest::Receipts => "Reading saved child requests…",
            ReadRequest::Inventory => "Reading connected tool servers…",
            ReadRequest::Roster => "Reading subagent roster…",
            ReadRequest::ModelOptions => "Reading model choices for the selected chat…",
            ReadRequest::Models => "Reading models from the connected Muse session…",
        }
        .into();
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(12);
            let mut saved = owner.saved_until(deadline).map_err(|_| ProcessError::Rejected)?;
            saved
                .assert_current(deadline)
                .map_err(|_| ProcessError::Rejected)?;
            let value = match request {
                ReadRequest::Access => {
                    if selected_task.as_deref() != Some(saved.task_id()) { return Err(ProcessError::Rejected); }
                    ReadView::Access(saved.retained_access(&owner.peer, deadline)?.confirm(deadline)?.session_id)
                }
                ReadRequest::Inspection(item, rev, _) => {
                    let result = saved.retained_child_inspection(&owner.peer, &item, rev, deadline)?.inspect(deadline)?;
                    ReadView::Inspection(item, rev, result)
                }
                ReadRequest::Inventory => {
                    let service = saved.retained_code(&owner.peer, deadline)?;
                    let inventory = service.read_mcp_snapshot(
                        selected_task.as_deref().ok_or(ProcessError::Rejected)?,
                        &owner.peer.opened().session_id, deadline,
                    )?;
                    ReadView::Inventory(inventory)
                }
                ReadRequest::Roster => ReadView::Roster(owner.peer.roster(deadline)?),
                ReadRequest::Models => {
                    let catalog = saved.retained_models(&owner.peer, deadline)?.refresh(deadline)?;
                    ReadView::Models(
                        serde_json::from_value(catalog).map_err(|_| ProcessError::Rejected)?,None,
                    )
                }
                ReadRequest::ModelOptions => {
                    let options=saved.review_primary_model_options(&owner.peer,deadline).map_err(|_|ProcessError::Rejected)?;
                    let catalog=serde_json::from_value(options.catalog().clone()).map_err(|_|ProcessError::Rejected)?;
                    ReadView::Models(catalog,Some(Arc::new(options)))
                }
                ReadRequest::Receipts => ReadView::Receipts(
                    saved
                        .child_receipts(deadline)
                        .map_err(|_| ProcessError::Rejected)?,
                ),
            };
            saved
                .assert_current(deadline)
                .map_err(|_| ProcessError::Rejected)?;
            Ok::<_, ProcessError>(value)
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                let selected_current=inventory_target.as_ref().is_some_and(|target|
                    this.section==Section::Code && !this.closing && !this.local_cli.uncertain
                    && this.cli_target().as_ref()==Some(target) && this.local_cli.owner.as_ref()==Some(target));
                let inspection_current = inspection.as_ref().is_none_or(|(target, peer, stamp, id, rev, child_session)| {
                    let live = &this.local_cli.live;
                    let current_session = live.children.iter().find(|child|
                        child.item_id == *id && child.revision == *rev
                            && child.parent_session == peer.opened().session_id
                    ).and_then(|child| child.child_session.as_deref());
                    let returned_session = match &result {
                        Ok(ReadView::Inspection(returned_id, returned_rev, details))
                            if returned_id == id && returned_rev == rev => Some(details.session_id.as_str()),
                        _ => None,
                    };
                    let response_matches = !matches!(&result, Ok(ReadView::Inspection(..)))
                        || returned_session.is_some();
                    inspection_session_matches(child_session, current_session, returned_session)
                        && response_matches && this.section == Section::Code && !this.closing && !this.local_cli.uncertain
                        && this.cli_target().as_ref() == Some(target) && this.local_cli.owner.as_ref() == Some(target)
                        && target.project_id == peer.opened().project
                        && target.task_id.as_deref() == Some(peer.opened().task.as_str())
                        && live.owners.as_ref().is_some_and(|owner| Arc::ptr_eq(&owner.peer, peer))
                        && session_mcp::current(live, &peer.opened().session_id)
                        && stamp.as_ref().is_none_or(|stamp| matches!(&result,
                            Ok(ReadView::Inspection(id, rev, _)) if live.roster.current_inspection(live, stamp, id, *rev)))
                });
                let Some(cli)=this.connection_runtime_mut(attempt) else {return;};
                cli.running = false;
                if !inspection_current {
                    cli.live.inspection = None;
                    cli.notice = "Child session could not be verified. Refresh before inspecting again.".into();
                    cx.notify();
                    return;
                }
                if let Some(session) = inventory_session.as_deref() {
                    if !selected_current || !session_mcp::current(&cli.live, session)
                        || !cli.live.owners.as_ref().is_some_and(|current| inventory_peer.as_ref()
                            .is_some_and(|expected| Arc::ptr_eq(&current.peer, expected))) {
                        if roster_request { cli.live.roster = Default::default(); }
                        else { cli.live.servers = Default::default(); }
                        cli.notice = if roster_request { "The session changed. Refresh the roster after reconnecting." } else { "The session changed. Read MCP servers again after reconnecting." }.into();
                    } else {
                        if roster_request {
                            let response = match result { Ok(ReadView::Roster(value)) => Ok(value), _ => Err(()) };
                            cli.notice = cli.live.roster.finish(response);
                            cx.notify();
                            return;
                        }
                        let response = match result {
                            Ok(ReadView::Inventory(value)) => Ok(value),
                            _ => Err(()),
                        };
                        cli.notice = cli.live.servers.finish(response);
                    }
                    cx.notify();
                    return;
                }
                cli.notice = match result {
                    Ok(ReadView::Access(id)) => format!("Verified Full access for session {id}. Muse still requests human approval."),
                    Ok(ReadView::Models(catalog,options)) => {
                        cli.live.model_options=options;
                        cli.live.model_choice=None;
                        let count = catalog.models.len();
                        let source = catalog.source.clone();
                        cli.live.model_browse.refresh(&catalog.source);
                        cli.live.models = Some(catalog);
                        format!("{count} models · {source}")
                    }
                    Ok(ReadView::Receipts(rows)) => {
                        let count = rows.len();
                        cli.live.receipts = Some(rows);
                        cli.live.receipt_page = 0;
                        cli.live.receipt_body = None;
                        format!("{count} recorded child requests.")
                    }
                    Ok(ReadView::Inspection(id, rev, text))
                        if cli.live
                            .children
                            .iter()
                            .any(|c| c.item_id == id && c.revision == rev
                                && c.child_session.as_deref() == Some(text.session_id.as_str())) =>
                    {
                        cli.live.inspection = Some((id, rev, text));
                        cli.live.history_page = 0;
                        "Child session inspected.".into()
                    }
                    _ if model_request=>{
                        cli.live.model_options=None;
                        cli.live.model_choice=None;
                        if let Some(catalog)=cli.live.models.take(){cli.live.model_browse.refresh(&catalog.source);}
                        "The current model catalog could not be verified. Read models again before comparing or choosing a model.".into()
                    }
                    _ => "Muse could not verify the current session or the selected item.".into(),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view::local_cli) fn connected_muse_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Div {
        let live = &self.local_cli.live;
        let busy = self.local_cli.running;
        let inventory_attempt = self.local_cli.attempt;
        let inventory_visible=self.agent_inventory_visible();
        let roster_supported = live.owners.as_ref().is_some_and(|owner|
            owner.peer.opened().verified_host_version() == Some(musebench_core::msp_handshake::CURRENT_VERSION));
        let mut panel = div()
            .id("ordinary.saved.cli.live")
            .flex()
            .flex_col()
            .max_h(px(320.))
            .overflow_y_scroll()
            .gap_2()
            .child(
                div()
                    .id("ordinary.saved.cli.live-heading")
                    .role(Role::Heading)
                    .child("Connected Muse session"),
            )
            .child(
                div()
                    .id("ordinary.saved.cli.live-notice")
                    .role(Role::Status)
                    .aria_label(self.local_cli.notice.clone())
                    .child(self.local_cli.notice.clone()),
            )
            .children(self.discovery_session_controls(cx))
            .children(live.owners.as_ref().and_then(|owner| {
                let peer=owner.peer.clone();
                let grant=peer.workspace_toolset()?;
                let label=match grant {
                    musebench_core::workspace_mcp::Toolset::Navigation=>"Workspace navigation enabled",
                    musebench_core::workspace_mcp::Toolset::Analysis=>"Workspace navigation and analysis enabled",
                };
                Some(div().flex().flex_wrap().gap_2().child(label)
                    .child(Button::new("ordinary.saved.cli.revoke-workspace")
                        .label("Turn off workspace tools")
                        .on_activate(false,cx.listener(move |this,_,_,cx|{
                            if this.local_cli.live.owners.as_ref().is_some_and(|current| std::sync::Arc::ptr_eq(&current.peer,&peer)) {
                                peer.disable_workspace_tools();
                                this.local_cli.notice="Workspace tools are off for this connection. Other Muse permissions are unchanged.".into();
                                cx.notify();
                            }
                        }))))
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("ordinary.saved.cli.live-tools")
                            .label(live.servers.button_label(live))
                            .on_activate(
                                busy || !inventory_visible,
                                cx.listener(move |this, _, _, cx| {
                                    if this.local_cli.attempt == inventory_attempt {
                                        this.read_connected(ReadRequest::Inventory, cx)
                                    }
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.cli.roster-refresh")
                            .label("Refresh subagent roster")
                            .on_activate(busy || !inventory_visible || !roster_supported, cx.listener(move |this, _, window, cx| {
                                if window.is_window_active() && window.is_visible() && this.local_cli.attempt == inventory_attempt {
                                    this.read_connected(ReadRequest::Roster, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("ordinary.saved.cli.verify-access").label("Verify current access")
                            .on_activate(busy, cx.listener(|this, _, _, cx| this.read_connected(ReadRequest::Access, cx))),
                    )
                    .child(
                        Button::new("ordinary.saved.cli.models")
                            .label("Read session models")
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, _, cx| {
                                    if this.local_cli.attempt==inventory_attempt {this.read_connected(ReadRequest::Models, cx)}
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.cli.child-requests")
                            .label("Review child requests")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| {
                                    this.read_connected(ReadRequest::Receipts, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.cli.disconnect")
                            .label("Disconnect Muse")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, w, cx| this.disconnect_muse(false, w, cx)),
                            ),
                    ),
            );
        if !roster_supported { panel = panel.child("Subagent roster requires a verified supported host version."); }
        if let Some(owner) = live.owners.as_ref() {
            let opened = owner.peer.opened();
            let selected = self.cli_target().as_ref().is_some_and(|target|
                self.local_cli.owner.as_ref() == Some(target) && target.project_id == opened.project
                    && target.task_id.as_deref() == Some(opened.task.as_str()));
            let bound = opened.verified_binding();
            let stopped = live.stopped.is_some() || owner.peer.terminal().is_some();
            let gate = monitor_gate(bound, selected, owner.needs_recovery, stopped, owner.owned_turn.is_some());
            let workspace_verified = bound && selected && !stopped && !owner.needs_recovery;
            let toolset = if workspace_verified { owner.peer.workspace_toolset() } else { None };
            let workspace = workspace_monitor(workspace_verified, toolset);
            let mcp = live.servers.monitor_status(&opened.session_id, bound && selected && !stopped && !owner.needs_recovery);
            panel = panel.child(div().id("ordinary.saved.cli.monitor").role(Role::Group)
                .aria_label("Local session monitoring").child("Local session monitoring")
                .child(gate).child(workspace).child(mcp)
                .child("These are local observations. Model access and external tool availability are not established."));
        }

        panel = self.connection_image_controls(panel, cx);
        if let Some(owner)=live.owners.as_ref().filter(|o|!o.needs_recovery && live.stopped.is_none() && self.cli_target().is_some_and(|t|t.project_id==o.peer.opened().project && t.task_id.as_ref()==Some(&o.peer.opened().task))) {
            if let Some(text)=live.retry.as_ref().filter(|r|r.is_current(&owner.peer,owner.owned_turn.as_deref())).and_then(|r|r.text()) {
                panel=panel.child(div().id("ordinary.saved.cli.retry").role(Role::Status)
                    .aria_label(text.clone()).child(text));
            }
        }
        if let Some(owner) = live.owners.as_ref().filter(|o| live.stopped.is_none()
            && self.cli_target().is_some_and(|t| t.project_id == o.peer.opened().project
                && t.task_id.as_ref() == Some(&o.peer.opened().task))) {
            let summary = &owner.peer.opened().resume_summary;
            let progress = owner.peer.restored_queue();
            let displayed: Vec<_> = summary.queued.iter().enumerate().map(|(i, text)| {
                let state = progress.get(i).map(|v| v.label()).unwrap_or("Checking");
                let note = progress.get(i).and_then(|row| row.finish_notice)
                    .map(|notice| format!(" · {notice}")).unwrap_or_default();
                let state = format!("{state}{note}");
                match progress.get(i).and_then(|row| row.answer.as_deref()) {
                    Some(answer) => format!("{state} · {text}\n{answer}"),
                    None => format!("{state} · {text}"),
                }
            }).collect();
            for (id, heading, rows) in [
                ("ordinary.saved.cli.restored-queue", "Restored Muse queue", &displayed),
                ("ordinary.saved.cli.pruned-children", "Child sessions removed at checkpoint", &summary.pruned),
            ] {
                if rows.is_empty() { continue; }
                let mut section = div().id(id).flex().flex_col().gap_1()
                    .max_h(px(160.)).overflow_y_scroll()
                    .child(div().id(SharedString::from(format!("{id}-heading"))).role(Role::Heading).child(heading));
                for (index, text) in rows.iter().enumerate() {
                    section = section.child(format!("{}. {text}", index + 1));
                }
                panel = panel.child(section);
            }
            if owner.peer.restored_queue_held() {
                panel = panel.child(div().id("ordinary.saved.cli.queue-hold").role(Role::Status).child(
                    "You can save drafts while Muse handles its queue. Sending resumes once Muse confirms each outcome."
                ));
            }
            if summary.omitted_children != 0 {
                panel = panel.child(format!("{} additional child sessions omitted.", summary.omitted_children));
            }
        }
        panel = panel.child(self.connected_run_controls(cx)).child(self.primary_turn_controls(cx));
        panel = self.connected_prompt_controls(panel, cx);
        panel = panel.child(self.steering_controls(cx)).child(self.connected_fork_controls(cx));
        panel = panel.child(self.compaction_controls(cx));
        panel = panel.child(self.recent_context_controls(cx));
        if live.owners.as_ref().is_some_and(|owner|!owner.needs_recovery && owner.owned_turn.is_none()) {
            panel=panel.child(Button::new("ordinary.saved.cli.choose-model").label("Choose model and reasoning")
                .on_activate(busy||self.navigation.writing||self.closing,cx.listener(move |v,_,_,cx|{if v.local_cli.attempt==inventory_attempt{v.read_connected(ReadRequest::ModelOptions,cx);}})));
        }
        if (self.local_cli.uncertain || live.owners.as_ref().is_some_and(|owner|owner.needs_recovery))
            && (live.models.is_some() || live.model_options.is_some()) {
            panel=panel.child(div().id("ordinary.saved.cli.model-stale").role(Role::Status)
                .child("Earlier model information is hidden while this connection needs recovery. Review the saved session, then read model choices again after reconnecting."));
        }
        if let Some(options) = live.model_options.as_ref().filter(|_|self.model_metadata_owner_current()) {
            panel = panel.child(format!("Saved for next request · {} · {} effort",
                options.model().unwrap_or("Default model"), options.reasoning()));
            if let Some(catalog) = &live.models {
                let status = saved_model_compatibility(&catalog.models, options.model(), options.reasoning());
                panel = panel.child(div().id("ordinary.saved.cli.model-compatibility")
                    .role(Role::Status).aria_label(status.clone()).child(status));
            }
        }
        if let Some(catalog) = live.models.as_ref().filter(|_|self.model_metadata_owner_current()) {
            let attempt=self.local_cli.attempt;
            let token=catalog.token.clone();
            let dispatch=move |v:&mut OrdinaryStartupView,action,w:&mut Window,cx:&mut Context<Self>|
                v.connected_catalog_action(attempt,&token,action,w,cx);
            let browse=&live.model_browse;
            let blocked=busy || !self.model_catalog_current(attempt,&catalog.token);
            let visible=browse.visible(&catalog.models,cx);
            let offset=browse.offset.min(visible.len().saturating_sub(1)/8*8);
            panel=panel.child(browse.header(&catalog.models,"ordinary.live.catalog",blocked,8,dispatch.clone(),cx));
            for index in visible.into_iter().skip(offset).take(8) {
                let model=&catalog.models[index];
                let default=if model.is_default{" | default"}else{""};
                let context=model.context_limit.map(|n|format!("{n} context tokens")).unwrap_or_else(||"Context limit unknown".into());
                let efforts=if model.efforts.is_empty(){"Reasoning efforts not reported".into()}else{model.efforts.join(", ")};
                let line=format!("{} ({}){default} | {context} | {efforts}",model.label,model.id);
                let row_id=SharedString::from(format!("ordinary.live.catalog.row.{}",model.id));
                panel=panel.child(div().id(row_id.clone()).accessibility_id(row_id).role(Role::Label).aria_value(line.clone()).child(line));
                panel=panel.child(browse.row_actions(model,"ordinary.live.catalog",blocked,dispatch.clone(),cx));
                panel=self.choose_connected_model(panel,model,blocked,cx);
                if !model.description.is_empty(){panel=panel.child(model.description.clone());}
            }
        }
        if let Some(rows) = &live.receipts {
            for (slot, receipt) in rows.iter().rev().skip(live.receipt_page * 8).take(8).enumerate() {
                let mut line = format!(
                    "{} · {} · {} · {}",
                    receipt.item_id, receipt.action, receipt.status, receipt.command_id
                );
                if let Some(reason) = &receipt.reason {
                    line.push_str(" · ");
                    line.push_str(reason);
                }
                if let (Some(id), Some(number)) = (&receipt.child_id, receipt.attempt) {
                    line.push_str(&format!(" · child {id}, attempt {number}"));
                }
                panel = panel.child(line)
                    .child(div().id(("ordinary.child.receipt.status", slot)).role(Role::Status)
                        .child(child_receipt_guidance(&receipt.status)));
                if let Some(body) = &receipt.body {
                    let command = receipt.command_id.clone();
                    let expanded = live.receipt_body.as_ref() == Some(&command);
                    panel = panel.child(
                        Button::new(SharedString::from(format!(
                            "ordinary.saved.cli.receipt.body.{command}"
                        )))
                        .label(if expanded {
                            "Hide recorded text"
                        } else {
                            "Read recorded text"
                        })
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                this.local_cli.live.receipt_body =
                                    (!expanded).then(|| command.clone());
                                cx.notify();
                            }),
                        ),
                    );
                    if expanded {
                        panel = panel.child(body.clone());
                    }
                }
            }
            if live.receipt_page > 0 {
                panel = panel.child(
                    Button::new("ordinary.saved.cli.previous-requests")
                        .label("Newer requests")
                        .on_activate(
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.live.receipt_page =
                                    this.local_cli.live.receipt_page.saturating_sub(1);
                                cx.notify();
                            }),
                        ),
                );
            }
            if (live.receipt_page + 1) * 8 < rows.len() {
                panel = panel.child(
                    Button::new("ordinary.saved.cli.next-requests")
                        .label("Older requests")
                        .on_activate(
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.live.receipt_page += 1;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        if inventory_visible {
            panel = panel.children(live.servers.panel(live, cx));
            panel = panel.children(live.roster.panel(live, busy, cx));
        }
        if inventory_visible && live.children.iter().any(|t|t.role=="subagent") {
            panel=panel.child(self.room_button(cx));
        }
        self.child_panel(panel,inventory_visible,false,cx)
    }
    pub(in crate::ordinary_startup_view) fn summary_agents(&self) -> Vec<String> {
        if !self.agent_inventory_visible() { return Vec::new(); }
        let mut counts = std::collections::BTreeMap::new();
        for child in self.local_cli.live.children.iter().filter(|t| t.role == "subagent") {
            *counts.entry(child_overview::status(child)).or_insert(0usize) += 1;
        }
        counts.into_iter().map(|(state, count)| format!("{count} {}", state.to_lowercase())).collect()
    }
    pub(in crate::ordinary_startup_view) fn room_button(&self,cx:&mut Context<Self>)->Button{
        Button::new("open.agent.room").label("Agent room").on_activate(false,cx.listener(|v,_,_,cx|{
            v.local_cli.live.room_open=true;v.local_cli.live.office=true;cx.notify();
        }))
    }
    pub(in crate::ordinary_startup_view) fn agent_inventory_visible(&self)->bool{
        let live=&self.local_cli.live;
        let inventory_visible = self.section==Section::Code && !self.closing && !self.local_cli.uncertain
            && self.cli_target().as_ref().is_some_and(|target| self.local_cli.owner.as_ref()==Some(target)
                && live.owners.as_ref().is_some_and(|owner| target.project_id==owner.peer.opened().project
                    && target.task_id.as_deref()==Some(owner.peer.opened().task.as_str())
                    && session_mcp::current(live,&owner.peer.opened().session_id)));
        inventory_visible
    }
    pub(in crate::ordinary_startup_view) fn room_available(&self)->bool{
        self.agent_inventory_visible() && self.local_cli.live.children.iter().any(|t|t.role=="subagent")
    }
    pub(in crate::ordinary_startup_view) fn room_visible(&self)->bool{
        self.local_cli.live.room_open && self.room_available()
    }
    pub(in crate::ordinary_startup_view) fn room_view(&self,cx:&mut Context<Self>)->Div{
        let panel=div().id("agent.room.scroll").size_full().overflow_y_scroll().flex().flex_col().gap_2().px_3().pb_4()
            .child(div().flex().flex_shrink_0().items_center().child(Button::new("close.agent.room").ghost().compact().icon(ShellIcon::ArrowLeft).label("Back to chat").on_activate(false,cx.listener(|v,_,_,cx|{
                v.local_cli.live.room_open=false;cx.notify();
            }))));
        self.child_panel(panel,self.room_available(),true,cx).size_full()
    }
    fn agent_actions(&self, index: usize, room: bool, busy: bool, inventory_visible: bool, cx: &mut Context<Self>) -> Div {
        let live = &self.local_cli.live;
        let target = &live.children[index];
        let id = target.item_id.clone();
        let rev = target.revision;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1();
        if !room {
            row = row.child(format!(
                "{} · {} · {} · revision {rev}",
                target.role, id, target.status
            ));
        }
        if target.workflow_ended {
            row = row.child("Workflow ended · read only");
        }
        if target.child_session.is_some() {
            let item = id.clone();
            let expected_target = self.cli_target();
            let expected_peer = live.owners.as_ref().map(|owner| owner.peer.clone());
            row = row.child(
                Button::new(SharedString::from(format!(
                    "ordinary.saved.cli.inspect-{index}"
                )))
                .compact().rounded_full().icon(ShellIcon::MessageSquare).label("View chat")
                .on_activate(
                    busy || !inventory_visible,
                    cx.listener(move |this, _, window, cx| {
                        if !window.is_window_active() || !window.is_visible()
                            || expected_target.is_none() || this.cli_target() != expected_target
                            || !this.local_cli.live.owners.as_ref().is_some_and(|owner|
                                expected_peer.as_ref().is_some_and(|peer| Arc::ptr_eq(&owner.peer, peer)))
                        { return; }
                        if let Some(child)=this.local_cli.live.children.iter().find(|t|t.item_id==item && t.revision==rev){
                            this.local_cli.live.office_selection=Some((child.parent_session.clone(),item.clone()));
                            this.local_cli.live.history_page=0;
                        } else { return; }
                        this.read_connected(ReadRequest::Inspection(item.clone(), rev, None), cx)
                    }),
                ),
            );
        }
        self.child_control_buttons(row, target, index, busy, cx)
    }
    fn child_panel(&self,mut panel:Stateful<Div>,inventory_visible:bool,expanded:bool,cx:&mut Context<Self>)->Div{
        let live=&self.local_cli.live;
        let busy=self.local_cli.running;
        let floors=child_overview::floors(live);
        let current=live.page.min(floors.len().saturating_sub(1));
        let floor=floors.get(current);
        if expanded { panel = panel.children(child_overview::overview(self,&floors,current,cx)); }
        if !expanded && !live.children.is_empty() {
            panel = panel.child(div().id("ordinary.saved.cli.resume-notice").role(Role::Label)
                .child("Resume child is unavailable. Reopen is a separate action and does not resume an existing run."));
        }
        let mut selected_desk = None;
        if expanded && inventory_visible {
            if let Some((floor, selected)) = floor.and_then(|f|child_overview::floor(self,f,cx)) {
                panel = panel.child(floor);
                selected_desk = Some(selected);
            }
        }
        for &index in floor.into_iter().flat_map(|f|f.indices.iter()) {
            if selected_desk == Some(index) {
                panel = panel.child(child_overview::assignment(&live.children[index], cx));
            } else if selected_desk.is_none() || live.children[index].role != "subagent" {
                panel = panel.child(self.agent_actions(index, false, busy, inventory_visible, cx));
            }
        }
        if !expanded && current > 0 {
            panel = panel.child(
                Button::new("ordinary.saved.cli.previous-children")
                    .label("Previous child items")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.local_cli.live.page = this.local_cli.live.page.saturating_sub(1);
                            this.local_cli.live.office_selection=None;
                            this.local_cli.live.inspection=None;
                            cx.notify();
                        }),
                    ),
            );
        }
        if !expanded && current+1 < floors.len() {
            panel = panel.child(
                Button::new("ordinary.saved.cli.next-children")
                    .label("More child items")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.local_cli.live.page += 1;
                            this.local_cli.live.office_selection=None;
                            this.local_cli.live.inspection=None;
                            cx.notify();
                        }),
                    ),
            );
        }
        if live.child_text.is_some() {
            panel = panel.child(self.child_message_editor(busy, cx));
        }
        if let Some((item, rev, action)) = &live.read_review {
            let reviewed = (item.clone(), *rev, action.clone());
            if let Some(body) = action.body() {
                panel = panel.child(format!("Message · {body}"));
            }
            if let Some((id, number)) = action.workflow_attempt() {
                panel = panel.child(format!("Workflow child {id} · attempt {number}"));
            }
            panel = panel
                .child(div().child(format!(
                    "Confirm {} for {item} · revision {rev}?",
                    child_controls::action_label(action.action())
                )))
                .child(div().flex().flex_shrink_0().items_center().gap_2().child(
                    Button::new("ordinary.saved.cli.confirm-result")
                        .rounded_full().label("Confirm")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                // Never confirm a newer review through an older button.
                                if this.local_cli.live.read_review.as_ref() == Some(&reviewed) {
                                    this.request_child_result(cx);
                                }
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.cli.cancel-result")
                        .label("Cancel")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.live.read_review = None;
                                cx.notify();
                            }),
                        ),
                ));
        }
        if let Some((_, _, details)) = live.inspection.as_ref().filter(|(id, rev, details)|
            inventory_visible && floor.is_some_and(|f| f.indices.iter().any(|&j|live.children[j].item_id==*id && selected_desk.is_none_or(|s|s==j))) && live.children.iter().any(|child| child.item_id == *id
                && child.revision == *rev && child.child_session.as_deref() == Some(details.session_id.as_str()))) {
            let mut info = div()
                .id("ordinary.saved.cli.child-inspection")
                .flex()
                .flex_col()
                .flex_shrink_0().rounded_xl().border_1().border_color(cx.theme().border)
                .p_3().gap_2()
                .child(div().flex().items_center().gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Agent chat"))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground)
                        .child(details.status.clone().unwrap_or_default())));
            let mut activity = Vec::new();
            if let Some(running) = details.model_turn_running {
                activity.push(if running { "Model turn running" } else { "No model turn running" }.to_owned());
            }
            for (count, label) in [
                (details.queued_inputs, "Queued inputs"),
                (details.delivered_inputs, "Delivered inputs"),
                (details.pruned_subagents, "Children removed at checkpoint"),
            ] {
                if let Some(n) = count { activity.push(format!("{label} {n}")); }
            }
            if !activity.is_empty() {
                info = info.child(format!("At inspection · {}", activity.join(" · ")));
            }
            if let Some(model) = &details.model {
                info = info.child(format!("Model {model}"));
            }
            if let Some(provider) = &details.provider {
                info = info.child(format!("Provider {provider}"));
            }
            if let Some([input, output, total]) = details.tokens {
                info = info.child(format!(
                    "Tokens · {input} input · {output} output · {total} total"
                ));
            }
            if !details.available {
                info = info.child(
                    details
                        .reason
                        .clone()
                        .unwrap_or_else(|| "Muse did not provide this history.".into()),
                );
            } else {
                info = info.child(format!(
                    "{} history items · {}",
                    details.total, details.mode
                ));
                for entry in details.items.iter().skip(live.history_page * 8).take(8) {
                    let label = entry.tool.as_deref().unwrap_or(&entry.kind);
                    info = info.child(div().flex().flex_col().gap_1().py_2()
                        .border_t_1().border_color(cx.theme().border)
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground).child(label.to_owned()))
                        .child(format!("{}{}", entry.text, if entry.shortened { "…" } else { "" })));
                }
                if details.omitted > 0 {
                    info = info.child(format!(
                        "{} further history items omitted.",
                        details.omitted
                    ));
                }
                if live.history_page > 0 {
                    info = info.child(
                        Button::new("ordinary.saved.cli.previous-child-history")
                            .label("Previous activity")
                            .on_activate(
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.local_cli.live.history_page =
                                        this.local_cli.live.history_page.saturating_sub(1);
                                    cx.notify();
                                }),
                            ),
                    );
                }
                if (live.history_page + 1) * 8 < details.items.len() {
                    info = info.child(
                        Button::new("ordinary.saved.cli.next-child-history")
                            .label("More activity")
                            .on_activate(
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.local_cli.live.history_page += 1;
                                    cx.notify();
                                }),
                            ),
                    );
                }
            }
            panel = panel.child(info);
        }
        div().child(panel)
    }
}

#[cfg(test)]
mod monitor_tests {
    use super::{monitor_gate, workspace_monitor, inventory_read_current, inspection_session_matches};
    #[::core::prelude::v1::test]
    fn delayed_inspection_rejects_changed_or_missing_child_session() {
        assert!(inspection_session_matches("child-a", Some("child-a"), Some("child-a")));
        assert!(inspection_session_matches("child-a", Some("child-a"), None));
        assert!(!inspection_session_matches("child-a", Some("child-b"), Some("child-a")));
        assert!(!inspection_session_matches("child-a", Some("child-b"), Some("child-b")));
        assert!(!inspection_session_matches("child-a", None, Some("child-a")));
        assert!(!inspection_session_matches("child-a", Some("child-a"), Some("child-b")));
        assert!(!inspection_session_matches("", Some(""), Some("")));
    }
    #[::core::prelude::v1::test]
    fn inventory_requires_current_bound_session_and_selection() {
        assert!(inventory_read_current(true,false,false,true,true,false,false));
        for values in [(false,false,false,true,true,false,false),(true,true,false,true,true,false,false),
            (true,false,true,true,true,false,false),(true,false,false,false,true,false,false),
            (true,false,false,true,false,false,false),(true,false,false,true,true,true,false),
            (true,false,false,true,true,false,true)] {
            assert!(!inventory_read_current(values.0,values.1,values.2,values.3,values.4,values.5,values.6));
        }
    }
    #[::core::prelude::v1::test]
    fn workspace_monitor_keeps_absent_and_unverified_states_uncertain() {
        use musebench_core::workspace_mcp::Toolset;
        assert!(workspace_monitor(false, Some(Toolset::Navigation)).contains("not verified"));
        let absent = workspace_monitor(true, None);
        assert!(absent.contains("status unavailable"));
        assert!(!absent.contains("no workspace grant retained"));
        assert!(workspace_monitor(true, Some(Toolset::Navigation)).contains("navigation grant retained"));
        assert!(workspace_monitor(true, Some(Toolset::Analysis)).contains("navigation and analysis"));
    }

    #[::core::prelude::v1::test]
    fn local_monitor_refuses_to_claim_readiness_for_stale_or_blocked_owner() {
        assert!(monitor_gate(false, true, false, false, false).contains("not current"));
        assert!(monitor_gate(true, false, false, false, false).contains("not current"));
        assert!(monitor_gate(true, true, true, false, false).contains("recovery"));
        assert!(monitor_gate(true, true, false, true, false).contains("stopped"));
        assert!(monitor_gate(true, true, false, false, true).contains("active"));
        assert!(monitor_gate(true, true, false, false, false).contains("still require review"));
    }
}
