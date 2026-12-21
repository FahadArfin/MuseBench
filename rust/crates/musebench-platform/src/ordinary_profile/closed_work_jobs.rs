//! Historical Work records only. Never initialize a queue or use the stored
//! destination as an authority to open a file.
use super::*;
use saved_library::jobs::{JobCheck, JobObservation, SavedJob};
use serde::Deserialize;
use std::time::{Duration, Instant};
#[path = "closed_work_jobs_inspect.rs"]
mod inspect;
#[path="closed_work_jobs_history.rs"]
mod history;

type Checked<T> = Result<T, ProfileError>;
const STALE: ProfileError = ProfileError::IdentityChanged;
const INVALID: ProfileError = ProfileError::InvalidRequest;
const METADATA: u64 = 32 * 1024;
const MAX_RECORDS: usize = 1000;

fn tick(until: Instant) -> Checked<()> {
    if Instant::now() < until { Ok(()) } else { Err(INVALID) }
}

fn inventory(parent: &File, session: bool, until: Instant) -> Checked<BTreeSet<String>> {
    let entries = std::fs::read_dir(normalized_path(parent, 1)?).map_err(|_| STALE)?;
    let mut names = BTreeSet::new();
    for (index, entry) in entries.enumerate() {
        tick(until)?;
        if index >= MAX_RECORDS { return Err(INVALID); }
        let name = entry.map_err(|_| STALE)?.file_name().into_string().map_err(|_| INVALID)?;
        let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
        let include = if session {
            name.strip_prefix("render-").is_some_and(|s| s.len() == 32 && s.bytes().all(hex))
        } else {
            name.strip_suffix(".json").is_some_and(|s| s.len() == 36 && s.bytes().all(|c| c == b'-' || hex(c)))
        };
        if include && !names.insert(name) { return Err(STALE); }
    }
    Ok(names)
}

