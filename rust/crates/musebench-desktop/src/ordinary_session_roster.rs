//! Read-only, bounded subagent roster. No row conveys control authority.
use super::*;
use gpui_kit::component::Selectable;
use musebench_core::msp_roster::{Roster, RosterRow};

const PAGE: usize = 10;
const LIMIT: usize = 256;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Filter {
    #[default]
    All,
    Active,
    Ready,
    Attention,
    Closed,
    Workflow,
}

const FILTERS: [(Filter, &str, &str); 6] = [
    (Filter::All, "all", "All"),
    (Filter::Active, "active", "Active"),
    (Filter::Ready, "ready", "Results ready"),
    (Filter::Attention, "attention", "Needs review"),
    (Filter::Closed, "closed", "Closed"),
    (Filter::Workflow, "workflow", "Workflow"),
];

impl Filter {
    fn matches(self, row: &RosterRow) -> bool {
        match self {
            Self::All => true,
            Self::Active => matches!(row.status.as_str(), "accepted" | "starting" | "running" | "closing"),
            // Result availability is a separate flag, even on closed children.
            Self::Ready => row.result_ready,
            Self::Attention => matches!(row.status.as_str(), "recoveryPending" | "manualReconciliation")
                || status(&row.status) == "Unknown"
                || (row.status == "resultReady" && !row.result_ready),
            Self::Closed => row.status == "closed",
            Self::Workflow => row.workflow,
        }
    }

    fn count(self, rows: &[RosterRow]) -> usize {
        rows.iter().filter(|row| self.matches(row)).count()
    }
}

fn counts_only(rows: &[RosterRow], time: &chrono::DateTime<chrono::Utc>) -> String {
    let counts = FILTERS.iter().map(|(filter, _, label)| format!("{label} {}", filter.count(rows)))
        .collect::<Vec<_>>().join(" · ");
    format!("Subagent snapshot · {}\n{counts}\nGroups can overlap.", time.format("%Y-%m-%d %H:%M:%S UTC"))
}

#[derive(Default)]
pub(super) struct Review {
    filter: Filter,
    hub_pending: bool,
    read_at: Option<chrono::DateTime<chrono::Utc>>,
    session: String,
    rows: Option<Vec<RosterRow>>,
    offset: usize,
    status: &'static str,
    stamp: Arc<()>,
}

fn status(value: &str) -> &'static str {
    match value {
        "accepted" => "Accepted",
        "starting" => "Starting",
        "running" => "Running",
        "resultReady" => "Result ready",
        "closing" => "Closing",
        "closed" => "Closed",
        "recoveryPending" => "Recovery pending",
        "manualReconciliation" => "Manual reconciliation",
        _ => "Unknown",
    }
}

fn page_context(offset: usize, total: usize) -> String {
    let page = offset / PAGE + 1;
    let pages = total.div_ceil(PAGE);
    format!("Page {page} of {pages} · Showing {}–{} of {total} subagents",
        offset + 1, (offset + PAGE).min(total))
}

fn row_text(index: usize, row: &RosterRow) -> String {
    let duration = row.duration_ms.map(|ms| format!(" · Duration {ms} ms"))
        .unwrap_or_else(|| " · Duration not reported".into());
    format!("Subagent {} · {} · Depth {} · Result {} · Workflow {} · Session {}{}",
        index + 1, status(&row.status), row.depth,
        if row.result_ready { "ready" } else { "not ready" },
        if row.workflow { "reported" } else { "not reported" },
        if row.has_session { "reported" } else { "not reported" }, duration)
}

fn selected(view: &OrdinaryStartupView) -> bool {
    view.section == Section::Code
        && !view.closing
        && !view.local_cli.uncertain
        && view.cli_target().as_ref().is_some_and(|target| {
            view.local_cli.owner.as_ref() == Some(target)
                && view.local_cli.live.owners.as_ref().is_some_and(|owner| {
                    target.project_id == owner.peer.opened().project
                        && target.task_id.as_deref() == Some(owner.peer.opened().task.as_str())
                })
        })
}

