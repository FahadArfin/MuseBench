// Profile management is local only. No binary discovery or server launch.
// At runtime ExecConfig owns the other layers and their source leases.
use super::*;
use zeroize::Zeroizing;

const SETTINGS: &str = "settings.json";
const BACKUP: &str = "settings.json.musebench-backup";
const EMPTY_SETTINGS: &[u8] = b"{\"schema_version\":1}\n";
const EMPTY_REVIEWS: &[u8] = b"{\"version\":1,\"mcp\":{},\"plugins\":null}\n";
const MAX_SERVERS: usize = 250;

#[derive(Clone, PartialEq, Eq)]
pub enum ServerDraft {
    Https {
        name: String,
        url: String,
    },
    Stdio {
        name: String,
        command: String,
        args: Vec<String>,
    },
}
#[derive(Clone, PartialEq, Eq)]
pub enum ServerAction {
    Save(ServerDraft),
    SaveWithOptions(ServerDraft, String),
    UpdateOptions {
        name: String,
        revision: String,
        options: String,
        required: bool,
    },
    ReplaceDefinition {
        name: String,
        revision: String,
        draft: ServerDraft,
    },
    Enable(String),
    Disable(String),
    Remove(String),
    Approve(String),
}
#[derive(Clone, PartialEq, Eq)]
pub struct ServerRow {
    pub name: String,
    pub transport: &'static str,
    pub address: Option<String>,
    pub details: Option<ServerDraft>,
    pub options: Vec<String>,
    // A projection of the validated option fields only. An unsupported
    // record, including any hidden credentials, never has an editable copy.
    pub options_json: Option<String>,
    pub enabled: bool,
    pub required: bool,
    pub approved: bool,
    pub supported: bool,
    pub conflicted: bool,
    pub revision: String,
}
pub struct ServerReview {
    pub rows: Vec<ServerRow>,
    pub withheld: usize,
    pub can_add: bool,
    project_root: Option<String>,
    owner: Arc<()>,
    source: SourceStamp,
    selection: Selection,
    auth_expires: Instant,
}

impl ServerReview {
    pub fn auth_expires_at(&self) -> Instant {
        self.auth_expires
    }

    pub fn has_project_folder(&self) -> bool {
        self.project_root.is_some()
    }

    fn checked_folder<'a>(&self, entry: &'a Value) -> Result<Option<&'a str>> {
        use crate::ordinary_profile::native::ordinary_exec_config::McpImage;
        let Some(value) = entry.get("cwd") else { return Ok(None) };
        let path = value.as_str().ok_or(Unsupported)?;
        let root = self.project_root.as_deref().ok_or(Unsupported)?;
        if !McpImage::cwd_in_project(path, root) { return Err(Unsupported); }
        Ok(Some(path))
    }

    pub fn review_profile_options(&self, draft: &ServerDraft, raw: &str) -> Result<Vec<String>> {
        let entry = draft.with_options(true, raw)?;
        let _ = self.checked_folder(&entry)?;
        server_options(&entry)
    }

    /// Edit a validated options draft. None restores the CLI default and
    /// an empty relative path explicitly selects the reviewed project root.
    pub fn working_folder_options(
        &self, row: &ServerRow, raw: &str, relative: Option<&str>,
    ) -> Result<String> {
        if !row.supported || row.conflicted || !self.rows.contains(row) {
            return Err(Stale);
        }
        let draft = row.details.as_ref().ok_or(Unsupported)?;
        if !matches!(draft, ServerDraft::Stdio { .. }) {
            return Err(Unsupported);
        }
        // Reject duplicates, unknown keys or hidden values before parsing
        // to a mutable object, even if the field would be removed below.
        draft.review_options(raw)?;
        let mut options: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
        if let Some(relative) = relative {
            let root = self.project_root.as_deref().ok_or(Unsupported)?;
            let mut path = root.to_owned();
            if !relative.is_empty() {
                if relative.len() > 16 * 1024 { return Err(Unsupported); }
                for part in relative.split(['\\', '/']) {
                    if !ordinary_discovery_packages::safe_part(part) {
                        return Err(Unsupported);
                    }
                    path.push('\\');
                    path.push_str(part);
                }
            }
            options["cwd"] = Value::String(path);
        } else {
            options.as_object_mut().ok_or(Unsupported)?.remove("cwd");
        }
        let next = options.to_string();
        self.review_profile_options(draft, &next)?;
        Ok(next)
    }
}

impl ServerRow {
    pub fn working_folder_changes(&self, raw: &str) -> Result<bool> {
        let draft = self.details.as_ref().ok_or(Unsupported)?;
        let before = draft.with_options(true, self.options_json.as_deref().ok_or(Unsupported)?)?;
        let after = draft.with_options(true, raw)?;
        Ok(before.get("cwd") != after.get("cwd"))
    }
}

/// Original exact object. Never surface raw settings or review files to the UI.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::ordinary_profile::native) struct ApprovedServer {
    pub name: String,
    pub revision: String,
    pub entry: Value,
}

fn sensitive(value: &str) -> bool {
    let s = value.to_ascii_lowercase();
    s.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
        || ["secret","password","passwd","credential","authorization","bearer","token",
            "api-key","api_key","apikey","api.key","api key","private-key","private_key",
            "access-key","access_key","client-key","client_key","--key","--auth",
            "--header","--env","--cookie","--session","--pass","--jwt","--user","--proxy",
            "ghp_","gho_","ghs_","github_pat_","xoxb-","xoxp-","xoxa-","xoxr-",
            "xoxs-","akia","-----begin","$","%","?","#","="]
            .iter().any(|m|s.contains(*m))
        || s.split(['/', '\\', ':', ' ', '.']).any(|part|part.starts_with("sk-"))
        || s.as_bytes().split(|b|!b.is_ascii_alphanumeric()).any(|part|part.len()>=25)
}
fn safe_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|v| v.is_ascii_alphanumeric() || matches!(*v, b'_' | b'-'))
        && !sensitive(name)
}
fn reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace('-', "_");
    matches!(
        name.as_str(),
        "__proto__" | "constructor" | "prototype" | "musebench"
    ) || name.starts_with("musebench_")
}
fn https(value: &str) -> Result<url::Url> {
    if !ServerDraft::accepts_https_input(value)
        || !value
            .get(..8)
            .is_some_and(|v| v.eq_ignore_ascii_case("https://"))
        || value[8..].starts_with('/')
        || value.split('/').any(|s| matches!(s, "." | ".."))
    {
        return Err(Unsupported);
    }
    let url = url::Url::parse(value).map_err(|_| Unsupported)?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str().len() > 2000
        || sensitive(url.as_str())
    {
        return Err(Unsupported);
    }
    Ok(url)
}
fn program(command: &str) -> bool {
    if command.is_empty()
        || command.encode_utf16().count() > 4096
        || command.starts_with('-')
        || command.trim() != command
        || sensitive(command)
        || command.contains('@')
    {
        return false;
    }
    if !command.contains(['\\', '/', ':']) {
        return ordinary_discovery_packages::safe_part(command)
            && command
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    }
    let raw = command.as_bytes();
    raw.len() > 3
        && raw[0].is_ascii_alphabetic()
        && raw[1] == b':'
        && matches!(raw[2], b'/' | b'\\')
        && command[3..]
            .split(['/', '\\'])
            .all(ordinary_discovery_packages::safe_part)
}
impl ServerDraft {
    /// Apply the same private-value checks to incomplete input and pastes.
    /// A complete draft must still pass URL parsing and validation at review.
    pub fn accepts_https_input(value: &str) -> bool {
        let scheme = b"https://";
        let prefix = value.len().min(scheme.len());
        value.len() <= 2000 && value.is_ascii()
            && value.as_bytes()[..prefix].eq_ignore_ascii_case(&scheme[..prefix])
            && !value.contains(['\\', '@'])
            && !value.chars().any(char::is_whitespace) && !sensitive(value)
    }

