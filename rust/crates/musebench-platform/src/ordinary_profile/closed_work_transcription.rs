use super::super::work_transcription_http as api;
use super::*;
use super::transcription_journal::MediaJobFailure;
use musebench_core::work::{
    artboard_settings::Options,
    document_print::source::Format,
    transcription::{validate_wav, CaptionImport},
};
use serde_json::Value;
use WorkSaveError::Rejected;

fn review_audio_error(error: WorkSaveError) -> &'static str {
    match error {
        WorkSaveError::Compatibility => "Select a saved mono 16-bit PCM WAV at 16 or 24 kHz, up to ten minutes.",
        WorkSaveError::Rejected => "The recording or workspace could not be verified. Reopen the saved recording and try again.",
        WorkSaveError::Paste(_) => "The layer paste could not be completed. Review the artboard and try again.",
        WorkSaveError::Unknown => "The recording could not be verified. Reopen the workspace and review it again.",
    }
}

pub struct SpeechReview {
    item: String,
    revision: u64,
    asset: String,
    hash: String,
    connection: String,
    request: String,
    seconds: f64,
    bytes: usize,
    name: String,
}
impl SpeechReview {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn seconds(&self) -> f64 {
        self.seconds
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn matches(&self, item: &str, revision: u64, asset: &str, hash: &str) -> bool {
        self.item == item && self.revision == revision && self.asset == asset && self.hash == hash
    }
}

pub struct SpeechJob {
    pub revision: u64,
    pub status: String,
    pub remote_outcome: String,
    pub not_sent: bool,
    pub created: String,
    pub import: Option<Arc<CaptionImport>>,
    pub historical_turns: Option<Arc<Vec<Value>>>,
}

impl OrdinaryWorkLibrary {
    fn checked_audio<T>(
        &self,
        item: &str,
        revision: u64,
        asset: &str,
        hash: &str,
        live: &impl Fn() -> bool,
        consume: impl FnOnce(&[u8], f64, &str) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        self.with_saved_content(
            item,
            revision,
            Format::VideoMp4,
            &Options::default(),
            &format!("transcribe:{asset}"),
            true,
            live,
            |saved| {
                let meta = saved.document["assets"]
                    .as_array()
                    .ok_or(Rejected)?
                    .iter()
                    .find(|a| {
                        a["id"] == asset && a["hash"] == hash && a["mediaType"] == "audio/wav"
                    })
                    .ok_or(Rejected)?;
                let media = saved
                    .assets
                    .get(asset)
                    .filter(|m| m.media_type == "audio/wav")
                    .ok_or(Rejected)?;
                let seconds =
                    validate_wav(&media.bytes).map_err(|_| WorkSaveError::Compatibility)?;
                if !live() {
                    return Err(Rejected);
                }
                consume(
                    &media.bytes,
                    seconds,
                    meta["name"].as_str().unwrap_or("WAV recording"),
                )
            },
        )
    }

    #[cfg(test)]
    pub(in super::super) fn fixture_transcript_receipt(&self, item:&str, asset:&str, hash:&str) {
        let request=save::random_uuid().unwrap();
        let job=self.begin_transcription(item,0,asset,"fixture",&request).unwrap();
        assert!(self.begin_transcription(item,0,asset,"fixture",&save::random_uuid().unwrap()).is_err());
        assert_eq!(self.speech_jobs(item,0,asset,hash).unwrap()[0].status,"interrupted");
        self.finish_transcription(job,Ok(("fixture-result".into(),vec![serde_json::json!({
            "start":0.0,"end":1.0,"text":"Fixture words"
        })]))).unwrap();
        assert!(self.begin_transcription(item,0,asset,"fixture",&request).is_err());
    }

    pub fn review_speech(
        &self,
        item: &str,
        revision: u64,
        asset: &str,
        hash: &str,
        live: impl Fn() -> bool,
    ) -> Result<SpeechReview, &'static str> {
        let connection = api::connection(&self.roots)
            .map_err(|_| "Choose API billing and configure a Muse API key before transcribing.")?;
        self.checked_audio(item, revision, asset, hash, &live, |wav, seconds, name| {
            Ok(SpeechReview {
                item: item.into(),
                revision,
                asset: asset.into(),
                hash: hash.into(),
                connection,
                seconds,
                bytes: wav.len(),
                name: name.chars().take(200).collect(),
                request: save::random_uuid()?,
            })
        })
        .map_err(review_audio_error)
    }

