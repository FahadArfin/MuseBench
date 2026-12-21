use crate::ordinary_profile::native::ordinary_exec_config::McpImage;

// Retain only identities and fingerprints. No file handle, command, argument,
// environment or folder path crosses from the settings owner to this report.
#[derive(Clone, PartialEq, Eq)]
struct ExecutableScope {
    selection: Selection,
    source: SourceStamp,
    plugins: String,
    workspace: Identity,
    context: [u8; 32],
}

impl ExecutableScope {
    fn capture(
        owner: &SavedCustomize,
        profile: &ServerReview,
        view: &PluginCapabilityReview,
    ) -> Result<Option<Self>> {
        if !cfg!(feature = "standalone-image") {
            return Ok(None);
        }
        let (Some(g), Some(root)) = (&owner.guidance, &profile.project_root) else {
            return Ok(None);
        };
        let selected = g
            .workspace
            .as_ref()
            .and_then(|w| w.held.last())
            .ok_or(Stale)?;
        if profile.selection != view.selection
            || profile.source.dirs != view.source.dirs
            || profile.source.settings != view.source.settings
            || profile.source.reviews != view.source.reviews
            || profile.source.reviews.map(|s| s.0) != owner.slot_identity
            || profile.source.reviews.map(|s| s.1) != owner.slot
        {
            return Err(Stale);
        }
        let context =
            serde_json::to_vec(&(g.project.as_deref().ok_or(Stale)?, g.task.as_deref(), root))
                .map_err(|_| Stale)?;
        Ok(Some(Self {
            selection: profile.selection.clone(),
            source: profile.source.clone(),
            plugins: view.revision.clone(),
            workspace: selected.facts.identity,
            context: Sha256::digest(context).into(),
        }))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ExecutableBinding {
    scope: Arc<ExecutableScope>,
    index: usize,
    revision: String,
}

impl std::fmt::Debug for ExecutableBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExecutableBinding(..)")
    }
}

// This is a lexical check only. Listing sources must never resolve a program
// name, look on PATH, or open the configured executable.
fn local_image_command(row: &ServerRow) -> Option<&str> {
    let ServerDraft::Stdio { command, .. } = row.details.as_ref()? else {
        return None;
    };
    (command.to_ascii_lowercase().ends_with(".exe") && McpImage::valid_cwd(command))
        .then_some(command.as_str())
}

// Use only the argument vector from the freshly parsed, approved profile.
// Settings validation already rejects control characters and sensitive values.
// Bound the complete display and leave space for CRT quoting and the image path.
fn launch_settings(row: &ServerRow, options: &Value) -> Option<crate::ordinary_profile::DiscoveryStartup> {
    let ServerDraft::Stdio { args, .. } = row.details.as_ref()? else { return None };
    let units: usize = args.iter().map(|s| s.encode_utf16().count() + 3).sum();
    if units > 8192 || row.required { return None; }
    // The profile parser has already applied public_server_fields to env.
    let environment = match options.get("env") {
        Some(fields) => serde_json::from_value(fields.clone()).ok()?,
        None => Default::default(),
    };
    Some(crate::ordinary_profile::DiscoveryStartup { arguments: args.to_vec(), environment })
}

impl SourceReadiness {
    fn bind_executable(
        &mut self,
        scope: Option<&Arc<ExecutableScope>>,
        index: usize,
        row: &ServerRow,
    ) {
        if !self.issues.is_empty()
            || row.enabled
            || !row.supported
            || !row.approved
            || row.conflicted
            || row.transport != "stdio"
            || local_image_command(row).is_none()
        {
            return;
        }
        self.executable = scope.map(|scope| ExecutableBinding {
            scope: scope.clone(),
            index,
            revision: row.revision.clone(),
        });
    }

    pub fn can_verify_executable(&self) -> bool {
        self.executable.is_some()
    }
}

