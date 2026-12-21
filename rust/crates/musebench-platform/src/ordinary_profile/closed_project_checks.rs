use super::*;

mod diagnostics {
    include!("closed_project_check_diagnostics.rs");
}
mod results {
    include!("closed_project_check_results.rs");
}

pub struct SavedProjectChecks {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: Option<String>,
    location: String,
    record: Value,
    head: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    revision: String,
    scripts: Value,
    validation: Vec<String>,
    report: results::Report,
}
impl SavedProjectChecks {
    pub(crate) fn recover_selected(
        roots: &OrdinarySourceRoots,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<bool> {
        check_capture::recover(roots, project, task, deadline)
    }
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let catalog = || {
            read_closed_db(&roots, deadline, |db| {
                let target = refresh_target(db, project, task)?;
                let app = json_value(&target.app)?;
                let selected = &app["activeProject"];
                let location = selected["root"].as_str().ok_or(Unsupported)?.to_owned();
                let proof = if selected["worktree"].is_null() {
                    None
                } else {
                    Some(managed_checkout::ManagedCheckout::open(&roots, &location)?)
                };
                let (record, head) = proof
                    .as_ref()
                    .map(|p| (p.record().clone(), p.head.clone()))
                    .unwrap_or_default();
                initial(&roots, db, project, task, &record)?;
                let validation = results::validation_profile(selected)?;
                if selected["scripts"].as_object().is_none_or(|m| {
                    m.len() > 512
                        || m.values()
                            .any(|v| v.as_str().is_none_or(|s| s.len() > 8192))
                }) {
                    return Err(Unsupported);
                }
                Ok((
                    location,
                    record,
                    head,
                    selected["scripts"].clone(),
                    results::Report::capture(&app["task"], &validation),
                    validation,
                ))
            })
        };
        let (file, stamp, epoch, (location, record, head, scripts, report, validation)) =
            match catalog() {
                Err(Unsupported) if task.is_some() => {
                    if !check_capture::recover(&roots, project, task.ok_or(Unsupported)?, deadline)?
                    {
                        return Err(Unsupported);
                    }
                    catalog()?
                }
                other => other?,
            };
        let captured =
            source::SourceCapture::open_for_navigation(&roots, &location, deadline, true)?;
        if captured.scripts != scripts {
            return Err(Stale);
        }
        Ok(Self {
            profile,
            project: project.into(),
            task: task.map(str::to_owned),
            location,
            record,
            head,
            file,
            stamp,
            epoch,
            revision: captured.revision.clone(),
            scripts,
            validation,
            report,
        })
    }
    pub fn scripts(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        self.scripts
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| {
                let s = v.as_str()?;
                Some((k.as_str(), s, GoalValidationReview::supports_setup(k, s)))
            })
    }
    pub fn validation(&self) -> &[String] {
        &self.validation
    }
    pub fn has_task(&self) -> bool {
        self.task.is_some()
    }
    pub fn project(&self) -> &str {
        &self.project
    }
    pub fn task(&self) -> Option<&str> {
        self.task.as_deref()
    }
    fn current(
        &self,
        roots: &OrdinarySourceRoots,
        deadline: Instant,
    ) -> Result<source::SourceCapture> {
        let (file, stamp, epoch, _) = read_closed_db(roots, deadline, |db| {
            initial(roots, db, &self.project, self.task.as_deref(), &self.record)
        })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        let capture =
            source::SourceCapture::open_for_navigation(roots, &self.location, deadline, true)?;
        if capture.revision != self.revision || capture.scripts != self.scripts {
            return Err(Stale);
        }
        if !self.record.is_null() {
            let p = managed_checkout::ManagedCheckout::open(roots, &self.location)?;
            if p.record() != &self.record || p.head != self.head {
                return Err(Stale);
            }
        }
        Ok(capture)
    }
    pub fn can_select(&self, script: &str) -> bool {
        GoalValidationReview::valid_script_name(script) && self.scripts[script].is_string()
    }
    pub fn valid_profile(&self, names: &[String]) -> bool {
        !names.is_empty()
            && names.len() <= 8
            && names.iter().collect::<BTreeSet<_>>().len() == names.len()
            && names.iter().all(|name| self.can_select(name))
    }
    pub fn save_validation(&self, names: &[String], deadline: Instant) -> Result<()> {
        if !self.valid_profile(names) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        // Verify the same source snapshot during commit that matched the review.
        let source = self.current(&roots, deadline)?;
        let (after, expected) = commit_closed(
            &roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                let selected = refresh_target(db, &self.project, self.task.as_deref())?;
                let mut a = json_value(&selected.app)?;
                if a["activeProject"]["scripts"] != self.scripts || source.scripts != self.scripts {
                    return Err(Stale);
                }
                let mut p = selected.project;
                p["validationScripts"] = json!(names);
                let entry = a["projects"]
                    .as_array_mut()
                    .and_then(|s| s.iter_mut().find(|p| p["id"] == self.project))
                    .ok_or(Stale)?;
                *entry = p.clone();
                a["activeProject"]["validationScripts"] = json!(names);
                a["error"] = Value::Null;
                if db.execute(
                    "UPDATE projects SET json=?1 WHERE id=?2",
                    params![p.to_string(), self.project],
                )? != 1
                {
                    return Err(Stale);
                }
                let after = a.to_string();
                if after.len() > MEMBERS_LIMIT as usize
                    || db.execute(
                        "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                        params![after, selected.app],
                    )? != 1
                {
                    return Err(Stale);
                }
                Ok(after)
            },
            || source.verify(&roots, deadline),
        )?;
        let (id, _, epoch, raw) = read_closed_db(&roots, deadline, |db| {
            Ok(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .map_err(|_| Unknown)?;
        if id != self.file || epoch != expected || raw != after {
            return Err(Unknown);
        }
        Ok(())
    }
    pub fn review_script(
        &self,
        script: &str,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        deadline: Instant,
    ) -> Result<SavedWorktreeSetup> {
        self.command(
            vec![script.to_owned()],
            RunScope::Single,
            node,
            selection,
            None,
            deadline,
        )
    }
    pub fn review_validation(
        &self,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        deadline: Instant,
    ) -> Result<SavedWorktreeSetup> {
        self.command(
            self.validation.clone(),
            RunScope::Validation,
            node,
            selection,
            None,
            deadline,
        )
    }
    pub fn review_action(
        &self,
        manifest: Arc<crate::ordinary_profile::SavedProjectActions>,
        id: &str,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        deadline: Instant,
    ) -> Result<SavedWorktreeSetup> {
        if manifest.project() != self.project
            || Some(manifest.task()) != self.task.as_deref()
            || !manifest.belongs_to(&self.profile)
        {
            return Err(Stale);
        }
        manifest.verify(deadline)?;
        let row = manifest
            .actions()
            .iter()
            .find(|a| a.id == id)
            .ok_or(Stale)?
            .clone();
        let command = row.command.as_deref().ok_or(Unsupported)?;
        let details = json!({"id":row.id,"name":row.name,"definitionRevision":manifest.revision(),"cwd":row.folder,"shell":row.shell,"platform":"win32","timeoutSeconds":row.timeout_seconds});
        let folders = manifest.hold_action_folder(id, deadline)?;
        if !Path::new(&row.folder).starts_with(&self.location) {
            return Err(Stale);
        }
        self.command(
            vec![row.name.clone()],
            RunScope::Named(NamedAuthority {
                details,
                _folders: folders,
                verify: Box::new(move |until| manifest.verify(until).is_ok()),
            }),
            node,
            selection,
            Some((command, Path::new(&row.folder))),
            deadline,
        )
    }
    fn command(
        &self,
        names: Vec<String>,
        scope: RunScope,
        node: Arc<VerifiedGoalNode>,
        selection: &str,
        named: Option<(&str, &Path)>,
        deadline: Instant,
    ) -> Result<SavedWorktreeSetup> {
        let task = self.task.as_deref().ok_or(Unsupported)?;
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        self.current(&roots, deadline)?;
        let declared = GoalValidationReview::capture_scripts(
            self.profile.clone(),
            &self.project,
            Some(task),
            node,
            selection,
            &names,
            self.record["id"].as_str(),
            matches!(scope, RunScope::Validation),
            named,
            deadline,
        )
        .map_err(|_| Unsupported)?;
        Ok(SavedWorktreeSetup {
            profile: self.profile.clone(),
            project: self.project.clone(),
            task: self.task.clone(),
            record: self.record.clone(),
            head: self.head.clone(),
            file: self.file,
            stamp: self.stamp.clone(),
            epoch: self.epoch,
            title: String::new(),
            revision: self.revision.clone(),
            declared,
            names,
            location: self.location.clone(),
            scope,
        })
    }
}