impl Review {
    pub(super) fn begin(&mut self, session: &str) {
        let filter = if self.session == session { self.filter } else { Filter::All };
        *self = Self {
            filter,
            session: session.into(),
            status: "Reading roster…",
            ..Default::default()
        };
    }

    pub(super) fn finish(&mut self, result: Result<Option<Roster>, ()>) -> String {
        self.stamp = Arc::new(());
        self.hub_pending = false;
        self.rows = None;
        self.read_at = None;
        self.offset = 0;
        match result {
            Ok(Some(roster)) if roster.rows.len() <= LIMIT => {
                let count = roster.rows.len();
                self.read_at = Some(chrono::Utc::now());
                self.rows = Some(roster.rows);
                self.status = "Read-only snapshot. Refresh to check for changes.";
                format!("{count} subagents reported in this snapshot.")
            }
            Ok(None) => {
                self.status = "This host did not provide a roster.";
                self.status.into()
            }
            _ => {
                self.status = "Roster could not be verified. Refresh to try again.";
                self.status.into()
            }
        }
    }

    // Filter before paging, keeping the original ordinal for display and IDs.
    fn visible(&self) -> impl Iterator<Item = (usize, &RosterRow)> {
        self.rows.iter().flatten().enumerate()
            .filter(|(_, row)| self.filter.matches(row)).skip(self.offset).take(PAGE)
    }

    fn navigate(&mut self, stamp: &Arc<()>, filter: Filter, offset: usize) -> bool {
        let Some(rows) = &self.rows else { return false };
        if !Arc::ptr_eq(stamp, &self.stamp) || !offset.is_multiple_of(PAGE)
            || (offset != 0 && offset >= filter.count(rows)) {
            return false;
        }
        self.filter = filter;
        self.offset = offset;
        self.stamp = Arc::new(());
        true
    }

    pub(super) fn current_inspection(&self, live: &Live, stamp: &Arc<()>, id: &str, rev: u64) -> bool {
        Arc::ptr_eq(stamp, &self.stamp)
            && session_mcp::current(live, &self.session)
            && self.visible().any(|(_, row)|
                row.inspection.as_ref().is_some_and(|link| link.item_id == id && link.revision == rev))
            && live.children.iter().any(|child| child.parent_session == self.session
                && child.item_id == id && child.revision == rev && child.child_session.is_some())
    }

    fn page_button(
        &self,
        id: impl Into<String>,
        label: impl Into<String>,
        filter: Filter,
        offset: usize,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let stamp = self.stamp.clone();
        let id: String = id.into();
        let label: String = label.into();
        Button::new(SharedString::from(id)).label(label).on_activate(
            false,
            cx.listener(move |view, _, window, cx| {
                if !window.is_window_active() || !window.is_visible() || !selected(view) {
                    return;
                }
                let live = &mut view.local_cli.live;
                if session_mcp::current(live, &live.roster.session)
                    && live.roster.navigate(&stamp, filter, offset) {
                    cx.notify();
                }
            }),
        )
    }

