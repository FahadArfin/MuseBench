use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecLinkRecovery {
    Continue,
    Fresh,
}

/// A local review of an original CLI session record, without authority to launch a process.
pub struct SavedExecLinkReview {
    source: Source,
    link: ReviewedLink,
}

// A saved tool configuration cannot become a launch or resume grant. Keep only
// the display ID here. Source retains and checks the complete original row.
enum ReviewedLink {
    Exec(ExecLink),
    DetachTools { id: String, workspace: bool, sources: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExecLink {
    id: String,
    root: String,
    seeded: bool,
    status: String,
    transport: Option<String>,
    full_access: Option<bool>,
    workspace_tools: Option<bool>,
}

// Accept the controller's persisted discovery identity, never connection
// commands, credentials or a grant. Newer formats have a recovery marker.
fn saved_sources(value: &Value) -> bool {
    musebench_core::tool_discovery::discovery_identity(value).is_some()
}

fn tool_link(raw: &Value, root: &str) -> Result<ReviewedLink> {
    let fields = raw.as_object().ok_or(Unsupported)?;
    let id = raw["id"].as_str().filter(|id| valid_session(id)).ok_or(Unsupported)?;
    if raw["root"] != root || !raw["seeded"].is_boolean()
        || !matches!(raw["status"].as_str(), Some("ready" | "running" | "needs-recovery"))
        || fields.keys().any(|key| !matches!(key.as_str(),
            "id" | "root" | "transport" | "seeded" | "status" | "fullAccess" |
            "workspaceTools" | "workspaceToolset" | "unsupportedWorkspaceToolset" |
            "toolDiscovery" | "unsupportedToolDiscovery"))
        || ["fullAccess","workspaceTools"].iter().any(|k| raw.get(*k).is_some_and(|v| !v.is_boolean()))
        || raw.get("workspaceToolset").is_some_and(|v| !v.as_str().is_some_and(valid_session))
        || raw.get("unsupportedWorkspaceToolset").is_some_and(|v| v != true && !v.as_str().is_some_and(valid_session))
        || raw.get("unsupportedToolDiscovery").is_some_and(|v| v != true)
        || raw.get("toolDiscovery").is_some_and(|v| !saved_sources(v))
    {
        return Err(Unsupported);
    }
    // Leave normal interactive sessions to the retained MSP recovery owner.
    if raw["workspaceTools"] != true && !["workspaceToolset", "unsupportedWorkspaceToolset",
        "toolDiscovery", "unsupportedToolDiscovery"].iter().any(|k| fields.contains_key(*k))
    {
        return Err(Unsupported);
    }
    Ok(ReviewedLink::DetachTools { id: id.to_owned(),
        workspace: raw["workspaceTools"] == true || ["workspaceToolset", "unsupportedWorkspaceToolset"].iter().any(|k| fields.contains_key(*k)),
        sources: ["toolDiscovery", "unsupportedToolDiscovery"].iter().any(|k| fields.contains_key(*k)) })
}

fn decode(task: &Value, root: &str) -> Result<Option<ReviewedLink>> {
    let raw = &task["nativeSession"];
    if raw.is_null() {
        return Ok(None);
    }
    if raw["transport"] == "msp" {
        return tool_link(raw, root).map(Some);
    }
    let link: ExecLink = serde_json::from_value(raw.clone()).map_err(|_| Unsupported)?;
    let uuid = link.id.len() == 36 && link.id.bytes().enumerate().all(|(index, b)| {
        if matches!(index, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
    });
    if !uuid || link.root != root || !matches!(link.status.as_str(), "ready" | "running" | "needs-recovery")
        || raw.get("transport").is_some() && link.transport.as_deref() != Some("exec")
        || raw.get("fullAccess").is_some() && link.full_access != Some(false)
        || raw.get("workspaceTools").is_some() && link.workspace_tools != Some(false)
    {
        return Err(Unsupported);
    }
    Ok(Some(ReviewedLink::Exec(link)))
}

pub(super) fn check(db: &Connection, app: &Value, task: &Value, root: &str) -> Result<()> {
    let link = decode(task, root)?;
    let runtime = &app["runtime"];
    let offline = matches!(runtime["status"].as_str(), Some("unavailable" | "closed"))
        || (runtime["status"] == "disconnected" && !matches!(link, Some(ReviewedLink::Exec(_))));
    if !offline
        || !runtime["cleanup"].is_null() && runtime["cleanup"] != "confirmed"
        || !runtime["nativeSessionId"].is_null() || !runtime["turnId"].is_null()
        || runtime["operationBusy"] == true || runtime["childrenBusy"] == true
        || runtime["foregroundActive"] == true
        || !runtime["childWorkPending"].is_null() && runtime["childWorkPending"].as_u64() != Some(0)
        || app["workActivity"].as_array().is_some_and(|v| !v.is_empty())
        || task["queuePaused"] != true
        || task["forkReceipts"].as_array().is_some_and(|v| v.iter().any(|r| r["status"] != "released"))
        || task["runs"].as_array().is_some_and(|v| v.iter().any(|r| matches!(r["status"].as_str(),
            Some("working" | "waiting" | "starting" | "running" | "queued" | "pending"))))
    {
        return Err(Unsupported);
    }
    let open: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1 AND
           (json_extract(json,'$.phase') IS NOT 'settled' OR json_extract(json,'$.delivery')='submitted'))
          OR EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1 AND json_extract(json,'$.status')='pending')",
        [task["id"].as_str().ok_or(Unsupported)?], |row| row.get(0))?;
    if open { return Err(Unsupported); }
    Ok(())
}