    fn with_options(&self, canonical: bool, raw: &str) -> Result<Value> {
        self.replace_options(self.validated()?.entry(canonical), raw)
    }

    fn replace_options(&self, mut entry: Value, raw: &str) -> Result<Value> {
        if raw.len()>32 * 1024 { return Err(Unsupported); }
        unique(raw,0)?;
        let options:Value=serde_json::from_str(raw).map_err(|_|Unsupported)?;
        let fields = entry.as_object_mut().ok_or(Unsupported)?;
        for &key in REVIEW_OPTIONS { fields.remove(key); }
        for (k,v) in options.as_object().ok_or(Unsupported)? {
            if !REVIEW_OPTIONS.contains(&k.as_str()) { return Err(Unsupported); }
            entry[k.as_str()]=v.clone();
        }
        parse_entry(self.name(), &entry)?;
        Ok(entry)
    }

    /// Use the same closed set of fields in the editor, confirmation and write.
    pub fn review_options(&self, raw:&str) -> Result<Vec<String>> {
        server_options(&self.with_options(true,raw)?)
    }

    fn name(&self) -> &str {
        match self {
            Self::Https { name, .. } | Self::Stdio { name, .. } => name,
        }
    }
    pub fn validated(&self) -> Result<Self> {
        if !safe_name(self.name()) || reserved(self.name()) {
            return Err(Unsupported);
        }
        match self {
            Self::Https { name, url } => Ok(Self::Https {
                name: name.clone(),
                url: https(url)?.to_string(),
            }),
            Self::Stdio {
                name,
                command,
                args,
            } => {
                if command.chars().any(char::is_control)
                    || command.encode_utf16().count() > 4096
                    || !program(command.trim())
                    || args.len() > 80
                    || args.iter().any(|arg| {
                        arg.encode_utf16().count() > 4096
                            || sensitive(arg)
                            || arg.contains('\u{60}')
                            || arg.contains("://") && https(arg).is_err()
                            || arg.contains('@') && !arg.starts_with('@')
                    })
                {
                    return Err(Unsupported);
                }
                Ok(Self::Stdio {
                    name: name.clone(),
                    command: command.trim().to_owned(),
                    args: args.clone(),
                })
            }
        }
    }
    fn entry(&self, canonical: bool) -> Value {
        let (transport, mut value) = match self {
            Self::Https { url, .. } => ("streamable_http", json!({"url":url})),
            Self::Stdio { command, args, .. } => ("stdio", json!({"command":command,"args":args})),
        };
        value["enabled"] = json!(true);
        if canonical {
            value["type"] = json!(if transport == "stdio" {
                "stdio"
            } else {
                "streamable-http"
            });
            value["required"] = json!(false);
        } else {
            value["transport"] = json!(transport);
            value["mode"] = json!("optional");
        }
        value
    }
}

// Never deserialize an object into Value before rejecting duplicate keys,
// including those inside coexisting fields and arrays.
fn unique(raw: &str, depth: usize) -> Result<()> {
    if depth > 64 {
        return Err(Unsupported);
    }
    match raw.trim_start().as_bytes().first() {
        Some(b'{') => {
            for part in map(raw)?.values() {
                unique(part.get(), depth + 1)?;
            }
        }
        Some(b'[') => {
            let parts: Vec<&RawValue> = serde_json::from_str(raw).map_err(|_| Unsupported)?;
            for part in parts {
                unique(part.get(), depth + 1)?;
            }
        }
        _ => (),
    }
    Ok(())
}
pub(super) fn checked(bytes: &[u8]) -> Result<&str> {
    if bytes.len() > LIMIT {
        return Err(Unsupported);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
    if !text.trim_start().starts_with('{') {
        return Err(Unsupported);
    }
    unique(text, 0)?;
    Ok(text)
}
fn version(raw: &&RawValue) -> bool {
    serde_json::from_str::<f64>(raw.get()).ok() == Some(1.0)
}
fn settings(bytes: &[u8]) -> Result<(&'static str, Members<'_>)> {
    let top = map(checked(bytes)?)?;
    if top.contains_key("mcpServers") && top.contains_key("mcp_servers")
        || top.get("schema_version").is_some_and(|v| !version(v))
    {
        return Err(Unsupported);
    }
    let key = if top.contains_key("mcpServers") {
        "mcpServers"
    } else {
        "mcp_servers"
    };
    let entries = top
        .get(key)
        .map(|raw| map(raw.get()))
        .transpose()?
        .unwrap_or_default();
    if entries.len() > MAX_SERVERS {
        return Err(Unsupported);
    }
    Ok((key, entries))
}
fn approvals(bytes: &[u8]) -> Result<BTreeMap<String, String>> {
    let top = map(checked(bytes)?)?;
    if !top.get("version").is_some_and(version) {
        return Err(Unsupported);
    }
    let entries = map(top.get("mcp").ok_or(Unsupported)?.get())?;
    let mut grants = BTreeMap::new();
    for (name, raw) in entries {
        let digest: String = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Unsupported);
        }
        grants.insert(name, digest);
    }
    Ok(grants)
}

// Share the original configurationDigest encoding with project overlays and
// plugins. JSON number spellings such as 30.0 and 3e1 must both hash as 30.
fn digest(entry: &Value) -> Result<String> {
    if !entry.is_object() { return Err(Unsupported); }
    configuration_digest(entry)
}
// This is display data only. The original JSON, including any explicit
// default or list ordering, remains the source of the CLI settings and hash.
const REVIEW_OPTIONS: &[&str] = &[
    "cwd","framing","startup_timeout_sec","tool_timeout_sec","enabled_tools","disabled_tools",
    "env","headers",
];
// Fixed protocol and presentation settings only. These maps are never merged
// into the application environment. The SDK reads its own reviewed JSON.
fn public_server_fields(entry: &Value, key: &str, value: &Value) -> Result<()> {
    let local = entry.get("command").is_some();
    if (key=="env") != local { return Err(Unsupported); }
    let fields=value.as_object().ok_or(Unsupported)?;
    let locale = |s:&str| {
        let b = s.as_bytes();
        b.len()==5 && b[..2].iter().all(u8::is_ascii_lowercase)
            && b[2]==b'-' && b[3..].iter().all(u8::is_ascii_uppercase)
    };
    for (name,value) in fields {
        let text=value.as_str().ok_or(Unsupported)?;
        let valid=match (key,name.as_str()) {
            ("env","NO_COLOR"|"DO_NOT_TRACK") => text=="1",
            ("env","FORCE_COLOR") => text=="0",
            ("env","TERM") => text=="dumb",
            ("env","LANG"|"LC_ALL") => matches!(text,"C"|"C.UTF-8")
                || text.strip_suffix(".UTF-8").is_some_and(|tag|tag.len()==5 && tag.as_bytes()[2]==b'_'
                    && locale(&tag.replace('_',"-"))),
            ("headers","Accept-Language") => locale(text)
                || text.len()==2 && text.bytes().all(|b|b.is_ascii_lowercase()),
            ("headers","Cache-Control") => matches!(text,"no-store"|"no-cache"),
            ("headers","Pragma") => text=="no-cache",
            _ => false,
        };
        if !valid { return Err(Unsupported); }
    }
    Ok(())
}