    // The UI consumes a single review. The journal records uncertainty before any network I/O.
    pub fn send_speech(
        &self,
        review: SpeechReview,
        live: impl Fn() -> bool,
    ) -> Result<(), &'static str> {
        const UNCERTAIN:&str="The transcription outcome is unconfirmed. Check the saved jobs before considering another upload.";
        let mut failure = "The recording or billing connection changed. Review the source again.";
        self.checked_audio(&review.item,review.revision,&review.asset,&review.hash,&live,|wav,seconds,name|{
            if seconds!=review.seconds || wav.len()!=review.bytes || name.chars().take(200).ne(review.name.chars())
                || api::connection(&self.roots).ok().as_ref()!=Some(&review.connection) || !live() {return Err(Rejected);}
            failure="The provider journal could not admit this request. Check for an unresolved job.";
            let pending=self.begin_transcription(&review.item,review.revision,&review.asset,&review.connection,&review.request)?;
            failure=UNCERTAIN;
            let response=api::submit(&self.roots,&review.connection,pending.id(),wav,||live() && self.roots.revalidate().is_ok());
            let error=response.as_ref().err().copied();
            if response.is_ok() {
                failure = "Muse returned a transcript, but the local journal completion could not be confirmed. It may have been charged. Inspect saved jobs before any new upload.";
            }
            self.finish_transcription(pending,response.map_err(MediaJobFailure::transport))?;
            if let Some(code)=error {
                failure=match code {
                    "AUTH_UNAVAILABLE"=>"Muse API billing is unavailable. No recording was uploaded. Check the selected connection.",
                    "AUTH_REJECTED"=>"Muse refused authentication for the recording. Check the selected API billing connection.",
                    "REQUEST_NOT_SENT"=>"Could not establish the verified provider connection. No recording was uploaded.",
                    "RATE_LIMIT"=>"Muse declined the request because of its rate limit.",
                    "INVALID_REFERENCE"|"INVALID_REQUEST"=>"The local recording request could not be prepared. No recording was uploaded.",
                    "PROMPT_REJECTED"|"REFERENCE_REJECTED"=>"Muse could not accept this recording.",
                    "REMOTE_COMPLETED"=>"Muse returned a transcript, but the local binding changed before publication. Inspect saved jobs. No retry was sent.",
                    _=>UNCERTAIN,
                };
                return Err(Rejected);
            }
            Ok(())
        }).map_err(|_|failure)
    }
    pub fn speech_jobs(
        &self,
        item: &str,
        revision: u64,
        asset: &str,
        hash: &str,
    ) -> Result<Vec<SpeechJob>, WorkSaveError> {
        let view = self
            .viewed
            .as_ref()
            .filter(|v| v.id == item && v.revision == revision)
            .ok_or(Rejected)?;
        if !view.controls.timeline.as_ref().is_some_and(|t| {
            t.assets
                .iter()
                .any(|a| a.wav && a.reference.id == asset && a.reference.hash == hash)
        }) {
            return Err(Rejected);
        }
        let mut jobs = Vec::new();
        for mut job in self.transcription_jobs(item)?.into_iter().rev() {
            if job["itemId"] != item
                || job["providerId"] != "muse-transcribe"
                || job["action"] != "audio.transcribe"
                || job["request"]["referenceAssetIds"]
                    .as_array()
                    .is_none_or(|ids| ids.len() != 1 || ids[0] != asset)
            {
                continue;
            }
            let source = job["revision"].as_u64().ok_or(Rejected)?;
            let status = job["status"].as_str().ok_or(Rejected)?.to_owned();
            let (import, historical_turns) = if status == "completed" {
                let turns = job["transcript"]
                    .as_array_mut()
                    .filter(|a| a.len() <= 10000)
                    .ok_or(Rejected)?;
                let turns = std::mem::take(turns);
                if source == revision {
                    (Some(Arc::new(CaptionImport {
                        item: item.into(),
                        revision,
                        asset: asset.into(),
                        job: job["id"].as_str().ok_or(Rejected)?.into(),
                        offset: 0,
                        turns,
                    })), None)
                } else {
                    (None, Some(Arc::new(turns)))
                }
            } else {
                (None, None)
            };
            jobs.push(SpeechJob {
                revision: source,
                not_sent: status == "failed" && job["errorCode"] == "REQUEST_NOT_SENT",
                remote_outcome: job["remoteOutcome"].as_str().filter(|s| matches!(*s,"completed"|"rejected"|"cancelled"|"unknown")).unwrap_or("unknown").into(),
                status,
                import,
                historical_turns,
                created: job["createdAt"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(32)
                    .collect(),
            });
        }
        Ok(jobs)
    }
    pub(super) fn confirm_speech_import(
        &self,
        item: &str,
        revision: u64,
        plan: &CaptionImport,
    ) -> Result<(), WorkSaveError> {
        if plan.item != item || plan.revision != revision || plan.turns.is_empty() {
            return Err(Rejected);
        }
        let records = self.transcription_jobs(item)?;
        let mut matching = records.iter().filter(|job| job["id"] == plan.job);
        let job = matching.next().ok_or(Rejected)?;
        if matching.next().is_some()
            || job["status"] != "completed"
            || job["itemId"] != item
            || job["providerId"] != "muse-transcribe"
            || job["action"] != "audio.transcribe"
            || job["revision"] != revision
            || job["request"]["referenceAssetIds"]
                .as_array()
                .is_none_or(|ids| ids.len() != 1 || ids[0] != plan.asset)
            || job["transcript"].as_array() != Some(&plan.turns)
        {
            return Err(Rejected);
        }
        Ok(())
    }
}

#[cfg(test)]
mod review_error_tests {
    use super::*;

    #[test]
    fn review_distinguishes_incompatible_audio_from_stale_workspace() {
        assert!(review_audio_error(WorkSaveError::Compatibility).contains("PCM WAV"));
        assert!(review_audio_error(WorkSaveError::Rejected).contains("workspace"));
        assert_ne!(review_audio_error(WorkSaveError::Compatibility), review_audio_error(WorkSaveError::Rejected));
    }
}
