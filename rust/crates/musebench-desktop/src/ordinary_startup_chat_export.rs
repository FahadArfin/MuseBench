use super::*;
use musebench_platform::ordinary_profile::{ColdComposerError, DatasetPairChunk, DatasetPairPage, DatasetSearch};
use std::collections::BTreeMap;

const DATASET_PAGE_SIZE:usize=20;

fn dataset_ime_safe(native: bool, marked: bool) -> bool { !native && !marked }

#[derive(Clone, Copy, PartialEq, Eq)]
enum PairFilter { All, Included, Excluded, Shortened }
impl PairFilter {
    fn matches(self, excluded:bool, shortened:bool) -> bool {
        match self { Self::All => true, Self::Included => !excluded, Self::Excluded => excluded, Self::Shortened => shortened }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct VisibleBulkReview {
    version:u64,
    filter:PairFilter,
    offset:usize,
    query:String,
    pairs:Vec<(usize,[u8;32])>,
    exclude:bool,
}

fn visible_pairs(page:&DatasetPairPage, omitted:&BTreeMap<usize,[u8;32]>, filter:PairFilter) -> Vec<(usize,[u8;32])> {
    page.pairs.iter().filter(|pair|filter.matches(omitted.contains_key(&pair.index), pair.user_shortened || pair.assistant_shortened))
        .map(|pair|(pair.index,pair.digest)).collect()
}

fn visible_review_current(review:&VisibleBulkReview, page:&DatasetPairPage, omitted:&BTreeMap<usize,[u8;32]>, filter:PairFilter, version:u64, query:&str) -> bool {
    review.version==version && review.filter==filter && review.offset==page.offset
        && review.query==query && !review.pairs.is_empty()
        && review.pairs==visible_pairs(page,omitted,filter)
}

fn dataset_focus_safe(current: bool, visible: bool, active: bool, native: bool, marked: bool, focus_unchanged: bool) -> bool {
    current && visible && active && dataset_ime_safe(native, marked) && focus_unchanged
}

#[derive(Clone)]
struct SourceReview {
    digest: String,
    summary: String,
    dataset_revision: Option<[u8;32]>,
}

impl SourceReview {
    fn matches(&self, body: &Transcript) -> bool {
        body.archive_review() == Some((self.digest.as_str(), self.summary.as_str()))
            && self.dataset_revision.is_none_or(|expected|body.dataset_revision().ok()==Some(expected))
    }
}

#[derive(Clone)]
struct CuratedReview {
    digest: String,
    summary: String,
    bytes: usize,
}

fn neighboring_exclusions(omitted:&BTreeMap<usize,[u8;32]>, anchor:usize) -> (Option<usize>,Option<usize>) {
    (omitted.range(..anchor).next_back().map(|(index,_)|*index),
     omitted.range((std::ops::Bound::Excluded(anchor),std::ops::Bound::Unbounded))
        .next().map(|(index,_)|*index))
}

fn restore_selection(omitted:&mut BTreeMap<usize,[u8;32]>, undo:&mut Vec<BTreeMap<usize,[u8;32]>>, redo:&mut Vec<BTreeMap<usize,[u8;32]>>, is_undo:bool) -> bool {
    let selection=if is_undo { undo.pop() } else { redo.pop() };
    let Some(selection)=selection else{return false;};
    let previous=std::mem::replace(omitted,selection);
    if is_undo { redo.push(previous); } else { undo.push(previous); }
    true
}

// Only complete, already privacy-filtered page previews participate. The key
// remains local and is never added to an export or a diagnostic.
fn near_duplicate_groups(page:&DatasetPairPage) -> Vec<Vec<(usize,[u8;32])>> {
    fn normalize(text:&str)->String {
        text.split_whitespace().flat_map(|part|part.chars().flat_map(char::to_lowercase).chain(std::iter::once(' '))).collect()
    }
    let mut groups=BTreeMap::<(String,String),Vec<(usize,[u8;32])>>::new();
    for pair in &page.pairs {
        if pair.user_shortened || pair.assistant_shortened {continue;}
        groups.entry((normalize(&pair.user),normalize(&pair.assistant))).or_default().push((pair.index,pair.digest));
    }
    groups.into_values().filter(|group|group.len()>1).collect()
}

fn select_page(omitted:&mut BTreeMap<usize,[u8;32]>, pairs:&[(usize,[u8;32])], exclude:bool) -> bool {
    let mut changed=false;
    for &(index,digest) in pairs {
        if exclude {
            if !omitted.contains_key(&index) {omitted.insert(index,digest);changed=true;}
        } else if omitted.get(&index)==Some(&digest) {
            omitted.remove(&index);changed=true;
        }
    }
    changed
}

#[cfg(test)]
mod exclusion_navigation_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn selection_history_restores_bulk_and_redoes() {
        let mut omitted=BTreeMap::from([(1,[1;32]),(2,[2;32])]);
        let mut undo=vec![BTreeMap::new()];
        let mut redo=Vec::new();
        assert!(restore_selection(&mut omitted,&mut undo,&mut redo,true));
        assert!(omitted.is_empty());
        assert!(restore_selection(&mut omitted,&mut undo,&mut redo,false));
        assert_eq!(omitted.len(),2);
        assert!(!restore_selection(&mut omitted,&mut undo,&mut redo,false));
    }
    #[::core::prelude::v1::test]
    fn page_bulk_changes_only_matching_rows_and_is_reversible() {
        let page=[(1,[1;32]),(2,[2;32])];
        let mut omitted=BTreeMap::from([(9,[9;32])]);
        let before=omitted.clone();
        assert!(select_page(&mut omitted,&page,true));
        let selected=omitted.clone();
        assert!(!select_page(&mut omitted,&page,true));
        let mut undo=vec![before.clone()];let mut redo=Vec::new();
        assert!(restore_selection(&mut omitted,&mut undo,&mut redo,true));
        assert_eq!(omitted,before);
        assert!(restore_selection(&mut omitted,&mut undo,&mut redo,false));
        assert_eq!(omitted,selected);
        assert!(select_page(&mut omitted,&page,false));
        assert_eq!(omitted,before);
    }
    #[::core::prelude::v1::test]
    fn near_duplicate_review_is_page_bounded_and_skips_shortened_text() {
        use musebench_platform::ordinary_profile::DatasetPairPreview;
        let pair=|index,user:&str,assistant:&str,shortened|DatasetPairPreview {
            index,digest:[index as u8;32],user:user.into(),assistant:assistant.into(),
            user_shortened:shortened,assistant_shortened:false,
        };
        let page=DatasetPairPage {total:4,offset:0,pairs:vec![
            pair(0,"Hello  WORLD","Answer\nHere",false),
            pair(1," hello world ","answer here",false),
            pair(2,"Hello world","Different",false),
            pair(3,"hello world","answer here",true),
        ]};
        let groups=near_duplicate_groups(&page);
        assert_eq!(groups,vec![vec![(0,[0;32]),(1,[1;32])]]);
        let mut omitted=BTreeMap::new();
        assert!(select_page(&mut omitted,&groups[0],true));
        assert_eq!(omitted.len(),2);
        assert!(select_page(&mut omitted,&groups[0],false));
        assert!(omitted.is_empty());
    }
    #[::core::prelude::v1::test]
    fn page_filter_is_read_only_and_uses_both_preview_flags() {
        assert!(PairFilter::All.matches(false,false));
        assert!(PairFilter::All.matches(true,true));
        assert!(PairFilter::Included.matches(false,true));
        assert!(!PairFilter::Included.matches(true,true));
        assert!(PairFilter::Excluded.matches(true,false));
        assert!(!PairFilter::Excluded.matches(false,false));
        assert!(PairFilter::Shortened.matches(false,true));
        assert!(!PairFilter::Shortened.matches(true,false));
    }
    #[::core::prelude::v1::test]
    fn visible_review_rechecks_filter_query_version_and_identity() {
        use musebench_platform::ordinary_profile::DatasetPairPreview;
        let pair=|index,shortened|DatasetPairPreview { index,digest:[index as u8;32],user:"u".into(),assistant:"a".into(),user_shortened:shortened,assistant_shortened:false };
        let mut page=DatasetPairPage {total:2,offset:0,pairs:vec![pair(0,true),pair(1,false)]};
        let mut omitted=BTreeMap::new();
        let review=VisibleBulkReview {version:3,filter:PairFilter::Shortened,offset:0,query:"needle".into(),pairs:visible_pairs(&page,&omitted,PairFilter::Shortened),exclude:true};
        assert!(visible_review_current(&review,&page,&omitted,PairFilter::Shortened,3,"needle"));
        assert!(!visible_review_current(&review,&page,&omitted,PairFilter::All,3,"needle"));
        assert!(!visible_review_current(&review,&page,&omitted,PairFilter::Shortened,4,"needle"));
        assert!(!visible_review_current(&review,&page,&omitted,PairFilter::Shortened,3,"other"));
        page.offset=20;
        assert!(!visible_review_current(&review,&page,&omitted,PairFilter::Shortened,3,"needle"));
        page.offset=0;
        page.pairs[0].digest=[9;32];
        assert!(!visible_review_current(&review,&page,&omitted,PairFilter::Shortened,3,"needle"));
        assert!(select_page(&mut omitted,&review.pairs,true));
        assert!(omitted.contains_key(&0));
        assert!(!omitted.contains_key(&1));
    }
    #[::core::prelude::v1::test]
    fn finds_strict_neighbors_without_wrapping() {
        let omitted=BTreeMap::from([(0,[1;32]),(20,[2;32]),(42,[3;32])]);
        assert_eq!(neighboring_exclusions(&omitted,20),(Some(0),Some(42)));
        assert_eq!(neighboring_exclusions(&omitted,0),(None,Some(20)));
        assert_eq!(neighboring_exclusions(&omitted,50),(Some(42),None));
        assert_eq!(neighboring_exclusions(&BTreeMap::new(),0),(None,None));
    }
}

struct DatasetCuration {
    page: DatasetPairPage,
    filter: PairFilter,
    visible_review: Option<VisibleBulkReview>,
    full: Option<DatasetPairChunk>,
    row_focus: FocusHandle,
    chunk_focus: FocusHandle,
    omitted: BTreeMap<usize,[u8;32]>,
    undo: Vec<BTreeMap<usize,[u8;32]>>,
    redo: Vec<BTreeMap<usize,[u8;32]>>,
    curated: Option<CuratedReview>,
    version: u64,
    jump: Entity<InputState>,
    _jump_change: Subscription,
    search: Entity<InputState>,
    _search_change: Subscription,
    search_results: Option<DatasetSearch>,
    focused_pair: Option<usize>,
    near_review: bool,
    scroll: ScrollHandle,
}

impl DatasetCuration {
    fn remember_selection(&mut self) {
        if self.undo.len() == 64 { self.undo.remove(0); }
        self.undo.push(self.omitted.clone());
        self.redo.clear();
    }

