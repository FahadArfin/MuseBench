use super::*;
#[path = "closed_work_rich_recovery.rs"]
mod rich_recovery;
pub use rich_recovery::{WorkRichRecovery, WorkHistoricalRecovery};
#[path = "closed_work_plain_recovery.rs"]
mod plain_recovery;
pub use plain_recovery::{WorkPlainRecovery, WorkLayoutRecovery, WorkImagePromptRecovery, WorkImagePromptDraft};
#[path = "closed_work_jobs.rs"]
mod jobs;
#[path="closed_work_sources.rs"]
mod sources;
#[path="closed_work_refresh.rs"]
mod refresh;
pub use refresh::LegacyRefresh;
pub use sources::{LegacySourceRow, LegacySourceWorkspace, LegacyInputPreview, LegacyPromptReview};
pub(crate) use sources::LegacyCaptureGuard;
mod save {
    include!("closed_work_save.rs");
}
pub(crate) mod create {
    include!("closed_work_create.rs");
}
#[path="closed_work_media.rs"]
mod media;
#[path="closed_work_revision.rs"]
mod revision;
#[path="closed_work_versions.rs"]
mod versions;
pub use versions::{WorkVersion,WorkVersions,WorkVersionText};
#[path="closed_work_project_package.rs"]
mod project_package;
pub use project_package::conversion::WorkConversionReview;
#[path="closed_work_templates.rs"]
mod templates;
pub use templates::{WorkTemplates,TemplateChange,TemplatePreview};
#[path="closed_work_brands.rs"]
mod brands;
pub use brands::{WorkBrands,BrandChange,WorkBrandPreview};
#[path="closed_work_visual_preview.rs"]
mod visual_preview;
#[path="closed_work_waveform.rs"]
mod waveform;
#[path="closed_work_waveform_stream.rs"]
mod waveform_stream;
#[path="closed_work_transcription_journal.rs"]
mod transcription_journal;
#[path="closed_work_transcription.rs"]
mod transcription;
pub use transcription::{SpeechReview,SpeechJob};
#[path="closed_work_images.rs"]
mod images;
pub use images::{image_prompt_error,WorkImageReview,WorkImageResult,WorkImageOutcome,WorkImageRecovery};
pub use transcription_journal::WorkImageJobSummary;
#[path="closed_work_presenter.rs"]
mod presenter;
pub use presenter::{PresenterAudienceFrame,PresenterSlidePage};
mod print_export {include!("closed_work_document_export.rs");}
mod subtitles {
    include!("closed_work_subtitles.rs");
}
use musebench_core::work::{
    creative_edit::insert::TextTarget,
    document_preview::EditableParagraph,
    saved_library::{self, WorkLibraryItem},
};
pub use save::{MediaBatchSummary, WorkSaveError, WorkSaveReceipt};
pub use media::browser::{WorkAssetAction,WorkAssetRow};
/// Both variants retain the platform's verified on-disk package handles
/// through a native Work operation, including its final readback.
pub enum WorkPackage {
    Full(Arc<crate::artifact::ValidatedOrdinaryCodeInputs>),
    Native(Arc<crate::artifact::ValidatedNativeOnlyPackage>),
}
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

