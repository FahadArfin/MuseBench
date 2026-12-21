//! Shared Electron Work Studio journal. The durable pre-dispatch state is
//! deliberately uncertain. Reading a job never starts or resumes paid work.
use super::*;
use WorkSaveError::{Compatibility, Rejected, Unknown};
use serde_json::{Value, json, value::RawValue};

const FILE: &str = "work/studio/provider-jobs.json";
const LIMIT: usize = 20 * 1024 * 1024;
const PROVIDER: &str = "muse-transcribe";
const ACTION: &str = "audio.transcribe";
const IMAGE_PROVIDER: &str = "muse-image";
const IMAGE_MODEL: &str = "muse-image-1.0";
const IMAGE_OUTPUT_LIMIT: usize = 36 * 1024 * 1024;
type Checked<T> = Result<T, WorkSaveError>;

#[derive(Clone, Copy)]
pub(super) enum MediaJobFailure {
    NotSent,
    Rejected,
    Uncertain,
    RemoteCompleted,
}

impl MediaJobFailure {
    pub(super) fn transport(code: &str) -> Self {
        match code {
            "REQUEST_NOT_SENT" | "AUTH_UNAVAILABLE" | "INVALID_REQUEST" | "INVALID_REFERENCE" => Self::NotSent,
            "AUTH_REJECTED" | "RATE_LIMIT" | "PROMPT_REJECTED" | "REFERENCE_REJECTED" => Self::Rejected,
            "REMOTE_COMPLETED" => Self::RemoteCompleted,
            _ => Self::Uncertain,
        }
    }

    fn record(self, row: &mut Value) {
        match self {
            Self::NotSent | Self::Rejected => {
                row["status"] = "failed".into();
                row["remoteOutcome"] = "rejected".into();
                row["errorCode"] = (if matches!(self, Self::NotSent) { "REQUEST_NOT_SENT" }
                    else { "PROVIDER_FAILED" }).into();
            }
            Self::Uncertain => row["errorCode"] = "RECONCILIATION_REQUIRED".into(),
            Self::RemoteCompleted => {
                row["remoteOutcome"] = "completed".into();
                row["errorCode"] = "LOCAL_RESULT_UNCONFIRMED".into();
            }
        }
    }
}

// Keep other providers' records byte-for-byte, including request key order.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    jobs: Vec<Box<RawValue>>,
}

pub(super) struct Pending {
    owner: Arc<OrdinaryProfile>,
    id: String,
    row_digest: [u8; 32],
}
impl Pending {
    pub(super) fn id(&self) -> &str {
        &self.id
    }
}

pub(super) struct ImageJobResult {
    pub(super) job_id: String,
    pub(super) request_id: String,
    pub(super) asset: Value,
}

enum ImageResultSelector<'a> {
    Latest,
    Job { id: &'a str, request: &'a str },
    Asset(&'a Value),
}

fn text(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 256 && !s.bytes().any(|b| b < 32)
}
fn managed(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn segment(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.len() == 3)
        && v["text"].as_str().is_some_and(|t| {
            !t.trim().is_empty() && t.encode_utf16().count() <= 4000 && !t.bytes().any(|c| c < 32)
        })
        && matches!((v["start"].as_f64(), v["end"].as_f64()),
            (Some(a), Some(b)) if a >= 0.0 && a < b && b <= 600.0)
}
fn transcript_job(row: &Value) -> bool {
    row["providerId"] == PROVIDER && row["action"] == ACTION
}
fn image_aspect(size: &str) -> Option<&'static str> {
    match size {
        "1024x1024" => Some("1:1"),
        "1536x1024" => Some("3:2"),
        "1024x1536" => Some("2:3"),
        "1792x1024" => Some("7:4"),
        "1024x1792" => Some("4:7"),
        _ => None,
    }
}

fn image_prompt(prompt: &str) -> bool {
    !prompt.trim().is_empty() && prompt.encode_utf16().count() <= 4000
}

fn image_job(row: &Value) -> bool {
    row["providerId"] == IMAGE_PROVIDER
        && matches!(row["action"].as_str(), Some("image.generate" | "image.edit"))
}

fn settled_image_job(row: &Value) -> bool {
    matches!(
        (row["status"].as_str(), row["remoteOutcome"].as_str()),
        (Some("completed"), Some("completed"))
            | (Some("failed"), Some("rejected"))
            | (Some("cancelled"), Some("cancelled"))
    )
}

fn image_asset(asset: &Value) -> bool {
    let Some(hash) = asset["hash"].as_str().filter(|s| s.len() == 64 &&
        s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))) else { return false; };
    let Some(storage) = asset["storageRef"].as_str() else { return false; };
    let prefix = format!("originals/{hash}.");
    let extension = storage.strip_prefix(&prefix);
    asset["id"].as_str().is_some_and(managed)
        && asset["name"].as_str().is_some_and(text)
        && matches!((asset["mediaType"].as_str(), extension),
            (Some("image/png"), Some("png"))
                | (Some("image/jpeg"), Some("jpg" | "jpeg"))
                | (Some("image/webp"), Some("webp")))
        && asset["bytes"].as_u64().is_some_and(|n| n > 0 && n <= IMAGE_OUTPUT_LIMIT as u64)
        && ["width", "height"].iter().all(|k| asset[*k].as_u64().is_some_and(|n| (1..=16384).contains(&n)))
}

fn image_origin(row: &Value, remote: &str) -> Value {
    json!({"type":"generated","providerId":IMAGE_PROVIDER,"model":IMAGE_MODEL,
        "requestId":remote,"prompt":row["request"]["prompt"],
        "referenceAssetIds":row["request"]["referenceAssetIds"],"settings":row["request"]["settings"],
        "sourceItemId":row["itemId"],"sourceRevision":row["revision"]})
}

fn canonical_image_asset(asset: &Value) -> Value {
    let mut result = json!({});
    for k in ["id", "hash", "name", "mediaType", "bytes", "storageRef", "width", "height"] {
        result[k] = asset[k].clone();
    }
    result
}

