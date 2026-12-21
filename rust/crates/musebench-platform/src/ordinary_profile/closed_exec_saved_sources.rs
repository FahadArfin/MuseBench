/// The original stores captured bytes in the retained user message. The text
/// search index deliberately omits sources and cannot reconstruct them.
#[derive(Debug)]
pub struct StoredMessageSource {
    pub message_id: String,
    pub caption: String,
    pub path: String,
    pub hash: String,
    pub text: String,
}
impl OrdinarySavedTranscript {
    pub fn saved_sources(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Vec<StoredMessageSource>> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, (workspace, output)) = read_closed_db(&roots, deadline, |db| {
            let (raw, root) = super::super::super::history_tools::selected(db, project, task)?;
            let record = parse(&raw)?;
            let msgs = record["messages"]
                .as_array()
                .filter(|a| a.len() <= 150)
                .ok_or(Unsupported)?;
            let workspace = roots.hold_project_workspace(&root)?;
            let mut output = Vec::new();
            let mut seen = BTreeSet::new();
            for m in msgs.iter().rev().filter(|m| {
                m["role"] == "user" && m["sources"].as_array().is_some_and(|a| !a.is_empty())
            }) {
                if Instant::now() >= deadline {
                    return Err(Stale);
                }
                let id = m["id"]
                    .as_str()
                    .filter(|id| valid_id(id) && seen.insert(*id))
                    .ok_or(Unsupported)?;
                let text = m["text"].as_str().ok_or(Unsupported)?;
                let bound:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1 AND message_id=?2 AND role='user' AND text=?3 AND json_extract(metadata,'$.id')=message_id)",params![task,id,text],|r|r.get(0))?;
                if !bound {
                    return Err(Stale);
                }
                for s in history(m)? {
                    output.push(StoredMessageSource {
                        message_id: id.into(),
                        caption: text.chars().take(160).collect(),
                        path: s["path"].as_str().ok_or(Unsupported)?.into(),
                        hash: s["hash"].as_str().ok_or(Unsupported)?.into(),
                        text: s["text"].as_str().ok_or(Unsupported)?.into(),
                    });
                }
            }
            Ok((workspace, output))
        })?;
        roots.check_project_workspace(&workspace)?;
        Ok(output)
    }
}