    pub(super) fn panel(
        &self,
        live: &Live,
        busy: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<gpui_kit::Stateful<Div>> {
        if self.session.is_empty() || !session_mcp::current(live, &self.session) {
            return None;
        }
        let mut panel = div()
            .id("ordinary.saved.cli.roster")
            .role(Role::Group)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("ordinary.saved.cli.roster.heading")
                    .role(Role::Heading)
                    .child("Subagent roster"),
            )
            .child(
                div()
                    .id("ordinary.saved.cli.roster.status")
                    .role(Role::Status)
                    .child(self.status),
            );
        let Some(rows) = &self.rows else {
            return Some(panel);
        };
        let read_at = self.read_at.as_ref()?;
        let stamp = self.stamp.clone();
        let dismiss_stamp = stamp.clone();
        let mut actions = div().flex().flex_wrap().gap_1()
            .child(Button::new("ordinary.saved.cli.roster.copy-counts")
                .label("Copy all counts")
                .on_activate(false, cx.listener(move |view, _, window, cx| {
                    if !window.is_window_active() || !window.is_visible() || !selected(view) { return; }
                    let live = &view.local_cli.live;
                    let roster = &live.roster;
                    if !Arc::ptr_eq(&stamp, &roster.stamp) || !session_mcp::current(live, &roster.session) { return; }
                    let (Some(rows), Some(time)) = (&roster.rows, &roster.read_at) else { return };
                    cx.write_to_clipboard(ClipboardItem::new_string(counts_only(rows, time)));
                    view.local_cli.notice = "Copied counts and snapshot time without session details.".into();
                    cx.notify();
                })))
            .child(Button::new("ordinary.saved.cli.roster.dismiss")
                .label("Dismiss snapshot")
                .on_activate(false, cx.listener(move |view, _, window, cx| {
                    if !window.is_window_active() || !window.is_visible() || !selected(view) { return; }
                    let live = &mut view.local_cli.live;
                    if !Arc::ptr_eq(&dismiss_stamp, &live.roster.stamp)
                        || !session_mcp::current(live, &live.roster.session) { return; }
                    live.roster = Review::default();
                    view.local_cli.notice = "Roster dismissed. No subagents were stopped.".into();
                    cx.notify();
                })));
        let time = read_at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S %:z").to_string();
        let summary = format!("Updated {time} · {} reported · {} results ready",
            rows.len(), Filter::Ready.count(rows));
        panel = panel.child(div().id("ordinary.saved.cli.roster.summary")
            .role(Role::Label).aria_value(summary.clone()).child(summary));
        if rows.is_empty() {
            return Some(panel.child(actions).child("No subagents reported."));
        }
        for (filter, key, label) in FILTERS {
            let count = filter.count(rows);
            if count == 0 && filter != self.filter { continue; }
            actions = actions.child(self.page_button(
                format!("ordinary.saved.cli.roster.filter.{key}"), format!("{label} ({count})"),
                filter, 0, cx).selected(self.filter == filter));
        }
        panel = panel.child(actions);
        let total = self.filter.count(rows);
        let context = if total == 0 {
            "No matches in this snapshot. Select All to see every subagent.".to_owned()
        } else {
            page_context(self.offset, total)
        };
        panel = panel.child(div().id("ordinary.saved.cli.roster.page")
            .role(Role::Status).aria_value(context.clone()).child(context));
        for (index, row) in self.visible() {
            let text = row_text(index, row);
            panel = panel.child(div().id(("ordinary.saved.cli.roster.row", index))
                .role(Role::Group).aria_label(text.clone()).child(text));
            if let Some(link) = row.inspection.as_ref().filter(|link|
                self.current_inspection(live, &self.stamp, &link.item_id, link.revision)) {
                let stamp = self.stamp.clone();
                let link = link.clone();
                panel = panel.child(Button::new(SharedString::from(format!("ordinary.saved.cli.roster.inspect-{index}")))
                    .label(format!("Inspect subagent {}", index + 1))
                    .on_activate(busy, cx.listener(move |view, _, window, cx| {
                        let live = &view.local_cli.live;
                        if window.is_window_active() && window.is_visible() && selected(view)
                            && live.roster.current_inspection(live, &stamp, &link.item_id, link.revision) {
                            view.inspect_roster_child(link.item_id.clone(), link.revision, stamp.clone(), cx);
                        }
                    })));
            }
        }
        if self.offset > 0 {
            panel = panel.child(self.page_button(
                "ordinary.saved.cli.roster.previous",
                "Previous roster page",
                self.filter,
                self.offset.saturating_sub(PAGE),
                cx,
            ));
        }
        if self.offset + PAGE < total {
            panel = panel.child(self.page_button(
                "ordinary.saved.cli.roster.next",
                "Next roster page",
                self.filter,
                self.offset + PAGE,
                cx,
            ));
        }
        Some(panel)
    }
}