/// Bounded, display-only status for a saved image request. This value exposes
/// no provider identifier, prompt, path, asset ID or dispatch capability.
#[derive(Clone, PartialEq, Eq)]
pub struct WorkImageJobSummary {
    pub status: String,
    pub remote_outcome: String,
    pub source_revision: u64,
    pub updated_at: String,
    pub aspect: String,
    pub reference_count: usize,
    /// Journal dimensions only; this does not establish local asset availability.
    pub dimensions: Vec<(u32, u32)>,
    pub not_sent: bool,
    row_digest: [u8; 32],
    pub(super) job_id: String,
    pub(super) request_id: String,
}

impl std::fmt::Debug for WorkImageJobSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkImageJobSummary")
            .field("status", &self.status)
            .field("remote_outcome", &self.remote_outcome)
            .field("source_revision", &self.source_revision)
            .field("updated_at", &self.updated_at)
            .field("aspect", &self.aspect)
            .field("reference_count", &self.reference_count)
            .field("dimensions", &self.dimensions)
            .field("not_sent", &self.not_sent)
            .finish_non_exhaustive()
    }
}

fn append_image_summary(summaries: &mut Vec<WorkImageJobSummary>, summary: WorkImageJobSummary, unresolved: bool) {
    if summaries.len() < 20 {
        summaries.push(summary);
    } else if unresolved && summaries.iter().all(|job| matches!(
        (job.status.as_str(), job.remote_outcome.as_str()),
        ("completed", "completed") | ("failed", "rejected") | ("cancelled", "cancelled")
    )) {
        // Keep an older unresolved job visible even when newer jobs filled the page.
        summaries[19] = summary;
    }
}

#[cfg(test)]
#[test]
fn image_summary_exposes_older_unresolved_within_bounded_page() {
    let make = |status:&str,remote:&str| WorkImageJobSummary {
        status:status.into(), remote_outcome:remote.into(), source_revision:0,
        updated_at:"date".into(), aspect:"1:1".into(), reference_count:0, dimensions:vec![], not_sent:false, row_digest:[0; 32], job_id:String::new(), request_id:String::new(),
    };
    let mut private = make("completed", "completed");
    private.job_id = "private-job-selector".into();
    private.request_id = "private-request-selector".into();
    let diagnostic = format!("{:?}", private);
    assert!(!diagnostic.contains("private-job-selector"));
    assert!(!diagnostic.contains("private-request-selector"));
    let mut rows=Vec::new();
    for _ in 0..20 { append_image_summary(&mut rows,make("completed","completed"),false); }
    append_image_summary(&mut rows,make("interrupted","unknown"),true);
    assert_eq!(rows.len(),20);
    assert_eq!(rows[19].remote_outcome,"unknown");
    append_image_summary(&mut rows,make("interrupted","completed"),true);
    assert_eq!(rows[19].remote_outcome,"unknown");
}

fn image_job_date(value: &Value) -> String {
    let Some(date) = value.as_str() else { return "Date unavailable".into(); };
    let valid = date.len() == 24 && date.bytes().enumerate().all(|(index, byte)| {
        match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            19 => byte == b'.',
            23 => byte == b'Z',
            _ => byte.is_ascii_digit(),
        }
    });
    if valid { date.to_owned() } else { "Date unavailable".into() }
}
fn validate_image_job(row: &Value) -> Checked<()> {
    let req = &row["request"];
    let settings = &req["settings"];
    let count = settings["count"].as_u64().filter(|n| (1..=10).contains(n)).ok_or(Compatibility)?;
    // Original Electron jobs may have requested several outputs. Keep those
    // rows compatible; the native admission below always requests one.
    if !req["prompt"].as_str().is_some_and(image_prompt)
        || !settings["size"].as_str().is_some_and(|size| image_aspect(size).is_some())
        || !matches!(settings["aspect"].as_str(), Some("1:1" | "3:2" | "2:3" | "7:4" | "4:7"))
        || !settings.as_object().is_some_and(|v| v.len() == 3)
        || !req["referenceAssetIds"].as_array().is_some_and(|refs|
            refs.len() == usize::from(row["action"] == "image.edit")
            && refs.iter().all(|asset| asset.as_str().is_some_and(managed)))
    {
        return Err(Compatibility);
    }
    let assets = row["assets"].as_array().ok_or(Compatibility)?;
    if row["status"] == "completed" {
        if row["remoteOutcome"] != "completed" || assets.is_empty() || assets.len() as u64 > count
            || !row["remoteJobId"].as_str().is_some_and(text)
            || !assets.iter().all(image_asset)
        {
            return Err(Compatibility);
        }
    } else if !assets.is_empty() {
        return Err(Compatibility);
    }
    Ok(())
}
fn validate_job(row: &Value) -> Checked<()> {
    let req = &row["request"];
    if !row["id"].as_str().is_some_and(work_item_uuid)
        || !row["revision"]
            .as_u64()
            .is_some_and(|n| n <= 9_007_199_254_740_991)
        || !["itemId", "providerId", "connectionId", "clientRequestId"]
            .iter()
            .all(|k| row[*k].as_str().is_some_and(text))
        || ![
            "itemId",
            "revision",
            "providerId",
            "connectionId",
            "action",
            "clientRequestId",
        ]
        .iter()
        .all(|k| req[*k] == row[*k])
        || req["userAuthorized"] != true
        || !matches!(
            row["action"].as_str(),
            Some(
                "image.generate"
                    | "image.edit"
                    | "image.remove-background"
                    | "image.outpaint"
                    | "audio.voice"
                    | "audio.transcribe"
                    | "video.generate"
            )
        )
        || !row["assets"].is_array()
        || !matches!(
            row["status"].as_str(),
            Some("running" | "cancelling" | "completed" | "failed" | "cancelled" | "interrupted")
        )
    {
        return Err(Compatibility);
    }
    if transcript_job(row) {
        if req["prompt"] != ""
            || req["settings"] != json!({"count":1})
            || !req["referenceAssetIds"]
                .as_array()
                .is_some_and(|a| a.len() == 1 && a[0].as_str().is_some_and(managed))
            || !row["assets"].as_array().is_some_and(Vec::is_empty)
            || (row["status"] == "completed"
                && (row["remoteOutcome"] != "completed"
                    || !row["transcript"]
                        .as_array()
                        .is_some_and(|a| a.len() <= 10_000 && a.iter().all(segment))))
        {
            return Err(Compatibility);
        }
    }
    if image_job(row) { validate_image_job(row)?; }
    Ok(())
}
impl Journal {
    fn decode(bytes: &[u8]) -> Checked<Self> {
        // Derived structs otherwise also accept positional arrays.
        if !bytes.trim_ascii_start().starts_with(b"{") {
            return Err(Compatibility);
        }
        let journal: Self = serde_json::from_slice(bytes).map_err(|_| Compatibility)?;
        if journal.version != 1 || journal.jobs.len() > 5000 {
            return Err(Compatibility);
        }
        let mut ids = BTreeSet::new();
        let mut requests = BTreeSet::new();
        for raw in &journal.jobs {
            let row: Value = serde_json::from_str(raw.get()).map_err(|_| Compatibility)?;
            validate_job(&row)?;
            let key = |k: &str| row[k].as_str().unwrap_or_default().to_owned();
            if !ids.insert(key("id")) || !requests.insert((key("itemId"), key("clientRequestId"))) {
                return Err(Compatibility);
            }
        }
        Ok(journal)
    }
    // Each pending capability binds the exact row created before dispatch.
    // Other jobs may be appended or completed while this request is in flight.
    // The full current journal is still retained for compare-and-publish.
    fn pending_row(&mut self, expected_digest: [u8;32]) -> Checked<&mut Box<RawValue>> {
        let raw = self.jobs.iter_mut().find(|raw|
            <[u8;32]>::from(Sha256::digest(raw.get().as_bytes())) == expected_digest)
            .ok_or(Unknown)?;
        Ok(raw)
    }

