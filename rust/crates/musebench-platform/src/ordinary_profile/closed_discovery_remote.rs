// The report carries the same non-secret snapshot as local file verification.
// A concrete URL only leaves the profile during an explicit, private review.
fn approved_endpoint(row: &ServerRow) -> Option<(String, Value)> {
    if row.transport != "streamable-http"
        || row.enabled
        || !row.supported
        || !row.approved
        || row.conflicted
        || row.required
    {
        return None;
    }
    let ServerDraft::Https { url, .. } = row.details.as_ref()? else {
        return None;
    };
    let endpoint = https(url).ok()?;
    let host = endpoint.domain()?.trim_end_matches('.');
    if endpoint.port().is_some()
        || !host.contains('.')
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".home.arpa")
    {
        return None;
    }
    let options: Value = serde_json::from_str(row.options_json.as_deref()?).ok()?;
    // ServerRow options are limited to the public presentation fields by
    // server_options. No credential or model-controlled headers are accepted.
    if options.get("env").is_some() {
        return None;
    }
    Some((endpoint.to_string(), options))
}

impl SourceReadiness {
    fn bind_remote(
        &mut self,
        scope: Option<&Arc<ExecutableScope>>,
        index: usize,
        row: &ServerRow,
        absent: bool,
        refs: Option<&BTreeSet<String>>,
    ) {
        if row.transport != "streamable-http" {
            return;
        }
        if !absent
            || refs.is_none_or(|names| names.iter().any(|n| n.eq_ignore_ascii_case(&row.name)))
        {
            self.checks.push("Remote discovery is unavailable while protected sign-in data or a saved binding may be required.".into());
            return;
        }
        if !self.issues.is_empty() || approved_endpoint(row).is_none() {
            self.checks.push("On-demand remote review requires an approved optional public HTTPS endpoint on port 443 with supported language and cache settings.".into());
            return;
        }
        self.remote = scope.map(|scope| ExecutableBinding {
            scope: scope.clone(),
            index,
            revision: row.revision.clone(),
        });
        if self.remote.is_some() {
            self.checks.push("Available for separate HTTPS review during an opted-in fresh Muse connection. No network request has been made.".into());
        }
    }
    pub fn can_review_remote(&self) -> bool {
        self.remote.is_some()
    }
}
impl SavedCustomize {
    pub(crate) fn verify_discovery_endpoint(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
    ) -> Result<String> {
        self.with_remote_review(shown, until, |url, _, _, _| Ok(url.to_owned()))
    }
    pub fn review_discovery_destination(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
    ) -> Result<(String, Value)> {
        self.with_remote_review(shown, until, |url, _, options, _| {
            Ok((url.to_owned(), options.get("headers").cloned().unwrap_or_else(|| serde_json::json!({}))))
        })
    }
    fn with_remote_review<T>(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
        run: impl FnOnce(&str, &ServerRow, &Value, &dyn Fn() -> bool) -> Result<T>,
    ) -> Result<T> {
        let review = shown.on_demand.as_ref().ok_or(Unsupported)?;
        let binding = review.remote.as_ref().ok_or(Unsupported)?;
        if self.uncertain
            || self.guidance.is_none()
            || Instant::now() >= until
            || shown.source != "Profile"
            || shown.kind != "streamable-http"
        {
            return Err(Stale);
        }
        let sources = Snapshot::read(self, until)?;
        if sources.stamp() != binding.scope.source {
            return Err(Stale);
        }
        let view = self.review_plugin_capabilities(until)?;
        let plugins = PluginSources::read(&view, until)?;
        let refs = chat_bindings(self, until)?;
        let (selection, row, url, options) = self.server_scope(until, |selection| {
            let profile = sources.catalog(self, selection)?;
            let scope = ExecutableScope::capture(self, &profile, &view)?.ok_or(Stale)?;
            if scope != *binding.scope {
                return Err(Stale);
            }
            let row = profile.rows.get(binding.index).ok_or(Stale)?;
            if row.name != shown.name || row.revision != binding.revision {
                return Err(Stale);
            }
            let names = SourceNames::inspect(&sources, &plugins)?;
            let mut fresh = names.readiness(row, &profile, true)?;
            fresh.bind_remote(
                Some(&binding.scope),
                binding.index,
                row,
                oauth_store_absent(self),
                refs.as_ref(),
            );
            if &fresh != review || !fresh.can_review_remote() {
                return Err(Stale);
            }
            let (url, options) = approved_endpoint(row).ok_or(Stale)?;
            Ok((selection.clone(), row.clone(), url, options))
        })?;
        let current = || {
            Instant::now() < until
                && selection.current(self, until).is_ok()
                && oauth_store_absent(self)
                && view.current(self, until).is_ok()
                && sources.unchanged(self, &selection, until).is_ok()
        };
        if !current() {
            return Err(Stale);
        }
        let output = run(&url, &row, &options, &current)?;
        if !current() {
            return Err(Stale);
        }
        Ok(output)
    }
    /// Explicit single-use inspection. A preview never reads a sign-in,
    /// initiates OAuth, sends a search string or dispatches a tool.
    pub fn preview_remote_catalog(
        &self,
        shown: &DiscoveryRow,
        endpoint: &str,
        headers: &Value,
        until: Instant,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<String>> {
        let live = || !cancelled.load(std::sync::atomic::Ordering::Acquire);
        let response = self.run_remote_discovery(
            shown, endpoint, headers, until, &serde_json::json!({"query": ""}),
            None, live, live, None,
        )?.map_err(|_| Unsupported)?;
        Self::catalog_names(&response)
    }

    pub(crate) fn run_remote_discovery(
        &self,
        shown: &DiscoveryRow,
        expected: &str,
        displayed_headers: &Value,
        until: Instant,
        search: &Value,
        call: Option<&musebench_core::discovery_server::Job>,
        live: impl Fn() -> bool,
        dispatch: impl Fn() -> bool,
        grant:Option<&DiscoveryGrant>,
    ) -> Result<std::result::Result<Value,&'static str>> {
        if !live() {
            return Err(Stale);
        }
        self.with_remote_review(shown,until,|url,row,options,current|{
            let headers = options.get("headers").cloned().unwrap_or_else(||serde_json::json!({}));
            if url != expected || &headers != displayed_headers {return Err(Stale)}
            let (field,max)=if call.is_some(){("tool_timeout_sec",300.)}else{("startup_timeout_sec",30.)};
            let seconds=options[field].as_f64().unwrap_or(max);
            if !seconds.is_finite() || seconds<=0. || seconds>max{return Err(Unsupported)}
            let deadline=until.min(Instant::now()+std::time::Duration::from_secs_f64(seconds));
            let mut definition=serde_json::json!({
                "name":row.name,"id":format!("global:{}",row.name),"revision":row.revision,
                "enabledTools":options["enabled_tools"],
                "disabledTools":options.get("disabled_tools").cloned().unwrap_or_else(||serde_json::json!([]))
            });
            if grant.is_some_and(|g| !g.matches(&self.roots.profile,shown,url)){return Err(Stale)}
            if let Some(grant)=grant { definition["authBindingRevision"]=Value::String(grant.revision()?.to_owned()); }
            let bearer=grant.map(|g|g.token(self,row,url)).transpose()?;
            let check=||live() && grant.is_none_or(DiscoveryGrant::active) && Instant::now()<deadline && current();
            if !check(){return Err(Stale)}
            let result=crate::process::discovery_remote::run(url,&headers,deadline,&check,&definition,search,call,&||check() && dispatch(),bearer.as_ref().map(|s|s.as_str()));
            if !check(){return Err(Stale)}
            Ok(result)
        })
    }
}
