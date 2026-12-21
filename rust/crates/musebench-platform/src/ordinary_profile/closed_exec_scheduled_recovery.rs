// Included inside exec_turn::recovery. The caller must hold process_slot for
// the entire transaction, and must have verified the exact reviewed schedule
// row and its root before invoking this helper.
pub(in super::super) fn recover_schedule_in_transaction(
    db: &Connection,
    project: &str,
    schedule: &str,
    occurrence: &Value,
) -> Result<()> {
    match schedule_receipt(db, project, schedule, occurrence)? {
        ScheduleReceipt::None | ScheduleReceipt::Settled => Ok(()),
        ScheduleReceipt::Pending {
            raw,
            id,
            encoded,
            receipt,
            checked,
        } => {
            let task = occurrence["taskId"].as_str().ok_or(Unsupported)?;
            settle_orphan(db, &raw, task, &id, &encoded, &receipt, checked)
        }
    }
}

enum ScheduleReceipt {
    None,
    Settled,
    Pending {
        raw: Rows,
        id: String,
        encoded: String,
        receipt: Value,
        checked: Value,
    },
}

// Read-only classification for the decision inbox. The write path repeats
// all checks under the process slot and the reviewed database transaction.
pub(in super::super) fn scheduled_receipt_pending(
    db: &Connection,
    project: &str,
    schedule: &str,
    occurrence: &Value,
) -> Result<Option<bool>> {
    Ok(match schedule_receipt(db, project, schedule, occurrence)? {
        ScheduleReceipt::None => None,
        ScheduleReceipt::Settled => Some(false),
        ScheduleReceipt::Pending { .. } => Some(true),
    })
}

fn schedule_receipt(
    db: &Connection,
    project: &str,
    schedule: &str,
    occurrence: &Value,
) -> Result<ScheduleReceipt> {
    let Some(task) = occurrence["taskId"].as_str() else {
        return if occurrence["taskId"].is_null() {
            Ok(ScheduleReceipt::None)
        } else {
            Err(Unsupported)
        };
    };
    let run = occurrence["id"]
        .as_str()
        .filter(|s| valid_id(s))
        .ok_or(Unsupported)?;
    if !valid_id(task) || !valid_id(project) || !valid_id(schedule) {
        return Err(Unsupported);
    }
    let raw = super::scheduled::scheduled_rows(db, project, task)?;
    let task_value = parse(&raw.task)?;
    if task_value["scheduleOrigin"] != json!({"id":schedule,"runId":run}) {
        return Err(Stale);
    }
    let Some((id, encoded)) = latest_row(db, task)? else {
        // Creation is committed before intent. With the process slot held, an
        // empty child and no pending capture prove there is no receipt to fix.
        let captures: i64 = db.query_row(
            "SELECT count(*) FROM run_changes WHERE task_id=?1",
            [task],
            |r| r.get(0),
        )?;
        if captures != 0
            || !task_value["runs"].as_array().is_some_and(Vec::is_empty)
            || !task_value["messages"].as_array().is_some_and(Vec::is_empty)
        {
            return Err(Unsupported);
        }
        return Ok(ScheduleReceipt::None);
    };
    // A follow-up in the same chat cannot stand in for this occurrence.
    let multiple: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1 LIMIT 1 OFFSET 1)",
        [task],
        |row| row.get(0),
    )?;
    if multiple {
        return Err(Stale);
    }
    let receipt = parse(&encoded)?;
    if receipt["phase"] == "settled" {
        let project_value = parse(&raw.project)?;
        let marker = json!({"version":1,"owner":OWNER,"projectId":project,"taskId":task,"promptId":id,
            "root":project_value["root"],"promptHash":receipt["promptHash"],"revision":receipt["revision"]});
        if receipt["taskId"] != task || receipt["nativeRecovery"] != marker {
            return Err(Unsupported);
        }
        return result(&id, &receipt).map(|_| ScheduleReceipt::Settled);
    }
    // qualified() is shared with foreground restart recovery. The synthetic
    // selected values exist only in memory; scheduled_rows already validates
    // the real unselected task, project and summary, and no app fields are
    // written from this projection.
    let mut checked_app = parse(&raw.app)?;
    checked_app["task"] = task_value;
    checked_app["activeProject"] = parse(&raw.project)?;
    let checked = Rows {
        app: checked_app.to_string(),
        task: raw.task.clone(),
        project: raw.project.clone(),
        draft: None,
        background: true,
    };
    let task_value = qualified(db, &checked, project, task, &id, &receipt)?;
    Ok(ScheduleReceipt::Pending {
        raw,
        id,
        encoded,
        receipt,
        checked: task_value,
    })
}
