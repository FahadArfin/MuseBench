// Pure projection of project-mcp.mjs. The caller leases files, establishes the
// Git boundary, and supplies the isolated child environment. Nothing here reads
// a path, resolves a command, or grants access to an effective server.
use super::*;
use std::collections::BTreeSet;
use zeroize::Zeroize;

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProjectMcpSource {
    pub path: String,
    pub revision: String,
    pub bytes: usize,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProjectMcpSetting {
    pub field: String,
    // Index in Snapshot.sources. None denotes a default supplied by the CLI.
    pub source: Option<usize>,
    pub overrides: Vec<usize>,
}

#[derive(Clone, PartialEq)]
pub struct ProjectMcpServer {
    pub name: String,
    pub transport: &'static str,
    pub address: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub environment_keys: Vec<String>,
    pub header_keys: Vec<String>,
    pub enabled: bool,
    pub required: bool,
    pub framing: String,
    pub startup_timeout: f64,
    pub tool_timeout: f64,
    pub tool_filters_present: bool,
    pub setting_sources: Vec<ProjectMcpSetting>,
    definition: Option<Value>,
}

impl ProjectMcpServer {
    // Keep the literal spelling and omitted defaults for the definition check.
    // An enabled or disabled server must pass the same restriction.
    pub(in crate::ordinary_profile::native) fn simple_definition(&self) -> Option<&Value> {
        self.definition.as_ref()
    }
}

pub(in crate::ordinary_profile::native) struct Snapshot {
    pub revision: String,
    pub present: bool,
    pub sources: Vec<ProjectMcpSource>,
    pub servers: Vec<ProjectMcpServer>,
}

struct FingerprintInput(Value);
impl Drop for FingerprintInput {
    fn drop(&mut self) {
        fn clear(value: &mut Value) {
            match value {
                Value::String(s) => s.zeroize(),
                Value::Array(items) => items.iter_mut().for_each(clear),
                Value::Object(object) => object.values_mut().for_each(clear),
                _ => {}
            }
        }
        clear(&mut self.0);
    }
}

pub(in crate::ordinary_profile::native) struct Prepared {
    document: Option<FingerprintInput>,
    keys: Vec<String>,
    sources: Vec<ProjectMcpSource>,
    servers: Vec<ProjectMcpServer>,
}

impl Prepared {
    pub(in crate::ordinary_profile::native) fn environment_keys(&self) -> &[String] {
        &self.keys
    }

    // The Windows binding owner rejects case-insensitive name collisions. A
    // missing variable and a variable set to the empty string hash differently.
    pub(in crate::ordinary_profile::native) fn finish<'env>(
        mut self,
        mut lookup: impl FnMut(&str) -> Option<&'env str>,
    ) -> Result<Snapshot> {
        let mut revision = String::from("absent");
        let present = self.document.is_some();
        if let Some(mut document) = self.document.take() {
            let binding = document.0["environment"].as_object_mut().ok_or(Unsupported)?;
            for key in self.environment_keys() {
                binding.insert(key.clone(), lookup(key).map_or(Value::Null, |s| Value::String(s.into())));
            }
            revision = configuration_digest(&document.0)?;
        }
        Ok(Snapshot { revision, present, sources: self.sources, servers: self.servers })
    }
}

fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
}

fn validate_tree(value: &Value, depth: usize) -> Result<()> {
    if depth > 16 || value.is_null() { return Err(Unsupported); }
    match value {
        Value::Object(fields) => {
            for (name, child) in fields {
                if matches!(name.as_str(), "__proto__" | "constructor" | "prototype") {
                    return Err(Unsupported);
                }
                validate_tree(child, depth + 1)?;
            }
        }
        Value::Array(items) => {
            for item in items { validate_tree(item, depth + 1)?; }
        }
        _ => {}
    }
    Ok(())
}

