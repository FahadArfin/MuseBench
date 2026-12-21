/// The original selected chat's saved choices and the catalog actually returned
/// by its authenticated, idle peer. Queued rows own independent option copies.
pub struct PrimaryModelOptions {
    opening: String,
    project: String,
    task: String,
    session: String,
    basis: String,
    visible: Value,
    catalog: Value,
}
impl PrimaryModelOptions {
    pub fn model(&self) -> Option<&str> {
        self.visible["model"].as_str()
    }
    pub fn reasoning(&self) -> &str {
        self.visible["reasoning"]
            .as_str()
            .expect("validated run options")
    }
    pub fn catalog(&self) -> &Value {
        &self.catalog
    }
}
impl OrdinaryMspSession {
    pub fn review_primary_model_options(
        &mut self,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Result<PrimaryModelOptions> {
        let task = self.selected_primary(peer, deadline).inspect_err(|_| {
            #[cfg(test)] eprintln!("retained-model-options: initial-selection");
        })?;
        let visible = options(&task).inspect_err(|_| {
            #[cfg(test)] eprintln!("retained-model-options: saved-options");
        })?;
        let catalog = self
            .retained_models(peer, deadline)
            .inspect_err(|_| { #[cfg(test)] eprintln!("retained-model-options: grant-admission"); })
            .and_then(|svc| svc.refresh(deadline))
            .inspect_err(|_| { #[cfg(test)] eprintln!("retained-model-options: catalog-refresh"); })
            .map_err(|_| Unsupported)?;
        if self.selected_primary(peer, deadline).inspect_err(|_| {
            #[cfg(test)] eprintln!("retained-model-options: final-selection");
        })? != task {
            #[cfg(test)] eprintln!("retained-model-options: task-changed");
            return Err(Stale);
        }
        Ok(PrimaryModelOptions {
            opening: self.opening_command.clone(),
            project: self.project_id().into(),
            task: self.task_id().into(),
            session: self.id.clone(),
            basis: self.source.basis.task.clone(),
            visible,
            catalog,
        })
    }
    pub fn save_primary_model_options(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryModelOptions,
        model: &str,
        reasoning: &str,
        deadline: Instant,
    ) -> Result<PrimaryModelOptions> {
        if self.opening_command != review.opening
            || self.id != review.session
            || self.source.project != review.project
            || self.source.task != review.task
            || self.source.basis.task != review.basis
        {
            return Err(Stale);
        }
        let mut current = self.review_primary_model_options(peer, deadline)?;
        let choice = |catalog: &Value| {
            catalog["models"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == model))
                .cloned()
        };
        let row = choice(&review.catalog).ok_or(Unsupported)?;
        if current.visible != review.visible
            || choice(&current.catalog).as_ref() != Some(&row)
            || current.catalog["source"] != review.catalog["source"]
        {
            return Err(Stale);
        }
        if !row["efforts"]
            .as_array()
            .is_some_and(|efforts| efforts.iter().any(|e| e == reasoning))
        {
            return Err(Unsupported);
        }
        let mut next = current.visible.clone();
        next["model"] = json!(model);
        next["reasoning"] = json!(reasoning);
        exec_turn::validate_options(&next, true)?;
        if next != current.visible {
            self.source.edit_with_app(
                deadline,
                |_, task, app| {
                    if options(task)? != current.visible
                        || app["activeProject"]["id"] != review.project
                        || app["task"]["id"] != review.task
                    {
                        return Err(Stale);
                    }
                    task["runOptions"] = next.clone();
                    Ok(())
                },
                |after| {
                    let stored: Value =
                        serde_json::from_str(&after.task).map_err(|_| Unsupported)?;
                    if stored["runOptions"] != next {
                        return Err(Stale);
                    }
                    Ok(())
                },
            )?;
            current.visible = next;
            current.basis = self.source.basis.task.clone();
        }
        Ok(current)
    }
}
