// Only the selected ordinary project declaration is admitted to the private
// direct-check owner. The task itself and its messages do not cross this API.
impl OrdinarySourceRoots {
    // refreshScripts hydrates these three display fields on activeProject while the
    // project row and project list retain the original descriptor until a new open.
    // Root, original instructions and every other saved field must match exactly.
    pub(crate) fn selected_project_matches(active: &Value, stored: &Value) -> bool {
        let (Some(a), Some(p)) = (active.as_object(), stored.as_object()) else {
            return false;
        };
        let derived = |k: &str| matches!(k, "scripts" | "branch" | "repositoryUrl");
        a.iter()
            .filter(|(k, _)| !derived(k))
            .all(|(k, v)| p.get(k) == Some(v))
            && p.keys().filter(|k| !derived(k)).all(|k| a.contains_key(k))
            && [active, stored].iter().all(|v| {
                (v["scripts"].is_null()
                    || v["scripts"].as_object().is_some_and(|o| {
                        o.len() <= 512
                            && o.values()
                                .all(|s| s.as_str().is_some_and(|s| s.len() <= 8192))
                    }))
                    && ["branch", "repositoryUrl"]
                        .iter()
                        .all(|k| v[*k].is_null() || v[*k].as_str().is_some_and(|s| s.len() <= 8192))
            })
    }
    pub(crate) fn goal_validation_workspace(
        &self,
        root: &str,
    ) -> Result<OrdinaryModelWorkspace, ProfileError> {
        let workspace = self.hold_project_workspace(root)?;
        self.check_project_workspace(&workspace)?;
        Ok(workspace)
    }
    pub(crate) fn check_goal_validation_workspace(
        &self,
        workspace: &OrdinaryModelWorkspace,
    ) -> Result<(), ProfileError> {
        self.check_project_workspace(workspace)
    }
    pub(crate) fn project_script_declaration(
        &self,
        project: &str,
        task: Option<&str>,
        worktree: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_bootstrap_project_db(project,deadline,|db|{
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let raw:Option<(String,String)>=db.query_row("SELECT p.json,json_extract(a.json,'$.activeProject') FROM app a JOIN projects p ON p.id=?1
                WHERE a.id=1 AND json_extract(a.json,'$.activeProject.id')=p.id
                  AND json_extract(a.json,'$.task.id') IS ?2
                  AND (?2 IS NULL OR EXISTS(SELECT 1 FROM tasks t WHERE t.id=?2 AND json_extract(t.json,'$.projectId')=p.id AND json_extract(t.json,'$.id')=t.id))
                  AND json_extract(p.json,'$.id')=p.id
                  AND length(CAST(json_extract(a.json,'$.activeProject') AS BLOB))<=524288
                  AND length(CAST(p.json AS BLOB))<=524288",params![project,task],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let value=raw.map(|(stored,active)|{
                let p:Value=serde_json::from_str(&stored).map_err(|_|ReadError::Compatibility)?;
                let current:Value=serde_json::from_str(&active).map_err(|_|ReadError::Compatibility)?;
                if !Self::selected_project_matches(&current,&p){return Err(ReadError::Compatibility);}
                if worktree.is_some_and(|id|current["worktree"]["id"].as_str()!=Some(id)){return Err(ReadError::Stale);}
                Ok(current)
            }).transpose()?;
            Ok(value.map(|p|json!({"projectId":project,"taskId":task,"root":p["root"],"scripts":p["scripts"],"validationScripts":p["validationScripts"]})))
        }).map(|v|v.flatten())
    }
}
