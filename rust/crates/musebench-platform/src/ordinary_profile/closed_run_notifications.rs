use super::*;
use musebench_core::run_notifications::{NoticeDelivery, NotificationRunId, RunObservation};

include!("closed_tray_read.rs");
mod inbox {
    include!("closed_activity_inbox.rs");
}
pub use inbox::SavedActivityInbox;

pub struct SavedRunNotifications;
fn checked_root(db: &Connection, project: &str, task: &str) -> Result<String> {
    current_schema(db)?;
    let value:Option<String>=db.query_row("SELECT p.json->>'$.root' FROM projects p JOIN tasks t ON t.id=?2 JOIN app a ON a.id=1
        WHERE p.id=?1 AND p.json->>'$.id'=?1 AND t.json->>'$.id'=?2 AND t.json->>'$.projectId'=?1
        AND json_type(t.json,'$.archived') IS NOT 'true' AND octet_length(a.json)<=?3 AND octet_length(t.json)<=?3
        AND (SELECT count(*) FROM json_each(a.json,'$.projects') m WHERE m.value->>'$.id'=?1 AND m.value->>'$.root'=p.json->>'$.root')=1
        AND (SELECT count(*) FROM json_each(a.json,'$.tasks') m WHERE m.value->>'$.id'=?2 AND m.value->>'$.projectId'=?1)=1",
        params![project,task,MEMBERS_LIMIT],|r|r.get(0)).optional()?;
    value.ok_or(Stale)
}
impl SavedRunNotifications {
    pub fn observe(
        profile: Arc<OrdinaryProfile>,
        targets: &[(String, String)],
        deadline: Instant,
    ) -> Result<Vec<RunObservation>> {
        if targets.len() > 8 || targets.iter().any(|(p, t)| !valid_id(p) || !valid_id(t)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let mut held = Vec::new();
        // The original notifier remembers 300 runs across all chats.
        let per_task = 300i64 / targets.len().max(1) as i64;
        let (_, _, _, rows) = read_closed_db(&roots, deadline, |db| {
            let mut output = Vec::new();
            for (project, task) in targets {
                let root = match checked_root(db, project, task) {
                    Ok(root) => root,
                    Err(Stale) => continue,
                    Err(e) => return Err(e),
                };
                held.push(roots.hold_project_workspace(&root)?);
                let mut stmt = db.prepare(
                    "SELECT m.value->>'$.id',m.value->>'$.status'
                    FROM tasks t,json_each(t.json,'$.runs') m WHERE t.id=?1
                    ORDER BY CAST(m.key AS INTEGER) DESC LIMIT ?2",
                )?;
                let mut q = stmt.query(params![task, per_task])?;
                let mut recent = Vec::new();
                while let Some(row) = q.next()? {
                    let run: String = row.get(0)?;
                    let status: String = row.get(1)?;
                    if !valid_id(&run) || status.len() > 64 {
                        return Err(Unsupported);
                    }
                    recent.push(RunObservation {
                        id: NotificationRunId {
                            project: project.clone(),
                            task: task.clone(),
                            run,
                        },
                        status,
                        input_pending: false,
                    });
                }
                output.extend(recent.into_iter().rev());
            }
            Ok(output)
        })?;
        for workspace in &held {
            roots.check_project_workspace(workspace)?;
        }
        Ok(rows)
    }

    pub fn record(
        profile: Arc<OrdinaryProfile>,
        id: &NotificationRunId,
        delivery: NoticeDelivery,
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<()> {
        if !valid_id(&id.task) || !valid_id(&id.project) || !valid_id(&id.run) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let write = || {
            let (file, stamp, epoch, (root, original)) = read_closed_db(&roots, deadline, |db| {
                let root = checked_root(db, &id.project, &id.task)?;
                let old:Option<String>=db.query_row("SELECT json->>'$.delivery' FROM execution_receipts WHERE id=?1 AND task_id=?2 AND json->>'$.id'=?1 AND json->>'$.taskId'=?2",params![id.run,id.task],|r|r.get(0)).optional()?;
                Ok((root, old))
            })?;
            if original.as_deref().is_none_or(|s| s == delivery.as_str()) {
                return Ok(());
            }
            let workspace = roots.hold_project_workspace(&root)?;
            commit_closed(
                &roots,
                file,
                &stamp,
                epoch,
                deadline,
                |db| {
                    if checked_root(db, &id.project, &id.task)? != root {
                        return Err(Stale);
                    }
                    let saved:Option<(String,String)>=db.query_row("SELECT e.json,e.json->>'$.delivery' FROM execution_receipts e
                    WHERE e.id=?1 AND e.task_id=?2 AND e.json->>'$.id'=?1 AND e.json->>'$.taskId'=?2 AND octet_length(e.json)<=1048576
                    AND EXISTS(SELECT 1 FROM tasks t,json_each(t.json,'$.runs') r WHERE t.id=?2 AND r.value->>'$.id'=?1)",
                    params![id.run,id.task],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
                    // Original ledger ignores runs without execution receipts.
                    let (previous, old) = saved.ok_or(Stale)?;
                    if original.as_deref() != Some(&old) {
                        return Err(Stale);
                    }
                    if old == delivery.as_str() {
                        return Ok(());
                    }
                    if matches!(
                        delivery,
                        NoticeDelivery::Shown
                            | NoticeDelivery::Failed
                            | NoticeDelivery::Unsupported
                            | NoticeDelivery::Unknown
                    ) && old != "submitted"
                    {
                        return Err(Stale);
                    }
                    let changed=db.execute("UPDATE execution_receipts SET json=json_set(json,'$.delivery',?1,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now')) WHERE id=?2 AND task_id=?3 AND json=?4",params![delivery.as_str(),id.run,id.task,previous])?;
                    if changed != 1 {
                        return Err(Stale);
                    }
                    Ok(())
                },
                || Ok(roots.check_project_workspace(&workspace)?),
            )?;
            Ok(())
        };
        if owners.is_empty() {
            write()
        } else {
            SavedChatNavigation::with_owners_write(owners, &roots, deadline, |_| write())
        }
    }
}
