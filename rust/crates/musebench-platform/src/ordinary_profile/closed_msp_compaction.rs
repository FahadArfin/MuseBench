use super::child_receipts::DispatchProof;
use super::*;
use crate::process::{InteractiveCompaction, InteractiveMspSession};

pub struct PendingCompaction {
    target: InteractiveCompaction,
    opening: String,
    project: String,
    task: String,
    turn: String,
    command: String,
    dispatch: Arc<DispatchProof>,
}
impl PendingCompaction {
    pub fn command(&self) -> &str {
        &self.command
    }
    pub(crate) fn target(&self) -> &InteractiveCompaction {
        &self.target
    }
    pub(crate) fn opening(&self) -> &str {
        &self.opening
    }
    pub(crate) fn turn(&self) -> &str {
        &self.turn
    }
    pub(crate) fn task(&self) -> &str {
        &self.task
    }
    pub(crate) fn project(&self) -> &str {
        &self.project
    }
    pub(crate) fn claim(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
}
impl Drop for PendingCompaction {
    fn drop(&mut self) {
        self.dispatch.cancel();
    }
}
fn rows(t: &Value, key: &str, capacity: usize) -> Result<Vec<Value>> {
    match t.get(key) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(v)) if v.len() <= capacity && v.iter().all(Value::is_object) => {
            Ok(v.clone())
        }
        _ => Err(Unsupported),
    }
}
pub(super) fn interrupt_saved(task: &mut Value) -> Result<()> {
    for (field, max) in [("compactionReceipts", 20), ("contextCompactions", 30)] {
        if task.get(field).is_none() {
            continue;
        }
        let mut stored = rows(task, field, max)?;
        for r in &mut stored {
            if (field == "compactionReceipts"
                && matches!(r["status"].as_str(), Some("submitting" | "accepted")))
                || (field == "contextCompactions" && r["status"] == "in-progress")
            {
                r["status"] = json!("unknown");
                r["reason"]=json!("The connection ended before native completion was observed. No request will be replayed.");
            }
        }
        task[field] = json!(stored);
    }
    Ok(())
}
fn merge(t: &mut Value, observation: &InteractiveCompaction, at: &str) -> Result<()> {
    let v = observation.view();
    if let Some(r) = &v.receipt {
        let mut saved = rows(t, "compactionReceipts", 20)?;
        let mut hits = saved
            .iter_mut()
            .filter(|s| s["commandId"] == r["commandId"]);
        let old = hits.next().ok_or(Stale)?;
        if hits.next().is_some()
            || old["sessionId"] != r["sessionId"]
            || old["turnId"] != r["turnId"]
        {
            return Err(Stale);
        }
        if matches!(
            old["status"].as_str(),
            Some("submitting" | "accepted" | "unknown")
        ) && !(old["status"] == "unknown"
            && matches!(r["status"].as_str(), Some("submitting" | "accepted")))
            && !(old["status"] == "accepted" && r["status"] == "submitting")
        {
            let date = old["at"].clone();
            *old = r.clone();
            old["at"] = date;
        }
        t["compactionReceipts"] = json!(saved);
    }
    if !v.history.is_empty() {
        let mut saved = rows(t, "contextCompactions", 30)?;
        for item in &v.history {
            if item["sessionId"] != observation.session() {
                return Err(Stale);
            }
            if let Some(old) = saved
                .iter_mut()
                .find(|s| s["sessionId"] == item["sessionId"] && s["itemId"] == item["itemId"])
            {
                if old["turnId"] != item["turnId"]
                    || old["revision"].as_u64() >= item["revision"].as_u64()
                {
                    continue;
                }
                let date = old["at"].clone();
                *old = item.clone();
                old["at"] = date;
            } else {
                if saved.len() == 30 {
                    saved.remove(0);
                }
                let mut row = item.clone();
                row["at"] = json!(at);
                saved.push(row);
            }
        }
        t["contextCompactions"] = json!(saved);
    }
    Ok(())
}
#[cfg(test)]
pub(crate) fn fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    use crate::process::InteractiveMspEvent;
    let until = || Instant::now() + Duration::from_secs(7);
    let admission = OrdinaryMspReview::load(profile, project, task, until())
        .unwrap()
        .prepare(until())
        .unwrap();
    let opening = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "compaction", &opening, |peer| {
        let mut s = admission.confirm(peer.opened(), until()).unwrap();
        let end = until();
        let mut current = loop {
            assert!(Instant::now() < end, "no verified root terminal");
            if let Some(InteractiveMspEvent::Compaction(v)) = peer.try_event() {
                s.observe_compaction(peer, &v, until()).unwrap();
                if v.view().eligible {
                    break v;
                }
                assert!(s.begin_compaction(peer, &v, until()).is_err());
            }
            std::thread::sleep(Duration::from_millis(12));
        };
        for expected in ["compacted", "noop", "rejected", "accepted"] {
            if expected!="rejected"{current=super::public_compaction::fixture(&mut s,peer,&current,expected);continue;}
            let ticket = s.begin_compaction(peer, &current, until()).unwrap();
            let result = peer.compact_admitted(&ticket, until()).unwrap();
            assert!(peer.compact_admitted(&ticket, until()).is_err());
            assert_eq!(result.view().receipt.as_ref().unwrap()["status"], expected);
            s.observe_compaction(peer, &result, until()).unwrap();
            current = result;
        }
        assert!(s.begin_compaction(peer, &current, until()).is_err());
        s.stop_compaction(until()).unwrap();
    });
}
impl OrdinaryMspSession {
    fn compaction_owner(
        &self,
        peer: &InteractiveMspSession,
        target: &InteractiveCompaction,
        deadline: Instant,
    ) -> Result<()> {
        self.assert_current(deadline)?;
        let opened = peer.opened();
        if !target.from_peer(peer)
            || !opened.verified_binding()
            || self.opening_command != opened.command_id
            || self.id != target.session()
            || self.project_id() != opened.project
            || self.task_id() != opened.task
        {
            return Err(Stale);
        }
        Ok(())
    }
    pub fn begin_compaction(
        &mut self,
        peer: &InteractiveMspSession,
        target: &InteractiveCompaction,
        deadline: Instant,
    ) -> Result<PendingCompaction> {
        self.compaction_owner(peer, target, deadline)?;
        let turn = target.view().terminal_turn.as_deref().ok_or(Unsupported)?;
        if self.needs_recovery()
            || !target.view().eligible
            || self.owned_active_turn_id() != Some(turn)
        {
            return Err(Stale);
        }
        let command = command_uuid_v7()?;
        let session = self.id.clone();
        self.source.edit(deadline,|db,t|{
            let at:String=db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|r|r.get(0))?;
            let mut saved=rows(t,"compactionReceipts",20)?;
            if saved.iter().any(|r|matches!(r["status"].as_str(),Some("accepted"|"submitting"))){return Err(Unknown);}
            if saved.len()==20{saved.remove(0);}
            saved.push(json!({"sessionId":session,"turnId":turn,"commandId":command,"status":"submitting","at":at}));
            t["compactionReceipts"]=json!(saved);
            if let Some(d)=t.get_mut("goal").and_then(|g|g.get_mut("driver")).filter(|d|!d.is_null()){
                if !d.is_object(){return Err(Unsupported);}
                d["armed"]=json!(false);d["reason"]=json!("Manual compaction");
            }
            Ok(())
        },|_|Ok(()))?;
        Ok(PendingCompaction {
            target: target.clone(),
            opening: self.opening_command.clone(),
            project: self.project_id().into(),
            task: self.task_id().into(),
            turn: turn.into(),
            command,
            dispatch: DispatchProof::capture(self, None)?,
        })
    }
    pub fn observe_compaction(
        &mut self,
        peer: &InteractiveMspSession,
        observation: &InteractiveCompaction,
        deadline: Instant,
    ) -> Result<()> {
        self.compaction_owner(peer, observation, deadline)?;
        let v = observation.view();
        if v.receipt.is_none() && v.history.is_empty() {
            return Ok(());
        }
        self.source.edit(
            deadline,
            |db, t| {
                let at: String =
                    db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                        r.get(0)
                    })?;
                merge(t, observation, &at)
            },
            |_| Ok(()),
        )
    }
    pub fn stop_compaction(&mut self, deadline: Instant) -> Result<()> {
        self.assert_current(deadline)?;
        let before = self.task_record()?;
        let mut next = before.clone();
        interrupt_saved(&mut next)?;
        if next != before {
            self.source
                .edit(deadline, |_, t| interrupt_saved(t), |_| Ok(()))?;
        }
        Ok(())
    }
    pub fn fail_compaction(
        &mut self,
        p: &PendingCompaction,
        unsent: bool,
        deadline: Instant,
    ) -> Result<()> {
        self.assert_current(deadline)?;
        if p.opening != self.opening_command
            || p.task != self.task_id()
            || p.project != self.project_id()
        {
            return Err(Stale);
        }
        p.dispatch.cancel();
        self.source.edit(
            deadline,
            |_, t| {
                let mut saved = rows(t, "compactionReceipts", 20)?;
                let row = saved
                    .iter_mut()
                    .find(|s| {
                        s["commandId"] == p.command
                            && s["sessionId"] == p.target.session()
                            && s["turnId"] == p.turn
                    })
                    .ok_or(Stale)?;
                if row["status"] == "submitting" {
                    row["status"] = json!(if unsent { "rejected" } else { "unknown" });
                }
                t["compactionReceipts"] = json!(saved);
                Ok(())
            },
            |_| Ok(()),
        )
    }
}
