use super::super::super::restricted_wire::{Exchange, Request, RestrictedWire};
use super::*;
use crate::process::ProcessError;

pub struct ReviewedReviewerStop {
    roots: OrdinarySourceRoots,
    project: String,
    parent: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    ids: Vec<String>,
    wire: RestrictedWire,
}
fn children(value: &Value) -> Result<&[Value]> {
    if value.is_null() { return Ok(&[]); }
    value.as_array().filter(|v| v.len() <= 3).map(Vec::as_slice).ok_or(Unsupported)
}
fn stopped(db: &Connection, project: &str, parent: &str) -> Result<Vec<String>> {
    current_schema(db)?;
    if !ledger_idle(db)? { return Err(Unsupported); }
    let row:Option<String>=db.query_row("SELECT t.json FROM tasks t JOIN app a ON a.id=1 WHERE t.id=? AND json_extract(t.json,'$.projectId')=? AND json_extract(a.json,'$.task')=json(t.json) AND json_extract(a.json,'$.activeProject.id')=? AND length(CAST(t.json AS BLOB))<=?",params![parent,project,project,MEMBERS_LIMIT],|r|r.get(0)).optional()?;
    let p = json_value(&row.ok_or(Stale)?)?;
    if p["id"] != parent || !p["reviewContract"].is_null() || p["runtimeBusy"] == true {
        return Err(Stale);
    }
    let ids = children(&p["reviewChildren"])?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for child in ids {
        let id = child.as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
        if id == parent || !seen.insert(id) {
            return Err(Unsupported);
        }
        let valid:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks c JOIN app a ON a.id=1 WHERE c.id=?1 AND json_extract(c.json,'$.reviewContract.parentTaskId')=?2 AND json_extract(c.json,'$.reviewContract.parentProjectId')=?3
          AND json_extract(c.json,'$.id')=c.id AND json_extract(c.json,'$.mode')='muse'
          AND json_extract(c.json,'$.runtimeBusy') IS NOT 1 AND coalesce(json_extract(c.json,'$.nativeSession.status'),'') IN ('','ready')
          AND EXISTS(SELECT 1 FROM json_each(a.json,'$.tasks') v WHERE json_extract(v.value,'$.id')=c.id
              AND json_extract(v.value,'$.projectId')=json_extract(c.json,'$.projectId') AND json_extract(v.value,'$.runtimeBusy') IS NOT 1)
          AND EXISTS(SELECT 1 FROM execution_receipts e WHERE e.task_id=c.id)
          AND NOT EXISTS(SELECT 1 FROM execution_receipts e WHERE e.task_id=c.id AND (json_extract(e.json,'$.phase') IS NOT 'settled'
              OR json_extract(e.json,'$.id') IS NOT e.id OR json_extract(e.json,'$.taskId') IS NOT c.id
              OR json_extract(e.json,'$.cleanup') IS NOT 'confirmed'
              OR coalesce(json_extract(e.json,'$.result'),'') NOT IN ('completed','cancelled','failed','rejected')))
          AND NOT EXISTS(SELECT 1 FROM json_each(c.json,'$.runs') r WHERE coalesce(json_extract(r.value,'$.status'),'') NOT IN ('completed','cancelled','failed','interrupted')))",
          params![id,parent,project],|r|r.get(0))?;
        if !valid {
            return Err(Unsupported);
        }
        out.push(id.to_owned());
    }
    Ok(out)
}