fn server_options(entry: &Value) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let mut seen = BTreeSet::new();
    for &key in REVIEW_OPTIONS {
        let Some(value) = entry.get(key) else { continue };
        match key {
            "cwd" => {
                use crate::ordinary_profile::native::ordinary_exec_config::McpImage;
                let path = value.as_str().ok_or(Unsupported)?;
                if entry.get("command").is_none() || sensitive(path) || path.contains('@')
                    || !McpImage::valid_cwd(path)
                {
                    return Err(Unsupported);
                }
            }
            "env" | "headers" => public_server_fields(entry,key,value)?,
            "framing" if value == "auto" || entry.get("command").is_some()
                && matches!(value.as_str(), Some("line_delimited_json"|"content_length")) => {}
            "startup_timeout_sec" | "tool_timeout_sec" => {
                let maximum = if key == "startup_timeout_sec" { 300.0 } else { 3600.0 };
                let seconds = value.as_f64().ok_or(Unsupported)?;
                if !(0.001..=maximum).contains(&seconds) { return Err(Unsupported); }
            }
            "enabled_tools" | "disabled_tools" => {
                let list = value.as_array().filter(|a| !a.is_empty() && a.len()<=100).ok_or(Unsupported)?;
                for tool in list {
                    let name = tool.as_str().ok_or(Unsupported)?;
                    if name.is_empty() || name.len()>96 || !name.as_bytes()[0].is_ascii_alphanumeric()
                        || !name.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'_'|b'-'|b'.'))
                        || sensitive(name) || !seen.insert(name.to_ascii_lowercase()) {
                        return Err(Unsupported);
                    }
                }
            }
            _ => return Err(Unsupported),
        }
        lines.push(format!("{key} · {value}"));
    }
    Ok(lines)
}

fn parse_entry(name: &str, entry: &Value) -> Result<(ServerDraft, bool)> {
    let fields = entry.as_object().ok_or(Unsupported)?;
    server_options(entry)?;
    if fields.keys().any(|key| {
        !REVIEW_OPTIONS.contains(&key.as_str()) && !matches!(
            key.as_str(),
            "transport" | "type" | "enabled" | "mode" | "required" | "url" | "command" | "args"
        )
    }) || fields.contains_key("transport") && fields.contains_key("type")
        || fields.contains_key("mode") && fields.contains_key("required")
        || fields.contains_key("url") == fields.contains_key("command")
        || fields.get("enabled").is_some_and(|v| !v.is_boolean())
    {
        return Err(Unsupported);
    }
    let required = match (fields.get("mode"), fields.get("required")) {
        (None, None) => false,
        (Some(mode), None) if mode == "optional" || mode == "required" => mode == "required",
        (None, Some(value)) => value.as_bool().ok_or(Unsupported)?,
        _ => return Err(Unsupported),
    };
    let stdio = fields.contains_key("command");
    if let Some(value) = fields.get("type").or_else(|| fields.get("transport")) {
        let kind = value.as_str().ok_or(Unsupported)?;
        if stdio && kind != "stdio"
            || !stdio
                && !(kind == "streamable-http"
                    || kind == "streamable_http" && fields.contains_key("transport"))
        {
            return Err(Unsupported);
        }
    }
    let draft = if stdio {
        let command = entry["command"].as_str().ok_or(Unsupported)?;
        if command.trim() != command {
            return Err(Unsupported);
        }
        let args = fields
            .get("args")
            .map(|a| serde_json::from_value(a.clone()).map_err(|_| Unsupported))
            .transpose()?
            .unwrap_or_default();
        ServerDraft::Stdio {
            name: name.to_owned(),
            command: command.to_owned(),
            args,
        }
    } else {
        if fields.contains_key("args") {
            return Err(Unsupported);
        }
        ServerDraft::Https {
            name: name.to_owned(),
            url: entry["url"].as_str().ok_or(Unsupported)?.to_owned(),
        }
    };
    draft.validated()?;
    // Existing grants cover literal URL spelling and omitted defaults.
    Ok((draft, required))
}

impl SavedCustomize {
    /// Both dialects permit one transport/type, one mode/required, optional
    /// enabled (default true), HTTPS or stdio, and bounded literal options.
    /// Disabled entries must validate too, then are omitted. Enabled entries
    /// need exact individual grants. Runtime must separately guard all other
    /// settings, project/system layers, and retained source identity.
    pub(in crate::ordinary_profile::native) fn approved_servers(
        settings_bytes: Option<&[u8]>,
        review_bytes: Option<&[u8]>,
    ) -> Result<Vec<ApprovedServer>> {
        let (_, entries) = settings(settings_bytes.unwrap_or(EMPTY_SETTINGS))?;
        let grants = approvals(review_bytes.unwrap_or(EMPTY_REVIEWS))?;
        let mut seen = BTreeSet::new();
        let mut approved = Vec::new();
        for (name, raw) in entries {
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(Unsupported);
            }
            let entry: Value = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
            parse_entry(&name, &entry)?;
            if entry["enabled"] == false {
                continue;
            }
            let revision = digest(&entry)?;
            if grants.get(&name) != Some(&revision) {
                return Err(Unsupported);
            }
            approved.push(ApprovedServer {
                name,
                revision,
                entry,
            });
        }
        Ok(approved)
    }
}

type FileStamp = (Identity, [u8; 32]);

#[derive(Clone, PartialEq, Eq)]
struct Selection {
    database: Option<(Identity, DatabaseStamp)>,
    epoch: u64,
}
impl Selection {
    fn capture(owner: &SavedCustomize) -> Result<Self> {
        let roots = &owner.roots;
        let database = match open_relative(
            roots.controller_directory(),
            "musebench.sqlite",
            false,
            true,
        ) {
            Ok(file) => {
                let id = file_identity(&file)?;
                check_regular(&file, id)?;
                Some((id, database_stamp(&file)?))
            }
            Err(ProfileError::MissingEntry) if owner.guidance.is_none() => None,
            _ => return Err(Stale),
        };
        Ok(Self {
            database,
            epoch: roots.controller_epoch().load(Ordering::Acquire),
        })
    }
    fn current(&self, owner: &SavedCustomize, until: Instant) -> Result<()> {
        if owner.uncertain || owner.roots.work_controller.is_some() || Instant::now() >= until {
            return Err(Stale);
        }
        owner.roots.revalidate()?;
        navigation::no_pending_session_open(&owner.roots)?;
        if let Some(g) = &owner.guidance {
            let workspace = g.workspace.as_ref().ok_or(Stale)?;
            g.roots.check_project_workspace(workspace)?;
            if g.uncertain
                || self.database.as_ref() != Some(&(g.file, g.stamp.clone()))
                || self.epoch != g.epoch
            {
                return Err(Stale);
            }
        }
        if Self::capture(owner)? != *self {
            return Err(Stale);
        }
        Ok(())
    }
}

impl SavedCustomize {
    // Keep the controller reader, closed database image and selected project
    // pinned through all stages. An empty profile never invents a project.
    fn server_scope<T>(
        &self,
        until: Instant,
        run: impl FnOnce(&Selection) -> Result<T>,
    ) -> Result<T> {
        if self.uncertain {
            return Err(Unknown);
        }
        if self.roots.work_controller.is_some() || Instant::now() >= until {
            return Err(Stale);
        }
        if self.guidance.is_none() && Selection::capture(self)?.database.is_none() {
            let _reader = self.roots.controller_access().read(until)?;
            clean(&self.roots)?;
            let selection = Selection::capture(self)?;
            if selection.database.is_some() {
                return Err(Stale);
            }
            selection.current(self, until)?;
            let result = run(&selection)?;
            selection.current(self, until)?;
            return Ok(result);
        }
        let (file, stamp, epoch, (selection, output)) = read_closed_db(&self.roots, until, |db| {
            if let Some(g) = &self.guidance {
                if review(
                    db,
                    g.project.as_deref().ok_or(Stale)?,
                    g.task.as_deref(),
                    g.field,
                )? != g.basis
                {
                    return Err(Stale);
                }
            } else {
                read_guidance(db, None, None, SavedGuidanceField::Workspace)?;
            }
            let selection = Selection::capture(self)?;
            selection.current(self, until)?;
            let output = run(&selection)?;
            selection.current(self, until)?;
            Ok((selection, output))
        })?;
        if selection.database != Some((file, stamp)) || selection.epoch != epoch {
            return Err(Stale);
        }
        Ok(output)
    }
}

