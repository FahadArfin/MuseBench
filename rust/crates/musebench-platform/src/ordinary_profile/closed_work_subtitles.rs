use super::*;
use musebench_core::work::captions::render_saved_captions;
use std::io::{Seek, Write};

// Reserve the final unique name exclusively and mark the creator handle for
// deletion before writing plaintext. Closing it before retain removes the file.
fn prepare_workspace_export(parent: &File, leaf: &str, bytes: &[u8]) -> Result<File, WorkSaveError> {
    use WorkSaveError::Rejected;
    let mut file = nt_open_shared_inner(Some(parent), leaf, true, true, Some(0), true)?;
    let identity = file_identity(&file)?;
    check_regular(&file, identity)?;
    mark_delete_on_close(&file)?;
    file.write_all(bytes).and_then(|_| file.sync_all()).and_then(|_| file.rewind()).map_err(|_| Rejected)?;
    if file.metadata().map_err(|_| Rejected)?.len() != bytes.len() as u64 {return Err(Rejected);}
    let mut buffer = [0; 16 * 1024];
    for expected in bytes.chunks(buffer.len()) {
        file.read_exact(&mut buffer[..expected.len()]).map_err(|_| Rejected)?;
        if &buffer[..expected.len()] != expected {return Err(Rejected);}
    }
    if file_identity(&file)? != identity || file_information(&file)?[10] > 1 {return Err(Rejected);}
    Ok(file)
}

type Receipt = (PathBuf, usize, Vec<String>);

impl OrdinaryWorkLibrary {
    pub fn export_subtitles(
        &self,
        _package: &WorkPackage,
        id: &str,
        revision: u64,
        format: &str,
    ) -> Result<Receipt, WorkSaveError> {
        self.export_reviewed_subtitles(id, revision, format)
    }

    #[cfg(test)]
    pub(in super::super) fn fixture_export_subtitles(
        &self,
        id: &str,
        revision: u64,
        format: &str,
    ) -> Result<Receipt, WorkSaveError> {
        self.export_reviewed_subtitles(id, revision, format)
    }

    fn export_reviewed_subtitles(
        &self,
        id: &str,
        revision: u64,
        format: &str,
    ) -> Result<Receipt, WorkSaveError> {
        self.with_saved_subtitles(id, revision, format, |text, warnings| {
            let (path, bytes) = self.publish_workspace_text(format, text)?;
            Ok((path, bytes, warnings))
        })
    }

    /// Use the same reviewed revision and renderer as workspace export.
    /// Hold the source leases until the selected file has been read back.
    pub fn save_subtitle_copy(
        &self, id: &str, revision: u64, format: &str, destination: &mut File,
        current: impl Fn() -> bool,
    ) -> Result<(usize, Vec<String>), WorkSaveError> {
        use WorkSaveError::Rejected;
        if !current() || destination.metadata().map_err(|_| Rejected)?.len() != 0 {
            return Err(Rejected);
        }
        self.with_saved_subtitles(id, revision, format, |text, warnings| {
            let size = self.publish_selected_bytes(text.as_bytes(), destination, current)?;
            Ok((size, warnings))
        })
    }

