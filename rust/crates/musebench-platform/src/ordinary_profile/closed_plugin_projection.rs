// Only a complete executable definition can reach the private decision UI.
// The separate inventory and ledger checks still apply at commit time.
use super::*;
use crate::ordinary_profile::native::ordinary_exec_config::McpImage;

#[derive(Default)]
pub(super) struct Programs {
    images: BTreeMap<String, McpImage>,
}

// A credential may be positional or have an arbitrary option name. Admit
// only literal switches and protocol words. No redaction, shell expressions,
// caller-supplied file arguments, arbitrary values or URL interpretation.
fn public_argument(value: &str) -> bool {
    matches!(value,
        "serve" | "server" | "hook" | "run" | "mcp" | "stdio" | "json" | "jsonl" |
        "--stdio" | "--transport" | "--transport=stdio" | "--mcp" | "--hook" |
        "--json" | "--jsonl" | "--format" | "--format=json" | "--format=jsonl" |
        "--quiet" | "--verbose" | "--read-only" | "--readonly" | "--no-color" |
        "mcp-server" | "mcp-stdio" | "serve-stdio" | "hooks" | "listen-stdio" |
        "--no-telemetry" | "--disable-telemetry" | "--offline" | "--non-interactive")
}

// Paired values are admitted only in the position and domain of the exact
// option. Do not admit arbitrary --key=value words or a path after a flag.
fn public_arguments(args: &[Value], def: &Value) -> bool {
    let event = def["event"].as_str().filter(|e| effect(e).is_some());
    let mut iter = args.iter();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(next) = iter.next() {
        let Some(arg) = next.as_str() else { return false };
        // Direct native handlers also use "hook PreToolUse" or a single
        // event subcommand. It must be the exact event bound by the manifest.
        if event == Some(arg) {
            let index = args.len() - iter.len() - 1;
            if !seen.insert("--event") || !(index == 0 || (index == 1
                && matches!(args[0].as_str(), Some("hook" | "hooks" | "--hook" | "run"))))
            { return false; }
            continue;
        }
        if event.is_some() && matches!(arg, "--stdin" | "--stdout" | "--ndjson" | "--json-lines") {
            continue;
        }
        let (name,inline) = arg.split_once('=').map_or((arg,None),|(k,v)|(k,Some(v)));
        let hook_option = event.is_some() && matches!(name, "--format" | "--tool" | "--compatibility-name");
        if !hook_option && !matches!(name,"--event"|"--hook-event"|"--input-format"|"--output-format"|
            "--log-level"|"--log-format"|"--framing"|"--mode"|"--protocol") {
            if !public_argument(arg) { return false; }
            continue;
        }
        let key = match name {
            "--hook-event" => "--event",
            "--compatibility-name" => "--tool",
            _ => name,
        };
        if !seen.insert(key) { return false; }
        let Some(value) = inline.or_else(||iter.next().and_then(Value::as_str)) else { return false };
        let valid = match name {
            "--event" | "--hook-event" => event == Some(value),
            "--tool" | "--compatibility-name" => known_tool(value)
                && def["compatibility_name"].as_str() == Some(value),
            "--format" | "--input-format" | "--output-format" => matches!(value,"json"|"jsonl"|"ndjson"),
            "--log-level" => matches!(value,"off"|"error"|"warn"|"info"),
            "--log-format" => matches!(value,"json"|"text"|"plain"),
            "--framing" => matches!(value,"auto"|"content_length"|"line_delimited_json"),
            "--mode" | "--protocol" if def["transport"]=="stdio" => matches!(value,"mcp"|"stdio"),
            "--mode" | "--protocol" => value=="hook" && def["event"].is_string(),
            _ => false,
        };
        if !valid { return false; }
    }
    true
}

// argv[0] contains the local cache path. Package directories can have
// SHA-256 names. Keep those, but reject recognizable credential material
// even in a directory component, before producing the private preview.
fn reviewable_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !lower.contains(['/', '@', '=', '#', '?', '$', '%'])
        && !["token", "password", "passwd", "secret", "credential", "authorization",
             "bearer", "api-key", "api_key", "apikey", "private-key", "private_key",
             "ghp_", "gho_", "ghs_", "github_pat_", "xoxb-", "xoxp-", "akia", "-----begin"]
            .iter().any(|part| lower.contains(*part))
        && !lower.split(['\\', ' ', '.']).any(|part| part.starts_with("sk-"))
}