    fn rows(&self) -> impl Iterator<Item = Checked<Value>> + '_ {
        self.jobs
            .iter()
            .map(|raw| serde_json::from_str(raw.get()).map_err(|_| Compatibility))
    }
}

impl OrdinaryWorkLibrary {
    fn provider_journal(&self) -> Checked<(Option<HeldBytes>, Journal)> {
        self.roots.revalidate()?;
        match self.file(FILE, LIMIT) {
            Ok(f) => {
                let journal = Journal::decode(&f.bytes)?;
                Ok((Some(f), journal))
            }
            Err(ProfileError::MissingEntry) => Ok((
                None,
                Journal {
                    version: 1,
                    jobs: vec![],
                },
            )),
            Err(e) => Err(e.into()),
        }
    }

    fn publish_provider_journal(
        &self,
        old: Option<HeldBytes>,
        journal: Journal,
    ) -> Checked<()> {
        use super::super::work_publication::CatalogSlot;
        if self.write_unknown {
            return Err(Rejected);
        }
        let bytes = serde_json::to_vec(&journal).map_err(|_| Compatibility)?;
        if bytes.len() > LIMIT {
            return Err(Compatibility);
        }
        let mut lease = self
            .roots
            .acquire_work_destinations(&save::random_uuid()?, true, false)?;
        let dirs = media::open_or_create_chain(&lease.held[0], &["studio"])?;
        let result = media::publish_reviewed_catalog(
            &mut lease,
            &dirs,
            old,
            &bytes,
            &|| self.roots.revalidate().is_ok(),
            CatalogSlot::ProviderJobs,
        );
        match result {
            Ok(_verified) => {
                lease.confirm_verified_publication().map_err(|_| Unknown)?;
                Ok(())
            }
            Err(_) if lease.dispatched => {
                lease.fence_unknown();
                Err(Unknown)
            }
            Err(e) => Err(e),
        }
    }

    pub(super) fn transcription_jobs(&self, item: &str) -> Checked<Vec<Value>> {
        if !work_item_uuid(item) {
            return Err(Rejected);
        }
        let (_held, journal) = self.provider_journal()?;
        let mut out = vec![];
        for row in journal.rows() {
            let mut row = row?;
            if row["itemId"] != item || !transcript_job(&row) {
                continue;
            }
            if matches!(
                row["status"].as_str(),
                Some("running" | "cancelling" | "interrupted")
            ) {
                row["status"] = "interrupted".into();
                row["errorCode"] = "RECONCILIATION_REQUIRED".into();
            }
            out.push(row);
        }
        Ok(out)
    }

    // Caller owns the explicit approval and verified WAV handles. Only a newly
    // persisted request gets a dispatch capability, never an existing receipt.
    pub(super) fn begin_transcription(
        &self,
        item: &str,
        revision: u64,
        asset: &str,
        connection: &str,
        client_request_id: &str,
    ) -> Checked<Pending> {
        if !work_item_uuid(item)
            || !managed(asset)
            || !text(connection)
            || !text(client_request_id)
            || !self
                .viewed
                .as_ref()
                .is_some_and(|v| v.id == item && v.revision == revision)
        {
            return Err(Rejected);
        }
        let (old, mut journal) = self.provider_journal()?;
        // Leave room for a full 4 MiB response, normalized numeric timestamps
        // on up to 10,000 turns, and the job envelope before any charge.
        if journal.jobs.len() >= 5000
            || old
                .as_ref()
                .is_some_and(|f| f.bytes.len() > LIMIT - 5 * 1024 * 1024)
        {
            return Err(Rejected);
        }
        let id = save::random_uuid()?;
        for row in journal.rows() {
            let row = row?;
            if row["id"] == id {
                return Err(Rejected);
            }
            if row["itemId"] != item {
                continue;
            }
            if row["clientRequestId"] == client_request_id
                || (transcript_job(&row)
                    && row["request"]["referenceAssetIds"][0] == asset
                    && !matches!(
                        (row["status"].as_str(), row["remoteOutcome"].as_str()),
                        (Some("completed"), Some("completed"))
                            | (Some("failed"), Some("rejected"))
                            | (Some("cancelled"), Some("cancelled"))
                    ))
            {
                return Err(Rejected);
            }
        }
        let stamp = save::utc();
        let request = json!({"itemId":item,"revision":revision,"providerId":PROVIDER,
            "connectionId":connection,"action":ACTION,"clientRequestId":client_request_id,
            "prompt":"","referenceAssetIds":[asset],"settings":{"count":1},"userAuthorized":true});
        let row = json!({"id":id,"itemId":item,"revision":revision,"providerId":PROVIDER,
            "connectionId":connection,"action":ACTION,"clientRequestId":client_request_id,
            "request":request,"status":"interrupted","remoteOutcome":"unknown","assets":[],
            "createdAt":stamp,"updatedAt":stamp});
        validate_job(&row)?;
        let raw = serde_json::value::to_raw_value(&row).map_err(|_| Compatibility)?;
        let row_digest = Sha256::digest(raw.get().as_bytes()).into();
        journal.jobs.push(raw);
        self.publish_provider_journal(old, journal)?;
        Ok(Pending {
            owner: self.roots.profile.clone(),
            id,
            row_digest,
        })
    }

