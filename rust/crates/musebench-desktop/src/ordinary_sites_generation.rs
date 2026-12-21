//! Only the local Sites actor can turn a confirmed request into a draft.
use super::*;
use musebench_platform::{
    ordinary_profile::{sites_generation_prompt, SitesGenerationOwner, SitesControllerRecoveryReview, SitesGenerationDelta, OrdinarySitesGenerationWorkspace as Workspace},
    process::{OrdinaryWorker, SavedTurnError},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::atomic::{AtomicBool, Ordering};

type Target = (String, String, String);
struct Turn {
    image: Arc<VerifiedMuseExecutable>,
    grant: String,
    prompt: String,
    model: String,
    cancel: Arc<AtomicBool>,
}
enum Action {
    History,
    Generate(Turn),
    Acknowledge(String),
}
pub(super) struct Request {
    selection: Target,
    expires: Instant,
    action: Action,
}
pub(super) enum RecoveryAction { Review, Commit(String), Cancel(String) }
pub(super) struct RecoveryRequest {
    selection: Target,
    expires: Instant,
    action: RecoveryAction,
}
pub(super) struct ControllerRecovery {
    selection: Target,
    expires: Instant,
    // Drop the reviewed file evidence before releasing history ownership.
    review: SitesControllerRecoveryReview,
    owner: SitesGenerationOwner,
}
impl ControllerRecovery {
    pub(super) fn remaining(&self) -> Duration {
        self.expires.saturating_duration_since(Instant::now())
    }
}
fn valid_recovery_token(value: &str) -> bool {
    value.len()==64 && value.bytes().all(|b|b.is_ascii_digit() || matches!(b,b'a'..=b'f'))
}

impl LocalSitesActor {
    fn controller_recovery_request(&self, selection: Target, action: RecoveryAction) -> Result<SitesTicket, HostError> {
        if self.pending_generation.borrow().upgrade().is_some() { return Err(HostError::Rejected); }
        let (reply,rx)=mpsc::sync_channel(1);
        self.channel()?.try_send(Work::ControllerRecovery(RecoveryRequest {
            selection, expires:Instant::now()+Duration::from_secs(45), action,
        },reply)).map_err(|_|HostError::Rejected)?;
        Ok(SitesTicket(rx))
    }
    pub(crate) fn review_sites_controller_recovery(&self, selection: Target) -> Result<SitesTicket, HostError> {
        self.controller_recovery_request(selection,RecoveryAction::Review)
    }
    pub(crate) fn commit_sites_controller_recovery(&self, selection: Target, token: String) -> Result<SitesTicket, HostError> {
        if !valid_recovery_token(&token) {return Err(HostError::Rejected);}
        self.controller_recovery_request(selection,RecoveryAction::Commit(token))
    }
    pub(crate) fn cancel_sites_controller_recovery(&self, selection: Target, token: String) -> Result<SitesTicket, HostError> {
        if !valid_recovery_token(&token) {return Err(HostError::Rejected);}
        self.controller_recovery_request(selection,RecoveryAction::Cancel(token))
    }
}

pub(super) fn handle_recovery<S: OrdinarySitesStorage>(
    profile: Arc<OrdinaryProfile>, sites: &mut NativeSites<'_, S>, request: RecoveryRequest,
    pending: &mut Option<ControllerRecovery>,
) -> Result<Value,HostError> {
    let RecoveryRequest{selection,expires,action}=request;
    if Instant::now()>=expires {return Err(HostError::Stale);}
    if let RecoveryAction::Cancel(token)=&action {
        if pending.as_ref().is_some_and(|review|
            review.selection!=selection || review.review.token()!=token.as_str())
        {return Err(HostError::Stale);}
        *pending=None;
        return Ok(json!({"cancelled":true}));
    }
    // This verification only reads the exact local saved draft and current
    // library binding. Controller recovery itself covers all private Sites
    // associations and does not grant permission to execute a prompt.
    sites.generation_input(&selection,expires)?;
    match action {
        RecoveryAction::Review=>{
            *pending=None;
            let mut owner=SitesGenerationOwner::open(profile).map_err(|_|HostError::Rejected)?;
            let review=owner.review_controller_recovery(expires).map_err(|_|HostError::Rejected)?;
            let Some(review)=review else {
                return Ok(json!({"needed":false,"token":null,
                    "summary":"No eligible interrupted local Sites controller was found."}));
            };
            let token=review.token().to_owned();
            let summary=review.summary().to_owned();
            if !valid_recovery_token(&token) || summary.is_empty() || summary.len()>8192
                || summary.contains('\0') {return Err(HostError::Rejected);}
            *pending=Some(ControllerRecovery{selection,expires:Instant::now()+Duration::from_secs(300),owner,review});
            Ok(json!({"needed":true,"token":token,"summary":summary}))
        }
        RecoveryAction::Commit(token)=>{
            let mut reviewed=pending.take().ok_or(HostError::Stale)?;
            if reviewed.selection!=selection || reviewed.review.token()!=token.as_str()
                || reviewed.remaining().is_zero(){return Err(HostError::Stale);}
            reviewed.owner.commit_controller_recovery(reviewed.review,expires)
                .map_err(|_|HostError::UnknownOutcome)?;
            Ok(json!({"recovered":true}))
        }
        RecoveryAction::Cancel(_)=>Err(HostError::Rejected),
    }
}
fn due() -> Instant { Instant::now() + Duration::from_secs(20) }

impl LocalSitesActor {
    fn generation_request(&self, selection: Target, action: Action) -> Result<SitesTicket, HostError> {
        if self.pending_generation.borrow().upgrade().is_some() { return Err(HostError::Rejected); }
        let (reply, rx) = mpsc::sync_channel(1);
        let cancel = match &action { Action::Generate(turn) => Some(Arc::downgrade(&turn.cancel)), _ => None };
        self.channel()?.try_send(Work::Generation(Request { selection, expires:due(), action },reply))
            .map_err(|_|HostError::Rejected)?;
        if let Some(flag) = cancel { *self.pending_generation.borrow_mut() = flag; }
        Ok(SitesTicket(rx))
    }
    pub(crate) fn generation_history(&self, selection: Target) -> Result<SitesTicket, HostError> {
        self.generation_request(selection, Action::History)
    }
    pub(crate) fn generation_acknowledge(&self, selection: Target, token: String) -> Result<SitesTicket, HostError> {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
            return Err(HostError::Rejected);
        }
        self.generation_request(selection, Action::Acknowledge(token))
    }
    pub(crate) fn generate(&self, selection: Target, image: Arc<VerifiedMuseExecutable>, grant: String,
        prompt: String, model: String, cancel: Arc<AtomicBool>) -> Result<SitesTicket, HostError> {
        if !image.is_current_for(&grant) || cancel.load(Ordering::Acquire) || model.trim().is_empty()
            || model.len()>256 || model.chars().any(char::is_control)
            || prompt.trim().is_empty() || prompt.encode_utf16().count()>12000 || prompt.contains('\0') {
            return Err(HostError::Rejected);
        }
        self.generation_request(selection, Action::Generate(Turn{image,grant,prompt,model,cancel}))
    }
}

