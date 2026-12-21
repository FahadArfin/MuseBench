use musebench_core::composer_prediction::{model_context, model_prompt};

#[derive(Clone)]
pub struct SavedComposerPrediction {
    roots: OrdinarySourceRoots,
    project: String,
    task: String,
    file: Identity,
    reply: String,
    reply_key: String,
    root: String,
    key: String,
    pub(crate) prompt: String,
    pub(crate) model: Option<String>,
}

impl SavedComposerPrediction {
    pub fn fingerprint(&self) -> &str {
        &self.key
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn reply_id(&self) -> &str {
        &self.reply
    }
    pub fn reply_key(&self) -> &str {
        &self.reply_key
    }
    pub fn workspace_root(&self) -> &str {
        &self.root
    }
    pub(crate) fn profile(&self) -> &Arc<OrdinaryProfile> {
        &self.roots.profile
    }
    pub fn is_current(&self, deadline: Instant) -> bool {
        matches!(prediction_review(&self.roots, self.file, &self.project, &self.task, deadline),
            Ok(Some(value)) if value.key == self.key && value.reply_key == self.reply_key)
    }
}

impl OrdinarySavedComposer {
    pub fn review_prediction(&self, deadline: Instant) -> Result<Option<SavedComposerPrediction>> {
        if self.poisoned {
            return Err(Stale);
        }
        OrdinarySourceRoots::revalidate_project_child(&self.workspace)?;
        prediction_review(&self.roots, self.file, &self.project, &self.task, deadline)
    }
}

fn prediction_review(
    roots: &OrdinarySourceRoots,
    expected_file: Identity,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<Option<SavedComposerPrediction>> {
    let (file, _, _, state) = read_closed_db(roots, deadline, |db| {
        current_schema(db)?;
        let record: Option<(String, String, String)> = db
            .query_row(
                "SELECT a.json,t.json,json_extract(p.json,'$.root')
             FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2 WHERE a.id=1
             AND json_extract(t.json,'$.id')=t.id AND json_extract(t.json,'$.projectId')=p.id
             AND json_extract(t.json,'$.mode')='muse' AND json_extract(p.json,'$.id')=p.id
             AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')
             AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3",
                params![task, project, MEMBERS_LIMIT],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((app, record, root)) = record else {
            return Ok(None);
        };
        let Some((reply, text, row)) = ready_prediction_reply(db, &app, &record, project, task)?
        else {
            return Ok(None);
        };
        let context = model_context(&row);
        let model = row["runOptions"]["model"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let key = format!(
            "{:x}",
            Sha256::digest(
                [
                    task,
                    reply.as_str(),
                    root.as_str(),
                    context.as_str(),
                    model.as_deref().unwrap_or("")
                ]
                .join("\0")
                .as_bytes()
            )
        );
        let reply_key = format!("{reply}:{:x}", Sha256::digest(text.as_bytes()));
        Ok(Some((
            reply,
            reply_key,
            root,
            key,
            model_prompt(&context),
            model,
        )))
    })?;
    if file != expected_file {
        return Err(Stale);
    }
    Ok(state.map(
        |(reply, reply_key, root, key, prompt, model)| SavedComposerPrediction {
            roots: roots.clone(),
            project: project.into(),
            task: task.into(),
            file,
            reply,
            reply_key,
            root,
            key,
            prompt,
            model,
        },
    ))
}
