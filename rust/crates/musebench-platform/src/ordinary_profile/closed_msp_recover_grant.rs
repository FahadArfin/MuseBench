use super::super::restricted_wire::{Exchange, Request, ReviewedActionWire};
use super::*;
use crate::{
    process::{
        InteractiveMspSession, InteractiveOpenAdmission, InteractiveOpenError, OrdinaryWorker,
        ProcessError,
    },
    windows_services::VerifiedMuseExecutable,
};

const METHOD: &str = "code.session.recover";
const GRANT: &str = "code.ordinary.retained.session-recovery.v1";

pub struct RetainedMspRecovery {
    review: Option<OrdinaryMspReview>,
    wire: ReviewedActionWire,
    prior: String,
    launch: Option<(Arc<VerifiedMuseExecutable>, String, PathBuf)>,
    extensions: Option<crate::ordinary_profile::ReviewedSessionExtensions>,
    images: bool,
    desktop: bool,
    connected: Option<(InteractiveMspSession, OrdinaryMspSession)>,
    local_preflight: Option<&'static str>,
}

enum Dispatch {
    Reply(Value),
    Resume(OrdinaryMspAdmission),
}

impl OrdinaryMspReview {
    pub fn can_recover_saved_msp(&self) -> bool {
        self.source
            .basis
            .prior
            .as_ref()
            .is_some_and(|link| link.seeded)
    }
    pub fn retained_fresh(self, deadline: Instant) -> Exchange<RetainedMspRecovery> {
        self.recovery_grant("fresh", deadline)
    }
    pub fn retained_resume(
        self,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        package: &Path,
        deadline: Instant,
    ) -> Exchange<RetainedMspRecovery> {
        if !self.can_recover_saved_msp() {
            return Err(ProcessError::Rejected);
        }
        let mut grant = self.recovery_grant("continue", deadline)?;
        grant.launch = Some((image, selection.to_owned(), package.to_owned()));
        Ok(grant)
    }
    /// Neither the recovery wire nor saved configuration may opt a session
    /// into tools. The native foreground review supplies these once.
    #[allow(clippy::too_many_arguments)]
    pub fn retained_resume_reviewed(
        self, image: Arc<VerifiedMuseExecutable>, selection: &str, package: &Path,
        deadline: Instant, images: bool, desktop: bool,
        extensions: Option<crate::ordinary_profile::ReviewedSessionExtensions>,
    ) -> Exchange<RetainedMspRecovery> {
        if (extensions.is_some() || images || desktop)
            && (!cfg!(feature = "standalone-image") || !self.can_review_extensions())
        {
            return Err(ProcessError::Rejected);
        }
        let mut grant = self.retained_resume(image, selection, package, deadline)?;
        grant.extensions = extensions;
        grant.images = images;
        grant.desktop = desktop;
        Ok(grant)
    }
    fn recovery_grant(self, choice: &str, deadline: Instant) -> Exchange<RetainedMspRecovery> {
        let app:Value=serde_json::from_str(&self.source.basis.app).map_err(retained_grant::rejected)?;
        let runtime=&app["runtime"];
        if !matches!(self.source.kind,SessionKind::Msp)
            || !matches!(runtime["status"].as_str(),Some("unavailable"|"disconnected"))
            || runtime["childrenBusy"]==true || runtime["foregroundActive"]==true
            || runtime["childWorkPending"].as_u64().unwrap_or(0)>0 {
            return Err(ProcessError::Rejected);
        }
        let _slot = session_slot(&self.source.roots, false).map_err(retained_grant::rejected)?;
        let _workspace = self.source.acquire_chat().map_err(retained_grant::rejected)?;
        self.source
            .current(deadline)
            .map_err(retained_grant::rejected)?;
        if self
            .source
            .pending()
            .map_err(retained_grant::rejected)?
            .is_some()
        {
            return Err(ProcessError::CleanupUnknown);
        }
        let prior = self
            .saved_session_id()
            .ok_or(ProcessError::Rejected)?
            .to_owned();
        let wire = ReviewedActionWire::saved_msp(
            METHOD,
            GRANT,
            &self.source.project,
            &self.source.task,
            json!({"choice":choice}),
        )?;
        Ok(RetainedMspRecovery {
            review: Some(self),
            wire,
            prior,
            launch: None,
            extensions: None,
            images: false,
            desktop: false,
            connected: None,
            local_preflight: None,
        })
    }
}
impl RetainedMspRecovery {
    pub fn generation(&self) -> &str {
        &self.wire.generation
    }
    pub fn params(&self) -> &Value {
        &self.wire.params
    }
    pub fn take_session(&mut self) -> Option<(InteractiveMspSession, OrdinaryMspSession)> {
        self.connected.take()
    }
    pub fn local_preflight_failure(&self) -> Option<&'static str> {
        self.local_preflight
    }
    fn refused(&self, frame: &Value, e: ColdComposerError) -> Exchange<Value> {
        if e == Unknown {
            self.wire.failure(
                frame,
                "unknown",
                "unknown",
                "The last session change could not be confirmed. Review the saved session.",
            )
        } else {
            self.wire.failure(
                frame,
                "rejected",
                "stale",
                "This saved session is no longer available for the reviewed recovery.",
            )
        }
    }
    fn admit(&mut self, frame: &Value, deadline: Instant) -> Exchange<Dispatch> {
        if let Request::Reply(reply) = self.wire.admit(frame)? {
            return Ok(Dispatch::Reply(reply));
        }
        let review = self.review.take().ok_or(ProcessError::Rejected)?;
        if self.wire.params["choice"] == "fresh" {
            let value = match review.remove_saved_session(deadline) {
                Ok(source) => self.wire.applied(
                    frame,
                    source.epoch,
                    json!({"taskId":source.task,"choice":"fresh","sessionId":null}),
                )?,
                Err(e) => self.refused(frame, e)?,
            };
            return Ok(Dispatch::Reply(value));
        }
        if !review.can_recover_saved_msp() {
            return Ok(Dispatch::Reply(self.refused(frame, Stale)?));
        }
        match review.prepare(deadline) {
            Ok(admission) => Ok(Dispatch::Resume(admission)),
            Err(e) => Ok(Dispatch::Reply(self.refused(frame, e)?)),
        }
    }
    fn verified(
        &self,
        frame: &Value,
        admission: OrdinaryMspAdmission,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Exchange<(Value, OrdinaryMspSession)> {
        let saved = admission
            .confirm(peer.opened(), deadline)
            .map_err(|_| ProcessError::CleanupUnknown)?;
        retained_grant::current(&saved, peer, deadline)
            .map_err(|_| ProcessError::CleanupUnknown)?;
        let ready = saved
            .source
            .basis
            .prior
            .as_ref()
            .is_some_and(|s| s.id == self.prior && s.seeded && s.status == "ready")
            && peer.opened().status == "idle"
            && peer.opened().active_turn_id().is_none();
        let value = if ready {
            self.wire.applied(frame,saved.source.epoch,json!({"taskId":saved.task_id(),"choice":"continue","sessionId":saved.session_id()}))?
        } else {
            self.wire.failure(frame,"unknown","unknown","Muse restored a session with an active or unresolved turn. Review its status before continuing.")?
        };
        Ok((value, saved))
    }
    fn failed_open(
        &mut self,
        frame: &Value,
        admission: OrdinaryMspAdmission,
        err: InteractiveOpenError,
        until: Instant,
    ) -> Exchange<Value> {
        let determinate = matches!(
            err.admission,
            InteractiveOpenAdmission::NotSent | InteractiveOpenAdmission::Rejected
        );
        if determinate
            && err.failure != ProcessError::CleanupUnknown
            && admission.finish_unsent_or_rejected(until).is_ok()
        {
            self.local_preflight = err.local_preflight_failure();
            self.wire.failure(
                frame,
                "rejected",
                "rejected",
                "Muse did not accept the requested session.",
            )
        } else {
            self.wire.failure(frame,"unknown","unknown","Windows could not confirm the session and its cleanup. Review its recorded opening command.")
        }
    }
    pub fn request(&mut self, frame: &Value, deadline: Instant) -> Exchange<Value> {
        let admission = match self.admit(frame, deadline)? {
            Dispatch::Reply(v) => return Ok(v),
            Dispatch::Resume(a) => a,
        };
        let Some((image, selection, package)) = self.launch.take() else {
            return self.failed_open(frame, admission, ProcessError::Rejected.into(), deadline);
        };
        let open = OrdinaryWorker::open_admitted_interactive_reviewed(
            &admission, image, &selection, true, &package, deadline,
            self.images, self.desktop, self.extensions.take(),
        );
        let cleanup = || Instant::now() + Duration::from_secs(8);
        match open {
            Ok(peer) => match self.verified(frame, admission, &peer, cleanup()) {
                Ok((value, saved)) => {
                    self.connected = Some((peer, saved));
                    Ok(value)
                }
                Err(_) => {
                    let _ = peer.close(cleanup());
                    self.wire.failure(
                        frame,
                        "unknown",
                        "unknown",
                        "Muse answered but its saved session could not be confirmed.",
                    )
                }
            },
            Err(err) => self.failed_open(frame, admission, err, cleanup()),
        }
    }
    pub fn submit(&mut self, deadline: Instant) -> Exchange<Value> {
        self.request(&self.wire.hello_request()?, deadline)?;
        let result = self.request(&self.wire.submission()?, deadline)?;
        if result["result"]["outcome"] == "applied" || self.connected.is_some() {
            return Ok(result);
        }
        Err(if result["result"]["outcome"] == "rejected" {
            ProcessError::Rejected
        } else {
            ProcessError::CleanupUnknown
        })
    }
}