pub struct WorkLibraryPage {
    pub items: Vec<WorkLibraryItem>,
    pub next_cursor: Option<String>,
}
pub struct WorkDocumentRead {
    pub can_undo: bool,
    pub can_redo: bool,
    pub paper:Option<musebench_core::work::document_preview::paper::PaperPage>,
    pub controls: musebench_core::work::creative_edit::controls::Controls,
    pub title: String,
    pub kind: String,
    pub has_captions: bool,
    pub insert_targets: Vec<TextTarget>,
    pub slide_id: Option<String>,
    pub notes: Option<String>,
    pub text: String,
    pub text_page: usize,
    pub more_text: bool,
    pub editable: Vec<EditableParagraph>,
    pub paragraph_page: usize,
    pub more_paragraphs: bool,
}
#[derive(PartialEq, Eq)]
enum LibraryScope {
    Work(Option<String>),
    Browse { kind: Option<String>, by_title: bool },
    SpacePublisher,
}
#[path = "closed_work_library_browse.rs"]
mod browse;
impl LibraryScope {
    fn accepts(&self, item:&WorkLibraryItem, folded:&str)->bool {
        match self {
            Self::Work(kind)=>kind.as_ref().is_none_or(|k| k==&item.kind) && item.title.to_lowercase().contains(folded),
            Self::Browse { kind, .. } => kind.as_ref().is_none_or(|k| k == &item.kind)
                && (folded.is_empty() || musebench_core::history_find::js_lowercase(
                    &format!("{} {} {}", item.title, item.kind, item.team)).contains(folded)),
            Self::SpacePublisher=>item.document_revision.is_none()
                && matches!(item.kind.as_str(),"dashboard"|"motion"|"document"|"slides")
                && (folded.is_empty() || musebench_core::history_find::js_lowercase(&format!("{} {} {}",item.title,item.team,item.kind)).contains(folded))
        }
    }
}
struct Catalog {
    hash: [u8; 32],
    query: String,
    scope: LibraryScope,
    issued: BTreeMap<String, WorkLibraryItem>,
    next: Option<(String, usize)>,
}
struct Viewed {
    versions:Option<versions::Reviewed>,
    media_index:Option<[u8;32]>,
    reviewed_media: BTreeSet<(String,String)>,
    paper_count:usize,
    controls: musebench_core::work::creative_edit::controls::Controls,
    insert_targets: Vec<TextTarget>,
    first_caption: bool,
    id: String,
    revision: u64,
    hash: String,
    slide_id: Option<String>,
    notes: Option<String>,
    text_page: usize,
    object_page: usize,
    last_text: usize,
    last_paragraph: usize,
    editable: Vec<EditableParagraph>,
}
#[path="closed_work_send.rs"] pub(super) mod run;
#[path="closed_work_studio_history.rs"] mod studio_history;
pub struct OrdinaryWorkLibrary {
    studio_history: studio_history::History,
    roots: OrdinarySourceRoots,
    catalog: Option<Catalog>,
    viewed: Option<Viewed>,
    legacy_selection: Option<(String,[u8;32])>,
    write_unknown: bool,
}
struct HeldBytes {
    bytes: Vec<u8>,
    _file: File,
    _dirs: Vec<DirectoryLease>,
}
enum RetainedBlock<'a> { Table(&'a str), RichText(&'a str) }
impl RetainedBlock<'_> {
    fn reviewed(&self, controls: &musebench_core::work::creative_edit::controls::Controls) -> bool {
        use musebench_core::work::creative_edit::controls::document::fields::table::Table;
        match self {
            Self::Table(id) => Table::read(controls, id).is_some(),
            Self::RichText(id) => controls.document.as_ref().is_some_and(|doc| {
                doc.blocks.iter().any(|b| b.id == *id && matches!(b.kind.as_str(), "paragraph" | "heading" | "list"))
            }),
        }
    }
}
enum ObjectPage<'a> { Number(usize), Caption(usize), Clip(&'a str), CanvasText(&'a str), SavedBlock(usize, RetainedBlock<'a>) }
impl OrdinaryWorkLibrary {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        Ok(Self::from_roots(OrdinarySourceRoots::prepare(profile)?))
    }
    pub(crate) fn from_roots(roots: OrdinarySourceRoots) -> Self {
        Self {
            roots,
            studio_history: Default::default(),
            catalog: None,
            viewed: None,
            legacy_selection: None,
            write_unknown: false,
        }
    }
    fn file(&self, relative: &str, limit: usize) -> Result<HeldBytes, ProfileError> {
        self.root_file(MigrationRoot::Data, relative, limit)
    }
    fn root_file(&self, root: MigrationRoot, relative: &str, limit: usize) -> Result<HeldBytes, ProfileError> {
        let (parent, dirs, name) =
            self.roots
                .migration_parent(root, relative, false)?;
        let mut file = nt_open_shared(Some(&parent), &name, false, true, Some(1))?;
        check_regular(&file, file_identity(&file)?)?;
        let len = file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len();
        if len > limit as u64 {
            return Err(ProfileError::InvalidRequest);
        }
        let mut bytes = vec![0; len as usize];
        file.read_exact(&mut bytes)
            .map_err(|_| ProfileError::IdentityChanged)?;
        Ok(HeldBytes {
            bytes,
            _file: file,
            _dirs: dirs,
        })
    }
    fn manifest_file(&self) -> Result<Option<HeldBytes>, ProfileError> {
        self.roots.revalidate()?;
        match self.file("work/manifest.json", 8 * 1024 * 1024) {
            Ok(file) => Ok(Some(file)),
            Err(ProfileError::MissingEntry) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub fn list(
        &mut self,
        query: &str,
        kind: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<WorkLibraryPage, ProfileError> {
        if kind.is_some_and(|v| !matches!(v,"design"|"image"|"slides"|"document"|"video"|"motion"|"dashboard")) {
            return Err(ProfileError::InvalidRequest);
        }
        self.legacy_selection=None;
        self.list_retaining(query, LibraryScope::Work(kind.map(str::to_owned)), cursor, None, None)
    }
    pub(crate) fn is_listed_for_space(&self,id:&str)->bool {
        self.catalog.as_ref().is_some_and(|c|c.scope==LibraryScope::SpacePublisher && c.issued.contains_key(id))
    }
    pub(crate) fn list_for_space(&mut self, query:&str, cursor:Option<&str>) -> Result<WorkLibraryPage,ProfileError> {
        // Only the visible page of a retained share chooser can be reviewed.
        self.list_retaining(query,LibraryScope::SpacePublisher,cursor,Some(&BTreeSet::new()),None)
    }
    /// Continue the ordinary library while retaining only rows still shown by the caller.
    /// An item can enter the issued set only through the verified manifest projection.
    pub fn next_visible_page(
        &mut self,
        query: &str,
        cursor: &str,
        visible: &BTreeSet<String>,
    ) -> Result<WorkLibraryPage, ProfileError> {
        if visible.len()>450 {return Err(ProfileError::InvalidRequest);}
        self.legacy_selection=None;
        self.list_retaining(query, LibraryScope::Work(None), Some(cursor), Some(visible), None)
    }
    fn list_retaining(
        &mut self,
        query: &str,
        scope: LibraryScope,
        cursor: Option<&str>,
        visible: Option<&BTreeSet<String>>,
        job_item: Option<&str>,
    ) -> Result<WorkLibraryPage, ProfileError> {
        if job_item.is_some() && (cursor.is_some() || visible.is_some() || !query.is_empty() || scope!=LibraryScope::Work(None)) {
            return Err(ProfileError::InvalidRequest);
        }
        if cursor.is_none() && job_item.is_none() {
            self.catalog = None;
            self.viewed = None;
        }
        if query.encode_utf16().count() > 500
            || query.contains('\0')

        {
            return Err(ProfileError::InvalidRequest);
        }
        let file = self.manifest_file()?;
        let bytes = file
            .as_ref()
            .map(|f| f.bytes.as_slice())
            .unwrap_or(br#"{"version":1,"items":[]}"#);
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        let manifest = saved_library::manifest(bytes).ok_or(ProfileError::InvalidRequest)?;
        let _workspaces = self.check_controller(&manifest)?;
        // The source refreshes library metadata from each saved journal on
        // reopen. Leave divergent or recoverable heads to that original writer.
        let mut checked_bytes = 0usize;
        let mut heads = Vec::new();
        for row in manifest
            .items
            .iter()
            .filter(|r| r.document_revision.is_some())
        {
            let key = format!("{:x}", Sha256::digest(&row.id));
            let file = self.file(
                &format!("work/documents/{key}/revisions.json"),
                2 * 1024 * 1024,
            )?;
            checked_bytes += file.bytes.len();
            if checked_bytes > 16 * 1024 * 1024 {
                return Err(ProfileError::InvalidRequest);
            }
            let head =
                saved_library::head(&file.bytes, &row.id).ok_or(ProfileError::InvalidRequest)?;
            if Some(head.revision) != row.document_revision
                || head.title != row.title
                || head.updated_at != row.updated_at
            {
                return Err(ProfileError::IdentityChanged);
            }
            heads.push(file);
        }
        let start = if let Some(id) = job_item {
            // Locate a job's saved item in one manifest pass. Replaying each
            // cursor would repeatedly verify up to 1,000 revision pointers.
            let index = manifest.items.iter().position(|r|r.id==id && r.supports_preview())
                .ok_or(ProfileError::InvalidRequest)?;
            index / 50 * 50
        } else if let Some(cursor) = cursor {
            let state = self.catalog.as_ref().ok_or(ProfileError::IdentityChanged)?;
            if state.hash != hash || state.scope != scope || state.query != query {
                return Err(ProfileError::IdentityChanged);
            }
            state
                .next
                .as_ref()
                .filter(|(key, _)| key == cursor)
                .map(|(_, n)| *n)
                .ok_or(ProfileError::InvalidRequest)?
        } else {
            0
        };
        let (items, more) = scope.page_items(manifest.items, query, start);
        let next = if more {
            let mut random = [0; 16];
            getrandom::fill(&mut random).map_err(|_| ProfileError::EntropyUnavailable)?;
            Some((hex(&random), start + items.len()))
        } else {
            None
        };
        self.roots.revalidate()?;
        if job_item.is_some() {
            self.catalog=None;
            self.legacy_selection=None;
        }
        let state = self.catalog.get_or_insert_with(|| Catalog {
            hash,
            query: query.into(),
            scope,
            issued: BTreeMap::new(),
            next: None,
        });
        if let Some(visible)=visible {
            state.issued.retain(|id,_| visible.contains(id));
        }
        if state.issued.len() + items.len() > 500 {
            return Err(ProfileError::InvalidRequest);
        }
        for row in &items {
            state.issued.insert(row.id.clone(), row.clone());
        }
        state.next = next;
        self.viewed = None;
        Ok(WorkLibraryPage {
            items,
            next_cursor: state.next.as_ref().map(|(key, _)| key.clone()),
        })
    }
    pub fn document(
        &mut self,
        id: &str,
        revision: u64,
        text_page: usize,
        paragraph_page: usize,
    ) -> Result<WorkDocumentRead, ProfileError> {
        self.document_mode(id, revision, text_page, ObjectPage::Number(paragraph_page), None, None,None)
    }
    /// Navigate by the retained video index, never by an unchecked page count
    /// from the caller. document_mode still checks the current manifest, head
    /// digest and saved document before admitting the newly displayed cues.
    pub fn caption_page(
        &mut self, id: &str, revision: u64, page: usize,
    ) -> Result<WorkDocumentRead, ProfileError> {
        let current = self.viewed.as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(ProfileError::InvalidRequest)?;
        self.document_mode(id, revision, current.text_page, ObjectPage::Caption(page), None, None, None)
    }
    /// Clip search, rail selection and post-save restoration share the
    /// retained clip index. A clip ID never grants an arbitrary page number.
    pub fn clip_page(
        &mut self, id: &str, revision: u64, clip: &str,
    ) -> Result<WorkDocumentRead, ProfileError> {
        let current = self.viewed.as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(ProfileError::InvalidRequest)?;
        self.document_mode(id, revision, current.text_page, ObjectPage::Clip(clip), None, None, None)
    }
    pub fn canvas_text_layer(&mut self,id:&str,revision:u64,node:&str)->Result<WorkDocumentRead,ProfileError>{
        let current=self.viewed.as_ref().filter(|v|v.id==id&&v.revision==revision).ok_or(ProfileError::InvalidRequest)?;
        self.document_mode(id,revision,current.text_page,ObjectPage::CanvasText(node),None,None,None)
    }
    pub fn print_document_page(&mut self,id:&str,revision:u64,index:usize)->Result<WorkDocumentRead,ProfileError>{
        let current=self.viewed.as_ref().filter(|v|v.id==id&&v.revision==revision&&index<v.paper_count.max(1)).ok_or(ProfileError::InvalidRequest)?;
        self.document_mode(id,revision,current.text_page,ObjectPage::Number(current.object_page),None,None,Some(index))
    }
    /// Resolve only an entry from the retained deck. A single slide may span
    /// multiple text pages, so replay its ID against the same verified snapshot.
    pub fn select_slide(
        &mut self, id: &str, revision: u64, position: usize,
    ) -> Result<WorkDocumentRead, ProfileError> {
        let target = self.viewed.as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .and_then(|v| v.controls.slide.as_ref())
            .and_then(|s| s.order.get(position))
            .ok_or(ProfileError::InvalidRequest)?.id.clone();
        self.document_mode(id, revision, 0, ObjectPage::Number(0), None, Some(&target), None)
    }

    pub fn speaker_notes(
        &mut self,
        id: &str,
        revision: u64,
        slide: &str,
    ) -> Result<WorkDocumentRead, ProfileError> {
        let view = self
            .viewed
            .as_ref()
            .filter(|v| {
                v.id == id && v.revision == revision && v.slide_id.as_deref() == Some(slide)
            })
            .ok_or(ProfileError::InvalidRequest)?;
        self.document_mode(
            id,
            revision,
            view.text_page,
            ObjectPage::Number(view.object_page),
            Some(slide),
            None,
            None,
        )
    }
    fn document_mode(
        &mut self,
        id: &str,
        revision: u64,
        mut text_page: usize,
        object_page: ObjectPage<'_>,
        notes_for: Option<&str>,
        reopen_slide: Option<&str>,
        print_page:Option<usize>,
    ) -> Result<WorkDocumentRead, ProfileError> {
        let catalog = self.catalog.as_ref().ok_or(ProfileError::InvalidRequest)?;
        let item = catalog
            .issued
            .get(id)
            .filter(|r| r.supports_preview() && r.document_revision == Some(revision))
            .ok_or(ProfileError::InvalidRequest)?;
        let file = self.manifest_file()?.ok_or(ProfileError::IdentityChanged)?;
        if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != catalog.hash {
            return Err(ProfileError::IdentityChanged);
        }
        let manifest = saved_library::manifest(&file.bytes).ok_or(ProfileError::InvalidRequest)?;
        let _workspaces = self.check_controller(&manifest)?;
        let key = format!("{:x}", Sha256::digest(id));
        let pointer = self.file(
            &format!("work/documents/{key}/revisions.json"),
            2 * 1024 * 1024,
        )?;
        let head = saved_library::head(&pointer.bytes, id).ok_or(ProfileError::InvalidRequest)?;
        if head.revision != revision
            || head.title != item.title
            || head.updated_at != item.updated_at
        {
            return Err(ProfileError::IdentityChanged);
        }
        let same = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision);
        let indexed_caption = matches!(&object_page, ObjectPage::Caption(_));
        let mut indexed_clip = None;
        let (paragraph_page,focused_text,retained)=match object_page{
            ObjectPage::Clip(clip) => {
                let current = same.filter(|v| item.kind == "video" && v.text_page == text_page)
                    .and_then(|v| v.controls.timeline.as_ref())
                    .ok_or(ProfileError::InvalidRequest)?;
                let entry = current.index.entries().iter().find(|e| e.id == clip)
                    .ok_or(ProfileError::InvalidRequest)?;
                indexed_clip = Some(clip);
                (entry.page, None, None)
            }
            ObjectPage::Caption(page) => {
                let current = same.filter(|v| item.kind == "video" && v.text_page == text_page)
                    .and_then(|v| v.controls.timeline.as_ref())
                    .ok_or(ProfileError::InvalidRequest)?;
                if page >= current.captions.page_count() { return Err(ProfileError::InvalidRequest); }
                (page, None, None)
            }
            ObjectPage::Number(page)=>(page,None,None),
            ObjectPage::SavedBlock(page, block)=>(page,None,Some(block)),
            ObjectPage::CanvasText(node)=>{
                let board=same.and_then(|v|v.controls.canvas()).ok_or(ProfileError::InvalidRequest)?;
                let page=board.hit_layers.iter().find(|n|n.id==node).and_then(|n|n.text_page).ok_or(ProfileError::InvalidRequest)?;
                (page,Some((board.active.clone(),node)),None)
            }
        };
        if same.is_some_and(|v| v.hash != head.sha256)
            || text_page > same.map_or(0, |v| v.last_text)
            || (!indexed_caption && indexed_clip.is_none() && retained.is_none() && focused_text.is_none() && paragraph_page > same.map_or(0, |v| v.last_paragraph))
            || retained.is_none() && item.kind == "slides"
                && paragraph_page != 0
                && same.is_none_or(|v| v.text_page != text_page)
        {
            return Err(ProfileError::IdentityChanged);
        }
        if print_page.is_some()&&item.kind!="document"{return Err(ProfileError::InvalidRequest);}
        let (mut page, slide_id, notes, has_captions, insert_targets, mut controls) =
            if item.kind == "document" {
                (
                    self.roots
                        .with_saved_document_snapshot(
                            id,
                            revision,
                            &head.sha256,
                            head.bytes,
                            |bytes|musebench_core::work::document_preview::editor_page(bytes,id,revision,text_page,paragraph_page,print_page),
                        )?
                        .ok_or(ProfileError::InvalidRequest)?,
                    None,
                    None,
                    false,
                    vec![],
                    Default::default(),
                )
            } else {
                let name = format!(
                    "work/documents/{key}/snapshots/r{revision}-{}.json",
                    head.sha256
                );
                let saved = self.file(&name, 16 * 1024 * 1024)?;
                if saved.bytes.len() as u64 != head.bytes
                    || format!("{:x}", Sha256::digest(&saved.bytes)) != head.sha256
                {
                    return Err(ProfileError::IdentityChanged);
                }
                let projection = musebench_core::work::creative_preview::from_snapshot(
                    &saved.bytes,
                    id,
                    &item.kind,
                    revision,
                    text_page,
                    paragraph_page,
                    notes_for,
                    reopen_slide,
                )
                .ok_or(ProfileError::InvalidRequest)?;
                text_page = projection.text_index;
                (
                    projection.page,
                    projection.slide_id,
                    projection.notes,
                    projection.has_captions,
                    projection.insert_targets,
                    projection.controls,
                )
            };
        if let Some(clip) = indexed_clip {
            if controls.timeline.as_ref().and_then(|t| t.clip(clip)).is_none() {
                return Err(ProfileError::IdentityChanged);
            }
        }
        if indexed_caption && controls.cues.is_empty() {
            return Err(ProfileError::IdentityChanged);
        }
        if let Some((board,node))=focused_text {
            if !page.editable.iter().any(|p|p.block_id==node && p.surface_id.as_deref()==Some(board.as_str())){
                return Err(ProfileError::IdentityChanged);
            }
        }
        if page.title != head.title || page.updated_at != head.updated_at {
            return Err(ProfileError::IdentityChanged);
        }
        controls.document=page.blocks.take();
        if let Some(block) = retained {
            if slide_id.as_deref() != reopen_slide || !block.reviewed(&controls) {
                return Err(ProfileError::IdentityChanged);
            }
        }
        self.roots.revalidate()?;
        if let Some(previous) = same.filter(|_| item.kind=="video") {
            controls.reviewed_cues.extend(previous.controls.reviewed_cues.iter().cloned());
        }
        let (can_undo,can_redo) = self.studio_history.viewed(id,revision,&head.sha256);
        self.legacy_selection=None;
        self.viewed = Some(Viewed {
            versions:None,
            media_index:None,
            reviewed_media:BTreeSet::new(),
            paper_count:page.paper.as_ref().map_or(0,|p|p.pages),
            controls: controls.clone(),
            insert_targets: insert_targets.clone(),
            first_caption: item.kind == "video" && !has_captions,
            id: id.into(),
            revision,
            hash: head.sha256,
            slide_id: slide_id.clone(),
            notes: notes.clone(),
            text_page,
            object_page: paragraph_page,
            editable: page.editable.clone(),
            last_text: same
                .map_or(0, |v| v.last_text)
                .max(text_page + usize::from(page.more_text)),
            last_paragraph: same
                .filter(|v| v.slide_id == slide_id)
                .map_or(0, |v| v.last_paragraph)
                .max(paragraph_page + usize::from(page.more_paragraphs)),
        });
        Ok(WorkDocumentRead {
            can_undo, can_redo,
            paper:page.paper,
            controls,
            kind: item.kind.clone(),
            has_captions,
            insert_targets,
            notes,
            slide_id,
            title: item.title.clone(),
            text: page.text,
            text_page,
            more_text: page.more_text,
            editable: page.editable,
            paragraph_page,
            more_paragraphs: page.more_paragraphs,
        })
    }
}

// Pin the closed Work controller database while a page is admitted. The
// original reader checks every registered project root before opening Work.
struct Workspaces {
    request:Option<String>,
    projects: BTreeMap<String,String>,
    _db: Option<File>,
    _dirs: Vec<DirectoryLease>,
}
impl OrdinaryWorkLibrary {
    fn check_controller(
        &self,
        manifest: &saved_library::WorkManifest,
    ) -> Result<Workspaces, ProfileError> {
        self.check_controller_task(manifest,None)
    }
    fn check_controller_task(&self,manifest:&saved_library::WorkManifest,task:Option<(&str,&str)>)->Result<Workspaces,ProfileError>{
        use rusqlite::{Connection, OpenFlags, OptionalExtension};
        use std::time::{Duration, Instant};
        let empty = || {
            if manifest.active.is_none() {
                Ok(Workspaces {
                    request:None,
                    projects: BTreeMap::new(),
                    _db: None,
                    _dirs: vec![],
                })
            } else {
                Err(ProfileError::InvalidRequest)
            }
        };
        let (parent, mut dirs, name) = match self.roots.migration_parent(
            MigrationRoot::Data,
            "work/controller/musebench.sqlite",
            false,
        ) {
            Ok(parts) => parts,
            Err(ProfileError::MissingEntry) => return empty(),
            Err(e) => return Err(e),
        };
        // A live WAL or recovery journal belongs to the existing compatibility owner.
        let clean = || {
            for ext in ["-wal", "-shm", "-journal"] {
                match open_relative(&parent, &format!("{name}{ext}"), false, true) {
                    Err(ProfileError::MissingEntry) => (),
                    Ok(_) => return Err(ProfileError::InvalidRequest),
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        };
        clean()?;
        let file = match nt_open_shared(Some(&parent), &name, false, true, Some(1)) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) => return empty(),
            Err(e) => return Err(e),
        };
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        clean()?;
        let path = normalized_path(&file, 0)?;
        let drive_path = path
            .strip_prefix(r"\\?\")
            .ok_or(ProfileError::InvalidRequest)?;
        let mut uri =
            url::Url::from_file_path(drive_path).map_err(|_| ProfileError::InvalidRequest)?;
        uri.set_query(Some("mode=ro&immutable=1"));
        let mut db = Connection::open_with_flags(
            uri.as_str(),
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| ProfileError::InvalidRequest)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        db.progress_handler(2000, Some(move || Instant::now() >= deadline)).map_err(|_| ProfileError::InvalidRequest)?;
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")
            .map_err(|_| ProfileError::InvalidRequest)?;
        let schema: String = db
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type='table' AND name='app'",
                [],
                |r| r.get(0),
            )
            .map_err(|_| ProfileError::InvalidRequest)?;
        if schema != "CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)" {
            return Err(ProfileError::InvalidRequest);
        }
        let app:Option<(Option<String>,Option<String>)>=db.query_row(
            "SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN coalesce(json_extract(json,'$.projects'),'[]') END,CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json_extract(json,'$.activeProject') END FROM app WHERE id=1",[],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|_|ProfileError::InvalidRequest)?;
        let mut inventory = BTreeMap::new();
        let mut registered = BTreeMap::new();
        if let Some((projects, active)) = app {
            let raw: serde_json::Value =
                serde_json::from_str(&projects.ok_or(ProfileError::InvalidRequest)?)
                    .map_err(|_| ProfileError::InvalidRequest)?;
            let projects = raw
                .as_array()
                .filter(|p| p.len() <= 1000)
                .ok_or(ProfileError::InvalidRequest)?;
            let active = active
                .map(|s| serde_json::from_str::<serde_json::Value>(&s))
                .transpose()
                .map_err(|_| ProfileError::InvalidRequest)?;
            if !projects.is_empty() || active.is_some() {
                let root = &self.roots.handles.directories[2];
                let workspace = DirectoryLease::from_file(open_relative(
                    &root.file,
                    "musebench-native-workspaces",
                    false,
                    false,
                )?)?;
                check_parent(&root.facts, &workspace.facts)?;
                let mut verified = BTreeSet::new();
                for (index,project) in projects.iter().chain(active.iter()).enumerate() {
                    let id = project["id"].as_str().ok_or(ProfileError::InvalidRequest)?;
                    let location = project["root"]
                        .as_str()
                        .ok_or(ProfileError::InvalidRequest)?;
                    let leaf = location
                        .rsplit('\\')
                        .next()
                        .ok_or(ProfileError::InvalidRequest)?;
                    if !leaf.strip_prefix("work-").is_some_and(work_item_uuid)
                        || !work_item_uuid(id)
                    {
                        return Err(ProfileError::InvalidRequest);
                    }
                    if let Some(old) = inventory.insert(id.to_owned(), leaf.to_owned()) {
                        if old != leaf {
                            return Err(ProfileError::IdentityChanged);
                        }
                    }
                    if index < projects.len() {
                        registered.insert(id.to_owned(),leaf.to_owned());
                    }
                    if !verified.insert(location) {
                        continue;
                    }
                    let child = DirectoryLease::from_file(open_relative(
                        &workspace.file,
                        leaf,
                        false,
                        false,
                    )?)?;
                    check_parent(&workspace.facts, &child.facts)?;
                    let dos = normalized_path(&child.file, 0)?;
                    if ![
                        dos.strip_prefix(r"\\?\").unwrap_or(&dos),
                        dos.as_str(),
                        &child.facts.guid_path,
                    ]
                    .iter()
                    .any(|alias| same_path(alias, location))
                    {
                        return Err(ProfileError::IdentityChanged);
                    }
                    dirs.push(child);
                }
                dirs.push(workspace);
            }
        }
        if let Some((id, project_id)) = &manifest.active {
            if inventory.get(project_id) != Some(&format!("work-{id}")) {
                return Err(ProfileError::InvalidRequest);
            }
        }
        let request=match task {
            Some((id,project))=>{
                let sql="SELECT json_extract(json,'$.request') FROM tasks WHERE id=?1 AND length(CAST(json AS blob))<=16777216 AND json_extract(json,'$.id')=?1 AND json_extract(json,'$.projectId')=?2 AND json_extract(json,'$.mode')='muse' AND json_type(json,'$.request')='text' AND length(CAST(json_extract(json,'$.request') AS blob))<=48000";
                let value:String=db.query_row(sql,[id,project],|r|r.get(0)).map_err(|_|ProfileError::InvalidRequest)?;
                if value.encode_utf16().count()>12000 || value.contains('\0'){return Err(ProfileError::InvalidRequest);}
                Some(value)
            },None=>None,
        };
        db.close().map_err(|_| ProfileError::IdentityChanged)?;
        check_regular(&file, identity)?;
        clean()?;
        Ok(Workspaces {
            request,
            projects: registered,
            _db: Some(file),
            _dirs: dirs,
        })
    }
}

#[cfg(test)]
pub(super) use legacy::interrupt_selected_export_for_child_fixture;

mod legacy {
    include!("closed_work_legacy.rs");
}

pub(super) fn current_utc() -> String {
    save::utc()
}
impl OrdinaryWorkLibrary {
    /// Reopen each retained version using the ordinary library's held roots and catalog.
    pub(crate) fn verify_migrated_history(&self,id:&str,output:&serde_json::Value)->Result<(),ProfileError>{
        use musebench_core::work::{json::js_stringify,validate_work_document};
        use serde_json::Value;
        let invalid=||ProfileError::InvalidRequest;
        let history=output["history"].as_array().ok_or_else(invalid)?;
        let catalog=self.catalog.as_ref().ok_or_else(invalid)?;
        let row=catalog.issued.get(id).ok_or_else(invalid)?;
        let manifest=self.manifest_file()?.ok_or(ProfileError::MissingEntry)?;
        if <[u8;32]>::from(Sha256::digest(&manifest.bytes))!=catalog.hash{return Err(ProfileError::IdentityChanged);}
        let dir=format!("work/documents/{:x}",Sha256::digest(id));
        let mut checked=BTreeSet::new();
        for (field,leaf) in [("current","revisions.json"),("previous","revisions.previous.json")]{
            let expected:BTreeMap<_,_>=history.iter().filter(|v|v[field]==true).map(|v|
                Ok((v["revision"].as_u64().ok_or_else(invalid)?,v["documentSha256"].as_str().ok_or_else(invalid)?))).collect::<Result<_,ProfileError>>()?;
            if field=="previous"&&expected.is_empty(){continue;}
            let pointer=self.file(&format!("{dir}/{leaf}"),2*1024*1024)?;
            let head=saved_library::head(&pointer.bytes,id).ok_or_else(invalid)?;
            if field=="current" && (row.document_revision!=Some(head.revision)||head.sha256!=output["documentSha256"]||head.title!=row.title||head.updated_at!=row.updated_at){return Err(ProfileError::IdentityChanged);}
            let raw:Value=serde_json::from_slice(&pointer.bytes).map_err(|_|invalid())?;
            let entries=raw["history"].as_array().ok_or_else(invalid)?;
            if expected.len()!=entries.len(){return Err(ProfileError::IdentityChanged);}
            for entry in entries {
                let rev=entry["revision"].as_u64().ok_or_else(invalid)?;
                let hash=entry["hash"].as_str().ok_or_else(invalid)?;
                if expected.get(&rev)!=Some(&hash){return Err(ProfileError::IdentityChanged);}
                if !checked.insert(rev){continue;}
                let bytes=self.file(&format!("{dir}/snapshots/r{rev}-{hash}.json"),512*1024)?.bytes;
                if bytes.len() as u64 != entry["bytes"]||format!("{:x}",Sha256::digest(&bytes))!=hash{return Err(ProfileError::IdentityChanged);}
                let doc=serde_json::from_slice(&bytes).map_err(|_|invalid())?;
                let doc=validate_work_document(&doc).map_err(|_|invalid())?;
                if doc["id"]!=id||doc["kind"]!=row.kind||doc["revision"]!=rev||doc["title"]!=entry["title"]
                    ||js_stringify(&doc).map_err(|_|invalid())?.as_bytes()!=bytes{return Err(ProfileError::IdentityChanged);}
                if row.document_revision==Some(rev)&&self.file(&format!("{dir}/work-document.json"),512*1024)?.bytes!=bytes{return Err(ProfileError::IdentityChanged);}
            }
        }
        if checked.len()!=history.len(){return Err(ProfileError::IdentityChanged);}
        self.roots.revalidate()
    }
}