    /// Predispatch failures and definite rejections settle.
    /// A changed pending row or failed final publication remains blocked.
    pub(super) fn finish_transcription(
        &self,
        pending: Pending,
        result: Result<(String, Vec<Value>), MediaJobFailure>,
    ) -> Checked<()> {
        if !Arc::ptr_eq(&pending.owner, &self.roots.profile) {
            return Err(Rejected);
        }
        let (old, mut journal) = self.provider_journal()?;
        let held = old.ok_or(Unknown)?;
        let raw = journal.pending_row(pending.row_digest)?;
        let mut row: Value = serde_json::from_str(raw.get()).map_err(|_| Compatibility)?;
        if row["id"] != pending.id
            || !transcript_job(&row)
            || row["status"] != "interrupted"
            || row["remoteOutcome"] != "unknown"
        {
            return Err(Unknown);
        }
        match result {
            Ok((remote, segments)) => {
                if !text(&remote) {
                    return Err(Unknown);
                }
                row["status"] = "completed".into();
                row["remoteOutcome"] = "completed".into();
                row["progress"] = 1.into();
                row["remoteJobId"] = remote.into();
                row["transcript"] = Value::Array(segments);
            }
            Err(failure) => failure.record(&mut row),
        }
        row["updatedAt"] = save::utc().into();
        validate_job(&row)?;
        *raw = serde_json::value::to_raw_value(&row).map_err(|_| Compatibility)?;
        self.publish_provider_journal(Some(held), journal)
            .map_err(|_| Unknown)?;
        Ok(())
    }
}

impl OrdinaryWorkLibrary {
    // Retain the item-owned catalog and encoded image handles while verifying
    // the exact output. A journal row alone cannot authorize a file path.
    fn checked_image_asset(
        &self, item: &str, asset: &Value, generated: bool,
    ) -> Checked<(HeldBytes, HeldBytes)> {
        if !work_item_uuid(item) || !image_asset(asset) || asset["mediaType"] != "image/png" {
            return Err(Rejected);
        }
        let (catalog, index) = self.asset_index(item)?;
        let catalog = catalog.ok_or(Rejected)?;
        let id = asset["id"].as_str().ok_or(Rejected)?;
        let mut live = index["assets"].as_array().ok_or(Compatibility)?
            .iter().filter(|record| record["id"] == id && record["deletedAt"].is_null());
        let record = live.next().ok_or(Rejected)?;
        if live.next().is_some() || generated && record["origin"] != "generated"
            || !["id","hash","mediaType","bytes","storageRef","width","height"]
                .iter().all(|key| record[*key] == asset[*key])
        {
            return Err(Rejected);
        }
        let storage = asset["storageRef"].as_str().ok_or(Rejected)?;
        let image = self.file(&format!("work/studio/assets/{item}/assets/{storage}"), IMAGE_OUTPUT_LIMIT)?;
        if asset["bytes"].as_u64() != Some(image.bytes.len() as u64)
            || asset["hash"] != format!("{:x}", Sha256::digest(&image.bytes))
            || !image.bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            || image.bytes.get(12..16) != Some(b"IHDR")
            || image.bytes.get(16..20).and_then(|bytes| <[u8;4]>::try_from(bytes).ok())
                .map(u32::from_be_bytes).map(u64::from) != asset["width"].as_u64()
            || image.bytes.get(20..24).and_then(|bytes| <[u8;4]>::try_from(bytes).ok())
                .map(u32::from_be_bytes).map(u64::from) != asset["height"].as_u64()
        {
            return Err(Rejected);
        }
        Ok((catalog, image))
    }

    pub(super) fn verify_image_prompt_reference(
        &self, item: &str, id: &str, hash: &str,
    ) -> Checked<(HeldBytes,HeldBytes)> {
        let (_catalog,index) = self.asset_index(item)?;
        let mut rows = index["assets"].as_array().ok_or(Compatibility)?
            .iter().filter(|asset| asset["id"] == id && asset["deletedAt"].is_null());
        let asset = rows.next().ok_or(Rejected)?;
        if rows.next().is_some() || asset["hash"] != hash
            || asset["bytes"].as_u64().is_none_or(|n| n > 20 * 1024 * 1024) {
            return Err(Rejected);
        }
        self.checked_image_asset(item,asset,false)
    }

