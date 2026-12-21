use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedGoalChange {
    Set { objective: String, paused: bool },
    PauseContinuation,
}

#[derive(Clone, Debug)]
pub struct SavedTaskGoal {
    project: String,
    task: String,
    updated: String,
    owner: TaskReviewStamp,
    app_sha: [u8; 32],
    task_sha: [u8; 32],
    pub objective: Option<String>,
    pub paused: bool,
    pub continuation_armed: bool,
    pub has_driver: bool,
}

pub(crate) fn supported(goal: &Value, allow_armed: bool) -> bool {
    if goal.is_null() {
        return true;
    }
    let Some(objective) = goal["objective"].as_str() else {
        return false;
    };
    if objective.encode_utf16().count() > 1000
        || !matches!(goal["status"].as_str(), Some("active" | "paused"))
    {
        return false;
    }
    let driver = &goal["driver"];
    driver.is_null()
        || driver.is_object()
            && driver["armed"]
                .as_bool()
                .is_some_and(|armed| !armed || allow_armed)
}
impl OrdinarySavedNavigation {
    pub fn review_goal(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<SavedTaskGoal> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        crate::ordinary_profile::SavedGoalReview::recover_selected(profile.clone(),project,task,deadline)?;
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, before) = read_closed_db(&roots, deadline, |db| {
            let updated: String = db
                .query_row(
                    "SELECT json_extract(json,'$.updatedAt') FROM tasks WHERE id=?",
                    [task],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Stale)?;
            review_with_goal(db, Some(project), Some(task), project, task, &updated, true)
        })?;
        let locked = roots.hold_project_workspace(&before.root)?;
        roots.check_project_workspace(&locked)?;
        if before.record["archived"] == true {
            return Err(Unsupported);
        }
        let goal = &before.record["goal"];
        Ok(SavedTaskGoal {
            project: project.into(),
            task: task.into(),
            updated: before.record["updatedAt"]
                .as_str()
                .ok_or(Unsupported)?
                .to_owned(),
            owner: TaskReviewStamp::from(file, epoch, &stamp),
            app_sha: Sha256::digest(before.app.as_bytes()).into(),
            task_sha: Sha256::digest(before.task_raw.as_bytes()).into(),
            objective: goal["objective"].as_str().map(str::to_owned),
            paused: goal["status"] == "paused",
            continuation_armed: goal["driver"]["armed"] == true,
            has_driver: goal["driver"].is_object(),
        })
    }
    pub fn change_goal(
        profile: Arc<OrdinaryProfile>,
        goal: SavedTaskGoal,
        action: SavedGoalChange,
        deadline: Instant,
    ) -> Result<()> {
        let (p, t, u) = (
            goal.project.clone(),
            goal.task.clone(),
            goal.updated.clone(),
        );
        Self::edit_chat(
            profile,
            Some(&p),
            Some(&t),
            &p,
            &t,
            &u,
            SavedChatChange::Goal(goal, action),
            deadline,
        )
    }
}
pub(super) fn apply(
    goal: &SavedTaskGoal,
    change: &SavedGoalChange,
    owner: TaskReviewStamp,
    before: &Review,
    record: &mut Value,
) -> Result<()> {
    let app_sha: [u8; 32] = Sha256::digest(before.app.as_bytes()).into();
    let task_sha: [u8; 32] = Sha256::digest(before.task_raw.as_bytes()).into();
    if goal.owner != owner
        || goal.app_sha != app_sha
        || goal.task_sha != task_sha
        || record["projectId"] != goal.project
        || record["id"] != goal.task
        || record["updatedAt"] != goal.updated
    {
        return Err(Stale);
    }
    let value = &mut record["goal"];
    match change {
        SavedGoalChange::PauseContinuation => {
            if value["driver"].is_object() {
                value["driver"]["armed"] = json!(false);
                value["driver"]["reason"] = json!("Paused by you");
            }
        }
        SavedGoalChange::Set { objective, paused } => {
            if objective.encode_utf16().count() > 1000 {
                return Err(Unsupported);
            }
            let objective = objective
                .trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
            if objective.is_empty() {
                return Err(Unsupported);
            }
            if value.is_null() {
                *value = json!({});
            }
            if value["driver"].is_object() {
                value["driver"]["armed"] = json!(false);
                value["driver"]["reason"] = json!("Goal edited");
            } else {
                value["driver"] = json!({"armed":false});
            }
            value["objective"] = json!(objective);
            value["status"] = json!(if *paused { "paused" } else { "active" });
        }
    }
    Ok(())
}
