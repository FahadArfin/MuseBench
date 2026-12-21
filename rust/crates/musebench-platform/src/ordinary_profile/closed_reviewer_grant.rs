use super::super::super::restricted_wire::{Exchange, Request, RestrictedWire};
use super::*;
use crate::{
    process::{OrdinaryWorker, ProcessError, SavedTurnError, SavedTurnProgress},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct RetainedReviewerCreation {
    wire: RestrictedWire,
    source: Option<SavedReviewerRequest>,
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    done: Option<SavedExecResult>,
    #[cfg(test)]
    observed: Option<Value>,
}
impl SavedReviewerRequest {
    pub fn retained_create(
        self,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        until: Instant,
    ) -> Exchange<RetainedReviewerCreation> {
        self.verify_parent(until)
            .map_err(|_| ProcessError::Rejected)?;
        image
            .checked_application_path(selection)
            .map_err(|_| ProcessError::Rejected)?;
        let wire = RestrictedWire::new(
            "code.reviewer.create",
            "code.ordinary.restricted.reviewer-create.v1",
            &self.project,
            &self.parent,
            json!({"parentTaskId":self.parent,"projectId":self.destination["id"],"role":self.role,"question":self.question}),
        )?;
        Ok(RetainedReviewerCreation {
            wire,
            source: Some(self),
            image,
            selection: selection.into(),
            done: None,
            #[cfg(test)]
            observed: None,
        })
    }
}
impl RetainedReviewerCreation {
    pub fn generation(&self) -> &str {
        &self.wire.generation
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    pub fn request(
        &mut self,
        frame: &Value,
        cancel: &AtomicBool,
        progress: impl FnMut(SavedTurnProgress),
    ) -> Exchange<Value> {
        if let Request::Reply(r) = self.wire.admit(frame)? {
            return Ok(r);
        }
        let until = || Instant::now() + Duration::from_secs(8);
        let review = self.source.take().ok_or(ProcessError::Rejected)?;
        if cancel.load(Ordering::Acquire)
            || review.verify_parent(until()).is_err()
            || self
                .image
                .checked_application_path(&self.selection)
                .is_err()
        {
            return self.wire.failure(
                frame,
                "rejected",
                "stale",
                "The reviewed project, question, or selected Muse application changed.",
            );
        }
        let profile = review.profile.clone();
        let project = review.project.clone();
        let revision = review.revision.clone();
        let file = review.file;
        let params = &self.wire.params;
        let desired = &params["projectId"];
        let parent = &params["parentTaskId"];
        let result = match OrdinaryWorker::run_saved_reviewer(
            review,
            self.image.clone(),
            &self.selection,
            cancel,
            progress,
        ) {
            Ok(v) => v,
            Err(_) => {
                return self.wire.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The reviewer did not return a confirmed original execution receipt.",
                )
            }
        };
        if result.acceptance != "accepted" || !result.cleanup_confirmed {
            let unresolved = self.wire.failure(
                frame,
                "unknown",
                "unknown",
                "The reviewer input or process cleanup could not be confirmed.",
            );
            self.done = Some(result);
            return unresolved;
        }
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| ProcessError::Rejected)?;
        let proof = read_closed_db(&roots, until(), |db| {
            let raw:Option<(String,String,String)>=db.query_row("SELECT c.json,p.json,e.json FROM execution_receipts e JOIN tasks c ON c.id=e.task_id JOIN tasks p ON p.id=?2 JOIN app a ON a.id=1 WHERE e.id=?1 AND json_extract(a.json,'$.task')=json(c.json) AND json_extract(a.json,'$.activeProject.id')=?3 AND length(CAST(c.json AS BLOB))<=?4 AND length(CAST(p.json AS BLOB))<=?4 AND length(CAST(e.json AS BLOB))<=?4",
                params![result.prompt_id,parent.as_str(),desired.as_str(),MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            let (child, parent_row, receipt) = raw.ok_or(Stale)?;
            let c = json_value(&child)?;
            let p = json_value(&parent_row)?;
            let e = json_value(&receipt)?;
            let contract = &c["reviewContract"];
            // A stop signal can race normal completion. Only publish the
            // terminal state shared by this child, run and cleanup receipt.
            let mut runs = c["runs"].as_array().ok_or(Stale)?.iter()
                .filter(|run| run["id"] == result.prompt_id);
            let run = runs.next().ok_or(Stale)?;
            if p["id"] != *parent || p["projectId"] != project
                || c["projectId"] != *desired
                || c["id"] == *parent
                || runs.next().is_some() || run["promptId"] != result.prompt_id
                || run["status"] != result.result
                || !p["reviewChildren"]
                    .as_array()
                    .is_some_and(|v| v.iter().filter(|x| **x == c["id"]).count() == 1)
                || contract["parentTaskId"] != *parent
                || contract["parentProjectId"] != project
                || contract["role"] != params["role"]
                || contract["question"] != params["question"]
                || contract["sourceRevision"] != revision
                || e["taskId"] != c["id"]
                || e["id"] != result.prompt_id
                || e["acceptance"] != "accepted"
                || e["phase"] != "settled" || e["cleanup"] != "confirmed"
                || e["result"] != result.result
                || !matches!(result.result.as_str(), "cancelled" | "completed" | "failed")
            {
                return Err(Stale);
            }
            let value = json!({"taskId":c["id"],"parentTaskId":parent,"sourceRevision":revision,"receiptId":result.prompt_id,"acceptance":"accepted"});
            #[cfg(test)]
            {
                let mut original = c;
                original["executionReceipts"] = json!([e]);
                self.observed = Some(original);
            }
            Ok(value)
        });
        self.done = Some(result);
        match proof {
            Ok((id, _, epoch, value)) if id == file => self.wire.applied(frame, epoch, value),
            _ => self.wire.failure(
                frame,
                "unknown",
                "unknown",
                "The original reviewer task and its execution receipt could not be matched.",
            ),
        }
    }
    pub fn submit(
        mut self,
        cancel: &AtomicBool,
        mut progress: impl FnMut(SavedTurnProgress),
    ) -> std::result::Result<SavedExecResult, SavedTurnError> {
        let hello = self
            .wire
            .hello_request()
            .map_err(|_| SavedTurnError::Invalid)?;
        self.request(&hello, cancel, &mut progress)
            .map_err(|_| SavedTurnError::Invalid)?;
        let frame = self
            .wire
            .submission()
            .map_err(|_| SavedTurnError::Invalid)?;
        let r = self
            .request(&frame, cancel, progress)
            .map_err(|_| SavedTurnError::Unconfirmed)?;
        if r["result"]["outcome"] == "applied" {
            return self.done.take().ok_or(SavedTurnError::Unconfirmed);
        }
        Err(if r["result"]["outcome"] == "rejected" {
            SavedTurnError::Stale
        } else {
            SavedTurnError::Unconfirmed
        })
    }
}

#[cfg(test)]
impl SavedReviewerRequest {
    pub(crate) fn original_public_fixture(
        self,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        mut progress: impl FnMut(SavedTurnProgress),
    ) -> SavedExecResult {
        let roots = OrdinarySourceRoots::prepare(self.profile.clone()).unwrap();
        let before = read_closed_db(&roots, Instant::now() + Duration::from_secs(8), |db| {
            let (app, _) = parent_rows(&roots, db, &self.project, &self.parent)?;
            Ok(json!({"task":app["task"],"tasks":app["tasks"]}))
        })
        .unwrap()
        .3;
        let revision = self.revision.clone();
        let mut service = self
            .retained_create(image, selection, Instant::now() + Duration::from_secs(8))
            .unwrap();
        let generation = service.generation().to_owned();
        let params = service.wire.params.to_string();
        let details = json!({"sourceRevision":revision}).to_string();
        super::super::super::msp_session::retained_grant::fixture_client(
            "native-restricted-reviewer-client.mjs",
            &[&generation, "code.reviewer.create", &details, &params],
            |wire| {
                if wire == json!({"fixture":"observed-source"}) {
                    json!({"before":before,"after":{"projects":[],"task":service.observed}})
                } else {
                    service.request(&wire, cancel, &mut progress).unwrap()
                }
            },
        );
        service.done.unwrap()
    }
}
