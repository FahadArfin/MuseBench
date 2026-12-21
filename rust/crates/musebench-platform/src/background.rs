//! Native background callback fencing and all-domain close receipt aggregation.
//! Existing JS services retain helper/process ownership and notification policy.
//! These types neither start a process nor turn a page callback into native authority.
use crate::services::NativeActionContext;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TrayCommand {
    NewChat,
    Feedback,
    Settings,
    OpenChat {
        task_id: String,
        activity_ids: Vec<String>,
    },
}
impl TrayCommand {
    fn valid(&self) -> bool {
        match self {
            Self::OpenChat {
                task_id,
                activity_ids,
            } => {
                !task_id.is_empty()
                    && task_id.encode_utf16().count() <= 200
                    && activity_ids.len() <= 200
                    && activity_ids.iter().all(|id| {
                        id.len() == 64
                            && id
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
            }
            _ => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayTicket {
    pub id: String,
    pub generation: u64,
    pub owner_id: String,
    pub window_id: String,
    pub command: TrayCommand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationKind {
    Completion,
    Attention,
}

/// Bounded metadata only. Notification text is constructed by the existing notifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationEvent {
    pub generation: u64,
    pub owner_id: String,
    pub window_id: String,
    pub run_id: String,
    pub task_id: String,
    pub kind: NotificationKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationState {
    Idle,
    Denied,
    Active,
    Stopping,
    Unknown,
}

/// The native host invokes this only after dispatch through its trusted action
/// entry point. Matching strings alone are not proof of browser/native identity.
pub struct BackgroundService {
    generation: u64,
    owner_id: String,
    window_id: String,
    live: bool,
    actions: HashSet<String>,
    tray_pending: HashSet<String>,
    completion: bool,
    attention: bool,
    dictation: DictationState,
    capture: Option<String>,
}
impl BackgroundService {
    pub fn new(generation: u64, owner_id: &str, window_id: &str) -> Option<Self> {
        if generation == 0
            || generation > 9_007_199_254_740_991
            || !identifier(owner_id)
            || !identifier(window_id)
        {
            return None;
        }
        Some(Self {
            generation,
            owner_id: owner_id.into(),
            window_id: window_id.into(),
            live: true,
            actions: HashSet::new(),
            tray_pending: HashSet::new(),
            completion: false,
            attention: false,
            dictation: DictationState::Idle,
            capture: None,
        })
    }
    fn authorize(&mut self, context: &NativeActionContext, owner_id: &str) -> bool {
        self.live
            && self.owner_id == owner_id
            && context.generation == self.generation
            && context.window_id == self.window_id
            && identifier(&context.action_id)
            && self.actions.len() < 4096
            && self.actions.insert(context.action_id.clone())
    }
    fn ticket(&self, action_id: &str) -> String {
        // Tuple encoding is unambiguous even when validated IDs contain colons.
        // Window identity prevents a retired view's receipt matching its successor.
        serde_json::json!([self.generation, self.owner_id, self.window_id, action_id]).to_string()
    }
    pub fn tray(
        &mut self,
        context: &NativeActionContext,
        owner_id: &str,
        command: TrayCommand,
    ) -> Option<TrayTicket> {
        if !self.authorize(context, owner_id) || !command.valid() || self.tray_pending.len() >= 64 {
            return None;
        }
        let id = self.ticket(&context.action_id);
        self.tray_pending.insert(id.clone());
        Some(TrayTicket {
            id,
            generation: self.generation,
            owner_id: self.owner_id.clone(),
            window_id: self.window_id.clone(),
            command,
        })
    }
    pub fn ack_tray(&mut self, context: &NativeActionContext, owner_id: &str, id: &str) -> bool {
        self.authorize(context, owner_id) && self.tray_pending.remove(id)
    }
    pub fn configure_notifications(
        &mut self,
        context: &NativeActionContext,
        owner_id: &str,
        completion: bool,
        attention: bool,
    ) -> bool {
        if !self.authorize(context, owner_id) {
            return false;
        }
        self.completion = completion;
        self.attention = attention;
        true
    }
    pub fn notification_allowed(&self, attention: bool) -> bool {
        self.live
            && if attention {
                self.attention
            } else {
                self.completion
            }
    }
    pub fn notification(
        &self,
        run_id: &str,
        task_id: &str,
        attention: bool,
    ) -> Option<NotificationEvent> {
        if !self.notification_allowed(attention) || !identifier(run_id) || !identifier(task_id) {
            return None;
        }
        Some(NotificationEvent {
            generation: self.generation,
            owner_id: self.owner_id.clone(),
            window_id: self.window_id.clone(),
            run_id: run_id.into(),
            task_id: task_id.into(),
            kind: if attention {
                NotificationKind::Attention
            } else {
                NotificationKind::Completion
            },
        })
    }
    pub fn start_dictation(
        &mut self,
        context: &NativeActionContext,
        owner_id: &str,
        microphone_allowed: bool,
    ) -> Option<String> {
        if !self.authorize(context, owner_id) || self.capture.is_some() {
            return None;
        }
        if !microphone_allowed {
            self.dictation = DictationState::Denied;
            return None;
        }
        let ticket = self.ticket(&context.action_id);
        self.capture = Some(ticket.clone());
        self.dictation = DictationState::Active;
        Some(ticket)
    }
    pub fn stop_dictation(&mut self, context: &NativeActionContext, owner_id: &str) -> bool {
        if !self.authorize(context, owner_id) {
            return false;
        }
        if self.capture.is_some() && self.dictation != DictationState::Unknown {
            self.dictation = DictationState::Stopping;
        }
        true
    }
    /// Completion is a view update, not evidence the helper exited.
    pub fn complete_dictation(&mut self, ticket: &str) -> bool {
        self.live
            && self.dictation == DictationState::Active
            && self.capture.as_deref() == Some(ticket)
    }
    /// Only the existing process owner's positive shutdown receipt calls this.
    pub fn confirm_dictation_stopped(&mut self, ticket: &str) -> bool {
        if self.capture.as_deref() != Some(ticket) || self.dictation == DictationState::Unknown {
            return false;
        }
        self.capture = None;
        self.dictation = DictationState::Idle;
        true
    }
    pub fn dictation_shutdown_unknown(&mut self, ticket: &str) -> bool {
        if self.capture.as_deref() != Some(ticket) {
            return false;
        }
        self.dictation = DictationState::Unknown;
        true
    }
    pub fn dictation_state(&self) -> DictationState {
        self.dictation
    }
    pub fn destroy_window(&mut self) {
        self.live = false;
        self.tray_pending.clear();
        if self.capture.is_some() && self.dictation != DictationState::Unknown {
            self.dictation = DictationState::Stopping;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerReceipt {
    pub owner_id: String,
    pub persisted: bool,
    pub dirty: bool,
    pub busy: bool,
    pub confirmed: bool,
    pub unknown: bool,
}
impl OwnerReceipt {
    /// For a host translating an explicit service receipt, never a default.
    pub fn confirmed(owner_id: &str) -> Self {
        Self {
            owner_id: owner_id.into(),
            persisted: true,
            dirty: false,
            busy: false,
            confirmed: true,
            unknown: false,
        }
    }
    pub fn unknown(owner_id: &str) -> Self {
        Self {
            owner_id: owner_id.into(),
            persisted: false,
            dirty: false,
            busy: true,
            confirmed: false,
            unknown: true,
        }
    }
    fn permits_close(&self) -> bool {
        self.persisted && !self.dirty && !self.busy && self.confirmed && !self.unknown
    }
}

/// An exact host-owned domain inventory. Each close request receives one terminal
/// receipt per owner; missing/unknown cannot become cancelled or be overwritten.
/// This gate does not stop processes: the existing registered owners do that.
pub struct CloseGate {
    generation: String,
    owners: BTreeMap<String, Option<OwnerReceipt>>,
    valid: bool,
    request_id: Option<String>,
    seen: HashSet<String>,
    cancelled: bool,
}
impl CloseGate {
    pub fn new<'a>(generation: &str, owner_ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut owners = BTreeMap::new();
        let mut valid = identifier(generation);
        for id in owner_ids {
            valid &= identifier(id) && !owners.contains_key(id);
            if owners.len() >= 128 {
                valid = false;
                break;
            }
            owners.insert(id.into(), None);
        }
        valid &= !owners.is_empty();
        Self {
            generation: generation.into(),
            owners,
            valid,
            request_id: None,
            seen: HashSet::new(),
            cancelled: false,
        }
    }
    pub fn begin(&mut self, generation: &str, request_id: &str) -> bool {
        if !self.valid
            || generation != self.generation
            || !identifier(request_id)
            || self.seen.len() >= 256
            || self.seen.contains(request_id)
            || self
                .owners
                .values()
                .any(|receipt| receipt.as_ref().is_some_and(|r| r.unknown))
            || self.request_id.is_some() && self.owners.values().any(Option::is_none)
        {
            return false;
        }
        self.seen.insert(request_id.into());
        self.request_id = Some(request_id.into());
        self.cancelled = false;
        for receipt in self.owners.values_mut() {
            *receipt = None;
        }
        true
    }
    pub fn record(&mut self, generation: &str, request_id: &str, receipt: OwnerReceipt) -> bool {
        if !self.valid
            || self.cancelled
            || generation != self.generation
            || self.request_id.as_deref() != Some(request_id)
        {
            return false;
        }
        let Some(slot) = self.owners.get_mut(&receipt.owner_id) else {
            return false;
        };
        if slot.is_some() {
            return false;
        }
        *slot = Some(receipt);
        true
    }
    pub fn cancel(&mut self, request_id: &str) -> bool {
        if self.request_id.as_deref() != Some(request_id) || self.cancelled {
            return false;
        }
        self.cancelled = true;
        // Cancellation says nothing about dispatched work. Preserve missing owners as unknown.
        for (id, receipt) in &mut self.owners {
            if receipt.is_none() {
                *receipt = Some(OwnerReceipt::unknown(id));
            }
        }
        true
    }
    pub fn can_close(&self) -> bool {
        self.valid
            && self.request_id.is_some()
            && !self.cancelled
            && self
                .owners
                .values()
                .all(|receipt| receipt.as_ref().is_some_and(OwnerReceipt::permits_close))
    }
    pub fn can_replace(&self, owner_id: &str) -> bool {
        self.owners.contains_key(owner_id) && self.can_close()
    }
    pub fn receipts(&self) -> Vec<OwnerReceipt> {
        self.owners
            .iter()
            .map(|(id, receipt)| receipt.clone().unwrap_or_else(|| OwnerReceipt::unknown(id)))
            .collect()
    }
}
