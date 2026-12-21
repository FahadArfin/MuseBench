//! Historical job exports borrow a verified immutable document. They never
//! restore the library head or reopen a destination from a job record.
use super::*;
use musebench_core::work::{
    document_print::source::{Format, Saved},
    saved_library::jobs::HistoricalExport,
};
use serde_json::Value;
use WorkSaveError::Rejected;

impl OrdinaryWorkLibrary {
    fn historical_source<T>(
        &self,
        job: &str,
        catalog: [u8; 32],
        run: impl FnOnce(HistoricalExport, Value) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        if self.write_unknown {
            return Err(WorkSaveError::Unknown);
        }
        let until = Instant::now() + Duration::from_secs(12);
        let mut queue = self.read_job_catalog(Some(job), until)?;
        if queue.hash != catalog {
            return Err(Rejected);
        }
        let (_, index, record) = queue.selected.take().ok_or(Rejected)?;
        let mut entry = queue.rows.swap_remove(index);
        if entry.id != job || !entry.can_prepare_export() {
            return Err(Rejected);
        }
        entry.catalog = catalog;
        let issued = self.catalog.as_ref().ok_or(Rejected)?;
        let item = issued
            .issued
            .get(&entry.item)
            .filter(|v| v.supports_preview())
            .ok_or(Rejected)?;
        let manifest = self.manifest_file()?.ok_or(Rejected)?;
        if <[u8; 32]>::from(Sha256::digest(&manifest.bytes)) != issued.hash {
            return Err(Rejected);
        }
        let _projects =
            self.check_controller(&saved_library::manifest(&manifest.bytes).ok_or(Rejected)?)?;
        let directory = format!("work/documents/{:x}", Sha256::digest(&entry.item));
        let pointer = self.file(&format!("{directory}/revisions.json"), 2 * 1024 * 1024)?;
        let head = saved_library::head(&pointer.bytes, &entry.item).ok_or(Rejected)?;
        if Some(head.revision) != item.document_revision
            || head.title != item.title
            || head.updated_at != item.updated_at
        {
            return Err(Rejected);
        }
        let raw: Value = serde_json::from_slice(&record.bytes).map_err(|_| Rejected)?;
        let mut review = entry
            .review_export_copy(&raw, head.revision)
            .ok_or(Rejected)?;
        review.history_sha = Sha256::digest(&pointer.bytes).into();
        let history: Value = serde_json::from_slice(&pointer.bytes).map_err(|_| Rejected)?;
        let revision = review.revision;
        let prior = history["history"]
            .as_array()
            .ok_or(Rejected)?
            .iter()
            .find(|h| h["revision"] == revision)
            .ok_or(Rejected)?;
        let hash = prior["hash"].as_str().ok_or(Rejected)?;
        if hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            || revision > head.revision
            || (revision==head.revision && hash!=head.sha256)
        {
            return Err(Rejected);
        }
        let snapshot = self.file(
            &format!("{directory}/snapshots/r{revision}-{hash}.json"),
            16 * 1024 * 1024,
        )?;
        if prior["bytes"] != snapshot.bytes.len() as u64
            || format!("{:x}", Sha256::digest(&snapshot.bytes)) != hash
        {
            return Err(Rejected);
        }
        let document: Value = serde_json::from_slice(&snapshot.bytes).map_err(|_| Rejected)?;
        if document != raw["document"]
            || document["id"] != entry.item
            || document["revision"] != revision
            || document["kind"] != item.kind
            || document["title"] != prior["title"]
            || !review.format.supports(&item.kind)
        {
            return Err(Rejected);
        }
        musebench_core::work::validate_work_document(&document).map_err(|_| Rejected)?;
        check_regular(&record.file, record.id)?;
        self.roots.revalidate()?;
        tick(until)?;
        // These guards retain the job, controller, pointer and old revision
        // through media verification, rendering and writing the selected file.
        run(review, document)
    }
    pub fn review_historical_job(&self, job: &str, catalog: [u8; 32]) -> Result<HistoricalExport, WorkSaveError> {
        self.historical_source(job, catalog, |review, _| Ok(review))
    }
    pub fn export_historical_job(
        &self,
        _package: &WorkPackage,
        shown: &HistoricalExport,
        file: &mut File,
        current: impl Fn() -> bool,
        render: impl FnOnce(&Saved, &media::MovieFiles) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<(Option<PathBuf>, usize), WorkSaveError> {
        if !current() || file.metadata().map_err(|_| Rejected)?.len() != 0 {
            return Err(Rejected);
        }
        self.historical_source(&shown.id, shown.catalog, |review, document| {
            if review != *shown || !current() {
                return Err(Rejected);
            }
            self.with_export_media(
                &review.item,
                document,
                review.format,
                &review.options,
                &review.range,
                false,
                &current,
                review.format == Format::VideoMp4,
                |saved, movies| {
                    let bytes = render(saved, movies)?;
                    if !review.format.accepts(&bytes) || !current() {
                        return Err(Rejected);
                    }
                    let until = Instant::now() + Duration::from_secs(8);
                    if self.read_job_catalog(None, until)?.hash != review.catalog {
                        return Err(Rejected);
                    }
                    self.roots.revalidate()?;
                    self.publish_selected_bytes(&bytes, file, &current)
                        .map(|n| (None, n))
                },
            )
        })
    }
}