fn generation_summary(text: &str) -> String {
    const SUFFIX: &str = " … [excerpt]";
    let text = text.replace('\0', "\u{fffd}");
    if text.encode_utf16().count() <= 16_000 { return text; }
    let mut remaining = 16_000 - SUFFIX.encode_utf16().count();
    let mut out: String = text.chars().take_while(|c| {
        if c.len_utf16() > remaining { return false; }
        remaining -= c.len_utf16();
        true
    }).collect();
    out.push_str(SUFFIX);
    out
}

fn visible_messages(task: Option<&Value>) -> Vec<Value> {
    let mut remaining = 128 * 1024;
    let mut output = Vec::new();
    if let Some(rows) = task.and_then(|t| t["messages"].as_array()) {
        for row in rows.iter().rev() {
            let Some(role @ ("user" | "assistant")) = row["role"].as_str() else {continue};
            let Some(text) = row["text"].as_str() else {continue};
            if text.trim().is_empty() {continue;}
            if remaining == 0 || output.len() >= 100 {break;}
            let end = text.floor_char_boundary(text.len().min(remaining).min(32768));
            let mut visible = text[..end].to_string();
            if end < text.len() {visible.push_str(" … [excerpt]");}
            remaining -= end;
            output.push(json!({"role":role,"text":visible}));
        }
    }
    output.reverse();
    output
}

