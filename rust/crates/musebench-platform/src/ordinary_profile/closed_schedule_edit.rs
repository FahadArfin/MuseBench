use super::*;

fn trimmed(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

fn next_edit_revision(value: &Value) -> Result<i64> {
    value["revision"].as_u64().and_then(|r| r.checked_add(1))
        .filter(|r| *r < 9_007_199_254_740_991).and_then(|r| i64::try_from(r).ok()).ok_or(Unsupported)
}

#[cfg(test)]
#[test]
fn schedule_edit_rejects_revision_exhaustion() {
    assert_eq!(next_edit_revision(&json!({"revision": 1})).unwrap(), 2);
    assert!(next_edit_revision(&json!({"revision": 9_007_199_254_740_990u64})).is_err());
    assert!(next_edit_revision(&json!({"revision": u64::MAX})).is_err());
}

impl OrdinarySavedSchedules {
    pub fn spec(&self, index: usize) -> Option<&ScheduleSpec> {
        self.rows.get(index).map(|row| &row.spec)
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn project_root(&self) -> &str {
        &self.root
    }

    /// Match the entire verified row, including its ID and revision. Titles
    /// can repeat and editing a title can change the display order.
    pub fn saved_index(&self, saved: [u8; 32]) -> Option<usize> {
        self.rows.iter().position(|row| row.digest == saved)
    }

    /// Persist the same paused row the original schedule editor writes. This
    /// never grants execution, creates a task, submits a prompt or resets prior attempts.
    pub fn save(&self, index: Option<usize>, spec: &ScheduleSpec, deadline: Instant) -> Result<()> {
        self.save_for_review(index, spec, deadline).map(|_| ())
    }

    /// Save paused and return a fingerprint for locating the exact saved
    /// revision after reloading the selected project's schedules.
    pub fn save_for_review(
        &self,
        index: Option<usize>,
        spec: &ScheduleSpec,
        deadline: Instant,
    ) -> Result<[u8; 32]> {
        if !valid_schedule_spec(spec) || spec.project_id != self.project {
            return Err(Unsupported);
        }
        let mut spec = spec.clone();
        spec.title = trimmed(&spec.title).to_owned();
        spec.prompt = trimmed(&spec.prompt).to_owned();
        if spec.title.is_empty() || spec.prompt.is_empty() {
            return Err(Unsupported);
        }
        let original = index.map(|i| self.rows.get(i).ok_or(Stale)).transpose()?;
        if original.is_some_and(|r| r.interrupted) {
            return Err(Unsupported);
        }
        let identity = folder_identity(&self.roots, &self.workspace, &self.root)?;
        let load = |db: &Connection, id: &str| -> Result<Option<String>> {
            Ok(db.query_row("SELECT json FROM code_schedules WHERE id=?1 AND length(CAST(json AS BLOB))<=262144",[id],|r|r.get(0)).optional()?)
        };
        let ((id, expected), new_epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if selection(db, &self.project, self.task.as_deref())?
                    != (self.root.clone(), self.app_digest)
                {
                    return Err(Stale);
                }
                let now: String =
                    db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                        r.get(0)
                    })?;
                if instant(db, &json!(&spec.start_at))?.is_none() || spec.start_at <= now {
                    return Err(Unsupported);
                }
                let json_spec = serde_json::to_string(&spec).map_err(|_| Unsupported)?;
                const REASON: &str = "Saved paused. Review and enable to authorize runs.";
                let (id, next) = match original {
                    Some(row) => {
                        let old = load(db, &row.id)?.ok_or(Stale)?;
                        if <[u8; 32]>::from(Sha256::digest(old.as_bytes())) != row.digest {
                            return Err(Stale);
                        }
                        let value: Value = serde_json::from_str(&old).map_err(|_| Unsupported)?;
                        if !value["active"].is_null()
                            || value["root"] != self.root
                            || !(identity.matches(&value["rootIdentity"])
                                || (row.template && imported_template(
                                    db, &row.id, &self.project, &self.root, &value,
                                )?))
                            || value["spec"]["projectId"] != self.project
                        {
                            return Err(Stale);
                        }
                        let parsed = parse_row(db, &row.id, &old, &value)?;
                        if parsed.interrupted {
                            return Err(Unsupported);
                        }
                        let revision = next_edit_revision(&value)?;
                        let next = if row.template {
                            // Bind only the currently held managed folder. Drop
                            // every field apart from the reviewed schedule data.
                            json!({"id":row.id,"revision":revision,"spec":spec,"root":self.root,
                                "rootIdentity":identity.original_desktop,"enabled":false,
                                "nextAt":spec.start_at,"attempts":0,"active":null,"history":[],
                                "outcomes":0,"historyTruncated":false,"reason":REASON,
                                "createdAt":now}).to_string()
                        } else {
                            db.query_row::<String, _, _>("SELECT json_set(?1,'$.spec',json(?2),'$.revision',?5,'$.enabled',json('false'),'$.active',NULL,'$.nextAt',?3,'$.reason',?4)",
                                params![old,json_spec,spec.start_at,REASON,revision],|r|r.get(0))?
                        };
                        if next.len() > 262144
                            || db.execute(
                                "UPDATE code_schedules SET json=?1 WHERE id=?2 AND json=?3",
                                params![next, row.id, old],
                            )? != 1
                        {
                            return Err(Stale);
                        }
                        (row.id.clone(), next)
                    }
                    None => {
                        let count: i64 = db.query_row(
                            "SELECT count(*) FROM (SELECT 1 FROM code_schedules LIMIT 50)",
                            [],
                            |r| r.get(0),
                        )?;
                        if count >= 50 {
                            return Err(Unsupported);
                        }
                        let id = journal::uuid(db)?;
                        let next=json!({"id":id,"revision":1,"spec":spec,"root":self.root,"rootIdentity":identity.original_desktop,
                        "enabled":false,"nextAt":spec.start_at,"attempts":0,"active":null,"history":[],"outcomes":0,"historyTruncated":false,"reason":REASON,"createdAt":now}).to_string();
                        if next.len() > 262144
                            || db.execute(
                                "INSERT INTO code_schedules(id,json) VALUES(?1,?2)",
                                params![id, next],
                            )? != 1
                        {
                            return Err(Stale);
                        }
                        (id, next)
                    }
                };
                Ok((id, next))
            },
            || {
                self.roots
                    .check_project_workspace(&self.workspace)
                    .map_err(Into::into)
            },
        )?;
        let (actual_file, _, epoch, actual) =
            read_closed_db(&self.roots, deadline, |db| load(db, &id)).map_err(|_| Unknown)?;
        if actual_file != self.file
            || epoch != new_epoch
            || actual.as_ref() != Some(&expected)
            || self.roots.check_project_workspace(&self.workspace).is_err()
        {
            return Err(Unknown);
        }
        Ok(Sha256::digest(expected.as_bytes()).into())
    }
}