    /// A fresh explicit review may admit a single image start. An unresolved
    /// image request for the same item blocks new charges, even on another
    /// revision, action, connection or client-request ID.
    pub(super) fn begin_image_job(
        &self,
        item: &str,
        revision: u64,
        reference: Option<&str>,
        connection: &str,
        client_request_id: &str,
        prompt: &str,
        size: &str,
    ) -> Checked<Pending> {
        let aspect = image_aspect(size).ok_or(Rejected)?;
        if !work_item_uuid(item)
            || reference.is_some_and(|id| !managed(id))
            || !text(connection) || !text(client_request_id)
            || !image_prompt(prompt)
            || !self.viewed.as_ref().is_some_and(|v| v.id == item && v.revision == revision)
        {
            return Err(Rejected);
        }
        let (old, mut journal) = self.provider_journal()?;
        // Native image jobs store metadata, not encoded image bytes. Reserve
        // bounded space for the completion envelope before dispatch.
        if journal.jobs.len() >= 5000
            || old.as_ref().is_some_and(|f| f.bytes.len() > LIMIT - 128 * 1024)
        {
            return Err(Rejected);
        }
        let reference_guard = if let Some(reference) = reference {
            let (_catalog, index) = self.asset_index(item)?;
            let mut rows = index["assets"].as_array().ok_or(Compatibility)?
                .iter().filter(|asset| asset["id"] == reference && asset["deletedAt"].is_null());
            let asset = rows.next().ok_or(Rejected)?;
            if rows.next().is_some() || asset["bytes"].as_u64().is_none_or(|n| n > 20 * 1024 * 1024) {
                return Err(Rejected);
            }
            // Reuse the already-held immutable index read to verify the
            // selected managed reference. No external path is accepted.
            Some(self.checked_image_asset(item, asset, false)?)
        } else { None };
        let id = save::random_uuid()?;
        for row in journal.rows() {
            let row = row?;
            if row["id"] == id || row["itemId"] == item &&
                (row["clientRequestId"] == client_request_id
                    || image_job(&row) && !settled_image_job(&row))
            {
                return Err(Rejected);
            }
        }
        let action = if reference.is_some() { "image.edit" } else { "image.generate" };
        let references: Vec<&str> = reference.into_iter().collect();
        let stamp = save::utc();
        let request = json!({"itemId":item,"revision":revision,"providerId":IMAGE_PROVIDER,
            "connectionId":connection,"action":action,"clientRequestId":client_request_id,
            "prompt":prompt,"referenceAssetIds":references,
            "settings":{"size":size,"aspect":aspect,"count":1},"userAuthorized":true});
        let row = json!({"id":id,"itemId":item,"revision":revision,"providerId":IMAGE_PROVIDER,
            "connectionId":connection,"action":action,"clientRequestId":client_request_id,
            "request":request,"status":"interrupted","remoteOutcome":"unknown","assets":[],
            "createdAt":stamp,"updatedAt":stamp});
        validate_job(&row)?;
        let raw = serde_json::value::to_raw_value(&row).map_err(|_| Compatibility)?;
        let row_digest = Sha256::digest(raw.get().as_bytes()).into();
        journal.jobs.push(raw);
        self.publish_provider_journal(old, journal)?;
        drop(reference_guard);
        Ok(Pending { owner: self.roots.profile.clone(), id, row_digest })
    }

    /// Ok contains the provider receipt and a verified managed asset record.
    /// A definite rejection can settle the durable job. An unconfirmed
    /// outcome stays blocked and can never produce another dispatch token.
    pub(super) fn finish_image_job(
        &self, pending: Pending, outcome: Result<(String, Value), MediaJobFailure>,
    ) -> Checked<Pending> {
        if !Arc::ptr_eq(&pending.owner, &self.roots.profile) { return Err(Rejected); }
        let (old, mut journal) = self.provider_journal()?;
        let held = old.ok_or(Unknown)?;
        let raw = journal.pending_row(pending.row_digest)?;
        let mut row: Value = serde_json::from_str(raw.get()).map_err(|_| Compatibility)?;
        if row["id"] != pending.id || !image_job(&row)
            || row["request"]["settings"]["count"] != 1
            || row["status"] != "interrupted"
            || !(row["remoteOutcome"] == "unknown" || (outcome.is_ok()
                && row["remoteOutcome"] == "completed" && row["errorCode"] == "LOCAL_RESULT_UNCONFIRMED"))
        {
            return Err(Unknown);
        }
        let mut output_guard = None;
        match outcome {
            Ok((remote, asset)) => {
                if !text(&remote) { return Err(Unknown); }
                let item = row["itemId"].as_str().ok_or(Unknown)?;
                output_guard = Some(self.checked_image_asset(item, &asset, true).map_err(|_| Unknown)?);
                let mut record = canonical_image_asset(&asset);
                record["origin"] = image_origin(&row, &remote);
                row.as_object_mut().ok_or(Unknown)?.remove("errorCode");
                row["status"] = "completed".into();
                row["remoteOutcome"] = "completed".into();
                row["progress"] = 1.into();
                row["remoteJobId"] = remote.into();
                row["assets"] = json!([record]);
            }
            Err(failure) => failure.record(&mut row),
        }
        row["updatedAt"] = save::utc().into();
        validate_job(&row).map_err(|_| Unknown)?;
        *raw = serde_json::value::to_raw_value(&row).map_err(|_| Unknown)?;
        let row_digest = Sha256::digest(raw.get().as_bytes()).into();
        self.publish_provider_journal(Some(held), journal).map_err(|_| Unknown)?;
        drop(output_guard);
        Ok(Pending { row_digest, ..pending })
    }

    pub(super) fn verify_image_publication(&self, pending: &Pending, local: bool) -> Checked<()> {
        if !Arc::ptr_eq(&pending.owner, &self.roots.profile) { return Err(Rejected); }
        let (_, mut journal) = self.provider_journal()?;
        let raw = journal.pending_row(pending.row_digest)?;
        let row: Value = serde_json::from_str(raw.get()).map_err(|_| Compatibility)?;
        let expected_outcome = if local {
            row["remoteOutcome"] == "completed" && row["errorCode"] == "LOCAL_RESULT_UNCONFIRMED"
        } else {
            row["remoteOutcome"] == "unknown"
        };
        if row["id"] != pending.id || !image_job(&row) || row["status"] != "interrupted"
            || row["request"]["settings"]["count"] != 1 || !expected_outcome
        { return Err(Rejected); }
        self.roots.revalidate()?;
        Ok(())
    }