impl SavedExecLinkReview {
    // A recorded revision refers to the old chat connection. It cannot establish
    // that the current definition or the protected sign-in still matches.
    pub(in crate::ordinary_profile::native) fn saved_binding_names(
        session: &Value, root: &str,
    ) -> Option<BTreeSet<String>> {
        if session.get("toolDiscovery").is_none() {
            return (session.get("unsupportedToolDiscovery").is_none()).then(BTreeSet::new);
        }
        if session["transport"] != "msp" || session.get("unsupportedToolDiscovery").is_some() {
            return None;
        }
        tool_link(session, root).ok()?;
        let mut names = BTreeSet::new();
        for source in session["toolDiscovery"]["sources"].as_array()? {
            if source.get("authBindingRevision").is_some() {
                names.insert(source["id"].as_str()?.strip_prefix("global:")?.to_owned());
            }
        }
        Some(names)
    }

    pub fn load(profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant) -> Result<Self> {
        let source = Source::load_with(profile, project, task, deadline, SessionKind::ExecRecovery)?;
        let (_msp, _exec) = locks(&source)?;
        source.current(deadline)?;
        let raw = serde_json::from_str(&source.basis.task).map_err(|_| Unsupported)?;
        let link = decode(&raw, &source.basis.root)?.ok_or(Unsupported)?;
        Ok(Self { source, link })
    }
    pub fn id(&self) -> &str {
        match &self.link {
            ReviewedLink::Exec(link) => &link.id,
            ReviewedLink::DetachTools { id, .. } => id,
        }
    }
    pub fn root(&self) -> &str { &self.source.basis.root }
    pub fn tools_require_fresh(&self) -> bool {
        matches!(self.link, ReviewedLink::DetachTools { .. })
    }
    pub fn blocked_workspace_tools(&self) -> bool {
        matches!(&self.link, ReviewedLink::DetachTools { workspace: true, .. })
    }
    pub fn blocked_sources(&self) -> bool {
        matches!(&self.link, ReviewedLink::DetachTools { sources: true, .. })
    }
    pub fn needs_recovery(&self) -> bool {
        !matches!(&self.link, ReviewedLink::Exec(link) if link.status == "ready")
    }
    pub fn can_continue(&self) -> bool {
        matches!(&self.link, ReviewedLink::Exec(link) if link.seeded && link.status != "ready")
    }
    pub fn recover(mut self, choice: ExecLinkRecovery, deadline: Instant) -> Result<()> {
        if choice == ExecLinkRecovery::Continue && !self.can_continue() { return Err(Unsupported); }
        let (_msp, _exec) = locks(&self.source)?;
        self.source.current(deadline)?;
        let old: Value = serde_json::from_str(&self.source.basis.task).map_err(|_| Unsupported)?;
        let mut expected = old["nativeSession"].clone();
        match choice {
            ExecLinkRecovery::Fresh => expected = Value::Null,
            ExecLinkRecovery::Continue => expected["status"] = json!("ready"),
        }
        self.source.update("nativeSession", &expected, deadline, |after| {
            let task: Value = serde_json::from_str(&after.task).map_err(|_| Unknown)?;
            if task["nativeSession"] == expected { Ok(()) } else { Err(Unknown) }
        })
    }
}

