use super::*;
use musebench_core::chat_transcript;
use musebench_core::ordinary_code_protocol::OrdinaryCodeHistoryFindParams;
use serde::Deserialize;
use serde_bytes::ByteBuf;
use std::io::{Seek, SeekFrom, Write};

mod portable { include!("closed_chat_export.rs"); }
mod clipboard { include!("closed_chat_clipboard.rs"); }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SavedTranscriptSource {
    VisibleChat,
    RetainedHistory,
    ChatClipboard,
    PortableArchive,
    Dataset,
}

#[derive(Deserialize)]
struct Message {
    role: String,
    text: ByteBuf,
}
#[derive(Deserialize)]
struct Task {
    title: ByteBuf,
    request: ByteBuf,
    #[serde(default)]
    messages: Vec<Message>,
}

pub(super) fn selected(db: &Connection, p: &str, t: &str) -> Result<(String, String)> {
    current_schema(db)?;
    let (task,root,active,stored):(String,String,Option<String>,Option<String>)=db.query_row("SELECT tr.json,json_extract(pr.json,'$.root'),
        CASE WHEN json_extract(a.json,'$.activeProject')<>json(pr.json) THEN json_extract(a.json,'$.activeProject') END,
        CASE WHEN json_extract(a.json,'$.activeProject')<>json(pr.json) THEN pr.json END
        FROM app a JOIN projects pr ON pr.id=?1 JOIN tasks tr ON tr.id=?2
        WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(tr.json AS BLOB))<=?3 AND length(CAST(pr.json AS BLOB))<=?3
        AND json_extract(tr.json,'$.id')=tr.id AND json_extract(tr.json,'$.projectId')=pr.id
        AND json_extract(a.json,'$.task.id')=tr.id AND json_extract(a.json,'$.activeProject.id')=pr.id
        AND json_extract(a.json,'$.task')=json(tr.json)
        AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') u WHERE json_extract(u.value,'$.id')=pr.id
                AND json_extract(u.value,'$.root')=json_extract(pr.json,'$.root'))
        AND (json_extract(a.json,'$.activeProject')=json(pr.json) OR EXISTS(SELECT 1 FROM json_each(a.json,'$.projects') u WHERE u.value=json(pr.json)))
        AND 1=(SELECT count(*) FROM json_each(a.json,'$.tasks') s WHERE json_extract(s.value,'$.id')=tr.id
                AND json_extract(s.value,'$.projectId')=pr.id AND json_extract(s.value,'$.updatedAt')=json_extract(tr.json,'$.updatedAt'))",
        params![p,t,MEMBERS_LIMIT],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).optional()?.ok_or(Stale)?;
    if let (Some(a),Some(p))=(active,stored){
        if !OrdinarySourceRoots::selected_project_matches(&serde_json::from_str::<Value>(&a).map_err(|_|Unsupported)?,&serde_json::from_str::<Value>(&p).map_err(|_|Unsupported)?){return Err(Stale);}
    }
    Ok((task,root))
}

// serde_bytes retains isolated JS surrogates as WTF-8. Match Buffer.from(s,"utf8")
// once per isolated UTF-16 unit, but compare the original code units for request deduplication.
fn field(input: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let needed = out
        .len()
        .checked_add(4 + input.len())
        .filter(|n| *n <= chat_transcript::SOURCE_LIMIT)
        .ok_or(Unsupported)?;
    let at = out.len();
    out.extend_from_slice(&[0; 4]);
    let mut text = input;
    while !text.is_empty() {
        match std::str::from_utf8(text) {
            Ok(s) => {
                out.extend_from_slice(s.as_bytes());
                break;
            }
            Err(e) => {
                let (valid, rest) = text.split_at(e.valid_up_to());
                out.extend_from_slice(valid);
                if !matches!(rest, [0xed, 0xa0..=0xbf, 0x80..=0xbf, ..]) {
                    return Err(Unsupported);
                }
                out.extend_from_slice("�".as_bytes());
                text = &rest[3..];
            }
        }
    }
    if out.len() != needed {
        return Err(Unsupported);
    }
    out[at..at + 4].copy_from_slice(&(input.len() as u32).to_le_bytes());
    Ok(())
}
fn message(role: &str, text: &[u8], request: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let tag = match role {
        "system" => return Ok(()),
        "assistant" => 0,
        "user" if text == request => 2,
        "user" => 1,
        _ => return Err(Unsupported),
    };
    out.push(tag);
    field(text, out)
}
pub use chat_transcript::dataset::{DatasetPairChunk,DatasetPairPage,DatasetPairPreview,DatasetSearch};

