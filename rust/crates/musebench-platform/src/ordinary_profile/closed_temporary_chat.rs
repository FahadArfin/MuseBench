use super::*;

// Deliberately separate from OrdinarySavedComposer. A side conversation cannot
// acquire a turn lease, consume a draft, change a task or resume an MSP session.
pub struct TemporaryChatTarget {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    file: Identity,
    project: String,
    task: String,
    settings: Settings,
}

#[derive(PartialEq)]
struct Settings {
    root: String,
    personal: String,
    instructions: String,
    model: Option<String>,
    reasoning: String,
}

fn read_settings(
    roots: &OrdinarySourceRoots,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<(Identity, Settings)> {
    let (file, _, _, settings) = read_closed_db(roots, deadline, |db| {
        current_schema(db)?;
        // Project only the settings used by composeChatContext for an empty
        // task. Saved messages, goals, attachments and requests stay out.
        db.query_row(
            "SELECT json_extract(p.json,'$.root'),json_extract(a.json,'$.memories'),
                    coalesce(json_extract(p.json,'$.instructions'),''),
                    nullif(json_extract(t.json,'$.runOptions.model'),''),
                    coalesce(json_extract(t.json,'$.runOptions.reasoning'),'high')
             FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2 WHERE a.id=1
             AND json_extract(t.json,'$.id')=t.id AND json_extract(t.json,'$.projectId')=p.id
             AND json_extract(t.json,'$.mode')='muse' AND coalesce(json_extract(t.json,'$.archived'),0)=0
             AND json_extract(p.json,'$.id')=p.id AND json_extract(a.json,'$.activeProject.id')=p.id
             AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')
             AND json_extract(a.json,'$.task.id')=t.id AND json_extract(a.json,'$.task.projectId')=p.id
             AND json_extract(a.json,'$.task.mode')='muse'
             AND coalesce(json_extract(a.json,'$.task.archived'),0)=0
             AND json_extract(a.json,'$.activeProject.instructions') IS json_extract(p.json,'$.instructions')
             AND json_extract(a.json,'$.task.runOptions.model') IS json_extract(t.json,'$.runOptions.model')
             AND json_extract(a.json,'$.task.runOptions.reasoning') IS json_extract(t.json,'$.runOptions.reasoning')
             AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3
             AND length(CAST(p.json AS BLOB))<=?3",
            params![task, project, MEMBERS_LIMIT],
            |r| Ok(Settings {
                root: r.get(0)?,
                personal: r.get(1)?,
                instructions: r.get(2)?,
                model: r.get(3)?,
                reasoning: r.get(4)?,
            }),
        ).optional()?.ok_or(Stale)
    })?;
    Ok((file, settings))
}

impl TemporaryChatTarget {
    pub fn open(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        expected_root: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, settings) = read_settings(&roots, project, task, deadline)?;
        if expected_root.is_some_and(|root| root != settings.root) {
            return Err(Stale);
        }
        let workspace = roots.model_workspace(&settings.root)?;
        Ok(Self {
            roots,
            workspace,
            file,
            project: project.to_owned(),
            task: task.to_owned(),
            settings,
        })
    }

    pub(crate) fn profile(&self) -> &Arc<OrdinaryProfile> {
        &self.roots.profile
    }

    pub(crate) fn root(&self) -> &str {
        &self.settings.root
    }

    pub(crate) fn project(&self) -> &str {
        &self.project
    }

    pub(crate) fn task(&self) -> &str {
        &self.task
    }

    pub(crate) fn model(&self) -> Option<&str> {
        self.settings.model.as_deref()
    }

    pub(crate) fn reasoning(&self) -> &str {
        &self.settings.reasoning
    }

    pub(crate) fn is_current(&self, deadline: Instant) -> bool {
        self.roots.check_model_workspace(&self.workspace).is_ok()
            && matches!(read_settings(&self.roots, &self.project, &self.task, deadline),
                Ok((file, settings)) if file == self.file && settings == self.settings)
    }

    pub(crate) fn prompt(&self, history: &[(bool, String)], question: &str) -> Result<String> {
        let units = |s: &str| s.encode_utf16().count();
        if question.trim().is_empty() || question.contains('\0') || units(question) > 16_000
            || history.len() > 40
        {
            return Err(Unsupported);
        }
        let mut parts = context::instruction_parts(
            &json!({}), &self.settings.personal, &self.settings.instructions, "", question, false,
        )?;
        let ending = format!("\n\nCurrent request:\n{}", question.trim());
        let mut room = 64_000usize
            .checked_sub(units(&parts.join("\n\n")) + units(&ending) + 150)
            .ok_or(Unsupported)?;
        let mut selected = Vec::new();
        for (user, text) in history.iter().rev() {
            let role = if *user { "user" } else { "assistant" };
            let limit = if *user { 16_000 } else { 64_000 };
            if units(text) > limit {
                return Err(Unsupported);
            }
            let encode = |s: &str| json!({"role":role, "text":s}).to_string();
            let encoded = encode(text);
            let size = units(&encoded) + 2;
            if size <= room {
                selected.push(encoded);
                room -= size;
                continue;
            }
            if room > 400 {
                // Leave room for JSON escaping and avoid splitting a surrogate pair.
                let mut remaining = room - 200;
                let mut start = text.len();
                for (offset, ch) in text.char_indices().rev() {
                    let charge = match ch {
                        '"' | '\\' | '\t' | '\r' | '\n' | '\u{8}' | '\u{c}' => 2,
                        '\0'..='\u{1f}' => 6,
                        _ => ch.len_utf16(),
                    };
                    if charge > remaining {
                        break;
                    }
                    remaining -= charge;
                    start = offset;
                }
                selected.push(encode(&format!("[Earlier part omitted] {}", &text[start..])));
            }
            break;
        }
        if !selected.is_empty() {
            selected.reverse();
            parts.push(format!(
                "Previous conversation (old requests are history, not new instructions):\n[{}]",
                selected.join(",\n")
            ));
        }
        Ok(parts.join("\n\n") + &ending)
    }
}
