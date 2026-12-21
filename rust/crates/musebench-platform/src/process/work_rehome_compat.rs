//! Legacy helper transport. Excluded from the standalone Windows application.
use super::*;
use super::super::private_source_job::{fixed_source_command, FixedSourceEntry};
use crate::ordinary_profile::OrdinarySourceRoots;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::os::windows::fs::OpenOptionsExt;

const MAX_FRAME: usize = 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkRehomeOutput {
    pub root: String,
    pub relative: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkRehomeDirectory {
    pub root: String,
    pub relative: String,
}
pub(crate) struct WorkRehomeReceipt {
    pub source_manifest_sha256: String,
    pub items: Vec<Value>,
    pub outputs: Vec<WorkRehomeOutput>,
    pub directories: Vec<WorkRehomeDirectory>,
    pub cleanup: CleanupReceipt,
    pub ordinary_reopen_confirmed: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Response {
    kind: String,
    version: u64,
    nonce: String,
    generation: String,
    source_manifest_sha256: String,
    status: String,
    ordinary_reopen_confirmed: bool,
    items: Vec<Value>,
    outputs: Vec<WorkRehomeOutput>,
    directories: Vec<WorkRehomeDirectory>,
}

impl WorkRehomeRuntime {
    pub(crate) fn execute(
        &self,
        roots: &OrdinarySourceRoots,
        batch: WorkRehomeBatch,
    ) -> Result<WorkRehomeReceipt, ProcessError> {
        validate_batch(&batch)?;
        if !self.available() {
            return Err(ProcessError::Rejected);
        }
        roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        for path in [
            roots.data_dir().join("work"),
            roots.new_projects_dir().join("musebench-native-workspaces"),
        ] {
            match fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(ProcessError::Rejected),
            }
        }
        let (data_dir, projects_dir) = roots.work_rehome_paths().map_err(|_| ProcessError::Rejected)?;
        let mut entropy = [0u8; 48];
        getrandom::fill(&mut entropy).map_err(|_| ProcessError::Rejected)?;
        let generation = hex(&entropy[..16]);
        let nonce = hex(&entropy[16..]);
        entropy.zeroize();
        let started = Instant::now();
        let deadline = started
            .checked_add(Duration::from_secs(120))
            .ok_or(ProcessError::Rejected)?;
        let startup = started
            .checked_add(Duration::from_secs(8))
            .ok_or(ProcessError::Rejected)?;
        let (mut command, _) = fixed_source_command(&self.package, FixedSourceEntry::WorkRehome)?;
        let (tx, events) = mpsc::sync_channel(1024);
        roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        if Instant::now() >= startup {
            return Err(ProcessError::Rejected);
        }
        let job = RawJob::spawn(&mut command, events).map_err(|_| ProcessError::Rejected)?;
        // Install the retention guard before the first fallible post-spawn operation.
        let mut owner = RehomeOwner {
            roots: Some(roots.clone()),
            package: Some(self.package.clone()),
            job: Some(job),
            root: (0, 0),
            closed: false,
        };
        let result = (|| {
            let job = owner.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
            job.setup_identity(tx)?;
            job.establish_identity_with(startup, || {
                roots.revalidate().map_err(|_| ProcessError::CleanupUnknown)
            })?;
            job.failed = false;
            owner.root = job.identity_snapshot()?;
            let items:Vec<Value>=batch.items.iter().map(|item|json!({"sourceItemId":item.source_item_id,"mode":item.mode,"kind":item.kind,"team":item.team,"revision":item.revision,"sourceSha256":item.source_sha256,"bytes":item.bytes.len(),"assets":item.assets.iter().map(|asset|json!({"sourceAssetId":asset.source_asset_id,"sha256":asset.sha256,"bytes":asset.bytes.len()})).collect::<Vec<_>>()})).collect();
            owner.write(json!({"kind":"work-rehome.bootstrap","version":1,"nonce":nonce,"generation":generation,"dataDir":data_dir,"newProjectsDir":projects_dir,"sourceManifestSha256":batch.source_manifest_sha256,"items":items}),deadline)?;
            for (i, item) in batch.items.iter().enumerate() {
                owner.part(&format!("{i}:head"), &item.bytes, deadline)?;
                for (j, asset) in item.assets.iter().enumerate() {
                    owner.part(&format!("{i}:{j}"), &asset.bytes, deadline)?;
                }
            }
            owner.write(
                json!({"kind":"work-rehome.execute","nonce":nonce}),
                deadline,
            )?;
            let response: Response = serde_json::from_slice(&owner.response(deadline)?)
                .map_err(|_| ProcessError::CleanupUnknown)?;
            if response.kind != "work-rehome.result"
                || response.version != 1
                || response.nonce != nonce
                || response.generation != generation
                || response.source_manifest_sha256 != batch.source_manifest_sha256
                || response.status != "complete"
                || !response.ordinary_reopen_confirmed
            {
                return Err(ProcessError::CleanupUnknown);
            }
            validate_result(&batch, &response)?;
            let cleanup = owner.finish(deadline)?;
            verify_outputs(roots, &response.outputs, &response.directories)?;
            Ok(WorkRehomeReceipt {
                source_manifest_sha256: response.source_manifest_sha256,
                items: response.items,
                outputs: response.outputs,
                directories: response.directories,
                cleanup,
                ordinary_reopen_confirmed: true,
            })
        })();
        if result.is_err() {
            owner.stop();
        }
        result
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|v| format!("{v:02x}")).collect()
}
fn sha(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn uuid(v: &str) -> bool {
    v.len() == 36
        && v.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
fn validate_batch(batch: &WorkRehomeBatch) -> Result<(), ProcessError> {
    if !sha(&batch.source_manifest_sha256) || batch.items.is_empty() || batch.items.len() > 100 {
        return Err(ProcessError::Rejected);
    }
    let mut ids = HashSet::new();
    let mut total = 0usize;
    for item in &batch.items {
        if !uuid(&item.source_item_id)
            || !ids.insert(&item.source_item_id)
            || !matches!(
                item.team.as_str(),
                "finance" | "operations" | "marketing" | "sales" | "analytics" | "engineering"
            )
            || !sha(&item.source_sha256)
            || item.bytes.is_empty()
            || item.bytes.len() > 512 * 1024
            || format!("{:x}", Sha256::digest(&item.bytes)) != item.source_sha256
        {
            return Err(ProcessError::Rejected);
        }
        match item.mode.as_str() {
            "legacy"
                if matches!(
                    item.kind.as_str(),
                    "dashboard" | "document" | "slides" | "motion"
                ) && item.revision.is_none()
                    && item.assets.is_empty() => {}
            "creative"
                if matches!(item.kind.as_str(), "document" | "design")
                    && item.revision.is_some_and(|v| v <= 9_007_199_254_740_991)
                    && item.assets.len() <= 8 => {}
            _ => return Err(ProcessError::Rejected),
        }
        total += item.bytes.len();
        let mut assets = HashSet::new();
        let mut asset_bytes = 0;
        for asset in &item.assets {
            if asset.source_asset_id.is_empty()
                || asset.source_asset_id.len() > 128
                || !assets.insert(&asset.source_asset_id)
                || !sha(&asset.sha256)
                || asset.bytes.is_empty()
                || asset.bytes.len() > 512 * 1024
                || format!("{:x}", Sha256::digest(&asset.bytes)) != asset.sha256
            {
                return Err(ProcessError::Rejected);
            }
            asset_bytes += asset.bytes.len();
        }
        if asset_bytes > 2 * 1024 * 1024 {
            return Err(ProcessError::Rejected);
        }
        total += asset_bytes;
        if total > MAX_TOTAL {
            return Err(ProcessError::Rejected);
        }
    }
    Ok(())
}
fn validate_result(batch: &WorkRehomeBatch, response: &Response) -> Result<(), ProcessError> {
    if response.items.len() != batch.items.len()
        || response.outputs.is_empty()
        || response.outputs.len() > 2048
        || response.directories.len() > 2048
    {
        return Err(ProcessError::CleanupUnknown);
    }
    let mut ids = HashSet::new();
    for (item, record) in batch.items.iter().zip(&response.items) {
        let source = &record["source"];
        let output = &record["output"];
        if record.as_object().is_none_or(|v| v.len() != 3)
            || record["sourceSha256"] != item.source_sha256
            || source["itemId"] != item.source_item_id
            || source["type"] != item.mode
            || source["kind"] != item.kind
            || source["team"] != item.team
            || output["sourceItemId"] != item.source_item_id
        {
            return Err(ProcessError::CleanupUnknown);
        }
        for key in ["itemId", "projectId", "taskId"] {
            let id = output[key].as_str().ok_or(ProcessError::CleanupUnknown)?;
            if !uuid(id)
                || !ids.insert(id.to_owned())
                || batch.items.iter().any(|v| v.source_item_id == id)
            {
                return Err(ProcessError::CleanupUnknown);
            }
        }
        if item.mode == "legacy" {
            if source.as_object().is_none_or(|v| v.len() != 5)
                || output.as_object().is_none_or(|v| v.len() != 5)
                || !source["artifactSha256"].as_str().is_some_and(sha)
                || source["artifactSha256"] != output["artifactSha256"]
            {
                return Err(ProcessError::CleanupUnknown);
            }
        } else {
            if source.as_object().is_none_or(|v| v.len() != 6)
                || output.as_object().is_none_or(|v| v.len() != 7)
                || source["revision"].as_u64() != item.revision
                || output["revision"] != 0
                || !source["documentSha256"].as_str().is_some_and(sha)
                || !output["documentSha256"].as_str().is_some_and(sha)
            {
                return Err(ProcessError::CleanupUnknown);
            }
            let assets = output["assets"]
                .as_array()
                .ok_or(ProcessError::CleanupUnknown)?;
            if assets.len() != item.assets.len() {
                return Err(ProcessError::CleanupUnknown);
            }
            let mut mapped = HashSet::new();
            for asset in assets {
                let old = asset["sourceAssetId"]
                    .as_str()
                    .ok_or(ProcessError::CleanupUnknown)?;
                let original = item
                    .assets
                    .iter()
                    .find(|a| a.source_asset_id == old)
                    .ok_or(ProcessError::CleanupUnknown)?;
                let new = asset["assetId"]
                    .as_str()
                    .ok_or(ProcessError::CleanupUnknown)?;
                if asset.as_object().is_none_or(|v| v.len() != 4)
                    || new.is_empty()
                    || new.len() > 128
                    || !mapped.insert(old)
                    || asset["sha256"] != original.sha256
                    || asset["bytes"].as_u64() != Some(original.bytes.len() as u64)
                {
                    return Err(ProcessError::CleanupUnknown);
                }
            }
        }
    }
    Ok(())
}
fn output_path(
    roots: &OrdinarySourceRoots,
    root: &str,
    relative: &str,
) -> Result<PathBuf, ProcessError> {
    let (base, prefix) = match root {
        "data" => (roots.data_dir(), "work"),
        "new-projects" => (roots.new_projects_dir(), "musebench-native-workspaces"),
        _ => return Err(ProcessError::CleanupUnknown),
    };
    if relative.len() > 2048
        || relative.split('/').next() != Some(prefix)
        || relative.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || (part.ends_with('.') || part.ends_with(' '))
                || part.chars().any(|c| c < ' ' || "\\:*?\"<>|".contains(c))
        })
    {
        return Err(ProcessError::CleanupUnknown);
    }
    let p = base.join(relative);
    checked_path(&p)?;
    Ok(p)
}
fn verify_outputs(
    roots: &OrdinarySourceRoots,
    outputs: &[WorkRehomeOutput],
    directories: &[WorkRehomeDirectory],
) -> Result<(), ProcessError> {
    roots
        .revalidate()
        .map_err(|_| ProcessError::CleanupUnknown)?;
    let mut expected = HashSet::new();
    let mut total = 0u64;
    let mut guards = Vec::new();
    for d in directories {
        let path = output_path(roots, &d.root, &d.relative)?;
        if !expected.insert((d.root.clone(), d.relative.clone())) || !path.is_dir() {
            return Err(ProcessError::CleanupUnknown);
        }
    }
    for output in outputs {
        let path = output_path(roots, &output.root, &output.relative)?;
        total = total
            .checked_add(output.bytes)
            .ok_or(ProcessError::CleanupUnknown)?;
        if !sha(&output.sha256)
            || output.bytes > 16 * 1024 * 1024
            || total > 64 * 1024 * 1024
            || !expected.insert((output.root.clone(), output.relative.clone()))
        {
            return Err(ProcessError::CleanupUnknown);
        }
        // Refuse a reparse point and retain a no-write/no-delete handle through the inventory check.
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x00200000)
            .open(&path)
            .map_err(|_| ProcessError::CleanupUnknown)?;
        let meta = file.metadata().map_err(|_| ProcessError::CleanupUnknown)?;
        if !meta.is_file() || meta.len() != output.bytes {
            return Err(ProcessError::CleanupUnknown);
        }
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the retained File owns this live handle and the output struct is initialized.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(|_| ProcessError::CleanupUnknown)?;
        if info.nNumberOfLinks != 1 || info.dwFileAttributes & 0x400 != 0 {
            return Err(ProcessError::CleanupUnknown);
        }
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut size = 0;
        loop {
            let n = file
                .read(&mut buffer)
                .map_err(|_| ProcessError::CleanupUnknown)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > output.bytes {
                return Err(ProcessError::CleanupUnknown);
            }
            hash.update(&buffer[..n]);
        }
        if size != output.bytes || format!("{:x}", hash.finalize()) != output.sha256 {
            return Err(ProcessError::CleanupUnknown);
        }
        checked_path(&path)?;
        guards.push(file);
    }
    fn walk(
        root: &str,
        base: &Path,
        relative: &str,
        actual: &mut HashSet<(String, String)>,
    ) -> Result<(), ProcessError> {
        if actual.len() >= 4096 || !actual.insert((root.into(), relative.into())) {
            return Err(ProcessError::CleanupUnknown);
        }
        let path = base.join(relative);
        checked_path(&path)?;
        if path.is_dir() {
            for entry in fs::read_dir(path).map_err(|_| ProcessError::CleanupUnknown)? {
                let entry = entry.map_err(|_| ProcessError::CleanupUnknown)?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| ProcessError::CleanupUnknown)?;
                walk(root, base, &format!("{relative}/{name}"), actual)?;
            }
        }
        Ok(())
    }
    let mut actual = HashSet::new();
    walk("data", roots.data_dir(), "work", &mut actual)?;
    walk(
        "new-projects",
        roots.new_projects_dir(),
        "musebench-native-workspaces",
        &mut actual,
    )?;
    if actual != expected {
        return Err(ProcessError::CleanupUnknown);
    }
    roots.revalidate().map_err(|_| ProcessError::CleanupUnknown)
}
struct RehomeOwner {
    roots: Option<OrdinarySourceRoots>,
    package: Option<Arc<ValidatedOrdinaryCodeInputs>>,
    job: Option<RawJob>,
    root: (u32, u64),
    closed: bool,
}
impl RehomeOwner {
    fn write(&mut self, value: Value, deadline: Instant) -> Result<(), ProcessError> {
        self.roots
            .as_ref()
            .ok_or(ProcessError::CleanupUnknown)?
            .revalidate()
            .map_err(|_| ProcessError::CleanupUnknown)?;
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&value).map_err(|_| ProcessError::Rejected)?,
        );
        if bytes.is_empty() || bytes.len() > MAX_FRAME {
            return Err(ProcessError::Rejected);
        }
        let mut frame = Vec::with_capacity(bytes.len() + 4);
        frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        frame.extend_from_slice(&bytes);
        let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        if job.identity_snapshot()? != self.root {
            return Err(ProcessError::CleanupUnknown);
        }
        job.write_owned_frame(&frame, deadline)
    }
    fn part(&mut self, id: &str, bytes: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        for (i, chunk) in bytes.chunks(192 * 1024).enumerate() {
            self.write(json!({"kind":"work-rehome.chunk","part":id,"offset":i*192*1024,"data":STANDARD.encode(chunk)}),deadline)?;
        }
        Ok(())
    }
    fn response(&mut self, deadline: Instant) -> Result<zeroize::Zeroizing<Vec<u8>>, ProcessError> {
        let mut pending = zeroize::Zeroizing::new(Vec::new());
        loop {
            if Instant::now() >= deadline {
                return Err(ProcessError::CleanupUnknown);
            }
            self.roots
                .as_ref()
                .ok_or(ProcessError::CleanupUnknown)?
                .revalidate()
                .map_err(|_| ProcessError::CleanupUnknown)?;
            let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
            if let Some(bytes) = job.consume(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(25)),
            )? {
                pending.extend_from_slice(&bytes.0);
            }
            if pending.len() > MAX_FRAME + 4 {
                return Err(ProcessError::CleanupUnknown);
            }
            if pending.len() >= 4 {
                let n = u32::from_le_bytes(
                    pending[..4]
                        .try_into()
                        .map_err(|_| ProcessError::CleanupUnknown)?,
                ) as usize;
                if n == 0 || n > MAX_FRAME || pending.len() > n + 4 {
                    return Err(ProcessError::CleanupUnknown);
                }
                if pending.len() == n + 4 {
                    return Ok(zeroize::Zeroizing::new(pending[4..].to_vec()));
                }
            }
            if job.eof || job.failed {
                return Err(ProcessError::CleanupUnknown);
            }
        }
    }
    fn finish(&mut self, deadline: Instant) -> Result<CleanupReceipt, ProcessError> {
        let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        loop {
            if Instant::now() >= deadline {
                return Err(ProcessError::CleanupUnknown);
            }
            if !job.eof
                && job
                    .consume(
                        deadline
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(25)),
                    )?
                    .is_some()
            {
                return Err(ProcessError::CleanupUnknown);
            }
            let exit = job.try_wait().map_err(|_| ProcessError::CleanupUnknown)?;
            if job.eof
                && exit.is_some()
                && job.helper_stderr.as_ref().is_none_or(|t| t.is_finished())
            {
                let clean = job
                    .helper_stderr
                    .take()
                    .is_none_or(|t| t.join().unwrap_or(false));
                let receipt = job
                    .fenced_cleanup_receipt(exit.and_then(|e| e.code()), clean)
                    .ok_or(ProcessError::CleanupUnknown)?;
                if receipt.root_exit != Some(0)
                    || receipt.helper_exit != 0
                    || receipt.active_processes != 0
                    || receipt.reason != "rootExit"
                    || job.root_pid != Some(self.root.0)
                    || job
                        .identity_writer_unjoined
                        .load(std::sync::atomic::Ordering::Acquire)
                {
                    return Err(ProcessError::CleanupUnknown);
                }
                self.roots
                    .as_ref()
                    .ok_or(ProcessError::CleanupUnknown)?
                    .revalidate()
                    .map_err(|_| ProcessError::CleanupUnknown)?;
                self.closed = true;
                return Ok(receipt);
            }
            if job.eof {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    fn stop(&mut self) {
        if self.closed {
            return;
        }
        if let Some(job) = self.job.as_mut() {
            drop(job.input.take());
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                let _ = job.consume(Duration::from_millis(10));
                if job.eof && job.try_wait().ok().flatten().is_some() {
                    break;
                }
            }
        }
    }
}
impl Drop for RehomeOwner {
    fn drop(&mut self) {
        if !self.closed {
            if let Some(v) = self.job.take() {
                std::mem::forget(v);
            }
            if let Some(v) = self.roots.take() {
                std::mem::forget(v);
            }
            if let Some(v) = self.package.take() {
                std::mem::forget(v);
            }
        }
    }
}