fn response_from(history: &SitesGenerationOwner, site: &str, task: Option<&Value>,
    blocker: Option<&str>, status: &str, saved: bool) -> Value {
    // An unavailable or ambiguous review never clears a known blocker. The
    // exact token is reconstructed by the owner again on acknowledgement.
    let review = blocker.and_then(|_| history.review_interrupted(site, due()).ok().flatten());
    let message = match blocker {
        Some(blocker) if !status.is_empty() => format!("{status} {blocker}"),
        Some(blocker) => blocker.to_owned(),
        None => status.to_owned(),
    };
    json!({"messages":visible_messages(task),"status":message,"saved":saved,
        "blocked":blocker.is_some(),"interruptedReview":review,"bundleDelta":task.and_then(|task|task.get("sitesBundleDelta"))})
}
fn response(history:&SitesGenerationOwner, site:&str, status:&str, saved:bool)->Result<Value,HostError> {
    let (_,manifest) = history.read_manifest().map_err(|_|HostError::Stale)?;
    let (task, blocker) = history.read_transcript_with_blocker(&manifest,site,due()).map_err(|_|HostError::Stale)?;
    Ok(response_from(history, site, task.as_ref(), blocker, status, saved))
}

pub(super) fn handle<S: OrdinarySitesStorage>(profile: Arc<OrdinaryProfile>, sites: &mut NativeSites<'_, S>,
    request:Request) -> Result<Value,HostError> {
    let Request { selection, expires, action } = request;
    let site = &selection.0;
    let (title, files, original) = sites.generation_input(&selection, expires)?;
    let mut history = SitesGenerationOwner::open(profile.clone()).map_err(|_|HostError::Rejected)?;
    let turn = match action {
        Action::History => return response(&history, site, "", false),
        Action::Acknowledge(token) => {
            let review = history.review_interrupted(site, expires)
                .map_err(|_| HostError::Stale)?.ok_or(HostError::Stale)?;
            if review.token() != token || Instant::now() >= expires {
                return Err(HostError::Stale);
            }
            let (_, _, latest) = sites.generation_input(&selection, expires)?;
            if latest != original {
                return Err(HostError::Stale);
            }
            history.acknowledge_interrupted(&review, expires)
                .map_err(|_| HostError::UnknownOutcome)?;
            return response(&history, site, "Interrupted build acknowledged. The earlier request will not be retried.", false)
                .map_err(|_| HostError::UnknownOutcome);
        }
        Action::Generate(turn) => turn,
    };
    let live = || !turn.cancel.load(Ordering::Acquire) && turn.image.is_current_for(&turn.grant);
    if !live() || Instant::now()>=expires { return Err(HostError::Stale); }
    // Observe an unresolved receipt before creating a disposable workspace or
    // registering a prompt. The backend admission check remains authoritative.
    let (_, manifest) = history.read_manifest().map_err(|_| HostError::Stale)?;
    let (task, blocker) = history.read_transcript_with_blocker(&manifest, site, due())
        .map_err(|_| HostError::Stale)?;
    if blocker.is_some() {
        return Ok(response_from(&history, site, task.as_ref(), blocker, "", false));
    }
    // Refuse before creating a workspace or registering the request if the
    // existing draft cannot be backed up without deleting a saved version.
    match sites.check_generation_recovery(&selection, original, expires) {
        Ok(()) => {}
        Err(HostError::Conflict) => return Ok(response_from(&history, site, task.as_ref(), None,
            "All 30 version slots are full. This build needs a recovery version. No request was sent.", false)),
        Err(error) => return Err(error),
    }
    let prompt = sites_generation_prompt(&title,&turn.prompt,files.len()).ok_or(HostError::Rejected)?;
    let workspace = Arc::new(Workspace::stage(profile,site,&files,due(),sites_bundle::admits_entry)
        .map_err(|_|HostError::Rejected)?);
    let result = (|| {
        if !live() || Instant::now() >= expires { return Err(HostError::Stale); }
        sites.check_generation_recovery(&selection, original, expires)?;
        let id = history.begin(site,&title,&turn.prompt,&prompt,due()).map_err(|_|HostError::Rejected)?;
        let mut diagnostic = None;
        let run = OrdinaryWorker::run_sites_generation(&workspace,&turn.image,&turn.grant,
            &prompt,&turn.model,&turn.cancel,&mut diagnostic);
        let mut saved = false;
        let mut uncertain = false;
        let mut delta = None;
        let (state, message) = match &run {
            Err(SavedTurnError::Unconfirmed) => {
                uncertain = true;
                ("unknown", "Muse cleanup is unconfirmed. Reopen the site to inspect the draft.")
            }
            _ if !live() => ("cancelled", "Generation stopped. The draft was not replaced."),
            Err(SavedTurnError::Stale) => ("failed", "The selected CLI, site or temporary workspace changed. The previous draft was kept."),
            Err(SavedTurnError::Invalid) => ("failed", diagnostic.unwrap_or("Muse could not finish the restricted Sites build.")),
            Ok(_) => {
                let outcome = workspace.collect(due(),sites_bundle::admits_entry)
                    .map_err(|_|HostError::Rejected).and_then(|next| {
                        let captured = SitesGenerationDelta::capture(site,&id,&files,&next);
                        let receipt = sites.commit_generation(&selection,original,next,live,due())?;
                        delta = captured.filter(|delta| delta.before_hash==selection.2
                            && receipt["item"]["id"]==*site && receipt["item"]["draftHash"]==delta.after_hash);
                        Ok(receipt)
                    });
                match outcome {
                    Ok(_) => {saved=true; ("completed", "Validated site saved. Open Preview to inspect the result.")}
                    Err(HostError::UnknownOutcome) => {
                        uncertain=true;
                        ("unknown","Saving could not be confirmed. Inspect the site before retrying.")
                    }
                    Err(_) if !live() => ("cancelled","Generation stopped before saving."),
                    Err(HostError::Conflict) => ("failed", "Version history is full. The previous draft was kept."),
                    Err(_) => ("failed", "The site changed or the generated files failed validation. The previous draft was kept."),
                }
            }
        };
        let summary = generation_summary(if saved {run.as_deref().unwrap_or(message)} else {message});
        history.finish_with_delta(site,&id,state,Some(&summary),delta.as_ref(),due())
            .map_err(|_|HostError::UnknownOutcome)?;
        if uncertain {return Err(HostError::UnknownOutcome);}
        response(&history,site,message,saved).map_err(|_|HostError::UnknownOutcome)
    })();
    // The process owner retains a lease when process cleanup is uncertain.
    // Never remove files that could still be in use by the owned job.
    if let Ok(owned) = Arc::try_unwrap(workspace) {
        if owned.cleanup(due(),sites_bundle::admits_entry).is_err() {
            if let Ok(mut value)=result {
                let message=value["status"].as_str().unwrap_or_default();
                value["status"]=json!(format!("{message} Temporary project cleanup is incomplete."));
                return Ok(value);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn sites_generation_visible_history_is_bounded_and_excludes_internal_activity() {
        let summary = generation_summary(&"🌱\0".repeat(8000));
        assert!(summary.ends_with("[excerpt]") && !summary.contains('\0') && summary.encode_utf16().count() <= 16_000);
        let t=json!({"messages":[{"role":"user","text":"Make it brighter"},
            {"role":"system","text":"private metadata"},{"role":"assistant","text":"🌱".repeat(9000)}]});
        let rows=visible_messages(Some(&t));
        assert_eq!(rows.len(),2);
        assert_eq!(rows[0]["text"],"Make it brighter");
        assert!(rows[1]["text"].as_str().unwrap().ends_with("[excerpt]"));
    }
}

