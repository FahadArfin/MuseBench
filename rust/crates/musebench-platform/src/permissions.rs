//! Host-side Personal navigation and permission lifecycle policy.
//!
//! This mirrors `electron/personal-policy.mjs` and the deny-all remote permission
//! handlers in `electron/personal.mjs`. Nothing here is a browser IPC endpoint,
//! native action, editor grant, profile lease, or platform capability.
use crate::services::BrowserActionContext;
use std::collections::HashMap;
use url::Url;

const PERSONAL_HOSTS: &[&str] = &[
    "muse.ai",
    "auth.muse.ai",
    "www.meta.ai",
    "meta.ai",
    "www.facebook.com",
    "www.instagram.com",
    "auth.meta.com",
    "auth.meta.ai",
];
const ACCOUNT_HOST: &str = "accountscenter.meta.com";

/// A canonical allowlisted account origin, with no URL path/query or credentials.
/// Construction validates ancestry; the host must supply the actual owned opener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin(String);

impl Origin {
    pub fn parse(value: &str) -> Option<Self> {
        // JS String.length counts UTF-16 code units, not UTF-8 bytes.
        if value.encode_utf16().count() > 16_384 {
            return None;
        }
        let url = Url::parse(value).ok()?;
        let host = url.host_str()?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some_and(|p| !p.is_empty())
            || url.port().is_some()
            || (!PERSONAL_HOSTS.contains(&host) && host != ACCOUNT_HOST)
        {
            return None;
        }
        // As with WHATWG URL, an explicit default :443 is normalized away.
        Some(Self(url.origin().ascii_serialization()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn personal(&self) -> bool {
        self.0 != "https://accountscenter.meta.com"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRole {
    Personal,
    AccountPopup,
    ExternalHandoff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationDecision {
    Allow(Origin),
    /// Only a remote sandbox is inherited; never a host/editor bridge.
    InheritSandbox,
    /// A routing decision, not permission to call the OS. A native action is
    /// still required, and the caller must retain/revalidate the destination.
    External(Origin),
    Deny,
}

pub struct PersonalPolicy;
impl PersonalPolicy {
    /// Apply on every top-level navigation and redirect. Account popup ancestry
    /// must come from the owned opener view, never from page-supplied metadata.
    pub fn navigation(url: &str, role: RemoteRole, opener: Option<Origin>) -> NavigationDecision {
        if role == RemoteRole::AccountPopup {
            if opener.is_none() {
                return NavigationDecision::Deny;
            }
            if url == "about:blank" {
                return NavigationDecision::InheritSandbox;
            }
        }
        let Some(origin) = Origin::parse(url) else {
            return NavigationDecision::Deny;
        };
        match role {
            RemoteRole::Personal if !origin.personal() => NavigationDecision::Deny,
            RemoteRole::ExternalHandoff => NavigationDecision::External(origin),
            _ => NavigationDecision::Allow(origin),
        }
    }
}

/// Unknown WebView2 permission kinds map to Other and remain denied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserPermission {
    Microphone,
    Camera,
    Download,
    ClipboardRead,
    ClipboardWrite,
    Notifications,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionChoice {
    Allow,
    Deny,
}
/// Deliberately has no grant/capability variant: current remote source policy
/// denies every permission even when a prompt result says Allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionOutcome {
    Denied,
    Revoked,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionError {
    Capacity,
    InvalidContext,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestId(u64);
pub const MAX_PENDING_PERMISSIONS: usize = 256;

/// Host-owned pending callbacks. The host establishes the live profile lease and
/// view before begin, supplies current callback context at resolve, and calls
/// revocation BEFORE navigation/close/lease teardown. This registry does not
/// acquire or replace the canonical profile lease and must not be page-exposed.
#[derive(Default)]
pub struct PermissionRegistry {
    next_id: u64,
    pending: HashMap<RequestId, BrowserActionContext>,
}
impl PermissionRegistry {
    /// Bounded admission is fallible; invalid contexts never consume capacity.
    /// Permission kinds need not be retained because all are source-denied.
    pub fn begin(
        &mut self,
        context: BrowserActionContext,
        _permission: BrowserPermission,
    ) -> Result<RequestId, PermissionError> {
        let valid_origin =
            Origin::parse(&context.origin).is_some_and(|origin| origin.as_str() == context.origin);
        if !valid_origin
            || context.view_id.is_empty()
            || context.view_id.len() > 128
            || context.view_id.chars().any(char::is_control)
        {
            return Err(PermissionError::InvalidContext);
        }
        if self.pending.len() >= MAX_PENDING_PERMISSIONS {
            return Err(PermissionError::Capacity);
        }
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(PermissionError::Capacity)?;
        let id = RequestId(self.next_id);
        self.pending.insert(id, context);
        Ok(id)
    }

    /// Every resolution consumes the ticket, including wrong-owner/stale replies.
    /// A request can never be granted or replayed against a different owner.
    pub fn resolve(
        &mut self,
        id: RequestId,
        current: &BrowserActionContext,
        _choice: PermissionChoice,
    ) -> PermissionOutcome {
        match self.pending.remove(&id) {
            Some(original) if original == *current => PermissionOutcome::Denied,
            _ => PermissionOutcome::Revoked,
        }
    }

    pub fn navigation_started(&mut self, view_id: &str) {
        self.pending.retain(|_, context| context.view_id != view_id);
    }
    pub fn view_closed(&mut self, view_id: &str) {
        self.navigation_started(view_id);
    }
    pub fn profile_lease_lost(&mut self, generation: u64) {
        self.pending
            .retain(|_, context| context.generation != generation);
    }
}
