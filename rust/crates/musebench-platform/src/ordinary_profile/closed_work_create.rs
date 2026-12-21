use super::super::work_publication::{DestinationBefore, WorkPublicationPhase as Phase};
use super::save::{Staged, random_uuid, utc};
use super::*;
use musebench_core::work::document_create::{BlankKind, blank, valid_title};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{
    io::Write,
    time::{Duration, Instant},
};
pub(crate) mod controller {
    include!("closed_work_controller.rs");
}
mod draft {
    include!("closed_work_draft.rs");
}
use draft::{Draft, Contents};
mod business {include!("closed_work_business.rs");}
const EMPTY: &[u8] = br#"{"version":1,"items":[]}"#;
type Result<T> = std::result::Result<T, WorkSaveError>;

pub(super) fn child(parent: &DirectoryLease, name: &str, exclusive: bool) -> Result<DirectoryLease> {
    // A native create can fail after creating an entry. Treat an ambiguous
    // create or post-create identity failure as uncertain so the caller fences.
    let create = || open_relative(&parent.file, name, true, false)
        .map_err(|error| match error {
            ProfileError::CreationFailed => WorkSaveError::Unknown,
            other => other.into(),
        });
    let (file, created) = if exclusive {
        (create()?, true)
    } else {
        match open_relative(&parent.file, name, false, false) {
            Err(ProfileError::MissingEntry) => (create()?, true),
            result => (result?, false),
        }
    };
    let checked = (|| -> Result<DirectoryLease> {
        let dir = DirectoryLease::from_file(file)?;
        check_parent(&parent.facts, &dir.facts)?;
        Ok(dir)
    })();
    let dir = if created { checked.map_err(|_| WorkSaveError::Unknown)? } else { checked? };
    Ok(dir)
}
pub(super) fn create_bytes(dir: &DirectoryLease, name: &str, bytes: &[u8]) -> Result<File> {
    dir.revalidate()?;
    let mut file = nt_open_shared_inner(Some(&dir.file), name, true, true, Some(1), true)
        .map_err(|error| match error {
            ProfileError::CreationFailed => WorkSaveError::Unknown,
            other => other.into(),
        })?;
    if let Err(error) = file_identity(&file).and_then(|id| check_regular(&file, id)) {
        return Err(if mark_delete_on_close(&file).is_ok() {
            error.into()
        } else {
            WorkSaveError::Unknown
        });
    }
    if file.write_all(bytes).and_then(|_| file.sync_all()).is_err() {
        // A failed cleanup can leave a partially written destination visible.
        // Fence the operation as uncertain instead of claiming a clean rejection.
        return Err(if mark_delete_on_close(&file).is_ok() {
            WorkSaveError::Rejected
        } else {
            WorkSaveError::Unknown
        });
    }
    Ok(file)
}
fn no_sidecars(parent: &File) -> Result<()> {
    for name in [
        "musebench.sqlite-wal",
        "musebench.sqlite-shm",
        "musebench.sqlite-journal",
    ] {
        if !matches!(
            open_relative(parent, name, false, true),
            Err(ProfileError::MissingEntry)
        ) {
            return Err(WorkSaveError::Compatibility);
        }
    }
    Ok(())
}
fn app_hash(db: &Connection) -> Result<[u8; 32]> {
    let record: String = db.query_row(
        "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=8388608",
        [],
        |row| row.get(0),
    )?;
    Ok(Sha256::digest(record.as_bytes()).into())
}
fn db_preflight(
    library: &OrdinaryWorkLibrary,
    empty: bool,
) -> Result<Option<(Identity, [u8; 32])>> {
    let (dir, _held, name) = match library.roots.migration_parent(
        MigrationRoot::Data,
        "work/controller/musebench.sqlite",
        false,
    ) {
        Ok(parts) => parts,
        Err(ProfileError::MissingEntry) if empty => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    no_sidecars(&dir)?;
    let file = match nt_open_shared(Some(&dir), &name, false, true, Some(1)) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) if empty => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let id = file_identity(&file)?;
    check_regular(&file, id)?;
    if file.metadata().map_err(|_| WorkSaveError::Rejected)?.len() > 64 * 1024 * 1024 {
        return Err(WorkSaveError::Compatibility);
    }
    let dos = normalized_path(&file, 0)?;
    let mut uri =
        url::Url::from_file_path(dos.strip_prefix(r"\\?\").ok_or(WorkSaveError::Rejected)?)
            .map_err(|_| WorkSaveError::Rejected)?;
    uri.set_query(Some("mode=ro&immutable=1"));
    let mut db = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let deadline = Instant::now() + Duration::from_secs(3);
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON")?;
    controller::prepare(&db, false, "")?;
    let hash = app_hash(&db)?;
    db.close().map_err(|_| WorkSaveError::Rejected)?;
    no_sidecars(&dir)?;
    Ok(Some((id, hash)))
}
impl OrdinaryWorkLibrary {
    /// Refresh through ordinary listing authority and reopen by issued ID, including duplicate titles.
    pub fn open_written(
        &mut self,
        saved: &WorkSaveReceipt,
        title: &str,
        kind: &str,
    ) -> std::result::Result<WorkDocumentRead, ProfileError> {
        self.open_written_selection(saved, title, kind, None)
    }
    pub fn open_written_selection(
        &mut self,
        saved: &WorkSaveReceipt,
        title: &str,
        kind: &str,
        slide: Option<&str>,
    ) -> std::result::Result<WorkDocumentRead, ProfileError> {
        self.open_written_page(saved, title, kind, slide, ObjectPage::Number(0))
    }
    pub fn edit_reviewed_table(
        &mut self,
        package: &WorkPackage,
        item: &str,
        previous: u64,
        action: &musebench_core::work::creative_edit::controls::Action,
    ) -> Result<(WorkSaveReceipt, std::result::Result<WorkDocumentRead, ProfileError>)> {
        use musebench_core::work::creative_edit::controls::{Action, document::Change};
        let table = match action {
            Action::Table(edit) => edit.table().id(),
            Action::Document(Change::Field(edit)) | Action::SlideField { edit, .. } => &edit.field.block,
            _ => return Err(WorkSaveError::Rejected),
        };
        self.edit_retaining_block(package, item, previous, action, RetainedBlock::Table(table))
    }
    pub fn edit_reviewed_text(
        &mut self,
        package: &WorkPackage,
        item: &str,
        previous: u64,
        action: &musebench_core::work::creative_edit::controls::Action,
    ) -> Result<(WorkSaveReceipt, std::result::Result<WorkDocumentRead, ProfileError>)> {
        use musebench_core::work::creative_edit::controls::{Action, document::Change};
        let Action::Document(Change::Rich(edit)) = action else { return Err(WorkSaveError::Rejected) };
        self.edit_retaining_block(package, item, previous, action, RetainedBlock::RichText(edit.id()))
    }
    /// These edits retain the enclosing block or slide node. Reopen only
    /// its reviewed inspector page, never a page supplied by the UI.
    fn edit_retaining_block(
        &mut self,
        package: &WorkPackage,
        item: &str,
        previous: u64,
        action: &musebench_core::work::creative_edit::controls::Action,
        block: RetainedBlock<'_>,
    ) -> Result<(WorkSaveReceipt, std::result::Result<WorkDocumentRead, ProfileError>)> {
        use musebench_core::work::creative_edit::CreativeChange;
        let view = self.viewed.as_ref()
            .filter(|v| v.id == item && v.revision == previous && block.reviewed(&v.controls))
            .ok_or(WorkSaveError::Rejected)?;
        let row = self.catalog.as_ref().and_then(|c| c.issued.get(item)).ok_or(WorkSaveError::Rejected)?;
        let (title, kind) = (row.title.clone(), row.kind.clone());
        let (page, slide) = (view.object_page, view.slide_id.clone());
        let saved = self.edit_creative(package, item, previous, CreativeChange::Manage(action))?;
        let read = self.open_written_page(&saved, &title, &kind, slide.as_deref(), ObjectPage::SavedBlock(page, block));
        Ok((saved, read))
    }
    fn open_written_page(
        &mut self,
        saved: &WorkSaveReceipt,
        title: &str,
        kind: &str,
        slide: Option<&str>,
        object_page: ObjectPage<'_>,
    ) -> std::result::Result<WorkDocumentRead, ProfileError> {
        let mut page = self.list(title, Some(kind), None)?;
        while !page.items.iter().any(|item| item.id == saved.item_id) {
            let cursor = page.next_cursor.ok_or(ProfileError::MissingEntry)?;
            page = self.list(title, Some(kind), Some(&cursor))?;
        }
        let doc = self.document_mode(&saved.item_id, saved.revision, 0, object_page, None, slide,None)?;
        if self.viewed.as_ref().is_none_or(|v| v.hash != saved.sha256) {
            self.viewed = None;
            return Err(ProfileError::IdentityChanged);
        }
        Ok(doc)
    }
    pub fn create_blank(
        &mut self,
        _package: &WorkPackage,
        kind: BlankKind,
        title: &str,
    ) -> Result<WorkSaveReceipt> {
        self.create_reviewed(kind, title)
    }
    #[cfg(test)]
    pub(in super::super) fn create_fixture_blank(
        &mut self,
        kind: BlankKind,
        title: &str,
    ) -> Result<WorkSaveReceipt> {
        self.create_reviewed(kind, title)
    }
    fn create_reviewed(&mut self, kind: BlankKind, title: &str) -> Result<WorkSaveReceipt> {
        if !valid_title(title) {
            return Err(WorkSaveError::Rejected);
        }
        self.create_draft(Draft::Blank(kind), title)
    }
    /// Copy a selected Space artifact into a distinct private Work project and task.
    pub fn copy_verified_legacy(
        &mut self,
        team: &str,
        artifact: &musebench_core::work::legacy_artifact::Artifact,
        deadline: Instant,
    ) -> Result<String> {
        let title = artifact.private_title();
        self.create_draft(
            Draft::Copy {
                team,
                artifact,
                deadline,
            },
            title,
        )
        .map(|r| r.item_id)
    }
    pub(super) fn create_transferred(&mut self,project:&super::project_package::rebase::Project,current:&dyn Fn()->bool)->Result<(WorkSaveReceipt,String,String)>{
        let last=project.versions.last().ok_or(WorkSaveError::Rejected)?;
        let title=last["title"].as_str().ok_or(WorkSaveError::Rejected)?.to_owned();
        let kind=last["kind"].as_str().ok_or(WorkSaveError::Rejected)?.to_owned();
        let saved=self.create_draft(Draft::Transferred{project,current},&title)?;
        Ok((saved,title,kind))
    }
    fn create_draft(&mut self, draft: Draft<'_>, title: &str) -> Result<WorkSaveReceipt> {
        use WorkSaveError::*;
        if self.write_unknown {
            return Err(Unknown);
        }
        if !draft.timely() {
            return Err(Rejected);
        }
        let reviewed = self.catalog.as_ref().ok_or(Rejected)?.hash;
        self.roots.revalidate()?;
        crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Compatibility)?;
        let manifest = self.manifest_file()?;
        let bytes = manifest.as_ref().map_or(EMPTY, |m| m.bytes.as_slice());
        if <[u8; 32]>::from(Sha256::digest(bytes)) != reviewed {
            return Err(Rejected);
        }
        let catalog = saved_library::manifest(bytes).ok_or(Compatibility)?;
        let workspaces = self.check_controller(&catalog)?;
        let db_id = db_preflight(self, catalog.items.is_empty())?;
        let item = match &draft{Draft::Transferred{project,..}=>project.versions.first().and_then(|v|v["id"].as_str()).ok_or(Rejected)?.to_owned(),_=>random_uuid()?};
        let project = random_uuid()?;
        let task = random_uuid()?;
        let message1 = random_uuid()?;
        let message2 = random_uuid()?;
        let at = utc();
        let owners = controller::Owners {
            item: &item,
            project: &project,
            task: &task,
            messages: [&message1, &message2],
            at: &at,
        };
        let prepared = draft.build(bytes, title, &owners).ok_or(Compatibility)?;
        let mut lease =
            self.roots
                .acquire_work_destinations(&item, true, !matches!(draft, Draft::Copy{..}|Draft::Business{..}))?;
        let mut stages = Vec::new();
        let mut writes = Vec::new();
        let head=match &prepared.contents{
            Contents::Document{snapshot,pointer}=>{writes.extend([(0,Phase::Snapshot,snapshot),(0,Phase::Pointer,pointer),(0,Phase::Mirror,snapshot)]);0},
            Contents::Artifact(_)|Contents::Request=>0,
            Contents::Versions(v)=>{
                for (n,snapshot) in &v.snapshots{writes.push((*n,Phase::Snapshot,snapshot));}
                if let Some(backup)=&v.backup{writes.push((v.head,Phase::Backup,backup));}
                let (_,last)=v.snapshots.last().filter(|(n,_)|*n==v.head).ok_or(Rejected)?;
                writes.extend([(v.head,Phase::Pointer,&v.pointer),(v.head,Phase::Mirror,last)]);
                v.head
            }
        };
        writes.push((head,Phase::Manifest, &prepared.manifest));
        for (n,phase, data) in writes {
            match Staged::new(&lease, phase, data) {
                Ok(stage) => stages.push((n,stage)),
                Err(e) => {
                    for (_,stage) in &stages {
                        stage.discard(&lease);
                    }
                    return Err(e);
                }
            }
        }
        let mut durable = false;
        let result = (|| -> Result<()> {
            if !draft.timely() {
                return Err(Rejected);
            }
            let ctl = child(&lease.held[0], "controller", false)?;
            no_sidecars(&ctl.file)?;
            // The immutable read owner disallows writers. Release just its DB
            // handle, retaining all reviewed workspace ancestors through commit.
            drop(workspaces._db);
            let workspace = child(
                &self.roots.handles.directories[2],
                "musebench-native-workspaces",
                false,
            )?;
            let dos = normalized_path(&workspace.file, 0)?;
            let base = dos.strip_prefix(r"\\?\").ok_or(Rejected)?;
            let bootstrap = db_id.is_none();
            if bootstrap {
                super::super::fresh_controller::publish_new_database(&ctl.file, |db| {
                    controller::prepare(db, true, base).map_err(|_| ProfileError::InvalidRequest)
                })?;
                durable = true;
            }
            let file = nt_open_shared(Some(&ctl.file), "musebench.sqlite", false, true, Some(3))?;
            let id = file_identity(&file)?;
            check_regular(&file, id)?;
            if db_id.is_some_and(|(expected, _)| expected != id) {
                return Err(Rejected);
            }
            no_sidecars(&ctl.file)?;
            let mut db = Connection::open_with_flags(
                normalized_path(&file, 0)?,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            db.busy_timeout(Duration::from_millis(200))?;
            let deadline = Instant::now() + Duration::from_secs(6);
            db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
            db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;PRAGMA synchronous=FULL;PRAGMA secure_delete=ON;PRAGMA locking_mode=EXCLUSIVE")?;
            let mode: String = db.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
            if mode != "wal" {
                return Err(Compatibility);
            }
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            controller::prepare(&tx, false, base)?;
            if let Some((_, before)) = db_id {
                if app_hash(&tx)? != before {
                    return Err(Rejected);
                }
            }
            let leaf = format!("work-{item}");
            if !draft.timely() {
                return Err(Rejected);
            }
            let project_dir = child(&workspace, &leaf, true)?;
            // A newly created directory remains even if a later step fails.
            // Fence the result until recovery can account for that publication.
            durable = true;
            let project_path = format!("{base}\\{leaf}");
            draft.insert(&tx, &owners, &prepared.package, &project_path)?;
            let objects = child(&ctl, "source-objects", false)?;
            let hash = format!("{:x}", Sha256::digest(&prepared.package));
            let package = create_bytes(&project_dir, "package.json", &prepared.package)?;
            durable = true;
            let object = create_bytes(&objects, &hash, &prepared.package)?;
            let (manifest_stage, document_stages) = stages.split_last().ok_or(Rejected)?;
            let mut artifact_files = None;
            if let Contents::Artifact(bytes) = &prepared.contents {
                let cache = child(&lease.held[0], "artifacts", false)?;
                let cache_file = create_bytes(&cache, &format!("{item}.json"), bytes)?;
                let source_file = create_bytes(&project_dir, "work-artifact.json", bytes)?;
                artifact_files = Some((cache, cache_file, source_file));
            }
            let _assets=if let Draft::Transferred{project,current}=&draft{Some(project.write_media(&lease,*current)?)}else{None};
            for (n,stage) in document_stages {
                if !draft.timely(){return Err(Rejected);}
                stage.publish(&mut lease, *n, DestinationBefore::Absent)?;
            }
            self.roots.revalidate()?;
            crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Rejected)?;
            for dir in [&workspace, &project_dir, &objects, &ctl] {
                dir.revalidate()?;
            }
            check_regular(
                &open_relative(&ctl.file, "musebench.sqlite", false, true)?,
                id,
            )?;
            if !draft.timely(){return Err(Rejected);}
            tx.commit().map_err(|_| Unknown)?;
            db.close().map_err(|_| Unknown)?;
            drop((file, package, object));
            no_sidecars(&ctl.file)?;
            let before = match manifest {
                Some(m) => DestinationBefore::Present {
                    identity: file_identity(&m._file)?,
                    bytes: m.bytes.len() as u64,
                    sha256: reviewed,
                },
                None => DestinationBefore::Absent,
            };
            if !draft.timely(){return Err(Unknown);}
            manifest_stage.1.publish(&mut lease, head, before)?;
            let after = self.manifest_file()?.ok_or(Unknown)?;
            if after.bytes != prepared.manifest {
                return Err(Unknown);
            }
            let manifest = saved_library::manifest(&after.bytes).ok_or(Unknown)?;
            self.check_controller(&manifest)?;
            if matches!(&draft, Draft::Business{..}) || artifact_files.is_some() {
                let row=manifest.items.iter().find(|r|r.id==item).ok_or(Unknown)?;
                self.catalog=Some(Catalog{hash:Sha256::digest(&after.bytes).into(),query:String::new(),scope:LibraryScope::Work(None),issued:BTreeMap::from([(item.clone(),row.clone())]),next:None});
            }
            if let Draft::Business{entry,..}=&draft {
                let restored=if entry.sample {self.legacy_request(&item)?} else {self.pending_work_request(&item)?};
                if restored!=entry.brief{return Err(Unknown);}
            }
            if let Some((cache, cache_file, source_file)) = artifact_files {
                drop((cache_file, source_file));
                cache.revalidate()?;
                let restored = self.legacy_artifact(&item)?;
                let canonical = musebench_core::work::json::js_stringify(restored.value())
                    .map_err(|_| Unknown)?;
                if format!("{:x}", Sha256::digest(canonical.as_bytes())) != prepared.digest {
                    return Err(Unknown);
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            if durable || lease.dispatched || error == Unknown {
                lease.fence_unknown();
                self.write_unknown = true;
                self.catalog = None;
                self.viewed = None;
                return Err(Unknown);
            }
            for (_,stage) in &stages {
                stage.discard(&lease);
            }
            return Err(error);
        }
        self.catalog = None;
        self.viewed = None;
        if lease.finish_after_verified_readback().is_err() {
            self.write_unknown = true;
            return Err(Unknown);
        }
        Ok(WorkSaveReceipt {
            item_id: item,
            revision: head,
            sha256: prepared.digest,
        })
    }
}
