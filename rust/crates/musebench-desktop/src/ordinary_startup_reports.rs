use super::*;
use musebench_platform::ordinary_profile::{
    OrdinarySavedReports, SavedReportContent as Content, SavedReportPage as Page,
    SavedReportRequest as Request, SavedReportView as View,
};

#[derive(Default)]
pub(super) struct ReportPanel {
    from_summary:bool,
    quick_files:Option<usize>,
    quick_remaining:bool,
    quick_more:bool,
    owner: Option<Selection>,
    request: Option<Request>,
    page: Option<Page>,
    notice: String,
    run_page: usize,
    browser: Option<ChangeBrowser>,
    listing: Option<Page>,
    reply: Option<reply_actions::ReplyTarget>,
    run_note: Option<RunNote>,
    read_ticket: Option<Arc<()>>,
    editor_ticket: Option<Arc<()>>,
}

// Only the tab can change in place. A different file, source revision, or
// recheck always drops the old page before the new read.
fn same_file_tab(previous: Option<&Request>, next: &Request) -> bool {
    matches!((previous, next), (
        Some(Request::File { run, revision, path, view, .. }),
        Request::File { run: r, revision: rev, path: p, view: tab, .. }
    ) if (run, revision, path) == (r, rev, p) && view != tab)
}

fn report_read_current(current: Option<&Arc<()>>, expected:&Arc<()>) -> bool {
    current.is_some_and(|ticket|Arc::ptr_eq(ticket,expected))
}
fn version_request(run: &str, revision: &str, path: &str, view: View, page: usize) -> Request {
    Request::File {
        run: run.into(),
        revision: revision.into(),
        path: path.into(),
        view,
        page,
    }
}
fn paged(request: &Request, page: usize) -> Request {
    match request {
        Request::Runs { .. } => Request::Runs { page },
        Request::Files { run, .. } => Request::Files {
            run: run.clone(),
            page,
        },
        Request::File {
            run,
            revision,
            path,
            view,
            ..
        } => version_request(run, revision, path, *view, page),
    }
}
include!("ordinary_file_changes_browser.rs");
include!("ordinary_quick_diff.rs");
include!("ordinary_file_diff_lines.rs");
include!("ordinary_saved_run_review.rs");
#[cfg(all(test,feature="standalone",debug_assertions))]
impl ReportPanel{
    pub(super) fn has_reply_capture(&self,run_id:&str)->bool{
        matches!(self.request.as_ref(),Some(Request::Files{run,..}) if run==run_id) &&
            matches!(self.page.as_ref(),Some(Page::Files{revision,..}) if revision.len()==64)
    }
}
impl OrdinaryStartupView {
    pub(super) fn open_summary_file(&mut self,run:&str,revision:&str,path:&str,w:&mut Window,cx:&mut Context<Self>){
        if self.report_owner().is_none() || self.chat_selection_busy() || self.closing {return;}
        self.reports.from_summary=true;
        self.read_bound_report(Request::Files{run:run.into(),page:0},None,Some((revision.into(),path.into())),w,cx);
    }
    pub(super) fn summary_diff_visible(&self)->bool{
        self.reports.from_summary && self.reports.request.is_some()
            && self.reports.owner.is_some() && self.reports.owner==self.report_owner()
    }
    fn report_owner(&self) -> Option<Selection> {
        self.selected
            .clone()
            .filter(|v| Some(v) == self.saved.sidebar.active.as_ref() && v.task_id.is_some())
    }
    fn read_saved_report(&mut self, request: Request, w: &mut Window, cx: &mut Context<Self>) {
        let reply = match &request {
            Request::Files { run, .. } | Request::File { run, .. } => self.reports.reply.clone()
                .filter(|r| r.turn.as_ref() == Some(run) && self.reports.owner == self.selected),
            _ => None,
        };
        self.read_bound_report(request,reply,None,w,cx);
    }
    pub(super) fn read_reply_changes(&mut self,target:reply_actions::ReplyTarget,w:&mut Window,cx:&mut Context<Self>){
        if self.report_owner().is_none() || self.chat_selection_busy() || self.closing {return;}
        if let Some(run)=target.turn.clone(){
            self.reports.from_summary=true;
            self.summary=None;
            self.read_bound_report(Request::Files{run,page:0},Some(target),None,w,cx);
        }
    }
    fn read_bound_report(&mut self,request:Request,target:Option<reply_actions::ReplyTarget>,
        open: Option<(String, String)>, w:&mut Window,cx:&mut Context<Self>){
        let Some(owner) = self.report_owner() else {
            return;
        };
        if self.chat_selection_busy() || self.closing {
            return;
        }
        match &request {
            Request::Runs { page } => {
                self.reports.run_page = *page;
                self.reports.browser = None;
                self.reports.listing = None;
            }
            Request::Files { .. } => {
                self.reports.browser = None;
                self.reports.listing = None;
            }
            Request::File { run, revision, path, .. } => {
                if !self.reports.browser.as_ref().is_some_and(|b| b.owner == owner
                    && b.capture.as_ref().is_some_and(|(id, rev)| id == run && rev == revision)
                    && b.selected.is_some_and(|i| b.index.files.get(i).is_some_and(|f| &f.path == path))) { return; }
                if matches!(self.reports.page, Some(Page::Files { .. })) {
                    self.reports.listing = self.reports.page.take();
                }
            }
        }
        self.reports.reply = target.clone();
        self.reports.editor_ticket = None;
        self.reports.quick_files=None;
        if matches!(request, Request::Files{..}) {self.reports.quick_more=false;self.reports.quick_remaining=false;}
        // Keep the last verified page paired with its original tab while a
        // sibling view loads. The read ticket and existing action locks still
        // apply. Publish the next tab and content together, or clear on error.
        let switching_tab = self.reports.from_summary
            && self.reports.owner.as_ref() == Some(&owner)
            && matches!(self.reports.page, Some(Page::File { .. }))
            && same_file_tab(self.reports.request.as_ref(), &request);
        self.reports.owner = Some(owner.clone());
        let next_tab = if switching_tab {
            self.reports.notice.clear();
            Some(request.clone())
        } else {
            self.reports.request = Some(request.clone());
            self.reports.page = None;
            self.reports.notice = "Reading the saved run…".into();
            None
        };
        let read_ticket=Arc::new(());
        self.reports.read_ticket=Some(read_ticket.clone());
        self.loading = true;
        let profile = self.saved.profile.clone();
        let full = self.reports.browser.as_ref().is_some_and(|b| b.full_context);
        let project = owner.project_id.clone();
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let op = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(6);
            let mut result = match &request {
                Request::Files { run, .. } => OrdinarySavedReports::file_index(
                    profile.clone(), &project, &task, run, deadline),
                _ => OrdinarySavedReports::read(profile.clone(), &project, &task, &request, deadline),
            }?;
            if target.is_some_and(|r|!r.matches(profile,&task,Instant::now()+READ_BUDGET)) {
                return Err(musebench_platform::ordinary_profile::ColdComposerError::Stale);
            }
            let mut index = None;
            let mut selected = None;
            if let (Request::Files { run, .. }, Page::Files { revision, items, .. }) = (&request, &mut result) {
                if let Some((expected, path)) = open {
                    if expected != *revision || revision.is_empty() {
                        return Err(musebench_platform::ordinary_profile::ColdComposerError::Stale);
                    }
                    selected = Some(items.iter().position(|r| r.path == path)
                        .ok_or(musebench_platform::ordinary_profile::ColdComposerError::Stale)?);
                }
                if !revision.is_empty() {
                    let marks = items.iter().enumerate().filter_map(|(i, row)| row.reviewed.then_some(i))
                        .collect::<BTreeSet<_>>();
                    index = Some(((run.clone(), revision.clone()), ChangeIndex::capture(std::mem::take(items)), marks));
                }
            }
            let mut measured = None;
            if let (Request::File { page, .. }, Page::File { content, item, .. }) =
                (&request, &mut result)
            {
                if let Content::Comparison { before, after } = content {
                    let (text, pages, counts) = summarize_diff(before, after, *page, full);
                    if let Some((a, d, approximate, _)) = counts.as_ref().map(|s| s.counts) {
                        item.counts = Some((a, d));
                        item.approximate = approximate;
                    }
                    measured = counts;
                    *content = Content::TextPage { text, pages };
                }
            }
            Ok::<_, musebench_platform::ordinary_profile::ColdComposerError>((result, index, measured, selected))
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=op.await;
            let _=this.update_in(cx,|this,w,cx|{
                if !report_read_current(this.reports.read_ticket.as_ref(),&read_ticket) {
                    // A closed or replaced panel must not be repopulated by an
                    // earlier result. A replacement read owns its loading state.
                    if this.reports.read_ticket.is_none() { this.loading=false; }
                    cx.notify();
                    return;
                }
                this.reports.read_ticket=None;
                this.loading=false;
                if let Some(request) = next_tab {
                    this.reports.request = Some(request);
                    this.reports.page = None;
                }
                if this.report_owner().as_ref()==Some(&owner) {
                    match result{
                        Ok((page, index, measured, selected))=>{
                            if let Some((capture, rows, marks)) = index {
                                let mut browser = ChangeBrowser::new(owner, Some(capture), rows, w, cx);
                                browser.reviewed = marks;
                                browser.rebuild(false);
                                this.reports.browser = Some(browser);
                            } else if let Some(browser) = this.reports.browser.as_mut() {
                                if let Some(i) = browser.selected {
                                    if let Page::File { item, .. } = &page {
                                        if item.reviewed { browser.reviewed.insert(i); }
                                        else { browser.reviewed.remove(&i); }
                                        browser.rebuild(true);
                                    }
                                    browser.record_counts(i, measured);
                                }
                            }
                            this.reports.page=Some(page);
                            this.reports.notice.clear();
                            if let Some((key, i)) = selected.and_then(|i| this.reports.browser.as_ref().map(|b| (b.key, i))) {
                                this.change_action(key, ChangeAction::Open(i), w, cx);
                            }
                        }
                        Err(_)=>{this.reports.notice="The saved report or its source content could not be verified. Reopen the run to refresh.".into();}
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn report_action(
        &self,
        id: String,
        label: String,
        request: Request,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let owner = self.report_owner();
        let key = self.reports.browser.as_ref().map(|b| b.key);
        Button::new(SharedString::from(id))
            .label(label)
            .on_activate(
                busy,
                cx.listener(move |this, _, w, cx| {
                    if this.report_owner() == owner && this.reports.browser.as_ref().map(|b| b.key) == key {
                        this.read_saved_report(request.clone(), w, cx);
                    }
                }),
            )
    }
    pub(super) fn saved_report_controls(&self, cx: &mut Context<Self>) -> Div {
        let busy=self.chat_selection_busy() || self.closing;
        let outer = div().flex().flex_col().gap_2();
        let Some(owner) = self.report_owner() else {
            return outer;
        };
        let visible = self.reports.owner.as_ref() == Some(&owner) && self.reports.request.is_some();
        let mut list = outer.child(
            Button::new("ordinary.saved.reports.open")
                .label(if visible {
                    "Hide run changes"
                } else {
                    "Review run changes"
                })
                .on_activate(
                    busy,
                    cx.listener(move |this, _, w, cx| {
                        if visible {
                            this.reports = ReportPanel::default();
                            cx.notify();
                        } else {
                            this.read_saved_report(Request::Runs { page: 0 }, w, cx);
                        }
                    }),
                ),
        );
        if !visible {
            return list;
        }
        let request = self.reports.request.as_ref().unwrap();
        if !matches!(request, Request::Runs { .. }) {
            list = list.child(self.report_action(
                "ordinary.saved.reports.runs".into(),
                "Back to runs".into(),
                Request::Runs {
                    page: self.reports.run_page,
                },
                busy,
                cx,
            ));
        }
        if let Request::File { .. } = request {
            let key = self.reports.browser.as_ref().map(|b| b.key);
            list = list.child(Button::new("ordinary.saved.reports.files").label("Back to captured files")
                .on_activate(busy, cx.listener(move |v, _, _, cx| {
                    let Some(b) = v.reports.browser.as_ref().filter(|b| Some(b.key) == key && Some(&b.owner) == v.selected.as_ref())
                        else { return };
                    let Some((run, _)) = &b.capture else { return };
                    v.reports.request = Some(Request::Files { run: run.clone(), page: 0 });
                    v.reports.page = v.reports.listing.take();
                    v.reports.notice.clear();
                    cx.notify();
                })));
        }
        let mut tools = div().flex().flex_wrap().gap_2();
        let mut page_number = 0;
        let mut page_count = 1;
        let mut facts = String::new();
        let mut body = String::new();
        match (request, self.reports.page.as_ref()) {
            (Request::Runs { page }, Some(Page::Runs { items, pages })) => {
                page_number = *page;
                page_count = *pages;
                if items.is_empty() {
                    facts = "This chat has no saved runs.".into();
                }
                for (i, run) in items.iter().enumerate() {
                    let title = if run.prompt.is_empty() {
                        run.id.as_str()
                    } else {
                        &run.prompt
                    };
                    tools = tools.child(self.report_action(
                        format!("ordinary.saved.reports.run.{i}"),
                        format!("{title} · {} · {}", run.status, run.time),
                        Request::Files {
                            run: run.id.clone(),
                            page: 0,
                        },
                        busy,
                        cx,
                    ));
                }
            }
            (
                Request::Files { run, .. },
                Some(Page::Files { status, scope_note, .. }),
            ) => {
                facts = status.clone();
                if let Some(note) = scope_note {
                    facts.push_str(&format!(" · {note}"));
                }
                list = list.child(self.report_action("ordinary.saved.reports.reload".into(),
                    "Refresh this capture".into(), Request::Files { run: run.clone(), page: 0 }, busy, cx));
                if let Some(browser) = &self.reports.browser {
                    list = list.child("Files captured before and after this prompt. Other tools may also have changed them.")
                        .child(self.change_browser_panel(browser, busy, cx));
                }
            }
            (
                Request::File {
                    run,
                    revision,
                    path,
                    page,
                    view,
                },
                Some(Page::File {
                    item,
                    before_hash,
                    after_hash,
                    content,
                }),
            ) => {
                facts = format!("{} · {}", item.path, item.status);
                if let Some((a, d)) = item.counts {
                    facts.push_str(&format!(
                        " · +{a} −{d}{}",
                        if item.approximate {
                            " (approximate)"
                        } else {
                            ""
                        }
                    ));
                }
                for (mode, label, id) in [
                    (View::Changes, "Changed lines", "changes"),
                    (View::Before, "Before this run", "before"),
                    (View::After, "After this run", "after"),
                ] {
                    tools = tools.child(self.report_action(
                        format!("ordinary.saved.reports.side.{id}"),
                        label.into(),
                        version_request(run, revision, path, mode, 0),
                        busy || mode == *view,
                        cx,
                    ));
                }
                let selected = match view {
                    View::Before => before_hash.as_deref(),
                    View::After => after_hash.as_deref(),
                    View::Changes => None,
                };
                if let Some(hash) = selected {
                    facts.push_str(&format!(" · SHA-256 {hash}"));
                }
                match content {
                    Content::Message(s) => body = s.clone(),
                    Content::TextPage { text, pages } => {
                        body = if text.is_empty() {
                            "(Empty file)".into()
                        } else {
                            text.clone()
                        };
                        page_number = *page;
                        page_count = *pages;
                    }
                    _ => (),
                }
                if let Some(browser) = &self.reports.browser {
                    if let Some(i) = browser.selected {
                        list = list.child(self.change_file_actions(browser, i, &body, *view, page_count, busy, cx));
                        list = list.child(self.run_feedback_controls(browser, i, item, *view, busy, cx));
                    }
                }
            }
            _ => (),
        }
        if !self.reports.notice.is_empty() {
            facts = self.reports.notice.clone();
        }
        if !facts.is_empty() {
            list = list.child(
                div()
                    .id("ordinary.saved.reports.status")
                    .role(Role::Status)
                    .aria_label(facts.clone())
                    .child(facts),
            );
        }
        list = list.child(tools);
        if !body.is_empty() {
            let path = match request { Request::File { path, .. } => path.as_str(), _ => "" };
            let mut display = comparison_text_with_whitespace("ordinary.saved.reports.body", path, &body,
                matches!(request, Request::File { view: View::Changes, .. }),
                self.reports.browser.as_ref().is_some_and(|b| b.show_whitespace && b.diff_rows.is_some()), cx);
            if let Some(b) = &self.reports.browser {
                display = b.track_diff_scroll(display);
            }
            list = list.child(display);
        }
        if page_count > 1 {
            let nav = div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(self.report_action(
                    "ordinary.saved.reports.first".into(), "First page".into(),
                    paged(request, 0), busy || page_number == 0, cx,
                ))
                .child(self.report_action(
                    "ordinary.saved.reports.prev".into(),
                    "Previous page".into(),
                    paged(request, page_number.saturating_sub(1)),
                    busy || page_number == 0,
                    cx,
                ))
                .child(format!("Page {} of {page_count}", page_number + 1))
                .child(self.report_action(
                    "ordinary.saved.reports.next".into(),
                    "Next page".into(),
                    paged(request, page_number + 1),
                    busy || page_number + 1 >= page_count,
                    cx,
                ))
                .child(self.report_action(
                    "ordinary.saved.reports.last".into(), "Last page".into(),
                    paged(request, page_count - 1), busy || page_number + 1 >= page_count, cx,
                ));
            list = list.child(nav);
        }
        list
    }
}

#[cfg(test)]
mod report_read_ticket_tests {
    use super::{report_read_current, same_file_tab, version_request, View};

    #[::core::prelude::v1::test]
    fn only_same_file_tab_transitions_keep_the_verified_page() {
        let old = version_request("r", "rev", "src/lib.rs", View::Changes, 0);
        let tab = version_request("r", "rev", "src/lib.rs", View::After, 0);
        assert!(same_file_tab(Some(&old), &tab));
        assert!(!same_file_tab(None, &tab));
        for next in [
            old.clone(),
            version_request("r", "rev", "src/lib.rs", View::Changes, 1),
            version_request("r2", "rev", "src/lib.rs", View::After, 0),
            version_request("r", "rev2", "src/lib.rs", View::After, 0),
            version_request("r", "rev", "src/main.rs", View::After, 0),
        ] {
            assert!(!same_file_tab(Some(&old), &next));
        }
    }

    use std::sync::Arc;
    #[::core::prelude::v1::test]
    fn only_same_live_read_can_publish_into_review_panel() {
        let original=Arc::new(());
        let same=original.clone();
        let replacement=Arc::new(());
        assert!(report_read_current(Some(&same),&original));
        assert!(!report_read_current(Some(&replacement),&original));
        assert!(!report_read_current(None,&original));
    }
}

#[cfg(all(test,feature="standalone",debug_assertions))]
impl OrdinaryStartupView {
    pub(super) fn fixture_cycle_version(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        let Some(Request::File { run,revision,path,view,page:0 })=&self.reports.request else {panic!("expected first page")};
        let Some(Page::File{item,content:Content::TextPage{text,..},..})=&self.reports.page else {panic!("expected saved text")};
        assert_eq!(path,"src/ordinary_chat_summary.rs");
        assert_eq!(&item.path,path);
        let old = text.contains("Summary · Ctrl+Shift+S");
        let new = text.contains("Summary · Ctrl+.");
        let next=match view {
            View::Changes=>{assert!(old && new);View::Before}
            View::Before=>{assert!(old && !new);View::After}
            View::After=>{assert!(!old && new);View::Changes}
        };
        let previous = self.reports.request.clone();
        self.read_saved_report(version_request(run, revision, path, next, 0),w,cx);
        assert!(self.reports.read_ticket.is_some() && self.loading);
        assert!(self.reports.request == previous && matches!(self.reports.page, Some(Page::File { .. })));
        assert!(self.quick_editor_target().is_none(), "editor must wait for the verified view");
    }
    pub(super) fn fixture_toggle_review_tools(&mut self,cx:&mut Context<Self>){
        self.reports.quick_more=!self.reports.quick_more;
        cx.notify();
    }
    pub(super) fn fixture_next_page(&mut self,cx:&mut Context<Self>){
        let b=self.reports.browser.as_ref().expect("change browser");
        assert_eq!(b.matched.len(), 18);
        assert_eq!((b.totals.added, b.totals.removed, b.totals.binary, b.totals.unknown), (55, 12, 1, 0));
        self.show_review_files(Some(b.key), Some(1), cx);
        assert_eq!(self.reports.quick_files, Some(1));
    }
    pub(super) fn fixture_filter_remaining(&mut self,cx:&mut Context<Self>){
        let b=self.reports.browser.as_ref().expect("change browser");
        assert_eq!(b.reviewed.len(),1);
        self.set_remaining_filter(b.key, true,cx);
        assert!(self.reports.quick_remaining);
    }
    pub(super) fn fixture_recheck(&mut self, w:&mut Window,cx:&mut Context<Self>){
        let check=self.reports.request.clone().unwrap();
        self.read_saved_report(check, w,cx);
    }
    pub(super) fn fixture_review_blocked(&self){
        let Some(Page::File{item,content:Content::TextPage{text,..},..})=&self.reports.page else {panic!("expected saved diff")};
        assert!(!text.is_empty());
        assert!(!item.reviewed && item.review_token.is_none());
        assert!(item.review_block.is_some_and(|reason|reason.contains("changed after")));
    }
    pub(super) fn fixture_review_change(&mut self, reviewed:bool, w:&mut Window,cx:&mut Context<Self>) {
        assert!(self.summary_diff_visible());
        let b=self.reports.browser.as_ref().expect("change browser");
        let i=b.selected.unwrap();
        let Some(Page::File{item,content:Content::TextPage{text,..},..})=&self.reports.page else {panic!("expected text diff")};
        assert!(text.contains("+ ") && text.contains("- "));
        assert!(item.review_token.is_some(),"{:?}",item.review_block);
        assert_eq!(b.reviewed.contains(&i),reviewed,"{}",self.reports.notice);
        if reviewed {
            assert!(!self.workspace_shortcut(&Keystroke::parse("shift-f7").unwrap(),w,cx));
            assert!(self.workspace_shortcut(&Keystroke::parse("f7").unwrap(),w,cx));
        } else {
            self.change_action(b.key,ChangeAction::Review(i),w,cx);
        }
    }
    pub(super) fn fixture_review_untracked(&self) {
        let Some(Page::File{item,..})=&self.reports.page else {panic!("expected saved file")};
        assert!(item.reviewed && item.review_token.is_none());
        assert!(item.review_block.is_some_and(|message|message.contains("Git exclusions")));
    }
    pub(super) fn fixture_expect_change(&self,index:usize,reviewed:bool) {
        let b=self.reports.browser.as_ref().expect("change browser");
        let i=b.index.order[index];
        assert_eq!(b.selected, Some(i));
        let Some(Page::File{item,..})=&self.reports.page else {panic!("expected file")};
        assert_eq!(item.path, b.index.files[i].path);
        assert_eq!(item.reviewed,reviewed);
        assert!(item.review_token.is_some() && item.review_block.is_none());
    }
}