impl Live {
    /// Show only counts for this verified parent. A previous roster is a
    /// snapshot, never evidence that a child is still executing now.
    pub(in crate::ordinary_startup_view::local_cli) fn project_agent_summary(
        &self, project: &str, task: &str,
    ) -> Option<String> {
        let opened = self.owners.as_ref()?.peer.opened();
        if opened.project != project || opened.task != task || !session_mcp::current(self, &opened.session_id) {
            return None;
        }
        if self.roster.session == opened.session_id {
            if let (Some(rows), Some(time)) = (&self.roster.rows, &self.roster.read_at) {
                let time = time.with_timezone(&chrono::Local).format("%b %e, %H:%M");
                return Some(format!("Roster at {time} · {} total · {} active · {} ready · {} need review",
                    rows.len(), Filter::Active.count(rows), Filter::Ready.count(rows), Filter::Attention.count(rows)));
            }
        }
        let observed = self.children.iter().filter(|child|
            child.parent_session == opened.session_id && child.role == "subagent").count();
        (observed > 0).then(|| format!("Subagent activity · {observed} observed"))
    }
}


// Project reads never send a turn or change the current chat. Only display
// allowlisted fields from the same verified connection that supplied the rows.
fn hub_binding(cli: &LocalCli, target: &Selection, attempt: u64) -> bool {
    let Some(owner) = &cli.live.owners else { return false };
    let opened = owner.peer.opened();
    cli.attempt == attempt && !cli.uncertain && cli.owner.as_ref() == Some(target)
        && target.project_id == opened.project && target.task_id.as_deref() == Some(&opened.task)
        && opened.verified_host_version() == Some(musebench_core::msp_handshake::CURRENT_VERSION)
        && session_mcp::current(&cli.live, &opened.session_id)
}

fn hub_visible(view: &OrdinaryStartupView, target: &Selection) -> bool {
    !view.closing && !view.opening && view.section == Section::Overview
        && view.overview.project == target.project_id && view.overview.ready()
        && view.overview.tab == overview::HubTab::Agents
}

impl OrdinaryStartupView {
    #[cfg(all(test,feature="standalone",debug_assertions))]
    pub(in crate::ordinary_startup_view) fn fixture_project_roster(
        &mut self, owner:&Selection, refresh:bool, cx:&mut Context<Self>
    ) -> Option<Vec<String>> {
        let cli=self.task_runtime_mut(owner)?;
        let attempt=cli.attempt;
        if !hub_binding(cli,owner,attempt) || cli.live.roster.hub_pending {return None;}
        let stamp=cli.live.roster.stamp.clone();
        let rows=cli.live.roster.rows.as_ref().map(|rows| rows.iter().map(|r|r.status.clone()).collect());
        if refresh {self.refresh_hub_roster(owner.clone(),attempt,&stamp,cx);}
        rows
    }
    fn refresh_hub_roster(&mut self, target: Selection, attempt: u64, stamp: &Arc<()>, cx: &mut Context<Self>) {
        if !hub_visible(self, &target) { return; }
        let profile = Arc::downgrade(&self.saved.profile);
        let Some(cli) = self.task_runtime_mut(&target) else { return; };
        if !hub_binding(cli,&target,attempt) || cli.transitioning() || cli.live.roster.hub_pending
            || !Arc::ptr_eq(stamp,&cli.live.roster.stamp) { return; }
        let Some(owner) = cli.live.owners.clone() else { return; };
        let peer = owner.peer.clone();
        cli.live.roster.begin(&peer.opened().session_id);
        cli.live.roster.hub_pending = true;
        let issued = cli.live.roster.stamp.clone();
        cx.notify();
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(12);
            let saved = owner.saved_until(deadline).map_err(|_| ())?;
            let opened = owner.peer.opened();
            if saved.project_id() != opened.project || saved.task_id() != opened.task
                || saved.session_id() != opened.session_id {return Err(());}
            saved.assert_current(deadline).map_err(|_| ())?;
            let response = owner.peer.roster(deadline).map_err(|_| ())?;
            saved.assert_current(deadline).map_err(|_| ())?;
            Ok::<_, ()>(response)
        });
        cx.spawn(async move |view, cx| {
            let result = read.await;
            let _ = view.update(cx, |v,cx| {
                let current = profile.ptr_eq(&Arc::downgrade(&v.saved.profile)) && hub_visible(v,&target);
                let Some(cli) = v.task_runtime_mut(&target) else {return;};
                if !Arc::ptr_eq(&issued,&cli.live.roster.stamp) {return;}
                if current && hub_binding(cli,&target,attempt)
                    && cli.live.owners.as_ref().is_some_and(|o|Arc::ptr_eq(&peer,&o.peer)) {
                    cli.live.roster.finish(result);
                } else {
                    cli.live.roster = Review::default();
                }
                cx.notify();
            });
        }).detach();
    }
}

