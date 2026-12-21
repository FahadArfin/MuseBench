//! Native settings controls. The shared HostHandle actor owns all I/O.
use crate::{
    continuation_shell::{NativeConstructor, NativeSurface, SurfaceClose},
    host_service::HostHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputState},
        Disableable,
    },
    *,
};
use musebench_core::settings::*;
use musebench_platform::background::OwnerReceipt;
use serde_json::json;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

/// These methods enqueue/poll only. Implementations must use the parent's sole
/// actor and SharedBudget; never execute a source service on the GPUI thread.
pub trait SettingsTransport {
    /// Revoke retained native mutation tokens before adopting new authority.
    fn observe_scope(&self, _context: &SettingsContext) -> Result<(), SettingsStatus> {
        Ok(())
    }
    fn submit(&self, request: SettingsRequest) -> Result<u64, SettingsStatus>;
    fn poll(&self, ticket: u64) -> Option<Result<SettingsReply, SettingsStatus>>;
    /// Host owns protected native entry and receipt consumption. No plaintext DTO.
    fn begin_secure_input(&self, _context: SettingsContext) -> Result<u64, SettingsStatus> {
        Err(SettingsStatus::Unavailable)
    }
}
#[derive(Clone)]
pub struct SettingsBinding {
    pub scope: Rc<dyn Fn() -> SettingsContext>,
    pub transport: Rc<dyn SettingsTransport>,
}
#[derive(Clone)]
enum Purpose {
    Read,
    Mutation(Option<(String, serde_json::Value)>),
    Close(String),
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AppearanceApplication {
    pub context: SettingsContext,
    pub acknowledged_revision: u64,
    pub refreshed_revision: u64,
    pub preferences: serde_json::Map<String, serde_json::Value>,
}
struct AppearanceAck {
    context: SettingsContext,
    revision: u64,
    key: String,
    value: serde_json::Value,
}
struct Pending {
    ticket: u64,
    context: SettingsContext,
    purpose: Purpose,
    started: Instant,
}
pub struct SettingsPanel {
    pub model: SettingsModel,
    binding: Option<SettingsBinding>,
    section: SettingsSection,
    pending: Option<Pending>,
    status: SettingsStatus,
    closing: Option<String>,
    close_receipt: Option<OwnerReceipt>,
    review: Option<SettingsCommand>,
    search: Entity<InputState>,
    needs_refresh: bool,
    visible: bool,
    appearance_ack: Option<AppearanceAck>,
    appearance_application: Option<AppearanceApplication>,
}
impl SettingsPanel {
    pub fn new(
        binding: Option<SettingsBinding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let context = binding
            .as_ref()
            .map(|b| (b.scope)())
            .unwrap_or(SettingsContext {
                scope_id: "unavailable".into(),
                generation: "unavailable".into(),
                account_generation: 0,
                expected_revision: 0,
            });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter tools and models"));
        let mut panel = Self {
            model: SettingsModel::new(
                &context.generation,
                &context.scope_id,
                context.account_generation,
            ),
            binding,
            section: SettingsSection::Appearance,
            pending: None,
            status: SettingsStatus::Unavailable,
            closing: None,
            close_receipt: None,
            review: None,
            search,
            needs_refresh: true,
            visible: true,
            appearance_ack: None,
            appearance_application: None,
        };
        panel.refresh();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            if this
                .update_in(cx, |this, _, cx| {
                    this.poll();
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        panel
    }
    fn queue(&mut self, request: SettingsRequest, purpose: Purpose) {
        if self.pending.is_some() || self.model.unknown {
            return;
        }
        let Some(binding) = &self.binding else {
            self.status = SettingsStatus::Unavailable;
            return;
        };
        match binding.transport.submit(request) {
            Ok(ticket) => {
                self.pending = Some(Pending {
                    ticket,
                    context: self.model.context(),
                    purpose,
                    started: Instant::now(),
                });
                self.status = SettingsStatus::Pending;
            }
            Err(status) => {
                if matches!(
                    status,
                    SettingsStatus::Unknown | SettingsStatus::Completed | SettingsStatus::Pending
                ) {
                    self.model.unknown = true;
                    self.status = SettingsStatus::Unknown;
                } else {
                    self.status = status;
                }
            }
        }
    }
    fn refresh(&mut self) {
        self.needs_refresh = true;
        if self.closing.is_none() && self.visible && !self.model.unknown {
            self.queue(
                SettingsRequest::Snapshot {
                    section: self.section,
                },
                Purpose::Read,
            );
            if self
                .pending
                .as_ref()
                .is_some_and(|p| matches!(p.purpose, Purpose::Read))
            {
                self.needs_refresh = false;
            }
        }
    }
    pub(crate) fn command(&mut self, input: SettingsCommand) {
        self.observe_scope();
        if self.closing.is_some() || !self.visible || !self.model.allows(&input) {
            self.status = SettingsStatus::Denied;
            return;
        }
        let appearance = match &input {
            SettingsCommand::Preference { key, value }
                if matches!(
                    key.as_str(),
                    "theme" | "font" | "textSize" | "reducedMotion"
                ) =>
            {
                Some((key.clone(), value.clone()))
            }
            _ => None,
        };
        self.queue(
            SettingsRequest::Command {
                context: self.model.context(),
                input,
            },
            Purpose::Mutation(appearance),
        );
    }
    pub(crate) fn observe_scope(&mut self) {
        if let Some(binding) = &self.binding {
            let scope = (binding.scope)();
            let mut authoritative = scope.clone();
            authoritative.expected_revision = self.model.snapshot.revision;
            if binding.transport.observe_scope(&authoritative).is_err() {
                self.model.unknown = true;
                self.status = SettingsStatus::Unknown;
                return;
            }
            if scope.generation != self.model.snapshot.generation {
                self.model.unknown = true;
                self.status = SettingsStatus::Unknown;
                self.appearance_ack = None;
                self.appearance_application = None;
                self.review = None;
            } else if scope.scope_id != self.model.snapshot.scope_id
                || scope.account_generation != self.model.snapshot.account_generation
            {
                self.model
                    .switch_scope(&scope.scope_id, scope.account_generation);
                self.review = None;
                self.appearance_ack = None;
                self.appearance_application = None;
                self.needs_refresh = true;
            }
        }
    }
    pub(crate) fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }
    pub(crate) fn take_appearance_application(&mut self) -> Option<AppearanceApplication> {
        self.observe_scope();
        if self.closing.is_some() || self.model.unknown {
            self.appearance_application = None;
        }
        self.appearance_application.take()
    }
    pub(crate) fn observation(&self) -> serde_json::Value {
        json!({"scopeId":self.model.snapshot.scope_id,"generation":self.model.snapshot.generation,"accountGeneration":self.model.snapshot.account_generation,"revision":self.model.snapshot.revision,"unknown":self.model.unknown,"pending":self.pending.is_some(),"closing":self.closing,"status":self.status})
    }
    pub(crate) fn poll(&mut self) {
        self.observe_scope();
        if self.pending.is_none() && self.needs_refresh {
            self.refresh();
        }
        let Some(pending) = &self.pending else {
            return;
        };
        let Some(binding) = &self.binding else {
            return;
        };
        let Some(result) = binding.transport.poll(pending.ticket) else {
            if pending.started.elapsed() > Duration::from_secs(8) {
                self.status = SettingsStatus::Unknown;
                if !matches!(pending.purpose, Purpose::Read) {
                    self.model.unknown = true;
                }
            }
            return;
        };
        let pending = self.pending.take().unwrap();
        let mut refresh = false;
        match (&pending.purpose, result) {
            (Purpose::Read, Ok(SettingsReply::Snapshot(snapshot))) => {
                let next = SettingsContext {
                    scope_id: snapshot.scope_id.clone(),
                    generation: snapshot.generation.clone(),
                    account_generation: snapshot.account_generation,
                    expected_revision: snapshot.revision,
                };
                if next.scope_id == self.model.snapshot.scope_id
                    && next.generation == self.model.snapshot.generation
                    && next.account_generation == self.model.snapshot.account_generation
                    && next.expected_revision >= self.model.snapshot.revision
                    && binding.transport.observe_scope(&next).is_err()
                {
                    self.model.unknown = true;
                    self.status = SettingsStatus::Unknown;
                    return;
                }
                self.status = if self.model.apply(*snapshot) {
                    // A response for the now-current scope satisfies its
                    // deferred reload; do not queue a redundant second read.
                    self.needs_refresh = false;
                    if let Some(ack) = self.appearance_ack.take() {
                        let s = &self.model.snapshot;
                        if s.generation == ack.context.generation
                            && s.scope_id == ack.context.scope_id
                            && s.account_generation == ack.context.account_generation
                            && s.revision > ack.revision
                            && s.appearance.status == SettingsStatus::Completed
                            && s.appearance.preferences.get(&ack.key) == Some(&ack.value)
                        {
                            self.appearance_application = Some(AppearanceApplication {
                                context: self.model.context(),
                                acknowledged_revision: ack.revision,
                                refreshed_revision: s.revision,
                                preferences: s.appearance.preferences.clone(),
                            });
                        }
                    }
                    SettingsStatus::Completed
                } else {
                    SettingsStatus::Stale
                };
            }
            (Purpose::Read, Ok(SettingsReply::Outcome(receipt))) => self.status = receipt.status,
            (Purpose::Mutation(appearance), Ok(SettingsReply::Outcome(receipt))) => {
                if receipt.status == SettingsStatus::Completed
                    && receipt
                        .revision
                        .is_some_and(|r| r > pending.context.expected_revision)
                {
                    if self.model.accepts(&pending.context) {
                        let mut next = pending.context.clone();
                        next.expected_revision = receipt.revision.unwrap();
                        if binding.transport.observe_scope(&next).is_err() {
                            self.model.unknown = true;
                            self.status = SettingsStatus::Unknown;
                            return;
                        }
                        if let Some((key, value)) = appearance {
                            self.appearance_ack = Some(AppearanceAck {
                                context: pending.context.clone(),
                                revision: receipt.revision.unwrap(),
                                key: key.clone(),
                                value: value.clone(),
                            });
                        }
                        self.model.snapshot.revision = receipt.revision.unwrap();
                        refresh = true;
                        self.status = SettingsStatus::Completed;
                    } else {
                        self.status = SettingsStatus::Stale;
                    }
                } else if matches!(
                    receipt.status,
                    SettingsStatus::Denied | SettingsStatus::Unavailable | SettingsStatus::Stale
                ) {
                    self.status = receipt.status;
                } else {
                    self.model.unknown = true;
                    self.status = SettingsStatus::Unknown;
                }
            }
            (Purpose::Close(request_id), Ok(SettingsReply::Close(receipt)))
                if self.closing.as_ref() == Some(request_id) && receipt.owner_id == "settings" =>
            {
                self.model.unknown |= receipt.unknown;
                self.close_receipt = Some(OwnerReceipt {
                    owner_id: receipt.owner_id,
                    persisted: receipt.persisted,
                    dirty: receipt.dirty,
                    busy: receipt.busy,
                    confirmed: receipt.confirmed,
                    unknown: receipt.unknown,
                });
            }
            (Purpose::Read, Err(status)) => self.status = status,
            _ => {
                self.model.unknown = true;
                self.status = SettingsStatus::Unknown;
            }
        }
        if self.closing.is_some() {
            self.request_close();
        } else if refresh || self.needs_refresh {
            self.review = None;
            self.refresh();
        }
    }
    fn request_close(&mut self) {
        if self.pending.is_some() || self.close_receipt.is_some() || self.model.unknown {
            return;
        }
        if self.binding.is_none() {
            self.close_receipt = Some(OwnerReceipt::confirmed("settings"));
            return;
        }
        let request_id = self.closing.clone().unwrap();
        self.queue(
            SettingsRequest::Close {
                request_id: request_id.clone(),
            },
            Purpose::Close(request_id),
        );
    }
    pub fn close(&mut self, action: SurfaceClose) -> Option<OwnerReceipt> {
        let request_id = match action {
            SurfaceClose::Begin { request_id } | SurfaceClose::Poll { request_id } => request_id,
        };
        if self.closing.as_ref().is_some_and(|id| id != &request_id) {
            return Some(OwnerReceipt::unknown("settings"));
        }
        self.closing = Some(request_id);
        self.review = None;
        self.appearance_ack = None;
        self.appearance_application = None;
        self.request_close();
        if self.model.unknown {
            Some(OwnerReceipt::unknown("settings"))
        } else {
            self.close_receipt.clone()
        }
    }
    fn button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        input: SettingsCommand,
        cx: &mut Context<Self>,
    ) -> Button {
        let id = id.into();
        Button::new(id.clone())
            .accessibility_id(id)
            .label(label)
            .disabled(
                self.pending.is_some() || self.closing.is_some() || !self.model.allows(&input),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.command(input.clone());
                cx.notify();
            }))
    }
    fn review_button(
        &self,
        id: String,
        label: String,
        input: SettingsCommand,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(id.clone()))
            .accessibility_id(SharedString::from(id))
            .label(label)
            .disabled(
                self.pending.is_some() || self.closing.is_some() || !self.model.allows(&input),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.review = Some(input.clone());
                cx.notify();
            }))
    }
    fn preference(&self, key: &str) -> serde_json::Value {
        self.model
            .snapshot
            .appearance
            .preferences
            .get(key)
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    }
}
impl Render for SettingsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.pending.is_some() || self.closing.is_some() || self.model.unknown;
        let mut nav = div().flex().flex_wrap().gap_2();
        for section in SettingsSection::ALL {
            let id = format!("settings.section.{}", section.id());
            nav = nav.child(
                Button::new(SharedString::from(id.clone()))
                    .accessibility_id(SharedString::from(id))
                    .label(section.label())
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = section;
                        this.review = None;
                        this.refresh();
                        cx.notify();
                    })),
            );
        }
        let mut body = div().flex().flex_col().gap_2().child(self.section.label());
        let filter = self.search.read(cx).value().to_lowercase();
        match self.section {
            SettingsSection::Appearance => {
                body = body.child(format!(
                    "Appearance: {}",
                    self.model.snapshot.appearance.status.label()
                ));
                for (key, label, values) in [
                    ("theme", "Theme", vec!["system", "light", "dark"]),
                    ("font", "Response font", vec!["system", "mono"]),
                    (
                        "textSize",
                        "Transcript text size",
                        vec!["small", "medium", "large"],
                    ),
                    (
                        "transcriptWidth",
                        "Transcript width",
                        vec!["narrow", "wide"],
                    ),
                    (
                        "defaultReasoning",
                        "Default reasoning",
                        vec![
                            "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
                        ],
                    ),
                    (
                        "defaultApproval",
                        "Default approval",
                        vec!["ask", "auto", "never"],
                    ),
                ] {
                    let current = self.preference(key);
                    let mut row = div().flex().flex_wrap().gap_2().child(label);
                    for value in values {
                        let shown = format!(
                            "{}{}",
                            value,
                            if current == json!(value) {
                                " (selected)"
                            } else {
                                ""
                            }
                        );
                        row = row.child(self.button(
                            format!("settings.{key}.{value}"),
                            shown,
                            SettingsCommand::Preference {
                                key: key.into(),
                                value: json!(value),
                            },
                            cx,
                        ));
                    }
                    body = body.child(row);
                }
                for (key, label) in [
                    ("reducedMotion", "Reduce motion"),
                    ("enterToSend", "Enter to send"),
                    ("autoPreviewFiles", "Preview generated files"),
                    ("showPredictions", "Show predictions"),
                    ("musePredictions", "Predict with Muse"),
                ] {
                    let value = self.preference(key).as_bool().unwrap_or(false);
                    body = body.child(self.button(
                        format!("settings.{key}"),
                        format!("{label}: {}", if value { "On" } else { "Off" }),
                        SettingsCommand::Preference {
                            key: key.into(),
                            value: json!(!value),
                        },
                        cx,
                    ));
                }
            }
            SettingsSection::Runtime => {
                let state = &self.model.snapshot;
                body = body
                    .child(format!(
                        "Connection: {} · {}",
                        state.runtime.connection, state.runtime.version
                    ))
                    .child(format!(
                        "Next request: {} · {} effort",
                        state.model_options.requested.model, state.model_options.requested.effort
                    ))
                    .child(format!(
                        "Reported model: {}",
                        state
                            .model_options
                            .observed
                            .as_ref()
                            .map(|m| m.model.as_str())
                            .unwrap_or("Not confirmed")
                    ));
                for row in state
                    .model_options
                    .models
                    .clone()
                    .into_iter()
                    .filter(|row| {
                        row.label.to_lowercase().contains(&filter)
                            || row.id.to_lowercase().contains(&filter)
                    })
                {
                    body = body.child(self.button(
                        format!("settings.model.{}", row.id),
                        row.label,
                        SettingsCommand::Model {
                            id: row.id,
                            catalog_digest: state.model_options.digest.clone(),
                        },
                        cx,
                    ));
                }
                if state.model_options.models.is_empty() {
                    body=body.child("Model catalog unavailable. Connect the official CLI to read its model options.");
                }
            }
            SettingsSection::Tools => {
                let tools = &self.model.snapshot.tools;
                body = body.child(format!("Catalog: {}", tools.status.label()));
                for row in tools
                    .skills
                    .clone()
                    .into_iter()
                    .filter(|r| r.title.to_lowercase().contains(&filter))
                {
                    body = body.child(self.button(
                        format!("settings.skill.{}", row.id),
                        format!("{} · {}", row.title, row.activation),
                        SettingsCommand::SkillActivation {
                            id: row.id,
                            activation: if row.activation == "on" {
                                SkillActivation::Off
                            } else {
                                SkillActivation::On
                            },
                            catalog_digest: tools.digest.clone(),
                        },
                        cx,
                    ));
                }
                for row in tools
                    .plugins
                    .clone()
                    .into_iter()
                    .filter(|r| r.title.to_lowercase().contains(&filter))
                {
                    body = body.child(self.review_button(
                        format!("settings.plugin.{}", row.id),
                        format!(
                            "Review {} · {}",
                            row.title,
                            if row.enabled { "Enabled" } else { "Disabled" }
                        ),
                        SettingsCommand::PluginAction {
                            id: row.id,
                            action: if row.enabled {
                                PluginAction::Disable
                            } else {
                                PluginAction::Enable
                            },
                            revision: tools.plugin_revision.clone(),
                            catalog_digest: tools.digest.clone(),
                            reviewed: true,
                        },
                        cx,
                    ));
                }
                for row in tools
                    .servers
                    .clone()
                    .into_iter()
                    .filter(|r| r.name.to_lowercase().contains(&filter))
                {
                    body = body.child(self.review_button(
                        format!("settings.server.{}", row.name),
                        format!(
                            "Review {} · {}",
                            row.name,
                            if row.enabled { "Enabled" } else { "Disabled" }
                        ),
                        SettingsCommand::ServerAction {
                            name: row.name,
                            action: if row.enabled {
                                ServerAction::Disable
                            } else {
                                ServerAction::Enable
                            },
                            revision: row.revision,
                            catalog_digest: tools.digest.clone(),
                            reviewed: true,
                        },
                        cx,
                    ));
                }
                body=body.child("Install and OAuth setup: unavailable until their dedicated reviewed native workflows are connected.");
            }
            SettingsSection::Integrations => {
                let state = &self.model.snapshot.integrations;
                body=body.child(format!("Coding payer: {}",state.coding.as_ref().map(|r|r.mode.as_str()).unwrap_or("Unavailable"))).child("Muse/Meta browser accounts are separate from CLI sign-in and coding billing.");
                for (destination, label, id) in [
                    (AccountRoute::Muse, "Open Muse account", "muse"),
                    (AccountRoute::Meta, "Open Meta settings and plan", "meta"),
                    (
                        AccountRoute::Connections,
                        "Open Meta connections",
                        "connections",
                    ),
                ] {
                    body = body.child(self.button(
                        format!("settings.account.{id}"),
                        label,
                        SettingsCommand::AccountRoute { destination },
                        cx,
                    ));
                }
                let enabled = state.secure_input_available && !disabled;
                body = body
                    .child(
                        Button::new("settings.secure-key")
                            .accessibility_id("settings.secure-key")
                            .label("Add API key in protected native entry")
                            .disabled(!enabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let context = this.model.context();
                                if let Some(binding) = &this.binding {
                                    match binding.transport.begin_secure_input(context.clone()) {
                                        Ok(ticket) => {
                                            this.pending = Some(Pending {
                                                ticket,
                                                context,
                                                purpose: Purpose::Mutation(None),
                                                started: Instant::now(),
                                            });
                                            this.status = SettingsStatus::Pending;
                                        }
                                        Err(status) => {
                                            if matches!(
                                                status,
                                                SettingsStatus::Unknown
                                                    | SettingsStatus::Completed
                                                    | SettingsStatus::Pending
                                            ) {
                                                this.model.unknown = true;
                                                this.status = SettingsStatus::Unknown;
                                            } else {
                                                this.status = status;
                                            }
                                        }
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        "Keys are never entered into the settings filter or echoed in a snapshot.",
                    );
            }
            SettingsSection::Background => {
                let state = &self.model.snapshot.background;
                body = body
                    .child(format!("Background service: {}", state.status.label()))
                    .child(self.button(
                        "settings.background",
                        format!(
                            "Keep running when the window closes: {}",
                            if state.enabled { "On" } else { "Off" }
                        ),
                        SettingsCommand::Background {
                            enabled: !state.enabled,
                        },
                        cx,
                    ));
                for (key, label) in [
                    ("notifyCompletion", "Notify when Code completes"),
                    ("notifyAttention", "Notify when Code needs attention"),
                    ("notificationSound", "Notification sound"),
                ] {
                    let value = self.preference(key).as_bool().unwrap_or(false);
                    body = body.child(self.button(
                        format!("settings.{key}"),
                        format!("{label}: {}", if value { "On" } else { "Off" }),
                        SettingsCommand::Notifications {
                            completion: if key == "notifyCompletion" {
                                !value
                            } else {
                                self.preference("notifyCompletion")
                                    .as_bool()
                                    .unwrap_or(false)
                            },
                            attention: if key == "notifyAttention" {
                                !value
                            } else {
                                self.preference("notifyAttention")
                                    .as_bool()
                                    .unwrap_or(false)
                            },
                            sound: if key == "notificationSound" {
                                !value
                            } else {
                                self.preference("notificationSound")
                                    .as_bool()
                                    .unwrap_or(false)
                            },
                        },
                        cx,
                    ));
                }
            }
            SettingsSection::Diagnostics => {
                let d = &self.model.snapshot.diagnostics;
                body = body
                    .child(format!("Diagnostics: {}", d.status.label()))
                    .child(format!(
                        "Version: {} · Connection: {}",
                        d.version, d.connection
                    ))
                    .child(format!("Update state: {} · {}", d.update, d.update_version))
                    .child("Update installation and restart require a separate user request.");
            }
        }
        if let Some(review) = self.review.clone() {
            let description = match &review {
                SettingsCommand::ServerAction {
                    name,
                    action,
                    revision,
                    ..
                } => {
                    let identity = self
                        .model
                        .snapshot
                        .tools
                        .servers
                        .iter()
                        .find(|server| server.name == *name && server.revision == *revision);
                    match identity {
                        Some(server) => format!(
                            "MCP server {name}: {action:?}. Transport: {}. Endpoint/executable: {}. Source revision: {revision}",
                            server.transport, server.address
                        ),
                        None => "Server identity changed. Refresh before reviewing access.".into(),
                    }
                }
                SettingsCommand::PluginAction {
                    id,
                    action,
                    revision,
                    ..
                } => format!(
                    "Plugin {id}: {action:?}. Source revision: {}",
                    revision.as_deref().unwrap_or("not reported")
                ),
                _ => "Review selected extension".into(),
            };
            body=body.child(div().id("settings.review").role(Role::Dialog).aria_label("Review extension access").flex().flex_col().gap_2().child(description).child("Local programs run as your Windows account. Remote services may receive data sent to their tools. Review this extension before approving its access.").child(self.button("settings.review.approve","I trust this extension and approve its access",review,cx)).child(Button::new("settings.review.cancel").accessibility_id("settings.review.cancel").label("Cancel review").on_click(cx.listener(|this,_,_,cx|{this.review=None;cx.notify();}))));
        }
        div()
            .id("settings.panel")
            .role(Role::Group)
            .aria_label("Settings")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(nav)
            .child(Input::new(&self.search).aria_label("Filter tools and models"))
            .child(
                div()
                    .id("settings.content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(div().child(self.status.label()))
            .child(
                Button::new("settings.refresh")
                    .accessibility_id("settings.refresh")
                    .label("Refresh this section")
                    .disabled(disabled || self.binding.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review = None;
                        this.refresh();
                        cx.notify();
                    })),
            )
    }
}
/// Compatible with the continuation shell; the host is borrowed, never launched.
#[allow(
    dead_code,
    reason = "Compatibility constructor retained; actual registered Settings destination uses settings_destination"
)]
pub fn native_constructor(binding: Option<SettingsBinding>) -> NativeConstructor {
    Rc::new(move |host: &HostHandle, window, cx| {
        if binding.is_some() && !host.is_ready() {
            return Err("settings-host-unavailable");
        }
        let binding = binding.clone();
        let panel = cx.new(|cx| SettingsPanel::new(binding, window, cx));
        let owner = panel.downgrade();
        Ok(NativeSurface {
            view: panel.into(),
            owner_id: "settings".into(),
            close: Rc::new(move |action, _, cx| {
                owner
                    .update(cx, |this, _| this.close(action))
                    .ok()
                    .flatten()
            }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;
    use std::cell::RefCell;
    #[derive(Default)]
    struct Controlled {
        requests: RefCell<Vec<SettingsRequest>>,
        replies: RefCell<std::collections::BTreeMap<u64, SettingsReply>>,
    }
    impl SettingsTransport for Controlled {
        fn submit(&self, request: SettingsRequest) -> Result<u64, SettingsStatus> {
            let mut requests = self.requests.borrow_mut();
            requests.push(request);
            Ok(requests.len() as u64)
        }
        fn poll(&self, ticket: u64) -> Option<Result<SettingsReply, SettingsStatus>> {
            self.replies.borrow_mut().remove(&ticket).map(Ok)
        }
    }
    fn snapshot(scope: &str, revision: u64) -> SettingsReply {
        SettingsReply::Snapshot(Box::new(SettingsSnapshot {
            scope_id: scope.into(),
            generation: "host".into(),
            account_generation: 0,
            revision,
            appearance: Appearance {
                status: SettingsStatus::Completed,
                preferences: serde_json::from_value(json!({"theme":"dark","font":"system","textSize":"medium","reducedMotion":false})).unwrap(),
                writable: true,
            },
            ..Default::default()
        }))
    }
    #[gpui_kit::test]
    fn scope_switch_invalidates_controls_before_command_and_reloads(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let transport = Rc::new(Controlled::default());
        let scope = Rc::new(RefCell::new("project-a".to_owned()));
        let selected = scope.clone();
        let binding = SettingsBinding {
            transport: transport.clone(),
            scope: Rc::new(move || SettingsContext {
                scope_id: selected.borrow().clone(),
                generation: "host".into(),
                account_generation: 0,
                expected_revision: 0,
            }),
        };
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| SettingsPanel::new(Some(binding), window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<SettingsPanel>().unwrap()
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                transport
                    .replies
                    .borrow_mut()
                    .insert(1, snapshot("project-a", 2));
                panel.poll();
                assert_eq!(panel.model.snapshot.revision, 2);
                *scope.borrow_mut() = "project-b".into();
                panel.command(SettingsCommand::Preference {
                    key: "theme".into(),
                    value: json!("light"),
                });
                assert!(
                    !transport
                        .requests
                        .borrow()
                        .iter()
                        .any(|r| matches!(r, SettingsRequest::Command { .. })),
                    "scope callback must invalidate before admitting mutation"
                );
                panel.poll();
                assert_eq!(panel.model.snapshot.scope_id, "project-b");
                assert!(
                    panel
                        .pending
                        .as_ref()
                        .is_some_and(|p| matches!(p.purpose, Purpose::Read)),
                    "new scope needs its own source snapshot"
                );
            })
        });
    }
    #[gpui_kit::test]
    fn scope_switch_while_old_read_pending_still_reloads_after_stale_completion(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let transport = Rc::new(Controlled::default());
        let scope = Rc::new(RefCell::new("project-a".to_owned()));
        let selected = scope.clone();
        let binding = SettingsBinding {
            transport: transport.clone(),
            scope: Rc::new(move || SettingsContext {
                scope_id: selected.borrow().clone(),
                generation: "host".into(),
                account_generation: 0,
                expected_revision: 0,
            }),
        };
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| SettingsPanel::new(Some(binding), window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<SettingsPanel>().unwrap()
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                *scope.borrow_mut() = "project-b".into();
                panel.poll();
                transport
                    .replies
                    .borrow_mut()
                    .insert(1, snapshot("project-a", 2));
                panel.poll();
                assert_eq!(panel.model.snapshot.scope_id, "project-b");
                assert_eq!(
                    panel.model.snapshot.revision, 0,
                    "old scope cannot populate new controls"
                );
                assert!(
                    panel.pending.as_ref().is_some_and(|p| p.ticket == 2),
                    "stale completion must release the deferred current-scope refresh"
                );
            })
        });
    }
    #[gpui_kit::test]
    fn appearance_requires_exact_ack_and_matching_current_refreshed_snapshot(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let transport = Rc::new(Controlled::default());
        let scope = Rc::new(RefCell::new("project-a".to_owned()));
        let selected = scope.clone();
        let binding = SettingsBinding {
            transport: transport.clone(),
            scope: Rc::new(move || SettingsContext {
                scope_id: selected.borrow().clone(),
                generation: "host".into(),
                account_generation: 0,
                expected_revision: 0,
            }),
        };
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| SettingsPanel::new(Some(binding), window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<SettingsPanel>().unwrap()
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                transport
                    .replies
                    .borrow_mut()
                    .insert(1, snapshot("project-a", 2));
                panel.poll();
                assert!(
                    panel.take_appearance_application().is_none(),
                    "unacknowledged snapshot cannot impersonate a native preference change"
                );
                panel.command(SettingsCommand::Preference {
                    key: "theme".into(),
                    value: json!("light"),
                });
                assert!(panel.take_appearance_application().is_none());
                transport.replies.borrow_mut().insert(
                    2,
                    SettingsReply::Outcome(SettingsOutcome {
                        status: SettingsStatus::Completed,
                        revision: Some(3),
                    }),
                );
                panel.poll();
                assert!(
                    panel.take_appearance_application().is_none(),
                    "receipt alone does not carry source preference values"
                );
                let mut refreshed = snapshot("project-a", 4);
                if let SettingsReply::Snapshot(s) = &mut refreshed {
                    s.appearance
                        .preferences
                        .insert("theme".into(), json!("light"));
                }
                transport.replies.borrow_mut().insert(3, refreshed);
                panel.poll();
                let applied = panel
                    .take_appearance_application()
                    .expect("exact source refreshed preferences");
                assert_eq!(applied.acknowledged_revision, 3);
                assert_eq!(applied.refreshed_revision, 4);
                assert_eq!(applied.preferences["theme"], json!("light"));
                assert!(
                    panel.take_appearance_application().is_none(),
                    "consume once"
                );
                panel.command(SettingsCommand::Preference {
                    key: "theme".into(),
                    value: json!("dark"),
                });
                *scope.borrow_mut() = "project-b".into();
                transport.replies.borrow_mut().insert(
                    4,
                    SettingsReply::Outcome(SettingsOutcome {
                        status: SettingsStatus::Completed,
                        revision: Some(5),
                    }),
                );
                panel.poll();
                assert!(
                    panel.take_appearance_application().is_none(),
                    "late old-scope acknowledgement may never alter native theme"
                );
                assert_eq!(panel.model.snapshot.scope_id, "project-b");
            })
        });
    }
    #[gpui_kit::test]
    fn close_drains_original_pending_mutation_then_exact_close_without_replay(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let transport = Rc::new(Controlled::default());
        let binding = SettingsBinding {
            transport: transport.clone(),
            scope: Rc::new(|| SettingsContext {
                scope_id: "project-a".into(),
                generation: "host".into(),
                account_generation: 0,
                expected_revision: 0,
            }),
        };
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| SettingsPanel::new(Some(binding), window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<SettingsPanel>().unwrap()
        });
        cx.update(|_, cx| panel.update(cx, |panel, _| {
            transport.replies.borrow_mut().insert(1, snapshot("project-a", 2));
            panel.poll();
            panel.command(SettingsCommand::Preference { key: "theme".into(), value: json!("light") });
            assert!(panel.close(SurfaceClose::Begin { request_id: "original-close".into() }).is_none());
            assert_eq!(transport.requests.borrow().len(), 2, "close cannot overtake pending write");
            transport.replies.borrow_mut().insert(2, SettingsReply::Outcome(SettingsOutcome { status: SettingsStatus::Completed, revision: Some(3) }));
            panel.poll();
            assert!(matches!(&transport.requests.borrow()[2], SettingsRequest::Close { request_id } if request_id == "original-close"));
            transport.replies.borrow_mut().insert(3, SettingsReply::Close(SettingsCloseReceipt { owner_id: "settings".into(), persisted: true, dirty: false, busy: false, confirmed: true, unknown: false }));
            panel.poll();
            let clean = panel.close(SurfaceClose::Poll { request_id: "original-close".into() }).unwrap();
            assert!(clean.confirmed && clean.persisted && !clean.unknown);
            assert_eq!(transport.requests.borrow().len(), 3, "original mutation and close each run once");
            assert!(panel.take_appearance_application().is_none(), "close cannot apply a queued theme change");
            assert!(panel.close(SurfaceClose::Begin { request_id: "stale-close".into() }).unwrap().unknown);
            assert_eq!(transport.requests.borrow().len(), 3);
        }));
    }
    struct UnknownClose {
        calls: RefCell<usize>,
    }
    impl SettingsTransport for UnknownClose {
        fn submit(&self, request: SettingsRequest) -> Result<u64, SettingsStatus> {
            match request {
                SettingsRequest::Close { .. } => {
                    *self.calls.borrow_mut() += 1;
                    Err(SettingsStatus::Unknown)
                }
                _ => Err(SettingsStatus::Unavailable),
            }
        }
        fn poll(&self, _: u64) -> Option<Result<SettingsReply, SettingsStatus>> {
            None
        }
    }
    #[gpui_kit::test]
    fn unknown_close_admission_is_sticky_and_never_replayed(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let transport = Rc::new(UnknownClose {
            calls: RefCell::new(0),
        });
        let binding = SettingsBinding {
            transport: transport.clone(),
            scope: Rc::new(|| SettingsContext {
                scope_id: "project".into(),
                generation: "host".into(),
                account_generation: 0,
                expected_revision: 0,
            }),
        };
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| SettingsPanel::new(Some(binding), window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<SettingsPanel>().unwrap()
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                let first = panel.close(SurfaceClose::Begin {
                    request_id: "close-1".into(),
                });
                let next = panel.close(SurfaceClose::Poll {
                    request_id: "close-1".into(),
                });
                assert_eq!(
                    *transport.calls.borrow(),
                    1,
                    "unknown submission cannot be replayed"
                );
                assert!(first.is_some_and(|r| r.unknown));
                assert!(next.is_some_and(|r| r.unknown));
            })
        });
    }
}