// Only personal settings support aliases. Project overlays use canonical
// mcpServers entries even when the same server occurs in both layers.
fn personal_servers(text: &str) -> Result<Value> {
    let fields = map(text)?;
    let raw = match (fields.get("mcpServers"), fields.get("mcp_servers")) {
        (None, None) => return Ok(json!({})),
        (Some(v), None) | (None, Some(v)) => v.get(),
        _ => return Err(Unsupported),
    };
    let mut servers: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    validate_tree(&servers, 0)?;
    for entry in servers.as_object_mut().ok_or(Unsupported)?.values_mut() {
        let fields = entry.as_object_mut().ok_or(Unsupported)?;
        if let Some(mut transport) = fields.remove("transport") {
            if fields.contains_key("type") { return Err(Unsupported); }
            if transport == "streamable_http" { transport = json!("streamable-http"); }
            fields.insert("type".into(), transport);
        }
        if let Some(mode) = fields.remove("mode") {
            if fields.contains_key("required") || !(mode == "required" || mode == "optional") {
                return Err(Unsupported);
            }
            fields.insert("required".into(), Value::Bool(mode == "required"));
        }
        if fields.get("type").is_some_and(|v| v == "http") {
            fields.insert("type".into(), json!("streamable-http"));
        }
    }
    Ok(servers)
}

fn project_servers(text: &str) -> Result<Value> {
    let mut doc: Value = serde_json::from_str(text).map_err(|_| Unsupported)?;
    validate_tree(&doc, 0)?;
    let fields = doc.as_object_mut().ok_or(Unsupported)?;
    if fields.keys().any(|k| !matches!(k.as_str(), "$schema" | "mcpServers"))
        || fields.get("$schema").is_some_and(|s| !s.is_string())
    {
        return Err(Unsupported);
    }
    let servers = fields.remove("mcpServers").ok_or(Unsupported)?;
    for entry in servers.as_object().ok_or(Unsupported)?.values() {
        let entry = entry.as_object().ok_or(Unsupported)?;
        if entry.contains_key("transport") || entry.contains_key("mode") {
            return Err(Unsupported);
        }
    }
    Ok(servers)
}

#[derive(Default)]
enum Origin {
    #[default]
    Missing,
    Children(BTreeMap<String, Origin>),
    Leaf { source: usize, overrides: Vec<usize> },
}

// Merge objects recursively, but replace scalars and whole arrays. Source
// history follows leaves only, and is never inserted into the effective JSON.
fn merge(value: &mut Value, next: Value, origin: &mut Origin, source: usize) -> Result<()> {
    if let Value::Object(fields) = next {
        if !fields.is_empty() {
            if !value.is_object() {
                *value = json!({});
                *origin = Origin::Missing;
            }
            if !matches!(origin, Origin::Children(_)) {
                *origin = Origin::Children(BTreeMap::new());
            }
            let Origin::Children(children) = origin else { return Err(Unsupported); };
            let object = value.as_object_mut().ok_or(Unsupported)?;
            for (name, child) in fields {
                let prior = children.entry(name.clone()).or_default();
                merge(object.entry(name).or_insert(Value::Null), child, prior, source)?;
            }
            return Ok(());
        }
        // An empty object cannot erase an inherited non-empty object.
        if value.as_object().is_some_and(|map| !map.is_empty()) { return Ok(()); }
        *value = Value::Object(fields);
    } else {
        *value = next;
    }
    let overrides = match std::mem::take(origin) {
        Origin::Leaf { source: earlier, mut overrides } => {
            overrides.push(earlier);
            overrides
        }
        _ => Vec::new(),
    };
    *origin = Origin::Leaf { source, overrides };
    Ok(())
}

