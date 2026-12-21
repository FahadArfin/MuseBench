use super::*;
use super::transcription_journal::MediaJobFailure;
use super::super::work_transcription_http as api;
use WorkSaveError::Rejected;
use serde_json::Value;
use std::time::{Duration, Instant};

const STALE: &str = "The saved image, selection or billing connection changed. Review the request again.";
const UNKNOWN: &str = "The image job may have been charged. Check the saved jobs before considering another request. No retry was sent.";

enum ImageInputError {
    SavedRevision,
    UnsupportedItem,
    ReferenceUnavailable,
    ReferenceTooLarge,
    ReferenceFormat,
    PublicationUnknown,
}

impl ImageInputError {
    fn message(&self) -> &'static str {
        match self {
            Self::SavedRevision => "The saved item or revision is unavailable or changed. Reopen it and review the request again.",
            Self::UnsupportedItem => "Choose a saved image or design for this request.",
            Self::ReferenceUnavailable => "The reviewed reference is unavailable or changed. Reopen the asset list and select it again.",
            Self::ReferenceTooLarge => "The reference exceeds 20 MiB. Choose a smaller PNG.",
            Self::ReferenceFormat => "The reference is not a PNG. Choose a reviewed PNG.",
            Self::PublicationUnknown => "A previous local write has an uncertain outcome. Reopen the library and check its saved state before continuing.",
        }
    }
}

fn validate_reference_bytes(bytes: &[u8]) -> Result<(), ImageInputError> {
    if bytes.len() > 20 * 1024 * 1024 { return Err(ImageInputError::ReferenceTooLarge); }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") { return Err(ImageInputError::ReferenceFormat); }
    Ok(())
}

pub struct WorkImageReview {
    owner: Arc<OrdinaryProfile>,
    item: String,
    revision: u64,
    pointer: [u8; 32],
    prompt: String,
    size: String,
    reference: Option<(String, String)>,
    connection: String,
    request: String,
    deadline: Instant,
}

impl WorkImageReview {
    /// Keep the request identifier inside the platform boundary. This predicate
    /// can recognize a journal entry but cannot send or re-create a request.
    pub fn journal_matcher(&self) -> impl Fn(&WorkImageJobSummary) -> bool + Send + Sync + use<> {
        let request = self.request.clone();
        let revision = self.revision;
        move |job| job.source_revision == revision && job.request_id == request
    }
}

/// A single decoded PNG retained only by its originating panel. This token
/// cannot submit a provider request and is consumed by the local save.
pub struct WorkImageRecovery {
    pending: super::transcription_journal::Pending,
    source: super::media::Source,
    remote: String,
    item: String,
    revision: u64,
    pointer: [u8; 32],
    request: String,
}

pub enum WorkImageOutcome {
    Saved(WorkImageResult),
    LocalSave(Box<WorkImageRecovery>),
}

pub struct WorkImageResult {
    owner: Arc<OrdinaryProfile>,
    asset: Value,
    job_id: String,
    request_id: String,
    pub item: String,
    pub revision: u64,
    pub width: u32,
    pub height: u32,
    pub thumbnail: Vec<u8>,
}

/// Validate the prompt used by an image job before review or submission.
pub fn image_prompt_error(text: &str) -> Option<&'static str> {
    if text.contains('\0') { Some("Remove the NUL character from the prompt.") }
    else if text.trim().is_empty() { Some("Enter a prompt before reviewing.") }
    else if text.encode_utf16().count() > 4000 { Some("Shorten the prompt to at most 4,000 UTF-16 units.") }
    else { None }
}

impl OrdinaryWorkLibrary {
    fn verified_image_input(&self, item: &str, revision: u64, reference: Option<(&str,&str)>)
        -> Result<(revision::CurrentRevision,Option<(HeldBytes,HeldBytes)>),ImageInputError> {
        if self.write_unknown { return Err(ImageInputError::PublicationUnknown); }
        let head=self.current_revision(item,revision).map_err(|_| ImageInputError::SavedRevision)?;
        if !matches!(head.kind.as_str(), "image" | "design") { return Err(ImageInputError::UnsupportedItem); }
        let held = if let Some((key,hash))=reference {
            use super::media::browser::ImageReferenceHoldError;
            let files=self.hold_reviewed_image_bounded(item,revision,key,hash,20*1024*1024)
                .map_err(|error| match error {
                    ImageReferenceHoldError::Unavailable => ImageInputError::ReferenceUnavailable,
                    ImageReferenceHoldError::TooLarge => ImageInputError::ReferenceTooLarge,
                })?;
            validate_reference_bytes(&files.1.bytes)?;
            Some(files)
        } else { None };
        Ok((head,held))
    }

