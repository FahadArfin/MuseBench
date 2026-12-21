//! Native settings DTOs and scope fences; existing services retain persistence.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsStatus {
    Completed,
    Denied,
    Stale,
    Unknown,
    Pending,
    #[default]
    Unavailable,
}
impl SettingsStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Completed => "Ready",
            Self::Denied => "Denied",
            Self::Stale => "Scope changed; refresh",
            Self::Unknown => "Outcome unknown; do not replay",
            Self::Pending => "Pending",
            Self::Unavailable => "Unavailable",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsSection {
    Appearance,
    Runtime,
    Tools,
    Integrations,
    Background,
    Diagnostics,
}
impl SettingsSection {
    pub const ALL: [Self; 6] = [
        Self::Appearance,
        Self::Runtime,
        Self::Tools,
        Self::Integrations,
        Self::Background,
        Self::Diagnostics,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Runtime => "runtime",
            Self::Tools => "tools",
            Self::Integrations => "integrations",
            Self::Background => "background",
            Self::Diagnostics => "diagnostics",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance and input",
            Self::Runtime => "Runtime and models",
            Self::Tools => "Tools, plugins, MCP and skills",
            Self::Integrations => "Account and connections",
            Self::Background => "Notifications and background",
            Self::Diagnostics => "Diagnostics and updates",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsContext {
    pub scope_id: String,
    pub generation: String,
    pub account_generation: u64,
    pub expected_revision: u64,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Appearance {
    pub status: SettingsStatus,
    pub preferences: Map<String, Value>,
    pub writable: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Runtime {
    pub status: SettingsStatus,
    pub connection: String,
    pub version: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
    pub is_default: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RequestedModel {
    pub model: String,
    pub effort: String,
    pub unavailable: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ObservedModel {
    pub model: String,
    pub id: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RunOptions {
    pub model: Option<String>,
    pub reasoning: Option<String>,
    pub approval: Option<String>,
    pub budget: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ModelOptions {
    pub status: SettingsStatus,
    pub models: Vec<ModelOption>,
    pub digest: String,
    pub requested: RequestedModel,
    pub observed: Option<ObservedModel>,
    pub options: RunOptions,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Skill {
    pub id: String,
    pub title: String,
    pub activation: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Plugin {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub valid: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Server {
    pub name: String,
    pub revision: String,
    pub transport: String,
    pub address: String,
    pub reviewable: bool,
    pub enabled: bool,
    pub reviewed: bool,
    pub oauth: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Tools {
    pub status: SettingsStatus,
    pub skills: Vec<Skill>,
    pub plugins: Vec<Plugin>,
    pub servers: Vec<Server>,
    pub plugin_revision: Option<String>,
    pub digest: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct CodingAccount {
    pub mode: String,
    pub status: String,
    pub has_api_key: bool,
    pub busy: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Integrations {
    pub status: SettingsStatus,
    pub coding: Option<CodingAccount>,
    pub personal_available: bool,
    pub secure_input_available: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Background {
    pub status: SettingsStatus,
    pub enabled: bool,
    pub tray_available: bool,
    pub notifications_available: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Diagnostics {
    pub status: SettingsStatus,
    pub version: String,
    pub connection: String,
    pub update: String,
    pub update_version: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsSnapshot {
    pub scope_id: String,
    pub generation: String,
    pub account_generation: u64,
    pub revision: u64,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub runtime: Runtime,
    #[serde(default)]
    pub model_options: ModelOptions,
    #[serde(default)]
    pub tools: Tools,
    #[serde(default)]
    pub integrations: Integrations,
    #[serde(default)]
    pub background: Background,
    #[serde(default)]
    pub diagnostics: Diagnostics,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServerAction {
    Enable,
    Disable,
    Remove,
    Review,
    Login,
    Logout,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginAction {
    Enable,
    Disable,
    Remove,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkillActivation {
    On,
    Off,
    UserOnly,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountRoute {
    Muse,
    Meta,
    Connections,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SettingsCommand {
    Preference {
        key: String,
        value: Value,
    },
    Model {
        id: String,
        catalog_digest: String,
    },
    ServerAction {
        name: String,
        action: ServerAction,
        revision: String,
        catalog_digest: String,
        reviewed: bool,
    },
    PluginAction {
        id: String,
        action: PluginAction,
        revision: Option<String>,
        catalog_digest: String,
        reviewed: bool,
    },
    SkillActivation {
        id: String,
        activation: SkillActivation,
        catalog_digest: String,
    },
    Background {
        enabled: bool,
    },
    Notifications {
        completion: bool,
        attention: bool,
        sound: bool,
    },
    AccountRoute {
        destination: AccountRoute,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SecureInputRequest {
    ApiKey { receipt_id: String },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SettingsRequest {
    Snapshot {
        section: SettingsSection,
    },
    Command {
        context: SettingsContext,
        input: SettingsCommand,
    },
    Secure {
        context: SettingsContext,
        input: SecureInputRequest,
    },
    Close {
        request_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsOutcome {
    pub status: SettingsStatus,
    #[serde(default)]
    pub revision: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsCloseReceipt {
    pub owner_id: String,
    pub persisted: bool,
    pub dirty: bool,
    pub busy: bool,
    pub confirmed: bool,
    pub unknown: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingsReply {
    Snapshot(Box<SettingsSnapshot>),
    Outcome(SettingsOutcome),
    Close(SettingsCloseReceipt),
}
fn bounded(x: &str) -> bool {
    !x.is_empty() && x.len() <= 256 && !x.chars().any(char::is_control)
}
fn consent_identity(server: &Server) -> bool {
    if server.address.is_empty() {
        return !server.reviewable;
    }
    if server.address.chars().any(char::is_control) {
        return false;
    }
    match server.transport.as_str() {
        "stdio" => server.address.len() <= 200 && !server.address.contains(['?', '#', '&']),
        "streamable_http" => {
            let Some(rest) = server.address.strip_prefix("https://") else {
                return false;
            };
            server.address.len() <= 2000
                && !server.address.contains(['?', '#'])
                && !rest.split('/').next().unwrap_or("").contains('@')
        }
        _ => false,
    }
}
fn preference(key: &str, value: &Value) -> bool {
    match key {
        "theme" => ["dark", "light", "system"].contains(&value.as_str().unwrap_or("")),
        "textSize" => ["small", "medium", "large"].contains(&value.as_str().unwrap_or("")),
        "font" => ["system", "mono"].contains(&value.as_str().unwrap_or("")),
        "transcriptWidth" => ["narrow", "wide"].contains(&value.as_str().unwrap_or("")),
        "defaultReasoning" => [
            "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
        ]
        .contains(&value.as_str().unwrap_or("")),
        "defaultApproval" => ["ask", "auto", "never"].contains(&value.as_str().unwrap_or("")),
        "reducedMotion" | "enterToSend" | "autoPreviewFiles" | "showPredictions"
        | "musePredictions" | "sidebarCollapsed" | "notifyCompletion" | "notifyAttention"
        | "notificationSound" => value.is_boolean(),
        _ => false,
    }
}
pub fn parse_command(value: Value) -> Result<SettingsCommand, &'static str> {
    let command: SettingsCommand =
        serde_json::from_value(value).map_err(|_| "Invalid settings command")?;
    if let SettingsCommand::Preference { key, value } = &command {
        if !preference(key, value) {
            return Err("Invalid preference");
        }
    }
    Ok(command)
}
pub struct SettingsModel {
    pub snapshot: SettingsSnapshot,
    pub unknown: bool,
}
impl SettingsModel {
    pub fn new(generation: &str, scope: &str, account: u64) -> Self {
        Self {
            snapshot: SettingsSnapshot {
                generation: generation.into(),
                scope_id: scope.into(),
                account_generation: account,
                ..Default::default()
            },
            unknown: false,
        }
    }
    pub fn context(&self) -> SettingsContext {
        SettingsContext {
            scope_id: self.snapshot.scope_id.clone(),
            generation: self.snapshot.generation.clone(),
            account_generation: self.snapshot.account_generation,
            expected_revision: self.snapshot.revision,
        }
    }
    pub fn accepts(&self, c: &SettingsContext) -> bool {
        !self.unknown && self.context() == *c
    }
    pub fn switch_scope(&mut self, scope: &str, account: u64) {
        let generation = self.snapshot.generation.clone();
        let unknown = self.unknown;
        *self = Self::new(&generation, scope, account);
        self.unknown = unknown;
    }
    pub fn apply(&mut self, next: SettingsSnapshot) -> bool {
        let old = &self.snapshot;
        if next.scope_id != old.scope_id
            || next.generation != old.generation
            || next.account_generation != old.account_generation
            || next.revision <= old.revision
            || !bounded(&next.scope_id)
            || !bounded(&next.generation)
            || next.model_options.models.len() > 200
            || next.tools.servers.len() > 200
            || next.tools.plugins.len() > 200
            || next.tools.skills.len() > 200
            || next
                .appearance
                .preferences
                .iter()
                .any(|(k, v)| !preference(k, v))
            || next
                .model_options
                .models
                .iter()
                .any(|row| !bounded(&row.id) || !bounded(&row.label) || row.efforts.len() > 8)
            || next
                .tools
                .servers
                .iter()
                .any(|r| !bounded(&r.name) || !bounded(&r.revision) || !consent_identity(r))
            || next
                .tools
                .plugins
                .iter()
                .any(|r| !bounded(&r.id) || !bounded(&r.title))
            || next
                .tools
                .skills
                .iter()
                .any(|r| !bounded(&r.id) || !bounded(&r.title))
        {
            return false;
        }
        self.snapshot = next;
        true
    }
    pub fn allows(&self, command: &SettingsCommand) -> bool {
        if self.unknown {
            return false;
        }
        let s = &self.snapshot;
        match command {
            SettingsCommand::Preference { key, value } => {
                s.appearance.status == SettingsStatus::Completed
                    && s.appearance.writable
                    && preference(key, value)
            }
            SettingsCommand::Model { id, catalog_digest } => {
                s.model_options.status == SettingsStatus::Completed
                    && *catalog_digest == s.model_options.digest
                    && s.model_options.models.iter().any(|r| {
                        r.id == *id
                            && r.efforts.iter().any(|effort| {
                                effort
                                    == s.model_options
                                        .options
                                        .reasoning
                                        .as_deref()
                                        .unwrap_or("high")
                            })
                    })
            }
            SettingsCommand::ServerAction {
                name,
                revision,
                catalog_digest,
                reviewed,
                ..
            } => {
                *reviewed
                    && s.tools.status == SettingsStatus::Completed
                    && *catalog_digest == s.tools.digest
                    && s.tools
                        .servers
                        .iter()
                        .any(|r| r.name == *name && r.revision == *revision && r.reviewable)
            }
            SettingsCommand::PluginAction {
                id,
                revision,
                catalog_digest,
                reviewed,
                ..
            } => {
                *reviewed
                    && s.tools.status == SettingsStatus::Completed
                    && *catalog_digest == s.tools.digest
                    && *revision == s.tools.plugin_revision
                    && s.tools.plugins.iter().any(|r| r.id == *id)
            }
            SettingsCommand::SkillActivation {
                id, catalog_digest, ..
            } => {
                s.tools.status == SettingsStatus::Completed
                    && *catalog_digest == s.tools.digest
                    && s.tools.skills.iter().any(|r| r.id == *id)
            }
            SettingsCommand::Background { .. } => {
                s.background.status == SettingsStatus::Completed && s.background.tray_available
            }
            SettingsCommand::Notifications { .. } => {
                s.background.notifications_available && s.appearance.writable
            }
            SettingsCommand::AccountRoute { .. } => s.integrations.personal_available,
        }
    }
}