struct Source {
    stamp: FileStamp,
    bytes: Zeroizing<Vec<u8>>,
    // Release the no-write/no-delete lease last, after wiping the buffer.
    _held: File,
}
impl Source {
    fn read(parent: &File, name: &str) -> Result<Option<Self>> {
        document(parent, name, LIMIT)?
            .map(|(file, raw)| {
                let bytes = Zeroizing::new(raw);
                let identity = file_identity(&file)?;
                check_regular(&file, identity)?;
                Ok(Self {
                    stamp: (identity, Sha256::digest(bytes.as_slice()).into()),
                    _held: file,
                    bytes,
                })
            })
            .transpose()
    }
}
#[derive(Default)]
struct Layers {
    names: BTreeSet<String>,
    stamps: Vec<(Option<Identity>, Option<FileStamp>, Option<FileStamp>)>,
    _files: Vec<Source>,
    _dirs: Vec<DirectoryLease>,
}
impl Layers {
    fn inspect(owner: &SavedCustomize, until: Instant) -> Result<Self> {
        let mut layers = Self::default();
        let Some(g) = &owner.guidance else {
            return Ok(layers);
        };
        let workspace = g.workspace.as_ref().ok_or(Stale)?;
        let parent = owner.roots.handles.directories[1..=2]
            .iter()
            .find(|root| {
                if let Some(first) = workspace.held.first() {
                    check_parent(&root.facts, &first.facts).is_ok()
                } else {
                    normalized_path(&root.file, 0).ok().as_deref() == workspace.cwd.to_str()
                }
            })
            .ok_or(Stale)?;
        // Only in-scope ancestors may be read. External layers are refused
        // separately at runtime without opening them here.
        let mut remaining = 2 * LIMIT;
        for dir in std::iter::once(parent).chain(workspace.held.iter()) {
            if Instant::now() >= until {
                return Err(Stale);
            }
            let overlay = Source::read(&dir.file, ".mcp.json")?;
            let muse = optional_dir(&dir.file, ".muse")?
                .map(DirectoryLease::from_file)
                .transpose()?;
            let config = if let Some(muse) = &muse {
                check_parent(&dir.facts, &muse.facts)?;
                Source::read(&muse.file, SETTINGS)?
            } else {
                None
            };
            layers.stamps.push((
                muse.as_ref().map(|d| d.facts.identity),
                overlay.as_ref().map(|s| s.stamp),
                config.as_ref().map(|s| s.stamp),
            ));
            if let Some(muse) = muse {
                layers._dirs.push(muse);
            }
            for (input, canonical) in [(overlay, true), (config, false)] {
                let Some(input) = input else { continue };
                remaining = remaining
                    .checked_sub(input.bytes.len())
                    .ok_or(Unsupported)?;
                let bytes = input
                    .bytes
                    .strip_prefix(&[239, 187, 191])
                    .unwrap_or(input.bytes.as_slice());
                let (key, servers) = settings(bytes)?;
                if canonical && key != "mcpServers" {
                    return Err(Unsupported);
                }
                layers
                    .names
                    .extend(servers.keys().map(|n| n.to_ascii_lowercase()));
                layers._files.push(input);
            }
        }
        Ok(layers)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct SourceStamp {
    dirs: Vec<Identity>,
    settings: Option<FileStamp>,
    backup: Option<FileStamp>,
    reviews: Option<FileStamp>,
    overlays: Vec<(Option<Identity>, Option<FileStamp>, Option<FileStamp>)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    ProfileServers,
    PluginDecisions,
    ProjectInstructions,
    ProjectMcp,
}
struct Snapshot {
    scope: Scope,
    dirs: Vec<DirectoryLease>,
    settings: Option<Source>,
    backup: Option<Source>,
    reviews: Option<Source>,
    layers: Layers,
}
// A CLI inspection pins only user settings. It may poll current() while
// holding a separate controller lease, so this guard never opens the DB.
pub(super) struct SettingsReview {
    dirs: Vec<DirectoryLease>,
    source: Option<Source>,
    owner: Arc<()>,
}
impl SettingsReview {
    fn read(owner: &SavedCustomize, until: Instant) -> Result<Self> {
        if owner.uncertain || owner.roots.work_controller.is_some() || Instant::now() >= until {
            return Err(Stale);
        }
        owner.roots.revalidate()?;
        let mut dirs: Vec<DirectoryLease> = Vec::new();
        let root = &owner.roots.handles.directories[3];
        for name in [".config", "muse"] {
            let parent = dirs.last().unwrap_or(root);
            let Some(file) = optional_dir(&parent.file, name)? else {
                break;
            };
            let dir = DirectoryLease::from_file(file)?;
            check_parent(&parent.facts, &dir.facts)?;
            dirs.push(dir);
        }
        let source = if let Some(muse) = dirs.get(1) {
            Source::read(&muse.file, SETTINGS)?
        } else {
            None
        };
        Ok(Self { dirs, source, owner: owner.skill_owner.clone() })
    }
    pub(super) fn capture(owner: &SavedCustomize, until: Instant) -> Result<Self> {
        let bound = Self::read(owner, until)?;
        settings(bound.settings())?;
        bound.current(owner, until)?;
        Ok(bound)
    }
    pub(super) fn current(&self, owner: &SavedCustomize, until: Instant) -> Result<()> {
        if !Arc::ptr_eq(&self.owner, &owner.skill_owner)
            || owner.uncertain
            || owner.roots.work_controller.is_some()
            || Instant::now() >= until
        {
            return Err(Stale);
        }
        owner.roots.revalidate()?;
        let mut parent = &owner.roots.handles.directories[3];
        for dir in &self.dirs {
            dir.revalidate()?;
            check_parent(&parent.facts, &dir.facts)?;
            parent = dir;
        }
        // Existing files deny writes and deletion. Missing components must
        // stay absent, including an initially absent .config directory.
        if let Some(source) = &self.source {
            check_regular(&source._held, source.stamp.0)?;
        } else if let Some(name) = [".config", "muse"].get(self.dirs.len()) {
            if optional_dir(&parent.file, name)?.is_some() {
                return Err(Stale);
            }
        } else if Source::read(&parent.file, SETTINGS)?.is_some() {
            return Err(Stale);
        }
        if Instant::now() >= until { return Err(Stale); }
        Ok(())
    }
    pub(super) fn settings_source(&self) -> Option<&[u8]> {
        self.source.as_ref().map(|s| s.bytes.as_slice())
    }
    pub(super) fn settings(&self) -> &[u8] {
        self.source.as_ref().map_or(EMPTY_SETTINGS, |s| s.bytes.as_slice())
    }
}

impl Snapshot {
    fn read(owner: &SavedCustomize, until: Instant) -> Result<Self> {
        Self::read_for(owner, until, Scope::ProfileServers)
    }
    fn read_for(owner: &SavedCustomize, until: Instant, scope: Scope) -> Result<Self> {
        let SettingsReview { dirs, source: settings, .. } = SettingsReview::read(owner, until)?;
        // A plugin revocation never touches the profile-server backup or
        // relies on any workspace MCP declaration.
        let backup = if let Some(muse) = dirs.get(1).filter(|_| scope == Scope::ProfileServers) {
            Source::read(&muse.file, BACKUP)?
        } else {
            None
        };
        let reviews = Source::read(&owner.roots.handles.directories[0].file, REVIEW)?;
        let layers = match scope {
            Scope::ProfileServers => Layers::inspect(owner, until)?,
            Scope::PluginDecisions | Scope::ProjectInstructions | Scope::ProjectMcp => Layers::default(),
        };
        owner.roots.revalidate()?;
        if Instant::now() >= until {
            return Err(Stale);
        }
        Ok(Self {
            scope,
            dirs,
            settings,
            backup,
            reviews,
            layers,
        })
    }
    fn stamp(&self) -> SourceStamp {
        SourceStamp {
            dirs: self.dirs.iter().map(|d| d.facts.identity).collect(),
            settings: self.settings.as_ref().map(|s| s.stamp),
            backup: self.backup.as_ref().map(|s| s.stamp),
            reviews: self.reviews.as_ref().map(|s| s.stamp),
            overlays: self.layers.stamps.clone(),
        }
    }
    fn settings(&self) -> &[u8] {
        self.settings
            .as_ref()
            .map_or(EMPTY_SETTINGS, |s| s.bytes.as_slice())
    }
    fn reviews(&self) -> &[u8] {
        self.reviews
            .as_ref()
            .map_or(EMPTY_REVIEWS, |s| s.bytes.as_slice())
    }
    fn catalog(&self, owner: &SavedCustomize, selection: &Selection) -> Result<ServerReview> {
        let (_, entries) = settings(self.settings())?;
        let grants = approvals(self.reviews())?;
        let mut names = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        for name in entries.keys() {
            if !names.insert(name.to_ascii_lowercase()) {
                aliases.insert(name.to_ascii_lowercase());
            }
        }
        let mut rows = Vec::new();
        let mut withheld = 0;
        for (name, raw) in &entries {
            if !safe_name(name) || !raw.get().starts_with('{') {
                withheld += 1;
                continue;
            }
            let entry: Value = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
            let parsed = parse_entry(name, &entry).ok();
            let required = parsed.as_ref().is_some_and(|(_, r)| *r);
            let details = parsed.map(|(draft, _)| draft);
            let (transport, address) = match &details {
                Some(ServerDraft::Https { url, .. }) => (
                    "streamable-http",
                    Some(https(url)?.origin().ascii_serialization()),
                ),
                Some(ServerDraft::Stdio { command, .. }) => (
                    "stdio",
                    command.rsplit(['\\', '/']).next().map(str::to_owned),
                ),
                None => ("unknown", None),
            };
            let supported = details.is_some();
            let options = if supported { server_options(&entry)? } else { Vec::new() };
            let options_json = if supported {
                let mut safe = json!({});
                for &key in REVIEW_OPTIONS {
                    if let Some(value) = entry.get(key) { safe[key] = value.clone(); }
                }
                Some(serde_json::to_string(&safe).map_err(|_| Unsupported)?)
            } else { None };
            let revision = if supported {
                digest(&entry)?
            } else {
                format!("{:x}", Sha256::digest(raw.get().as_bytes()))
            };
            let conflicted = reserved(name)
                || aliases.contains(&name.to_ascii_lowercase())
                || self.layers.names.contains(&name.to_ascii_lowercase());
            rows.push(ServerRow {
                name: name.to_owned(),
                transport,
                address,
                details,
                options,
                options_json,
                enabled: entry["enabled"] != false,
                required,
                approved: supported && grants.get(name) == Some(&revision),
                supported,
                conflicted,
                revision,
            });
        }
        let can_add = entries.len() < MAX_SERVERS;
        let project_root = owner.guidance.as_ref()
            .filter(|g| g.workspace.as_ref().is_some_and(|workspace| !workspace.held.is_empty()))
            .and_then(|g| project_key(g).ok())
            .filter(|path| {
                use crate::ordinary_profile::native::ordinary_exec_config::McpImage;
                McpImage::valid_cwd(path) && !sensitive(path) && !path.contains('@')
            })
            .map(str::to_owned);
        Ok(ServerReview {
            rows,
            withheld,
            can_add,
            project_root,
            owner: owner.skill_owner.clone(),
            selection: selection.clone(),
            source: self.stamp(),
            auth_expires: Instant::now() + std::time::Duration::from_secs(300),
        })
    }
    fn unchanged(
        &self,
        owner: &SavedCustomize,
        selection: &Selection,
        until: Instant,
    ) -> Result<()> {
        selection.current(owner, until)?;
        if Self::read_for(owner, until, self.scope)?.stamp() != self.stamp() {
            return Err(Stale);
        }
        Ok(())
    }
}

impl SavedCustomize {
    pub fn review_servers(&self, until: Instant) -> Result<ServerReview> {
        self.server_scope(until, |selection| {
            let sources = Snapshot::read(self, until)?;
            if self.guidance.is_some()
                && (sources.reviews.as_ref().map(|s| s.stamp.0) != self.slot_identity
                    || sources.reviews.as_ref().map(|s| s.stamp.1) != self.slot)
            {
                return Err(Stale);
            }
            let review = sources.catalog(self, selection)?;
            sources.unchanged(self, selection, until)?;
            Ok(review)
        })
    }
}

// Splice only a reviewed value or one member and its delimiting comma.
// Keep every other field byte-for-byte, including unknown numbers, ordering,
// escapes, project reviews, plugins and unrelated server registrations.
fn patch(
    bytes: &[u8],
    object: &str,
    key: &str,
    value: Option<&[u8]>,
) -> Result<Zeroizing<Vec<u8>>> {
    let object = object.trim();
    let entries = map(object)?;
    let offset = |s: &str| -> Result<usize> {
        let start = (s.as_ptr() as usize)
            .checked_sub(bytes.as_ptr() as usize)
            .ok_or(Unsupported)?;
        if start
            .checked_add(s.len())
            .is_none_or(|end| end > bytes.len())
        {
            return Err(Unsupported);
        }
        Ok(start)
    };
    let (start, end, insert) = if let Some(old) = entries.get(key) {
        let start = offset(old.get())?;
        let end = start + old.get().len();
        match value {
            Some(value) => (start, end, value.to_vec()),
            None => {
                let mut previous = None;
                for raw in entries.values() {
                    let after = offset(raw.get())? + raw.get().len();
                    if after <= start {
                        previous = Some(previous.unwrap_or(0usize).max(after));
                    }
                }
                if let Some(previous) = previous {
                    (previous, end, Vec::new())
                } else {
                    let mut stop = end;
                    if entries.len() > 1 {
                        while bytes.get(stop).is_some_and(u8::is_ascii_whitespace) {
                            stop += 1;
                        }
                        if bytes.get(stop) != Some(&b',') {
                            return Err(Unsupported);
                        }
                        stop += 1;
                    }
                    (offset(object)? + 1, stop, Vec::new())
                }
            }
        }
    } else {
        let Some(value) = value else {
            return Ok(Zeroizing::new(bytes.to_vec()));
        };
        let start = offset(object)?
            + object
                .strip_suffix('}')
                .ok_or(Unsupported)?
                .trim_end()
                .len();
        let mut insert = Vec::new();
        if !entries.is_empty() {
            insert.push(b',');
        }
        insert.extend(serde_json::to_vec(key).map_err(|_| Unsupported)?);
        insert.push(b':');
        insert.extend_from_slice(value);
        (start, start, insert)
    };
    if start > end || end > bytes.len() || start + insert.len() + bytes.len() - end > LIMIT {
        return Err(Unsupported);
    }
    let mut result = Zeroizing::new(bytes.to_vec());
    result.splice(start..end, insert);
    Ok(result)
}

struct Update {
    settings: Option<Zeroizing<Vec<u8>>>,
    reviews: Option<Zeroizing<Vec<u8>>>,
}
impl Snapshot {
    fn edit(&self, view: &ServerReview, action: ServerAction) -> Result<(Update, Option<String>)> {
        use ServerAction::*;
        let input = self.settings();
        let text = checked(input)?;
        let (key, servers) = settings(input)?;
        let top = map(text)?;
        let mut replacement = None;
        let name;
        let approve;
        let (action,custom) = match action {
            SaveWithOptions(draft,raw) => (Save(draft),Some(raw)),
            other => (other,None),
        };
        // A missing or no longer trusted folder must never prevent retiring
        // a server. Replacing the definition also retires it, preserving cwd.
        let check_folder = matches!(&action, Save(_) | Enable(_) | Approve(_) | UpdateOptions { .. });
        let mut expected_enabled = match &action {
            Save(_) | Enable(_) => Some(true),
            SaveWithOptions(..) => return Err(Unsupported),
            Disable(_) | ReplaceDefinition { .. } => Some(false),
            Approve(name) | UpdateOptions { name, .. } => Some(
                view.rows
                    .iter()
                    .find(|r| &r.name == name)
                    .ok_or(Stale)?
                    .enabled,
            ),
            Remove(_) => None,
        };
        match action {
            ReplaceDefinition { name: selected, revision, draft } => {
                name = selected;
                let row = view.rows.iter().find(|row| row.name == name).ok_or(Stale)?;
                if !row.supported || row.conflicted || row.revision != revision || draft.name() != name {
                    return Err(Stale);
                }
                let raw = servers.get(&name).ok_or(Stale)?.get();
                let original: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
                let (before, required) = parse_entry(&name, &original)?;
                if digest(&original)? != revision || row.details.as_ref() != Some(&before)
                    || draft.validated()? != draft || before.validated()? == draft {
                    return Err(Stale);
                }
                // Keep the original dialect, optional settings and unrelated
                // values byte-for-byte. Never migrate a name across transports.
                let mut next = patch(raw.as_bytes(), raw, "enabled", Some(b"false"))?;
                let mut set = |field: &str, value: Vec<u8>| -> Result<()> {
                    next = patch(&next, checked(&next)?, field, Some(&value))?;
                    Ok(())
                };
                match (&before, &draft) {
                    (ServerDraft::Https { .. }, ServerDraft::Https { url, .. }) => {
                        set("url", serde_json::to_vec(url).map_err(|_| Unsupported)?)?;
                    }
                    (ServerDraft::Stdio { command: old, args: prior, .. },
                     ServerDraft::Stdio { command, args, .. }) => {
                        if old != command {
                            set("command", serde_json::to_vec(command).map_err(|_| Unsupported)?)?;
                        }
                        if prior != args {
                            set("args", serde_json::to_vec(args).map_err(|_| Unsupported)?)?;
                        }
                    }
                    _ => return Err(Unsupported),
                }
                let entry: Value = serde_json::from_slice(&next).map_err(|_| Unsupported)?;
                let (saved, saved_required) = parse_entry(&name, &entry)?;
                if saved != draft || saved_required != required || entry["enabled"] != false
                    || server_options(&entry)? != row.options || digest(&entry)? == revision {
                    return Err(Unsupported);
                }
                replacement = Some(patch(input, top.get(key).ok_or(Stale)?.get(), &name, Some(&next))?);
                approve = false;
            }
            UpdateOptions { name: selected, revision, options, required } => {
                name = selected;
                let row = view.rows.iter().find(|r| r.name == name).ok_or(Stale)?;
                if !row.supported || row.conflicted || row.revision != revision {
                    return Err(Stale);
                }
                let raw = servers.get(&name).ok_or(Stale)?;
                let original: Value = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
                let (draft, prior_required) = parse_entry(&name, &original)?;
                if digest(&original)? != revision || Some(&draft) != row.details.as_ref() {
                    return Err(Stale);
                }
                // A working folder can change which files the executable
                // loads. Retire the old grant even for a return to defaults.
                let prior_folder = original.get("cwd").cloned();
                let mut entry = draft.replace_options(original, &options)?;
                let folder_changed = entry.get("cwd") != prior_folder.as_ref();
                if folder_changed {
                    entry["enabled"] = json!(false);
                    expected_enabled = Some(false);
                }
                if required != prior_required {
                    if entry.get("mode").is_some() || entry.get("required").is_none() && key == "mcp_servers" {
                        entry["mode"] = json!(if required { "required" } else { "optional" });
                    } else {
                        entry["required"] = json!(required);
                    }
                }
                let (after, observed_required) = parse_entry(&name, &entry)?;
                if after != draft || observed_required != required || digest(&entry)? == revision {
                    return Err(Unsupported);
                }
                let bytes = serde_json::to_vec(&entry).map_err(|_| Unsupported)?;
                replacement = Some(patch(input, top.get(key).ok_or(Stale)?.get(), &name, Some(&bytes))?);
                approve = !folder_changed;
            }
            Save(draft) => {
                let draft = draft.validated()?;
                name = draft.name().to_owned();
                if !view.can_add
                    || servers.keys().any(|n| n.eq_ignore_ascii_case(&name))
                    || self.layers.names.contains(&name.to_ascii_lowercase())
                {
                    return Err(Unsupported);
                }
                let entry = if let Some(raw)=custom.as_deref() {
                    draft.with_options(key=="mcpServers",raw)?
                } else { draft.entry(key=="mcpServers") };
                let bytes = serde_json::to_vec(&entry).map_err(|_| Unsupported)?;
                replacement = Some(if let Some(raw) = top.get(key) {
                    patch(input, raw.get(), &name, Some(&bytes))?
                } else {
                    let map = serde_json::to_vec(&json!({(name.clone()):entry}))
                        .map_err(|_| Unsupported)?;
                    patch(input, text, key, Some(&map))?
                });
                approve = true;
            }
            other => {
                let (selected, toggle, remove) = match other {
                    Enable(n) => (n, Some(true), false),
                    Disable(n) => (n, Some(false), false),
                    Remove(n) => (n, None, true),
                    Approve(n) => (n, None, false),
                    Save(_) | SaveWithOptions(..) | UpdateOptions { .. } | ReplaceDefinition { .. } => return Err(Unsupported),
                };
                name = selected;
                let row = view.rows.iter().find(|r| r.name == name).ok_or(Stale)?;
                let exact = row.supported && !row.conflicted;
                if !remove && toggle != Some(false) && !exact {
                    return Err(Unsupported);
                }
                let raw = servers.get(&name).ok_or(Stale)?;
                if remove {
                    replacement =
                        Some(patch(input, top.get(key).ok_or(Stale)?.get(), &name, None)?);
                } else if let Some(enable) = toggle {
                    if row.enabled == enable {
                        return Err(Stale);
                    }
                    let flag: &[u8] = if enable { b"true" } else { b"false" };
                    replacement = Some(patch(input, raw.get(), "enabled", Some(flag))?);
                } else if row.approved {
                    return Err(Stale);
                }
                // Never authorize unshown fields. Removing also retires any
                // orphan grant so external reinstalls cannot inherit consent.
                approve = !remove && exact && (toggle != Some(false) || row.approved);
            }
        }
        if !top.contains_key("schema_version") {
            if let Some(previous) = replacement.take() {
                replacement = Some(patch(
                    &previous,
                    checked(&previous)?,
                    "schema_version",
                    Some(b"1"),
                )?);
            }
        }
        let output = replacement.as_ref().map_or(input, |b| b.as_slice());
        let (after_key, after) = settings(output)?;
        if after_key != key
            || servers
                .iter()
                .any(|(n, v)| n != &name && after.get(n).map(|s| s.get()) != Some(v.get()))
        {
            return Err(Unsupported);
        }
        let observed_enabled = after
            .get(&name)
            .map(|value| -> Result<bool> {
                let fields = map(value.get())?;
                Ok(fields
                    .get("enabled")
                    .is_none_or(|flag| flag.get() != "false"))
            })
            .transpose()?;
        if observed_enabled != expected_enabled {
            return Err(Unsupported);
        }
        let mut folder = None;
        let grant = if approve || check_folder {
            let raw = after.get(&name).ok_or(Unsupported)?;
            let entry: Value = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
            parse_entry(&name, &entry)?;
            if check_folder {
                folder = view.checked_folder(&entry)?.map(str::to_owned);
            }
            if approve { Some(digest(&entry)?) } else { None }
        } else {
            None
        };
        let old = self.reviews();
        let grants = approvals(old)?;
        let reviews = if grants.get(&name) == grant.as_ref() {
            None
        } else {
            let top = map(checked(old)?)?;
            let value = grant
                .as_ref()
                .map(|s| serde_json::to_vec(s).map_err(|_| Unsupported))
                .transpose()?;
            let next = patch(
                old,
                top.get("mcp").ok_or(Unsupported)?.get(),
                &name,
                value.as_deref(),
            )?;
            let after = approvals(&next)?;
            if after.get(&name) != grant.as_ref()
                || grants
                    .iter()
                    .any(|(n, v)| n != &name && after.get(n) != Some(v))
            {
                return Err(Unsupported);
            }
            Some(next)
        };
        Ok((Update {
            settings: replacement,
            reviews,
        }, folder))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Backup,
    Settings,
    Reviews,
}
impl Slot {
    fn name(self) -> &'static str {
        match self {
            Self::Backup => BACKUP,
            Self::Settings => SETTINGS,
            Self::Reviews => REVIEW,
        }
    }
}

struct Stage {
    file: File,
    name: String,
    stamp: FileStamp,
}
impl Stage {
    fn create(parent: &File, bytes: &[u8]) -> Result<Self> {
        Self::create_inner(parent, bytes, |_| Ok(()), |file| mark_delete_on_close(file).is_ok())
    }
    fn create_inner(parent: &File, bytes: &[u8], after_write: impl FnOnce(&File) -> Result<()>, cleanup: impl FnOnce(&File) -> bool) -> Result<Self> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
        let name = format!(".server-settings-{:032x}.tmp", u128::from_be_bytes(nonce));
        let mut file = ordinary_appearance_store::open_fixed(parent, &name, true)?;
        let prepare = (|| -> Result<Identity> {
            let id = file_identity(&file)?;
            check_regular(&file, id)?;
            file.write_all(bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| Unsupported)?;
            after_write(&file)?;
            let saved = Zeroizing::new(bounded_bytes(&file, LIMIT)?);
            if saved.as_slice() != bytes {
                return Err(Stale);
            }
            Ok(id)
        })();
        match prepare {
            Ok(id) => Ok(Self {
                file,
                name,
                stamp: (id, Sha256::digest(bytes).into()),
            }),
            Err(e) => {
                // A partially written settings stage may contain private data.
                // If cleanup cannot be confirmed, surface uncertainty instead
                // of reporting only the earlier preparation error.
                Err(if cleanup(&file) { e } else { Unknown })
            }
        }
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        // Never delete a published postimage after an uncertain rename.
        if normalized_path(&self.file, 1)
            .is_ok_and(|path| path.rsplit('\\').next() == Some(self.name.as_str()))
        {
            let _ = mark_delete_on_close(&self.file);
        }
    }
}

impl Snapshot {
    fn ensure_directories(
        &mut self,
        owner: &SavedCustomize,
        selection: &Selection,
        until: Instant,
    ) -> Result<()> {
        while self.dirs.len() < 2 {
            self.unchanged(owner, selection, until)?;
            let name = [".config", "muse"][self.dirs.len()];
            let parent = self
                .dirs
                .last()
                .unwrap_or(&owner.roots.handles.directories[3]);
            let dir = DirectoryLease::from_file(open_render_directory(&parent.file, name, true)?)?;
            check_parent(&parent.facts, &dir.facts)?;
            self.dirs.push(dir);
        }
        self.unchanged(owner, selection, until)
    }
    fn parent<'a>(&'a self, owner: &'a SavedCustomize, slot: Slot) -> Result<&'a File> {
        if slot == Slot::Reviews {
            Ok(&owner.roots.handles.directories[0].file)
        } else {
            Ok(&self.dirs.get(1).ok_or(Stale)?.file)
        }
    }
    fn source(&mut self, slot: Slot) -> &mut Option<Source> {
        match slot {
            Slot::Settings => &mut self.settings,
            Slot::Backup => &mut self.backup,
            Slot::Reviews => &mut self.reviews,
        }
    }
    fn stage(
        &mut self,
        owner: &SavedCustomize,
        selection: &Selection,
        update: Update,
        until: Instant,
    ) -> Result<Vec<(Slot, Stage)>> {
        let mut stages = Vec::new();
        if let Some(settings) = update.settings.as_ref() {
            self.ensure_directories(owner, selection, until)?;
            let parent = self.parent(owner, Slot::Settings)?;
            if let Some(before) = self.settings.as_ref().filter(|_| self.scope == Scope::ProfileServers) {
                stages.push((Slot::Backup, Stage::create(parent, &before.bytes)?));
            }
            stages.push((Slot::Settings, Stage::create(parent, settings)?));
        }
        if let Some(reviews) = update.reviews.as_ref() {
            stages.push((
                Slot::Reviews,
                Stage::create(self.parent(owner, Slot::Reviews)?, reviews)?,
            ));
        }
        if stages.is_empty() {
            return Err(Stale);
        }
        // Retire a grant before publishing its replacement. Even an old,
        // nonmatching grant could match a previously used destination again.
        let retiring_server = match (&self.scope, update.reviews.as_ref()) {
            (Scope::ProfileServers, Some(next)) => approvals(next)?.len() < approvals(self.reviews())?.len(),
            _ => false,
        };
        if self.scope == Scope::PluginDecisions || retiring_server {
            stages.sort_by_key(|(slot, _)| *slot != Slot::Reviews);
        }
        Ok(stages)
    }
    fn apply(
        &mut self,
        owner: &SavedCustomize,
        selection: &Selection,
        update: Update,
        until: Instant,
        publishing: &mut bool,
        guard: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let stages = self.stage(owner, selection, update, until)?;
        // Each file is staged and verified before the first publication.
        // Keep all old no-write/no-delete handles until immediately before
        // the corresponding rename. Every subsequent failure fences the owner.
        for (slot, stage) in stages {
            guard()?;
            self.unchanged(owner, selection, until)?;
            check_regular(&stage.file, stage.stamp.0)?;
            let replace = self.source(slot).take().is_some();
            *publishing = true;
            let result = match slot {
                Slot::Reviews => {
                    ordinary_appearance_store::publish_extension_reviews(&stage.file, replace)
                }
                Slot::Settings | Slot::Backup => ordinary_appearance_store::publish_mcp_settings(
                    &stage.file,
                    replace,
                    slot == Slot::Backup,
                ),
            };
            result.map_err(|_| Unknown)?;
            let stamp = stage.stamp;
            drop(stage);
            let stored = Source::read(self.parent(owner, slot)?, slot.name())?.ok_or(Unknown)?;
            if stored.stamp != stamp {
                return Err(Unknown);
            }
            *self.source(slot) = Some(stored);
        }
        guard()?;
        self.unchanged(owner, selection, until)
    }
}

impl SavedCustomize {
    pub fn change_server(
        &mut self,
        view: ServerReview,
        action: ServerAction,
        until: Instant,
    ) -> Result<()> {
        if self.uncertain {
            return Err(Unknown);
        }
        if !Arc::ptr_eq(&view.owner, &self.skill_owner) || Instant::now() >= until {
            return Err(Stale);
        }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let result = self.server_scope(until, |selection| {
            if *selection != view.selection {
                return Err(Stale);
            }
            let mut snapshot = Snapshot::read(self, until)?;
            if snapshot.stamp() != view.source {
                return Err(Stale);
            }
            let actual = snapshot.catalog(self, selection)?;
            if actual.rows != view.rows
                || actual.withheld != view.withheld
                || actual.can_add != view.can_add
                || actual.project_root != view.project_root
            {
                return Err(Stale);
            }
            use crate::ordinary_profile::native::ordinary_exec_config::McpImage;
            let (changes, folder) = snapshot.edit(&actual, action)?;
            let directory = if let Some(path) = folder {
                let workspace = self.guidance.as_ref().and_then(|g| g.workspace.as_ref()).ok_or(Stale)?;
                Some((McpImage::hold_project_cwd(&path, workspace).map_err(|_| Unsupported)?, path))
            } else { None };
            snapshot.apply(self, selection, changes, until, &mut publishing, || {
                if let Some((held, path)) = &directory {
                    McpImage::verify_project_cwd(held, path)?;
                }
                Ok(())
            })?;
            Ok(snapshot.reviews.as_ref().map(|s| s.stamp))
        });
        self.finish_profile_change(result, publishing)?;
        self.configured_servers = configured_servers(&self.roots).ok();
        Ok(())
    }

