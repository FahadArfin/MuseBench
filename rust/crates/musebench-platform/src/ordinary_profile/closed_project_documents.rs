//! Retained document navigation under the original selected project's retained directory.
use super::*;
use std::os::windows::fs::MetadataExt;

const PAGE: usize = 50;
const MAX_ENTRIES: usize = 10000;
const MAX_BYTES: u64 = 40 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectDocumentRow {
    pub name: String,
    pub directory: bool,
}
impl ProjectDocumentPage {
    /// Presentation hint only. Opening or saving rechecks the actual owner,
    /// held workspace, document identity and exact source bytes.
    pub fn editable_text_scope(&self) -> bool {
        self.private_text_scope || self.checkout_text_scope
    }

    pub fn may_edit_text(&self, index:usize) -> bool {
        (self.private_text_scope || self.tracked_edit_rows.contains(&index)) && self.rows.get(index).is_some_and(|row|
            !row.directory && text_edit::editable_name(&row.name))
    }
}
#[derive(Clone)]
pub struct ProjectDocumentPage {
    pub private_text_scope: bool,
    pub checkout_text_scope: bool,
    tracked_edit_rows: Vec<usize>,
    pub breadcrumb: String,
    pub offset: usize,
    pub more: bool,
    pub at_root: bool,
    pub rows: Vec<ProjectDocumentRow>,
    pub outputs: Vec<String>,
    pub output_list_unavailable: bool,
    pub total: usize,
    pub generation: u64,
}
#[derive(Clone, Copy)]
struct Fingerprint {
    id: Identity,
    size: u64,
    written: u64,
}
impl Fingerprint {
    fn read(file: &File) -> Result<Self> {
        let metadata = file.metadata().map_err(|_| Stale)?;
        Ok(Self {
            id: file_identity(file)?,
            size: metadata.len(),
            written: metadata.last_write_time(),
        })
    }
    fn same(&self, other: Self, folder: bool) -> bool {
        self.id == other.id && (folder || self.size == other.size && self.written == other.written)
    }
}
struct Entry {
    row: ProjectDocumentRow,
    stamp: Fingerprint,
}
struct Folder {
    name: String,
    file: File,
}
pub struct OrdinaryProjectDocuments {
    private_copy: bool,
    checkout: Option<Arc<exec_turn::EditStamp>>,
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    project: String,
    task: String,
    location: String,
    db_id: Identity,
    ancestry: Vec<Folder>,
    linked: Option<linked::BoundMessage>,
    session_file: Option<String>,
    outputs: Vec<outputs::Output>,
    output_list_unavailable: bool,
    entries: Vec<Entry>,
    generation: u64,
    offset: usize,
}
fn eligible_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    !name.is_empty()&&name.encode_utf16().count()<=255&&!name.starts_with('.')&&!name.ends_with(['.',' '])&&
    !name.chars().any(|c|c.is_control()||matches!(c,'\\'|'/'|':'|'%'|'<'|'>'|'|'|'"'|'?'|'*'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))&&
    !matches!(stem.as_str(),"con"|"prn"|"aux"|"nul")&&!["com","lpt"].iter().any(|p|stem.strip_prefix(p).is_some_and(|s|s.len()==1&&s.as_bytes()[0].is_ascii_digit()))
}
fn file_kind(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        crate::services::document_preview_kind(ext).is_some()
    })
}
fn allowed_file_size(name:&str,size:u64)->bool {
    let kind = name.rsplit_once('.').and_then(|(_, ext)| crate::services::document_preview_kind(ext));
    use crate::services::DocumentPreviewKind;
    match kind {
        Some(DocumentPreviewKind::Text | DocumentPreviewKind::Markdown) => size <= crate::services::DOCUMENT_SNAPSHOT_LIMIT,
        Some(DocumentPreviewKind::Html) => size <= MAX_BYTES,
        Some(DocumentPreviewKind::Binary | DocumentPreviewKind::Image) => (1..=MAX_BYTES).contains(&size),
        _ => false,
    }
}
pub(super) fn selected_location(
    roots: &OrdinarySourceRoots,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<(Identity, String)> {
    selected_document_location(roots,project,task,deadline).map(|(id,location,_)|(id,location))
}

fn selected_document_location(
    roots:&OrdinarySourceRoots, project:&str, task:&str, deadline:Instant
) -> Result<(Identity,String,bool)> {
    // The controller may keep a live WAL open during a retained turn. Keep the
    // same database identity pinned and authenticate its current read transaction.
    crate::storage::verify_migration_profile_ready(roots).map_err(|_|Unsupported)?;
    let held=database_file(roots,3)?;
    let id=file_identity(&held)?;
    let selected=|db:&Connection| -> Result<(String,bool)> {
        current_schema(db)?;
        db.query_row("SELECT json_extract(p.json,'$.root'),
            coalesce((substr(json_extract(p.json,'$.name'),-length(' · imported copy'))=' · imported copy' OR json_type(p.json,'$.localMigration.privateCopyRebound')='true')
               AND json_type(p.json,'$.demo')='false' AND json_extract(p.json,'$.branch') IS NULL
               AND json_extract(p.json,'$.repositoryUrl') IS NULL AND json_extract(p.json,'$.worktree') IS NULL,0)
            FROM app a JOIN tasks t ON t.id=?2 JOIN projects p ON p.id=?1
            WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3 AND length(CAST(p.json AS BLOB))<=?3
            AND json_extract(a.json,'$.activeProject.id')=p.id AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')
            AND json_extract(a.json,'$.task.id')=t.id AND json_extract(a.json,'$.task.projectId')=p.id
            AND json_extract(t.json,'$.id')=t.id AND json_extract(t.json,'$.projectId')=p.id
            AND COALESCE(json_type(t.json,'$.archived'),'false')='false' AND json_extract(p.json,'$.id')=p.id
            AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') r WHERE json_extract(r.value,'$.id')=p.id AND json_extract(r.value,'$.root')=json_extract(p.json,'$.root'))
            AND 1=(SELECT count(*) FROM json_each(a.json,'$.tasks') r WHERE json_extract(r.value,'$.id')=t.id AND json_extract(r.value,'$.projectId')=p.id AND json_type(r.value,'$.archived')='false')",
            params![project,task,MEMBERS_LIMIT],|row|Ok((row.get(0)?,row.get(1)?))).optional()?.ok_or(Stale)
    };
    let (location,private_copy)=roots.read_existing_task_snapshot(task,deadline,selected)?.ok_or(Stale)??;
    check_regular(&database_file(roots,3)?,id)?;
    crate::storage::verify_migration_profile_ready(roots).map_err(|_|Unsupported)?;
    Ok((id, location, private_copy))
}
fn open_child(parent: &File, name: &str, directory: bool) -> Result<File> {
    if !eligible_name(name) || !directory && !file_kind(name) {
        return Err(Unsupported);
    }
    // READ_DATA and share-read on files: a competing writer invalidates admission.
    // NT-relative opens never follow a filesystem reparse point.
    let file = nt_open_shared(Some(parent), name, false, !directory, Some(1))?;
    if directory {
        check_directory(&file)?;
    } else {
        check_regular(&file, file_identity(&file)?)?;
    }
    Ok(file)
}
include!("closed_html_resources.rs");
include!("closed_project_preview_document.rs");
include!("closed_document_comments.rs");
mod comment_speech{use super::*;include!("closed_file_comment_speech.rs");}
pub use comment_speech::{FileCommentSpeech,FileCommentInsertion};
include!("closed_document_reload.rs");
mod text_publish { use super::*; include!("closed_project_text_publish.rs"); }
mod text_edit { use super::*; include!("closed_project_text_edit.rs"); }
pub use text_edit::{ProjectTextEdit, ProjectTextRecovery, ProjectTextSaveReview, ProjectTextBackups, ProjectTextBackupEntry, ProjectTextBackupReview, ProjectTextLegacyLink};
mod linked { use super::*; include!("closed_linked_documents.rs"); }
mod outputs { include!("closed_session_documents.rs"); }
mod lookup { include!("closed_project_source_lookup.rs"); }
pub use lookup::{ProjectSourceHit, ProjectSourceMode, ProjectSourcePage};
mod chat_images { include!("saved_chat_images.rs"); }
pub use chat_images::{ChatImageCatalog, SavedChatImage, SavedChatImages};
impl OrdinaryProjectDocuments {
    fn hold(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (db_id, location, private_copy) = selected_document_location(&roots, project, task, deadline)?;
        let workspace = roots.hold_project_workspace(&location)?;
        let file = navigation::project_document_root(&roots, &workspace)?;
        let private_copy = private_copy && text_edit::private_root(&roots,&location).unwrap_or(false);
        Ok(Self {
            private_copy,
            checkout: None,
            roots,
            workspace,
            project: project.into(),
            task: task.into(),
            location,
            db_id,
            ancestry: vec![Folder {
                name: String::new(),
                file,
            }],
            linked: None,
            session_file: None,
            outputs: Vec::new(),
            output_list_unavailable: false,
            entries: Vec::new(),
            generation: 0,
            offset: 0,
        })
    }
    pub fn open(profile:Arc<OrdinaryProfile>, project:&str, task:&str, deadline:Instant)->Result<Self> {
        let mut this=Self::hold(profile,project,task,deadline)?;
        this.list(0, deadline)?;
        // A failed or unsupported Git inspection must not disable browsing.
        if !this.private_copy {
            this.checkout = this.inspect_checkout(deadline).ok().map(Arc::new);
        }
        Ok(this)
    }
    pub fn verify(&self, deadline: Instant) -> Result<()> {
        let (id, location) = selected_location(&self.roots, &self.project, &self.task, deadline)?;
        if id != self.db_id || location != self.location {
            return Err(Stale);
        }
        self.roots.check_project_workspace(&self.workspace)?;
        if let Some(link) = &self.linked { link.verify(self,deadline)?; }
        if let Some(path) = self.session_file.as_deref() {
            self.verify_session_file(path, deadline)?;
        }
        for pair in self.ancestry.windows(2) {
            let check = open_child(&pair[0].file, &pair[1].name, true)?;
            if file_identity(&check)? != file_identity(&pair[1].file)? {
                return Err(Stale);
            }
        }
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        Ok(())
    }
    fn list(&mut self, offset: usize, deadline: Instant) -> Result<()> {
        self.verify(deadline)?;
        let folder = &self.ancestry.last().ok_or(Stale)?.file;
        let path = normalized_path(folder, 1)?;
        let base = self
            .ancestry
            .iter()
            .map(|f| f.name.encode_utf16().count() + 1)
            .sum::<usize>();
        let mut items = Vec::new();
        for (index, entry) in std::fs::read_dir(path).map_err(|_| Stale)?.enumerate() {
            if Instant::now() >= deadline || index >= MAX_ENTRIES {
                return Err(Unsupported);
            }
            let entry = entry.map_err(|_| Stale)?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !eligible_name(&name) || base + name.encode_utf16().count() > 1000 {
                continue;
            }
            let kind = entry.file_type().map_err(|_| Stale)?;
            if !(kind.is_dir() || kind.is_file() && file_kind(&name)) {
                continue;
            }
            items.push(ProjectDocumentRow {
                name,
                directory: kind.is_dir(),
            });
        }
        items.sort_by_cached_key(|r| (!r.directory, r.name.to_lowercase(), r.name.clone()));
        let mut entries = Vec::with_capacity(items.len());
        for row in items {
            if Instant::now() >= deadline {
                return Err(Unsupported);
            }
            let Ok(file) = open_child(folder, &row.name, row.directory) else {
                continue;
            };
            let stamp = Fingerprint::read(&file)?;
            if !row.directory && !allowed_file_size(&row.name,stamp.size) { continue; }
            entries.push(Entry { row, stamp });
        }
        let output_limit = deadline.min(Instant::now() + std::time::Duration::from_secs(3));
        let outputs = outputs::list(self, output_limit);
        self.verify(deadline)?;
        self.output_list_unavailable = outputs.is_err();
        self.outputs = outputs.unwrap_or_default();
        self.offset = if entries.is_empty() {
            0
        } else {
            offset.min(((entries.len() - 1) / PAGE) * PAGE)
        };
        self.entries = entries;
        self.generation = self.generation.checked_add(1).ok_or(Stale)?;
        Ok(())
    }
    pub fn page(&self) -> ProjectDocumentPage {
        let writable = self.edit_directory_allowed();
        let checkout_text_scope = writable && self.checkout.is_some();
        let tracked_edit_rows = if checkout_text_scope {
            self.entries.iter().skip(self.offset).take(PAGE).enumerate()
                .filter(|(_, e)| !e.row.directory && self.edit_path(&e.row.name).is_ok())
                .map(|(index, _)| index).collect()
        } else {
            Vec::new()
        };
        ProjectDocumentPage {
            private_text_scope: self.private_copy && writable,
            checkout_text_scope,
            tracked_edit_rows,
            breadcrumb: self
                .ancestry
                .iter()
                .skip(1)
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>()
                .join("/"),
            at_root: self.ancestry.len() == 1,
            offset: self.offset,
            more: self.entries.len() > self.offset + PAGE,
            generation: self.generation,
            outputs: self.outputs.iter().map(|row| row.path.clone()).collect(),
            output_list_unavailable: self.output_list_unavailable,
            total: self.entries.len(),
            rows: self
                .entries
                .iter()
                .skip(self.offset)
                .take(PAGE)
                .map(|e| e.row.clone())
                .collect(),
        }
    }
    pub fn refresh(&mut self, generation: u64, delta: i8, deadline: Instant) -> Result<()> {
        if generation != self.generation || !(-1..=1).contains(&delta) {
            return Err(Stale);
        }
        let offset = self
            .offset
            .saturating_add_signed(isize::from(delta) * PAGE as isize);
        self.list(offset, deadline)
    }
    fn entry(
        &self,
        generation: u64,
        index: usize,
        directory: bool,
        deadline: Instant,
    ) -> Result<(String, File)> {
        self.verify(deadline)?;
        if generation != self.generation || index >= PAGE {
            return Err(Stale);
        }
        let entry = self.entries.get(self.offset + index).ok_or(Stale)?;
        if entry.row.directory != directory {
            return Err(Stale);
        }
        let parent = &self.ancestry.last().ok_or(Stale)?.file;
        let held = open_child(parent, &entry.row.name, directory)?;
        if !entry.stamp.same(Fingerprint::read(&held)?, directory) {
            return Err(Stale);
        }
        Ok((entry.row.name.clone(), held))
    }
    pub fn enter(&mut self, generation: u64, index: usize, deadline: Instant) -> Result<()> {
        if self.ancestry.len() >= 32 {
            return Err(Unsupported);
        }
        let (name, file) = self.entry(generation, index, true, deadline)?;
        self.ancestry.push(Folder { name, file });
        if let Err(e) = self.list(0, deadline) {
            self.ancestry.pop();
            return Err(e);
        }
        Ok(())
    }
    pub fn parent(&mut self, generation: u64, deadline: Instant) -> Result<()> {
        if generation != self.generation || self.ancestry.len() <= 1 {
            return Err(Stale);
        }
        self.ancestor(generation, self.ancestry.len() - 2, deadline)
    }
    pub fn ancestor(&mut self, generation: u64, depth: usize, deadline: Instant) -> Result<()> {
        if generation != self.generation || depth >= self.ancestry.len().saturating_sub(1)
            || self.linked.is_some() || self.session_file.is_some()
        {
            return Err(Stale);
        }
        self.verify(deadline)?;
        let old = self.ancestry.split_off(depth + 1);
        if let Err(e) = self.list(0, deadline) {
            self.ancestry.extend(old);
            return Err(e);
        }
        Ok(())
    }
    pub fn open_document(&self, generation: u64, index: usize, deadline: Instant) -> Result<File> {
        let (_, file) = self.entry(generation, index, false, deadline)?;
        self.verify(deadline)?;
        Ok(file)
    }
}
