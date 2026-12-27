use super::*;
use history_viewport::{Bookmark, ReadingPosition};
use musebench_platform::ordinary_profile::SavedQueue;

#[path = "ordinary_research_export.rs"]
mod research_export;

// Only hide the exact pair written at task creation. Never hide an approval,
// search hit, truncated notice or an attachment based on its role alone.
fn setup_pair(first:&Message,second:&Message)->bool {
    [first,second].iter().all(|m|m.role=="system" && m.offset==0 && !m.capture_truncated
        && m.omitted_size.is_none() && m.matched.is_none() && m.screenshot.is_none() && m.source.is_none() && m.attachments.is_empty()
        && !m.unverified_attachments && m.preview_links.is_empty() && m.turn_id.is_none()
        && m.text_length==m.text.encode_utf16().count()
        && m.display_text.as_ref().is_none_or(|display|display==&m.text))
        && matches!(first.text.as_str(),
            "Muse chat started. Send a request to connect with your selected approval access. Planning is optional; execution access is set in your connection settings."
            | "Local task started. Approving a manual plan explicitly confirms user-directed manual work.")
        && second.text=="Review the request and local project. Describe the intended change, then approve this plan before accepting work."
}

#[path = "ordinary_startup_message_body.rs"]
mod message_body;
#[path = "ordinary_startup_message_reader.rs"]
mod message_reader;
#[path = "ordinary_history_refresh.rs"]
mod refresh;
#[path = "ordinary_startup_saved_screenshot.rs"]
mod screenshot;
#[path="ordinary_prompt_timeline.rs"]
pub(super) mod prompt_timeline;
pub(super) use message_reader::Reader;

pub(super) const BODY_UNITS: usize = 12_000;