    fn finish_profile_change(
        &mut self,
        result: Result<Option<FileStamp>>,
        publishing: bool,
    ) -> Result<()> {
        match result {
            Ok(reviews) => {
                self.slot_identity = reviews.map(|s| s.0);
                self.slot = reviews.map(|s| s.1);
                self.hooks_reviewed.store(false, Ordering::Release);
                Ok(())
            }
            Err(_) if publishing => {
                self.uncertain = true;
                self.hooks_reviewed.store(false, Ordering::Release);
                Err(Unknown)
            }
            Err(error) => Err(error),
        }
    }
}

mod plugins { include!("closed_customize_plugins.rs"); }
pub use plugins::{DiscoveryCatalog, DiscoveryRow, DiscoverySignIn, DiscoveryLogin, DiscoveryGrant};
mod project_model { include!("closed_project_mcp_model.rs"); }
mod project_display { include!("closed_project_mcp_display.rs"); }
mod project_review { include!("closed_project_mcp_review.rs"); }
pub use project_review::ProjectMcpReview;
pub(in crate::ordinary_profile::native) use project_review::ProjectMcp;
mod project_instructions { include!("closed_instruction_review.rs"); }
pub use project_instructions::ProjectInstructionReview;
pub use plugins::{PluginCapabilityAction, PluginCapabilityReview, PluginCapabilityRow};
pub use plugins::{PluginChange, PreparedPlugin};
pub(in crate::ordinary_profile::native) use plugins::{PluginInventory, SessionDecisions, configuration_digest};

// Match complete normalized public documentation endpoints as in the
// original curated catalog. Never derive OAuth eligibility from a title.
fn configured_auth_url(raw: &str, login: bool) -> Result<url::Url> {
    let address = https(raw)?;
    let Some(url::Host::Domain(host)) = address.host() else { return Err(Unsupported); };
    let host = host.to_ascii_lowercase();
    if !host.contains('.') || host.ends_with('.')
        || host.ends_with(".localhost") || host.ends_with(".local")
        || host.ends_with(".internal") || host.ends_with(".home.arpa")
        || address.port().is_some()
    {
        return Err(Unsupported);
    }
    if login && matches!(address.as_str(),
        "https://developers.openai.com/mcp" |
        "https://docs.mcp.cloudflare.com/mcp" |
        "https://learn.microsoft.com/api/mcp")
    {
        return Err(Unsupported);
    }
    Ok(address)
}

impl SavedCustomize {
    /// Consume the selected configured-server review for one fixed official
    /// CLI OAuth command. Keep the selection and settings sources held.
    /// CLI completion does not prove a live server or usable authorization.
    pub fn configured_mcp_auth(
        &mut self,
        view: ServerReview,
        name: &str,
        revision: &str,
        login: bool,
        image: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str,
        until: Instant,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        use crate::process::{configured_mcp_auth, ProcessError};
        if self.uncertain { return Err(Unknown); }
        let now = Instant::now();
        let until = until.min(now + std::time::Duration::from_secs(180));
        if !cfg!(feature = "standalone-image") || self.roots.work_controller.is_some()
            || !Arc::ptr_eq(&view.owner, &self.skill_owner) || !safe_name(name)
            || reserved(name) || now >= view.auth_expires || now >= until
            || !current() || !image.is_current_for(selection)
        {
            return Err(Stale);
        }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut dispatched = false;
        let result = self.server_scope(until, |selected| {
            if *selected != view.selection || !current() { return Err(Stale); }
            let source = Snapshot::read(self, until)?;
            if source.stamp() != view.source { return Err(Stale); }
            let actual = source.catalog(self, selected)?;
            if actual.rows != view.rows || actual.withheld != view.withheld
                || actual.can_add != view.can_add || actual.project_root != view.project_root
            {
                return Err(Stale);
            }
            let row = actual.rows.iter().find(|row| row.name == name && row.revision == revision)
                .ok_or(Stale)?;
            if !row.supported || !row.approved || row.conflicted
                || row.transport != "streamable-http"
            {
                return Err(Unsupported);
            }
            let Some(ServerDraft::Https { name: bound, url }) = row.details.as_ref() else {
                return Err(Unsupported);
            };
            if bound != name { return Err(Stale); }
            configured_auth_url(url, login)?;
            // Use the very same isolated CLI home as the held reviewed
            // settings. The account-independent environment carries no key.
            let environment = self.roots.unbilled_cli_environment()?;
            source.unchanged(self, selected, until)?;
            let live = || current() && Instant::now() < until
                && self.roots.revalidate().is_ok() && environment.revalidate().is_ok()
                && image.owns_selection(selection);
            let admission = || live() && Instant::now() < view.auth_expires
                && source.unchanged(self, selected, until).is_ok()
                && Instant::now() < view.auth_expires && live();
            if !admission() { return Err(Stale); }
            match configured_mcp_auth(image, selection, &environment, name, login, until, &live, &admission) {
                Ok(()) => dispatched = true,
                Err(ProcessError::Rejected) => return Err(Stale),
                Err(_) => {
                    dispatched = true;
                    return Err(Unknown);
                }
            }
            source.unchanged(self, selected, until)?;
            if !live() || image.check_committed_identity().is_err() { return Err(Unknown); }
            Ok(())
        });
        match result {
            Ok(()) => Ok(()),
            Err(_) if dispatched => {
                // An uncertain credential-store mutation is never replayed.
                self.uncertain = true;
                self.hooks_reviewed.store(false, Ordering::Release);
                Err(Unknown)
            }
            Err(error) => Err(error),
        }
    }
}
#[cfg(test)]
#[test]
fn server_stage_failed_preparation_removes_disposable_partial_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::temp_dir().join(format!("musebench-server-stage-{:032x}", u128::from_be_bytes(nonce)));
    std::fs::create_dir(&root).unwrap();
    let directory = std::fs::OpenOptions::new().read(true).custom_flags(0x0200_0000).open(&root).unwrap();
    let result = Stage::create_inner(&directory, b"synthetic settings", |_| Err(Unsupported), |file| mark_delete_on_close(file).is_ok());
    assert!(matches!(result, Err(Unsupported)));
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    drop(directory);
    std::fs::remove_dir(&root).unwrap();
}

#[cfg(test)]
#[test]
fn server_stage_cleanup_failure_reports_unknown_and_preserves_exact_fixture() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::temp_dir().join(format!("musebench-server-stage-{:032x}", u128::from_be_bytes(nonce)));
    std::fs::create_dir(&root).unwrap();
    let directory = std::fs::OpenOptions::new().read(true).custom_flags(0x0200_0000).open(&root).unwrap();
    let result = Stage::create_inner(&directory, b"synthetic settings", |_| Err(Unsupported), |_| false);
    assert!(matches!(result, Err(Unknown)));
    let files: Vec<_> = std::fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert_eq!(files.len(), 1);
    assert_eq!(std::fs::read(&files[0]).unwrap(), b"synthetic settings");
    std::fs::remove_file(&files[0]).unwrap();
    drop(directory);
    std::fs::remove_dir(&root).unwrap();
}