// Plain text for the native approval and connection dialogs only. Never
// serialize the project snapshot, instructions, environment or source paths.
use super::*;
use std::collections::BTreeSet;

const MAX_TEXT: usize = 192 * 1024;
const MAX_DESCRIPTIONS: usize = 128;
const DEFAULTS: &[&str] = &[
    "type", "args", "cwd", "enabled", "required", "framing",
    "startup_timeout_sec", "tool_timeout_sec",
];

fn fingerprint(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || matches!(b,b'a'..=b'f'))
}

// Each effective leaf must have one origin. An override chain names only the
// earlier source numbers, never earlier values (which can contain secrets).
fn provenance(
    server: &project_model::ProjectMcpServer, entry: &Value, sources: usize,
) -> Result<BTreeMap<String,String>> {
    let fields = entry.as_object().ok_or(Unsupported)?;
    let mut leaves=BTreeSet::new();
    for (field,value) in fields {
        if matches!(field.as_str(),"headers"|"env") && value.as_object().is_some_and(|m|!m.is_empty()) {
            for name in value.as_object().ok_or(Unsupported)?.keys() {
                leaves.insert(setting_path(field,name)?);
            }
        } else { leaves.insert(field.clone()); }
    }
    let mut origins = BTreeMap::new();
    for setting in &server.setting_sources {
        let field = setting.field.as_str();
        let declared = leaves.contains(field);
        let mut origin = match setting.source {
            Some(index) if declared && index < sources => {
                let mut text = format!("source {}",index+1);
                if !setting.overrides.is_empty() {
                    text.push_str(" · overrides ");
                    let mut previous = None;
                    for &earlier in &setting.overrides {
                        if earlier >= index || previous.is_some_and(|n| n >= earlier) {
                            return Err(Unsupported);
                        }
                        if previous.is_some() { text.push_str(", "); }
                        text.push_str(&format!("source {}",earlier+1));
                        previous = Some(earlier);
                    }
                }
                text
            }
            None if !declared && DEFAULTS.contains(&field) && setting.overrides.is_empty() =>
                "built-in default".to_owned(),
            _ => return Err(Unsupported),
        };
        if field == "type" && !declared {
            origin = if fields.contains_key("command") {
                "built-in default inferred from command".into()
            } else {
                "built-in default inferred from URL".into()
            };
        }
        if origins.insert(setting.field.clone(),origin).is_some() { return Err(Unsupported); }
    }
    if leaves.iter().any(|key| !origins.contains_key(key))
        || DEFAULTS.iter().any(|&key| !origins.contains_key(key))
    {
        return Err(Unsupported);
    }
    Ok(origins)
}

fn setting_path(field:&str,name:&str) -> Result<String> {
    // Mirror project_setting after the fixed env/header names have been checked.
    if name.contains('-') {
        Ok(format!("{field}[{}]",serde_json::to_string(name).map_err(|_|Unsupported)?))
    } else {
        Ok(format!("{field}.{name}"))
    }
}

fn safe_text(value: &str) -> bool {
    !sensitive(value)
        && !value.chars().any(|c| matches!(c, '\u{00ad}' | '\u{034f}'
            | '\u{180e}' | '\u{202f}' | '\u{fff9}'..='\u{fffb}'))
        && !value.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| matches!(word, "pwd" | "passphrase" | "auth" | "cookie" | "jwt"))
}