    pub fn review_image_job(&self,item:&str,revision:u64,prompt:&str,size:&str,reference:Option<(&str,&str)>)
        -> Result<WorkImageReview,&'static str> {
        if let Some(error) = image_prompt_error(prompt) { return Err(error); }
        if !matches!(size,"1024x1024"|"1536x1024"|"1024x1536"|"1792x1024"|"1024x1792") {
            return Err("Choose a supported image size.");
        }
        let (head,_held)=self.verified_image_input(item,revision,reference)
            .map_err(|error|error.message())?;
        let connection=api::connection(&self.roots).map_err(|_|"Choose API billing and configure the Muse API connection first.")?;
        Ok(WorkImageReview { owner:self.roots.profile.clone(),item:item.into(),revision,
            pointer:head.sha, prompt:prompt.into(),size:size.into(),
            reference:reference.map(|(id,h)|(id.into(),h.into())),connection,
            request:save::random_uuid().map_err(|_|STALE)?,deadline:Instant::now()+Duration::from_secs(300) })
    }

    /// Consume one review. A durable job record must precede the single network request.
    pub fn send_image_job(&self,review:WorkImageReview,live:impl Fn()->bool)->Result<WorkImageOutcome,&'static str>{
        let current=|| live() && Instant::now()<review.deadline && self.roots.revalidate().is_ok();
        if !Arc::ptr_eq(&review.owner,&self.roots.profile) || !current() { return Err(STALE); }
        let reference=review.reference.as_ref().map(|(id,hash)|(id.as_str(),hash.as_str()));
        let (head,held)=self.verified_image_input(&review.item,review.revision,reference)
            .map_err(|error|error.message())?;
        if review.pointer!=head.sha || api::connection(&self.roots).ok().as_ref()!=Some(&review.connection)
            || !current() { return Err(STALE); }
        let job=self.begin_image_job(&review.item,review.revision,reference.map(|r|r.0),
            &review.connection,&review.request,&review.prompt,&review.size)
            .map_err(|_|"Could not start a new image request. Check the provider journal for an unresolved job.")?;
        let job_id = job.id().to_owned();
        let response=api::submit_image(&self.roots,&review.connection,&job_id,&review.prompt,
            &review.size,held.as_ref().map(|(_,f)|f.bytes.as_slice()),current);
        drop(held);
        drop(head);
        let (remote,bytes)=match response {
            Ok(result)=>result,
            Err(code)=>{
                self.finish_image_job(job,Err(MediaJobFailure::transport(code))).map_err(|_|UNKNOWN)?;
                return Err(match code {
                    "AUTH_UNAVAILABLE"=>"Muse API billing is unavailable. No image request was sent. Check the selected connection.",
                    "AUTH_REJECTED"=>"Muse refused authentication for the image request. Check the selected API billing connection.",
                    "REQUEST_NOT_SENT"=>"Could not establish the verified provider connection. No image request was sent.",
                    "RATE_LIMIT"=>"Muse declined the image request due to its rate limit.",
                    "INVALID_REFERENCE"|"INVALID_REQUEST"=>"The local image request could not be prepared. No image request was sent.",
                    "PROMPT_REJECTED"=>"Muse could not accept this image request.",
                    "REMOTE_COMPLETED"=>"Muse returned a completed image, but the local billing or profile binding changed before publication. Inspect saved job status. No retry was sent.",
                    _=>UNKNOWN,
                });
            }
        };
        let source = match super::media::generated_source(bytes) {
            Ok(source) => source,
            Err(_) => {
                self.finish_image_job(job, Err(MediaJobFailure::RemoteCompleted)).map_err(|_| UNKNOWN)?;
                return Err("The provider completed the request, but its PNG did not pass local validation. Check saved job status and contact the provider before submitting another request.");
            }
        };
        self.save_image_response(WorkImageRecovery {
            pending: job, source, remote, item: review.item, revision: review.revision,
            pointer: review.pointer, request: review.request,
        }, false)
    }

    pub fn retry_local_image_save(&self, recovery: Box<WorkImageRecovery>, item: &str, revision: u64)
        -> Result<WorkImageOutcome, &'static str> {
        if recovery.item != item || recovery.revision != revision { return Err(STALE); }
        self.verify_local_image_recovery(&recovery.pending).map_err(|_| STALE)?;
        self.save_image_response(*recovery, true)
    }

    fn save_image_response(&self, mut recovery: WorkImageRecovery, local: bool)
        -> Result<WorkImageOutcome, &'static str> {
        // A changed or settled journal row cannot authorize a new asset.
        // Check before publishing so a stale completion cannot leave an orphan.
        self.verify_image_publication(&recovery.pending, local).map_err(|_| {
            "The provider completed the image, but its saved job changed. Reopen the item and inspect saved jobs and assets before any new request. No retry was sent."
        })?;
        let asset = match self.publish_generated_png(&recovery.item, recovery.revision,
            &recovery.source, Some(recovery.pointer)) {
            Ok(asset) => asset,
            Err(error) => {
                if !local {
                    recovery.pending = self.finish_image_job(recovery.pending,
                        Err(MediaJobFailure::RemoteCompleted)).map_err(|_| UNKNOWN)?;
                }
                if error == Rejected && self.verify_local_image_recovery(&recovery.pending).is_ok() {
                    return Ok(WorkImageOutcome::LocalSave(Box::new(recovery)));
                }
                return Err("Muse returned a completed image, but local asset publication could not be confirmed. It may have been charged. Reopen the item and check its saved job status and asset list. If the image is absent, contact the provider about the completed request before submitting another. No retry was sent.");
            }
        };
        let expected_id = asset["id"].clone();
        let expected_hash = asset["hash"].clone();
        let job_id = recovery.pending.id().to_owned();
        self.finish_image_job(recovery.pending, Ok((recovery.remote, asset)))
            .map_err(|_| "The local PNG was verified, but the saved job could not be confirmed. Reopen the item and inspect saved jobs and assets before any new request. No retry was sent.")?;
        let result = self.read_image_result(&recovery.item, recovery.revision, Some((&job_id, &recovery.request)))
            .ok().flatten()
            .filter(|result| result.asset["id"] == expected_id && result.asset["hash"] == expected_hash)
            .ok_or("The job completed but its exact preview could not be opened. Inspect saved image job status.")?;
        Ok(WorkImageOutcome::Saved(result))
    }

    fn read_image_result(
        &self, item: &str, revision: u64, job: Option<(&str, &str)>,
    ) -> Result<Option<WorkImageResult>, WorkSaveError> {
        let Some(result) = self.image_job_result(item, revision, job)? else { return Ok(None); };
        let asset = result.asset;
        let dimension = |key: &str| asset[key].as_u64().and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0).ok_or(Rejected);
        let width = dimension("width")?;
        let height = dimension("height")?;
        let thumbnail = self.generated_png_preview(item, revision, &asset)?;
        Ok(Some(WorkImageResult {
            owner: self.roots.profile.clone(), item: item.into(), revision, width, height,
            thumbnail, asset, job_id: result.job_id, request_id: result.request_id,
        }))
    }

    /// Re-read the exact selected job and its current item-owned asset locally.
    pub fn selected_image_result(&self, item: &str, revision: u64, job: &WorkImageJobSummary)
        -> Result<Option<WorkImageResult>, WorkSaveError> {
        if job.source_revision != revision || job.status != "completed" || job.remote_outcome != "completed"
            || job.dimensions.len() != 1 { return Err(Rejected); }
        self.read_image_result(item, revision, Some((&job.job_id, &job.request_id)))
    }

    pub fn latest_image_result(&self,item:&str,revision:u64)->Result<Option<WorkImageResult>,WorkSaveError>{
        self.read_image_result(item, revision, None)
    }

    pub fn insert_image_result(&mut self,result:&WorkImageResult)->Result<WorkSaveReceipt,WorkSaveError>{
        if !Arc::ptr_eq(&self.roots.profile,&result.owner)
            || !self.image_job_result(&result.item, result.revision, Some((&result.job_id, &result.request_id)))?
                .is_some_and(|reviewed| reviewed.asset == result.asset) {
            return Err(Rejected);
        }
        self.insert_generated_png(&result.item,result.revision,&result.asset)
    }
}