    pub(super) fn verify_local_image_recovery(&self, pending: &Pending) -> Checked<()> {
        self.verify_image_publication(pending, true)
    }

    /// Recover text and size only, with no dispatch token or billing authority.
    /// Never silently reuse a reference whose bytes may have changed since submission.
    pub fn rejected_image_draft(&self, item: &str, revision: u64, selected: &WorkImageJobSummary)
        -> Checked<(String, String, bool)> {
        let _head = self.current_revision(item, revision)?;
        let (_held, journal) = self.provider_journal()?;
        let mut draft = None;
        for raw in journal.jobs.iter().rev() {
            let row: Value = serde_json::from_str(raw.get()).map_err(|_| Compatibility)?;
            if row["itemId"] != item || !image_job(&row) { continue; }
            if !settled_image_job(&row) { return Err(Unknown); }
            if draft.is_some() || row["revision"] != revision { continue; }
            if selected.source_revision != revision
                || selected.row_digest != <[u8; 32]>::from(Sha256::digest(raw.get().as_bytes()))
                || row["id"] != selected.job_id || row["clientRequestId"] != selected.request_id
                || row["status"] != "failed" || row["remoteOutcome"] != "rejected"
                || row["request"]["settings"]["count"] != 1
            { return Err(Rejected); }
            let request = &row["request"];
            let prompt = request["prompt"].as_str().ok_or(Compatibility)?;
            if super::images::image_prompt_error(prompt).is_some() { return Err(Rejected); }
            let size = request["settings"]["size"].as_str().ok_or(Compatibility)?;
            let references = request["referenceAssetIds"].as_array().ok_or(Compatibility)?;
            draft = Some((prompt.to_owned(), size.to_owned(), !references.is_empty()));
        }
        self.roots.revalidate()?;
        draft.ok_or(Rejected)
    }

    /// Read the latest twenty image requests for the currently held Work item.
    /// Prior source revisions are visible, but the caller must hold this
    /// item's actual current saved revision. Reading never resumes a job.
    pub fn saved_image_jobs(
        &self, item: &str, revision: u64,
    ) -> Checked<Vec<WorkImageJobSummary>> {
        if !work_item_uuid(item) { return Err(Rejected); }
        let _current_revision = self.current_revision(item, revision)?;
        let (_held, journal) = self.provider_journal()?;
        let mut summaries = Vec::new();
        for raw in journal.jobs.iter().rev() {
            let row: Value = serde_json::from_str(raw.get()).map_err(|_| Compatibility)?;
            if row["itemId"] != item || !image_job(&row) { continue; }
            let (status, remote_outcome) = if settled_image_job(&row) {
                match row["status"].as_str() {
                    Some("completed") => ("completed", "completed"),
                    Some("failed") => ("failed", "rejected"),
                    Some("cancelled") => ("cancelled", "cancelled"),
                    _ => return Err(Compatibility),
                }
            } else if row["remoteOutcome"] == "completed" {
                // The remote operation completed, but a verified local result
                // was not settled. This is still an unresolved paid job.
                ("interrupted", "completed")
            } else {
                ("interrupted", "unknown")
            };
            let summary = WorkImageJobSummary {
                row_digest: Sha256::digest(raw.get().as_bytes()).into(),
                status: status.into(),
                remote_outcome: remote_outcome.into(),
                source_revision: row["revision"].as_u64().ok_or(Compatibility)?,
                updated_at: image_job_date(&row["updatedAt"]),
                aspect: row["request"]["settings"]["aspect"].as_str().ok_or(Compatibility)?.to_owned(),
                reference_count: row["request"]["referenceAssetIds"].as_array().ok_or(Compatibility)?.len(),
                // Validation above bounds the asset count and dimensions. These
                // are journal metadata, not a claim that the file is available.
                dimensions: row["assets"].as_array().ok_or(Compatibility)?.iter()
                    .map(|asset| Ok((u32::try_from(asset["width"].as_u64().ok_or(Compatibility)?).map_err(|_| Compatibility)?,
                                     u32::try_from(asset["height"].as_u64().ok_or(Compatibility)?).map_err(|_| Compatibility)?)))
                    .collect::<Checked<Vec<_>>>()?,
                not_sent: row["errorCode"] == "REQUEST_NOT_SENT" && status == "failed",
                job_id: row["id"].as_str().ok_or(Compatibility)?.to_owned(),
                request_id: row["clientRequestId"].as_str().ok_or(Compatibility)?.to_owned(),
            };
            // Journal decode is capped at 5,000 entries; do not stop before
            // discovering an older unresolved item that blocks future sends.
            append_image_summary(&mut summaries, summary, !settled_image_job(&row));
        }
        self.roots.revalidate()?;
        Ok(summaries)
    }
    fn select_image_job_result(
        &self, item: &str, revision: u64, selector: ImageResultSelector<'_>,
    ) -> Checked<Option<ImageJobResult>> {
        if !work_item_uuid(item)
            || !self.viewed.as_ref().is_some_and(|v| v.id == item && v.revision == revision)
        {
            return Err(Rejected);
        }
        let (_held, journal) = self.provider_journal()?;
        let mut selected = None;
        for row in journal.rows() {
            let row = row?;
            if row["itemId"] != item || !image_job(&row) { continue; }
            // An unresolved request anywhere in the same item keeps image
            // admission fenced, even when an older completed result exists.
            if !settled_image_job(&row) { return Err(Unknown); }
            if row["revision"] != revision || row["status"] != "completed" { continue; }
            let matched = match &selector {
                ImageResultSelector::Latest => true,
                ImageResultSelector::Job { id, request } =>
                    row["id"] == *id && row["clientRequestId"] == *request,
                ImageResultSelector::Asset(asset) => row["assets"].as_array()
                    .is_some_and(|assets| assets.len() == 1 && assets.first() == Some(*asset)),
            };
            if matched {
                if selected.is_some() && !matches!(&selector, ImageResultSelector::Latest) {
                    return Err(Compatibility);
                }
                selected = Some(row);
            }
        }
        let Some(row) = selected else { return Ok(None); };
        let assets = row["assets"].as_array().filter(|rows| rows.len() == 1).ok_or(Compatibility)?;
        let asset = &assets[0];
        let remote = row["remoteJobId"].as_str().ok_or(Compatibility)?;
        if asset["origin"] != image_origin(&row, remote) {
            return Err(Compatibility);
        }
        let _checked = self.checked_image_asset(item, asset, true)?;
        Ok(Some(ImageJobResult {
            job_id: row["id"].as_str().ok_or(Compatibility)?.to_owned(),
            request_id: row["clientRequestId"].as_str().ok_or(Compatibility)?.to_owned(),
            asset: asset.clone(),
        }))
    }