impl DiscoveryRow {
    // Resume a selection only if the non-volatile facts still agree. Chat
    // rows advance when the model reports tool activity, so each prompt
    // captures and checks its own fresh database selection separately.
    pub(crate) fn same_discovery_source(&self, other: &Self) -> bool {
        let binding = |row: &Self| {
            let readiness=row.on_demand.as_ref()?;
            readiness.executable.as_ref().or(readiness.remote.as_ref()).cloned()
        };
        let (Some(a), Some(b)) = (binding(self), binding(other)) else {
            return false;
        };
        self.kind == other.kind && self.name == other.name
            && a.revision == b.revision
            && a.scope.plugins == b.scope.plugins
            && a.scope.context == b.scope.context
            && a.scope.workspace == b.scope.workspace
            && a.scope.source == b.scope.source
    }
}

impl SavedCustomize {
    /// A separate, explicit inspection. The caller supplies a redacted row,
    /// never a path. Only the fresh, approved, disabled entry supplies inputs.
    pub fn verify_discovery_executable(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
    ) -> Result<(String, Option<(String, String, crate::ordinary_profile::DiscoveryStartup)>)> {
        self.with_discovery_image(shown, until, |image, command, cwd, _, _, startup, _| {
            Ok((
                image.sha256().to_owned(),
                startup.map(|settings| (command.to_owned(), cwd.to_owned(), settings)),
            ))
        })
    }