#[cfg(test)]
pub(super) fn original_fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    let until = || Instant::now() + Duration::from_secs(10);
    for (choice, mode, expected) in [
        ("continue", "pending-resume", "unknown"),
        ("continue", "resume", "applied"),
        ("fresh", "", "applied"),
    ] {
        let review = OrdinaryMspReview::load(profile.clone(), project, task, until()).unwrap();
        let before: Value = serde_json::from_str(&review.source.basis.app).unwrap();
        let roots = review.source.roots.clone();
        let mut g = review.recovery_grant(choice, until()).unwrap();
        let generation = g.generation().to_owned();
        let params = g.params().to_string();
        let prior = g.prior.clone();
        retained_grant::fixture_client(
            "native-retained-session-recovery-client.mjs",
            &[&generation, &prior, &params, expected],
            |frame| {
                if frame["fixture"] == "observed-source" {
                    let after = read_closed_db(&roots, until(), |db| {
                        let app: String =
                            db.query_row("SELECT json FROM app WHERE id=1", [], |row| row.get(0))?;
                        serde_json::from_str::<Value>(&app).map_err(|_| Unsupported)
                    })
                    .unwrap()
                    .3;
                    return json!({"before":before,"after":after});
                }
                if choice == "fresh" {
                    return g.request(&frame, until()).unwrap();
                }
                match g.admit(&frame, until()).unwrap() {
                    Dispatch::Reply(v) => v,
                    Dispatch::Resume(a) => {
                        let command = a.command_id().to_owned();
                        crate::process::with_inert_interactive(
                            project,
                            task,
                            mode,
                            &command,
                            |peer| {
                                let (value, saved) = g.verified(&frame, a, peer, until()).unwrap();
                                assert_eq!(saved.session_id(), prior);
                                assert!(OrdinaryMspReview::load(
                                    profile.clone(),
                                    project,
                                    task,
                                    until()
                                )
                                .is_err());
                                let closed = peer.close(until()).unwrap();
                                assert!(closed.cleanup_confirmed);
                                value
                            },
                        )
                    }
                }
            },
        );
    }
}