#[cfg(test)]
mod reference_validation_tests {
    use super::*;

    #[test]
    fn reference_validation_distinguishes_format_and_size() {
        assert!(validate_reference_bytes(b"\x89PNG\r\n\x1a\n").is_ok());
        assert_eq!(validate_reference_bytes(b"not png").err().unwrap().message(),
            ImageInputError::ReferenceFormat.message());
        let mut oversized = vec![0; 20 * 1024 * 1024 + 1];
        oversized[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        assert_eq!(validate_reference_bytes(&oversized).err().unwrap().message(),
            ImageInputError::ReferenceTooLarge.message());
    }
}

#[cfg(test)]
impl OrdinaryWorkLibrary {
    pub(in super::super) fn fixture_image_reference_validation(
        &self, item: &str, revision: u64, key: &str, hash: &str, length: usize,
    ) {
        use super::media::browser::ImageReferenceHoldError;
        assert!(self.hold_reviewed_image_bounded(item, revision, key, hash, length).is_ok());
        assert!(matches!(self.hold_reviewed_image_bounded(item, revision, key, hash, length - 1),
            Err(ImageReferenceHoldError::TooLarge)));
        assert!(matches!(self.hold_reviewed_image_bounded(item, revision, key, &"0".repeat(64), length),
            Err(ImageReferenceHoldError::Unavailable)));
        assert_eq!(self.verified_image_input(item, revision + 1, Some((key, hash)))
            .err().unwrap().message(), ImageInputError::SavedRevision.message());
        // A stale review must fail before a journal record or provider call.
        let review = WorkImageReview {
            owner: self.roots.profile.clone(), item: item.into(), revision: revision + 1,
            pointer: [0; 32], prompt: "Offline fixture".into(), size: "1024x1024".into(),
            reference: Some((key.into(), hash.into())), connection: "fixture".into(),
            request: save::random_uuid().unwrap(), deadline: Instant::now() + Duration::from_secs(60),
        };
        assert_eq!(self.send_image_job(review, || true).err().unwrap(), ImageInputError::SavedRevision.message());
    }