    fn with_saved_subtitles<T>(
        &self, id: &str, revision: u64, format: &str,
        publish: impl FnOnce(&str, Vec<String>) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        use WorkSaveError::Rejected;
        if self.write_unknown || !matches!(format, "srt" | "vtt") {
            return Err(Rejected);
        }
        let selection = self
            .viewed
            .as_ref()
            .filter(|view| view.id == id && view.revision == revision)
            .ok_or(Rejected)?;
        let catalog = self.catalog.as_ref().ok_or(Rejected)?;
        let row = catalog
            .issued
            .get(id)
            .filter(|r| r.kind == "video" && r.document_revision == Some(revision))
            .ok_or(Rejected)?;
        // All three sources are held without write/delete sharing through publication.
        let manifest_file = self.manifest_file()?.ok_or(Rejected)?;
        if <[u8; 32]>::from(Sha256::digest(&manifest_file.bytes)) != catalog.hash {
            return Err(Rejected);
        }
        let manifest = saved_library::manifest(&manifest_file.bytes).ok_or(Rejected)?;
        let _workspaces = self.check_controller(&manifest)?;
        let key = format!("{:x}", Sha256::digest(id));
        let pointer = self.file(
            &format!("work/documents/{key}/revisions.json"),
            2 * 1024 * 1024,
        )?;
        let head = saved_library::head(&pointer.bytes, id).ok_or(Rejected)?;
        if head.revision != revision
            || head.sha256 != selection.hash
            || head.title != row.title
            || head.updated_at != row.updated_at
        {
            return Err(Rejected);
        }
        let snapshot = self.file(
            &format!(
                "work/documents/{key}/snapshots/r{revision}-{}.json",
                head.sha256
            ),
            16 * 1024 * 1024,
        )?;
        if snapshot.bytes.len() as u64 != head.bytes
            || format!("{:x}", Sha256::digest(&snapshot.bytes)) != head.sha256
        {
            return Err(Rejected);
        }
        // The issued hash already passed the full video schema. Only caption timing and text are exported.
        let doc: serde_json::Value =
            serde_json::from_slice(&snapshot.bytes).map_err(|_| Rejected)?;
        let data = &doc["data"];
        if data["captions"].as_array().is_none_or(Vec::is_empty) {
            return Err(Rejected);
        }
        let (text, warnings) =
            render_saved_captions(&data["captions"], &data["timebase"], &format.into())
                .map_err(|_| Rejected)?;
        publish(&text, warnings)
    }
    pub(super) fn publish_workspace_text(&self,format:&str,text:&str)->Result<(PathBuf,usize),WorkSaveError>{self.publish_workspace_bytes(format,text.as_bytes())}
    pub(super) fn publish_workspace_bytes(&self,format:&str,bytes:&[u8])->Result<(PathBuf,usize),WorkSaveError>{
        use WorkSaveError::{Rejected,Unknown};
        if !matches!(format,"srt"|"vtt"|"md"|"csv"|"json"|"pdf"|"docx"|"xlsx"|"pptx"|"png"|"jpeg"|"webp"|"gif"|"mp4"){return Err(Rejected);}
        self.roots.revalidate()?;
        crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Rejected)?;
        let parent = &self.roots.handles.directories[0];
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| Rejected)?;
        let nonce = hex(&nonce);
        let leaf = format!("MuseBench-export-{nonce}.{format}");
        let staged = prepare_workspace_export(&parent.file, &leaf, bytes)?;
        let named = normalized_path(&staged, 0).map_err(|_| Rejected)?;
        if !same_path(&named, &format!("{}\\{leaf}", normalized_path(&parent.file, 0).map_err(|_| Rejected)?)) {
            return Err(Rejected);
        }
        self.roots.revalidate()?;
        // Releasing disposition publishes the already verified file. If the
        // process exits before this decision, Windows removes the owned file.
        super::super::ordinary_pins_transfer::retain_created_file(&staged).map_err(|_| Unknown)?;
        self.roots.revalidate().map_err(|_| Unknown)?;
        Ok((PathBuf::from(named), bytes.len()))
    }
}

#[cfg(test)]
mod workspace_export_stage_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[::core::prelude::v1::test]
    fn unpublished_owned_export_is_deleted_and_collision_is_untouched() {
        let mut nonce=[0u8;16]; getrandom::fill(&mut nonce).unwrap();
        let directory=std::env::temp_dir().join(format!("muse-work-stage-fixture-{}",hex(&nonce)));
        std::fs::create_dir(&directory).unwrap();
        let parent=std::fs::OpenOptions::new().read(true).share_mode(7)
            .custom_flags(0x02000000).open(&directory).unwrap();
        let pending=directory.join("pending.txt");
        let file=prepare_workspace_export(&parent,"pending.txt",b"private sample").unwrap();
        drop(file);
        assert!(!pending.exists());
        let occupied=directory.join("occupied.txt");
        std::fs::write(&occupied,b"foreign").unwrap();
        assert!(prepare_workspace_export(&parent,"occupied.txt",b"replacement").is_err());
        assert_eq!(std::fs::read(&occupied).unwrap(),b"foreign");
        let retained=directory.join("retained.txt");
        let file=prepare_workspace_export(&parent,"retained.txt",b"published").unwrap();
        super::super::super::ordinary_pins_transfer::retain_created_file(&file).unwrap();
        drop(file);
        assert_eq!(std::fs::read(&retained).unwrap(),b"published");
        std::fs::remove_file(occupied).unwrap();
        std::fs::remove_file(retained).unwrap();
        drop(parent);
        std::fs::remove_dir(directory).unwrap();
    }
}