    fn omissions(&self) -> Vec<(usize,[u8;32])> {
        self.omitted.iter().map(|(index,digest)|(*index,*digest)).collect()
    }
}

// Only the current bounded preview page and exact excluded line identities
// are retained. Recapture the original before pagination, curation and saving.
pub(super) struct Review {
    pub(super) scope: Source,
    owner: Selection,
    profile: Arc<OrdinaryProfile>,
    ticket: Arc<()>,
    source: SourceReview,
    dataset: Option<DatasetCuration>,
    expires: Instant,
}

pub(super) struct ExportCheck {
    source: SourceReview,
    curated: Option<(Vec<(usize,[u8;32])>,CuratedReview)>,
}

impl ExportCheck {
    pub(super) fn prepare(self, body: Transcript) -> Result<Transcript,ColdComposerError> {
        if !self.source.matches(&body) { return Err(ColdComposerError::Stale); }
        if let Some((omissions, expected)) = self.curated {
            let body = body.dataset_exclude(&omissions)?;
            if expected.bytes == 0 || body.bytes() != expected.bytes
                || body.archive_review()!=Some((expected.digest.as_str(),expected.summary.as_str())) {
                return Err(ColdComposerError::Stale);
            }
            body.dataset_confirm_export(self.source.dataset_revision.ok_or(ColdComposerError::Stale)?,
                &expected.digest,expected.bytes)
        } else {
            Ok(body)
        }
    }
}

impl Review {
    pub(super) fn current(&self, owner: &Selection, profile:&Arc<OrdinaryProfile>) -> bool {
        self.owner == *owner && Arc::ptr_eq(&self.profile,profile) && Instant::now() < self.expires
    }

    pub(super) fn invalidate_callbacks(&mut self) {
        if let Some(dataset)=&mut self.dataset {
            dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
        }
    }

    fn save_digest(&self) -> Option<&str> {
        if self.scope==Source::Dataset {
            Some(self.dataset.as_ref()?.curated.as_ref().filter(|review|review.bytes>0)?.digest.as_str())
        } else {
            Some(self.source.digest.as_str())
        }
    }

    pub(super) fn write_check(&self) -> Option<ExportCheck> {
        let curated = if self.scope == Source::Dataset {
            let dataset = self.dataset.as_ref()?;
            let expected = dataset.curated.clone().filter(|review|review.bytes>0)?;
            Some((dataset.omissions(),expected))
        } else { None };
        Some(ExportCheck { source:self.source.clone(), curated })
    }
}

#[derive(Clone, Copy)]
enum DatasetPreparation {
    Page { offset:usize, focus:Option<usize> },
    SearchPage { index:usize, digest:[u8;32] },
    Chunk { index:usize, digest:[u8;32], part:usize },
    Curate,
}
enum DatasetPreviewResult {
    Page(DatasetPairPage,Option<usize>),
    Chunk(DatasetPairChunk),
    Curated(CuratedReview),
}

impl OrdinaryStartupView {
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn palette_review_chat_zip(
        &mut self, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.section != crate::ordinary_startup_view::Section::Code
            || self.history_tools.exporting || self.history_owner().is_none() || !self.palette_available(cx)
        {
            return;
        }
        // Open the existing history review panel so the archive summary and
        // separate save confirmation remain visible and authoritative.
        if self.show_chat_find(true, w, cx) {
            self.review_chat_archive(Source::PortableArchive, w, cx);
        }
    }

    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn palette_review_chat_dataset(
        &mut self, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.section != crate::ordinary_startup_view::Section::Code
            || self.history_tools.exporting || self.history_owner().is_none() || !self.palette_available(cx)
            || !w.is_visible() || !w.is_window_active()
        { return; }
        if self.show_chat_find(true, w, cx) {
            self.review_chat_archive(Source::Dataset, w, cx);
        }
    }

