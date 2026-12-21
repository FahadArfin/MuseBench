use super::*;
use gpui_kit::{assets::IconName as ShellIcon, ListOffset};

const MAX_REPLY_UNITS:usize=1_048_576;

#[derive(Clone)]
struct Pick {
    target:ReplyTarget,
    units:usize,
    at:Option<String>,
}
impl Pick {
    fn label(&self)->String {
        self.at.as_deref().and_then(|at|chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at|at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(||"Saved reply (time unavailable)".into())
    }
}
struct HistoryScope {
    owner:Selection,
    generation:String,
    connection:Option<String>,
    read_serial:Option<u64>,
}
impl HistoryScope {
    fn matches(&self,selected:Option<&Selection>,active:Option<&Selection>,generation:&str,connection:Option<&str>,serial:u64)->bool {
        selected==Some(&self.owner) && active==Some(&self.owner)
            && generation==self.generation && connection==self.connection.as_deref()
            && self.read_serial.is_none_or(|expected|expected==serial)
    }
}

pub(super) struct Comparison {
    profile:Arc<OrdinaryProfile>,
    scope:HistoryScope,
    first:Pick,
    second:Option<Pick>,
    identity:Arc<()>,
    pending:Option<Arc<AtomicBool>>,
    report:Option<Report>,
    page:usize,
    notice:&'static str,
}

struct Difference {
    characters:usize,
    excerpt:String,
}
struct Report {
    prefix:usize,
    suffix:usize,
    first:Difference,
    second:Difference,
    first_lines:usize,
    second_lines:usize,
    identical:bool,
}

fn excerpt_page(text:&str,page:usize)->String {
    text.chars().skip(page.saturating_mul(1000)).take(1000).collect()
}

fn change_page_copy(report:&Report,page:usize)->String {
    let first=excerpt_page(&report.first.excerpt,page);
    let second=excerpt_page(&report.second.excerpt,page);
    format!("First reply changed region:\n{}\n\nSecond reply changed region:\n{}",
        if first.is_empty(){"(no text on this page)"}else{&first},
        if second.is_empty(){"(no text on this page)"}else{&second})
}

fn excerpt(text:&str)->Difference {
    Difference {characters:text.chars().count(),excerpt:text.to_owned()}
}

/// Exact common prefix/suffix without quadratic alignment. Retain changed
/// regions only; each source reply is bounded by MAX_REPLY_UNITS.
fn difference(first:&str,second:&str)->Report {
    let identical=first==second;
    let mut prefix=0;
    let mut prefix_bytes=0;
    for (a,b) in first.chars().zip(second.chars()){
        if a!=b{break;}
        prefix+=1;
        prefix_bytes+=a.len_utf8();
    }
    let a=&first[prefix_bytes..];
    let b=&second[prefix_bytes..];
    let mut suffix=0;
    let mut suffix_bytes=0;
    for (a,b) in a.chars().rev().zip(b.chars().rev()){
        if a!=b{break;}
        suffix+=1;
        suffix_bytes+=a.len_utf8();
    }
    Report {
        prefix,suffix,identical,
        first:excerpt(&a[..a.len()-suffix_bytes]),
        second:excerpt(&b[..b.len()-suffix_bytes]),
        first_lines:1+first.matches('\n').count(),
        second_lines:1+second.matches('\n').count(),
    }
}
impl Drop for Comparison {
    fn drop(&mut self){if let Some(cancel)=&self.pending{cancel.store(true,Ordering::Release);}}
}
impl Comparison {
    fn current(&self,view:&OrdinaryStartupView)->bool {
        view.section==Section::Code && !view.opening && !view.closing && !view.has_full_view()
            && !view.session_browser_open() && view.document_viewer.is_none()
            && !view.gallery.open() && !view.plan.open() && !view.organizing()
            && !view.workspace_tools_open() && !view.context_review_open()
            && Arc::ptr_eq(&self.profile,&view.saved.profile)
            && !view.messages.is_empty()
            && self.scope.matches(view.selected.as_ref(),view.saved.sidebar.active.as_ref(),&view.saved.generation,
                view.local_cli.history_peer().as_ref().map(|(peer,_)|peer.opened().command_id.as_str()),
                view.notices.history_serial())
            && [&self.first].into_iter().chain(self.second.as_ref()).all(|pick|
                view.messages.iter().find(|m|m.id==pick.target.message)
                    .is_none_or(|m|m.role=="assistant" && m.response_revision()==pick.target.revision
                        && m.turn_id==pick.target.turn && m.comparison_units()==Some(pick.units)))
    }
}
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn reply_comparison_private(&self)->bool {
        self.response_actions.comparison.as_ref().is_some_and(|c|c.current(self)
            && (c.pending.is_some() || c.report.is_some()))
    }
    fn comparison_available(&self)->bool {
        self.section==Section::Code && !self.closing && !self.opening && !self.has_full_view()
            && self.document_viewer.is_none() && !self.session_browser_open()
            && !self.gallery.open() && !self.plan.open() && !self.organizing()
            && !self.workspace_tools_open() && !self.context_review_open()
            && !self.history_tools.share_private() && !self.history_tools.recall_active()
            && !self.chat_selection_busy()
            && self.selected.as_ref().is_some_and(|s|s.task_id.is_some() && self.saved.sidebar.active.as_ref()==Some(s))
    }
    pub(super) fn reconcile_reply_comparison(&mut self) {
        if self.response_actions.comparison.as_ref().is_some_and(|c|!c.current(self)){
            self.response_actions.comparison=None;
        }
    }
    pub(in crate::ordinary_startup_view) fn invalidate_reply_comparison_on_history_load(&mut self,replacement:bool){
        // Paging can retain the two unmaterialized message picks. A fresh
        // replacement, or any load after an exact read, invalidates the review.
        if self.response_actions.comparison.as_ref().is_some_and(|c|replacement||c.scope.read_serial.is_some()){
            self.response_actions.comparison=None;
        }
    }
    fn redraw_reply_picks(&mut self,cx:&mut Context<Self>) {
        if !self.messages.is_empty(){self.history_viewport.state.remeasure_items(0..self.messages.len());}
        cx.notify();
    }
    fn select_comparison_reply(&mut self,id:&str,revision:&str,cx:&mut Context<Self>){
        self.reconcile_reply_comparison();
        if !self.comparison_available(){return;}
        let Some(row)=self.messages.iter().find(|m|m.id==id && m.role=="assistant" && m.response_revision()==revision) else{return;};
        let Some(units)=row.comparison_units().filter(|n|*n<=MAX_REPLY_UNITS) else{return;};
        let pick=Pick{target:ReplyTarget{message:id.into(),revision:revision.into(),turn:row.turn_id.clone()},units,at:row.at.clone()};
        if let Some(c)=self.response_actions.comparison.as_mut(){
            if c.pending.is_some(){return;}
            if c.first.target.message==id {
                self.response_actions.comparison=None;
            }else{
                c.second=if c.second.as_ref().is_some_and(|s|s.target.message==id){None}else{Some(pick)};
                c.identity=Arc::new(());
                c.report=None;
                c.page=0;
                c.scope.read_serial=None;
                c.notice="";
            }
        }else if let Some(owner)=self.selected.clone(){
            self.response_actions.comparison=Some(Comparison{
                profile:self.saved.profile.clone(),
                scope:HistoryScope {owner,generation:self.saved.generation.clone(),
                    connection:self.local_cli.history_peer().map(|(peer,_)|peer.opened().command_id.clone()),read_serial:None},
                first:pick,second:None,identity:Arc::new(()),pending:None,report:None,page:0,notice:"",
            });
        }
        self.redraw_reply_picks(cx);
    }
    pub(super) fn reply_comparison_button(&self,message:&saved_history::Message,cx:&mut Context<Self>)->Option<Button>{
        if message.role!="assistant" || !self.selected.as_ref().is_some_and(|s|s.task_id.is_some()
            && self.saved.sidebar.active.as_ref()==Some(s)){return None;}
        let units=message.comparison_units().filter(|n|*n<=MAX_REPLY_UNITS);
        let current=self.response_actions.comparison.as_ref().filter(|c|c.current(self));
        let selected=current.is_some_and(|c|c.first.target.message==message.id
            || c.second.as_ref().is_some_and(|s|s.target.message==message.id));
        let label=if units.is_none(){"Compare unavailable"}
            else if current.is_some_and(|c|c.first.target.message==message.id){"Remove first comparison pick"}
            else if selected{"Remove second comparison pick"}
            else if current.is_none(){"Select first reply to compare"}
            else if current.is_some_and(|c|c.second.is_none()){"Select second reply to compare"}
            else{"Replace second comparison reply"};
        let owner=self.selected.clone();
        let generation=self.saved.generation.clone();
        let id=message.id.clone();
        let revision=message.response_revision().to_owned();
        let button_id=SharedString::from(format!("ordinary.history.compare.pick.{id}"));
        let accessible=if units.is_none(){
            "Comparison unavailable for this reply because its text is incomplete or outside the supported size".to_owned()
        }else{
            let time=message.at.as_deref().and_then(|at|chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at|at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_else(||"time unavailable".into());
            format!("{label}, assistant reply at {time}, {} UTF-16 units",units.unwrap_or_default())
        };
        Some(Button::new(button_id.clone()).accessibility_id(button_id)
            .icon(ShellIcon::Columns2).tooltip(label).accessibility_label(accessible).toggled(selected)
            .on_activate(units.is_none()||!self.comparison_available()||current.is_some_and(|c|c.pending.is_some()),
                cx.listener(move|v,_,_,cx|{
                    if v.selected==owner && v.saved.generation==generation{
                        v.select_comparison_reply(&id,&revision,cx);
                    }
                })))
    }
    pub(in crate::ordinary_startup_view) fn reply_comparison_navigation_current(&self,identity:&Arc<()>,target:&ReplyTarget,units:usize)->bool{
        !self.history_tools.share_private() && !self.history_tools.recall_active()
            && self.response_actions.comparison.as_ref().is_some_and(|c|c.current(self)
            && Arc::ptr_eq(&c.identity,identity) && c.pending.is_none()
            && [&c.first].into_iter().chain(c.second.as_ref()).any(|pick|
                pick.target.message==target.message && pick.target.revision==target.revision
                    && pick.target.turn==target.turn && pick.units==units))
    }

    fn show_comparison_reply(&mut self,identity:&Arc<()>,second:bool,w:&mut Window,cx:&mut Context<Self>){
        self.reconcile_reply_comparison();
        if !self.comparison_available() || self.response_actions.comparison_job.is_some(){return;}
        if native_composition() || self.composer.composing(w,cx){
            self.status="Finish composing the current draft before moving to a compared reply.".into();
            cx.notify();return;
        }
        let Some(c)=self.response_actions.comparison.as_ref().filter(|c|Arc::ptr_eq(&c.identity,identity)) else{return;};
        let pick=if second{c.second.as_ref()}else{Some(&c.first)};
        let Some(pick)=pick.cloned() else{return;};
        if !self.reply_comparison_navigation_current(identity,&pick.target,pick.units){return;}
        if let Some(index)=self.messages.iter().position(|m|m.id==pick.target.message
            && m.role=="assistant" && m.response_revision()==pick.target.revision
            && m.turn_id==pick.target.turn && m.comparison_units()==Some(pick.units) && m.loaded_offset()==0)
            .filter(|index|*index<self.history_viewport.state.item_count()){
            self.history_viewport.set_reading_pause(true);
            self.history_viewport.state.scroll_to(ListOffset{item_ix:index,offset_in_item:px(0.)});
            self.keyboard.history.focus(w,cx);
            self.status="Opened the selected retained reply in history.".into();
            cx.notify();
        }else{
            self.reopen_comparison_reply(pick.target,pick.units,identity.clone(),w,cx);
        }
    }

    fn read_reply_comparison(&mut self,identity:&Arc<()>,window:&mut Window,cx:&mut Context<Self>){
        self.reconcile_reply_comparison();
        if !self.comparison_available() || self.response_actions.comparison_job.is_some(){return;}
        let Some(c)=self.response_actions.comparison.as_mut().filter(|c|Arc::ptr_eq(&c.identity,identity) && c.pending.is_none()) else{return;};
        let Some(second)=c.second.clone() else{return;};
        let first=c.first.clone();
        let profile=c.profile.clone();
        let owner=c.scope.owner.clone();
        let Some(task)=owner.task_id.clone() else{return;};
        let token=Arc::new(AtomicBool::new(false));
        let pending=token.clone();
        let cancel=token.clone();
        self.response_actions.comparison_job=Some(token.clone());
        c.pending=Some(token);
        c.scope.read_serial=Some(self.notices.history_serial());
        c.report=None;
                c.page=0;
        c.notice="Reading the two reviewed saved replies...";
        self.app_control.suspend_document_frame();
        let job=cx.background_executor().spawn(async move{
            let deadline=Instant::now()+Duration::from_secs(12);
            let read=|pick:&Pick| {
                if cancel.load(Ordering::Acquire){return None;}
                OrdinaryWorker::read_complete_saved_reply(profile.clone(),&owner.project_id,&task,
                    &pick.target.message,&pick.target.revision,deadline)
                    .ok().flatten()
                    .filter(|text|!text.contains('\0') && text.encode_utf16().count()==pick.units && pick.units<=MAX_REPLY_UNITS)
            };
            let a=read(&first)?;
            let b=read(&second)?;
            if cancel.load(Ordering::Acquire) || !first.target.matches(profile.clone(),&task,deadline)
                || cancel.load(Ordering::Acquire) || !second.target.matches(profile.clone(),&task,deadline){return None;}
            Some(difference(&a,&b))
        });
        cx.spawn_in(window,async move|view,cx|{
            let result=job.await;
            let _=view.update_in(cx,|v,_,cx|{
                if !v.response_actions.comparison_job.as_ref().is_some_and(|job|Arc::ptr_eq(job,&pending)){return;}
                v.response_actions.comparison_job=None;
                v.reconcile_reply_comparison();
                let Some(c)=v.response_actions.comparison.as_mut().filter(|c|c.pending.as_ref().is_some_and(|p|Arc::ptr_eq(p,&pending))) else{cx.notify();return;};
                c.pending=None;
                if pending.load(Ordering::Acquire){cx.notify();return;}
                if result.is_some(){v.app_control.suspend_document_frame();}
                c.report=result;
                c.notice=if c.report.is_some(){"Comparison of the two verified saved reply texts."}
                    else{"One of the selected replies changed, was truncated, or is unavailable. Clear and select the replies again."};
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(in crate::ordinary_startup_view) fn reply_comparison_panel(&self,cx:&mut Context<Self>)->Option<Div>{
        let c=self.response_actions.comparison.as_ref().filter(|c|c.current(self))?;
        let clear=c.identity.clone();
        let compare=c.identity.clone();
        let swap=c.identity.clone();
        let first_navigation=c.identity.clone();
        let second_navigation=c.identity.clone();
        let navigation_blocked=c.pending.is_some()||self.response_actions.comparison_job.is_some()||!self.comparison_available();
        let first_label=format!("First reply - {} | {} UTF-16 units",c.first.label(),c.first.units);
        let second_label=if let Some(second)=&c.second {
            format!("Second reply - {} | {} UTF-16 units",second.label(),second.units)
        }else{"Select a different assistant reply from this conversation.".into()};
        let mut panel=div().flex().flex_col().gap_2()
            .child(div().id("ordinary.history.compare.heading").accessibility_id("ordinary.history.compare.heading").role(Role::Heading)
                .aria_label("Compare saved replies").child("Compare saved replies"))
            .child(div().id("ordinary.history.compare.first").accessibility_id("ordinary.history.compare.first")
                .role(Role::Label).aria_value(first_label.clone()).child(first_label))
            .child(Button::new("ordinary.history.compare.first.show").accessibility_id("ordinary.history.compare.first.show")
                .label("Show first reply in history").on_activate(navigation_blocked,
                    cx.listener(move|v,_,w,cx|v.show_comparison_reply(&first_navigation,false,w,cx))))
            .child(div().id("ordinary.history.compare.second").accessibility_id("ordinary.history.compare.second")
                .role(Role::Label).aria_value(second_label.clone()).child(second_label))
            .children(c.second.as_ref().map(|_|Button::new("ordinary.history.compare.second.show")
                .accessibility_id("ordinary.history.compare.second.show").label("Show second reply in history")
                .on_activate(navigation_blocked,cx.listener(move|v,_,w,cx|v.show_comparison_reply(&second_navigation,true,w,cx)))))
            .child(div().flex().flex_wrap().gap_2()
                .children(c.second.as_ref().map(|_|Button::new("ordinary.history.compare.swap")
                    .accessibility_id("ordinary.history.compare.swap").label("Swap reply order")
                    .on_activate(navigation_blocked,cx.listener(move|v,_,_,cx|{
                        v.reconcile_reply_comparison();
                        if !v.comparison_available() || v.response_actions.comparison_job.is_some(){return;}
                        let Some(c)=v.response_actions.comparison.as_mut().filter(|c|Arc::ptr_eq(&c.identity,&swap) && c.pending.is_none()) else{return;};
                        let Some(second)=c.second.as_mut() else{return;};
                        std::mem::swap(&mut c.first,second);
                        c.identity=Arc::new(());
                        c.report=None;
                c.page=0;
                        c.scope.read_serial=None;
                        c.notice="Reply order swapped. Compare again to update the result.";
                        v.redraw_reply_picks(cx);
                    }))))
                .child(Button::new("ordinary.history.compare.run").accessibility_id("ordinary.history.compare.run").label("Compare selected replies")
                    .on_activate(c.second.is_none()||c.pending.is_some()||self.response_actions.comparison_job.is_some()||!self.comparison_available(),
                        cx.listener(move|v,_,w,cx|v.read_reply_comparison(&compare,w,cx))))
                .child(Button::new("ordinary.history.compare.clear").accessibility_id("ordinary.history.compare.clear").label("Clear comparison")
                    .on_activate(false,cx.listener(move|v,_,_,cx|{
                        if v.response_actions.comparison.as_ref().is_some_and(|c|Arc::ptr_eq(&c.identity,&clear)){
                            v.response_actions.comparison=None;
                            v.redraw_reply_picks(cx);
                        }
                    }))));
        if !c.notice.is_empty(){panel=panel.child(div().id("ordinary.history.compare.status").accessibility_id("ordinary.history.compare.status").role(Role::Status).aria_label(c.notice).child(c.notice));}
        if let Some(report)=&c.report {
            let summary=format!("First reply: {} lines | Second reply: {} lines",report.first_lines,report.second_lines);
            panel=panel.child(div().id("ordinary.history.compare.lines").accessibility_id("ordinary.history.compare.lines")
                .role(Role::Label).aria_value(summary.clone()).child(summary))
                .child(div().id("ordinary.history.compare.usage").accessibility_id("ordinary.history.compare.usage")
                    .role(Role::Label).aria_label("Exact per-reply model and token usage are unavailable. No request was sent.")
                    .child("Exact per-reply model and token usage are unavailable. No request was sent."));
            if report.identical {
                panel=panel.child(div().id("ordinary.history.compare.identical").accessibility_id("ordinary.history.compare.identical")
                    .role(Role::Label).aria_label("Both saved replies have identical complete text.").child("Both saved replies have identical complete text."));
            }else{
                let common=format!("Common beginning: {} characters | Common ending: {} characters",report.prefix,report.suffix);
                panel=panel.child(div().id("ordinary.history.compare.common").accessibility_id("ordinary.history.compare.common")
                    .role(Role::Label).aria_value(common.clone()).child(common));
                let pages=report.first.excerpt.chars().count().max(report.second.excerpt.chars().count()).max(1).div_ceil(1000);
                let page=c.page.min(pages-1);
                let first_page=c.identity.clone();
                let last_page=c.identity.clone();
                let copy_page=c.identity.clone();
                let previous=c.identity.clone();
                let next=c.identity.clone();
                panel=panel.child(div().flex().flex_wrap().gap_2()
                    .child(Button::new("ordinary.history.compare.first_page").label("First difference page")
                        .on_activate(page==0 || navigation_blocked,cx.listener(move|v,_,_,cx|{
                            v.reconcile_reply_comparison();
                            if !v.comparison_available() || v.response_actions.comparison_job.is_some(){return;}
                            if let Some(c)=v.response_actions.comparison.as_mut().filter(|c|Arc::ptr_eq(&c.identity,&first_page) && c.pending.is_none() && c.report.as_ref().is_some_and(|r|!r.identical)){
                                c.page=0; cx.notify();
                            }
                        })))
                    .child(Button::new("ordinary.history.compare.previous_page").accessibility_id("ordinary.history.compare.previous_page")
                        .label("Previous difference page").on_activate(page==0 || navigation_blocked,cx.listener(move|v,_,_,cx|{
                            v.reconcile_reply_comparison();
                            if !v.comparison_available() || v.response_actions.comparison_job.is_some(){return;}
                            if let Some(c)=v.response_actions.comparison.as_mut().filter(|c|Arc::ptr_eq(&c.identity,&previous) && c.pending.is_none() && c.report.is_some()){
                                c.page=c.page.saturating_sub(1); cx.notify();
                            }
                        })))
                    .child(div().id("ordinary.history.compare.page_status").role(Role::Status).child(format!("Difference page {} of {}",page+1,pages)))
                    .child(Button::new("ordinary.history.compare.next_page").accessibility_id("ordinary.history.compare.next_page")
                        .label("Next difference page").on_activate(page+1>=pages || navigation_blocked,cx.listener(move|v,_,_,cx|{
                            v.reconcile_reply_comparison();
                            if !v.comparison_available() || v.response_actions.comparison_job.is_some(){return;}
                            if let Some(c)=v.response_actions.comparison.as_mut().filter(|c|Arc::ptr_eq(&c.identity,&next) && c.pending.is_none() && c.report.is_some()){
                                if c.page+1<pages {c.page+=1; cx.notify();}
                            }
                        })))
                    .child(Button::new("ordinary.history.compare.last_page").label("Last difference page")
                        .on_activate(page+1>=pages || navigation_blocked,cx.listener(move|v,_,_,cx|{
                            v.reconcile_reply_comparison();
                            if !v.comparison_available() || v.response_actions.comparison_job.is_some(){return;}
                            if let Some(c)=v.response_actions.comparison.as_mut().filter(|c|Arc::ptr_eq(&c.identity,&last_page) && c.pending.is_none()){
                                if let Some(r)=c.report.as_ref().filter(|r|!r.identical){
                                    c.page=r.first.characters.max(r.second.characters).max(1).div_ceil(1000)-1; cx.notify();
                                }
                            }
                        })))
                    .child(Button::new("ordinary.history.compare.copy_page").label("Copy displayed difference page")
                        .on_activate(navigation_blocked,cx.listener(move|v,_,w,cx|{
                            v.reconcile_reply_comparison();
                            if !v.comparison_available() || v.response_actions.comparison_job.is_some() || !w.is_visible() || !w.is_window_active(){return;}
                            let Some(c)=v.response_actions.comparison.as_ref().filter(|c|Arc::ptr_eq(&c.identity,&copy_page) && c.pending.is_none() && c.page==page) else{return;};
                            let Some(r)=c.report.as_ref().filter(|r|!r.identical) else{return;};
                            let text=change_page_copy(r,page);
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            v.status="Copied the displayed difference page.".into(); cx.notify();
                        }))));
                let mut sides=div().flex().flex_wrap().gap_2();
                for (key,label,diff) in [("first","First reply changed region",&report.first),("second","Second reply changed region",&report.second)]{
                    let region=SharedString::from(format!("ordinary.history.compare.diff.{key}"));
                    let text_id=SharedString::from(format!("ordinary.history.compare.diff.{key}.text"));
                    let stats=format!("{} differing characters",diff.characters);
                    let text=excerpt_page(&diff.excerpt,page);
                    let text=if text.is_empty(){"No text on this page for this reply.".into()}else{text};
                    let side=div().id(region.clone()).accessibility_id(region).role(Role::Group).aria_label(label)
                        .flex_1().min_w(px(240.)).flex().flex_col().gap_1().p_2().border_1()
                        .child(div().id(SharedString::from(format!("{text_id}.heading"))).role(Role::Heading).child(label))
                        .child(div().id(SharedString::from(format!("{text_id}.stats"))).role(Role::Label).aria_value(stats.clone()).child(stats))
                        .child(div().id(text_id.clone()).accessibility_id(text_id).role(Role::Label)
                            .aria_label(format!("{label} text")).aria_value(text.clone()).child(text));
                    sides=sides.child(side);
                }
                panel=panel.child(div().id("ordinary.history.compare.diff").accessibility_id("ordinary.history.compare.diff")
                    .role(Role::Group).aria_label("Saved reply differing regions").focusable().tab_stop(true)
                    .focus_visible(|style|style.border_1().border_color(cx.theme().ring))
                    .max_h(px(280.)).overflow_y_scroll().child(sides))
                    .child("The comparison pages through the complete differing regions between the exact common beginning and ending.");
            }
        }
        Some(div().child(panel.id("ordinary.history.compare.panel").accessibility_id("ordinary.history.compare.panel")
            .role(Role::Group).aria_label("Saved reply comparison")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn exact_unicode_regions_have_nonoverlapping_prefix_and_suffix() {
        let report=difference("\u{1f600}start\nfirst\nend\u{1f642}","\u{1f600}start\nsecond\nend\u{1f642}");
        assert!(!report.identical);
        assert_eq!(report.prefix,7);
        assert_eq!(report.suffix,5);
        assert_eq!(report.first.excerpt,"first");
        assert_eq!(report.second.excerpt,"second");
        assert_eq!(report.first_lines,3);
        assert_eq!(report.second_lines,3);
        let same=difference("same\u{1f642}","same\u{1f642}");
        assert!(same.identical);
        assert_eq!((same.prefix,same.suffix,same.first.characters,same.second.characters),(5,0,0,0));
        let appended=difference("prefix","prefix\u{1f642}");
        assert_eq!((appended.prefix,appended.suffix,appended.first.characters,appended.second.characters),(6,0,0,1));
        let removed=difference("axb","ab");
        assert_eq!((removed.prefix,removed.suffix,removed.first.characters,removed.second.characters),(1,1,1,0));
    }

    #[::core::prelude::v1::test]
    fn complete_changed_middle_is_paged_with_asymmetric_sides() {
        let middle=format!("{}MIDDLE{}", "a".repeat(3000), "b".repeat(3000));
        let report=difference(&format!("prefix{middle}suffix"),"prefixZsuffix");
        assert_eq!(report.first.characters,6006);
        assert_eq!(excerpt_page(&report.first.excerpt,3),format!("MIDDLE{}", "b".repeat(994)));
        assert_eq!(excerpt_page(&report.second.excerpt,0),"Z");
        assert_eq!(excerpt_page(&report.second.excerpt,1),"");
        assert_eq!(report.first.excerpt,middle);
    }

    #[::core::prelude::v1::test]
    fn excerpt_pages_preserve_unicode_and_empty_sides() {
        let text=format!("{}end", "\u{1f600}".repeat(1000));
        assert_eq!(excerpt_page(&text,0).chars().count(),1000);
        assert_eq!(excerpt_page(&text,1),"end");
        assert_eq!(excerpt_page(&text,2),"");
        assert_eq!(excerpt_page("",0),"");
    }

    #[::core::prelude::v1::test]
    fn copy_contains_only_the_displayed_page_and_labels_empty_side() {
        let report=difference(&format!("x{}z", "😀".repeat(1001)), "xQz");
        let copy=change_page_copy(&report,1);
        assert!(copy.contains("😀"));
        assert!(copy.contains("(no text on this page)"));
        assert!(!copy.contains("Q"));
        assert_eq!(copy.chars().filter(|c| *c=='😀').count(),1);
    }

    #[::core::prelude::v1::test]
    fn only_same_owner_and_history_evidence_survive() {
        let owner=Selection{project_id:"project".into(),task_id:Some("chat".into())};
        let other=Selection{project_id:"other".into(),task_id:Some("chat".into())};
        let mut scope=HistoryScope{owner:owner.clone(),generation:"generation".into(),connection:Some("connection".into()),read_serial:None};
        assert!(scope.matches(Some(&owner),Some(&owner),"generation",Some("connection"),1));
        assert!(scope.matches(Some(&owner),Some(&owner),"generation",Some("connection"),2));
        assert!(!scope.matches(Some(&other),Some(&owner),"generation",Some("connection"),2));
        assert!(!scope.matches(Some(&owner),Some(&other),"generation",Some("connection"),2));
        assert!(!scope.matches(Some(&owner),Some(&owner),"new generation",Some("connection"),2));
        assert!(!scope.matches(Some(&owner),Some(&owner),"generation",None,2));
        scope.read_serial=Some(2);
        assert!(scope.matches(Some(&owner),Some(&owner),"generation",Some("connection"),2));
        assert!(!scope.matches(Some(&owner),Some(&owner),"generation",Some("connection"),3));
    }
}