#[cfg(test)]
#[test]
fn empty_reviewer_children_are_distinct_from_invalid_state() {
    assert!(children(&Value::Null).unwrap().is_empty());
    assert!(children(&json!([])).unwrap().is_empty());
    assert_eq!(children(&json!(["one"])).unwrap().len(), 1);
    assert!(children(&json!({})).is_err());
    assert!(children(&json!([1, 2, 3, 4])).is_err());
}
impl ReviewedReviewerStop {
    pub fn review(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        parent: &str,
        until: Instant,
    ) -> Exchange<Self> {
        Self::inspect(profile, project, parent, until)?.ok_or(ProcessError::Rejected)
    }
    /// An empty result means the selected, idle parent has no recorded reviewer children.
    /// Errors do not establish absence and must not be presented as an empty result.
    pub fn inspect(
        profile: Arc<OrdinaryProfile>, project: &str, parent: &str, until: Instant,
    ) -> Exchange<Option<Self>> {
        if !valid_id(project) || !valid_id(parent) {
            return Err(ProcessError::Rejected);
        }
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| ProcessError::Rejected)?;
        no_pending_session_open(&roots).map_err(|_| ProcessError::Rejected)?;
        let _job = super::super::super::exec_turn::offline_slot(&roots)
            .map_err(|_| ProcessError::Rejected)?;
        let (file, stamp, epoch, ids) =
            read_closed_db(&roots, until, |db| stopped(db, project, parent))
                .map_err(|_| ProcessError::Rejected)?;
        if ids.is_empty() { return Ok(None); }
        let wire = RestrictedWire::new(
            "code.reviewer.cancel",
            "code.ordinary.restricted.reviewer-cancel.v1",
            project,
            parent,
            json!({}),
        )?;
        Ok(Some(Self {
            roots,
            project: project.to_owned(),
            parent: parent.to_owned(),
            file,
            stamp,
            epoch,
            ids,
            wire,
        }))
    }
    pub fn generation(&self) -> &str {
        &self.wire.generation
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    pub fn reviewers(&self) -> &[String] {
        &self.ids
    }
    pub fn request(&mut self, frame: &Value, until: Instant) -> Exchange<Value> {
        if let Request::Reply(r) = self.wire.admit(frame)? {
            return Ok(r);
        }
        let proof = (|| -> Result<_> {
            no_pending_session_open(&self.roots)?;
            let job = super::super::super::exec_turn::offline_slot(&self.roots)?;
            let state = read_closed_db(&self.roots, until, |db| {
                stopped(db, &self.project, &self.parent)
            })?;
            Ok((job, state))
        })();
        let Ok((_job, (file, stamp, epoch, ids))) = proof else {
            return self.wire.failure(
                frame,
                "rejected",
                "unavailable",
                "A reviewer is active or its cleanup needs review.",
            );
        };
        if file != self.file || stamp != self.stamp || epoch != self.epoch || ids != self.ids {
            return self.wire.failure(
                frame,
                "rejected",
                "stale",
                "The parent or its reviewed children changed.",
            );
        }
        self.wire.applied(
            frame,
            epoch,
            json!({"taskId":self.parent,"reviewerTaskIds":ids,"stopped":true}),
        )
    }
    pub fn submit(mut self, until: Instant) -> Exchange<usize> {
        self.request(&self.wire.hello_request()?, until)?;
        let r = self.request(&self.wire.submission()?, until)?;
        if r["result"]["outcome"] != "applied" {
            return Err(ProcessError::Rejected);
        }
        Ok(self.ids.len())
    }
}

#[cfg(test)]
impl ReviewedReviewerStop {
    pub(crate) fn original_public_fixture(&mut self) {
        let until = || Instant::now() + Duration::from_secs(8);
        let snapshot = |svc: &Self| {
            read_closed_db(&svc.roots, until(), |db| {
                let raw: String =
                    db.query_row("SELECT json FROM app WHERE id=1", [], |r| r.get(0))?;
                let a = json_value(&raw)?;
                Ok(json!({"projects":a["projects"],"task":a["task"],"tasks":a["tasks"]}))
            })
            .unwrap()
            .3
        };
        let generation = self.generation().to_owned();
        let params = self.wire.params.to_string();
        let details = json!({"reviewerIds":self.ids}).to_string();
        let before = snapshot(self);
        super::super::super::msp_session::retained_grant::fixture_client(
            "native-restricted-reviewer-client.mjs",
            &[&generation, "code.reviewer.cancel", &details, &params],
            |wire| {
                if wire == json!({"fixture":"observed-source"}) {
                    json!({"before":before,"after":snapshot(self)})
                } else {
                    self.request(&wire, until()).unwrap()
                }
            },
        );
    }
}
