#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prepared {
    prompt_hash: String,
    revision: Option<String>,
    history_mode: String,
    characters: u64,
    messages: u64,
    shortened: u64,
    personal: Option<String>,
    project: Option<String>,
    sources: Vec<Source>,
    instruction_snapshot: Option<Instructions>,
    recent: Option<Recent>,
}
#[derive(Deserialize)]
struct Instructions {
    version: u64,
    personal: String,
    project: String,
}
#[derive(Deserialize)]
struct Source {
    path: String,
    hash: String,
    characters: u64,
}
#[derive(Deserialize)]
struct Recent {
    digest: String,
    characters: u64,
    messages: u64,
}
impl Prepared {
    fn display(&self) -> Vec<String> {
        let mut rows = vec![
            format!("Request SHA-256 · {}", self.prompt_hash),
            format!(
                "Workspace revision · {}",
                self.revision.as_deref().unwrap_or("Unavailable")
            ),
            format!("Prepared request · {} characters", count(self.characters)),
            format!(
                "Conversation · {} · {} app-included messages · {} shortened",
                self.history_mode,
                count(self.messages),
                count(self.shortened)
            ),
        ];
        if let Some(recent) = &self.recent {
            rows.push(format!(
                "Recent local excerpts · {} messages · {} characters · {}",
                count(recent.messages),
                count(recent.characters),
                recent.digest
            ));
        }
        if let Some(i) = &self.instruction_snapshot {
            rows.push(format!(
                "App settings v{} · Personal {} · Project {}",
                i.version, i.personal, i.project
            ));
        }
        rows.push(format!(
            "Personal instructions · {}",
            self.personal.as_deref().unwrap_or("None included")
        ));
        rows.push(format!(
            "Project instructions · {}",
            self.project.as_deref().unwrap_or("None included")
        ));
        rows.extend(self.sources.iter().map(|s| {
            format!(
                "{} · {} characters · {}",
                s.path,
                count(s.characters),
                s.hash
            )
        }));
        rows
    }
}
