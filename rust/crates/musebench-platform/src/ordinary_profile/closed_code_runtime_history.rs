/// A read-only projection of the original selected task. Opening this list
/// never starts a peer, replays a command, or changes a stored receipt.
#[derive(Debug)]
pub struct SavedControlReceipt {
    pub kind: &'static str,
    pub action: String,
    pub target: String,
    pub command: Option<String>,
    pub status: String,
    pub needs_review: bool,
    pub at: Option<String>,
    pub detail: Option<String>,
}

impl OrdinarySavedTranscript {
    pub fn control_receipts(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Vec<SavedControlReceipt>> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, (workspace, result)) = read_closed_db(&roots, deadline, |db| {
            let (source, root) = selected(db, project, task)?;
            let held = roots.hold_project_workspace(&root)?;
            let mut result = Vec::new();
            // Each historical collection has its own original retention limit.
            let mut stmt = db.prepare(
                "SELECT json_extract(r.value,'$.action'), json_extract(r.value,'$.operation'),
                        json_extract(r.value,'$.itemId'), json_extract(r.value,'$.userInputId'),
                        json_extract(r.value,'$.turnId'), json_extract(r.value,'$.commandId'),
                        json_extract(r.value,'$.status'), json_extract(r.value,'$.outcome'),
                        CAST(coalesce(json_extract(r.value,'$.body'),json_extract(r.value,'$.text'),json_extract(r.value,'$.reason')) AS BLOB),
                        json_extract(r.value,'$.sessionId'),json_extract(r.value,'$.childSessionId'),
                        coalesce(json_extract(r.value,'$.at'),json_extract(r.value,'$.createdAt'))
                 FROM json_each(?1,?2) r WHERE r.type='object' ORDER BY r.key DESC LIMIT ?3"
            )?;
            for (kind, path, count) in [
                ("Child", "$.childControlReceipts", 40),
                ("Question", "$.inputReceipts", 20),
                ("Correction", "$.steeringReceipts", 20),
                ("Compaction", "$.compactionReceipts", 20),
                ("Context", "$.contextCompactions", 30),
                ("Fork", "$.forkReceipts", 20),
            ] {
                let mut rows = stmt.query(params![source, path, count])?;
                while let Some(row) = rows.next()? {
                    let short = |index| -> Result<Option<String>> {
                        let rusqlite::types::ValueRef::Text(bytes) = row.get_ref(index)? else { return Ok(None) };
                        if bytes.is_empty() || bytes.len() > 2000 { return Ok(None); }
                        Ok(std::str::from_utf8(bytes).ok()
                            .filter(|s| s.encode_utf16().count() <= 500 && !s.chars().any(char::is_control))
                            .map(str::to_owned))
                    };
                    let action = match kind {
                        "Child" => short(0)?,
                        "Question" => short(1)?,
                        "Compaction" => Some("compact".into()),
                        "Context" => Some("observed compaction".into()),
                        "Fork" => Some("fork session".into()),
                        _ => Some("steer".into()),
                    };
                    let target = match kind {
                        "Child" | "Context" => short(2)?,
                        "Question" => short(3)?,
                        "Fork" => short(10)?.or(short(9)?),
                        _ => short(4)?,
                    };
                    let (Some(target), Some(mut status)) = (target, short(6)?) else {
                        continue;
                    };
                    // A closed chat cannot establish settlement from an acknowledgment.
                    // Keep definitive outcomes distinct from abandoned operations.
                    let interrupted = matches!((kind, status.as_str()),
                        ("Question" | "Compaction", "accepted" | "submitting")
                        | ("Child" | "Correction", "submitting")
                        | ("Context", "in-progress")
                        | ("Fork", "submitting" | "verifying" | "releasing"));
                    if interrupted { status = "unknown".into(); }
                    let needs_review = matches!(status.as_str(), "unknown" | "interrupted");
                    if let Some(outcome) = short(7)?.filter(|_| !needs_review) {
                        status.push_str(" · ");
                        status.push_str(&outcome);
                    }
                    let raw: Option<Vec<u8>> = row.get(8)?;
                    let detail = if let Some(bytes) =
                        raw.filter(|b| !b.is_empty() && b.len() <= 64000)
                    {
                        let mut normalized = Vec::new();
                        field(&bytes, &mut normalized)?;
                        Some(String::from_utf8(normalized[4..].to_vec()).map_err(|_| Unsupported)?)
                    } else {
                        None
                    };
                    result.push(SavedControlReceipt {
                        kind,
                        action: action.unwrap_or_else(|| kind.into()),
                        target,
                        command: short(5)?,
                        status,
                        needs_review,
                        at: short(11)?.filter(|s| s.len() <= 40 && s.bytes().all(|c|
                            c.is_ascii_digit() || b"-+:TZ.".contains(&c))),
                        detail,
                    });
                }
            }
            Ok((held, result))
        })?;
        roots.check_project_workspace(&workspace)?;
        Ok(result)
    }
}