fn identifier(key: &str) -> bool {
    let mut bytes = key.bytes();
    bytes.next().is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
        && bytes.all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

fn project_setting(field: String, node: &Origin, out: &mut Vec<ProjectMcpSetting>) -> Result<()> {
    match node {
        Origin::Children(children) => {
            for (key, child) in children {
                let nested = if identifier(key) {
                    format!("{field}.{key}")
                } else {
                    format!("{field}[{}]", serde_json::to_string(key).map_err(|_| Unsupported)?)
                };
                project_setting(nested, child, out)?;
            }
        }
        Origin::Leaf { source, overrides } => {
            out.push(ProjectMcpSetting { field, source: Some(*source), overrides: overrides.clone() });
        }
        Origin::Missing => return Err(Unsupported),
    }
    Ok(())
}

fn setting_sources(entry: &Value, origin: &Origin) -> Result<Vec<ProjectMcpSetting>> {
    let Origin::Children(children) = origin else { return Err(Unsupported); };
    let mut result = Vec::new();
    for (key, node) in children { project_setting(key.clone(), node, &mut result)?; }
    for field in ["type", "args", "cwd", "enabled", "required", "framing",
        "startup_timeout_sec", "tool_timeout_sec"]
    {
        if entry.get(field).is_none() {
            result.push(ProjectMcpSetting { field: field.into(), source: None, overrides: Vec::new() });
        }
    }
    result.sort_by(|a, b| a.field.encode_utf16().cmp(b.field.encode_utf16()));
    Ok(result)
}

fn text(value: &Value, limit: usize) -> Result<&str> {
    value.as_str().filter(|s| s.encode_utf16().count() <= limit
        && !s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')).ok_or(Unsupported)
}

fn list(value: Option<&Value>) -> Result<&[Value]> {
    let Some(value) = value else { return Ok(&[]); };
    let items = value.as_array().filter(|v| v.len() <= 100).ok_or(Unsupported)?;
    for item in items { text(item, 4096)?; }
    Ok(items)
}

fn names(value: Option<&Value>) -> Result<Vec<String>> {
    let Some(value) = value else { return Ok(Vec::new()); };
    let object = value.as_object().filter(|v| v.len() <= 100).ok_or(Unsupported)?;
    let mut names = Vec::new();
    for (key, item) in object {
        if key.encode_utf16().count() > 200 || trim(key).is_empty()
            || key.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
        {
            return Err(Unsupported);
        }
        text(item, 16384)?;
        names.push(key.clone());
    }
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    Ok(names)
}

fn timeout(value: Option<&Value>, default: f64) -> Result<f64> {
    let Some(value) = value else { return Ok(default); };
    value.as_f64().filter(|s| s.is_finite() && *s > 0.).ok_or(Unsupported)
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(Value::Number(v)) => v.as_f64() != Some(0.),
        Some(Value::String(v)) => !v.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

// The launchable subset deliberately uses the same restrictive name, command,
// argument and HTTPS validation as personal approvals. Validate the stripped
// copy but retain the exact effective definition, including filters and defaults.
fn simple(name: &str, entry: &Value) -> bool {
    let Some(fields) = entry.as_object() else { return false; };
    let mut base = serde_json::Map::new();
    for (field, value) in fields {
        match field.as_str() {
            "env" | "headers" | "cwd" |
            "type" | "enabled" | "required" | "url" | "command" | "args" |
            "framing" | "startup_timeout_sec" | "tool_timeout_sec" | "enabled_tools" | "disabled_tools" => {
                base.insert(field.clone(), value.clone());
            }
            _ => return false,
        }
    }
    parse_entry(name, &Value::Object(base)).is_ok()
}

fn preview(name: &str, entry: &Value, origin: &Origin) -> Result<ProjectMcpServer> {
    let fields = entry.as_object().ok_or(Unsupported)?;
    if name.is_empty() || trim(name) != name || name.encode_utf16().count() > 200
        || fields.keys().any(|k| !matches!(k.as_str(),
            "type" | "command" | "args" | "env" | "cwd" | "framing" | "url" | "headers"
            | "enabled" | "required" | "startup_timeout_sec" | "tool_timeout_sec"
            | "enabled_tools" | "disabled_tools"))
    {
        return Err(Unsupported);
    }
    let command = truthy(entry.get("command"));
    let remote = truthy(entry.get("url"));
    if command == remote
        || entry.get("enabled").is_some_and(|v| !v.is_boolean())
        || entry.get("required").is_some_and(|v| !v.is_boolean())
    {
        return Err(Unsupported);
    }
    let startup_timeout = timeout(entry.get("startup_timeout_sec"), 30.)?;
    let tool_timeout = timeout(entry.get("tool_timeout_sec"), 300.)?;
    let args = list(entry.get("args"))?;
    let enabled_tools = list(entry.get("enabled_tools"))?;
    let disabled_tools = list(entry.get("disabled_tools"))?;
    let environment_keys = names(entry.get("env"))?;
    let header_keys = names(entry.get("headers"))?;
    let framing = match entry.get("framing") {
        Some(v) => v.as_str().ok_or(Unsupported)?,
        None => "auto",
    };
    if !matches!(framing, "auto" | "line_delimited_json" | "content_length") {
        return Err(Unsupported);
    }
    let kind = match entry.get("type") {
        Some(v) => v.as_str().ok_or(Unsupported)?,
        None if command => "stdio",
        None => "streamable-http",
    };
    let (transport, address) = match kind {
        "stdio" => {
            let command = text(&entry["command"], 4096)?;
            if trim(command).is_empty() || remote || fields.contains_key("headers") {
                return Err(Unsupported);
            }
            if let Some(cwd) = entry.get("cwd") { text(cwd, 4096)?; }
            ("stdio", command.to_owned())
        }
        "streamable-http" => {
            let url = url::Url::parse(entry["url"].as_str().ok_or(Unsupported)?)
                .map_err(|_| Unsupported)?;
            if !matches!(url.scheme(), "https" | "http") || !url.has_host()
                || !url.username().is_empty() || url.password().is_some_and(|v| !v.is_empty())
                || url.fragment().is_some_and(|v| !v.is_empty())
                || url.query().is_some_and(|v| !v.is_empty())
                || command || fields.contains_key("args") || fields.contains_key("env")
                || truthy(entry.get("cwd")) || framing != "auto"
                || url.scheme() == "http" && !matches!(url.host_str(),
                    Some("127.0.0.1" | "localhost" | "[::1]"))
            {
                return Err(Unsupported);
            }
            ("streamable_http", format!("{}{}", url.origin().ascii_serialization(), url.path()))
        }
        _ => return Err(Unsupported),
    };
    // Complex definitions still participate in the exact digest. Never hand
    // argument, address or working-directory text from them to a view.
    let supported = simple(name, entry);
    Ok(ProjectMcpServer {
        name: name.to_owned(),
        transport,
        address: if supported { address } else { String::new() },
        args: if supported {
            args.iter().map(|v| v.as_str().ok_or(Unsupported).map(str::to_owned))
                .collect::<Result<_>>()?
        } else { Vec::new() },
        cwd: entry.get("cwd").map(|v| {
            if supported { v.as_str().unwrap_or_default().to_owned() } else { "[withheld]".to_owned() }
        }),
        environment_keys,
        header_keys,
        enabled: entry["enabled"] != false,
        required: entry["required"] == true,
        framing: framing.to_owned(),
        startup_timeout,
        tool_timeout,
        tool_filters_present: !enabled_tools.is_empty() || !disabled_tools.is_empty(),
        setting_sources: setting_sources(entry, origin)?,
        definition: supported.then(|| entry.clone()),
    })
}

const ENVIRONMENT: &[&str] = &[
    "HOME", "PATH", "USER", "LOGNAME", "TMPDIR", "TEMP", "TMP", "SHELL", "LANG",
    "LC_ALL", "TERM", "PROVENANCE_PROVIDER_SCOPE", "COMSPEC", "PATHEXT", "SYSTEMROOT", "WINDIR",
];

// Scan in the same order as the desktop's global expression. A pair of dollar
// signs escapes a dollar. Default text consumes through the next closing brace
// and is not interpolated again. Only ASCII identifier keys are references.
fn references(text: &str, keys: &mut BTreeSet<String>) -> Result<()> {
    let bytes = text.as_bytes();
    let Some(last) = bytes.iter().rposition(|&b| b == b'}') else { return Ok(()); };
    let mut pos = 0;
    while pos < last {
        if bytes[pos] != b'$' {
            pos += 1;
            continue;
        }
        match bytes[pos + 1] {
            b'$' => { pos += 2; continue; }
            b'{' => {}
            _ => { pos += 1; continue; }
        }
        let start = pos + 2;
        let mut end = start;
        while end < last && (bytes[end] == b'_' || bytes[end].is_ascii_alphanumeric()) { end += 1; }
        if start >= end || bytes[start].is_ascii_digit() {
            pos += 1;
            continue;
        }
        if bytes[end] == b'}' {
            pos = end + 1;
        } else if end + 2 <= last && bytes[end..].starts_with(b":-") {
            pos = end + 2;
            while bytes[pos] != b'}' { pos += 1; }
            pos += 1;
        } else {
            pos += 1;
            continue;
        }
        let key = text[start..end].to_ascii_uppercase();
        if key == "META_API_KEY" { return Err(Unsupported); }
        keys.insert(key);
    }
    Ok(())
}

fn layer(
    path: &str,
    bytes: &[u8],
    personal: bool,
    sources: &mut Vec<ProjectMcpSource>,
    effective: &mut Value,
    origins: &mut Origin,
) -> Result<()> {
    if path.is_empty() || bytes.len() > LIMIT || sources.iter().any(|item| item.path == path) {
        return Err(Unsupported);
    }
    // TextDecoder removes one UTF-8 BOM. File revisions still cover the BOM.
    // checked rejects duplicate keys recursively before Value can collapse them.
    let text = checked(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))?;
    let servers = if personal { personal_servers(text)? } else { project_servers(text)? };
    // Later layers cannot remove a server, so reject an overlarge layer
    // before building provenance for it.
    if servers.as_object().ok_or(Unsupported)?.len() > MAX_SERVERS {
        return Err(Unsupported);
    }
    merge(effective, servers, origins, sources.len())?;
    sources.push(ProjectMcpSource {
        path: path.into(),
        revision: format!("{:x}", Sha256::digest(bytes)),
        bytes: bytes.len(),
    });
    Ok(())
}

pub(in crate::ordinary_profile::native) fn prepare(
    root: &str,
    boundary: &str,
    marker: &Value,
    personal: Option<(&str, &[u8])>,
    projects: &[(String, Vec<u8>)],
    instructions: &[(String, String)],
) -> Result<Prepared> {
    if projects.is_empty() {
        return Ok(Prepared {
            document: None,
            keys: Vec::new(),
            sources: Vec::new(),
            servers: Vec::new(),
        });
    }
    if root.is_empty() || boundary.is_empty() || projects.len() > 64 || instructions.len() > 200 {
        return Err(Unsupported);
    }
    if !marker.is_null() {
        let fields = marker.as_object().ok_or(Unsupported)?;
        let size = marker["size"].as_u64().ok_or(Unsupported)?;
        if fields.len() != 2 || !(marker["kind"] == "file" || marker["kind"] == "directory" && size == 0) {
            return Err(Unsupported);
        }
    }
    let initial = personal.map_or(0, |(_, raw)| raw.len());
    let bytes = projects.iter().try_fold(initial, |count, (_, raw)| {
        count.checked_add(raw.len()).ok_or(Unsupported)
    })?;
    if bytes > 2 * LIMIT { return Err(Unsupported); }

    let mut sources = Vec::new();
    let mut origins = Origin::Missing;
    let mut effective = json!({});
    if let Some((path, bytes)) = personal {
        layer(path, bytes, true, &mut sources, &mut effective, &mut origins)?;
    }
    // The lease orders present project files from the Git boundary down to
    // the selected project. Paths are neither sorted nor recanonicalized here.
    for (path, bytes) in projects {
        layer(path, bytes, false, &mut sources, &mut effective, &mut origins)?;
    }

    let entries = effective.as_object().ok_or(Unsupported)?;
    if entries.len() > MAX_SERVERS { return Err(Unsupported); }
    let mut servers = Vec::with_capacity(entries.len());
    let mut keys: BTreeSet<_> = ENVIRONMENT.iter().map(|s| (*s).to_owned()).collect();
    for name in musebench_core::work::json::js_object_keys(entries) {
        let Origin::Children(children) = &origins else { return Err(Unsupported); };
        let entry = &entries[name];
        servers.push(preview(name, entry, children.get(name).ok_or(Unsupported)?)?);
        if let Some(environment) = entry.get("env").and_then(Value::as_object) {
            for value in environment.values() {
                references(value.as_str().ok_or(Unsupported)?, &mut keys)?;
            }
        }
    }

    // Only the source metadata and effective configuration enter the stable
    // digest. Instructions stay in their original walk order, with relative
    // paths and full text. Neither defaults nor provenance enter the hash.
    let mut document = FingerprintInput(json!({
        "root": root,
        "boundary": boundary,
        "marker": marker,
        "sources": &sources,
        "environment": {},
        "instructions": instructions.iter().map(|(path, text)| {
            json!({ "path": path, "text": text })
        }).collect::<Vec<_>>(),
    }));
    document.0["effective"] = effective;
    Ok(Prepared {
        document: Some(document),
        keys: keys.into_iter().collect(),
        sources,
        servers,
    })
}