    /// Bind a sent result to the exact durable job and request. Recovery alone
    /// chooses the latest completed image for the reviewed item revision.
    pub(super) fn image_job_result(
        &self, item: &str, revision: u64, job: Option<(&str, &str)>,
    ) -> Checked<Option<ImageJobResult>> {
        let selector = match job {
            Some((id, request)) => ImageResultSelector::Job { id, request },
            None => ImageResultSelector::Latest,
        };
        self.select_image_job_result(item, revision, selector)
    }

    /// Revalidate the exact reviewed generated asset during preview and save.
    /// Newer completed jobs must not substitute their assets for this one.
    pub(super) fn reviewed_image_job_asset(
        &self, item: &str, revision: u64, asset: &Value,
    ) -> Checked<bool> {
        Ok(self.select_image_job_result(item, revision, ImageResultSelector::Asset(asset))?.is_some())
    }

    #[cfg(test)]
    pub(super) fn image_job_asset(&self, item: &str, revision: u64) -> Checked<Option<Value>> {
        Ok(self.image_job_result(item, revision, None)?.map(|result| result.asset))
    }
}
#[cfg(test)]
impl OrdinaryWorkLibrary {
    pub(in super::super) fn fixture_rejected_image(&self, item: &str, revision: u64, prompt: &str) {
        let pending = self.begin_image_job(item, revision, None, "fixture-image", &save::random_uuid().unwrap(),
            prompt, "1536x1024").unwrap();
        self.finish_image_job(pending, Err(MediaJobFailure::Rejected)).unwrap();
    }

    pub(in super::super) fn fixture_complete_image_job(
        &self, item: &str, revision: u64, png: Vec<u8>,
    ) -> Checked<Value> {
        let request = save::random_uuid()?;
        let prompt = "Synthetic image journal fixture";
        let job = self.begin_image_job(
            item, revision, None, "fixture-image", &request, prompt, "1024x1024",
        )?;
        // A distinct request cannot bypass predispatch uncertainty.
        assert!(self.begin_image_job(item, revision, None, "fixture-image",
            &save::random_uuid()?, prompt, "1024x1024").is_err());
        assert!(self.image_job_asset(item, revision).is_err());
        let asset = self.store_generated_png(item, revision, png)?;
        // Catalog storage alone cannot certify a completed provider job.
        assert!(self.image_job_asset(item, revision).is_err());
        // Simulate an unrelated writer publishing a valid journal row while
        // the response for this exact request is outstanding.
        let job_id = job.id().to_owned();
        let (old, mut journal) = self.provider_journal()?;
        let mut unrelated = journal.rows().find_map(|row| {
            row.ok().filter(|row| row["id"] == job_id)
        }).ok_or(Rejected)?;
        unrelated["id"] = save::random_uuid()?.into();
        let other_item = save::random_uuid()?;
        let other_request = save::random_uuid()?;
        unrelated["itemId"] = other_item.clone().into();
        unrelated["request"]["itemId"] = other_item.into();
        unrelated["clientRequestId"] = other_request.clone().into();
        unrelated["request"]["clientRequestId"] = other_request.into();
        MediaJobFailure::NotSent.record(&mut unrelated);
        validate_job(&unrelated)?;
        let unrelated_raw = serde_json::value::to_raw_value(&unrelated).map_err(|_| Compatibility)?;
        let unrelated_bytes = unrelated_raw.get().to_owned();
        journal.jobs.push(unrelated_raw);
        self.publish_provider_journal(old, journal)?;

        self.finish_image_job(job, Ok(("fixture-image-result".into(), asset)))?;
        let (_held, journal) = self.provider_journal()?;
        assert_eq!(journal.jobs.last().unwrap().get(), unrelated_bytes);
        drop(_held);
        assert!(self.begin_image_job(item, revision, None, "fixture-image",
            &request, prompt, "1024x1024").is_err());
        let exact = self.image_job_result(item, revision, Some((&job_id, &request)))?.ok_or(Rejected)?;
        assert_eq!(exact.job_id, job_id);
        assert_eq!(exact.request_id, request);
        assert_eq!(self.image_job_asset(item, revision)?.as_ref(), Some(&exact.asset));
        Ok(exact.asset)
    }

