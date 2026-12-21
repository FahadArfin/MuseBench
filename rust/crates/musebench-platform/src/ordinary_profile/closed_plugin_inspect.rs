// Read-only Muse CLI inspection. General summaries are classified. Only
// the explicit, private review gets a complete, pinned command projection.
use super::*;
use profile_servers::{PluginInventory, SettingsReview, configuration_digest};
use std::collections::BTreeSet;
use zeroize::{Zeroize, Zeroizing};

mod projection { include!("closed_plugin_projection.rs"); }

pub struct CliPluginInspection {
    pub id: String,
    pub inventory: String,
    pub inventory_reviewed: bool,
    pub package: String,
    pub enabled: bool,
    pub rows: Vec<Capability>,
    pub(in crate::ordinary_profile::native) identity: String,
    pub(in crate::ordinary_profile::native) trusted_snapshot: String,
    programs: projection::Programs,
}

impl CliPluginInspection {
    pub(in crate::ordinary_profile::native) fn images_current(&self) -> bool {
        self.programs.current()
    }

    pub(in crate::ordinary_profile::native) fn into_images(
        mut self,
    ) -> Vec<crate::ordinary_profile::native::ordinary_exec_config::McpImage> {
        for row in &mut self.rows {
            if let Some(command) = &mut row.command_preview { command.zeroize(); }
        }
        self.programs.into_images()
    }
}

pub struct Capability {
    pub stable: String,
    pub definition: String,
    pub source: String,
    pub status: &'static str,
    pub saved: &'static str,
    pub details: String,
    pub effect: String,
    pub arguments: String,
    pub origin: String,
    pub warning: Option<&'static str>,
    /// Exact argv and behavior for the dedicated local confirmation only.
    /// A positive decision also requires an enabled, reviewed installation.
    pub command_preview: Option<String>,
    pub(in crate::ordinary_profile::native) decision: Option<bool>,
}

fn key(value: &Value) -> Result<&str> {
    value.as_str().filter(|s| PluginInventory::display_part(s)).ok_or(Unsupported)
}

fn hash(value: &Value) -> Result<&str> {
    value.as_str().filter(|s| s.strip_prefix("sha256:").is_some_and(|h|
        h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    )).ok_or(Unsupported)
}

fn cache_path(value: &str) -> String {
    let value = value.replace('/', "\\");
    value.strip_prefix(r"\\?\").unwrap_or(&value).to_owned()
}

pub(in crate::ordinary_profile::native) fn check_record(raw: &Value, native: &Value, root: &str) -> Result<bool> {
    let mut expected = raw.as_object().cloned().ok_or(Unsupported)?;
    let mut reported = native["record"].as_object().cloned().ok_or(Unsupported)?;
    let path = reported.get("cache_path").and_then(Value::as_str).ok_or(Unsupported)?;
    if cache_path(path) != cache_path(root) { return Err(Stale); }
    reported.insert("cache_path".into(), Value::String(root.into()));
    expected.insert("cache_path".into(), Value::String(root.into()));
    expected.remove("agent_definition_inventory");
    let mut imported = false;
    if let Some(v) = expected.get_mut("manifest_family") {
        let family = match v.as_str() {
            Some("muse" | "native") => "native",
            Some("claude" | "claude-compatible") => "claude-compatible",
            Some("codex" | "codex-compatible") => "codex-compatible",
            _ => return Err(Unsupported),
        };
        if native["plugin"]["manifest_family"] != family { return Err(Stale); }
        *v = Value::String(family.to_owned());
        imported = family != "native";
        if imported { expected.remove("compatibility"); }
    }
    if configuration_digest(&Value::Object(expected))? != configuration_digest(&Value::Object(reported))? {
        return Err(Stale);
    }
    Ok(imported)
}

struct Preview {
    details: String,
    effect: String,
    arguments: String,
    origin: String,
    warning: Option<&'static str>,
    // The complete matched hook source is hashed, never returned to the UI.
    source: Option<Value>,
}

fn known_fields(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}

fn short_text(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.encode_utf16().count() <= 1000
        && !s.chars().any(|c| c.is_ascii_control()))
}

fn integer(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n.fract() == 0.0 && (0.0..=600_000.0).contains(&n)).then_some(n as u64)
}

