use super::super::work_publication::{DestinationBefore, WorkPublicationPhase as Phase};
use super::*;
use musebench_core::work::{
    creative_edit::{self, CreativeChange},
    document_edit::ParagraphChange,
    document_journal::{plan, snapshot_revision},
};
use std::io::Write;
mod photo {
    include!("closed_work_photo.rs");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkSaveError {
    Rejected,
    Paste(musebench_core::work::creative_edit::controls::layout::PasteError),
    Compatibility,
    Unknown,
}
#[derive(Default)]
pub struct MediaBatchSummary {
    pub distinct:usize,
    pub duplicates:usize,
    /// One-based positions in the picker result, never private paths.
    pub skipped:Vec<usize>,
}
#[derive(Clone, Debug)]
pub struct WorkSaveReceipt {
    pub item_id: String,
    pub revision: u64,
    pub sha256: String,
}
impl From<ProfileError> for WorkSaveError {
    fn from(_: ProfileError) -> Self {
        Self::Rejected
    }
}

#[repr(C)]
#[derive(Default)]
struct UtcTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemTime(time: *mut UtcTime);
}
pub(super) fn utc() -> String {
    let mut t = UtcTime::default();
    // SYSTEMTIME is eight WORDs; the kernel writes the current UTC clock here.
    unsafe { GetSystemTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second, t.milliseconds
    )
}
fn temp_leaf(phase: Phase) -> Result<String, WorkSaveError> {
    let id = random_uuid()?;
    let prefix = if phase == Phase::Manifest {
        ".work-"
    } else {
        ".work-document-"
    };
    Ok(format!("{prefix}{id}.tmp"))
}
pub(super) fn random_uuid() -> Result<String, WorkSaveError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| WorkSaveError::Rejected)?;
    bytes[6] = bytes[6] & 15 | 0x40;
    bytes[8] = bytes[8] & 63 | 0x80;
    let h = hex(&bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}
fn parent_index(phase: Phase) -> usize {
    match phase {
        Phase::Snapshot => 3,
        Phase::Manifest => 0,
        _ => 2,
    }
}

