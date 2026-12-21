use super::child_receipts::{ChildDispatchToken, DispatchProof};
use super::super::prompt_media::PromptMedia;
use super::*;
use crate::process::{
    InteractiveMspSession, InteractiveReadStatus, InteractiveSteeringReceipt, InteractiveTurnOwner,
};
mod context {
    include!("closed_msp_steering_context.rs");
}
mod annotations {
    include!("closed_msp_steering_annotations.rs");
}

#[derive(Clone, Debug)]
pub struct SavedSteeringReceipt {
    pub command_id: String,
    pub turn_id: String,
    pub text: String,
    pub at: String,
    pub status: String,
}
#[derive(Clone, Debug)]
pub struct SteeringQueueHead {
    pub id: String,
    pub text: String,
    pub revision: u64,
    pub files: Vec<String>,
    pub image_names: Vec<String>,
    pub annotation_pages: Vec<String>,
    pub prepared: String,
    pub source_revision: Option<String>,
}
pub struct SteeringReview {
    pub(super) root_turn: String,
    pub turn_id: String,
    pub queue_head: Option<SteeringQueueHead>,
    position: usize,
    choices: Vec<(usize, SteeringQueueHead)>,
    pub can_steer: bool,
    pub receipts: Vec<SavedSteeringReceipt>,
    command: String,
    epoch: u64,
    head: Option<Value>,
    reviewed_input: Option<(String, Option<String>)>,
    reviewed_images: Vec<(String, String)>,
    annotated: Option<Arc<annotations::Correction>>,
}
impl SteeringReview {
    pub fn queue_choices(&self) -> impl Iterator<Item = (usize, &SteeringQueueHead)> {
        self.choices.iter().map(|(index, row)| (*index, row))
    }
    pub fn queue_position(&self) -> usize { self.position }
}
pub enum SteeringSource {
    Correction(String),
    ReviewedAnnotations,
    QueueHead,
}
pub struct PendingSteering {
    owner: InteractiveTurnOwner,
    opening: String,
    project: String,
    task: String,
    session: String,
    turn: String,
    root_turn: String,
    prompt: String,
    command: String,
    text: String,
    wire: String,
    pictures: Arc<[(String, String)]>,
    head: Option<Value>,
    position: usize,
    attachments: Value,
    annotated: Option<Arc<annotations::Correction>>,
    dispatch: Arc<DispatchProof>,
}
impl PendingSteering {
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn turn_id(&self) -> &str {
        &self.turn
    }
    pub fn session_id(&self) -> &str {
        &self.session
    }
    pub(crate) fn opening_command(&self) -> &str {
        &self.opening
    }
    pub(crate) fn wire_text(&self) -> &str {
        &self.wire
    }
    pub(crate) fn pictures(&self) -> &Arc<[(String, String)]> {
        &self.pictures
    }
    pub(crate) fn actor_owner(&self) -> &InteractiveTurnOwner {
        &self.owner
    }
    pub(crate) fn take_dispatch_token(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
}
impl Drop for PendingSteering {
    fn drop(&mut self) {
        self.dispatch.cancel();
    }
}
fn valid_text(s: &str) -> bool {
    !s.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
        .is_empty()
        && s.encode_utf16().count() <= 16000
        && !s.contains('\0')
}
fn source_rows(task: &Value) -> Result<&[Value]> {
    let rows = task
        .get("steeringReceipts")
        .map(|v| v.as_array().map(Vec::as_slice).ok_or(Unsupported))
        .transpose()?
        .unwrap_or_default();
    if rows.len() > 20
        || rows.iter().any(|r| {
            ["commandId", "turnId", "status", "text", "at"]
                .iter()
                .any(|k| r[*k].as_str().is_none())
                || r["text"].as_str().unwrap().encode_utf16().count() > 16000
        })
    {
        return Err(Unsupported);
    }
    Ok(rows)
}
fn projected(v: &Value) -> SavedSteeringReceipt {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    SavedSteeringReceipt {
        command_id: s("commandId"),
        turn_id: s("turnId"),
        status: s("status"),
        text: s("text"),
        at: s("at"),
    }
}
fn head_info(v: &Value) -> Option<SteeringQueueHead> {
    let text = v["text"].as_str()?.to_owned();
    let revision = v.get("revision").map_or(Some(0), Value::as_u64)?;
    if !valid_text(&text)
        || revision > 9_007_199_254_740_991
        || !(v["mode"].is_null() || v["mode"] == "chat")
        || !(v["delivery"].is_null() || v["delivery"] == "ready")
        || ["workflow", "handoff", "recentContext"]
            .iter()
            .any(|k| !v[*k].is_null() && v[*k] != false)
        || !v["requiredChecks"].is_null() && !v["requiredChecks"].as_array().is_some_and(Vec::is_empty)
    {
        return None;
    }
    let files = v
        .get("files")
        .map(|v| {
            v.as_array().and_then(|l| {
                l.iter()
                    .map(|f| Some(f["path"].as_str()?.to_owned()))
                    .collect::<Option<Vec<_>>>()
            })
        })
        .unwrap_or(Some(Vec::new()))?;
    let media = PromptMedia::read(v).ok()?;
    let names = |list: &Value, key: &str| list.as_array()?.iter()
        .map(|item| item[key].as_str().map(str::to_owned)).collect::<Option<Vec<_>>>();
    Some(SteeringQueueHead {
        id: v["id"].as_str().filter(|id| valid_id(id))?.into(),
        text,
        revision,
        files,
        image_names: names(&media.images, "name")?,
        annotation_pages: names(&media.annotations, "page")?,
        prepared: String::new(),
        source_revision: None,
    })
}
fn pending_matches(task: &Value, item: &Value) -> bool {
    task["steeringReceipts"]
        .as_array()
        .and_then(|r| r.last())
        .is_some_and(|r| {
            r["status"] == "submitting"
                && r["commandId"].as_str().is_some_and(uuid_v7)
                && r["text"] == item["text"]
                && task["runs"].as_array().is_some_and(|rs| {
                    rs.iter()
                        .any(|p| p["runId"] == r["turnId"] && p["promptId"] == p["id"])
                })
        })
}
pub(super) fn queue_safe(task: &Value, rows: &[Value]) -> bool {
    let mut sending = rows.iter().filter(|row| row["delivery"] == "sending");
    let Some(item) = sending.next() else { return true; };
    sending.next().is_none() && rows.len() <= 5 && pending_matches(task, item)
        && item["id"].as_str().is_some_and(valid_id)
        && rows.iter().filter(|r| r["id"] == item["id"]).count() == 1
}
pub(super) fn interrupt_saved(task: &mut Value) -> Result<()> {
    let entries = task["promptQueue"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !queue_safe(task, entries) { return Err(Unsupported); }
    if let Some(index) = entries.iter().position(|r| r["delivery"] == "sending") {
        task["promptQueue"][index]["delivery"] = json!("unknown");
        task["queuePaused"] = json!(true);
        task["queueHold"] = json!(true);
        task["queueError"] =
            json!("The app restarted before the steering acknowledgement was confirmed.");
    }
    if let Some(rows) = task["steeringReceipts"].as_array_mut() {
        for r in rows {
            if r["status"] == "submitting" && r["commandId"].as_str().is_some_and(uuid_v7) {
                r["status"] = json!("unknown");
            }
        }
    }
    Ok(())
}
impl OrdinaryMspSession {
    pub fn saved_steering_receipts(&self, deadline: Instant) -> Result<Vec<SavedSteeringReceipt>> {
        self.assert_current(deadline)?;
        Ok(source_rows(&self.task_record()?)?
            .iter()
            .map(projected)
            .collect())
    }
    pub fn review_steering(
        &self,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Result<SteeringReview> {
        let review = self.steering_base(peer, 0, deadline)?;
        self.prepare_steering(review, deadline)
    }
    /// Prepare only the selected row, even when the first row has attachments.
    pub fn review_live_queued_prompt(
        &self, peer: &InteractiveMspSession, root: &str,
        snapshot: &crate::ordinary_profile::SavedQueue, index: usize, deadline: Instant,
    ) -> Result<SteeringReview> {
        let (queue, ready) = self.live_prompt_queue(peer, root, deadline)?;
        if !snapshot.same_review(&queue) || !ready.get(index).copied().unwrap_or(false) {
            return Err(Stale);
        }
        let prior = self.steering_base(peer, index, deadline)?;
        self.review_queued_steering(peer, &prior, index, deadline)
    }
    /// Re-open the exact selected item on the original foreground turn. Only its
    /// approved source files get read, leaving every other queued prompt untouched.
    pub fn review_queued_steering(
        &self, peer: &InteractiveMspSession, prior: &SteeringReview, position: usize, deadline: Instant,
    ) -> Result<SteeringReview> {
        let selected = prior.choices.iter().find(|(i, _)| *i == position).ok_or(Stale)?;
        let review = self.steering_base(peer, position, deadline)?;
        let current = review.queue_head.as_ref().ok_or(Stale)?;
        if !review.can_steer || prior.command != review.command || prior.epoch != review.epoch
            || prior.turn_id != review.turn_id || prior.root_turn != review.root_turn
            || current.id != selected.1.id || current.revision != selected.1.revision
            || current.text != selected.1.text || current.files != selected.1.files {
            return Err(Stale);
        }
        let review = self.prepare_steering(review, deadline)?;
        if review.queue_head.is_none() { return Err(Unsupported); }
        Ok(review)
    }
    fn prepare_steering(&self, mut review: SteeringReview, deadline: Instant) -> Result<SteeringReview> {
        if let Some((row, head)) = review.head.as_ref().zip(review.queue_head.as_mut()) {
            match context::queue_input(&self.source, &self.task_record()?, row, deadline) {
                Ok(prepared) => {
                    review.reviewed_images = prepared.fingerprints();
                    let context::Prepared { wire, revision, .. } = prepared;
                    head.prepared = wire.clone();
                    head.source_revision = revision.clone();
                    review.reviewed_input = Some((wire, revision));
                }
                Err(Unsupported | Stale) => {
                    review.queue_head = None;
                    let position = review.position;
                    review.choices.retain(|(i, _)| *i != position);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(review)
    }
    pub(super) fn steering_base(
        &self,
        peer: &InteractiveMspSession,
        position: usize,
        deadline: Instant,
    ) -> Result<SteeringReview> {
        self.assert_current(deadline)?;
        let root = self.owned_active_turn_id().ok_or(Unsupported)?;
        if self.needs_recovery()
            || !peer.opened().verified_binding()
            || peer.opened().command_id != self.opening_command
        {
            return Err(Stale);
        }
        let live = peer.pending_requests(deadline).map_err(|_| Stale)?;
        let turn = live.foreground_for(root).ok_or(Stale)?;
        if live.awaiting != 0
            || !live.requests.is_empty()
        {
            return Err(Stale);
        }
        let task = self.task_record()?;
        let rows = source_rows(&task)?;
        let can_steer = !rows.iter().any(|r| {
            r["turnId"] == turn && matches!(r["status"].as_str(), Some("unknown" | "submitting"))
        });
        let queue = task["promptQueue"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut ids = BTreeSet::new();
        let queue_ok = queue.len() <= 5
            && serde_json::to_vec(queue).is_ok_and(|bytes| bytes.len() <= 512 * 1024)
            && queue.iter().all(|r| r["delivery"] != "sending"
                && r["id"].as_str().is_some_and(|id| valid_id(id) && ids.insert(id)));
        let choices = if queue_ok {
            queue.iter().enumerate().filter_map(|(i,r)| head_info(r).map(|item| (i,item))).collect()
        } else { Vec::new() };
        let head = queue.get(position).filter(|_| queue_ok).cloned();
        Ok(SteeringReview {
            can_steer,
            root_turn: root.to_owned(),
            reviewed_input: None,
            reviewed_images: Vec::new(),
            annotated: None,
            turn_id: turn.into(),
            queue_head: head.as_ref().and_then(head_info),
            position,
            choices,
            receipts: rows.iter().map(projected).collect(),
            command: self.opening_command.clone(),
            epoch: self.source.epoch,
            head,
        })
    }
    pub fn begin_steering(
        &mut self,
        peer: &InteractiveMspSession,
        review: &SteeringReview,
        input: SteeringSource,
        deadline: Instant,
    ) -> Result<PendingSteering> {
        let current = self.steering_base(peer, review.position, deadline)?;
        if !current.can_steer {
            return Err(Unknown);
        }
        if current.command != review.command
            || current.epoch != review.epoch
            || current.turn_id != review.turn_id
            || current.root_turn != review.root_turn
            || current.head != review.head
        {
            return Err(Stale);
        }
        let task = self.task_record()?;
        let owner = self.restored_turn.as_ref().ok_or(Stale)?;
        let prompt = owner.prompt.clone();
        let command = command_uuid_v7()?;
        let mut annotated = None;
        let (text, wire, head, sources, fence, pictures) = match input {
            SteeringSource::Correction(text) => {
                if !valid_text(&text) {
                    return Err(Unsupported);
                }
                (text.clone(), text, None, json!([]), None, Arc::<[(String, String)]>::from([]))
            }
            SteeringSource::ReviewedAnnotations => {
                let reviewed = review.annotated.as_ref().ok_or(Stale)?;
                let prepared = annotations::prepare(
                    &self.source, &task, &current.turn_id, &reviewed.input, deadline,
                )?;
                if &prepared != reviewed.as_ref() {
                    return Err(Stale);
                }
                let fence = reviewed.fence(&self.source);
                annotated = Some(reviewed.clone());
                (prepared.text, prepared.wire, None, json!([]), Some(fence), Arc::<[(String, String)]>::from([]))
            }
            SteeringSource::QueueHead => {
                let row = current.head.ok_or(Stale)?;
                let head = head_info(&row).ok_or(Unsupported)?;
                let prepared = context::queue_input(&self.source, &task, &row, deadline)?;
                if prepared.fingerprints() != review.reviewed_images { return Err(Stale); }
                let context::Prepared { wire, attachments: sources, revision, fence, pictures } = prepared;
                if !review
                    .reviewed_input
                    .as_ref()
                    .is_some_and(|(before, source)| before == &wire && source == &revision)
                    || !review.queue_head.as_ref().is_some_and(|h| {
                        h.id == head.id
                            && h.revision == head.revision
                            && h.text == head.text
                            && h.prepared == wire
                            && h.source_revision == revision
                            && h.files == head.files
                            && h.image_names == head.image_names
                            && h.annotation_pages == head.annotation_pages
                    })
                {
                    return Err(Stale);
                }
                (head.text, wire, Some(row), sources, fence, pictures)
            }
        };
        self.source.edit(deadline,|db,t|{
            if let Some(correction) = &annotated {
                correction.check_draft(db)?;
            }
            let mut rows=source_rows(t)?.to_vec();
            if rows.len()==20 {
                if !matches!(rows[0]["status"].as_str(),Some("accepted"|"rejected")){return Err(Unsupported);}
                rows.remove(0);
            }
            let at:String=db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|r|r.get(0))?;
            rows.push(json!({"commandId":command,"turnId":current.turn_id,"status":"submitting","text":text,"at":at}));
            t["steeringReceipts"]=Value::Array(rows);
            if let Some(original)=&head{
                if t["promptQueue"].get(review.position)!=Some(original){return Err(Stale);}
                t["promptQueue"][review.position]["delivery"]=json!("sending");
            }
            Ok(())
        },|_|Ok(()))?;
        let dispatch = DispatchProof::capture_with_source(self, fence)?;
        Ok(PendingSteering {
            owner: peer.turn_owner(),
            opening: self.opening_command.clone(),
            project: self.project_id().into(),
            task: self.task_id().into(),
            session: self.session_id().into(),
            turn: current.turn_id,
            root_turn: current.root_turn,
            prompt,
            command,
            text,
            wire,
            pictures,
            head,
            position: review.position,
            attachments: sources,
            annotated,
            dispatch,
        })
    }
    pub fn finish_steering(
        &mut self,
        pending: &PendingSteering,
        reply: &InteractiveSteeringReceipt,
        deadline: Instant,
    ) -> Result<()> {
        if !reply.matches_steering(pending) {
            return Err(Stale);
        }
        let status = match reply.status() {
            InteractiveReadStatus::Accepted => "accepted",
            InteractiveReadStatus::Rejected => "rejected",
            InteractiveReadStatus::Unconfirmed => "unknown",
        };
        self.record_steering(pending, status, deadline)
    }
    pub fn abandon_steering(&mut self, pending: &PendingSteering, deadline: Instant) -> Result<()> {
        self.record_steering(pending, "unknown", deadline)
    }
    fn record_steering(
        &mut self,
        p: &PendingSteering,
        status: &str,
        deadline: Instant,
    ) -> Result<()> {
        p.dispatch.cancel();
        if self.opening_command != p.opening
            || self.task_id() != p.task
            || self.project_id() != p.project
            || self.id != p.session
            || self.owned_active_turn_id() != Some(&p.root_turn)
        {
            return Err(Stale);
        }
        self.assert_current(deadline)?;
        self.source.edit_with_app(deadline,|db,t,app|{
            let mut rows=source_rows(t)?.to_vec();
            let mut found=rows.iter_mut().filter(|r|r["commandId"]==p.command);
            let row=found.next().ok_or(Stale)?;
            if found.next().is_some()||row["turnId"]!=p.turn||row["text"]!=p.text{return Err(Stale);}
            if row["status"]==status{return Ok(());}
            if !matches!(row["status"].as_str(),Some("submitting"|"unknown")){return Err(Stale);}
            let at:String=db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|r|r.get(0))?;
            row["at"]=json!(at);row["status"]=json!(status);
            t["steeringReceipts"]=Value::Array(rows);
            if let Some(head)=&p.head{
                let queue=t["promptQueue"].as_array_mut().ok_or(Stale)?;
                let item=queue.get_mut(p.position).ok_or(Stale)?;
                let mut expected=head.clone();expected["delivery"]=item["delivery"].clone();
                if !matches!(item["delivery"].as_str(),Some("sending"|"unknown"))||expected!=*item{return Err(Stale);}
                if status=="accepted"{queue.remove(p.position);t["queueError"]=Value::Null;}else{
                    item["delivery"]=json!(if status=="rejected"{"ready"}else{"unknown"});t["queuePaused"]=json!(true);t["queueHold"]=json!(true);
                    t["queueError"]=json!(if status=="rejected"{"Muse rejected the queued correction."}else{"Steering acknowledgement could not be verified."});
                }
            }
            if status=="accepted"{
                let id=journal::uuid(db)?;
                let mut message=json!({"id":id,"text":p.text,"role":"user","annotations":[],"at":at,"turnId":p.prompt});
                if let Some(head)=&p.head{
                    let media = PromptMedia::read(head)?;
                    message["files"]=head.get("files").cloned().unwrap_or_else(||json!([]));
                    message["images"]=media.images;
                    message["annotations"]=media.annotations;
                    message["sources"]=p.attachments.clone();
                }else if let Some(correction) = &p.annotated {
                    message["annotations"] = correction.annotations.clone();
                    correction.consume_if_unchanged(db, app)?;
                }else{
                    let key=format!("{}:{}",p.project,p.task);
                    remove_matching_draft(db,app,&key,&p.text)?;
                }
                super::super::exec_turn::append_steering_user(db,t,message,&p.text)?;
            }
            Ok(())
        },|_|Ok(()))
    }
}
fn remove_matching_draft(db: &Connection, app: &mut Value, key: &str, text: &str) -> Result<()> {
    let draft:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM code_drafts WHERE draft_key=?1",params![key,DRAFT_LIMIT],|r|r.get(0)).optional()?;
    let Some(raw) = draft else { return Ok(()) };
    let raw = raw.ok_or(Unsupported)?;
    let d: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    let empty = |key: &str| {
        d.get(key)
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
    };
    if d["text"] != text
        || d.get("mode").is_some_and(|v| v != "chat")
        || !["files", "images", "annotations"].iter().all(|k| empty(k))
    {
        return Ok(());
    }
    if let Some(mirrored) = app["drafts"].get(key) {
        if *mirrored != d {
            return Err(Stale);
        }
    }
    if db.execute(
        "DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2",
        params![key, raw],
    )? != 1
    {
        return Err(Stale);
    }
    app["drafts"]
        .as_object_mut()
        .ok_or(Unsupported)?
        .remove(key);
    Ok(())
}

#[cfg(test)]
mod tests {
    include!("closed_msp_steering_test.rs");
}
#[cfg(test)]
pub(crate) use self::tests::fixture;