fn relative(value: &Value) -> Option<String> {
    if !short_text(value) { return None; }
    let path = value.as_str()?.replace('\\', "/");
    let path = path.strip_prefix("./").unwrap_or(&path);
    path.split('/').all(ordinary_discovery_packages::safe_part).then(|| path.to_owned())
}

fn source_file(inventory: &PluginInventory, plugin: &str, def: &Value) -> bool {
    if def["source_path"].is_null() && def["source_relative_path"].is_null() {
        return true;
    }
    let Some(rel) = relative(&def["source_relative_path"]) else { return false };
    def["source_path"].as_str().is_some_and(|p| inventory.source_matches(plugin, &rel, p))
}

// General summaries never include arbitrary argv text or executable names.
fn program(arg: &str) -> &'static str {
    let leaf = arg.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    let base = leaf.strip_suffix(".exe").or_else(|| leaf.strip_suffix(".cmd")).unwrap_or(&leaf);
    match base {
        "node" | "nodejs" => "Node.js",
        "npm" | "npx" | "pnpm" | "yarn" | "bunx" => "JavaScript package runner",
        "deno" => "Deno",
        "bun" => "Bun",
        "python" | "python3" | "py" => "Python",
        "uvx" | "uv" | "pipx" => "Python package runner",
        "sh" | "bash" | "zsh" | "cmd" | "powershell" | "pwsh" | "wsl" => "Command shell",
        "java" => "Java",
        "dotnet" => ".NET",
        "docker" | "podman" => "Container runtime",
        _ if arg.contains(['/', '\\']) => "Program at a specified path",
        _ => "Program selected by name",
    }
}

fn argument(arg: &str) -> &'static str {
    let lower = arg.to_ascii_lowercase();
    let option = lower.split('=').next().unwrap_or_default();
    if lower.starts_with('-') && ["token", "secret", "key", "credential", "auth",
        "password", "passwd", "header", "cookie"].iter().any(|s| option.contains(*s))
    {
        return "credential or header option";
    }
    match option {
        "--stdio" => "standard I/O",
        "--transport" => "transport option",
        "--readonly" | "--read-only" => "read-only flag",
        "--allow-read" => "read permission flag",
        "--allow-write" | "--write" => "write permission flag",
        "--allow-net" => "network permission flag",
        "--allow-env" | "--env" => "environment option",
        "--allow-run" => "program execution flag",
        "--allow-all" | "--unsafe" | "--no-sandbox" => "unrestricted access flag",
        "--directory" | "--root" | "--cwd" | "--workspace" => "working folder option",
        "--port" | "--url" | "--host" | "--endpoint" => "endpoint option",
        "--config" | "--settings" => "configuration option",
        "-y" | "--yes" => "automatic confirmation flag",
        "-c" | "-e" => "short option",
        "--eval" | "--command" => "command or expression option",
        _ if lower.starts_with('-') => "other option",
        _ if lower.contains("://") => "URL",
        _ if lower.contains(['/', '\\']) => "path-like value",
        _ if lower.contains('=') => "assignment",
        _ => "other value",
    }
}

fn arguments(def: &Value) -> Option<String> {
    let argv = def["command"].as_array().filter(|a| (1..=64).contains(&a.len()))?;
    let shell = !def["shell_command"].is_null();
    let mut units = 0;
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for (i, entry) in argv.iter().enumerate() {
        let s = entry.as_str()?;
        units += s.encode_utf16().count();
        if units > 16_000 || (!shell && !short_text(entry))
            || (shell && s.chars().any(|c| c.is_ascii_control() && !matches!(c, '\n' | '\t' | '\r')))
            || (i == 0 && s.trim_matches(musebench_core::work::document::js_whitespace).is_empty())
        {
            return None;
        }
        if i == 0 { continue; }
        let label = argument(s);
        if let Some(group) = groups.iter_mut().find(|group| group.0 == label) {
            group.1 += 1;
        } else {
            groups.push((label, 1));
        }
    }
    if shell {
        if argv.len() != 1 || argv[0] != def["shell_command"] { return None; }
        return Some("One shell command. The script and embedded values are hidden.".into());
    }
    let program = program(argv[0].as_str()?);
    if argv.len() == 1 { return Some(format!("{program} · No arguments")); }
    let labels = groups.into_iter().map(|(k, n)| {
        if n == 1 { k.to_owned() } else { format!("{k} × {n}") }
    }).collect::<Vec<_>>().join(", ");
    let count = argv.len() - 1;
    let noun = if count == 1 { "argument" } else { "arguments" };
    Some(format!("{program} · {count} {noun} · {labels}. Values hidden."))
}

