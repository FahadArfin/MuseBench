// Match the controller's request identity. The inbox receives only a digest,
// the generic event kind and the saved prompt ID. A question is never copied.
fn request_kind(request: &ReviewedInteractiveRequest) -> &'static str {
    match &request.request().body {
        PendingRequestBody::Input(_) => "response_requested",
        PendingRequestBody::Approval(_) => "approval_requested",
    }
}

impl SavedActivityInbox {
    pub fn request_id(prompt: &str, request: &ReviewedInteractiveRequest) -> String {
        let revision = (request.revision() <= 9_007_199_254_740_991).then(|| request.revision());
        let identity = json!([request.request_id(), revision]).to_string();
        let key = json!([request.task(), "run", prompt, request_kind(request), identity]);
        format!("{:x}", Sha256::digest(key.to_string().as_bytes()))
    }

    pub fn record_requests(
        profile: Arc<OrdinaryProfile>, prompt: &str, requests: &[ReviewedInteractiveRequest],
        owners: &[SavedChatNavigation], deadline: Instant,
    ) -> Result<()> {
        if !valid_id(prompt) || !(1..=32).contains(&requests.len()) { return Err(Unsupported); }
        let first = &requests[0];
        let project = first.project();
        let task = first.task();
        let session = first.session_id();
        let turn = first.root_turn_id().ok_or(Stale)?;
        let mut entries = BTreeMap::new();
        for request in requests {
            if request.project() != project || request.task() != task
                || request.session_id() != session || request.root_turn_id() != Some(turn)
                || request.request_id().encode_utf16().count() > 200
            { return Err(Stale); }
            entries.insert(Self::request_id(prompt, request), request_kind(request));
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        SavedChatNavigation::with_owners_write(owners, &roots, deadline, |bindings| {
            let binding = bindings.iter().find(|b| {
                b.task == task && b.project == project && b.prompt.as_deref() == Some(prompt)
                    && b.session_id.as_deref() == Some(session)
            }).ok_or(Stale)?;
            let verify = |db: &Connection| -> Result<()> {
                if checked_root(db, project, task)? != binding.root { return Err(Stale); }
                let matches: i64 = db.query_row(
                    "SELECT count(*) FROM tasks t JOIN execution_receipts e ON e.task_id=t.id,
                      json_each(t.json,'$.runs') r
                     WHERE t.id=?1 AND t.json->>'$.nativeSession.id'=?2
                       AND e.id=?3 AND octet_length(e.json)<=1048576
                       AND e.json->>'$.taskId'=?1 AND e.json->>'$.nativeSessionId'=?2
                       AND e.json->>'$.id'=?3 AND e.json->>'$.runId'=?4 AND e.json->>'$.phase'='running'
                       AND r.value->>'$.id'=?3 AND r.value->>'$.promptId'=?3
                       AND r.value->>'$.runId'=?4 AND r.value->>'$.status' IN ('waiting','working')",
                    params![task,session,prompt,turn], |r| r.get(0),
                )?;
                if matches != 1 { return Err(Stale); }
                Ok(())
            };
            let (file, stamp, epoch, missing) = read_closed_db(&roots, deadline, |db| {
                verify(db)?;
                let mut find = db.prepare(
                    "SELECT task_id=?2 AND source='run' AND source_id=?3 AND kind=?4
                     FROM activity_inbox WHERE id=?1",
                )?;
                let mut missing = Vec::new();
                for (id, &kind) in &entries {
                    match find.query_row(params![id,task,prompt,kind], |r| r.get::<_,bool>(0)).optional()? {
                        Some(true) => {}
                        Some(false) => return Err(Stale),
                        None => missing.push((id, kind)),
                    }
                }
                Ok(missing)
            })?;
            if missing.is_empty() { return Ok(()); }
            let held = roots.hold_project_workspace(&binding.root)?;
            commit_closed(&roots, file, &stamp, epoch, deadline, |db| {
                verify(db)?;
                let mut add = db.prepare(
                    "INSERT INTO activity_inbox(id,task_id,source,source_id,kind,at,read_at)
                     VALUES(?1,?2,'run',?3,?4,strftime('%Y-%m-%dT%H:%M:%fZ','now'),NULL)",
                )?;
                for (id, kind) in missing {
                    if add.execute(params![id,task,prompt,kind])? != 1 { return Err(Stale); }
                }
                Ok(())
            }, || Ok(roots.check_project_workspace(&held)?))?;
            Ok(())
        })
    }
}