fn executable(
    inventory: &PluginInventory, plugin: &str, def: &Value,
) -> Option<(String, String)> {
    let command = def["command"].as_array()?;
    // Windows also accepts absolute drive paths with forward slashes. Only
    // fold separators for the lease. The CLI/manifest comparison, identity
    // and displayed argv retain every character of the original command.
    let path = command.first()?.as_str()?.replace('/', "\\");
    if command.len() > 64 || !def["shell_command"].is_null() || !path.to_ascii_lowercase().ends_with(".exe")
        || !reviewable_path(&path)
    {
        return None;
    }
    // Validate against the already-held inventory before the image lease
    // opens anything. Require the resulting path to be the canonical DOS
    // path, with an exact component boundary and no search or expansion.
    let (_, root) = inventory.record(plugin)?;
    let inside = path.strip_prefix(root)?.strip_prefix('\\')?.replace('\\', "/");
    if !PluginInventory::executable_member(&inside)
        || !inside.split('/').all(ordinary_discovery_packages::safe_part)
        || !inventory.source_matches(plugin, &inside, &path)
    {
        return None;
    }
    // Native non-shell source fields, when present, must identify the same
    // member as argv[0]. A separately resolved script is not a direct image.
    if (!def["source_path"].is_null() || !def["source_relative_path"].is_null())
        && (def["source_path"].as_str()?.replace('/', "\\") != path
            || relative(&def["source_relative_path"])? != inside) {
        return None;
    }
    Some((path, inside))
}

fn hook_behavior(def: &Value, preview: &Preview) -> Option<String> {
    // native_hook has compared the installed handler with every executable
    // field from the CLI. No shell commands or additional output permissions
    // are representable here. Avoid presenting unchecked custom aliases.
    let source = preview.source.as_ref()?;
    if !def["matcher"].is_null() || source["command"] != def["command"]
        || source.get("outputCapabilities").is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
    {
        return None;
    }
    let matcher = match def.get("compatibility_name")? {
        Value::Null => "all events of this type",
        // native_hook requires the same restricted identifier in both
        // definitions and allows aliases only for tool events.
        Value::String(alias) if PluginInventory::display_part(alias) => alias.as_str(),
        _ => return None,
    };
    // Progress text is omitted by CLI inspect. Bind it through the complete
    // installed handler and do not echo plugin-authored messages as UI.
    let status = match source.get("statusMessage") {
        None => "",
        Some(Value::String(text)) if text.is_empty() => "",
        Some(Value::String(text)) if PluginInventory::plain_status(text) =>
            "\nThe plugin supplies a custom progress message. Its text is hidden.",
        _ => return None,
    };
    let mode = if def["async"].as_bool()? { "Background" } else { "Waits for completion" };
    let event = def["event"].as_str()?;
    let timeout = integer(&def["timeout_ms"])?;
    Some(format!(
        "Native hook from .muse-plugin/plugin.json\nEvent {event} · Matches {matcher}\n\
         {mode} · Timeout {timeout} ms{status}\n{}", preview.effect
    ))
}

impl Programs {
    pub(super) fn into_images(self) -> Vec<McpImage> {
        self.images.into_values().collect()
    }

    pub(super) fn current(&self) -> bool {
        self.images.values().all(McpImage::current)
    }

    pub(super) fn review(
        &mut self, inventory: &PluginInventory, plugin: &str, family: &str,
        kind: &str, def: &Value, preview: &Preview,
    ) -> std::result::Result<String, &'static str> {
        const UNSUPPORTED: &str = "This command cannot be fully verified for local approval. Review it in Muse CLI.";
        if let Some(warning) = preview.warning { return Err(warning); }
        if !def["shell_command"].is_null() {
            return Err("Shell commands cannot be approved here. Review this hook in Muse CLI.");
        }
        let behavior = match kind {
            "hook" if family == "native" => hook_behavior(def, preview)
                .ok_or("This hook has a message or matching rule that requires review in Muse CLI.")?,
            "mcp_server" if matches!(family, "native" | "claude-compatible" | "codex-compatible")
                && def["transport"] == "stdio" && def["url"].is_null() =>
                format!("MCP server from the installed Muse CLI definition · Standard I/O\n{}", preview.effect),
            _ => return Err(UNSUPPORTED),
        };
        let (path, member) = executable(inventory, plugin, def)
            .ok_or("Local approval requires a direct, absolute Windows executable path inside the verified package.")?;
        let args = def["command"].as_array().and_then(|a| a.get(1..)).ok_or(UNSUPPORTED)?;
        if !public_arguments(args, def) {
            return Err("The arguments include unsupported values or conflict with the verified definition. Review them in Muse CLI.");
        }
        let image = match self.images.entry(path) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let image = McpImage::hold(entry.key())
                    .map_err(|_| "The package executable could not be verified and held for this review.")?;
                entry.insert(image)
            }
        };
        let argv = serde_json::to_string(&def["command"]).map_err(|_| UNSUPPORTED)?;
        let id = key(&def["id"]).map_err(|_| UNSUPPORTED)?;
        Ok(format!(
            "{behavior}\nPlugin {plugin} · Capability {id}\nPackage executable {member}\n\
             Executable SHA-256 {}\nComplete command (JSON argument array)\n{argv}",
            image.sha256(),
        ))
    }
}