fn project_row(index: usize, row: &RosterRow) -> String {
    let mut label = format!("Agent {} · {}",index+1,status(&row.status));
    if row.result_ready && row.status != "resultReady" { label.push_str(" · Result ready"); }
    if row.workflow { label.push_str(" · Workflow"); }
    if row.depth > 1 { label.push_str(&format!(" · Level {}",row.depth)); }
    if let Some(ms) = row.duration_ms {
        label.push_str(&format!(" · {}m {:02}s",ms/60_000,(ms/1000)%60));
    }
    label
}

impl LocalCli {
    pub(in crate::ordinary_startup_view::local_cli) fn hub_roster(
        &self, owner: &Selection, cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Div> {
        let attempt = self.attempt;
        if !hub_binding(self,owner,attempt) {return None;}
        let review = &self.live.roster;
        let task = owner.task_id.as_ref()?;
        let target = owner.clone();
        let stamp = review.stamp.clone();
        let button = Button::new(SharedString::from(format!("hub.roster.refresh.{task}")))
            .ghost().icon(ShellIcon::RefreshCw)
            .label(if review.hub_pending {"Reading agents…"} else {"Refresh agents"})
            .on_activate(self.transitioning() || review.hub_pending,cx.listener(move|v,_,w,cx|{
                if w.is_window_active() && w.is_visible() {
                    v.refresh_hub_roster(target.clone(),attempt,&stamp,cx);
                }
            }));
        let mut header = div().flex().items_center().flex_wrap().gap_1().child(button);
        let mut panel = div().flex().flex_col().gap_1().pl_2().pb_3();
        if review.session != self.live.owners.as_ref()?.peer.opened().session_id {
            return Some(panel.child(header));
        }
        let Some(rows) = &review.rows else {
            return Some(panel.child(header.child(div().text_sm().text_color(cx.theme().muted_foreground).child(review.status))));
        };
        if rows.is_empty() {return Some(panel.child(header).child("No subagents reported."));}
        let control = |key: &str,label:String,filter:Filter,offset:usize,cx:&mut Context<OrdinaryStartupView>| {
            let target = owner.clone();
            let stamp = review.stamp.clone();
            Button::new(SharedString::from(format!("hub.roster.{key}.{task}"))).ghost().label(label)
                .on_activate(false,cx.listener(move|v,_,_,cx|{
                    if !hub_visible(v,&target) {return;}
                    if let Some(cli) = v.task_runtime_mut(&target) {
                        if hub_binding(cli,&target,attempt) && cli.live.roster.navigate(&stamp,filter,offset) {
                            cx.notify();
                        }
                    }
                }))
        };
        for (filter,key,label) in FILTERS {
            let count = filter.count(rows);
            if count != 0 || filter == review.filter {
                header = header.child(control(key,format!("{label} ({count})"),filter,0,cx).selected(filter==review.filter));
            }
        }
        panel=panel.child(header);
        let count=review.filter.count(rows);
        if count==0 {return Some(panel.child("No agents match this filter."));}
        for (index,row) in review.visible() {
            let color=if Filter::Attention.matches(row) {cx.theme().primary} else {cx.theme().muted_foreground};
            panel=panel.child(div().text_sm().text_color(color).child(project_row(index,row)));
        }
        if count>PAGE {
            let mut pager=div().flex().gap_2().items_center().child(page_context(review.offset,count));
            if review.offset>0 {pager=pager.child(control("prev","Previous".into(),review.filter,review.offset-PAGE,cx));}
            if review.offset+PAGE<count {pager=pager.child(control("next","Next".into(),review.filter,review.offset+PAGE,cx));}
            panel=panel.child(pager);
        }
        Some(panel)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample(index: usize) -> RosterRow {
        RosterRow {
            depth: 1,
            status: if index % 2 == 0 { "running" } else { "closed" }.into(),
            result_ready: index % 2 == 1,
            duration_ms: Some(1234567),
            workflow: index % 4 == 0,
            has_session: true,
            inspection: Some(musebench_core::msp_roster::RosterInspectionTarget {
                item_id: format!("sensitive-item-{index}"),
                revision: 987654,
            }),
        }
    }

    #[::core::prelude::v1::test]
    fn roster_filters_before_paging_and_invalidates_previous_controls() {
        let mut review = Review::default();
        review.begin("session-one");
        review.finish(Ok(Some(Roster { rows: (0..101).map(sample).collect() })));
        let initial = review.stamp.clone();
        assert!(review.navigate(&initial, Filter::Ready, 0));
        assert!(!review.navigate(&initial, Filter::All, 0));
        let ready = review.stamp.clone();
        assert!(!review.navigate(&ready, Filter::Ready, 50));
        assert!(!review.navigate(&ready, Filter::Ready, 1));
        assert!(review.navigate(&ready, Filter::Ready, 40));
        let indices = review.visible().map(|(index, row)| {
            assert_eq!(row.inspection.as_ref().unwrap().item_id, format!("sensitive-item-{index}"));
            index
        }).collect::<Vec<_>>();
        assert_eq!(indices, [81, 83, 85, 87, 89, 91, 93, 95, 97, 99]);
        let last = review.stamp.clone();
        review.begin("session-one");
        review.finish(Ok(Some(Roster { rows: vec![sample(0)] })));
        assert_eq!(review.visible().count(), 0);
        assert!(!review.navigate(&last, Filter::All, 0));
        review.begin("session-two");
        review.finish(Ok(Some(Roster { rows: vec![sample(0)] })));
        assert_eq!(review.visible().count(), 1);
        review.finish(Err(()));
        assert!(review.read_at.is_none() && review.visible().next().is_none());
    }

    #[::core::prelude::v1::test]
    fn roster_counts_allowlist_aggregates_without_echoing_host_data() {
        let mut rows: Vec<_> = (0..6).map(sample).collect();
        for (row, value) in rows.iter_mut().zip(["accepted", "closing", "recoveryPending",
            "manualReconciliation", "resultReady", "private-host-value"]) {
            row.status = value.into();
        }
        let at = chrono::DateTime::from_timestamp(0, 0).unwrap();
        assert_eq!(counts_only(&rows, &at), concat!(
            "Subagent snapshot · 1970-01-01 00:00:00 UTC\n",
            "All 6 · Active 2 · Results ready 3 · Needs review 4 · Closed 0 · Workflow 2\n",
            "Groups can overlap."
        ));
    }

    #[::core::prelude::v1::test]
    fn project_rows_are_anonymous_and_refresh_rejects_prior_page_controls() {
        let mut row=sample(2);
        row.status="private status".into();
        let label=project_row(2,&row);
        assert_eq!(label,"Agent 3 · Unknown · 20m 34s");
        let mut review=Review::default();
        review.begin("session");
        review.hub_pending=true;
        let previous=review.stamp.clone();
        review.finish(Err(()));
        assert!(!review.hub_pending);
        assert!(!Arc::ptr_eq(&previous,&review.stamp));
        assert!(review.rows.is_none());
    }

    #[::core::prelude::v1::test]
    fn roster_refresh_discards_old_rows_and_rejects_oversized_snapshot() {
        let mut review = Review::default();
        review.begin("one");
        let row = RosterRow {
            depth: 1,
            status: "private".into(),
            result_ready: false,
            duration_ms: None,
            workflow: false,
            has_session: false,
            inspection: None,
        };
        review.finish(Ok(Some(Roster {
            rows: vec![row.clone()],
        })));
        assert_eq!(status(&row.status), "Unknown");
        assert_eq!(page_context(10, 21), "Page 2 of 3 · Showing 11–20 of 21 subagents");
        let text = row_text(10, &row);
        assert!(text.starts_with("Subagent 11 · Unknown"));
        assert!(text.contains("Duration not reported"));
        assert!(!text.contains("private"));
        review.begin("two");
        assert!(review.rows.is_none());
        review.finish(Ok(Some(Roster {
            rows: vec![row; LIMIT + 1],
        })));
        assert!(review.rows.is_none());
    }
}