fn describe_server(server: &project_model::ProjectMcpServer, sources: usize) -> Result<String> {
    let entry = server.simple_definition().ok_or(Unsupported)?;
    let fields = entry.as_object().ok_or(Unsupported)?;
    if !safe_name(&server.name) || reserved(&server.name)
        || fields.keys().any(|key| !matches!(key.as_str(),
            "type" | "command" | "args" | "url" | "cwd" | "enabled" | "required" | "framing"
            | "startup_timeout_sec" | "tool_timeout_sec" | "env" | "headers" | "enabled_tools" | "disabled_tools"))
        || server.cwd.as_deref() != fields.get("cwd").and_then(Value::as_str)
        || fields.get("framing").and_then(Value::as_str).unwrap_or("auto") != server.framing
        || fields.get("startup_timeout_sec").and_then(Value::as_f64).unwrap_or(30.) != server.startup_timeout
        || fields.get("tool_timeout_sec").and_then(Value::as_f64).unwrap_or(300.) != server.tool_timeout
        || server.tool_filters_present != (fields.contains_key("enabled_tools") || fields.contains_key("disabled_tools"))
    {
        return Err(Unsupported);
    }

    // Use the same flags, executable and argument checks as the native
    // profile editor, including exact tool names and timeout bounds.
    let (draft, required) = parse_entry(&server.name,entry)?;
    if required != server.required || server.enabled != (entry["enabled"] != false) {
        return Err(Unsupported);
    }
    let origins = provenance(server,entry,sources)?;
    let mut lines = vec![format!("{} · {} · {}",server.name,
        if server.enabled { "Enabled" } else { "Disabled" },
        if server.required { "Required" } else { "Optional" })];
    match draft {
        ServerDraft::Stdio { command,args,.. } => {
            if server.transport != "stdio" || command != server.address || args != server.args
                || fields.contains_key("headers") || !safe_text(&command)
                || args.iter().any(|arg| !safe_text(arg))
            {
                return Err(Unsupported);
            }
            lines.push(format!("Transport · stdio · {}",origins["type"]));
            lines.push(format!("Command · {}\n{command}",origins["command"]));
            // JSON preserves argument boundaries, including empty arguments,
            // leading or trailing spaces, literal quotes and backslashes.
            let arguments = serde_json::to_string(&args).map_err(|_|Unsupported)?;
            lines.push(format!("Arguments · {arguments} · {}",origins["args"]));
            let cwd = server.cwd.as_deref().unwrap_or("selected project");
            if !safe_text(cwd) { return Err(Unsupported); }
            lines.push(format!("Working folder · {cwd} · {}",origins["cwd"]));
        }
        ServerDraft::Https { url,.. } => {
            let endpoint = https(&url)?;
            if server.transport != "streamable_http" || !server.args.is_empty()
                || fields.contains_key("env") || server.address != endpoint.as_str()
                || endpoint.port() == Some(0)
            {
                return Err(Unsupported);
            }
            lines.push(format!("Transport · streamable HTTP over HTTPS · {}",origins["type"]));
            lines.push(format!("Endpoint · {endpoint} · {}",origins["url"]));
            if server.enabled { lines.push("Remote tools receive the data sent to them.".into()); }
        }
    }
    lines.push(format!("Enabled · {} · {}",server.enabled,origins["enabled"]));
    lines.push(format!("Required · {} · {}",server.required,origins["required"]));
    lines.push(format!("Framing · {} · {}",server.framing,origins["framing"]));
    lines.push(format!("Startup timeout · {} seconds · {}",server.startup_timeout,origins["startup_timeout_sec"]));
    lines.push(format!("Tool timeout · {} seconds · {}",server.tool_timeout,origins["tool_timeout_sec"]));
    for (field,label,names) in [("env","Environment overrides",&server.environment_keys),
        ("headers","Custom headers",&server.header_keys)] {
        let declared=entry[field].as_object();
        if declared.map_or(0,|m|m.len())!=names.len() { return Err(Unsupported); }
        if names.is_empty() {
            let origin = origins.get(field).map(String::as_str).unwrap_or("no declaration");
            lines.push(format!("{label} · none · {origin}"));
        } else {
            for name in names {
                let value=declared.and_then(|m|m.get(name)).ok_or(Unsupported)?;
                let origin=origins.get(&setting_path(field,name)?).ok_or(Unsupported)?;
                lines.push(format!("{label} · {name} · {value} · {origin}"));
            }
        }
    }
    if server.tool_filters_present {
        for (key,label) in [("enabled_tools","Enabled tools"),("disabled_tools","Disabled tools")] {
            if let Some(value) = fields.get(key) {
                let tools = value.as_array().ok_or(Unsupported)?;
                if tools.iter().any(|tool| !tool.as_str().is_some_and(safe_text)) { return Err(Unsupported); }
                lines.push(format!("{label} · {} · {value}",origins.get(key).ok_or(Unsupported)?));
            }
        }
        lines.push("These are CLI settings. Confirm the tools offered after connection.".into());
    } else {
        lines.push("Tool filters · none configured".into());
    }
    Ok(lines.join("\n"))
}

pub(in crate::ordinary_profile::native) fn describe(model: &super::project_model::Snapshot) -> Result<Vec<String>> {
    // The owner adds an executable fingerprint per enabled local server at
    // connection time, or a single shorter notice before initial approval.
    let pins = model.servers.iter().filter(|s| s.enabled && s.transport == "stdio").count();
    if !model.present || !fingerprint(&model.revision) || model.sources.is_empty()
        || model.sources.len() > 65 || model.sources.len() + model.servers.len().max(1) + pins > MAX_DESCRIPTIONS
    {
        return Err(Unsupported);
    }
    let mut result = Vec::new();
    let mut remaining = MAX_TEXT - pins * 192;
    let mut push = |text: String| -> Result<()> {
        remaining = remaining.checked_sub(text.len() + 2).ok_or(Unsupported)?;
        result.push(text);
        Ok(())
    };
    let mut source_bytes = 0usize;
    let mut paths = BTreeSet::new();
    let mut projects = 0usize;
    for (index,source) in model.sources.iter().enumerate() {
        if !fingerprint(&source.revision) || source.bytes == 0 || source.bytes > 1024 * 1024
            || source.path.chars().any(char::is_control)
            || !paths.insert(source.path.replace('/',"\\").to_lowercase())
        {
            return Err(Unsupported);
        }
        source_bytes += source.bytes;
        if source_bytes > 2 * 1024 * 1024 { return Err(Unsupported); }
        let label = match source.path.rsplit(['/', '\\']).next() {
            Some("settings.json") if index == 0 => "Personal Muse settings".to_owned(),
            Some(".mcp.json") => {
                projects += 1;
                format!("Project .mcp.json · layer {projects} in merge order")
            }
            _ => return Err(Unsupported),
        };
        push(format!("Source {} · {label} · {} bytes\nSHA-256 {}",index+1,source.bytes,source.revision))?;
    }
    if projects == 0 || projects > 64 { return Err(Unsupported); }
    let mut names = BTreeSet::new();
    for server in &model.servers {
        if !names.insert(server.name.to_ascii_lowercase()) { return Err(Unsupported); }
        push(describe_server(server,model.sources.len())?)?;
    }
    if model.servers.is_empty() { push("This configuration declares no MCP servers.".into())?; }
    Ok(result)
}