    /// Called only from a separate foreground launch confirmation. Never accept
    /// paths or arguments from that surface. Reconstruct the whole selection.
    pub fn preview_discovery_catalog(
        &self,
        shown: &DiscoveryRow,
        sha256: &str,
        displayed_startup: &crate::ordinary_profile::DiscoveryStartup,
        until: Instant,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<String>> {
        use std::sync::atomic::Ordering;
        let value = self.run_discovery_job(
            shown,
            sha256,
            displayed_startup,
            until,
            &serde_json::json!({"query":""}),
            None,
            || !cancelled.load(Ordering::Acquire),
            || true,
        )?;
        Self::catalog_names(&value)
    }

    fn catalog_names(value: &Value) -> Result<Vec<String>> {
        Ok(value["sources"][0]["tools"]
            .as_array()
            .ok_or(Unsupported)?
            .iter()
            .filter_map(|tool| {
                let name = tool["name"].as_str()?;
                (name.len() <= 128
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
                .then(|| name.to_owned())
            })
            .collect())
    }

    pub(crate) fn run_discovery_job(
        &self,
        shown: &DiscoveryRow,
        sha256: &str,
        displayed_startup: &crate::ordinary_profile::DiscoveryStartup,
        until: Instant,
        search: &Value,
        call: Option<&musebench_core::discovery_server::Job>,
        live: impl Fn() -> bool,
        dispatch: impl FnOnce() -> bool,
    ) -> Result<Value> {
        let active = || live() && Instant::now() < until;
        if !active() || sha256.len() != 64 {
            return Err(Stale);
        }
        self.with_discovery_image(shown,until,|image,command,cwd,options,row,startup,current|{
            if !active() || image.sha256()!=sha256 || !current(){return Err(Stale)}
            let settings = startup.ok_or(Stale)?;
            if &settings != displayed_startup { return Err(Stale); }
            let startup=options["startup_timeout_sec"].as_f64().unwrap_or(30.);
            if !startup.is_finite() || startup<=0. || startup>30. {return Err(Unsupported)}
            let seconds=if call.is_some(){options["tool_timeout_sec"].as_f64().unwrap_or(300.)}else{startup};
            if !seconds.is_finite() || seconds<=0. || seconds>300. {return Err(Unsupported)}
            let limit=until.min(Instant::now()+std::time::Duration::from_secs_f64(seconds));
            let definition=serde_json::json!({
                "name":row.name,"id":format!("global:{}",row.name),"revision":row.revision,
                "enabledTools":options["enabled_tools"],
                "disabledTools":options.get("disabled_tools").cloned().unwrap_or_else(||serde_json::json!([]))
            });
            let home=self.roots.discovery_environment(sha256,&row.revision).map_err(|_|Unsupported)?;
            let check=|| active() && image.current() && current();
            if !check() || !dispatch(){return Err(Stale)}
            let names=crate::process::list_reviewed_source(
                image.held_file(),std::path::Path::new(command),std::path::Path::new(cwd),
                &home,&settings,limit,check,&definition,search,call,
            ).map_err(|error| match error {
                crate::process::ProcessError::CleanupUnknown => Unknown,
                _ if !check() => Stale,
                _ => Unsupported,
            })?;
            if !check(){return Err(Stale)}
            Ok(names)
        })
    }

    fn with_discovery_image<T>(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
        inspect: impl FnOnce(
            &McpImage,
            &str,
            &str,
            &Value,
            &ServerRow,
            Option<crate::ordinary_profile::DiscoveryStartup>,
            &dyn Fn() -> bool,
        ) -> Result<T>,
    ) -> Result<T> {
        let review = shown.on_demand.as_ref().ok_or(Unsupported)?;
        let expected = review.executable.as_ref().ok_or(Unsupported)?;
        if self.uncertain
            || Instant::now() >= until
            || self.guidance.is_none()
            || shown.source != "Profile"
            || shown.kind != "stdio"
        {
            return Err(Stale);
        }
        let sources = Snapshot::read(self, until)?;
        if sources.stamp() != expected.scope.source {
            return Err(Stale);
        }
        let view = self.review_plugin_capabilities(until)?;
        let plugins = PluginSources::read(&view, until)?;
        // Pin the selected database only during admission. A child may run
        // for minutes while the foreground session needs controller access.
        let (selection,image,command,cwd,options,row,eligible)=self.server_scope(until, |selection| {
            let profile = sources.catalog(self, selection)?;
            let scope = ExecutableScope::capture(self, &profile, &view)?.ok_or(Stale)?;
            if scope != *expected.scope {
                return Err(Stale);
            }
            let row = profile.rows.get(expected.index).ok_or(Stale)?;
            if row.enabled || row.name != shown.name || row.revision != expected.revision {
                return Err(Stale);
            }
            let names = SourceNames::inspect(&sources, &plugins)?;
            let mut fresh = names.readiness(row, &profile, true)?;
            fresh.bind_executable(Some(&expected.scope), expected.index, row);
            if fresh != *review || !fresh.can_verify_executable() {
                return Err(Stale);
            }
            let command = local_image_command(row).ok_or(Stale)?;
            let options: Value = serde_json::from_str(row.options_json.as_deref().ok_or(Stale)?)
                .map_err(|_| Stale)?;
            let cwd = profile
                .checked_folder(&options)?
                .or(profile.project_root.as_deref())
                .ok_or(Stale)?;
            let workspace = self
                .guidance
                .as_ref()
                .and_then(|g| g.workspace.as_ref())
                .ok_or(Stale)?;
            view.current(self, until)?;
            sources.unchanged(self, selection, until)?;
            let image =
                McpImage::for_server(command, Some(cwd), workspace).map_err(|_| Unsupported)?;
            view.current(self, until)?;
            sources.unchanged(self, selection, until)?;
            let eligible = launch_settings(row, &options);
            Ok((selection.clone(),image,command.to_owned(),cwd.to_owned(),options,row.clone(),eligible))
        })?;
        let current = || {
            Instant::now() < until
                && selection.current(self, until).is_ok()
                && view.current(self, until).is_ok()
                && sources.unchanged(self, &selection, until).is_ok()
        };
        if !current() {
            return Err(Stale);
        }
        let result = inspect(&image, &command, &cwd, &options, &row, eligible, &current)?;
        if !image.current() || !current() {
            return Err(Stale);
        }
        Ok(result)
    }
}