    pub(in super::super) fn fixture_local_image_save(&self, item: &str, revision: u64, png: Vec<u8>) {
        // A settled row must reject an otherwise valid PNG before asset publication.
        let stale_request = save::random_uuid().unwrap();
        let stale = self.begin_image_job(item, revision, None, "fixture-image", &stale_request,
            "Offline stale image", "1024x1024").unwrap();
        let settled = self.finish_image_job(stale, Err(MediaJobFailure::Rejected)).unwrap();
        let pointer = self.current_revision(item, revision).unwrap().sha;
        let stale_attempt = WorkImageRecovery {
            pending: settled, source: super::media::generated_source(png.clone()).unwrap(),
            item: item.to_owned(), revision, pointer, request: stale_request,
            remote: "fixture-stale-image".to_owned(),
        };
        assert!(self.save_image_response(stale_attempt, false).is_err());
        assert!(self.image_job_asset(item, revision).unwrap().is_none());
        assert!(self.asset_index(item).unwrap().1["assets"].as_array().unwrap().is_empty());

        let request = save::random_uuid().unwrap();
        let pending = self.begin_image_job(item, revision, None, "fixture-image", &request,
            "Offline image recovery", "1024x1024").unwrap();
        let source = super::media::generated_source(png).unwrap();
        let pointer = self.current_revision(item, revision).unwrap().sha;
        let mut wrong_head = pointer;
        wrong_head[0] ^= 1;
        let attempt = WorkImageRecovery {
            pending, source, item: item.to_owned(), revision, pointer: wrong_head,
            request, remote: "fixture-local-image".to_owned(),
        };
        let WorkImageOutcome::LocalSave(mut retained) = self.save_image_response(attempt, false).unwrap()
            else { panic!("a different head must reject publication") };
        assert!(self.image_job_asset(item, revision).is_err());
        self.verify_local_image_recovery(&retained.pending).unwrap();
        retained.pointer = pointer;
        let WorkImageOutcome::Saved(saved) = self.retry_local_image_save(retained, item, revision).unwrap()
            else { panic!("verified PNG must be saved without dispatch") };
        assert_eq!((saved.width, saved.height), (2, 3));
        assert_eq!(self.image_job_asset(item, revision).unwrap().unwrap(), saved.asset);
    }
}