// Event effects mirror the foreground behavior shown in PluginTools.tsx.
fn effect(event: &str) -> Option<&'static str> {
    Some(match event {
        "SessionStart" => "Can add chat context or stop the turn.",
        "UserPromptSubmit" => "Can add context or reject your prompt.",
        "PreToolUse" => "Can replace tool inputs, deny the tool or request approval. Changed inputs still follow approval rules.",
        "PermissionRequest" => "Can approve or deny a tool request.",
        "PostToolUse" | "PostToolBatch" => "Can add context or feedback or stop the turn. Completed actions have already run.",
        "PostToolUseFailure" => "Can add feedback or stop the turn. It cannot undo the failed action.",
        "PreLLMCall" | "PostLLMCall" => "Can add context or block this model step.",
        "PreCompact" => "Can cancel compaction before it starts.",
        "SubagentStart" => "Can add context to a subagent.",
        "Stop" => "Can keep the turn running and use more of your allowance.",
        "SubagentStop" => "Can keep a subagent working and use more of your allowance.",
        "PostCompact" | "StopFailure" | "SessionEnd" | "Notification" | "SessionFork" |
        "ToolUseStart" => "Can report status. Its output cannot change context or control the session.",
        _ => return None,
    })
}

fn known_tool(name: &str) -> bool {
    matches!(name, "Read" | "Write" | "Edit" | "MultiEdit" | "Bash" | "Glob" | "Grep" |
        "Agent" | "Task" | "WebSearch" | "WebFetch" | "NotebookEdit" | "TodoWrite" |
        "AskUserQuestion")
}

fn matching(def: &Value) -> String {
    let alias = def["compatibility_name"].as_str();
    let matcher = def["matcher"].as_str().filter(|s| !s.is_empty());
    let Some(pattern) = alias.or(matcher) else { return "All events of this type.".into() };
    let terms: Vec<_> = pattern.split('|').take(9).collect();
    if terms.len() <= 8 && terms.iter().all(|term| known_tool(term)) {
        format!("Matches {}.", terms.join(" or "))
    } else if alias.is_some() {
        "Restricted to a custom tool alias.".into()
    } else {
        "Uses a custom event matcher. Pattern hidden.".into()
    }
}

const UNKNOWN: &str = "This definition has fields or behavior that require review in the official Muse CLI.";
const MISMATCH: &str = "The installed source could not be matched to the inspected definition. Review the package in Muse CLI.";

struct Binding {
    origin: &'static str,
    ignored_silent: bool,
    warning: Option<&'static str>,
    source: Value,
}

