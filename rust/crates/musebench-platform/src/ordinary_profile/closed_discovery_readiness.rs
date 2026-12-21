// Static checks for explicitly disabled profile definitions. This report
// contains no execution inputs, selected sources, grants or sign-in state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceReadiness {
    pub summary: &'static str,
    pub issues: Vec<&'static str>,
    pub checks: Vec<String>,
    executable: Option<ExecutableBinding>,
    remote: Option<ExecutableBinding>,
}

struct SourceNames<'a> {
    definitions: Members<'a>,
    aliases: BTreeSet<String>,
    project: &'a BTreeSet<String>,
    plugins: &'a PluginSources,
    gateway_conflicts: Vec<&'static str>,
}

impl<'a> SourceNames<'a> {
    fn inspect(snapshot: &'a Snapshot, plugins: &'a PluginSources) -> Result<Self> {
        // Count the keys of every definition, including withheld records.
        // A hidden or malformed entry still occupies its name.
        let (_, definitions) = settings(snapshot.settings())?;
        let mut names = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        for name in definitions.keys() {
            let key = name.to_ascii_lowercase();
            if !names.insert(key.clone()) {
                aliases.insert(key);
            }
        }
        let project = &snapshot.layers.names;
        let mut gateway_conflicts = Vec::new();
        const GATEWAY: &str = "musebench_discovery";
        if names.contains(GATEWAY) {
            gateway_conflicts.push("The profile already defines musebench_discovery.");
        }
        if project.contains(GATEWAY) {
            gateway_conflicts
                .push("Project or ancestor settings already define musebench_discovery.");
        }
        if plugins.names.contains(GATEWAY) {
            gateway_conflicts.push("An enabled plugin already declares musebench_discovery.");
        }
        Ok(Self {
            definitions,
            aliases,
            project,
            plugins,
            gateway_conflicts,
        })
    }

    fn readiness(
        &self,
        row: &ServerRow,
        profile: &ServerReview,
        project_selected: bool,
    ) -> Result<SourceReadiness> {
        let key = row.name.to_ascii_lowercase();
        let mut issues = self.gateway_conflicts.clone();
        let mut checks = Vec::new();
        if reserved(&row.name) {
            issues.push("This name is reserved. Use a different profile source name.");
        }
        if self.aliases.contains(&key) {
            issues.push("Another profile entry uses this name with different capitalization.");
        }
        if self.project.contains(&key) {
            issues.push("A project or ancestor declaration uses the same name. Inspect project MCP settings.");
        }
        if self.plugins.names.contains(&key) {
            issues.push("An enabled plugin declares the same MCP name. Inspect installed plugins.");
        }
        if !project_selected {
            issues.push("Select a project and refresh to check project and ancestor names.");
        }
        if self.plugins.uncertain {
            issues.push("Some plugin names could not be verified. A conflict may be hidden.");
        }
        if issues.is_empty() {
            checks.push("No name or gateway conflict found in the inspected settings.".into());
        }
        if !row.supported {
            // Only inspect the shape of the record. Unsupported definitions
            // can contain arbitrary command lines, headers and private values.
            let raw = self.definitions.get(&row.name).ok_or(Stale)?;
            let fields = map(raw.get())?;
            checks.push(match (fields.contains_key("command"), fields.contains_key("url")) {
                (true, false) => "Local command declared. The stdio configuration is unverified.",
                (false, true) => "Remote address declared. The HTTP configuration is unverified.",
                (true, true) => "Conflicting transport fields. The definition specifies both a command and a URL.",
                (false, false) => "No command or URL is defined.",
            }.into());
            issues.push("The native MCP editor could not validate this definition. Review its fields before use.");
        } else {
            if !row.approved {
                issues.push(
                    "No matching review for the disabled definition. Inspect it in MCP settings.",
                );
            }
            // The profile editor only emits this limited projection after
            // validating the entire entry. Do not read commands or arguments.
            let options: Value = serde_json::from_str(row.options_json.as_deref().ok_or(Stale)?)
                .map_err(|_| Stale)?;
            let count = |field: &str| options[field].as_array().map_or(0, Vec::len);
            let fields = |field: &str| options[field].as_object().map_or(0, |map| map.len());
            match row.transport {
                "stdio" => {
                    let framing = match options.get("framing").and_then(Value::as_str) {
                        None | Some("auto") => "automatic framing",
                        Some("line_delimited_json") => "line-delimited JSON",
                        _ => {
                            issues.push("On-demand stdio requires automatic or line-delimited JSON framing.");
                            "unsupported framing"
                        }
                    };
                    checks.push(format!(
                        "Local stdio · {framing} · {} environment overrides",
                        fields("env")
                    ));
                    let folder = match profile.checked_folder(&options) {
                        Ok(None) => "Working folder defaults to the selected project.",
                        Ok(Some(_)) => "Working folder is configured within the project by path.",
                        Err(_) => {
                            issues.push("The configured working folder could not be matched to this project.");
                            "Working folder scope unverified."
                        }
                    };
                    checks.push(folder.into());
                    checks.push("The settings review does not check file identity or environment availability.".into());
                    if local_image_command(row).is_none() {
                        checks.push("File verification requires an absolute Windows .exe path with an uppercase drive letter.".into());
                    }
                }
                "streamable-http" => {
                    checks.push(format!(
                        "Remote HTTPS · streamable HTTP · {} configured headers",
                        fields("headers")
                    ));
                    checks.push("Network reachability, server capabilities and authentication were not checked.".into());
                }
                _ => return Err(Stale),
            }
            let startup = options["startup_timeout_sec"].as_f64().unwrap_or(30.0);
            let call = options["tool_timeout_sec"].as_f64().unwrap_or(300.0);
            checks.push(format!(
                "Timeouts · startup {startup} s · tool call {call} s"
            ));
            if startup > 30.0 {
                issues.push("Startup timeout exceeds the 30-second on-demand limit.");
            }
            if call > 300.0 {
                issues.push("Tool timeout exceeds the 300-second on-demand limit.");
            }
            let allowed = if options.get("enabled_tools").is_some() {
                format!("{} allowed", count("enabled_tools"))
            } else {
                "no allowlist".into()
            };
            checks.push(format!(
                "Tool filters · {allowed} · {} excluded",
                count("disabled_tools")
            ));
        }
        let summary = if issues.is_empty() {
            "Local settings checks passed"
        } else {
            "Review needed"
        };
        Ok(SourceReadiness {
            summary,
            issues,
            checks,
            executable: None,
            remote: None,
        })
    }
}