fn previous_source_page(page: usize, pages: usize) -> usize {
    page.checked_sub(1).unwrap_or(pages.saturating_sub(1))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn previous_saved_source_page_wraps_without_underflow() {
    assert_eq!(previous_source_page(0, 3), 2);
    assert_eq!(previous_source_page(2, 3), 1);
}


fn saved_history_owner_current<T: PartialEq, P>(selected: &Option<T>, current: &Option<T>,
    requested_profile: &Arc<P>, current_profile: &Arc<P>) -> bool {
    selected.is_some() && selected == current && Arc::ptr_eq(requested_profile, current_profile)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_history_rejects_same_selection_from_replaced_profile() {
    let first = Arc::new(()); let replacement = Arc::new(());
    let owner = Some("synthetic-chat");
    assert!(saved_history_owner_current(&owner, &owner, &first, &first));
    assert!(!saved_history_owner_current(&owner, &owner, &first, &replacement));
    assert!(!saved_history_owner_current(&owner, &Some("other"), &first, &first));
}

#[cfg(all(test, windows, feature = "standalone"))]
#[path = "ordinary_saved_history_navigation_test.rs"]
mod navigation_tests;

#[cfg(all(test, windows, feature = "standalone", debug_assertions))]
#[path = "ordinary_history_benchmark_private_test.rs"]
pub(super) mod benchmark;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Message {
    pub(super) id: String,
    pub(super) role: String,
    pub(super) text: String,
    #[serde(default)]
    display_text: Option<String>,
    #[serde(default)]
    preview_links: Vec<PreviewLink>,
    #[serde(default)]
    pub(super) auto_preview_ready: bool,
    #[serde(default)]
    pub(super) turn_id: Option<String>,
    #[serde(default)]
    pub(super) at: Option<String>,
    #[serde(skip)]
    helpful: Option<bool>,
    revision: String,
    text_length: usize,
    offset: usize,
    #[serde(default)]
    capture_truncated: bool,
    #[serde(default)]
    omitted_size: Option<OmittedSize>,
    #[serde(default)]
    attachments: Vec<Attachment>,
    #[serde(skip)]
    // Only the open preview needs the texture, target and zoom state.
    screenshot: Option<Box<screenshot::Preview>>,
    #[serde(default)]
    unverified_attachments: bool,
    #[serde(skip)]
    source: Option<(usize, usize)>,
    #[serde(skip)]
    matched: Option<(usize, String)>,
}
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OmittedSize { text_bytes: u64, metadata_bytes: u64 }

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct PreviewLink {
    index: usize,
    title: String,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    kind: String,
    name: String,
    #[serde(default)]
    hash: Option<String>,
    #[serde(default)]
    image_revision: Option<String>,
    #[serde(default)]
    snapshot: Option<String>,
    #[serde(default)]
    mime: Option<String>,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    marks: Option<usize>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    styles: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct History {
    #[serde(default,rename="contextUsage")]
    context_usage:Option<musebench_platform::native_context_usage::SavedContextUsage>,
    messages: Vec<Message>,
    before: Option<String>,
    after: Option<String>,
}
enum Page {
    Latest,
    JumpLatest,
    At(String, Option<ReadingPosition>),
    ComparisonReply {target:reply_actions::ReplyTarget,units:usize,identity:Arc<()>},
    HandoffMessage {review:Box<SavedQueue>, request:String, provenance_page:usize, position:usize, message:String},
    Match(history_tools::ReviewedHit),
    Resume(history_viewport::Bookmark),
    Before(String),
    After(String),
}

fn disjoint_page(incoming: &[Message], retained: &[Message]) -> bool {
    let ids: std::collections::HashSet<&str> = incoming.iter().map(|m| m.id.as_str()).collect();
    ids.len() == incoming.len() && !retained.iter().any(|m| ids.contains(m.id.as_str()))
}

fn load_page(
    profile: &Arc<OrdinaryProfile>,
    task: &str,
    page: Page,
    deadline: Instant,
) -> Option<History> {
    let decode = |result: Result<Option<serde_json::Value>, ProcessError>| {
        serde_json::from_value::<History>(result.ok()??).ok()
    };
    let at = |id: &str| decode(OrdinaryWorker::read_bootstrap_search_hit(profile.clone(), task, id, deadline));
    let after = |id: &str| decode(OrdinaryWorker::read_bootstrap_history_after(profile.clone(), task, id, deadline));
    let latest = || decode(OrdinaryWorker::read_bootstrap_history(profile.clone(), task, None, deadline));
    match page {
        Page::Match(hit) => {
            let mut anchored = at(&hit.id)?;
            let message = anchored.messages.last_mut()?;
            if message.id != hit.id || message.role != hit.role {
                return None;
            }
            message.restore_position(profile, task, hit.position, deadline)?;
            Some(anchored)
        }
        Page::Resume(bookmark) => {
            // A successor page leaves room for the bookmarked row's pixel offset.
            let target = bookmark.position.as_ref().map_or(&bookmark.id, |p| &p.message_id).clone();
            let raw = OrdinaryWorker::read_bootstrap_search_hit(profile.clone(), task, &target, deadline).ok()?;
            let Some(raw) = raw else { return latest() };
            let mut anchored: History = serde_json::from_value(raw).ok()?;
            let message = anchored.messages.last_mut()?;
            if message.id != target {
                return None;
            }
            if let Some(position) = bookmark.position {
                if message.revision != position.revision {
                    return latest();
                }
                message.restore_position(profile, task, position, deadline)?;
            }
            if anchored.after.is_some() {
                let mut next = after(&target)?;
                if next.messages.iter().any(|m| anchored.messages.iter().any(|old| old.id == m.id)) {
                    return None;
                }
                anchored.after = next.after;
                anchored.messages.append(&mut next.messages);
            }
            Some(anchored)
        }
        Page::After(id) => after(&id),
        Page::Before(id) => decode(OrdinaryWorker::read_bootstrap_history(profile.clone(), task, Some(&id), deadline)),
        Page::At(id, position) => {
            let mut anchored = at(&id)?;
            let message = anchored.messages.last_mut()?;
            if message.id != id { return None; }
            if let Some(position) = position {
                if message.revision != position.revision || message.role == "system" { return None; }
                if position.body_offset != 0 || position.matched.is_some() {
                    message.restore_position(profile, task, position, deadline)?;
                }
            }
            Some(anchored)
        }
        Page::ComparisonReply{target,units,..}=>{
            let anchored=at(&target.message)?;
            let row=anchored.messages.last()?;
            (row.id==target.message && row.role=="assistant" && row.revision==target.revision
                && row.turn_id==target.turn && row.comparison_units()==Some(units) && row.offset==0)
                .then_some(anchored)
        }
        Page::HandoffMessage {review, position, message, ..} => {
            let anchor = review.handoff_history_anchor(profile.clone(), position, &message, deadline).ok()?;
            let anchored = at(&anchor.0)?;
            let row = anchored.messages.last()?;
            if row.id != anchor.0 || row.role != anchor.1 || row.revision != anchor.2 || row.offset != 0 {
                return None;
            }
            // Recheck after the independently read history page.
            if review.handoff_history_anchor(profile.clone(), position, &message, deadline).ok()? != anchor {
                return None;
            }
            Some(anchored)
        }
        Page::Latest | Page::JumpLatest => latest(),
    }
}

pub(super) fn retained_window(messages:&[Message], discard_newer:bool, keep:Option<&str>) -> std::ops::Range<usize> {
    let mut range=0..messages.len();
    let mut bytes=messages.iter().map(Message::size).sum::<usize>();
    let kept=keep.and_then(|id|messages.iter().position(|message|message.id==id));
    while range.len()>1 && (range.len()>600 || bytes>2*1024*1024) {
        let discard_back=if kept==Some(range.start) { true }
            else if kept==Some(range.end-1) { false } else { discard_newer };
        let index=if discard_back {range.end-=1; range.end} else {let i=range.start; range.start+=1; i};
        bytes=bytes.saturating_sub(messages[index].size());
    }
    range
}
impl Message {
    pub(super) fn summary_sources(&self) -> impl Iterator<Item = (&str, bool)> {
        self.attachments.iter().filter(|_| !self.unverified_attachments && !self.omitted())
            .map(|a| (a.name.as_str(), false))
            .chain(self.preview_links.iter().filter(|_| !self.omitted()).map(|l| (l.title.as_str(), true)))
    }

    // Hash only bounded presentation identity, not retained text. A dynamic
    // attachment, preview or screenshot is deliberately unprovable here.
    pub(super) fn row_layout_identity(&self) -> Option<[u8; 32]> {
        self.row_layout_identity_in(&mut Vec::new())
    }

    pub(super) fn row_layout_identity_in(&self, bytes: &mut Vec<u8>) -> Option<[u8; 32]> {
        use sha2::{Digest, Sha256};
        if self.screenshot.is_some() || !self.attachments.is_empty() || !self.preview_links.is_empty() { return None; }
        // A borrowed tuple serializes as the same JSON array without allocating
        // an intermediate Value and copying every retained string into it.
        bytes.clear();
        // Keep JSON map ordering for the rare oversized-message placeholder.
        let omitted = self.omitted_size.map(serde_json::to_value).transpose().ok()?;
        serde_json::to_writer(&mut *bytes, &(
            &self.id, &self.revision, &self.role, self.offset, self.text_length,
            self.capture_truncated, omitted, &self.matched, self.helpful, &self.at,
            &self.turn_id, self.auto_preview_ready, self.source, self.unverified_attachments,
            &self.text, &self.display_text,
        )).ok()?;
        Some(Sha256::digest(bytes.as_slice()).into())
    }

    pub(super) fn reading_position(&self) -> Option<ReadingPosition> {
        (self.offset != 0 || self.matched.is_some()).then(|| ReadingPosition {
            message_id: self.id.clone(),
            revision: self.revision.clone(),
            body_offset: self.offset,
            matched: self.matched.clone(),
        })
    }

    fn restore_position(
        &mut self,
        profile: &Arc<OrdinaryProfile>,
        task: &str,
        position: ReadingPosition,
        deadline: Instant,
    ) -> Option<()> {
        if self.id != position.message_id || self.revision != position.revision || position.body_offset >= self.text_length {
            return None;
        }
        if position.body_offset != self.offset {
            let raw = OrdinaryWorker::read_bootstrap_history_part(
                profile.clone(), task, &self.id, &self.revision, position.body_offset, deadline,
            ).ok()??;
            let part: Message = serde_json::from_value(raw).ok()?;
            if part.id != self.id || part.role != self.role || part.revision != self.revision
                || part.text_length != self.text_length || part.offset != position.body_offset
            {
                return None;
            }
            self.text = part.text;
            self.display_text = part.display_text;
            self.offset = part.offset;
        }
        self.matched = position.matched;
        Some(())
    }
    pub(super) fn recall_text(&self) -> Option<&str> {
        (self.role == "user" && self.offset == 0 && !self.incomplete_response()
            && self.display_text.is_none() && !self.text.trim().is_empty()
            && !self.text.contains('\0') && self.text_length <= 16_000
            && self.text.encode_utf16().count() == self.text_length)
            .then_some(self.text.as_str())
    }
    pub(super) fn recall_candidate_units(&self) -> Option<usize> {
        (self.recall_text().is_some() || self.role == "user"
            && !self.incomplete_response()
            && (BODY_UNITS + 1..=16_000).contains(&self.text_length))
            .then_some(self.text_length)
    }
    pub(super) fn loaded_body(&self) -> &str { self.display_text.as_deref().unwrap_or(&self.text) }
    pub(super) fn loaded_offset(&self) -> usize { self.offset }
    pub(super) fn response_revision(&self)->&str{&self.revision}
    pub(super) fn omitted(&self)->bool{self.omitted_size.is_some()}
    pub(super) fn incomplete_response(&self)->bool{self.omitted() || self.capture_truncated || self.text_length==0}
    pub(super) fn comparison_units(&self)->Option<usize>{
        (self.role=="assistant" && !self.incomplete_response()).then_some(self.text_length)
    }
    pub(super) fn is_helpful(&self)->Option<bool>{self.helpful}
    pub(super) fn set_helpful(&mut self,value:bool){self.helpful=Some(value);}
    pub(super) fn contains_preview(&self, id: &str, revision: &str, index: usize) -> bool {
        !self.omitted() && self.id == id && self.revision == revision && self.preview_links.iter().any(|row| row.index == index)
    }
    fn size(&self) -> usize {
        let fixed=std::mem::size_of::<Self>()+self.id.capacity()+self.role.capacity()+self.revision.capacity()
            + self.turn_id.as_ref().map_or(0, String::capacity) + self.at.as_ref().map_or(0, String::capacity);
        let preview = self.screenshot.as_deref().map_or(0, std::mem::size_of_val);
        let body = fixed + preview + self.text.capacity() + self.display_text.as_ref().map_or(0,String::capacity)
            + self.matched.as_ref().map_or(0, |(_, text)| text.capacity());
        if self.preview_links.capacity() == 0 && self.attachments.capacity() == 0 { return body; }
        let links=self.preview_links.capacity()*std::mem::size_of::<PreviewLink>()
            +self.preview_links.iter().map(|r|r.title.capacity()).sum::<usize>();
        let attachments=self.attachments.capacity()*std::mem::size_of::<Attachment>()
            +self.attachments.iter().map(|a|a.kind.capacity()+a.name.capacity()
                +[&a.snapshot,&a.hash,&a.image_revision,&a.mime,&a.original_name,&a.note].iter().filter_map(|s|s.as_ref()).map(String::capacity).sum::<usize>()
                +a.styles.as_ref().map_or(0,|v|v.to_string().len())).sum::<usize>();
        body + links + attachments
    }
}
impl Attachment {
    fn label(&self) -> String {
        let hash = self.hash.as_deref().unwrap_or("");
        match self.kind.as_str() {
            "file" | "source" => format!(
                "{} · {} · SHA-256 {hash}",
                if self.kind == "source" {
                    "Saved source"
                } else {
                    "Attached file"
                },
                self.name
            ),
            "image" => {
                let mut label = format!(
                    "Image · {} · {} · {} bytes · SHA-256 {hash}",
                    self.name,
                    self.mime.as_deref().unwrap_or(""),
                    self.bytes.unwrap_or(0)
                );
                if let Some(original) = &self.original_name {
                    label.push_str(&format!(
                        " · {} marks on {original}",
                        self.marks.unwrap_or(0)
                    ));
                }
                label
            }
            "annotation" => {
                let mut label = format!("Page annotation · {}", self.name);
                if let Some(note) = self.note.as_deref().filter(|s| !s.is_empty()) {
                    label.push_str(&format!(" · {note}"));
                }
                if let Some(styles) = self.styles.as_ref().and_then(|s| s.as_object()) {
                    for (k, v) in styles {
                        if let Some(value) = v.as_str() {
                            label.push_str(&format!(" · {k} = {value}"));
                        }
                    }
                }
                label
            }
            _ => self.name.clone(),
        }
    }
}
impl OrdinaryStartupView {
    pub(super) fn open_history_hit(
        &mut self,
        hit: history_tools::ReviewedHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat_selection_busy() || self.reviewed_history_hit(cx).as_ref() != Some(&hit) {
            return;
        }
        self.history_viewport.select(&self.selected);
        self.fetch_saved_history(Page::Match(hit), window, cx);
    }
    pub(in crate::ordinary_startup_view) fn reopen_comparison_reply(
        &mut self,target:reply_actions::ReplyTarget,units:usize,identity:Arc<()>,w:&mut Window,cx:&mut Context<Self>,
    ) {
        if self.chat_selection_busy() || !self.reply_comparison_navigation_current(&identity,&target,units){return;}
        self.history_viewport.select(&self.selected);
        self.history_viewport.set_reading_pause(true);
        self.keyboard.history.focus(w,cx);
        self.fetch_saved_history(Page::ComparisonReply{target,units,identity},w,cx);
    }
    pub(in crate::ordinary_startup_view) fn open_handoff_history(
        &mut self, review: SavedQueue, request: String, provenance_page: usize, position: usize,
        message: String, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.chat_selection_busy()
            || !self.handoff_history_navigation_current(&request, provenance_page, position, &message) { return; }
        self.history_viewport.select(&self.selected);
        self.history_viewport.set_reading_pause(true);
        self.keyboard.history.focus(w,cx);
        self.fetch_saved_history(Page::HandoffMessage {review:Box::new(review), request, provenance_page, position, message}, w, cx);
    }
    pub(super) fn show_latest_saved_history(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        if !self.chat_selection_busy() {
            self.history_viewport.select(&self.selected);
            self.fetch_saved_history(Page::JumpLatest,w,cx);
        }
    }
    pub(super) fn fetch_history_page(
        &mut self,
        older: bool,
        anchor: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parked=self.history_viewport.select(&self.selected);
        let page = if older {
            let Some(id) = self.before.clone() else {
                return;
            };
            Page::Before(id)
        } else if let Some(id) = anchor {
            let position = self.chat_library.take_position(self.selected.as_ref(), &id);
            Page::At(id, position)
        } else if let Some(anchor)=parked.or_else(||self.history_viewport.current_anchor()) {
            Page::Resume(anchor)
        } else {
            Page::Latest
        };
        self.fetch_saved_history(page, w, cx);
    }
    pub(super) fn newer_saved_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if let Some(id) = self.after.clone() {
            self.fetch_saved_history(Page::After(id), w, cx);
        }
    }
    fn fetch_saved_history(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.selected.as_ref().and_then(|s| s.task_id.clone()) else {
            return;
        };
        self.auto_preview.select(&self.selected);
        let read_epoch = self.history_viewport.begin_read();
        let resuming = matches!(page, Page::Resume(_));
        let passive = matches!(page, Page::Latest | Page::Resume(_));
        let observe_tail = passive || matches!(page, Page::JumpLatest);
        let started = (passive && self.history_viewport.state.item_count() > 0)
            .then(|| self.history_viewport.current_anchor());
        let older = matches!(page, Page::Before(_));
        let newer = matches!(page, Page::After(_));
        let reviewed = match &page {
            Page::Match(hit) => Some(hit.clone()),
            _ => None,
        };
        let comparison=match &page {
            Page::ComparisonReply{target,units,identity}=>Some((target.clone(),*units,identity.clone())),
            _=>None,
        };
        let handoff = match &page {
            Page::HandoffMessage {request, provenance_page, position, message, ..} =>
                Some((request.clone(), *provenance_page, *position, message.clone())),
            _ => None,
        };
        let budget = if handoff.is_some() { Duration::from_secs(12) } else { READ_BUDGET };
        let at_hit = matches!(page, Page::At(..) | Page::Match(_) | Page::ComparisonReply{..} | Page::HandoffMessage{..});
        let restore=match &page {
            Page::At(id,position)=>Some(Bookmark{id:id.clone(),offset:px(0.),top_layout:None,
                position:position.clone().filter(|p| p.body_offset != 0 || p.matched.is_some())}),
            Page::Match(hit)=>Some(Bookmark{id:hit.id.clone(),offset:px(0.),top_layout:None,position:Some(hit.position.clone())}),
            Page::ComparisonReply{target,..}=>Some(Bookmark{id:target.message.clone(),offset:px(0.),top_layout:None,position:None}),
            Page::HandoffMessage{message,..}=>Some(Bookmark{id:message.clone(),offset:px(0.),top_layout:None,position:None}),
            Page::Resume(bookmark)=>Some(bookmark.clone()),
            _=>None,
        };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let selection = self.selected.clone();
        self.loading = true;
        self.status = "Loading saved messages…".into();
        let job = cx.background_executor().spawn(async move {
            let mut page = load_page(&profile, &task, page, Instant::now() + budget)?;
            let ids=page.messages.iter().filter(|m|m.role=="assistant").map(|m|m.id.clone()).collect::<Vec<_>>();
            if !ids.is_empty(){
                if let Ok(likes)=musebench_platform::ordinary_profile::SavedReplyFeedback::read(profile,&task,&ids){
                    for message in &mut page.messages{message.helpful=likes.get(&message.id).copied();}
                }
            }
            Some(page)
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                if !Arc::ptr_eq(&expected_profile, &this.saved.profile)
                    || !this.history_viewport.current_read(read_epoch) { return; }
                this.loading=false;
                if saved_history_owner_current(&selection, &this.selected, &expected_profile, &this.saved.profile) {
                    #[cfg(all(test, feature = "standalone", debug_assertions))]
                    let result = result.filter(|_| !observe_tail || !super::local_cli::private_window::chat_enter::fail_history_read());
                    if observe_tail { this.settle_inline_send(result.is_some()); }
                    if handoff.as_ref().is_some_and(|(request, page, position, id)|
                        !Arc::ptr_eq(&expected_profile, &this.saved.profile)
                            || !this.handoff_history_navigation_current(request, *page, *position, id)) {
                        this.status = "The handoff review changed. Select a current source message.".into();
                    } else if comparison.as_ref().is_some_and(|(target,units,identity)|
                        !this.reply_comparison_navigation_current(identity,target,*units)) {
                        this.status="The comparison changed. Select a current reply to open it.".into();
                    } else if reviewed.as_ref().is_some_and(|hit| this.reviewed_history_hit(cx).as_ref() != Some(hit)) {
                        this.status = "The search changed. Select a current result.".into();
                    } else if let Some(page)=result.filter(|p|!(older||newer)||disjoint_page(&p.messages, &this.messages)){
                        // A scroll during a background read wins over its dispatch-time
                        // bookmark. Explicit navigation has its own target.
                        let mut restore = restore;
                        if let Some(start) = started {
                            let current = this.history_viewport.current_anchor();
                            if current != start {
                                if !refresh::can_restore(&page, current.as_ref()) {
                                    this.invalidate_reply_comparison_on_history_load(true);
                                    this.at_search_hit = true;
                                    this.status = "Reading position kept. Show latest messages to refresh.".into();
                                    cx.notify();
                                    return;
                                }
                                restore = current;
                            }
                        }
                        let resume_lost = resuming && restore.as_ref().is_some_and(|b| !refresh::resumable(&page,b));
                        let restore = restore.and_then(|mut b| {
                            if resuming && !refresh::top_row_matches(&page, &b) {
                                // Keep a verified body part where possible, but never
                                // reuse the old top pixel after its row changed.
                                b.offset = px(0.);
                                if let Some(part) = &b.position { b.id = part.message_id.clone(); }
                                else if !page.messages.iter().any(|m| m.id == b.id) { return None; }
                            }
                            if let Some(part) = &b.position {
                                let target = page.messages.iter().find(|m| m.id == part.message_id)?;
                                if target.reading_position() != b.position { return None; }
                                if !page.messages.iter().any(|m| m.id == b.id) {
                                    b.id = part.message_id.clone();
                                    b.offset = px(0.);
                                }
                            }
                            Some(b)
                        });
                        if !older && !newer {
                            this.at_search_hit = at_hit || restore.as_ref().is_some_and(|b| b.position.is_some());
                        }
                        if observe_tail && page.after.is_none() {
                            this.auto_preview.observe(page.messages.iter().rev().find(|m|m.role=="assistant"));
                        }
                        this.apply_saved_history(page,older,newer,restore);
                        if observe_tail { this.refresh_visible_summary(cx); }
                        this.notices.history_loaded(this.selected.as_ref());
                        this.status=if resume_lost {
                            "The previous reading position changed or is unavailable. Showing the current saved messages."
                        } else if this.messages.is_empty() {"No saved messages in this chat."} else {"Saved messages"}.into();
                        if let Some((_, _, position, _)) = handoff.as_ref() {
                            this.status = format!("Opened source message {position}. Your handoff review and edits are retained.").into();
                        }
                    }else if handoff.is_some(){
                        this.status = "The reviewed source message could not be verified. Your handoff review and edits are retained.".into();
                    }else if comparison.is_some(){
                        this.invalidate_reply_comparison_on_history_load(true);
                        this.status="The compared reply changed or could not be opened. Review the current saved history.".into();
                    }else if reviewed.is_some() {
                        this.invalidate_reply_comparison_on_history_load(true);
                        this.status = "This result changed or could not be read. Search again.".into();
                    }else{this.invalidate_reply_comparison_on_history_load(true);this.status="The saved history changed or could not be read. Reopen this chat to refresh it.".into();}
                }cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn apply_saved_history(&mut self, mut page: History, older: bool, newer: bool,restore:Option<history_viewport::Bookmark>) {
        self.invalidate_reply_comparison_on_history_load(!older&&!newer);
        self.reset_loaded_match();
        self.saved_context=self.selected.clone().zip(page.context_usage.take());
        let mut previous = None;
        let preserved=if older||newer {self.history_viewport.current_anchor()} else {None};
        let follow=(older||newer)&&self.history_viewport.state.is_following_tail();
        if older {
            self.before = page.before;
            // Keep the existing window allocation while paging upward.
            let added = page.messages.len();
            self.messages.append(&mut page.messages);
            self.messages.rotate_right(added);
        } else if newer {
            self.after = page.after;
            self.messages.append(&mut page.messages);
        } else {
            self.before = page.before;
            self.after = page.after;
            previous = Some(std::mem::replace(&mut self.messages, page.messages));
        }
        let requested=restore.or(preserved);
        self.trim_history_window(older,requested.as_ref().map(|a|a.id.as_str()));
        let anchor=requested.filter(|b|self.messages.iter().any(|m|m.id==b.id));
        let tail=self.after.is_none()&&anchor.is_none()&&(!older&&!newer||follow);
        self.history_viewport.apply_page(&self.messages,anchor,tail,self.after.is_none(),older||newer);
        self.remeasure_activity();
        if let Some(old) = previous {
            let closed_reader = self.response_actions.reader.take().is_some();
            for range in refresh::changed_ranges(&old, &self.messages, closed_reader) {
                self.history_viewport.state.remeasure_items(range);
            }
        }
    }
    fn trim_history_window(&mut self, discard_newer:bool, keep:Option<&str>) {
        let range=retained_window(&self.messages,discard_newer,keep);
        if range.end<self.messages.len() {
            self.messages.truncate(range.end);
            self.after=self.messages.last().map(|m|m.id.clone());
        }
        if range.start>0 {
            self.messages.drain(..range.start);
            self.before=self.messages.first().map(|m|m.id.clone());
        }
    }
    fn read_body_part(
        &mut self,
        id: String,
        offset: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let Some(msg) = self.messages.iter().find(|m| m.id == id) else {
            return;
        };
        let Some(task) = self.selected.as_ref().and_then(|s| s.task_id.clone()) else {
            return;
        };
        let revision = msg.revision.clone();
        let selection = self.selected.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            OrdinaryWorker::read_bootstrap_history_part(
                profile,
                &task,
                &id,
                &revision,
                offset,
                Instant::now() + READ_BUDGET,
            )
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value::<Message>(v).ok())
        });
        cx.spawn_in(w, async move |this, cx| {
            let part = job.await;
            let _ = this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&expected_profile, &this.saved.profile) { return; }
                this.loading = false;
                if saved_history_owner_current(&selection, &this.selected, &expected_profile, &this.saved.profile) {
                    if let Some((part, index)) = part.filter(|p| p.offset == offset).and_then(|p| {
                        this.messages
                            .iter()
                            .position(|m| m.id == p.id && m.role == p.role && m.revision == p.revision && m.text_length == p.text_length)
                            .map(|index| (p, index))
                    }) {
                        this.reset_loaded_match();
                        let msg=&mut this.messages[index];
                        msg.offset = part.offset;
                        msg.text = part.text;
                        msg.display_text = part.display_text;
                        msg.matched = None;
                        let changed=msg.id.clone();
                        let anchor = Bookmark { id: changed.clone(), offset: px(0.), top_layout: None, position: msg.reading_position() };
                        this.trim_history_window(index<this.messages.len()/2,Some(&changed));
                        this.history_viewport.apply(&this.messages,Some(anchor),false,this.after.is_none());
                        if let Some(row)=this.messages.iter().position(|m|m.id==changed) {
                            this.history_viewport.state.remeasure_items(row..row+1);
                        }
                    } else {
                        this.status =
                            "This message changed. Refresh the saved chat to read it again.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn has_starter_pair(&self) -> bool {
        if self.before.is_some() || self.at_search_hit || self.selected.is_none() {
            return false;
        }
        let [first, second, ..] = self.messages.as_slice() else { return false };
        setup_pair(first, second) && [first, second].iter().all(|m|
            !self.active_message_reader(m) && self.loaded_match_banner(m).is_none())
    }

    pub(super) fn transcript_row(&self,index:usize,cx:&mut Context<Self>)->AnyElement {
        let Some(message)=self.messages.get(index) else {return self.reply_row(index - self.messages.len(),cx);};
        // Keep the virtual list aligned with saved indices and reading positions.
        if index < 2 && self.has_starter_pair() {
            return div().h(px(1.)).into_any_element();
        }
        let normal=|| div().w_full().pb_2();
        let mut row=normal().flex().flex_col();
        if index+1==self.messages.len() && self.activity_in_history() {
            row=row.children(self.transcript_activity(cx));
        }
        row.child(self.render_saved_message(message,self.busy(),cx)).into_any_element()
    }

    pub(super) fn render_saved_message(
        &self,
        message: &Message,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut row = div().w_full().flex().flex_col();
        if let Some(size) = message.omitted_size {
            let description = format!("Saved {} message omitted because it exceeds the history display limit ({} text bytes, {} metadata bytes). No message content or attachments are available here. Review the original saved record with a compatible reader.", message.role, size.text_bytes, size.metadata_bytes);
            return row.child(div().id(SharedString::from(format!("ordinary.saved-message.omitted.{}", message.id)))
                .role(Role::Status).child(description));
        }
        if let Some(preview) = self.saved_screenshot(message, cx) {
            row = row.child(preview);
        }
        if let Some(banner) = self.loaded_match_banner(message) {
            row = row.child(banner);
        } else if let Some((start, text)) = &message.matched {
            let end = start + text.encode_utf16().count() - 1;
            let first = start / BODY_UNITS + 1;
            let last = end / BODY_UNITS + 1;
            let label = if first == last {
                format!("Match · {text}")
            } else {
                format!("Match across parts {first}–{last} · {text}")
            };
            row = row.child(div().id(SharedString::from(format!("ordinary.saved-match.{}", message.id)))
                .role(Role::Group).aria_label(label.clone()).child(label));
        }
        row.child(self.saved_message_content(message, busy, cx))
    }

    fn saved_message_content(
        &self,
        message: &Message,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = &message.id;
        let body = message.display_text.as_deref().unwrap_or(&message.text);
        let (label, content, reader_actions) = self.saved_message_reader(message, body, busy, cx);
        let mut group = div()
            .id(SharedString::from(format!("ordinary.saved-message.{id}")))
            .role(Role::Group)
            .aria_label(label)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(content);
        let mut research_actions = None;
        // Only extract from the complete, original message, never a shortened
        // display projection. These are references, not verified citations.
        if message.role == "assistant" && message.offset == 0 && !message.capture_truncated
            && message.text_length == message.text.encode_utf16().count()
            && message.display_text.as_ref().is_none_or(|display| display == &message.text)
        {
            let key = (self.selected.clone(), message.id.clone(), message.revision.clone());
            let expanded = self.history_tools.research_open.as_ref() == Some(&key);
            let mut actions = div().flex().items_center().gap_1().flex_wrap();
            if message.text.contains("https://") || message.text.contains("http://") {
                actions = actions.child(Button::new(SharedString::from(format!("ordinary.history.{id}.sources.toggle")))
                    .ghost().compact().label(if expanded { "Hide sources" } else { "Sources" })
                    .on_activate(false, cx.listener(move |this, _, _, cx| {
                        if this.selected == key.0 {
                            this.history_tools.research_open = (!expanded).then(|| key.clone());
                            cx.notify();
                        }
                    })));
            }
            if expanded {
                let links = musebench_core::research::source_links(&message.text);
                if !links.is_empty() {
                    let export = musebench_core::research::source_link_export(&links);
                    let source_id = message.id.clone();
                    let revision = message.revision.clone();
                    let owner = self.selected.clone();
                    let mut sources = div().flex().flex_col().gap_1().child("Source links in this message - unverified");
                    for link in &links { sources = sources.child(div().child(link.clone())); }
                    sources = sources.child(Button::new(SharedString::from(format!("ordinary.history.{id}.sources.copy")))
                        .label("Copy source links")
                        .accessibility_label("Copy unverified source links from this message")
                        .on_activate(busy, cx.listener(move |this, _, w, cx| {
                            if w.is_visible() && w.is_window_active() && this.selected == owner
                                && this.selected == this.saved.sidebar.active
                                && this.messages.iter().any(|m| m.id == source_id && m.revision == revision)
                            {
                                cx.write_to_clipboard(ClipboardItem::new_string(export.clone()));
                                this.status = "Source links copied; they have not been verified.".into();
                                cx.notify();
                            }
                        })));
                    group = group.child(div().id(SharedString::from(format!("ordinary.history.{id}.sources")))
                        .max_h(px(176.)).overflow_y_scroll().child(sources));
                } else {
                    group = group.child("No complete source links found.");
                }
            }
            let export_id = message.id.clone();
            let export_revision = message.revision.clone();
            let export_text = message.text.clone();
            actions = actions.child(Button::new(SharedString::from(format!("ordinary.history.{id}.research.save"))).ghost().compact()
                .icon(ShellIcon::Save).accessibility_label("Save response and links").tooltip("Save response and links as Word-compatible RTF")
                .on_activate(busy || self.history_tools.exporting, cx.listener(move |this, _, w, cx| {
                    research_export::save(this, export_id.clone(), export_revision.clone(), export_text.clone(), w, cx);
                })));
            research_actions = Some(actions);
        }
        if let Some(selected) = self.selected.as_ref().filter(|s| Some(*s) == self.saved.sidebar.active.as_ref()) {
            for link in &message.preview_links {
                let target = selected.clone();
                let index = link.index;
                let message_id = id.clone();
                let revision = message.revision.clone();
                let button = Button::new(SharedString::from(format!("ordinary.history.{id}.preview.{index}")))
                    .label(format!("Preview {}", link.title))
                    .on_activate(self.message_document_busy(), cx.listener(move |this, _, w, cx| {
                        this.show_message_document(target.clone(), message_id.clone(), revision.clone(), index, w, cx)
                    }));
                group = group.child(button);
            }
        }
        if message.text_length > BODY_UNITS && !self.active_message_reader(message) {
            group = group.child(format!(
                "Text part {} of {}",
                message.offset / BODY_UNITS + 1,
                message.text_length.div_ceil(BODY_UNITS)
            ));
            for (direction, label, offset) in [
                (
                    "previous",
                    "Previous part",
                    message.offset.checked_sub(BODY_UNITS),
                ),
                (
                    "next",
                    "Next part",
                    (message.offset + BODY_UNITS < message.text_length)
                        .then_some(message.offset + BODY_UNITS),
                ),
            ] {
                if let Some(offset) = offset {
                    let message_id = id.clone();
                    group = group.child(
                        Button::new(SharedString::from(format!(
                            "ordinary.history.{id}.body.{direction}"
                        )))
                        .label(label)
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, w, cx| {
                                this.read_body_part(message_id.clone(), offset, w, cx)
                            }),
                        ),
                    );
                }
            }
        }
        if message.capture_truncated {
            group = group.child("The original history capture was truncated.");
        }
        group=self.render_response_actions(message,group,reader_actions,research_actions,cx);
        for (i, a) in message.attachments.iter().enumerate() {
            group = group.child(a.label());
            if let Some(button) = self.saved_screenshot_button(message, i, busy, cx) {
                group = group.child(button);
            }
            if let Some(text) = &a.snapshot {
                let state = message.source.filter(|(index, _)| *index == i);
                let message_id = id.clone();
                group = group.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.history.{id}.source.{i}"
                    )))
                    .label(if state.is_some() {
                        "Hide saved source"
                    } else {
                        "Read saved source"
                    })
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(m) = this.messages.iter_mut().find(|m| m.id == message_id) {
                                m.source = if state.is_some() { None } else { Some((i, 0)) };
                            }
                            cx.notify();
                        }),
                    ),
                );
                if let Some((_, part)) = state {
                    group = group.child(
                        text.chars()
                            .skip(part * 1400)
                            .take(1400)
                            .collect::<String>(),
                    );
                    let parts = text.chars().count().div_ceil(1400).max(1);
                    let message_id = id.clone();
                    if parts > 1 {
                        let previous_message = message_id.clone();
                        let previous_revision = message.revision.clone();
                        let next_revision = message.revision.clone();
                        group = group.child(
                            Button::new(SharedString::from(format!(
                                "ordinary.history.{id}.source.{i}.previous"
                            )))
                            .label("Previous saved source part")
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.messages.iter_mut().find(|m| m.id == previous_message
                                        && m.revision == previous_revision && m.source == Some((i, part))) {
                                        m.source = Some((i, previous_source_page(part, parts)));
                                    }
                                    cx.notify();
                                }),
                            ),
                        );
                        group = group.child(
                            Button::new(SharedString::from(format!(
                                "ordinary.history.{id}.source.{i}.page"
                            )))
                            .label(format!("Saved source part {} of {parts} · Next", part + 1))
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(m) =
                                        this.messages.iter_mut().find(|m| m.id == message_id
                                            && m.revision == next_revision && m.source == Some((i, part)))
                                    {
                                        m.source = Some((i, (part + 1) % parts));
                                    }
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                }
            }
        }
        if message.unverified_attachments {
            group = group.child("Some saved attachment details could not be verified.");
        }
        group
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn oversized_saved_history_placeholder_is_not_content() {
    let row: Message = serde_json::from_value(serde_json::json!({
        "id":"oversized", "role":"assistant", "revision":"navigation-only",
        "offset":0, "textLength":0, "text":"", "captureTruncated":true,
        "omittedSize":{"textBytes":8000000,"metadataBytes":42},
        "previewLinks":[{"index":0,"title":"not available"}]
    })).unwrap();
    assert!(row.omitted());
    assert!(row.incomplete_response());
    assert!(row.comparison_units().is_none());
    assert!(row.recall_candidate_units().is_none());
    assert!(!row.contains_preview("oversized", "navigation-only", 0));
    assert_eq!(row.omitted_size.unwrap().text_bytes, 8000000);
    let user: Message = serde_json::from_value(serde_json::json!({
        "id":"user-oversized", "role":"user", "revision":"navigation-only",
        "offset":0, "textLength":0, "text":"", "captureTruncated":true,
        "omittedSize":{"textBytes":8000000,"metadataBytes":42}
    })).unwrap();
    assert!(user.recall_text().is_none());
    assert!(user.recall_candidate_units().is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn starter_pair_keeps_user_text_and_actionable_messages() {
    let message = |text: &str| -> Message {
        serde_json::from_value(serde_json::json!({
            "id":"fixture", "role":"system", "text":text, "revision":"one",
            "textLength":text.encode_utf16().count(), "offset":0
        })).unwrap()
    };
    let first = message("Muse chat started. Send a request to connect with your selected approval access. Planning is optional; execution access is set in your connection settings.");
    let mut plan = message("Review the request and local project. Describe the intended change, then approve this plan before accepting work.");
    assert!(setup_pair(&first, &plan));
    assert!(!setup_pair(&first, &message("Approval required")));
    plan.matched = Some((0, "plan".into()));
    assert!(!setup_pair(&first, &plan));
    plan.matched = None;
    plan.role = "user".into();
    assert!(!setup_pair(&first, &plan));
    plan.role = "system".into();
    plan.unverified_attachments = true;
    assert!(!setup_pair(&first, &plan));
}