fn dataset_summary(counts: chat_transcript::dataset::CuratedCounts, omitted: usize, bytes: usize) -> String {
    format!("{} completed pairs, {} saved messages skipped ({} duplicate pairs, {} credential-like pairs, {} manually excluded pairs), {} bytes",
        counts.pairs-omitted,counts.skipped_messages+2*omitted,counts.duplicate_pairs,counts.credential_pairs,omitted,bytes)
}

struct DatasetWriteReview {
    source: [u8;32],
    digest: [u8;32],
    bytes: usize,
}

pub struct OrdinarySavedTranscript {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    database: File,
    identity: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    payload: Zeroizing<Vec<u8>>,
    clipboard: bool,
    dataset: bool,
    dataset_source: Option<[u8;32]>,
    dataset_counts: Option<chat_transcript::dataset::CuratedCounts>,
    dataset_base_digest: Option<[u8;32]>,
    dataset_curated: bool,
    dataset_write_review: Option<DatasetWriteReview>,
    archive: Option<(String, String)>,
    pub coverage: Option<String>,
    pub truncated: usize,
}
impl OrdinarySavedTranscript {
    /// This action does not need a complete transcript. Confirm the active
    /// chat and the actual workspace behind its saved directory independently.
    pub fn working_directory(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant,
    ) -> Result<String> {
        if !valid_id(project) || !valid_id(task) { return Err(Unsupported); }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, (root, workspace)) = read_closed_db(&roots, deadline, |db| {
            let (_, root) = selected(db, project, task)?;
            let workspace = roots.hold_project_workspace(&root)?;
            Ok((root, workspace))
        })?;
        roots.check_project_workspace(&workspace)?;
        Ok(root)
    }

    pub fn capture(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        scope: SavedTranscriptSource,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        prepare_closed(&roots, deadline)?;
        // Retain the canonical main file without write or delete sharing through the save dialog.
        // A changed selection or external database replacement can never race an approved export.
        let database = database_file(&roots, 1)?;
        let mut dataset_source = None;
        let mut dataset_counts = None;
        let mut dataset_base_digest = None;
        let (identity, stamp, epoch, (root, payload, coverage, truncated, archive)) = read_closed_db(
            &roots,
            deadline,
            |db| {
                let (raw, root) = selected(db, project, task)?;
                if scope == SavedTranscriptSource::PortableArchive {
                    let bundle = portable::capture(&roots, db, project, task, &raw, deadline)?;
                    return Ok((root, bundle.bytes, Some(bundle.coverage), bundle.truncated,
                        Some((bundle.digest, bundle.summary))));
                }
                let t: Task = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
                let mut source = Zeroizing::new(Vec::new());
                field(&t.title, &mut source)?;
                field(&t.request, &mut source)?;
                let mut coverage = None;
                let mut truncated = 0;
                match scope {
                    SavedTranscriptSource::PortableArchive => return Err(Unsupported),
                    SavedTranscriptSource::VisibleChat => {
                        for m in t.messages {
                            message(&m.role, &m.text, &t.request, &mut source)?;
                        }
                    }
                    SavedTranscriptSource::RetainedHistory | SavedTranscriptSource::ChatClipboard | SavedTranscriptSource::Dataset => {
                        let c: String = db
                            .query_row(
                                "SELECT coverage FROM history_coverage WHERE task_id=?",
                                [task],
                                |r| r.get(0),
                            )
                            .optional()?
                            .ok_or(Unsupported)?;
                        if !matches!(c.as_str(), "app-received" | "retained-legacy") {
                            return Err(Unsupported);
                        }
                        coverage = Some(c);
                        // Put may preserve a longer canonical body than the active task snapshot.
                        // Require every visible message id/role to exist before claiming retained history.
                        let complete:bool=db.query_row("SELECT NOT EXISTS(SELECT 1 FROM json_each(?1,'$.messages') m LEFT JOIN chat_history h
                        ON h.task_id=?2 AND h.message_id=json_extract(m.value,'$.id') WHERE h.seq IS NULL OR h.role IS NOT json_extract(m.value,'$.role'))",
                        params![raw,task],|r|r.get(0))?;
                        if !complete {
                            return Err(Unsupported);
                        }
                        if scope == SavedTranscriptSource::Dataset {
                            let snapshot: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
                            let messages = snapshot["messages"].as_array().ok_or(Unsupported)?;
                            let mut dataset = chat_transcript::dataset::Dataset::new(messages).ok_or(Stale)?;
                            let mut source_digest = Sha256::new();
                            let mut hash_source = |value: &str| {
                                source_digest.update((value.len() as u64).to_le_bytes());
                                source_digest.update(value.as_bytes());
                            };
                            for part in [project,task,raw.as_str(),coverage.as_deref().ok_or(Stale)?] {
                                hash_source(part);
                            }
                            let mut q = db.prepare(
                                "SELECT message_id,role,
                                    CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
                                    CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END,seq
                                 FROM chat_history WHERE task_id=? ORDER BY seq LIMIT 25001")?;
                            let mut rows = q.query([task])?;
                            let mut budget = 64usize * 1024 * 1024;
                            while let Some(row) = rows.next()? {
                                if Instant::now() >= deadline { return Err(Unsupported); }
                                let field = |index| row.get_ref(index)?.as_str().map_err(|_| Unsupported);
                                let (id, role, text, metadata) = (field(0)?, field(1)?, field(2)?, field(3)?);
                                budget = budget.checked_sub(id.len() + role.len() + text.len() + metadata.len()).ok_or(Unsupported)?;
                                let seq: i64 = row.get(4)?;
                                hash_source(&seq.to_string());
                                for part in [id,role,text,metadata] { hash_source(part); }
                                let meta: Value = serde_json::from_str(metadata).map_err(|_| Unsupported)?;
                                dataset.observe(id, role, text, &meta).ok_or(Stale)?;
                            }
                            dataset_source = Some(source_digest.finalize().into());
                            let mut bytes = Zeroizing::new(Vec::new());
                            let counts = dataset.render_curated(&mut bytes).ok_or(Unsupported)?;
                            dataset_counts = Some(counts);
                            let base_digest = Sha256::digest(bytes.as_slice());
                            let digest = format!("{:x}",base_digest);
                            dataset_base_digest = Some(base_digest.into());
                            let summary = dataset_summary(counts,0,bytes.len());
                            return Ok((root, bytes, coverage, 0, Some((digest, summary))));
                        }
                        if scope == SavedTranscriptSource::ChatClipboard {
                            let (text, shortened) = clipboard::render(db, task, &raw, deadline)?;
                            return Ok((root, text, coverage, shortened, None));
                        }
                        let mut q=db.prepare("SELECT role,CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
                        json_type(metadata,'$.captureTruncated'),json_extract(metadata,'$.captureTruncated'),
                        message_id=json_extract(metadata,'$.id') AND role=json_extract(metadata,'$.role')
                        FROM chat_history WHERE task_id=? ORDER BY seq LIMIT 25001")?;
                        let mut rows = q.query([task])?;
                        let mut count = 0;
                        while let Some(row) = rows.next()? {
                            count += 1;
                            if count > 25000 || Instant::now() >= deadline {
                                return Err(Unsupported);
                            }
                            let role: String = row.get(0)?;
                            let text = row.get_ref(1)?.as_str().map_err(|_| Unsupported)?;
                            if !row.get::<_, bool>(4)? {
                                return Err(Unsupported);
                            }
                            let ty: Option<String> = row.get(2)?;
                            if !matches!(ty.as_deref(), None | Some("null" | "true" | "false")) {
                                return Err(Unsupported);
                            }
                            if role != "system" && row.get::<_, Option<bool>>(3)? == Some(true) {
                                truncated += 1;
                            }
                            message(&role, text.as_bytes(), &t.request, &mut source)?;
                        }
                    }
                }
                let mut markdown = Zeroizing::new(Vec::new());
                chat_transcript::render(&source, &mut markdown).ok_or(Unsupported)?;
                Ok((root, markdown, coverage, truncated, None))
            },
        )?;
        let workspace = roots.hold_project_workspace(&root)?;
        let result = Self {
            roots,
            workspace,
            database,
            identity,
            stamp,
            epoch,
            payload,
            dataset: scope == SavedTranscriptSource::Dataset,
            dataset_source,
            dataset_counts,
            dataset_base_digest,
            dataset_curated: false,
            dataset_write_review: None,
            clipboard: scope == SavedTranscriptSource::ChatClipboard,
            archive,
            coverage,
            truncated,
        };
        result.validate()?;
        Ok(result)
    }
    pub fn bytes(&self) -> usize {
        self.payload.len()
    }
    pub fn clipboard_markdown(&self) -> Result<&str> {
        if !self.clipboard || self.archive.is_some() { return Err(Unsupported); }
        self.validate()?;
        std::str::from_utf8(&self.payload).map_err(|_| Unsupported)
    }
    /// Bind a private preview to the exact database, workspace and rendered
    /// bytes. No database lease needs to remain open while it is displayed.
    pub fn clipboard_revision(&self) -> Result<[u8; 32]> {
        if !self.clipboard || self.archive.is_some() { return Err(Unsupported); }
        self.review_source_revision()
    }

    /// Bind a dataset review to its canonical source as well as the JSONL
    /// bytes. Omitted messages must not hide a changed database revision.
    pub fn dataset_revision(&self) -> Result<[u8; 32]> {
        if !self.dataset { return Err(Unsupported); }
        self.review_source_revision()
    }

    fn review_source_revision(&self) -> Result<[u8; 32]> {
        self.validate()?;
        let mut digest = Sha256::new();
        if self.dataset {
            digest.update(b"dataset-v1");
            digest.update(self.dataset_source.ok_or(Stale)?);
        }
        digest.update(self.identity.volume.to_le_bytes());
        digest.update(self.identity.file.to_le_bytes());
        digest.update(self.stamp.counter);
        digest.update(self.stamp.modified.to_le_bytes());
        digest.update(self.stamp.bytes.to_le_bytes());
        digest.update(self.epoch.to_le_bytes());
        digest.update((self.workspace.held.len() as u64).to_le_bytes());
        for dir in &self.workspace.held {
            digest.update(dir.facts.identity.volume.to_le_bytes());
            digest.update(dir.facts.identity.file.to_le_bytes());
        }
        digest.update(self.workspace.cwd.to_str().ok_or(Unsupported)?.as_bytes());
        digest.update([0]);
        if self.dataset { digest.update(self.dataset_base_digest.ok_or(Stale)?); }
        else { digest.update(self.payload.as_slice()); }
        Ok(digest.finalize().into())
    }
    pub fn dataset_pairs(&self, offset: usize) -> Result<DatasetPairPage> {
        self.validate()?;
        if !self.dataset || self.dataset_curated { return Err(Unsupported); }
        let count = self.dataset_counts.ok_or(Stale)?.pairs;
        let page = chat_transcript::dataset::pair_page(&self.payload,count,offset).ok_or(Stale)?;
        self.validate()?;
        Ok(page)
    }

    pub fn dataset_pair_chunk(&self, index: usize, digest: [u8;32], part: usize) -> Result<DatasetPairChunk> {
        self.validate()?;
        if !self.dataset || self.dataset_curated { return Err(Unsupported); }
        let count = self.dataset_counts.ok_or(Stale)?.pairs;
        let chunk = chat_transcript::dataset::pair_chunk(&self.payload,count,index,digest,part).ok_or(Stale)?;
        self.validate()?;
        Ok(chunk)
    }

    pub fn dataset_search(&self, query: &str) -> Result<DatasetSearch> {
        self.validate()?;
        if !self.dataset || self.dataset_curated { return Err(Unsupported); }
        let count=self.dataset_counts.ok_or(Stale)?.pairs;
        let found=chat_transcript::dataset::search_pairs(&self.payload,count,query).ok_or(Stale)?;
        self.validate()?;
        Ok(found)
    }

    pub fn dataset_exclude(mut self, omitted: &[(usize,[u8;32])]) -> Result<Self> {
        self.validate()?;
        if !self.dataset || self.dataset_curated { return Err(Unsupported); }
        if omitted.is_empty() {
            self.dataset_curated = true;
            return Ok(self);
        }
        let counts = self.dataset_counts.ok_or(Stale)?;
        let mut payload = Zeroizing::new(Vec::new());
        chat_transcript::dataset::exclude_pairs(&self.payload,counts.pairs,omitted,&mut payload)
            .ok_or(Stale)?;
        let digest = format!("{:x}",Sha256::digest(payload.as_slice()));
        let summary = dataset_summary(counts,omitted.len(),payload.len());
        self.payload = payload;
        self.archive = Some((digest,summary));
        self.dataset_curated = true;
        self.validate()?;
        Ok(self)
    }

    /// Confirm the final reviewed dataset on the separately recaptured,
    /// finalized source. This authorization belongs only to this payload.
    pub fn dataset_confirm_export(mut self, expected_source: [u8;32],
        expected_digest: &str, expected_bytes: usize,
    ) -> Result<Self> {
        if !self.dataset || !self.dataset_curated || self.dataset_write_review.is_some()
            || expected_bytes == 0 || self.payload.len() != expected_bytes
            || self.dataset_revision()? != expected_source
        {
            return Err(Stale);
        }
        let digest = Sha256::digest(self.payload.as_slice());
        if format!("{:x}",digest) != expected_digest
            || self.archive_review().map(|(hash,_)|hash) != Some(expected_digest)
        {
            return Err(Stale);
        }
        self.dataset_write_review = Some(DatasetWriteReview {
            source:expected_source,digest:digest.into(),bytes:expected_bytes,
        });
        self.validate()?;
        Ok(self)
    }

    pub fn archive_review(&self) -> Option<(&str, &str)> {
        self.archive.as_ref().map(|(digest, summary)| (digest.as_str(), summary.as_str()))
    }
    pub fn validate(&self) -> Result<()> {
        clean(&self.roots)?;
        self.roots.check_project_workspace(&self.workspace)?;
        check_regular(&self.database, self.identity)?;
        if database_stamp(&self.database)? != self.stamp
            || self.roots.handles.code_write_epoch.load(Ordering::Acquire) != self.epoch
        {
            return Err(Stale);
        }
        Ok(())
    }
    pub fn write(self, output: &mut File, current: impl Fn() -> bool) -> Result<usize> {
        if self.clipboard { return Err(Unsupported); }
        self.write_payload(output, current)
    }
    pub fn write_reviewed_markdown(
        self, expected: [u8; 32], output: &mut File, current: impl Fn() -> bool,
    ) -> Result<usize> {
        if !current() || self.clipboard_revision()? != expected { return Err(Stale); }
        self.write_payload(output, current)
    }
    fn reviewed_filtered_markdown(
        &self, expected_source:[u8;32], expected_digest:[u8;32], expected_bytes:usize,
        expected_hidden:usize,
    ) -> Result<Zeroizing<String>> {
        if expected_hidden==0 || expected_bytes==0 || self.clipboard_revision()?!=expected_source {
            return Err(Stale);
        }
        let mut filtered=Zeroizing::new(String::new());
        let hidden=chat_transcript::share::filtered_markdown(self.clipboard_markdown()?,&mut filtered)
            .ok_or(Unsupported)?;
        if hidden!=expected_hidden || filtered.len()!=expected_bytes
            || <[u8;32]>::from(Sha256::digest(filtered.as_bytes()))!=expected_digest {
            return Err(Stale);
        }
        self.validate()?;
        Ok(filtered)
    }

    /// Verify the deterministic masked projection before presenting a save
    /// destination. The actual writer repeats the same check on the held source.
    pub fn verify_reviewed_filtered_markdown(
        &self, expected_source:[u8;32], expected_digest:[u8;32], expected_bytes:usize,
        expected_hidden:usize,
    ) -> Result<()> {
        self.reviewed_filtered_markdown(expected_source,expected_digest,expected_bytes,expected_hidden)
            .map(|_|())
    }

    pub fn write_reviewed_filtered_markdown(
        mut self, expected_source:[u8;32], expected_digest:[u8;32], expected_bytes:usize,
        expected_hidden:usize, output:&mut File, current:impl Fn()->bool,
    ) -> Result<usize> {
        if !current(){return Err(Stale);}
        check_regular(output,file_identity(output)?)?;
        if output.metadata().map_err(|_|Unsupported)?.len()!=0 {return Err(Unsupported);}
        let mut filtered=self.reviewed_filtered_markdown(
            expected_source,expected_digest,expected_bytes,expected_hidden)?;
        self.payload=Zeroizing::new(std::mem::take(&mut *filtered).into_bytes());
        self.write_payload(output,current)
    }

    fn write_payload(self, output: &mut File, current: impl Fn() -> bool) -> Result<usize> {
        self.validate()?;
        if self.dataset {
            let reviewed = self.dataset_write_review.as_ref().filter(|_|self.dataset_curated)
                .ok_or(Stale)?;
            if reviewed.bytes == 0 || reviewed.bytes != self.payload.len()
                || reviewed.source != self.dataset_revision()?
                || reviewed.digest != <[u8;32]>::from(Sha256::digest(self.payload.as_slice()))
            {
                return Err(Stale);
            }
        }
        if self.archive.is_some() || self.clipboard {
            check_regular(output, file_identity(output)?)?;
            let path = Zeroizing::new(normalized_path(output, 0)?);
            if self.dataset && self.payload.is_empty() { return Err(Unsupported); }
            let ext = if self.dataset { "jsonl" } else if self.clipboard { "md" } else { "zip" };
            if !Path::new(path.as_str()).extension().is_some_and(|value| value.eq_ignore_ascii_case(ext)) {
                return Err(Unsupported);
            }
        }
        if !current() {
            return Err(Stale);
        }
        output.seek(SeekFrom::Start(0)).map_err(|_| Unsupported)?;
        output.write_all(&self.payload).map_err(|_| Unknown)?;
        output
            .set_len(self.payload.len() as u64)
            .map_err(|_| Unknown)?;
        output.sync_all().map_err(|_| Unknown)?;
        if self.archive.is_some() || self.clipboard {
            // Confirm the actual held file, never a path supplied by the UI.
            let mut block = Zeroizing::new([0u8; 64 * 1024]);
            let mut at = 0;
            if output.metadata().map_err(|_| Unknown)?.len() != self.payload.len() as u64 {
                return Err(Unknown);
            }
            while at < self.payload.len() {
                if !current() { return Err(Unknown); }
                let n = output.seek_read(&mut block[..], at as u64).map_err(|_| Unknown)?;
                if n == 0 || self.payload.get(at..at+n) != Some(&block[..n]) { return Err(Unknown); }
                at += n;
            }
            self.validate().map_err(|_| Unknown)?;
        }
        if !current() {
            return Err(Unknown);
        }
        Ok(self.payload.len())
    }
    pub fn find(
        profile: Arc<OrdinaryProfile>,
        input: &OrdinaryCodeHistoryFindParams,
        deadline: Instant,
    ) -> Result<Value> {
        if !valid_id(&input.project_id) || !valid_id(&input.task_id) || input.query.contains('\0') {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, hit) = read_closed_db(&roots, deadline, |db| {
            let (_, root) = selected(db, &input.project_id, &input.task_id)?;
            let workspace = roots.hold_project_workspace(&root)?;
            let result =
                super::super::ordinary_history_find::find_saved_history(db, input, deadline)?;
            roots.check_project_workspace(&workspace)?;
            Ok(result)
        })?;
        Ok(hit)
    }
}

include!("closed_code_runtime_history.rs");
