// Navigation only changes the visible task and never issues a runtime command.
pub(super) fn ledger_idle(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT NOT EXISTS(
        SELECT 1 FROM execution_receipts WHERE json_extract(json,'$.phase') IS NOT 'settled'
          OR json_extract(json,'$.result') IS 'unknown' OR json_extract(json,'$.delivery') IN ('submitted','unknown')
          OR json_extract(json,'$.cleanup') IN ('pending','unconfirmed','unknown'))
        AND NOT EXISTS(SELECT 1 FROM run_changes WHERE json_extract(json,'$.status')='pending')",
        [],|r|r.get(0))?)
}

pub(super) fn no_pending_session_open(roots: &OrdinarySourceRoots) -> Result<()> {
    match open_relative(
        &roots.profile.chain.last().file,
        "ordinary-msp-open-pending.json",
        false,
        true,
    ) {
        Err(ProfileError::MissingEntry) => Ok(()),
        Ok(_) => Err(Unsupported),
        Err(_) => Err(Stale),
    }
}

fn passive_navigation_task(db:&Connection,t: &Value, root: Option<&str>) -> bool {
    if simple_saved_task(t) {
        return true;
    }
    let terminal = |v: &Value| {
        matches!(
            v.as_str(),
            Some("completed" | "failed" | "cancelled" | "interrupted")
        )
    };
    let inactive = |row: &Value| {
        row.is_null()
            || row.is_object()
                && matches!(
                    row["status"].as_str(),
                    Some(
                        "passed"
                            | "failed"
                            | "cancelled"
                            | "interrupted"
                            | "stale"
                            | "completed"
                            | "skipped"
                            | "idle"
                            | "unavailable"
                    )
                )
    };
    let saved_link = &t["nativeSession"];
    let idle_link = saved_link.is_null()
        || saved_link["status"] == "ready"
            && saved_link["root"].as_str() == root
            && saved_link["id"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
            && matches!(
                saved_link["transport"].as_str(),
                None | Some("exec" | "msp")
            );
    let no_active_controls = [
        "childControlReceipts",
        "inputReceipts",
        "steeringReceipts",
        "compactionReceipts",
        "forkReceipts",
    ]
    .iter()
    .all(|k| {
        let rows = &t[*k];
        rows.is_null()
            || rows.as_array().is_some_and(|rs| {
                rs.len() <= 40
                    && rs.iter().all(|r| {
                        matches!(
                            r["status"].as_str(),
                            Some(
                                "completed"
                                    | "cancelled"
                                    | "failed"
                                    | "rejected"
                                    | "confirmed"
                                    | "released"
                                    | "verified"
                                    | "applied"
                            )
                        )
                    })
            })
    });
    let check=&t["check"];
    let tutorial_check=t["mode"]=="demo" && check["nodeMode"]=="static-tutorial-v1"
        && check["script"]=="test" && check["action"].is_null()
        && check["tutorialCheck"]["revision"]==check["revision"]
        && check["tutorialCheck"]["filterEnabled"].is_boolean()
        && t["checkReceipts"].as_array().and_then(|v|v.last()).is_some_and(|last|
            last["nodeMode"]==check["nodeMode"] && last["tutorialCheck"]==check["tutorialCheck"]);
    let settled_direct_check=check["cleanupConfirmed"]==true && (check["nodeMode"]=="direct-node-v1" || tutorial_check)
        && check["id"].as_str().is_some_and(valid_id) && matches!(check["status"].as_str(),Some("passed"|"failed"|"stale"|"cancelled"))
        && t["checkReceipts"].as_array().is_some_and(|items|items.len()<=40 && items.last().is_some_and(|last|
            (last["status"]==check["status"] || check["status"]=="stale" && t["revision"]!=check["revision"] &&
                matches!(last["status"].as_str(),Some("passed"|"failed"|"cancelled")))
            && ["id","exitCode","cleanupConfirmed","revision","script","command","endedAt"].iter().all(|k|last[*k]==check[*k])));
    (t["mode"] == "muse" || t["mode"]=="demo" && settled_direct_check || t["mode"]=="manual" && (settled_direct_check || managed_setup::recovered_direct_check(db,t) ||
        t["reviewChildren"].as_array().is_some_and(|c|!c.is_empty() && c.len()<=3)
        || matches!((t["chatRelation"]["kind"].as_str(),t["chatRelation"]["context"].as_str()),(Some("side"),Some("fresh"))|(Some("fork"),Some("retained")))
        && t["nativeSession"].is_null() && t["chatRelation"]["parentTaskId"].as_str().is_some_and(valid_id)))
        && matches!(
            t["requestOrigin"].as_str(),
            Some("initial" | "history" | "placeholder")
        )
        && task_edit::supported_goal(&t["goal"], false)
        && inactive(&t["check"])
        && inactive(&t["validationRun"])
        && idle_link
        && no_active_controls
        && t["runs"].as_array().is_some_and(|rs| {
            rs.len() <= 40
                && rs
                    .iter()
                    .all(|r| terminal(&r["status"]) && r["id"].as_str().is_some_and(valid_id))
        })
        && (t["promptQueue"].is_null()
            || t["promptQueue"]
                .as_array()
                .is_some_and(|rs| rs.len() <= 5 && rs.iter().all(|r| r["delivery"] != "sending")))
        && t["messages"].as_array().is_some_and(|ms| {
            ms.len() <= 150
                && ms.iter().all(|m| {
                    m["id"].as_str().is_some_and(|s| {
                        !s.is_empty() && s.encode_utf16().count() <= 200 && !s.contains('\0')
                    }) && matches!(m["role"].as_str(), Some("user" | "system" | "assistant"))
                        && m["text"]
                            .as_str()
                            .is_some_and(|s| s.encode_utf16().count() <= 16000)
                        && (m["outcome"].is_null() || terminal(&m["outcome"]))
                })
        })
}

// Match the original current-snapshot projection without executing the stored chat.
fn settled_workspace_changes(
    baseline: &Value,
    baseline_revision: &str,
    src: &source::SourceCapture,
    deadline: Instant,
) -> Result<Value> {
    snapshot_changes(baseline,baseline_revision,&src.files_json,&src.revision,deadline)
}
pub(super) fn snapshot_changes(baseline:&Value,baseline_revision:&str,files:&Value,revision:&str,deadline:Instant)->Result<Value>{
    let mut historical = baseline
        .as_object()
        .ok_or(Unsupported)?
        .iter()
        .collect::<Vec<_>>();
    historical.sort_unstable_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
    let mut digest = Sha256::new();
    for (path, row) in historical {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        let hash = row["hash"].as_str().ok_or(Unsupported)?;
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !row["binary"].is_boolean()
        {
            return Err(Unsupported);
        }
        if row["binary"] == false
            && row["text"]
                .as_str()
                .is_some_and(|text| format!("{:x}", Sha256::digest(text.as_bytes())) != hash)
        {
            return Err(Unsupported);
        }
        digest.update(path.as_bytes());
        digest.update([0]);
        digest.update(hash.as_bytes());
        digest.update([0]);
    }
    if format!("{:x}", digest.finalize()) != baseline_revision {
        return Err(Stale);
    }
    let old = baseline.as_object().ok_or(Unsupported)?;
    let current = files.as_object().ok_or(Unsupported)?;
    let mut paths = old.keys().chain(current.keys()).collect::<Vec<_>>();
    paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    paths.dedup();
    let mut changes = Vec::new();
    for path in paths {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        let before = old.get(path);
        let after = current.get(path);
        let before_hash = before.and_then(|f| f["hash"].as_str());
        let after_hash = after.and_then(|f| f["hash"].as_str());
        if before_hash == after_hash {
            continue;
        }
        let binary = [before, after]
            .into_iter()
            .flatten()
            .any(|f| f["binary"] == true);
        let omitted = !binary
            && [before, after]
                .into_iter()
                .flatten()
                .any(|f| !f["text"].is_string());
        let left = before.and_then(|f| f["text"].as_str()).unwrap_or_default();
        let right = after.and_then(|f| f["text"].as_str()).unwrap_or_default();
        let (additions, deletions, approximate) = if binary || omitted {
            (0, 0, omitted)
        } else {
            super::diff_counts::counts(left, right)
        };
        let status = match (before, after) {
            (None, _) => "added",
            (_, None) => "deleted",
            _ => "modified",
        };
        changes.push(
            json!({"path":path,"status":status,"additions":additions,"deletions":deletions,
            "approximate":approximate,"before":left,"after":right,"binary":binary,"omitted":omitted,
            "beforeHash":before_hash,"afterHash":after_hash,"revision":revision}),
        );
    }
    Ok(Value::Array(changes))
}