    pub(super) fn dataset_review_route(&self) -> bool {
        !self.closing && !self.opening && !self.has_full_view() &&
            (self.section == Section::Code && self.history_tools.visible
                && self.history_tools.recall.is_none() && self.history_tools.share.is_none()
                || self.section == Section::Appearance && self.selected_settings_category()==Some("general"))
    }

    fn review_chat_archive(&mut self, scope: Source, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.history_owner() else { return; };
        if self.busy() || self.history_tools.exporting || self.history_tools.dataset_private() || self.opening || self.closing
            || scope==Source::Dataset && (!self.dataset_review_route() || !w.is_visible() || !w.is_window_active())
            || !self.allow_native_navigation(w, cx) { return; }
        let Some(task) = owner.task_id.clone() else { return; };
        let project = owner.project_id.clone();
        let profile = self.saved.profile.clone();
        let source_profile = profile.clone();
        self.history_tools.archive = None;
        self.history_tools.exporting = true;
        self.status = if scope == Source::Dataset { "Checking completed text-only pairs…" } else { "Checking saved messages and their attachments…" }.into();
        let job = cx.background_executor().spawn(async move {
            let body = Transcript::capture(source_profile, &project, &task, scope,
                Instant::now() + Duration::from_secs(30)).ok()?;
            let (digest, summary) = body.archive_review()?;
            let dataset_revision = if scope == Source::Dataset { Some(body.dataset_revision().ok()?) } else { None };
            let source = SourceReview { digest:digest.to_owned(),summary:summary.to_owned(),dataset_revision };
            let page = if scope==Source::Dataset && body.bytes()>0 {
                Some(body.dataset_pairs(0).ok()?)
            } else { None };
            Some((source,body.bytes(),page))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view,w,cx| {
                view.history_tools.exporting = false;
                if !view.closing && !view.opening && view.history_owner().as_ref() == Some(&owner)
                    && Arc::ptr_eq(&view.saved.profile,&profile)
                    && (scope!=Source::Dataset || view.dataset_review_route() && w.is_visible()) {
                    if let Some((source, bytes, page)) = result {
                        if scope == Source::Dataset && bytes == 0 {
                            view.status = format!("{}. No verified text-only pairs to save.",source.summary);
                            cx.notify();
                            return;
                        }
                        let ticket=Arc::new(());
                        let dataset=page.map(|page|{
                            let jump=cx.new(|cx|InputState::new(w,cx).placeholder("Pair number")
                                .validate(|s,_|s.len()<=5 && s.bytes().all(|byte|byte.is_ascii_digit())));
                            let jump_ticket=ticket.clone();
                            let change=cx.subscribe_in(&jump,w,move|view,field,event,w,cx|{
                                if matches!(event,InputEvent::PressEnter{secondary:false,shift:false}) {
                                    if !field.read(cx).focus_handle(cx).is_focused(w) || shortcuts::native_composition()
                                        || field.update(cx, |input,cx| input.marked_text_range(w,cx).is_some()) { return; }
                                    view.jump_dataset_pair(jump_ticket.clone(),field,None,w,cx);
                                } else if matches!(event,InputEvent::Change) { cx.notify(); }
                            });
                            let search=cx.new(|cx|InputState::new(w,cx).placeholder("Search candidate text")
                                .validate(|s,_|s.len()<=128 && !s.chars().any(char::is_control)));
                            let search_change=cx.subscribe_in(&search,w,move|view,field,event,_,cx| {
                                if matches!(event,InputEvent::Change) {
                                    if let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()).filter(|d|&d.search==field) {
                                        dataset.search_results=None; dataset.full=None;
                                        dataset.version=dataset.version.wrapping_add(1);
                                    }
                                    cx.notify();
                                }
                            });
                            DatasetCuration { page,search,_search_change:search_change,search_results:None,filter:PairFilter::All,visible_review:None,full:None,row_focus:cx.focus_handle(),chunk_focus:cx.focus_handle(),omitted:BTreeMap::new(),undo:Vec::new(),redo:Vec::new(),curated:None,version:0,near_review:false,
                                jump,_jump_change:change,focused_pair:None,scroll:ScrollHandle::new() }
                        });
                        if scope==Source::Dataset { view.app_control.suspend_document_frame(); }
                        view.history_tools.archive = Some(Review {
                            scope, owner, profile, source, dataset, ticket,
                            expires: Instant::now() + Duration::from_secs(300),
                        });
                        view.status = "Review the local export before saving.".into();
                    } else if scope == Source::Dataset {
                        view.status = "Could not verify the saved chat within the dataset limits of 25,000 messages and 16 MiB of JSONL.".into();
                    } else {
                        view.status = "Could not verify the saved history or fit the archive limits of 25,000 messages, 16 MiB of text, a 32 MiB JSON manifest and 4,096 files totaling 64 MiB. Reopen the chat when idle or export Markdown.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn dataset_review_current(&self, ticket:&Arc<()>) -> bool {
        self.dataset_review_route() && self.history_tools.archive.as_ref().is_some_and(|review|
            review.scope==Source::Dataset && Arc::ptr_eq(&review.ticket,ticket)
                && self.history_owner().as_ref().is_some_and(|owner|review.current(owner,&self.saved.profile)))
    }

    // Schedule after rendering, and recheck ownership, identity, IME and focus.
    fn schedule_dataset_focus(
        cx:&mut Context<Self>, w:&mut Window, ticket:Arc<()>, version:u64,
        index:usize, chunk:Option<([u8;32],usize)>, prior:Option<FocusHandle>,
    ) {
        cx.defer_in(w,move|view,w,cx| {
            if !view.dataset_review_current(&ticket) { return; }
            let Some(dataset)=view.history_tools.archive.as_ref().and_then(|r|r.dataset.as_ref()) else {return;};
            let identity = dataset.version==version && match chunk {
                Some((digest,part)) => dataset.full.as_ref().is_some_and(|v| v.index==index && v.digest==digest && v.part==part),
                None => dataset.full.is_none() && dataset.focused_pair==Some(index)
                    && dataset.page.pairs.iter().any(|pair| pair.index==index),
            };
            let marked=dataset.jump.update(cx,|input,cx|input.marked_text_range(w,cx).is_some());
            let unchanged=w.focused(cx).is_none() || w.focused(cx)==prior;
            if !dataset_focus_safe(identity,w.is_visible(),w.is_window_active(),shortcuts::native_composition(),marked,unchanged) {return;}
            if chunk.is_some() { dataset.chunk_focus.focus(w,cx); } else { dataset.row_focus.focus(w,cx); }
        });
    }

    fn jump_dataset_pair(
        &mut self,ticket:Arc<()>,field:&Entity<InputState>,expected_version:Option<u64>,
        w:&mut Window,cx:&mut Context<Self>,
    ) {
        if self.busy() || self.history_tools.exporting || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !self.dataset_review_current(&ticket) {return;}
        let Some(dataset)=self.history_tools.archive.as_ref().and_then(|r|r.dataset.as_ref()) else{return;};
        if &dataset.jump!=field || expected_version.is_some_and(|version|dataset.version!=version)
            || field.update(cx,|input,cx|input.marked_text_range(w,cx).is_some()){return;}
        let value=field.read(cx).value();
        let pair=value.parse::<usize>().ok().filter(|number|*number>0 && *number<=dataset.page.total);
        let Some(number)=pair else {
            self.status=format!("Enter a pair number from 1 to {}.",dataset.page.total);
            cx.notify();
            return;
        };
        let offset=dataset.page.offset;
        let version=dataset.version;
        let index=number-1;
        self.prepare_dataset_review(ticket,offset,version,DatasetPreparation::Page {
            offset:index/DATASET_PAGE_SIZE*DATASET_PAGE_SIZE,focus:Some(index),
        },w,cx);
    }

    fn prepare_dataset_review(
        &mut self, ticket:Arc<()>, expected_offset:usize, expected_version:u64, request:DatasetPreparation,
        w:&mut Window, cx:&mut Context<Self>,
    ) {
        if self.busy() || self.history_tools.exporting || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !self.dataset_review_current(&ticket) { return; }
        let Some(review)=self.history_tools.archive.as_ref() else{return;};
        let Some(dataset)=review.dataset.as_ref().filter(|dataset|dataset.page.offset==expected_offset
            && dataset.version==expected_version) else{return;};
        if !dataset_ime_safe(shortcuts::native_composition(), dataset.jump.update(cx, |input,cx| input.marked_text_range(w,cx).is_some())
            || dataset.search.update(cx, |input,cx| input.marked_text_range(w,cx).is_some())) { return; }
        if let DatasetPreparation::SearchPage { index, digest } = request {
            if !dataset.search_results.as_ref().is_some_and(|r|r.hits.contains(&(index,digest))) { return; }
        }
        if let DatasetPreparation::Chunk { index, digest, .. } = request {
            if !dataset.page.pairs.iter().any(|pair|pair.index==index && pair.digest==digest) { return; }
        }
        let source=review.source.clone();
        let profile=review.profile.clone();
        let owner=review.owner.clone();
        let Some(task)=owner.task_id else{return;};
        let omissions=dataset.omissions();
        let deadline=review.expires.min(Instant::now()+Duration::from_secs(30));
        let total=dataset.page.total;
        let prior_focus=w.focused(cx);
        self.app_control.suspend_document_frame();
        self.history_tools.exporting=true;
        self.status=match request {
            DatasetPreparation::Page { .. } | DatasetPreparation::SearchPage { .. }=>"Checking the requested pair page…",
            DatasetPreparation::Chunk { .. }=>"Checking the selected pair…",
            DatasetPreparation::Curate=>"Checking your curated pair selection…",
        }.into();
        let job=cx.background_executor().spawn(async move{
            let body=Transcript::capture(profile,&owner.project_id,&task,Source::Dataset,deadline)?;
            if !source.matches(&body){return Err(ColdComposerError::Stale);}
            match request {
                DatasetPreparation::Page { offset,focus }=>{
                    let page=body.dataset_pairs(offset)?;
                    if page.total!=total || page.offset!=offset
                        || focus.is_some_and(|index|!page.pairs.iter().any(|pair|pair.index==index)) {
                        return Err(ColdComposerError::Stale);
                    }
                    Ok(DatasetPreviewResult::Page(page,focus))
                }
                DatasetPreparation::SearchPage { index, digest }=>{
                    let offset=index/DATASET_PAGE_SIZE*DATASET_PAGE_SIZE;
                    let page=body.dataset_pairs(offset)?;
                    if page.total!=total || page.offset!=offset || !page.pairs.iter().any(|pair|pair.index==index && pair.digest==digest) {return Err(ColdComposerError::Stale);}
                    Ok(DatasetPreviewResult::Page(page,Some(index)))
                }
                DatasetPreparation::Chunk { index, digest, part }=>{
                    Ok(DatasetPreviewResult::Chunk(body.dataset_pair_chunk(index,digest,part)?))
                }
                DatasetPreparation::Curate=>{
                    let body=body.dataset_exclude(&omissions)?;
                    let (digest,summary)=body.archive_review().ok_or(ColdComposerError::Stale)?;
                    Ok(DatasetPreviewResult::Curated(CuratedReview {
                        digest:digest.to_owned(),summary:summary.to_owned(),bytes:body.bytes(),
                    }))
                }
            }
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=job.await;
            let _=this.update_in(cx,|view,w,cx|{
                view.history_tools.exporting=false;
                if !w.is_visible() || !view.dataset_review_current(&ticket)
                    || !view.history_tools.archive.as_ref().and_then(|r|r.dataset.as_ref())
                        .is_some_and(|dataset|dataset.version==expected_version && dataset.page.offset==expected_offset) {
                    if view.history_tools.archive.as_ref().is_some_and(|review|Arc::ptr_eq(&review.ticket,&ticket)) {
                        view.history_tools.archive=None;
                    }
                    view.status="The selected chat or export review changed. Review again.".into();
                } else {
                    view.app_control.suspend_document_frame();
                    let Some(dataset)=view.history_tools.archive.as_mut().and_then(|review|review.dataset.as_mut()) else{return;};
                    dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
                    match result {
                        Ok(DatasetPreviewResult::Page(page,focus))=>{
                            dataset.page=page;
                            dataset.filter=PairFilter::All;
                            dataset.focused_pair=focus;
                            dataset.scroll=ScrollHandle::new();
                            if let Some(index)=focus {
                                if let Some(row)=dataset.page.pairs.iter().position(|pair|pair.index==index) {
                                    dataset.scroll.scroll_to_top_of_item(row);
                                }
                                let version=dataset.version;
                                view.status=format!("Showing pair {}. Review its text and inclusion.",index+1);
                                Self::schedule_dataset_focus(cx,w,ticket.clone(),version,index,None,prior_focus.clone());
                            } else {
                                // Keep the user's jump text; asynchronous page completion must not replace it.
                                view.status="Review or exclude pairs on this page.".into();
                            }
                        }
                        Ok(DatasetPreviewResult::Chunk(chunk))=>{
                            let (index,digest,part)=(chunk.index,chunk.digest,chunk.part);
                            let version=dataset.version;
                            dataset.full=Some(chunk);
                            view.status="Review this pair. Its inclusion has not changed.".into();
                            Self::schedule_dataset_focus(cx,w,ticket.clone(),version,index,Some((digest,part)),prior_focus.clone());
                        }
                        Ok(DatasetPreviewResult::Curated(curated))=>{
                            dataset.curated=Some(curated);
                            view.status="Review the final curated dataset before saving.".into();
                        }
                        Err(_)=>{
                            view.history_tools.archive=None;
                            view.status="The saved source changed or could not be verified. Review the dataset again.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn search_dataset(&mut self, ticket:Arc<()>, version:u64, w:&mut Window, cx:&mut Context<Self>) {
        if self.busy() || self.history_tools.exporting || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !self.dataset_review_current(&ticket) {return;}
        let Some(review)=self.history_tools.archive.as_ref() else {return;};
        let Some(dataset)=review.dataset.as_ref().filter(|d|d.version==version) else {return;};
        if dataset.search.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())
            || dataset.jump.update(cx,|input,cx|input.marked_text_range(w,cx).is_some()) {return;}
        let query=dataset.search.read(cx).value().to_string();
        if query.is_empty() || query.len()>128 || query.chars().any(char::is_control) {return;}
        let source=review.source.clone(); let profile=review.profile.clone();
        let owner=review.owner.clone(); let Some(task)=owner.task_id else{return;};
        let deadline=review.expires.min(Instant::now()+Duration::from_secs(30));
        self.app_control.suspend_document_frame(); self.history_tools.exporting=true;
        self.status="Searching screened pairs locally…".into();
        let job=cx.background_executor().spawn(async move {
            let body=Transcript::capture(profile,&owner.project_id,&task,Source::Dataset,deadline)?;
            if !source.matches(&body) {return Err(ColdComposerError::Stale);}
            body.dataset_search(&query)
        });
        cx.spawn_in(w,async move|this,cx| {
            let result=job.await;
            let _=this.update_in(cx,|view,w,cx| {
                view.history_tools.exporting=false;
                if !w.is_visible() || !view.dataset_review_current(&ticket)
                    || !view.history_tools.archive.as_ref().and_then(|r|r.dataset.as_ref()).is_some_and(|d|d.version==version) {
                    cx.notify(); return;
                }
                match result {
                    Ok(found)=> {
                        let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                        dataset.search_results=Some(found); dataset.full=None;
                        dataset.version=dataset.version.wrapping_add(1);
                        view.status="Local search complete. Inclusion is unchanged.".into();
                    }
                    Err(_)=>{view.history_tools.archive=None;view.status="The saved source changed or search could not be verified. Review the dataset again.".into();}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn dataset_curation_controls(
        &self, review:&Review, dataset:&DatasetCuration, busy:bool, cx:&mut Context<Self>,
    ) -> Div {
        let page=&dataset.page;
        let version=dataset.version;
        let included=page.total.saturating_sub(dataset.omitted.len());
        let shortened=page.pairs.iter().filter(|pair|pair.user_shortened || pair.assistant_shortened).count();
        let included_shortened=page.pairs.iter().filter(|pair|
            (pair.user_shortened || pair.assistant_shortened) && !dataset.omitted.contains_key(&pair.index))
            .map(|pair|(pair.index,pair.digest)).collect::<Vec<_>>();
        let mut panel=div().flex().flex_col().gap_2()
            .child(div().id("ordinary.history.dataset.selection").role(Role::Status)
                .child(format!("{included} included · {} excluded · {} candidates",dataset.omitted.len(),page.total)))
            .child("Exact duplicate pairs are grouped automatically: only the first identical pair is shown. Excluding it excludes that entire exact-duplicate group. Credential-like pairs are omitted automatically.")
            .child("Exclude any pair you do not want in the export. Each preview is bounded to 4 KiB per message. Shortened previews represent complete messages in the export; exclude the pair if you are unsure.");
        let filter=dataset.filter;
        let shown=page.pairs.iter().filter(|pair|filter.matches(dataset.omitted.contains_key(&pair.index), pair.user_shortened || pair.assistant_shortened)).count();
        panel=panel.child(div().id("ordinary.history.dataset.filter.status").role(Role::Status)
            .child(format!("Showing {shown} of {} pairs on this page. All-page actions affect hidden pairs; visible-pair actions do not. Search results do not filter the page.",page.pairs.len())));
        for (key,label,target) in [
            ("ordinary.history.dataset.filter.all","All pairs",PairFilter::All),
            ("ordinary.history.dataset.filter.included","Included pairs",PairFilter::Included),
            ("ordinary.history.dataset.filter.excluded","Excluded pairs",PairFilter::Excluded),
            ("ordinary.history.dataset.filter.shortened","Shortened previews",PairFilter::Shortened),
        ] {
            let ticket=review.ticket.clone();
            let label=if filter==target { format!("{label} · selected") } else { label.to_owned() };
            panel=panel.child(Button::new(key).label(label).on_activate(busy,
                cx.listener(move|view,_,w,cx| {
                    if filter==target { return; }
                    if view.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !view.dataset_review_current(&ticket) { return; }
                    let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else {return;};
                    if dataset.version!=version || dataset.filter!=filter
                        || dataset.jump.update(cx,|input,cx|input.marked_text_range(w,cx).is_some()) {return;}
                    dataset.filter=target; dataset.full=None; dataset.focused_pair=None;
                    dataset.scroll=ScrollHandle::new(); dataset.version=dataset.version.wrapping_add(1);
                    view.status="Page filter changed. Inclusion is unchanged.".into(); cx.notify();
                })));
        }
        let search=dataset.search.clone(); let ticket=review.ticket.clone();
        panel=panel.child(div().flex().flex_wrap().gap_2()
            .child(Input::new(&search).aria_label("Search screened pair text").disabled(busy))
            .child(Button::new("ordinary.history.dataset.search").label("Search all screened pairs")
                .on_activate(busy || search.read(cx).value().is_empty(),cx.listener(move|view,_,w,cx|view.search_dataset(ticket.clone(),version,w,cx))))
            .child("Case-sensitive local search; at most 100 matches are shown."));
        if let Some(results)=&dataset.search_results {
            panel=panel.child(div().id("ordinary.history.dataset.search.status").role(Role::Status)
                .child(format!("{} matches{}",results.hits.len(),if results.truncated {" shown; more matches exist"} else {""})));
            for &(index,digest) in &results.hits {
                let ticket=review.ticket.clone(); let offset=page.offset;
                panel=panel.child(Button::new(SharedString::from(format!("ordinary.history.dataset.search.result.{index}")))
                    .label(format!("Show pair {}",index+1)).on_activate(busy,cx.listener(move|view,_,w,cx| {
                        view.prepare_dataset_review(ticket.clone(),offset,version,DatasetPreparation::SearchPage { index,digest },w,cx);
                    })));
            }
        }
        let mut rows=div().id("ordinary.history.dataset.pairs").max_h(px(350.)).overflow_y_scroll()
            .track_scroll(&dataset.scroll).flex().flex_col().gap_2();
        for pair in &page.pairs {
            let omitted=dataset.omitted.contains_key(&pair.index);
            if !filter.matches(omitted, pair.user_shortened || pair.assistant_shortened) { continue; }
            let ticket=review.ticket.clone();
            let index=pair.index;
            let digest=pair.digest;
            let focused=dataset.focused_pair==Some(index);
            let card=div().flex().flex_col().gap_1().p_2().border_1();
            let card=if focused { card.track_focus(&dataset.row_focus) } else { card };
            let mut card=card
                .border_color(if focused{cx.theme().primary}else{cx.theme().border})
                .child(format!("{}Pair {} · {}{}",if focused{"Selected · "}else{""},index+1,
                    if omitted{"Excluded"}else{"Included"},
                    if pair.user_shortened || pair.assistant_shortened {" · Preview shortened"}else{""}))
                .child(if pair.user_shortened {"User · Preview shortened"}else{"User"})
                .child(div().w_full().min_w_0().child(pair.user.clone()))
                .child(if pair.assistant_shortened {"Assistant · Preview shortened"}else{"Assistant"})
                .child(div().w_full().min_w_0().child(pair.assistant.clone()))
                .child(Button::new(SharedString::from(format!("ordinary.history.dataset.pair.{index}")))
                    .label(if omitted{"Include this pair"}else{"Exclude this pair"})
                    .on_activate(busy,cx.listener(move|view,_,w,cx|{
                        if view.busy() || !w.is_visible() || !w.is_window_active() || !view.dataset_review_current(&ticket){return;}
                        let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                        if dataset.version!=version || dataset.omitted.contains_key(&index)!=omitted
                            || !dataset.page.pairs.iter().any(|pair|pair.index==index && pair.digest==digest) {return;}
                        dataset.remember_selection();
                        if omitted { dataset.omitted.remove(&index); }
                        else { dataset.omitted.insert(index,digest); }
                        dataset.curated=None;
                        dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
                        cx.notify();
                    })));
            if pair.user_shortened || pair.assistant_shortened {
                let ticket=review.ticket.clone(); let offset=page.offset;
                card=card.child(Button::new(SharedString::from(format!("ordinary.history.dataset.full.open.{index}")))
                    .label(format!("Review full pair {}…",index+1))
                    .on_activate(busy,cx.listener(move|view,_,w,cx| {
                        view.prepare_dataset_review(ticket.clone(),offset,version,DatasetPreparation::Chunk { index,digest,part:0 },w,cx);
                    })));
            }
            rows=rows.child(card);
        }
        if let Some(full) = &dataset.full {
            let index=full.index; let digest=full.digest; let part=full.part;
            panel=panel.child(div().id("ordinary.history.dataset.full").role(Role::Group).track_focus(&dataset.chunk_focus)
                .child(format!("Pair {} · part {} · read only",index+1,part+1))
                .child("User").child(full.user.clone())
                .child("Assistant").child(full.assistant.clone()));
            for (key,label,target) in [
                ("ordinary.history.dataset.full.previous","Previous part",part.checked_sub(1)),
                ("ordinary.history.dataset.full.next","Next part",full.has_next.then_some(part+1)),
            ] {
                let ticket=review.ticket.clone(); let offset=page.offset;
                panel=panel.child(Button::new(key).label(label).on_activate(busy || target.is_none(),
                    cx.listener(move|view,_,w,cx| if let Some(part)=target {
                        view.prepare_dataset_review(ticket.clone(),offset,version,DatasetPreparation::Chunk { index,digest,part },w,cx);
                    })));
            }
            let ticket=review.ticket.clone();
            panel=panel.child(Button::new("ordinary.history.dataset.full.done").label("Done reviewing pair")
                .on_activate(busy,cx.listener(move|view,_,w,cx| {
                    if view.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !view.dataset_review_current(&ticket) {return;}
                    let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                    if dataset.version!=version || dataset.jump.update(cx, |input,cx| input.marked_text_range(w,cx).is_some())
                        || !dataset.full.as_ref().is_some_and(|current| current.index==index && current.digest==digest && current.part==part) {return;}
                    let Some(row)=dataset.page.pairs.iter().filter(|pair|dataset.filter.matches(dataset.omitted.contains_key(&pair.index), pair.user_shortened || pair.assistant_shortened)).position(|pair|pair.index==index && pair.digest==digest) else {return;};
                    let prior=w.focused(cx);
                    dataset.full=None; dataset.focused_pair=Some(index);
                    dataset.scroll.scroll_to_top_of_item(row);
                    dataset.version=dataset.version.wrapping_add(1);
                    let version=dataset.version;
                    Self::schedule_dataset_focus(cx,w,ticket.clone(),version,index,None,prior);
                    cx.notify();
                })));
        }
        let jump=dataset.jump.clone();
        let jump_ticket=review.ticket.clone();
        panel=panel.child(format!("Pairs {}–{} of {}",page.offset+1,page.offset+page.pairs.len(),page.total))
            .child(div().flex().items_center().flex_wrap().gap_2()
                .child(div().w(px(150.)).child(Input::new(&jump).aria_label(format!("Pair number from 1 to {}",page.total)).disabled(busy)))
                .child(Button::new("ordinary.history.dataset.jump").label("Go to pair")
                    .on_activate(busy || jump.read(cx).value().is_empty(),cx.listener(move|view,_,w,cx|
                        view.jump_dataset_pair(jump_ticket.clone(),&jump,Some(version),w,cx)))))
            .child("Enter a candidate pair number and press Enter or Go to pair. Your exclusions stay selected while navigating.");
        let mut navigation=div().flex().flex_wrap().gap_1();
        let previous=page.offset.checked_sub(DATASET_PAGE_SIZE);
        let next=(page.offset+page.pairs.len()<page.total).then_some(page.offset+page.pairs.len());
        let first=(page.offset>0).then_some(0);
        let last_offset=page.total.saturating_sub(1)/DATASET_PAGE_SIZE*DATASET_PAGE_SIZE;
        let last=(page.offset<last_offset).then_some(last_offset);
        for (key,label,target) in [
            ("ordinary.history.dataset.first","First pairs",first),
            ("ordinary.history.dataset.previous","Previous pairs",previous),
            ("ordinary.history.dataset.next","Next pairs",next),
            ("ordinary.history.dataset.last","Last pairs",last),
        ]{
            let ticket=review.ticket.clone();
            let offset=page.offset;
            navigation=navigation.child(Button::new(key).label(label).on_activate(busy || target.is_none(),
                cx.listener(move|view,_,w,cx|if let Some(target)=target {
                    view.prepare_dataset_review(ticket.clone(),offset,version,DatasetPreparation::Page { offset:target,focus:None },w,cx);
                })));
        }
        let anchor=dataset.focused_pair.unwrap_or(page.offset);
        let (previous_excluded,next_excluded)=neighboring_exclusions(&dataset.omitted,anchor);
        for (key,label,target) in [
            ("ordinary.history.dataset.previous-excluded","Previous excluded pair",previous_excluded),
            ("ordinary.history.dataset.next-excluded","Next excluded pair",next_excluded),
        ] {
            let ticket=review.ticket.clone();
            let offset=page.offset;
            navigation=navigation.child(Button::new(key).label(label).on_activate(busy || target.is_none(),
                cx.listener(move|view,_,w,cx|if let Some(index)=target {
                    view.prepare_dataset_review(ticket.clone(),offset,version,DatasetPreparation::Page {
                        offset:index/DATASET_PAGE_SIZE*DATASET_PAGE_SIZE,focus:Some(index),
                    },w,cx);
                })));
        }
        let final_ticket=review.ticket.clone();
        let offset=page.offset;
        panel=panel.child(navigation);
        let mut history=div().flex().flex_wrap().gap_1();
        for (key,label,is_undo,disabled) in [
            ("ordinary.history.dataset.undo","Undo selection change",true,dataset.undo.is_empty()),
            ("ordinary.history.dataset.redo","Redo selection change",false,dataset.redo.is_empty()),
        ] {
            let ticket=review.ticket.clone();
            history=history.child(Button::new(key).label(label).on_activate(busy || disabled,
                cx.listener(move|view,_,w,cx| {
                    if view.busy() || !w.is_visible() || !w.is_window_active() || !view.dataset_review_current(&ticket) { return; }
                    let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                    if dataset.version!=version {return;}
                    if !restore_selection(&mut dataset.omitted,&mut dataset.undo,&mut dataset.redo,is_undo) {return;}
                    dataset.curated=None;
                    dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
                    view.status="Selection changed. Review the final selected pairs again before saving.".into();
                    cx.notify();
                })));
        }
        panel=panel.child(history);
        let page_pairs=page.pairs.iter().map(|pair|(pair.index,pair.digest)).collect::<Vec<_>>();
        let excluded_on_page=page_pairs.iter().filter(|(index,_)|dataset.omitted.contains_key(index)).count();
        let included_on_page=page_pairs.len()-excluded_on_page;
        panel=panel.child(div().id("ordinary.history.dataset.page.count").role(Role::Status)
            .child(format!("This page: {included_on_page} included · {excluded_on_page} excluded")));
        let mut bulk=div().flex().flex_wrap().gap_1();
        for (key,label,exclude,disabled) in [
            ("ordinary.history.dataset.exclude-page","Exclude all pairs on this page",true,included_on_page==0),
            ("ordinary.history.dataset.include-page","Include all pairs on this page",false,excluded_on_page==0),
        ] {
            let ticket=review.ticket.clone();let expected=page_pairs.clone();let page_offset=page.offset;
            bulk=bulk.child(Button::new(key).label(label).on_activate(busy || disabled,cx.listener(move|view,_,w,cx| {
                if view.busy() || !w.is_visible() || !w.is_window_active() || !view.dataset_review_current(&ticket) {return;}
                let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                if dataset.version!=version || dataset.page.offset!=page_offset || dataset.page.pairs.len()!=expected.len()
                    || !dataset.page.pairs.iter().zip(&expected).all(|(pair,(index,digest))|pair.index==*index && pair.digest==*digest) {return;}
                let mut next=dataset.omitted.clone();
                if !select_page(&mut next,&expected,exclude) {return;}
                dataset.remember_selection();dataset.omitted=next;dataset.curated=None;
                dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
                view.status="Selection changed. Review the final selected pairs again before saving.".into();cx.notify();
            })));
        }
        panel=panel.child(bulk);
        let visible=visible_pairs(page,&dataset.omitted,filter);
        let visible_included=visible.iter().filter(|(index,_)|!dataset.omitted.contains_key(index)).count();
        let visible_excluded=visible.len()-visible_included;
        let current_query=dataset.search.read(cx).value().to_string();
        let pending=dataset.visible_review.as_ref().filter(|pending|
            visible_review_current(pending,page,&dataset.omitted,filter,version,&current_query));
        if let Some(pending)=pending {
            let count=if pending.exclude {visible_included} else {visible_excluded};
            let verb=if pending.exclude {"Exclude"} else {"Include"};
            let ticket=review.ticket.clone(); let expected=pending.clone();
            let cancel_ticket=review.ticket.clone(); let cancel_expected=pending.clone();
            panel=panel.child(div().id("ordinary.history.dataset.visible.review").role(Role::Group)
                .child(format!("{verb} {count} of {} visible pairs on this page? Hidden pairs will not change. Search results do not filter this page.",visible.len()))
                .child(Button::new("ordinary.history.dataset.visible.confirm").label(format!("Confirm {verb} visible"))
                    .on_activate(busy,cx.listener(move|view,_,w,cx| {
                        if view.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !view.dataset_review_current(&ticket) {return;}
                        let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                        if dataset.search.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())
                            || dataset.jump.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())
                            || dataset.visible_review.as_ref()!=Some(&expected)
                            || !visible_review_current(&expected,&dataset.page,&dataset.omitted,dataset.filter,dataset.version,dataset.search.read(cx).value().as_ref()) {return;}
                        let mut next=dataset.omitted.clone();
                        if !select_page(&mut next,&expected.pairs,expected.exclude) {return;}
                        dataset.remember_selection(); dataset.omitted=next; dataset.curated=None;
                        dataset.full=None; dataset.visible_review=None; dataset.version=dataset.version.wrapping_add(1);
                        view.status="Visible-pair selection changed. Review the final selected pairs again before saving.".into(); cx.notify();
                    })))
                .child(Button::new("ordinary.history.dataset.visible.cancel").label("Cancel visible selection review")
                    .on_activate(busy,cx.listener(move|view,_,w,cx| {
                        if view.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !view.dataset_review_current(&cancel_ticket) {return;}
                        let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                        if dataset.visible_review.as_ref()==Some(&cancel_expected) {dataset.visible_review=None; cx.notify();}
                    }))));
        } else {
            for (key,label,exclude,disabled) in [
                ("ordinary.history.dataset.visible.exclude","Review excluding visible pairs",true,visible_included==0),
                ("ordinary.history.dataset.visible.include","Review including visible pairs",false,visible_excluded==0),
            ] {
                let ticket=review.ticket.clone();
                let expected=VisibleBulkReview { version,filter,offset:page.offset,query:current_query.clone(),pairs:visible.clone(),exclude };
                panel=panel.child(Button::new(key).label(label).on_activate(busy || disabled,cx.listener(move|view,_,w,cx| {
                    if view.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition() || !view.dataset_review_current(&ticket) {return;}
                    let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                    if dataset.search.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())
                        || dataset.jump.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())
                        || !visible_review_current(&expected,&dataset.page,&dataset.omitted,dataset.filter,dataset.version,dataset.search.read(cx).value().as_ref()) {return;}
                    dataset.visible_review=Some(expected.clone()); cx.notify();
                })));
            }
        }
        let near_ticket=review.ticket.clone();
        let near_active=dataset.near_review;
        panel=panel.child(Button::new("ordinary.history.dataset.near.toggle")
            .label(if near_active {"Hide possible near duplicates"} else {"Review possible near duplicates on this page"})
            .on_activate(busy,cx.listener(move|view,_,w,cx| {
                if view.busy() || !w.is_visible() || !w.is_window_active() || !view.dataset_review_current(&near_ticket) {return;}
                let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                if dataset.version!=version || dataset.near_review!=near_active {return;}
                dataset.near_review=!near_active;dataset.full=None; dataset.version=dataset.version.wrapping_add(1);cx.notify();
            })));
        if dataset.near_review {
        let groups=near_duplicate_groups(page);
        panel=panel.child(div().id("ordinary.history.dataset.near.count").role(Role::Status)
            .child(format!("{} possible near-duplicate groups on this page",groups.len())))
            .child("Possible groups match both messages after case and whitespace normalization. Nothing is excluded automatically. Groups cover the entire page, including filtered-out pairs, and only complete previews; compare the pairs before excluding them.");
        for (number,group) in groups.into_iter().enumerate() {
            let included_group=group.iter().filter(|(index,_)|!dataset.omitted.contains_key(index)).count();
            let labels=group.iter().map(|(index,_)|(index+1).to_string()).collect::<Vec<_>>().join(", ");
            let ticket=review.ticket.clone();let offset=page.offset;
            panel=panel.child(div().flex().flex_wrap().gap_1()
                .child(format!("Possible group {} · pairs {} · {} included",number+1,labels,included_group))
                .child(Button::new(SharedString::from(format!("ordinary.history.dataset.near.exclude.{number}")))
                    .label("Exclude this group")
                    .on_activate(busy || included_group==0,cx.listener(move|view,_,w,cx| {
                        if view.busy() || !w.is_visible() || !w.is_window_active() || !view.dataset_review_current(&ticket) {return;}
                        let Some(dataset)=view.history_tools.archive.as_mut().and_then(|r|r.dataset.as_mut()) else{return;};
                        if dataset.version!=version || dataset.page.offset!=offset
                            || !near_duplicate_groups(&dataset.page).iter().any(|candidate|candidate==&group) {return;}
                        let mut next=dataset.omitted.clone();
                        if !select_page(&mut next,&group,true) {return;}
                        dataset.remember_selection();dataset.omitted=next;dataset.curated=None;
                        dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
                        view.status="Group excluded. Review the final selected pairs again before saving.".into();cx.notify();
                    }))));
        }
        }
        if shortened>0 {
            let count=included_shortened.len();
            let ticket=review.ticket.clone();
            let offset=page.offset;
            panel=panel.child(div().id("ordinary.history.dataset.shortened.count").role(Role::Status)
                .child(format!("{shortened} pairs with shortened previews on this page · {count} included")))
                .child(Button::new("ordinary.history.dataset.exclude-shortened-page")
                    .label(format!("Exclude included shortened pairs on this page ({count})"))
                    .on_activate(busy || count==0,cx.listener(move|view,_,w,cx|{
                        if view.busy() || !w.is_visible() || !w.is_window_active() || !view.dataset_review_current(&ticket){return;}
                        let Some(dataset)=view.history_tools.archive.as_mut().and_then(|review|review.dataset.as_mut()) else{return;};
                        if dataset.version!=version || dataset.page.offset!=offset || included_shortened.is_empty(){return;}
                        if !included_shortened.iter().all(|(index,digest)|
                            !dataset.omitted.contains_key(index) && dataset.page.pairs.iter().any(|pair|
                                pair.index==*index && pair.digest==*digest && (pair.user_shortened || pair.assistant_shortened))){return;}
                        dataset.remember_selection();
                        dataset.omitted.extend(included_shortened.iter().copied());
                        dataset.curated=None;
                        dataset.full=None; dataset.version=dataset.version.wrapping_add(1);
                        view.status=format!("Excluded {count} pairs with shortened previews on this page.");
                        cx.notify();
                    })));
        }
        panel=panel.child(rows)
            .child(Button::new("ordinary.history.dataset.curate").label("Review final selected pairs")
                .on_activate(busy || included==0 || dataset.curated.is_some(),cx.listener(move|view,_,w,cx|
                    view.prepare_dataset_review(final_ticket.clone(),offset,version,DatasetPreparation::Curate,w,cx))));
        if included==0 { panel=panel.child("Include at least one pair to prepare the final dataset."); }
        if let Some(curated)=&dataset.curated {
            panel=panel.child(div().id("ordinary.history.dataset.final.heading").role(Role::Heading)
                .child("Final selected dataset"))
                .child(div().id("ordinary.history.dataset.final.summary").role(Role::Status)
                .child(curated.summary.clone()))
                .child(format!("{} bytes · SHA-256 {}",curated.bytes,curated.digest));
        }
        panel
    }

    pub(super) fn chat_archive_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let busy = busy || self.history_tools.exporting;
        let owner = self.history_owner();
        let mut panel = div().flex().flex_col().gap_1().flex_shrink_0();
        let review = self.history_tools.archive.as_ref()
            .filter(|r| owner.as_ref().is_some_and(|o| r.current(o,&self.saved.profile)));
        let Some(review) = review else {
            return panel.child(Button::new("ordinary.history.archive.review")
                .label("Review JSON and attachments for ZIP export")
                .on_activate(busy || owner.is_none(), cx.listener(|view, _, w, cx| view.review_chat_archive(Source::PortableArchive, w, cx))))
                .child(Button::new("ordinary.history.dataset.review")
                    .label("Review text pairs for JSONL export")
                    .on_activate(busy || owner.is_none(), cx.listener(|view, _, w, cx| view.review_chat_archive(Source::Dataset, w, cx))));
        };
        let ticket=review.ticket.clone();
        let discard_ticket=ticket.clone();
        let scope = review.scope;
        let dataset = scope == Source::Dataset;
        if dataset {
            panel=panel.child(div().id("ordinary.history.dataset.screening").role(Role::Heading)
                .child("Candidate screening summary"));
        }
        panel = panel.child(div().id("ordinary.history.archive.summary").role(Role::Label)
            .aria_value(review.source.summary.clone()).child(review.source.summary.clone()));
        panel = if dataset {
            let panel = panel.child("Each JSONL line contains one user message and one assistant reply. Only completed text pairs verified in both the current chat and retained history are included. Older, ambiguous, partial and attachment messages are skipped. Exact duplicate pairs and pairs with recognizable credential patterns are omitted.")
                .child("Review the chat for private data and secrets. Included text remains unredacted and the file is unencrypted. Saving does not upload data or start training.");
            if let Some(curation)=&review.dataset {panel.child(self.dataset_curation_controls(review,curation,busy,cx))}
            else {panel}
        } else {
            panel.child("Includes saved user and assistant messages in conversations.json, sent images and captured text files. It excludes system messages, tool logs, account settings, permissions and the originals behind annotated images.")
            .child("Chat content and images may contain private information. The ZIP is unencrypted. Review before sharing.")
            .child("Reimport can split large chats into parts and omit files. A native archive message can include up to 4 MiB of UTF-8 text within 1,048,576 UTF-16 units, 1 MiB of details, 8 inline files totaling 704 KiB and 4 screenshots up to 8 MiB each. Each part can include up to 2 MiB of details and 32 MiB of screenshots. Select a long archive part individually when importing. Keep the ZIP for the original content.")
            .child(div().text_sm().child(format!("SHA-256  {}",review.source.digest)))
        };
        let expected_digest=review.save_digest().map(str::to_owned);
        let expected_version=review.dataset.as_ref().map(|dataset|dataset.version);
        let can_save=expected_digest.is_some();
        panel.child(div().flex().flex_wrap().gap_1()
            .child(Button::new(if dataset { "ordinary.history.dataset.save" } else { "ordinary.history.archive.save" }).label(if dataset { "Save reviewed JSONL…" } else { "Save reviewed ZIP…" })
                .on_activate(busy || !can_save, cx.listener(move |view, _, w, cx| {
                    if !view.history_tools.archive.as_ref().is_some_and(|r|r.scope==scope
                        && Arc::ptr_eq(&r.ticket,&ticket) && r.save_digest()==expected_digest.as_deref()
                        && r.dataset.as_ref().map(|dataset|dataset.version)==expected_version
                        && expected_digest.is_some()) {return;}
                    view.export_saved_chat(scope, w, cx);
                })))
            .child(Button::new("ordinary.history.archive.discard").label("Discard review")
                .on_activate(busy, cx.listener(move|view, _, _, cx| {
                    if view.busy() || view.history_tools.exporting || !view.history_tools.archive.as_ref().is_some_and(|r|Arc::ptr_eq(&r.ticket,&discard_ticket)) { return; }
                    view.history_tools.archive = None;
                    view.status = "Export review closed.".into();
                    cx.notify();
                }))))
    }
}

#[cfg(test)]
mod dataset_ime_guard_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn dataset_focus_never_steals_during_stale_or_composing_state() {
        assert!(dataset_focus_safe(true,true,true,false,false,true));
        for flags in [(false,true,true,false,false,true),(true,false,true,false,false,true),
            (true,true,false,false,false,true),(true,true,true,true,false,true),
            (true,true,true,false,true,true),(true,true,true,false,false,false)] {
            assert!(!dataset_focus_safe(flags.0,flags.1,flags.2,flags.3,flags.4,flags.5));
        }
    }
    #[::core::prelude::v1::test]
    fn dataset_navigation_defers_both_composition_sources() {
        assert!(dataset_ime_safe(false, false));
        assert!(!dataset_ime_safe(true, false));
        assert!(!dataset_ime_safe(false, true));
        assert!(!dataset_ime_safe(true, true));
    }
}