// Handle-relative access with no write or delete sharing for the full observation.
struct Record {
    file: File,
    id: Identity,
    bytes: Vec<u8>,
}
impl Record {
    fn read(parent: &File, name: &str, max: u64, until: Instant) -> Checked<Self> {
        tick(until)?;
        let mut file = nt_open_shared(Some(parent), name, false, true, Some(1))?;
        let id = file_identity(&file)?;
        check_regular(&file, id)?;
        let len = file.metadata().map_err(|_| STALE)?.len();
        if len > max { return Err(INVALID); }
        let size = usize::try_from(len).map_err(|_| INVALID)?;
        let mut bytes = vec![0; size];
        for chunk in bytes.chunks_mut(65536) {
            tick(until)?;
            file.read_exact(chunk).map_err(|_| STALE)?;
        }
        tick(until)?;
        check_regular(&file, id)?;
        tick(until)?;
        Ok(Self { file, id, bytes })
    }
    fn optional(parent: &File, name: &str, max: u64, until: Instant) -> Checked<Option<Self>> {
        match Self::read(parent, name, max, until) {
            Ok(value) => Ok(Some(value)),
            Err(ProfileError::MissingEntry) => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn fingerprint(&self, hash: &mut Sha256) {
        hash.update(self.id.volume.to_le_bytes());
        hash.update(self.id.file.to_le_bytes());
        hash.update(Sha256::digest(&self.bytes));
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct NodeIdentity {
    dev: String,
    ino: String,
}
impl NodeIdentity {
    fn check(&self, dir: &DirectoryLease) -> Checked<()> {
        let id = dir.facts.identity;
        if id.file == 0 || self.dev != id.volume.to_string() || self.ino != id.file.to_string() {
            return Err(STALE);
        }
        dir.revalidate()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Children {
    jobs: NodeIdentity,
    staging: NodeIdentity,
    artifacts: NodeIdentity,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Marker {
    schema_version: u32,
    profile: NodeIdentity,
    session: NodeIdentity,
    children: Children,
}

fn child(dir: &DirectoryLease, name: &str) -> Checked<DirectoryLease> {
    let sub = DirectoryLease::from_file(open_relative(&dir.file, name, false, false)?)?;
    check_parent(&dir.facts, &sub.facts)?;
    Ok(sub)
}

struct Queue {
    parent: DirectoryLease,
    studio: Option<DirectoryLease>,
    jobs: DirectoryLease,
    session: Option<(Record, DirectoryLease, DirectoryLease)>,
    names: BTreeSet<String>,
}
impl Queue {
    fn session(data: &DirectoryLease, key: &str, until: Instant) -> Checked<Option<Self>> {
        let parent = child(data, key)?;
        let Some(marker) = Record::optional(&parent.file, ".work-render-session-v1.json", METADATA, until)?
            else { return Ok(None); };
        let saved: Marker = serde_json::from_slice(&marker.bytes).map_err(|_| INVALID)?;
        if saved.schema_version != 1 { return Err(INVALID); }
        saved.profile.check(data)?;
        saved.session.check(&parent)?;
        let jobs = child(&parent, "jobs")?;
        let staging = child(&parent, "staging")?;
        let artifacts = child(&parent, "artifacts")?;
        saved.children.jobs.check(&jobs)?;
        saved.children.staging.check(&staging)?;
        saved.children.artifacts.check(&artifacts)?;
        let names = inventory(&jobs.file, false, until)?;
        Ok(Some(Self { parent, studio: None, jobs, session: Some((marker, staging, artifacts)), names }))
    }

    fn studio(data: &DirectoryLease, until: Instant) -> Checked<Self> {
        let parent = child(data, "work")?;
        let studio = child(&parent, "studio")?;
        let jobs = child(&studio, "jobs")?;
        let names = inventory(&jobs.file, false, until)?;
        Ok(Self { parent, studio: Some(studio), jobs, session: None, names })
    }

    fn verify(&self, until: Instant) -> Checked<()> {
        self.parent.revalidate()?;
        if let Some(studio) = &self.studio { studio.revalidate()?; }
        self.jobs.revalidate()?;
        if inventory(&self.jobs.file, false, until)? != self.names { return Err(STALE); }
        if let Some((marker, staging, artifacts)) = &self.session {
            check_regular(&marker.file, marker.id)?;
            staging.revalidate()?;
            artifacts.revalidate()?;
        }
        Ok(())
    }
}

// Keep only the requested job's full record for diagnostics. The fingerprint
// binds a click to the exact catalog that supplied the visible job.
struct CatalogRead {
    rows: Vec<SavedJob>,
    hash: [u8; 32],
    selected: Option<(usize, usize, Record)>,
    queues: Vec<Queue>,
    held: Vec<(File, Identity)>,
}
impl OrdinaryWorkLibrary {
    fn read_job_catalog(&self, wanted: Option<&str>, until: Instant) -> Checked<CatalogRead> {
        self.roots.revalidate()?;
        let data = &self.roots.handles.directories[0];
        let discovery = until.min(Instant::now() + Duration::from_millis(1500));
        let sessions = inventory(&data.file, true, discovery)?;
        let mut queues = Vec::new();
        match Queue::studio(data, until) {
            Ok(queue) => queues.push(queue),
            Err(ProfileError::MissingEntry) => {}
            Err(e) => return Err(e),
        }
        let mut hash = Sha256::new();
        let mut count = queues.first().map_or(0, |q| q.names.len());
        let mut unmarked = Vec::new();
        for key in &sessions {
            tick(discovery)?;
            if let Some(queue) = Queue::session(data, key, discovery)? {
                count += queue.names.len();
                if count > MAX_RECORDS { return Err(INVALID); }
                hash.update(key.as_bytes());
                queues.push(queue);
            } else {
                unmarked.push(key);
            }
        }
        tick(discovery)?;
        let mut ids = BTreeSet::new();
        let mut remaining = 32 * 1024 * 1024u64;
        let mut rows = Vec::new();
        let mut held = Vec::new();
        let mut selected = None;
        for (index, queue) in queues.iter().enumerate() {
            hash.update(queue.jobs.facts.identity.volume.to_le_bytes());
            hash.update(queue.jobs.facts.identity.file.to_le_bytes());
            if let Some((marker, _, _)) = &queue.session { marker.fingerprint(&mut hash); }
            for name in &queue.names {
                if ids.len() >= MAX_RECORDS || !ids.insert(name.clone()) { return Err(INVALID); }
                let record = Record::read(&queue.jobs.file, name, remaining.min(20 * 1024 * 1024), until)?;
                remaining -= record.bytes.len() as u64;
                let mut job = SavedJob::project(name, &record.bytes).ok_or(INVALID)?;
                job.render_session = queue.session.is_some();
                hash.update(name.as_bytes());
                record.fingerprint(&mut hash);
                if wanted == Some(job.id.as_str()) {
                    selected = Some((index, rows.len(), record));
                } else {
                    held.push((record.file, record.id));
                }
                rows.push(job);
            }
        }
        for queue in &queues { queue.verify(until)?; }
        if !queues.first().is_some_and(|q| q.studio.is_some())
            && !matches!(Queue::studio(data, until), Err(ProfileError::MissingEntry))
        { return Err(STALE); }
        for name in unmarked {
            if Queue::session(data, name, until)?.is_some() { return Err(STALE); }
        }
        if inventory(&data.file, true, until)? != sessions { return Err(STALE); }
        for (file, id) in &held { check_regular(file, *id)?; }
        self.roots.revalidate()?;
        tick(until)?;
        Ok(CatalogRead { rows, hash: hash.finalize().into(), selected, queues, held })
    }

    /// A job can locate a page in the ordinary library. It cannot authorize
    /// opening a path, switching to another profile or restoring a document.
    pub fn locate_job_source(&mut self,id:&str,catalog:[u8;32])->Checked<WorkLibraryPage>{
        if self.write_unknown {return Err(STALE)}
        let queue=self.read_job_catalog(Some(id),Instant::now()+Duration::from_secs(8))?;
        if queue.hash!=catalog {return Err(STALE)}
        let (_,index,_)=queue.selected.as_ref().ok_or(STALE)?;
        let job=queue.rows.get(*index).ok_or(STALE)?;
        if !job.source_matches || job.id!=id {return Err(INVALID)}
        self.list_retaining("",LibraryScope::Work(None),None,None,Some(&job.item))
    }

    pub fn saved_jobs(&self) -> Checked<Vec<SavedJob>> {
        let mut catalog = self.read_job_catalog(None, Instant::now() + Duration::from_secs(8))?;
        for row in &mut catalog.rows { row.catalog = catalog.hash; }
        catalog.rows.sort_by(|a,b| b.when.cmp(&a.when).then(a.id.cmp(&b.id)));
        Ok(catalog.rows)
    }

    /// Reissue only the current, byte-verified library revision, and only
    /// if its parsed document still agrees with the job's frozen snapshot.
    /// Destinations, settings and execution authority are never restored.
    pub fn prepare_saved_job_export(
        &mut self, id: &str, catalog: [u8;32],
    ) -> Checked<(SavedJob, WorkDocumentRead)> {
        let until = Instant::now() + Duration::from_secs(12);
        let mut current = self.read_job_catalog(Some(id), until)?;
        if current.hash != catalog { return Err(STALE); }
        let (_, index, record) = current.selected.take().ok_or(STALE)?;
        let mut job = current.rows.swap_remove(index);
        job.catalog = catalog;
        if job.id != id || !job.can_prepare_export() { return Err(INVALID); }
        let revision = job.revision.ok_or(INVALID)?;
        let document = self.document(&job.item, revision, 0, 0)?;
        let held = self.current_revision(&job.item,revision).map_err(|_| STALE)?;
        let frozen: serde_json::Value = serde_json::from_slice(&record.bytes).map_err(|_| INVALID)?;
        let saved: serde_json::Value = serde_json::from_slice(&held.snapshot.bytes).map_err(|_| INVALID)?;
        if !saved.is_object() || frozen["document"] != saved { return Err(STALE); }
        check_regular(&record.file, record.id)?;
        if self.read_job_catalog(None,until)?.hash != catalog { return Err(STALE); }
        Ok((job,document))
    }

    pub fn inspect_saved_job(&self, id: &str, catalog: [u8; 32], check: JobCheck) -> Checked<JobObservation> {
        self.checked_job_output(id, catalog, check, &mut None)
    }

    pub fn copy_saved_output(
        &self, id: &str, catalog: [u8; 32],
        format: musebench_core::work::document_print::source::Format,
        destination: &mut File, live: impl Fn() -> bool,
    ) -> Result<(Option<PathBuf>, usize), WorkSaveError> {
        use WorkSaveError::Rejected;
        if self.write_unknown || !live() || destination.metadata().map_err(|_| Rejected)?.len() != 0 {
            return Err(Rejected);
        }
        let mut retained = None;
        let observed = self.checked_job_output(id, catalog, JobCheck::ManagedArtifact, &mut retained)
            .map_err(|_| Rejected)?;
        let source = retained.ok_or(Rejected)?;
        if observed.copy_format != Some(format) || !live() { return Err(Rejected); }
        check_regular(&source.file, source.id)?;
        self.roots.revalidate()?;
        self.publish_selected_bytes(&source.bytes, destination, live).map(|n| (None, n))
    }

    fn checked_job_output(&self, id: &str, catalog: [u8; 32], check: JobCheck, retained: &mut Option<Record>) -> Checked<JobObservation> {
        let until = Instant::now() + Duration::from_secs(8);
        let current = self.read_job_catalog(Some(id), until)?;
        if current.hash != catalog { return Err(STALE); }
        let (queue, index, record) = current.selected.as_ref().ok_or(STALE)?;
        let result = inspect::observe(&current.queues[*queue], &current.rows[*index], &record.bytes,
            check, until.min(Instant::now() + Duration::from_millis(1500)), retained)?;
        check_regular(&record.file, record.id)?;
        for (file, id) in &current.held { check_regular(file, *id)?; }
        if self.read_job_catalog(None, until)?.hash != catalog { return Err(STALE); }
        Ok(result)
    }
}