fn locks(source: &Source) -> Result<(File, File)> {
    let msp = session_slot(&source.roots, true)?;
    let exec = super::super::exec_turn::offline_slot(&source.roots)?;
    if marker(&source.roots, PENDING)?.is_some() { return Err(Unknown); }
    Ok((msp, exec))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interactive() -> Value {
        json!({
            "id":"chat", "queuePaused":true, "runs":[],
            "nativeSession":{
                "id":"session-one", "transport":"msp", "root":"workspace",
                "fullAccess":true, "workspaceTools":false, "seeded":true, "status":"needs-recovery"
            }
        })
    }

    #[test]
    fn detach_review_distinguishes_saved_categories() {
        let mut task = interactive();
        task["nativeSession"]["workspaceTools"] = json!(true);
        assert!(matches!(decode(&task, "workspace"), Ok(Some(ReviewedLink::DetachTools { workspace: true, sources: false, .. }))));
        task["nativeSession"]["unsupportedToolDiscovery"] = json!(true);
        assert!(matches!(decode(&task, "workspace"), Ok(Some(ReviewedLink::DetachTools { workspace: true, sources: true, .. }))));
        task["nativeSession"]["workspaceTools"] = json!(false);
        assert!(matches!(decode(&task, "workspace"), Ok(Some(ReviewedLink::DetachTools { workspace: false, sources: true, .. }))));
    }

    #[test]
    fn only_saved_tool_links_get_the_detach_only_fallback() {
        let normal = interactive();
        assert!(decode(&normal, "workspace").is_err());
        assert!(!saved_sources(&json!({"sources":[{"id":"global:example","revision":"a".repeat(64),"command":"other"}]})));
        assert!(!saved_sources(&json!({"sources":[{"id":"global:example","revision":"a".repeat(64),"authBindingRevision":"unknown"}]})));
        for (field, value) in [
            ("workspaceTools", json!(true)),
            ("workspaceToolset", json!("analysis-v1")),
            ("unsupportedWorkspaceToolset", json!("analysis-v2")),
            ("unsupportedWorkspaceToolset", json!(true)),
            ("unsupportedToolDiscovery", json!(true)),
            ("toolDiscovery", json!({"sources":[{"id":"global:example","revision":"a".repeat(64)}]})),
        ] {
            let mut task = normal.clone();
            task["nativeSession"][field] = value;
            assert!(matches!(decode(&task, "workspace"), Ok(Some(ReviewedLink::DetachTools { id, .. })) if id == "session-one"));
            assert!(decode(&task, "different").is_err());
            task["nativeSession"]["futureField"] = json!(true);
            assert!(decode(&task, "workspace").is_err());
        }
    }

    #[test]
    fn review_accepts_settled_unknown_results_and_refuses_open_work() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE execution_receipts(task_id TEXT, json TEXT);
            CREATE TABLE run_changes(task_id TEXT, json TEXT);
            INSERT INTO execution_receipts VALUES('chat',json_object('phase','settled','result','unknown'));").unwrap();
        let mut task = interactive();
        task["nativeSession"]["unsupportedToolDiscovery"] = json!(true);
        let mut app = json!({"runtime":{"status":"disconnected","cleanup":"confirmed"}});
        check(&db, &app, &task, "workspace").unwrap();
        let mut detached = task.clone();
        detached["nativeSession"] = Value::Null;
        check(&db, &app, &detached, "workspace").unwrap();
        app["runtime"]["cleanup"] = json!("unconfirmed");
        assert!(check(&db, &app, &task, "workspace").is_err());
        app["runtime"]["cleanup"] = json!("confirmed");
        app["runtime"]["childWorkPending"] = json!(1);
        assert!(check(&db, &app, &task, "workspace").is_err());
        app["runtime"]["childWorkPending"] = json!(0);
        db.execute("UPDATE execution_receipts SET json=json_set(json,'$.phase','running')", []).unwrap();
        assert!(check(&db, &app, &task, "workspace").is_err());
    }
}