pub(super) struct Staged {
    phase: Phase,
    leaf: String,
    bytes: u64,
    digest: [u8; 32],
    id: Identity,
}
impl Staged {
    pub(super) fn new(
        lease: &OrdinaryWorkWriteLease,
        phase: Phase,
        content: &[u8],
    ) -> Result<Self, WorkSaveError> {
        let leaf = temp_leaf(phase)?;
        let parent = &lease.held[parent_index(phase)].file;
        lease.revalidate()?;
        let mut file = nt_open_shared_inner(Some(parent), &leaf, true, true, Some(1), true)?;
        let id = file_identity(&file)?;
        check_regular(&file, id)?;
        if file
            .write_all(content)
            .and_then(|_| file.sync_all())
            .is_err()
        {
            let _ = mark_delete_on_close(&file);
            return Err(WorkSaveError::Rejected);
        }
        Ok(Self {
            phase,
            leaf,
            bytes: content.len() as u64,
            digest: Sha256::digest(content).into(),
            id,
        })
    }
    pub(super) fn publish(
        &self,
        lease: &mut OrdinaryWorkWriteLease,
        revision: u64,
        before: DestinationBefore,
    ) -> Result<(), WorkSaveError> {
        lease
            .publish_verified(
                self.phase,
                revision,
                &self.leaf,
                self.bytes,
                self.digest,
                Some(before),
            )
            .map(|_| ())
            .map_err(|error| {
                if lease.dispatched
                    || matches!(
                        error,
                        super::super::work_publication::WorkPublicationError::Unknown
                    )
                {
                    WorkSaveError::Unknown
                } else {
                    WorkSaveError::Rejected
                }
            })
    }
    pub(super) fn discard(&self, lease: &OrdinaryWorkWriteLease) {
        if lease.revalidate().is_err() {
            return;
        }
        if let Ok(file) =
            open_relative_for_delete(&lease.held[parent_index(self.phase)].file, &self.leaf, true)
        {
            if check_regular(&file, self.id).is_ok() {
                let _ = mark_delete_on_close(&file);
            }
        }
    }
}
fn snapshot_names(lease: &OrdinaryWorkWriteLease) -> Result<Vec<String>, WorkSaveError> {
    lease.revalidate()?;
    let mut names = Vec::new();
    let entries =
        std::fs::read_dir(&lease.held[3].facts.guid_path).map_err(|_| WorkSaveError::Rejected)?;
    for (index, entry) in entries.enumerate() {
        if index >= 10000 {
            return Err(WorkSaveError::Compatibility);
        }
        let name = entry.map_err(|_| WorkSaveError::Rejected)?.file_name();
        if let Some(n) = name.to_str().filter(|n| snapshot_revision(n).is_some()) {
            names.push(n.to_owned());
        }
    }
    lease.revalidate()?;
    Ok(names)
}
fn remove_unretained(lease: &OrdinaryWorkWriteLease, names: &[String], keep: &BTreeSet<String>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
    let mut remaining = 64 * 1024 * 1024u64;
    for name in names.iter().filter(|n| !keep.contains(*n)) {
        if std::time::Instant::now() >= deadline || lease.revalidate().is_err() {
            return;
        }
        let Ok(mut file) = open_relative_for_delete(&lease.held[3].file, name, true) else {
            continue;
        };
        let Ok(id) = file_identity(&file) else {
            continue;
        };
        if check_regular(&file, id).is_err() {
            continue;
        }
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if !(1..=16 * 1024 * 1024).contains(&meta.len()) {
            continue;
        }
        if meta.len() > remaining {
            continue;
        }
        remaining -= meta.len();
        let mut bytes = Vec::new();
        if (&mut file)
            .take(meta.len() + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 != meta.len()
        {
            continue;
        }
        let Some(revision) = snapshot_revision(name) else {
            continue;
        };
        if *name != format!("r{revision}-{:x}.json", Sha256::digest(&bytes)) {
            continue;
        }
        let Ok(header) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if header["id"] == lease.item_id && header["revision"] == revision {
            let _ = mark_delete_on_close(&file);
        }
    }
}

enum SavedEdit<'a> {
    Session { document: &'a serde_json::Value, redo: bool },
    Paragraph(ParagraphChange<'a>),
    Brand(&'a super::WorkBrandPreview),
    Restore { pointer:[u8;32],title:&'a str,older:&'a serde_json::Value },
    Creative(CreativeChange<'a>),
    Media { sources:&'a [media::Source], replace:Option<(&'a str,&'a str)>, current:&'a dyn Fn()->bool, generated:Option<&'a serde_json::Value> },
}
impl OrdinaryWorkLibrary {
    #[cfg(test)]
    pub(in super::super) fn commit_fixture_paragraph(
        &mut self,
        id: &str,
        previous: u64,
        block: &str,
        original: &str,
        text: &str,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        self.commit_reviewed(
            id,
            previous,
            SavedEdit::Paragraph(ParagraphChange {
                block_id: block,
                original,
                text,
            }),
        )
    }
    /// Only the verified packaged startup owner may save a reviewed paragraph.
    /// The original package grants Work mutations for this ordinary local profile.
    pub fn edit_paragraph(
        &mut self,
        _package: &WorkPackage,
        id: &str,
        previous: u64,
        block_id: &str,
        original: &str,
        text: &str,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        self.commit_reviewed(
            id,
            previous,
            SavedEdit::Paragraph(ParagraphChange {
                block_id,
                original,
                text,
            }),
        )
    }
    pub fn edit_creative(
        &mut self,
        _package: &WorkPackage,
        id: &str,
        previous: u64,
        change: CreativeChange<'_>,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        self.commit_reviewed(id, previous, SavedEdit::Creative(change))
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_creative(
        &mut self,
        id: &str,
        previous: u64,
        change: CreativeChange<'_>,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        self.commit_reviewed(id, previous, SavedEdit::Creative(change))
    }
    pub(super) fn save_brand_revision(&mut self,preview:&super::WorkBrandPreview)->Result<WorkSaveReceipt,WorkSaveError>{
        self.commit_reviewed(&preview.item,preview.revision,SavedEdit::Brand(preview))
    }
    pub(super) fn restore_admitted(&mut self,id:&str,previous:u64,pointer:[u8;32],title:&str,older:&serde_json::Value)->Result<WorkSaveReceipt,WorkSaveError>{
        self.commit_reviewed(id,previous,SavedEdit::Restore{pointer,title,older})
    }
    /// Validate a canonical PCM16 WAVE before offering a local narration review.
    pub fn narration_duration(wav: &[u8]) -> Result<f64, WorkSaveError> {
        media::Source::narration_duration(wav)
    }

    /// Commit only the exact in-memory narration to the viewed video revision.
    /// The caller owns explicit approval and must revoke `current` on owner change.
    pub fn import_narration(
        &mut self, id: &str, revision: u64, wav: Vec<u8>, current: impl Fn() -> bool,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        if self.write_unknown { return Err(WorkSaveError::Unknown); }
        if !current() || self.viewed.as_ref().is_none_or(|v| v.id != id || v.revision != revision)
            || self.catalog.as_ref().and_then(|c| c.issued.get(id))
                .is_none_or(|row| row.kind != "video" || row.document_revision != Some(revision)) {
            return Err(WorkSaveError::Rejected);
        }
        let source = media::Source::narration(wav)?;
        if !current() { return Err(WorkSaveError::Rejected); }
        self.commit_reviewed(id, revision, SavedEdit::Media {
            sources: &[source], replace: None, current: &current, generated: None,
        })
    }

    pub fn import_movie_soundtrack(
        &mut self, _package: &WorkPackage, id: &str, revision: u64, file: File,
        current: impl Fn() -> bool,
        decode: impl FnOnce(File, &str) -> Result<(Vec<u8>, u32, u16), WorkSaveError>,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        if self.write_unknown { return Err(WorkSaveError::Unknown); }
        if !current() || self.viewed.as_ref().is_none_or(|v| v.id != id || v.revision != revision)
            || self.catalog.as_ref().and_then(|c| c.issued.get(id))
                .is_none_or(|row| row.kind != "video" || row.document_revision != Some(revision)) {
            return Err(WorkSaveError::Rejected);
        }
        let source = media::Source::soundtrack(file, &current, decode)?;
        self.commit_reviewed(id, revision, SavedEdit::Media { sources: &[source], replace: None, current: &current, generated: None })
    }
    /// Validate all held selections against the same saved document. Import
    /// produces one catalog update and one undoable document revision.
    pub fn import_selected_media_batch(
        &mut self, _package: &WorkPackage, id: &str, revision: u64, files: Vec<File>,
        current: impl Fn() -> bool,
        probe: impl Fn(&[u8], &str) -> Result<(Option<(u32,u32)>, f64, Option<Vec<u8>>), WorkSaveError>,
        probe_movie: impl Fn(&File, &str, u64) -> Result<(Option<(u32,u32)>, f64, Option<Vec<u8>>), WorkSaveError>,
    ) -> Result<(WorkSaveReceipt, MediaBatchSummary), WorkSaveError> {
        if self.write_unknown { return Err(WorkSaveError::Unknown); }
        if !current() || self.viewed.as_ref().is_none_or(|v| v.id != id || v.revision != revision) {
            return Err(WorkSaveError::Rejected);
        }
        let row = self.catalog.as_ref().and_then(|c| c.issued.get(id))
            .filter(|row| row.document_revision == Some(revision)).ok_or(WorkSaveError::Rejected)?;
        let (sources,summary) = media::selected_batch(files, row.kind == "video", &current, probe, probe_movie)?;
        let saved = self.commit_reviewed(id, revision, SavedEdit::Media {
            sources: &sources, replace: None, current: &current, generated: None,
        })?;
        Ok((saved, summary))
    }
    /// Explicitly admit an already published generated image to the reviewed
    /// current document. Existing canvas placement remains a separate edit.
    pub fn insert_generated_png(
        &mut self, id: &str, revision: u64, asset: &serde_json::Value,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        let source = self.reviewed_generated_source(id,revision,asset)?;
        self.commit_reviewed(id,revision,SavedEdit::Media {
            sources: &[source], replace: None, current: &||true, generated: Some(asset),
        })
    }

    pub fn import_selected_media(
        &mut self,_package:&WorkPackage,id:&str,revision:u64,file:File,replace:Option<(&str,&str)>,
        current:impl Fn()->bool,probe:impl FnOnce(&[u8],&str)->Result<(Option<(u32,u32)>,f64,Option<Vec<u8>>),WorkSaveError>,
    )->Result<WorkSaveReceipt,WorkSaveError>{
        if self.write_unknown{return Err(WorkSaveError::Unknown);}
        if !current()||self.viewed.as_ref().is_none_or(|v|v.id!=id||v.revision!=revision){return Err(WorkSaveError::Rejected);}
        let source=media::Source::read(file,probe)?;
        self.commit_reviewed(id,revision,SavedEdit::Media{sources:&[source],replace,current:&current,generated:None})
    }
    pub fn import_selected_video_media(
        &mut self, _package: &WorkPackage, id: &str, revision: u64, file: File,
        replace: Option<(&str, &str)>, current: impl Fn() -> bool,
        probe: impl FnOnce(&[u8], &str) -> Result<(Option<(u32,u32)>, f64, Option<Vec<u8>>), WorkSaveError>,
        probe_movie: impl FnOnce(&File, &str, u64) -> Result<(Option<(u32,u32)>, f64, Option<Vec<u8>>), WorkSaveError>,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        if self.write_unknown { return Err(WorkSaveError::Unknown); }
        if !current() || self.viewed.as_ref().is_none_or(|v| v.id != id || v.revision != revision)
            || self.catalog.as_ref().and_then(|c| c.issued.get(id))
                .is_none_or(|row| row.kind != "video" || row.document_revision != Some(revision)) {
            return Err(WorkSaveError::Rejected);
        }
        let source = media::Source::read_streaming(file, &current, probe, probe_movie)?;
        self.commit_reviewed(id, revision, SavedEdit::Media { sources: &[source], replace, current: &current, generated: None })
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_import(&mut self,id:&str,revision:u64,file:File,replace:Option<(&str,&str)>)->Result<WorkSaveReceipt,WorkSaveError>{
        let source=media::Source::read(file,|_,_|Err(WorkSaveError::Compatibility))?;
        self.commit_reviewed(id,revision,SavedEdit::Media{sources:&[source],replace,current:&||true,generated:None})
    }
    pub fn step_studio_history(&mut self, _package: &WorkPackage, id: &str, revision: u64, redo: bool)
        -> Result<(WorkSaveReceipt, WorkDocumentRead), WorkSaveError> {
        self.step_history(id, revision, redo)
    }

    pub(in super::super) fn step_history(&mut self, id: &str, revision: u64, redo: bool)
        -> Result<(WorkSaveReceipt, WorkDocumentRead), WorkSaveError> {
        let viewed = self.viewed.as_ref().filter(|v| v.id == id && v.revision == revision).ok_or(WorkSaveError::Rejected)?;
        let target = self.studio_history.target(id, revision, &viewed.hash, redo).ok_or(WorkSaveError::Rejected)?;
        let doc: serde_json::Value = serde_json::from_slice(&target).map_err(|_| WorkSaveError::Compatibility)?;
        let title = doc["title"].as_str().ok_or(WorkSaveError::Compatibility)?;
        let kind = doc["kind"].as_str().ok_or(WorkSaveError::Compatibility)?;
        let saved = self.commit_reviewed(id, revision, SavedEdit::Session { document: &doc, redo })?;
        let reopened = self.open_written(&saved, title, kind).map_err(|_| WorkSaveError::Unknown)?;
        Ok((saved, reopened))
    }

    fn commit_reviewed(
        &mut self,
        id: &str,
        previous: u64,
        change: SavedEdit<'_>,
    ) -> Result<WorkSaveReceipt, WorkSaveError> {
        use WorkSaveError::*;
        if self.write_unknown {
            return Err(Unknown);
        }
        let catalog = self.catalog.as_ref().ok_or(Rejected)?;
        let row = catalog
            .issued
            .get(id)
            .filter(|r| r.supports_preview() && r.document_revision == Some(previous))
            .ok_or(Rejected)?;
        let viewed = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == previous)
            .ok_or(Rejected)?;
        let issued = |id: &str, text: &str| {
            viewed
                .editable
                .iter()
                .any(|p| p.block_id == id && p.text == text)
        };
        if let SavedEdit::Creative(CreativeChange::Manage(creative_edit::controls::Action::Timeline(
            creative_edit::controls::timeline::Change::AppendTranscript(plan)))) = &change {
            self.confirm_speech_import(id, previous, plan)?;
        }
        let _held_image = match &change {
            SavedEdit::Creative(CreativeChange::Manage(creative_edit::controls::Action::Image { change, .. })) =>
                change.replacement().map(|(key, hash)| self.hold_reviewed_image(id, previous, key, hash)).transpose()?,
            SavedEdit::Creative(CreativeChange::PlaceImage(place)) if place.reviewed(&viewed.insert_targets,&viewed.controls) => Some(self.hold_reviewed_image(id,previous,&place.asset,&place.hash)?),
            SavedEdit::Creative(CreativeChange::PlaceImage(_)) => return Err(Rejected),
            _ => None,
        };
        let title = match &change {
            SavedEdit::Brand(p) if p.item==id&&p.revision==previous=>row.title.as_str(),
            SavedEdit::Creative(CreativeChange::PlaceImage(_))=>row.title.as_str(),
            SavedEdit::Session{document,..} => document["title"].as_str().ok_or(Rejected)?,
            SavedEdit::Restore{pointer,title,older} if viewed.versions.as_ref().is_some_and(|v|v.hash==*pointer&&older["revision"].as_u64().is_some_and(|n|v.entries.contains_key(&n)))=>*title,
            SavedEdit::Media{current,replace,..} if current()&&replace.is_none_or(|(id,h)|viewed.reviewed_media.contains(&(id.to_owned(),h.to_owned())))=>row.title.as_str(),
            SavedEdit::Creative(CreativeChange::Manage(action))
                if action.permitted(&viewed.controls) =>
            {
                row.title.as_str()
            }
            SavedEdit::Creative(CreativeChange::AddText { surface })
                if viewed.insert_targets.iter().any(|s| s.id == *surface) =>
            {
                row.title.as_str()
            }
            SavedEdit::Creative(CreativeChange::FirstCaption) if viewed.first_caption => {
                row.title.as_str()
            }
            SavedEdit::Creative(CreativeChange::Caption { id, before, .. })
                if row.kind == "video" && issued(id, before) =>
            {
                row.title.as_str()
            }
            SavedEdit::Paragraph(p) if row.kind == "document" && issued(p.block_id, p.original) => {
                row.title.as_str()
            }
            SavedEdit::Creative(CreativeChange::Rename { before, after })
                if row.title == *before =>
            {
                *after
            }
            SavedEdit::Creative(CreativeChange::ObjectText {
                surface,
                node,
                before,
                ..
            }) if creative_edit::surfaces(&row.kind).is_some()
                && viewed.editable.iter().any(|p| {
                    p.surface_id.as_deref() == Some(*surface)
                        && p.block_id == *node
                        && p.text == *before
                }) =>
            {
                row.title.as_str()
            }
            SavedEdit::Creative(CreativeChange::Notes { slide, before, .. })
                if row.kind == "slides"
                    && viewed.slide_id.as_deref() == Some(*slide)
                    && viewed.notes.as_deref() == Some(*before) =>
            {
                row.title.as_str()
            }
            _ => return Err(Rejected),
        };
        crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Compatibility)?;
        let manifest = self.manifest_file()?.ok_or(Rejected)?;
        if <[u8; 32]>::from(Sha256::digest(&manifest.bytes)) != catalog.hash {
            return Err(Rejected);
        }
        let content = saved_library::manifest(&manifest.bytes).ok_or(Compatibility)?;
        let _workspaces = self.check_controller(&content)?;
        let prefix = format!("work/documents/{:x}", Sha256::digest(id));
        let pointer = self.file(&format!("{prefix}/revisions.json"), 2 * 1024 * 1024)?;
        if let SavedEdit::Restore{pointer:expected,..}=&change{if <[u8;32]>::from(Sha256::digest(&pointer.bytes))!=*expected{return Err(Rejected);}}
        let head = saved_library::head(&pointer.bytes, id).ok_or(Compatibility)?;
        if head.revision != previous
            || head.sha256 != viewed.hash
            || head.title != row.title
            || head.updated_at != row.updated_at
        {
            return Err(Rejected);
        }
        let origfile = format!("{prefix}/snapshots/r{previous}-{}.json", head.sha256);
        let original_file = self.file(&origfile, 16 * 1024 * 1024)?;
        if original_file.bytes.len() as u64 != head.bytes
            || format!("{:x}", Sha256::digest(&original_file.bytes)) != head.sha256
        {
            return Err(Rejected);
        }
        let optional = |name: &str, limit| match self.file(&format!("{prefix}/{name}"), limit) {
            Ok(f) => Ok(Some(f)),
            Err(ProfileError::MissingEntry) => Ok(None),
            Err(e) => Err(WorkSaveError::from(e)),
        };
        let backup = optional("revisions.previous.json", 2 * 1024 * 1024)?;
        if backup.as_ref().is_some_and(|f| {
            saved_library::head(&f.bytes, id).is_none_or(|h| h.revision > previous)
        }) {
            return Err(Compatibility);
        }
        let mirror = optional("work-document.json", 16 * 1024 * 1024)?;
        if mirror
            .as_ref()
            .is_some_and(|f| f.bytes != original_file.bytes)
        {
            return Err(Compatibility);
        }
        let mut lease = self.roots.acquire_work_write(id)?;
        let names = snapshot_names(&lease)?;
        let revision = names
            .iter()
            .filter_map(|n| snapshot_revision(n))
            .max()
            .unwrap_or(previous)
            .max(previous)
            .checked_add(1)
            .filter(|n| *n <= 9_007_199_254_740_991)
            .ok_or(Rejected)?;
        let stamp = utc();
        let id_count = match &change {
            SavedEdit::Creative(CreativeChange::PlaceImage(place)) => place.ids(),
            SavedEdit::Creative(CreativeChange::AddText { .. } | CreativeChange::FirstCaption) => 1,
            SavedEdit::Creative(CreativeChange::Manage(action)) => {
                action.id_count(&viewed.controls)
            }
            _ => 0,
        };
        let ids = (0..id_count)
            .map(|_| random_uuid())
            .collect::<Result<Vec<_>, _>>()?;
        let mut media_plan=if let SavedEdit::Media{sources,replace,current,generated}=&change {
            if let Some(asset) = generated {
                if sources.len()!=1 || replace.is_some() || !current() { return Err(Rejected); }
                Some(media::Plan::prepare_generated(self,id,previous,&original_file.bytes,&sources[0],
                    Some(*asset),&stamp)?)
            } else {
                Some(media::Plan::prepare(self,id,&original_file.bytes,sources,*replace,&stamp,*current)?)
            }
        }else{None};
        let snapshot = match &change {
            SavedEdit::Session { document, .. } => {
                let mut authored: serde_json::Value = serde_json::from_slice(&original_file.bytes).map_err(|_| Compatibility)?;
                if document["id"] != authored["id"] || document["kind"] != authored["kind"] { return Err(Rejected); }
                for key in ["data","title","assets"] {
                    if let Some(value) = document.get(key) { authored[key] = value.clone(); }
                    else if let Some(map) = authored.as_object_mut() { map.remove(key); }
                }
                authored["revision"] = revision.into();
                authored["updatedAt"] = stamp.clone().into();
                musebench_core::work::validate_work_document(&authored).map_err(|_| Rejected)?;
                let bytes = musebench_core::work::json::js_stringify(&authored).map_err(|_| Rejected)?.into_bytes();
                (bytes.len() <= 16 * 1024 * 1024).then_some(bytes)
            }
            SavedEdit::Brand(p)=>p.authored(&original_file.bytes,revision,&stamp),
            SavedEdit::Restore{older,..}=>versions::authored(older,&original_file.bytes,id,previous,revision,&stamp),
            SavedEdit::Media{..}=>Some(media_plan.as_ref().ok_or(Rejected)?.authored(&original_file.bytes,id,previous,revision,&stamp)?),
            SavedEdit::Paragraph(edit) => musebench_core::work::document_edit::author_snapshot(
                &original_file.bytes,
                id,
                previous,
                revision,
                &stamp,
                edit,
            ),
            SavedEdit::Creative(edit) => Some(creative_edit::author_detailed(
                &original_file.bytes,
                id,
                &row.kind,
                previous,
                revision,
                &stamp,
                edit,
                ids,
            ).map_err(|error| match error {
                creative_edit::AuthorError::Paste(reason) => WorkSaveError::Paste(reason),
                creative_edit::AuthorError::InvalidEdit => Rejected,
            })?),
        }
        .ok_or(Rejected)?;
        let sha = format!("{:x}", Sha256::digest(&snapshot));
        let plans = plan(
            &manifest.bytes,
            &pointer.bytes,
            id,
            previous,
            revision,
            &stamp,
            &row.kind,
            &row.title,
            title,
            &sha,
            snapshot.len() as u64,
            match &change{SavedEdit::Media{..}=>musebench_core::work::document_journal::EditOrigin::Import,SavedEdit::Restore{..}=>musebench_core::work::document_journal::EditOrigin::Restore,_=>musebench_core::work::document_journal::EditOrigin::User},
        )
        .ok_or(Compatibility)?;
        let mut stages = Vec::new();
        for (phase, bytes) in [
            (Phase::Snapshot, snapshot.as_slice()),
            (Phase::Backup, plans.backup.as_slice()),
            (Phase::Pointer, plans.pointer.as_slice()),
            (Phase::Mirror, snapshot.as_slice()),
            (Phase::Manifest, plans.manifest.as_slice()),
        ] {
            match Staged::new(&lease, phase, bytes) {
                Ok(staged) => stages.push(staged),
                Err(error) => {
                    for file in &stages {
                        file.discard(&lease);
                    }
                    return Err(error);
                }
            }
        }
        let mut old = [None, backup, Some(pointer), mirror, Some(manifest)];
        let result = (|| {
            // Physical originals, derived previews, and their catalog stay pinned through the document head readback.
            let _managed = if let (Some(plan), SavedEdit::Media { sources, current, .. }) = (media_plan.take(), &change) {
                let held = plan.publish(&mut lease, sources, *current)?;
                if !current() { return Err(if lease.dispatched { Unknown } else { Rejected }); }
                Some(held)
            } else { None };
            for (index, stage) in stages.iter().enumerate() {
                // Every existing destination stays pinned until its own rename.
                // A prior rename or uncertain OS outcome permanently fences replay.
                let before = match old[index].take() {
                    None => DestinationBefore::Absent,
                    Some(previous) => DestinationBefore::Present {
                        identity: file_identity(&previous._file).map_err(|_| {
                            if lease.dispatched {
                                Unknown
                            } else {
                                Rejected
                            }
                        })?,
                        bytes: previous.bytes.len() as u64,
                        sha256: Sha256::digest(&previous.bytes).into(),
                    },
                };
                stage.publish(&mut lease, revision, before)?;
            }
            let confirmed = self
                .file("work/manifest.json", 8 * 1024 * 1024)
                .map_err(|_| Unknown)?;
            let current = self
                .file(&format!("{prefix}/revisions.json"), 2 * 1024 * 1024)
                .map_err(|_| Unknown)?;
            let saved = self
                .file(
                    &format!("{prefix}/snapshots/r{revision}-{sha}.json"),
                    16 * 1024 * 1024,
                )
                .map_err(|_| Unknown)?;
            if confirmed.bytes != plans.manifest
                || current.bytes != plans.pointer
                || saved.bytes != snapshot
            {
                return Err(Unknown);
            }
            remove_unretained(&lease, &names, &plans.kept_files);
            Ok(())
        })();
        if let Err(error) = result {
            let error=if lease.dispatched {Unknown}else{error};
            if error == Unknown {
                lease.fence_unknown();
                self.write_unknown = true;
                self.catalog = None;
                self.viewed = None;
            } else {
                for stage in &stages {
                    stage.discard(&lease);
                }
            }
            return Err(error);
        }
        if lease.finish_after_verified_readback().is_err() {
            self.write_unknown = true;
            self.catalog = None;
            self.viewed = None;
            return Err(Unknown);
        }
        let step = match change { SavedEdit::Session { redo, .. } => Some(redo), _ => None };
        self.studio_history.committed(id, revision, sha.clone(), original_file.bytes, step);
        self.catalog = None;
        self.viewed = None;
        Ok(WorkSaveReceipt {
            item_id: id.to_owned(),
            revision,
            sha256: sha,
        })
    }
}
