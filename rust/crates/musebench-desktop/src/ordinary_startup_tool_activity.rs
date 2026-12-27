use super::*;
use musebench_platform::process::{OrdinaryWorker, SavedToolActivityError};
include!("ordinary_startup_workspace_tools.rs");
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Activity {
    id: String,
    run: String,
    started_at: String,
    run_truncated: bool,
    title: String,
    tool: String,
    status: String,
    subject: String,
    detail: String,
    output: String,
    truncated: bool,
}
#[derive(Deserialize)]
struct Page {
    revision: String,
    offset: usize,
    more: bool,
    rows: Vec<Activity>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivityIssue { Missing, ReadFailed, Stale, Invalid }
impl ActivityIssue {
    fn message(self) -> &'static str {
        match self {
            Self::Missing => "No saved tool activity is available for this chat.",
            Self::ReadFailed => "Could not read saved tool activity. Refresh to try again.",
            Self::Stale => "The selected chat or activity revision changed. Refresh from the first page.",
            Self::Invalid => "Saved tool activity could not be displayed. Refresh to try again.",
        }
    }
}
enum ActivityResult { Page(Page), Issue(ActivityIssue) }

fn request_current(seq: u64, current: u64, same_owner: bool, selected: bool, active: bool, closing: bool, same_profile: bool) -> bool {
    seq == current && same_owner && selected && active && !closing && same_profile
}
#[derive(Default)]
pub(super) struct Pane {
    directory: Option<WorkspaceTools>,
    inline: bool,
    inline_detail: std::collections::HashSet<(String,String)>,
    request: u64,
    owner: Option<Selection>,
    owner_profile: Option<Arc<OrdinaryProfile>>,
    owner_generation: Option<String>,
    page: Option<Page>,
    loading: bool,
    issue: Option<ActivityIssue>,
    expanded: Option<usize>,
    seen: Option<(String, u64)>,
    refresh_pending: bool,
    failures_only: bool,
}
impl OrdinaryStartupView {
    pub(super) fn saved_tools_changed(
        &mut self,
        selected: &Selection,
        root: &str,
        version: u64,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.tool_activity;
        if version == 0
            || pane.owner.as_ref() != Some(selected)
            || !pane.owner_profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.saved.profile))
            || pane.owner_generation.as_ref() != Some(&self.saved.generation)
            || self.selected.as_ref() != Some(selected)
            || pane.page.as_ref().is_some_and(|p| p.offset != 0)
            || pane
                .seen
                .as_ref()
                .is_some_and(|(id, v)| id == root && *v >= version)
        {
            return;
        }
        pane.seen = Some((root.to_owned(), version));
        if pane.loading {
            pane.refresh_pending = true;
        } else {
            self.load_tool_activity(selected.clone(), 0, None, cx);
        }
    }
    pub(super) fn load_tool_activity(
        &mut self,
        owner: Selection,
        offset: usize,
        revision: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.selected.as_ref() != Some(&owner)
            || self.saved.sidebar.active.as_ref() != Some(&owner)
            || self.closing
        {
            return;
        }
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let seq = self.tool_activity.request.wrapping_add(1);
        if self.tool_activity.owner.as_ref() != Some(&owner)
            || !self.tool_activity.owner_profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.saved.profile))
            || self.tool_activity.owner_generation.as_ref() != Some(&self.saved.generation)
        {
            self.tool_activity = Pane::default();
        }
        let state = &mut self.tool_activity;
        state.request = seq;
        state.owner = Some(owner.clone());
        state.owner_profile = Some(self.saved.profile.clone());
        state.owner_generation = Some(self.saved.generation.clone());
        state.loading = true;
        state.refresh_pending = false;
        state.issue = None;
        if state.page.as_ref().is_none_or(|p| p.offset != offset) {
            state.page = None;
            state.expanded = None;
        }
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        let project = owner.project_id.clone();
        let failures_only = state.failures_only;
        let job = cx.background_executor().spawn(async move {
            let result = if failures_only {
                OrdinaryWorker::read_failed_tool_activity(profile, &project, &task, offset,
                    revision.as_deref(), Instant::now() + Duration::from_secs(8))
            } else {
                OrdinaryWorker::read_saved_tool_activity(profile, &project, &task, offset,
                    revision.as_deref(), Instant::now() + Duration::from_secs(8))
            };
            match result {
                Ok(Some(data)) => match serde_json::from_value::<Page>(data) {
                    Ok(page) => ActivityResult::Page(page),
                    Err(_) => ActivityResult::Issue(ActivityIssue::Invalid),
                },
                Ok(None) => ActivityResult::Issue(ActivityIssue::Missing),
                Err(SavedToolActivityError::Stale) => ActivityResult::Issue(ActivityIssue::Stale),
                Err(SavedToolActivityError::Read(_)) => ActivityResult::Issue(ActivityIssue::ReadFailed),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if request_current(seq, this.tool_activity.request,
                    this.tool_activity.owner.as_ref() == Some(&owner),
                    this.selected.as_ref() == Some(&owner),
                    this.saved.sidebar.active.as_ref() == Some(&owner), this.closing,
                    Arc::ptr_eq(&expected_profile, &this.saved.profile)
                        && expected_generation == this.saved.generation)
                {
                    this.tool_activity.loading = false;
                    match result {
                        ActivityResult::Page(page) => {
                            this.tool_activity.inline_detail.retain(|(run,id)|page.rows.iter().any(|r|&r.run==run && &r.id==id));
                            this.tool_activity.issue = None;
                            this.tool_activity.page = Some(page);
                        }
                        ActivityResult::Issue(issue) => { this.tool_activity.issue = Some(issue); this.tool_activity.page = None; }
                    }
                    if this.tool_activity.refresh_pending {
                        this.tool_activity.refresh_pending = false;
                        this.load_tool_activity(owner, 0, None, cx);
                    }
                    this.remeasure_activity();
                    cx.notify();
                } else if this.tool_activity.request == seq && this.tool_activity.owner.as_ref() == Some(&owner) {
                    // Selection changed or the view is closing. Discard the old
                    // result and avoid leaving a stale loading state on return.
                    this.tool_activity.loading = false;
                    this.tool_activity.owner = None;
                    this.tool_activity.page = None;
                    this.tool_activity.issue = None;
                    this.tool_activity.refresh_pending = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    #[cfg(all(test,feature="standalone",debug_assertions))]
    pub(super) fn fixture_activity(&mut self) {
        let steps=[("Read file","release.md",""),("Viewed image","welcome.png",""),
            ("Ran command","cargo check","Finished dev profile in 1.24s")];
        let rows=steps.into_iter().map(|(title,subject,output)|Activity{
            id:subject.into(),run:"sample".into(),started_at:String::new(),run_truncated:false,
            title:title.into(),tool:title.into(),status:"Completed".into(),subject:subject.into(),
            detail:String::new(),output:output.into(),truncated:false
        }).collect();
        self.tool_activity=Pane{inline:true,owner:self.selected.clone(),
            owner_profile:Some(self.saved.profile.clone()),owner_generation:Some(self.saved.generation.clone()),
            page:Some(Page{revision:"sample".into(),offset:0,more:false,rows}),
            inline_detail:[("sample".into(),"cargo check".into())].into(),..Default::default()};
    }

    pub(super) fn collapse_inline_activity(&mut self) {
        if self.tool_activity.inline {
            self.tool_activity.inline=false;
            self.tool_activity.inline_detail.clear();
            self.tool_activity.owner=None;
            self.tool_activity.page=None;
        }
    }

    pub(super) fn activity_in_history(&self)->bool {
        self.after.is_none() && self.local_cli.live_reply(&self.selected, &self.messages).is_none()
            && self.messages.last().is_some_and(|m|m.role=="assistant")
            && !self.selected.as_ref().is_some_and(|s|self.local_cli.transcript_running(s))
    }

    pub(super) fn remeasure_activity(&self) {
        let n=self.history_viewport.state.item_count();
        if n > 0 {
            let live = self.local_cli.live_reply(&self.selected, &self.messages);
            let first = live.map(|r| self.messages.len() + usize::from(r.prompt.is_some()));
            let start = first.unwrap_or_else(|| n.saturating_sub(2)).min(n - 1);
            self.history_viewport.state.remeasure_items(start..(start + 2).min(n));
        }
    }

    pub(super) fn transcript_activity(&self, cx:&mut Context<Self>)->Option<AnyElement> {
        let target=self.selected.as_ref().filter(|s|s.task_id.is_some() && Some(*s)==self.saved.sidebar.active.as_ref())?;
        let state=&self.tool_activity;
        let live = self.local_cli.live_reply(&self.selected, &self.messages);
        let running = self.local_cli.transcript_running(target) || live.is_some();
        let inline = live.as_ref().is_some_and(|r| r.inline);
        let writing = live.is_some_and(|r| !r.reply.visible().is_empty());
        let bound=state.owner.as_ref()==Some(target) && state.owner_generation.as_ref()==Some(&self.saved.generation)
            && state.owner_profile.as_ref().is_some_and(|p|Arc::ptr_eq(p,&self.saved.profile));
        let open=bound && state.inline;
        if !running && !open && !self.messages.iter().any(|m|m.turn_id.is_some() || m.role=="tool") {
            return None;
        }
        let mut line=div().w_full().min_w_0().flex().items_center().gap_1();
        let owner=target.clone();
        let label=if open {
            state.page.as_ref().filter(|p|p.offset==0 && !p.more && !p.rows.is_empty())
                .map(|p|format!("{} {}",p.rows.len(),if p.rows.len()==1{"step"}else{"steps"}))
                .unwrap_or_else(||"Activity".into())
        } else if running && !writing && !inline {
            "Working".to_owned()
        } else {"Activity".into()};
        let toggle=Button::new("ordinary.chat.activity").ghost().compact().rounded_full()
            .text_color(if open {cx.theme().foreground} else {cx.theme().muted_foreground})
            .icon(if open {ShellIcon::ChevronDown} else {ShellIcon::ChevronRight})
            .label(label.clone()).tooltip("Commands, files and other tool activity")
            .accessibility_label(format!("{} · {}",label,if open {"Collapse activity"} else {"Expand activity"}))
            .on_activate(self.closing,cx.listener(move|v,_,_,cx|{
                if v.selected.as_ref()!=Some(&owner) || v.saved.sidebar.active.as_ref()!=Some(&owner) {return;}
                if open {
                    v.collapse_inline_activity();
                } else {
                    v.tool_activity.failures_only=false;
                    v.tool_activity.page=None;
                    v.load_tool_activity(owner.clone(),0,None,cx);
                    v.tool_activity.inline=true;
                    v.tool_activity.inline_detail.clear();
                }
                v.remeasure_activity();
                cx.notify();
            }));
        line=line.child(toggle);
        // Keep the disclosure under the pointer when the first text arrives.
        // Only the trailing dots retire. Motion respects the window and OS settings.
        if running && !writing {
            line=line.child(interaction_motion::working(self.motion.animate_activity, cx));
        }
        if let Some(page)=state.page.as_ref().filter(|page|open && !page.rows.is_empty()) {
            let keys=page.rows.iter().map(|row|(row.run.clone(),row.id.clone())).collect::<std::collections::HashSet<_>>();
            let all=keys.is_subset(&state.inline_detail);
            let request=state.request;
            line=line.child(div().flex_1()).child(Button::new("ordinary.chat.steps.toggle-all").ghost().compact()
                .label(if all {"Collapse all"}else{"Expand all"})
                .on_activate(state.loading,cx.listener(move|v,_,_,cx|{
                    if v.tool_activity.request!=request || !v.tool_activity.inline {return;}
                    v.tool_activity.inline_detail.clear();
                    if !all {v.tool_activity.inline_detail.extend(keys.iter().cloned());}
                    v.remeasure_activity();
                    cx.notify();
                })));
        }
        let mut block=div().w_full().min_w_0().flex().flex_col().pb_2().gap_1()
            .text_size(px(13.)).text_color(cx.theme().muted_foreground).child(line);
        if open {
            let mut log=div().id("ordinary.chat.steps").min_w_0().max_h(px(248.)).overflow_y_scroll()
                .flex().flex_col().gap_1().rounded_xl().p_2()
                .bg(cx.theme().muted.opacity(0.38)).border_1().border_color(cx.theme().border);
            if let Some(issue)=state.issue {log=log.child(issue.message());}
            if state.loading {log=log.child("Reading activity…");}
            if let Some(page)=&state.page {
                if page.rows.is_empty() && !state.loading {
                    log=log.child(if running {"Waiting for the first tool update…"}else{"No tool activity recorded."});
                }
                for (index,row) in page.rows.iter().enumerate() {
                    let key=(row.run.clone(),row.id.clone());
                    let expanded=state.inline_detail.contains(&key);
                    let title=if row.title.is_empty(){&row.tool}else{&row.title};
                    let title=if row.subject.is_empty(){title.to_owned()}else{format!("{title} · {}",row.subject)};
                    let request=state.request;
                    log=log.child(Button::new(("ordinary.chat.step",index)).ghost().compact().w_full().justify_start()
                        .icon(if expanded {ShellIcon::ChevronDown}else{ShellIcon::ChevronRight})
                        .accessibility_label(format!("{title} · {}",row.status))
                        .child(div().flex_1().min_w_0().truncate().child(title))
                        .child(if row.status.eq_ignore_ascii_case("completed"){
                            div().text_sm().text_color(rgb(0x41be99)).child("✓")
                        }else{
                            div().text_xs().text_color(cx.theme().muted_foreground).child(row.status.clone())
                        })
                        .on_activate(false,cx.listener(move|v,_,_,cx|{
                            if v.tool_activity.request==request && v.tool_activity.inline {
                                if expanded {v.tool_activity.inline_detail.remove(&key);}
                                else {v.tool_activity.inline_detail.insert(key.clone());}
                                v.remeasure_activity();
                                cx.notify();
                            }
                        })));
                    if expanded {
                        let mut details=div().w_full().min_w_0().flex().flex_col().px_3().py_2()
                            .rounded_lg().bg(cx.theme().background).gap_1().text_color(cx.theme().foreground)
                            .font_family("Consolas").text_size(px(13.));
                        if !row.subject.is_empty(){
                            details=details.child(div().flex().items_start().gap_2()
                                .children(row.title.to_ascii_lowercase().contains("command").then(||
                                    div().text_color(cx.theme().primary).child(">")))
                                .child(div().flex_1().min_w_0().child(row.subject.clone())));
                        }
                        for value in [&row.detail,&row.output] {
                            if !value.is_empty() && value!=&row.subject {
                                details=details.child(div().text_color(cx.theme().muted_foreground).child(value.clone()));
                            }
                        }
                        if row.subject.is_empty() && row.detail.is_empty() && row.output.is_empty() {details=details.child(row.tool.clone());}
                        if row.truncated || row.run_truncated {details=details.child("Partial capture");}
                        log=log.child(details);
                    }
                }
            }
            let mut controls=div().flex().items_center().gap_1();
            let page=state.page.as_ref();
            for (id,label,offset) in [("refresh","Latest",Some(0)),
                ("back","Previous",page.and_then(|p|p.offset.checked_sub(8))),
                ("more","More",page.filter(|p|p.more).map(|p|p.offset+8))] {
                let Some(offset)=offset else {continue};
                if id=="refresh" && page.is_some_and(|p|p.offset==0 && !p.more) && state.issue.is_none() {continue;}
                let revision=page.filter(|_|id!="refresh").map(|p|p.revision.clone());
                let owner=target.clone();
                let request=state.request;
                controls=controls.child(Button::new(SharedString::from(format!("ordinary.chat.steps.{id}")))
                    .ghost().compact().label(label).on_activate(state.loading,cx.listener(move|v,_,_,cx|{
                        if v.tool_activity.request==request && v.tool_activity.inline {
                            v.tool_activity.inline_detail.clear();
                            v.load_tool_activity(owner.clone(),offset,revision.clone(),cx);
                        }
                    })));
            }
            block=block.child(log).child(controls);
        }
        Some(block.into_any_element())
    }

    pub(super) fn tool_activity_controls(&self, cx: &mut Context<Self>) -> Div {
        let mut pane = div().flex().flex_col().gap_1();
        if let Some(owner) = self.workspace_tools_target() {
            pane = pane.child(Button::new("ordinary.workspace.tools.open").label("Workspace tools")
                .on_activate(self.busy(), cx.listener(move |v, _, w, cx| v.open_workspace_tools(owner.clone(), w, cx))));
        }
        let Some(target) = self
            .selected
            .as_ref()
            .filter(|s| s.task_id.is_some() && Some(*s) == self.saved.sidebar.active.as_ref())
            .cloned()
        else {
            return pane;
        };
        let state = &self.tool_activity;
        let open = !state.inline && state.owner.as_ref() == Some(&target)
            && state.owner_profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.saved.profile))
            && state.owner_generation.as_ref() == Some(&self.saved.generation);
        let owner = target.clone();
        pane = pane.child(
            Button::new("ordinary.tools.activity")
                .label(if open {
                    "Close tool activity"
                } else {
                    "Tool activity"
                })
                .on_activate(
                    self.closing,
                    cx.listener(move |this, _, _, cx| {
                        if open {
                            this.close_saved_commands();
                            this.tool_activity.owner = None;
                            this.tool_activity.page = None;
                            cx.notify();
                        } else {
                            this.tool_activity.inline=false;
                            this.load_tool_activity(owner.clone(), 0, None, cx);
                        }
                    }),
                ),
        );
        if !open {
            return pane;
        }
        pane = pane.child(self.saved_command_controls(&target,cx));
        // Keep the retry control mounted while its read is pending so keyboard
        // focus is not dropped. Announce loading and failures as status updates.
        let status = if state.loading { Some("Reading saved tool activity…") }
            else { state.issue.map(ActivityIssue::message) };
        if let Some(message) = status {
            pane = pane.child(div().id("ordinary.tools.activity.status")
                .role(Role::Status).aria_label(message).child(message));
        }
        let refresh = target.clone();
        pane = pane.child(
            Button::new("ordinary.tools.activity.refresh")
                .label("Refresh activity")
                .on_activate(
                    false,
                    cx.listener(move |s, _, _, cx| {
                        if !s.tool_activity.loading && s.tool_activity.owner.as_ref() == Some(&refresh)
                            && s.tool_activity.owner_profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &s.saved.profile))
                            && s.tool_activity.owner_generation.as_ref() == Some(&s.saved.generation) {
                            s.load_tool_activity(refresh.clone(), 0, None, cx);
                        }
                    }),
                ),
        );
        let filter_owner = target.clone();
        let failures_only = state.failures_only;
        pane = pane.child(Button::new("ordinary.tools.activity.filter")
            .label(if failures_only { "Show all tool activity" } else { "Show failed or interrupted tools" })
            .on_activate(state.loading, cx.listener(move |s, _, _, cx| {
                if s.tool_activity.owner.as_ref() == Some(&filter_owner)
                    && s.tool_activity.failures_only == failures_only && !s.tool_activity.loading {
                    s.tool_activity.failures_only = !failures_only;
                    s.tool_activity.page = None;
                    s.tool_activity.expanded = None;
                    s.load_tool_activity(filter_owner.clone(), 0, None, cx);
                }
            })));
        if failures_only { pane = pane.child("Showing explicit failed, cancelled and interrupted states in retained activity. Earlier captures may be incomplete."); }
        if state.loading { return pane; }
        let Some(page) = state.page.as_ref() else {
            return pane;
        };
        if page.rows.is_empty() {
            return pane.child(if state.failures_only { "No matching states in the retained activity." } else { "No tool activity was saved for this chat." });
        }
        let mut previous = None;
        for (index, row) in page.rows.iter().enumerate() {
            if previous != Some(row.run.as_str()) {
                pane = pane.child(format!("Run started {}", row.started_at));
                if row.run_truncated {
                    pane = pane.child("The original run reached its activity limit.");
                }
                previous = Some(&row.run);
            }
            let mut label = if row.title.is_empty() {
                row.tool.clone()
            } else {
                row.title.clone()
            };
            if !row.subject.is_empty() {
                label.push_str(" · ");
                label.push_str(&row.subject);
            }
            label.push_str(" · ");
            label.push_str(&row.status);
            let is_expanded = state.expanded == Some(index);
            pane = pane.child(
                Button::new(SharedString::from(format!(
                    "ordinary.tools.activity.row.{index}"
                )))
                .label(label)
                .on_activate(
                    false,
                    cx.listener(move |s, _, _, cx| {
                        s.tool_activity.expanded = (!is_expanded).then_some(index);
                        cx.notify();
                    }),
                ),
            );
            if is_expanded {
                pane = pane.child(format!("{} · {}", row.tool, row.id));
                for (name, body) in [("detail", &row.detail), ("output", &row.output)] {
                    if !body.is_empty() {
                        pane = pane.child(
                            div()
                                .id(SharedString::from(format!(
                                    "ordinary.tools.activity.{name}"
                                )))
                                .role(Role::Group)
                                .aria_label(body.clone())
                                .child(body.clone()),
                        );
                    }
                }
                if row.truncated {
                    pane = pane.child("The saved output is truncated.");
                }
            }
        }
        for (show, id, label, next) in [
            (
                page.offset > 0,
                "ordinary.tools.activity.back",
                "Previous tool activity",
                page.offset.saturating_sub(8),
            ),
            (
                page.more,
                "ordinary.tools.activity.next",
                "More tool activity",
                page.offset + 8,
            ),
        ] {
            if show {
                let rev = page.revision.clone();
                let owner = target.clone();
                pane = pane.child(Button::new(id).label(label).on_activate(
                    false,
                    cx.listener(move |s, _, _, cx| {
                        s.load_tool_activity(owner.clone(), next, Some(rev.clone()), cx)
                    }),
                ));
            }
        }
        pane
    }
}

#[cfg(test)]
mod activity_outcome_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn late_or_unselected_results_are_rejected() {
        assert!(request_current(4, 4, true, true, true, false, true));
        assert!(!request_current(3, 4, true, true, true, false, true));
        assert!(!request_current(4, 4, false, true, true, false, true));
        assert!(!request_current(4, 4, true, false, true, false, true));
        assert!(!request_current(4, 4, true, true, false, false, true));
        assert!(!request_current(4, 4, true, true, true, true, true));
        assert!(!request_current(4, 4, true, true, true, false, false));
    }
    #[::core::prelude::v1::test]
    fn activity_failure_messages_do_not_claim_unverified_causes() {
        assert!(ActivityIssue::Missing.message().contains("No saved"));
        assert!(ActivityIssue::ReadFailed.message().contains("Could not read"));
        assert!(ActivityIssue::Stale.message().contains("revision changed"));
        assert!(ActivityIssue::Invalid.message().contains("could not be displayed"));
    }
}