    pub(in super::super) fn fixture_interleaved_image_jobs(
        &mut self, first: &WorkSaveReceipt, second: &WorkSaveReceipt, png: Vec<u8>,
    ) -> Checked<Value> {
        let first_item = first.item_id.as_str();
        let second_item = second.item_id.as_str();
        self.open_written(first,"Interleaved first","image")?;
        let first_request = save::random_uuid()?;
        let first_pending = self.begin_image_job(first_item,first.revision,None,"fixture-image",
            &first_request,"First synthetic request","1024x1024")?;
        let first_job = first_pending.id().to_owned();
        self.open_written(second,"Interleaved second","image")?;
        let second_request = save::random_uuid()?;
        let second_pending = self.begin_image_job(second_item,second.revision,None,"fixture-image",
            &second_request,"Second synthetic request","1024x1024")?;
        let second_job = second_pending.id().to_owned();

        // Complete the earlier row while a later request is still pending.
        // The first remote outcome stays unknown and cannot be dispatched again.
        self.finish_image_job(first_pending,Err(MediaJobFailure::Uncertain))?;
        let asset = self.store_generated_png(second_item,second.revision,png)?;
        self.finish_image_job(second_pending,Ok(("fixture-interleaved-result".into(),asset)))?;
        let result = self.image_job_result(second_item,second.revision,
            Some((&second_job,&second_request)))?.ok_or(Rejected)?;
        assert_eq!(result.job_id,second_job);
        assert_eq!(result.request_id,second_request);

        let (_held,journal) = self.provider_journal()?;
        let rows = journal.rows().collect::<Checked<Vec<_>>>()?;
        assert_eq!(rows.len(),2);
        assert_eq!(rows[0]["id"],first_job);
        assert_eq!(rows[0]["clientRequestId"],first_request);
        assert_eq!(rows[0]["status"],"interrupted");
        assert_eq!(rows[0]["remoteOutcome"],"unknown");
        assert_eq!(rows[0]["errorCode"],"RECONCILIATION_REQUIRED");
        assert_eq!(rows[1]["id"],second_job);
        assert_eq!(rows[1]["status"],"completed");
        assert_eq!(rows[1]["assets"][0],result.asset);
        drop(_held);

        self.open_written(first,"Interleaved first","image")?;
        assert!(self.image_job_result(first_item,first.revision,None).is_err());
        assert!(self.begin_image_job(first_item,first.revision,None,"fixture-image",
            &save::random_uuid()?,"Blocked synthetic request","1024x1024").is_err());
        Ok(result.asset)
    }

    pub(in super::super) fn fixture_image_document_assets(
        &self, item: &str, revision: u64,
    ) -> Checked<Vec<Value>> {
        let saved = self.current_revision(item, revision)?;
        let document: Value = serde_json::from_slice(&saved.snapshot.bytes)
            .map_err(|_| Compatibility)?;
        document["assets"].as_array().cloned().ok_or(Compatibility)
    }
}
#[cfg(test)]
mod pending_row_tests {
    use super::*;

    #[test]
    fn exact_pending_row_survives_unrelated_append_and_rejects_replacement() {
        let pending = serde_json::value::to_raw_value(&json!({"id":"pending","status":"interrupted"})).unwrap();
        let digest = Sha256::digest(pending.get().as_bytes()).into();
        let other = serde_json::value::to_raw_value(&json!({"id":"other","status":"completed"})).unwrap();
        let mut journal = Journal { version:1,jobs:vec![pending,other] };
        let selected = journal.pending_row(digest).unwrap();
        assert!(selected.get().contains("pending"));
        *selected = serde_json::value::to_raw_value(&json!({"id":"pending","status":"completed"})).unwrap();
        assert!(journal.pending_row(digest).is_err());
        assert!(journal.jobs[1].get().contains("other"));
    }
}
#[cfg(test)]
impl OrdinaryWorkLibrary {
    pub(in super::super) fn fixture_image_page_with_older_uncertainty(&self, item: &str, revision: u64) {
        let pending = self.begin_image_job(item, revision, None, "fixture-image",
            &save::random_uuid().unwrap(), "Older request", "1024x1024").unwrap();
        // Preserve the exact durable pre-dispatch row as a crash-recovery fixture.
        let original = {
            let (_held, journal) = self.provider_journal().unwrap();
            journal.jobs.last().unwrap().get().to_owned()
        };
        self.finish_image_job(pending, Err(MediaJobFailure::Rejected)).unwrap();
        for _ in 0..21 {
            self.fixture_rejected_image(item, revision, "Newer rejected request");
        }
        let (old, mut journal) = self.provider_journal().unwrap();
        // Simulate interruption of the oldest request after the newer rows were
        // written, without disturbing any other provider or item records.
        let original_value: Value = serde_json::from_str(&original).unwrap();
        let raw = journal.jobs.iter_mut().find(|raw| {
            serde_json::from_str::<Value>(raw.get()).is_ok_and(|row| row["id"] == original_value["id"])
        }).unwrap();
        *raw = serde_json::value::to_raw_value(&original_value).unwrap();
        self.publish_provider_journal(old, journal).unwrap();
        assert!(self.begin_image_job(item, revision, None, "fixture-image",
            &save::random_uuid().unwrap(), "Blocked retry", "1024x1024").is_err());
    }
}

#[cfg(test)]
impl OrdinaryWorkLibrary {
    pub(in super::super) fn fixture_image_transport_failure(
        &self, item: &str, revision: u64, code: &str, settled: bool,
    ) {
        let request = save::random_uuid().unwrap();
        let pending = self.begin_image_job(item, revision, None, "fixture-image",
            &request, "Offline transport classification", "1024x1024").unwrap();
        let before = self.saved_image_jobs(item, revision).unwrap();
        assert_eq!((before[0].status.as_str(), before[0].remote_outcome.as_str()),
            ("interrupted", "unknown"));
        assert!(self.begin_image_job(item, revision, None, "fixture-image",
            &save::random_uuid().unwrap(), "Must remain fenced", "1024x1024").is_err());
        self.finish_image_job(pending, Err(MediaJobFailure::transport(code))).unwrap();
        let after = self.saved_image_jobs(item, revision).unwrap();
        assert_eq!(after[0].request_id, request);
        assert_eq!(settled_image_job_from_summary(&after[0]), settled);
        if settled {
            let next = self.begin_image_job(item, revision, None, "fixture-image",
                &save::random_uuid().unwrap(), "Explicit new review", "1024x1024").unwrap();
            self.finish_image_job(next, Err(MediaJobFailure::NotSent)).unwrap();
        } else {
            assert!(self.begin_image_job(item, revision, None, "fixture-image",
                &save::random_uuid().unwrap(), "Must remain fenced", "1024x1024").is_err());
            assert!(self.image_job_result(item, revision, None).is_err());
        }
    }
}

#[cfg(test)]
fn settled_image_job_from_summary(job: &WorkImageJobSummary) -> bool {
    matches!((job.status.as_str(), job.remote_outcome.as_str()),
        ("completed", "completed") | ("failed", "rejected") | ("cancelled", "cancelled"))
}