fn native_hook(plugin: &str, def: &Value, inventory: &PluginInventory) -> Option<Binding> {
    if !def["shell_command"].is_null() || !def["matcher"].is_null()
        || !source_file(inventory, plugin, def)
    {
        return None;
    }
    let manifest = inventory.source_json(plugin, ".muse-plugin/plugin.json").ok()?;
    if integer(&manifest["schemaVersion"]) != Some(1) || manifest["name"] != plugin {
        return None;
    }
    let hooks = manifest["capabilities"]["hooks"].as_array()?;
    if hooks.len() > 100 || !hooks.iter().all(Value::is_object) { return None; }
    let mut matches = hooks.iter().filter(|h| h["id"] == def["id"]);
    let source = matches.next()?;
    if matches.next().is_some() || !known_fields(source, &["id", "event", "command", "timeoutMs",
        "async", "statusMessage", "compatibilityName", "outputCapabilities"])
        || source.get("statusMessage").is_some_and(|s| !s.as_str().is_some_and(|v| v.encode_utf16().count() <= 1000))
    {
        return None;
    }
    let timeout = if source["timeoutMs"].is_null() { 600_000 } else { integer(&source["timeoutMs"])? };
    let background = if source["async"].is_null() { false } else { source["async"].as_bool()? };
    let alias = &source["compatibilityName"];
    if !alias.is_null() && (!matches!(source["event"].as_str()?,
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest")
        || !alias.as_str().is_some_and(|s| (1..=80).contains(&s.len())
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')))
    {
        return None;
    }
    if source["event"] != def["event"] || source["command"] != def["command"]
        || timeout.max(1000) != integer(&def["timeout_ms"])? || background != def["async"].as_bool()?
        || def.get("compatibility_name")? != alias
    {
        return None;
    }
    let selects_skills = match source.get("outputCapabilities") {
        None => false,
        Some(outputs) => !outputs.as_array()?.is_empty(),
    };
    let warning = selects_skills.then_some(
        "This hook requests additional skill selection. Review its output permissions in Muse CLI.",
    );
    Some(Binding {
        origin: "Muse manifest · Hook fields match", ignored_silent: false, warning,
        source: source.clone(),
    })
}

fn imported_hook(
    plugin: &str, family: &str, def: &Value, inventory: &PluginInventory,
) -> Option<Binding> {
    let (marker, claude) = match family {
        "claude-compatible" => (".claude-plugin/plugin.json", true),
        "codex-compatible" => (".codex-plugin/plugin.json", false),
        _ => return None,
    };
    let event = def["event"].as_str()?;
    if matches!(event, "SessionFork" | "ToolUseStart")
        || (!claude && matches!(event, "Notification" | "PostToolUseFailure" | "StopFailure" | "PostToolBatch"))
        || !def["source_path"].is_null() || !def["compatibility_name"].is_null()
        || !def["shell_command"].is_string() || def["command"].as_array()?.len() != 1
        || def["command"][0] != def["shell_command"]
    {
        return None;
    }
    let path = relative(&def["source_relative_path"])?;
    let manifest = inventory.source_json(plugin, marker).ok()?;
    if manifest["name"] != plugin { return None; }
    let separate;
    let (source, origin) = if path == marker {
        (&manifest["hooks"], "Inline manifest hook")
    } else {
        let declared = &manifest["hooks"];
        let conventional = path == "hooks/hooks.json" && (claude || manifest.get("hooks").is_none());
        if !conventional && relative(declared).as_ref() != Some(&path)
            && !declared.as_array().is_some_and(|a| a.iter().any(|v| relative(v).as_ref() == Some(&path)))
        {
            return None;
        }
        separate = inventory.source_json(plugin, &path).ok()?;
        if !known_fields(&separate, &["hooks"]) { return None; }
        let origin = if conventional { "Standard hooks file" } else { "Manifest-selected hooks file" };
        (&separate["hooks"], origin)
    };
    let events = source.as_object().filter(|m| m.len() <= 100)?;
    let mut count = 0;
    let mut selected = None;
    for (name, groups) in events {
        if name != event && !(claude && name == "PreUserTurn" && event == "UserPromptSubmit") {
            continue;
        }
        for group in groups.as_array().filter(|g| g.len() <= 100)? {
            if !known_fields(group, &["matcher", "description", "hooks"])
                || group.get("description").is_some_and(|v| !short_text(v))
                || (!group["matcher"].is_null() && !short_text(&group["matcher"]))
            {
                return None;
            }
            let handlers = group["hooks"].as_array()?;
            count += handlers.len();
            if count > 100 { return None; }
            for handler in handlers {
                if !handler.is_object() { return None; }
                if handler["command"] == def["shell_command"] && &group["matcher"] == def.get("matcher")? {
                    if selected.is_some() { return None; }
                    selected = Some((name, group, handler));
                }
            }
        }
    }
    let (source_event, group, handler) = selected?;
    if !known_fields(handler, &["type", "command", "timeout", "async", "statusMessage",
            "description", "silent", "if"]) || handler["type"] != "command"
        || ["description", "statusMessage"].iter().any(|s| handler.get(*s).is_some_and(|v| !short_text(v)))
    {
        return None;
    }
    let seconds = if handler["timeout"].is_null() { 600 } else { integer(&handler["timeout"])? };
    let background = if handler["async"].is_null() { false } else { handler["async"].as_bool()? };
    let silent = if handler["silent"].is_null() { false } else { handler["silent"].as_bool()? };
    if !(1..=600).contains(&seconds) || seconds * 1000 != integer(&def["timeout_ms"])?
        || background != def["async"].as_bool()?
    {
        return None;
    }
    Some(Binding {
        origin,
        ignored_silent: silent,
        source: serde_json::json!({
            "path": path, "event": source_event, "group": group, "handler": handler
        }),
        warning: handler.get("if").map(|_| "This imported hook has an execution condition that Muse inspection omits. Check it in Muse CLI."),
    })
}

fn project_hook(plugin: &str, family: &str, def: &Value, inventory: &PluginInventory) -> Preview {
    let event = def["event"].as_str().filter(|e| effect(e).is_some());
    let background = def["async"].as_bool();
    let timeout = integer(&def["timeout_ms"]);
    let args = arguments(def);
    let mode = match background {
        Some(true) => "Background",
        Some(false) => "Foreground",
        None => "Unknown execution mode",
    };
    let limit = match timeout {
        Some(ms) if ms % 1000 == 0 => format!("{} s limit", ms / 1000),
        Some(ms) => format!("{ms} ms limit"),
        None => "Unknown time limit".into(),
    };
    let details = format!("{} · {mode} · {limit}", event.unwrap_or("Unknown hook event"));
    let valid = event.is_some() && args.is_some() && known_fields(def,
        &["id", "event", "matcher", "command", "shell_command", "source_path",
          "source_relative_path", "timeout_ms", "async", "compatibility_name"]);
    let binding = if !valid {
        None
    } else if family == "native" {
        native_hook(plugin, def, inventory)
    } else {
        imported_hook(plugin, family, def, inventory)
    };
    let (origin, warning) = match &binding {
        Some(binding) => (binding.origin, binding.warning),
        None if !valid => ("CLI hook details only", Some(UNKNOWN)),
        None => ("Unverified installed hook source", Some(MISMATCH)),
    };
    let mut impact = match (event.and_then(effect), background) {
        (_, Some(true)) => "Background output cannot change the session.".to_owned(),
        (Some(message), Some(false)) => message.to_owned(),
        _ => "The effect of this hook on the session is unknown.".to_owned(),
    };
    if let Some(binding) = &binding {
        if binding.warning.is_none() || !def["matcher"].is_null() || !def["compatibility_name"].is_null() {
            impact.push(' ');
            impact.push_str(&matching(def));
        }
        if binding.ignored_silent { impact.push_str(" Muse ignores the imported silent flag."); }
    }
    Preview {
        details,
        effect: format!("If allowed, runs automatically under your account with access to your files. {impact}"),
        arguments: args.unwrap_or_else(|| "Command details withheld.".into()),
        origin: origin.into(),
        warning,
        source: binding.filter(|item| item.warning.is_none()).map(|item| item.source),
    }
}

fn project_tool(plugin: &str, def: &Value, inventory: &PluginInventory) -> Preview {
    let local = def["transport"] == "stdio";
    let remote = matches!(def["transport"].as_str(), Some("streamable-http" | "streamable_http" | "http"));
    let args = arguments(def);
    let valid = local && def["url"].is_null() && args.is_some()
        && known_fields(def, &["id", "transport", "command", "url", "source_path", "source_relative_path"]);
    let matched = source_file(inventory, plugin, def);
    let (details, effect) = if local {
        ("Local MCP server · Standard I/O", "If allowed, a program runs under your account and can access files available to you.")
    } else if remote {
        ("Remote MCP server · HTTP", "Tool calls can send inputs to a remote service.")
    } else {
        ("MCP server · Unrecognized transport", "Inspect the transport and its access in Muse CLI.")
    };
    let warning = if !local { Some("This transport requires setup and review in the official Muse CLI.") }
        else if !valid { Some(UNKNOWN) }
        else if !matched { Some(MISMATCH) }
        else { None };
    let origin = if !matched { "Unverified package source" }
        else if def["source_path"].is_null() { "Server definition from Muse CLI" }
        else { "CLI source reference matches a file in the installed package" };
    Preview {
        details: details.into(),
        effect: format!("{effect} Inspection does not enumerate live tools."),
        arguments: if remote { "Endpoint and credentials hidden.".into() }
            else { args.unwrap_or_else(|| "Command details withheld.".into()) },
        origin: origin.into(),
        warning,
        source: None,
    }
}

pub(in crate::ordinary_profile::native) fn inspect(
    id: &str, native: &Value, settings_source: Option<&[u8]>, inventory: &PluginInventory,
    permissions: &[profile_servers::PluginCapabilityRow], inventory_reviewed: bool,
) -> Result<CliPluginInspection> {
    project(id, native, settings_source, inventory, permissions, inventory_reviewed, false)
}

// Session inspection verifies the whole CLI report but only opens executable
// images for permissions individually approved for this connection.
pub(in crate::ordinary_profile::native) fn inspect_for_session(
    id: &str, native: &Value, settings: &[u8], inventory: &PluginInventory,
    permissions: &[profile_servers::PluginCapabilityRow],
) -> Result<CliPluginInspection> {
    project(id, native, Some(settings), inventory, permissions, true, true)
}

fn project(
    id: &str, native: &Value, settings_source: Option<&[u8]>, inventory: &PluginInventory,
    permissions: &[profile_servers::PluginCapabilityRow], inventory_reviewed: bool, session: bool,
) -> Result<CliPluginInspection> {
    if !PluginInventory::display_part(id) { return Err(Unsupported); }
    let settings_source = settings_source.map(profile_servers::checked).transpose()?;
    let settings: Value = serde_json::from_str(settings_source.unwrap_or("{}"))
        .map_err(|_| Unsupported)?;
    let (raw, root) = inventory.record(id).ok_or(Stale)?;
    let package = hash(&raw["package_sha256"])?;
    if native["valid"] != true || native["active_scope"] != "installed-plugin"
        || native["plugin"]["id"] != id { return Err(Unsupported); }
    let imported = check_record(raw, native, root)?;
    let family = native["plugin"]["manifest_family"].as_str().unwrap_or_default();
    let format = match family {
        "native" => "Native Muse plugin",
        "claude-compatible" => "Claude-compatible plugin",
        "codex-compatible" => "Codex-compatible plugin",
        _ => "Installed plugin",
    };
    let mut definitions = BTreeMap::new();
    for (kind, field) in [("mcp_server", "mcp_servers"), ("hook", "hooks")] {
        let block = &native["plugin"]["capabilities"][field];
        if block.is_null() { continue; }
        for definition in block.as_array().filter(|a| a.len() <= 100).ok_or(Unsupported)? {
            let name = key(&definition["id"])?;
            if definitions.insert((kind, name), definition).is_some() { return Err(Unsupported); }
        }
    }
    let saved = &settings["runtime_capabilities"];
    if !saved.is_null() && !saved.as_object().is_some_and(|m| m.len() <= 500) { return Err(Unsupported); }
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    let mut identities = serde_json::Map::new();
    let mut programs = projection::Programs::default();
    for row in native["runtime_capabilities"].as_array().filter(|a| a.len() <= 100).ok_or(Unsupported)? {
        let c = &row["candidate"];
        let name = key(&c["capability_id"])?;
        let kind = c["kind"].as_str().filter(|s| !s.is_empty() && s.len() <= 40
            && PluginInventory::display_part(s)
            && s.bytes().all(|b| b == b'_' || b.is_ascii_lowercase())).ok_or(Unsupported)?;
        let stable = format!("plugin:{id}:{kind}:{name}");
        let definition = hash(&c["definition_hash"])?;
        let source = hash(&c["source_digest"])?;
        if c["plugin_id"] != id || c["stable_id"] != stable || !seen.insert(stable.clone())
            || (!(imported && kind == "hook") && source != package)
        { return Err(Stale); }
        let def = definitions.remove(&(kind, name));
        let mut preview = match kind {
            "mcp_server" => project_tool(id, def.ok_or(Unsupported)?, inventory),
            "hook" => project_hook(id, family, def.ok_or(Unsupported)?, inventory),
            _ => Preview {
                details: "Other plugin capability".into(),
                effect: "Its permissions cannot be determined here.".into(),
                arguments: "No command preview available.".into(),
                origin: "Muse CLI capability list".into(),
                warning: Some(UNKNOWN),
                source: None,
            },
        };
        // The CLI can report an initial review request with different labels
        // for tools and hooks. Keep the original status in trusted_snapshot.
        // None of these states can supply a trusted decision or a grant.
        let native_status = match row["status"].as_str() {
            Some("needs_approval" | "review_needed") => Some("unreviewed"),
            status => status,
        };
        let local = permissions.iter().find(|item| item.stable_id == stable);
        if session {
            let matched = match native_status {
                Some("trusted_enabled") => local.is_some_and(|item| item.enabled && item.grant_matches
                    && item.definition_hash.as_deref() == Some(definition)),
                Some("trusted_disabled") => local.is_some_and(|item| !item.enabled && !item.grant_present
                    && item.definition_hash.as_deref() == Some(definition)),
                Some("disabled") => local.is_none_or(|item| !item.enabled && !item.grant_present
                    && item.definition_hash.as_deref() == Some(definition)),
                Some("untrusted" | "unreviewed") => local.is_none(),
                _ => false,
            };
            if !matched { return Err(Stale); }
        }
        let trusted_decision = match native_status {
            Some("trusted_enabled") => Some(true),
            Some("trusted_disabled") => Some(false),
            _ => None,
        };
        let mut command_preview = None;
        if let Some(def) = def {
            let mut identity = serde_json::json!({"candidate": c, "definition": def});
            if let Some(source) = preview.source.as_ref() {
                identity["source"] = source.clone();
            }
            identities.insert(stable.clone(), identity);
            if preview.warning.is_none() && (!session || trusted_decision == Some(true))
                && matches!(native_status, Some("trusted_enabled" | "trusted_disabled" |
                    "untrusted" | "unreviewed" | "disabled"))
            {
                match programs.review(inventory, id, family, kind, def, &preview) {
                    Ok(command) => {
                        command_preview = Some(command);
                        preview.arguments = "Verified Windows executable. Review the complete command before confirming.".into();
                    }
                    Err(reason) => preview.warning = Some(reason),
                }
            }
        }
        let status = match native_status {
            Some("trusted_enabled") => "Trusted and enabled",
            Some("trusted_disabled") => "Trusted and disabled",
            Some("untrusted" | "unreviewed") => "Awaiting native review",
            Some("stale" | "definition_changed") => "Definition changed",
            Some("disabled") => "Disabled",
            _ => "Inspect native status in Muse CLI",
        };
        let decision = &saved[stable.as_str()];
        let grant_matches = local.is_some_and(|item| item.grant_matches
            && item.definition_hash.as_deref() == Some(definition));
        let grant = match local {
            Some(item) if !item.grant_present => "No app grant",
            Some(item) if item.definition_hash.is_none() => "App grant without a saved decision",
            Some(_) if grant_matches => "App grant matches this saved definition",
            Some(_) => "App grant differs from the current definition or settings",
            None => "No matching app grant verified",
        };
        let warning = preview.warning.or_else(|| match native_status {
            Some("stale" | "definition_changed") => Some("Muse reports a changed definition. Check the installed package again."),
            _ if !decision.is_null() && (local.is_none() || decision["trusted_definition_hash"] != definition) =>
                Some("The saved decision could not be matched to this definition."),
            _ if !grant_matches && local.is_some_and(|item| item.grant_present) =>
                Some("The stored app grant no longer matches the installed package, settings or decision."),
            Some("trusted_enabled") if !grant_matches =>
                Some("Muse reports this permission enabled without a matching app grant."),
            Some("untrusted" | "unreviewed") => Some("This permission is awaiting native review."),
            Some("disabled" | "trusted_disabled") if decision["enabled"] == true =>
                Some("Muse reports this permission disabled despite a saved approval."),
            Some("disabled" | "trusted_enabled" | "trusted_disabled") => None,
            _ => Some("The permission status requires inspection in Muse CLI."),
        });
        let saved = if decision.is_null() { "No saved decision" }
            else if local.is_none() { "Saved decision needs review" }
            else if decision["trusted_definition_hash"] != definition { "Saved hash differs" }
            else if decision["enabled"] == true && native_status == Some("trusted_enabled") { "Matches saved approval" }
            else if decision["enabled"] == false && matches!(native_status, Some("disabled" | "trusted_disabled")) { "Matches saved rejection" }
            else { "Saved decision needs review" };
        rows.push(Capability {
            stable, definition: definition.to_owned(), source: source.to_owned(), status, saved,
            command_preview, decision: trusted_decision,
            details: preview.details, effect: preview.effect, arguments: preview.arguments,
            origin: format!("{format} · {} · {grant}", preview.origin), warning,
        });
    }
    if !definitions.is_empty() { return Err(Unsupported); }
    // Mirror the two separate comparisons in electron/plugin-capabilities.mjs.
    // Decision changes must affect the reviewed snapshot, never the identity
    // of the candidate, executable definition or verified source handler.
    let identities = Value::Object(identities);
    let identity = configuration_digest(&identities)?;
    let trusted_snapshot = configuration_digest(&serde_json::json!({
        "inventory": inventory.revision(), "settings": settings_source,
        "identities": identities, "nativeStatus": native["runtime_capabilities"],
    }))?;
    let inspection = CliPluginInspection {
        id: id.into(), inventory: inventory.revision().to_owned(), package: package.to_owned(),
        enabled: raw["enabled"] == true, rows, inventory_reviewed, identity, trusted_snapshot,
        programs,
    };
    if !inspection.images_current() { return Err(Stale); }
    Ok(inspection)
}

impl SavedCustomize {
    pub fn inspect_plugin(
        &self, image: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str, id: &str, until: Instant,
    ) -> Result<CliPluginInspection> {
        if self.uncertain || !cfg!(feature = "standalone-image") || self.roots.work_controller.is_some()
            || until.saturating_duration_since(Instant::now()) > Duration::from_secs(30)
            || !self.plugins.as_ref().is_some_and(|p| p.iter().any(|r| r.id == id))
        { return Err(Unsupported); }
        key(&Value::String(id.into()))?;
        let scope = || Instant::now() < until && self.roots.revalidate().is_ok()
            && (self.guidance.is_none() || self.skill_scope_current(until));
        if !scope() { return Err(Stale); }
        let env = self.roots.unbilled_cli_environment()?;
        let inventory = PluginInventory::read(&self.roots, until)?;
        inventory.record(id).ok_or(Stale)?;
        let review = SettingsReview::capture(self, until)?;
        let data = &self.roots.handles.directories[0].file;
        let approvals = document(data, REVIEW, LIMIT)?.map(|(file, bytes)| (file, Zeroizing::new(bytes)));
        let identity = approvals.as_ref().map(|(file, _)| file_identity(file)).transpose()?;
        if self.guidance.is_some() && (identity != self.slot_identity
            || approvals.as_ref().map(|(_, bytes)| <[u8; 32]>::from(Sha256::digest(bytes.as_slice()))) != self.slot)
        {
            return Err(Stale);
        }
        let permissions = inventory.inspection_rows(
            self, review.settings(), approvals.as_ref().map(|(_, bytes)| bytes.as_slice()),
        )?;
        let inventory_reviewed = match approvals.as_ref() {
            Some((_, bytes)) => {
                let ledger: Value = serde_json::from_str(profile_servers::checked(bytes)?)
                    .map_err(|_| Unsupported)?;
                ledger["version"].as_u64() == Some(1) && ledger["mcp"].is_object()
                    && ledger["plugins"].as_str() == Some(inventory.revision())
            }
            None => false,
        };
        let current = || Instant::now() < until && review.current(self, until).is_ok()
            && match (&approvals, identity) {
                (Some((file, _)), Some(id)) => check_regular(file, id).is_ok(),
                (None, None) => matches!(open_relative(data, REVIEW, false, true), Err(ProfileError::MissingEntry)),
                _ => false,
            };
        let bytes = Zeroizing::new(crate::process::plugin_inventory(image, selection, &env, id, until, current)
            .map_err(|_| Unsupported)?);
        if !scope() || !inventory.current(until) || !current() { return Err(Stale); }
        let native: Value = serde_json::from_str(profile_servers::checked(&bytes)?).map_err(|_| Unsupported)?;
        let result = inspect(id, &native, review.settings_source(), &inventory, &permissions, inventory_reviewed)?;
        if !current() || !inventory.current(until) || !scope() { return Err(Stale); }
        Ok(result)
    }
}
