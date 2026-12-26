use super::*;

#[derive(Clone, Debug)]
pub struct SavedRunOptions {
    project: String,
    task: String,
    updated: String,
    owner: TaskReviewStamp,
    raw: [u8; 32],
    pub reasoning: String,
    pub approval: String,
    pub budget: Option<String>,
    pub model: Option<String>,
    /// True when the stored record could not be used and these values are
    /// the compatibility defaults rather than the saved options.
    pub restored_defaults: bool,
}

#[derive(Clone, Debug)]
pub enum SavedOptionChange {
    Reasoning(String),
    Approval(String),
    Budget(String),
    Model { id: String, reasoning: String },
    ProviderDefault { expected: String },
}

impl SavedRunOptions {
    pub(in crate::ordinary_profile::native) fn composer_controls(raw: &str) -> Option<(String, String)> {
        let options: Value = serde_json::from_str(raw).ok()?;
        if !queue::options(&options) { return None; }
        Some((options["approval"].as_str()?.into(), options["reasoning"].as_str()?.into()))
    }

    pub(in crate::ordinary_profile::native) fn matches_composer(&self, digest: [u8; 32]) -> bool {
        !self.restored_defaults && self.raw == digest
    }
}

impl OrdinarySavedNavigation {
    pub fn review_run_options(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<SavedRunOptions> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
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
            review(db, Some(project), Some(task), project, task, &updated)
        })?;
        let workspace = roots.hold_project_workspace(&before.root)?;
        roots.check_project_workspace(&workspace)?;
        if before.record["archived"] == true {
            return Err(Unsupported);
        }
        let old = &before.record["runOptions"];
        let defaults = json!({"reasoning":"high","approval":"ask","budget":"extended"});
        // restoreRunOptions supplies defaults for older missing or unsupported records.
        let restored_defaults = !queue::options(old);
        let visible = if restored_defaults { &defaults } else { old };
        Ok(SavedRunOptions {
            project: project.into(),
            task: task.into(),
            updated: before.record["updatedAt"]
                .as_str()
                .ok_or(Unsupported)?
                .into(),
            owner: TaskReviewStamp::from(file, epoch, &stamp),
            raw: Sha256::digest(before.task_raw.as_bytes()).into(),
            reasoning: visible["reasoning"].as_str().ok_or(Unsupported)?.into(),
            approval: visible["approval"].as_str().ok_or(Unsupported)?.into(),
            budget: visible["budget"].as_str().map(str::to_owned),
            model: visible["model"].as_str().map(str::to_owned),
            restored_defaults,
        })
    }

    pub fn change_run_option(
        profile: Arc<OrdinaryProfile>,
        review: SavedRunOptions,
        change: SavedOptionChange,
        deadline: Instant,
    ) -> Result<()> {
        let project = review.project.clone();
        let task = review.task.clone();
        let at = review.updated.clone();
        Self::edit_chat(
            profile,
            Some(&project),
            Some(&task),
            &project,
            &task,
            &at,
            SavedChatChange::RunOption(review, change),
            deadline,
        )
    }
}

pub(super) fn apply(
    review: &SavedRunOptions,
    change: &SavedOptionChange,
    stamp: TaskReviewStamp,
    before: &Review,
    t: &mut Value,
) -> Result<()> {
    let digest: [u8; 32] = Sha256::digest(before.task_raw.as_bytes()).into();
    if review.owner != stamp
        || review.raw != digest
        || t["projectId"] != review.project
        || t["id"] != review.task
        || t["updatedAt"] != review.updated
    {
        return Err(Stale);
    }
    if t["archived"] == true {
        return Err(Unsupported);
    }
    let mut selected=restored_run_options(&t["runOptions"]);
    let (field, value) = match change {
        SavedOptionChange::Reasoning(v) => ("reasoning", v),
        SavedOptionChange::Approval(v) => ("approval", v),
        SavedOptionChange::Budget(v) => ("budget", v),
        SavedOptionChange::ProviderDefault { expected } => {
            // Drop just the reviewed model override. Do not change approvals,
            // reasoning, running sessions, queued prompts or recovered defaults.
            if review.restored_defaults || t["mode"] != "muse"
                || !t["nativeSession"].is_null() || !t["reviewContract"].is_null()
                || t["promptQueue"].as_array().is_some_and(|q| !q.is_empty())
                || selected["model"].as_str() != Some(expected.as_str())
                || t["runOptions"]["model"].as_str() != Some(expected.as_str())
            {
                return Err(Unsupported);
            }
            selected.as_object_mut().ok_or(Unsupported)?.remove("model");
            if !queue::options(&selected) { return Err(Unsupported); }
            t["runOptions"].as_object_mut().ok_or(Unsupported)?.remove("model");
            return Ok(());
        }
        SavedOptionChange::Model{id,reasoning}=>{
            if t["mode"]!="muse" || !t["nativeSession"].is_null() || !t["reviewContract"].is_null()
                || t["promptQueue"].as_array().is_some_and(|items|!items.is_empty()) {
                return Err(Unsupported);
            }
            // This only changes the requested options. The actual turn still
            // has to confirm both values against its own provider catalog.
            selected["reasoning"]=json!(reasoning);
            ("model",id)
        }
    };
    selected[field] = json!(value);
    if !queue::options(&selected) {
        return Err(Unsupported);
    }
    // Original setRunOptions spreads validated input onto the existing object.
    // An unrecognized historical option is retained even when the picker reset its visible defaults.
    let dest = &mut t["runOptions"];
    if dest.is_null() {
        *dest = json!({});
    }
    let map = dest.as_object_mut().ok_or(Unsupported)?;
    for (key, value) in selected.as_object().ok_or(Unsupported)? {
        map.insert(key.clone(), value.clone());
    }
    Ok(())
}
