//! Revision-bound policy for the existing GPUI/AccessKit provider.
//! This is an observed projection, not a second HWND provider or OS proof.
use crate::services::NativeActionContext;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityRole {
    Button,
    TextInput,
    Tab,
    ListItem,
    Heading,
    BrowserBoundary,
}

/// Observed logical client coordinates. GPUI owns UIA screen/DPI conversion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObservedBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl ObservedBounds {
    pub fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f64::is_finite)
            && self.width > 0.
            && self.height > 0.
            && self.x.abs() <= 1_000_000.
            && self.y.abs() <= 1_000_000.
            && self.width <= 1_000_000.
            && self.height <= 1_000_000.
    }
}

/// Deliberately has no input value or provider DOM field.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessibilityNode {
    pub id: String,
    pub parent_id: Option<String>,
    pub role: AccessibilityRole,
    pub label: String,
    pub enabled: bool,
    pub selected: bool,
    pub focusable: bool,
    pub bounds: ObservedBounds,
}

/// Supplied by the real focus owner; admission never mutates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FocusOwner {
    None,
    Native(String),
    RetainedWebview(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityAction {
    Focus,
    Invoke,
    /// Native item selection, not text replacement or arbitrary input.
    SetSelection {
        selected: bool,
    },
}
#[derive(Clone, Debug)]
pub struct AccessibilityActionRequest {
    pub context: NativeActionContext,
    pub revision: u64,
    pub control_id: String,
    pub action: AccessibilityAction,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedAction {
    pub context: NativeActionContext,
    pub revision: u64,
    pub control_id: String,
    pub action: AccessibilityAction,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessibilityReceipt {
    pub window_generation: u64,
    pub revision: u64,
    pub node_count: usize,
    pub provider: &'static str,
    /// Only a real external UIA probe may establish OS acceptance.
    pub os_verified: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityError {
    Closed,
    Unpublished,
    StaleGeneration,
    StaleRevision,
    WrongWindow,
    InvalidNode,
    DuplicateId,
    InvalidParent,
    BrowserDescendant,
    BrowserBoundary,
    UnknownControl,
    Disabled,
    NotFocusable,
    UnsupportedAction,
    InvalidFocus,
}

pub struct AccessibilityPublisher {
    generation: u64,
    window_id: String,
    revision: Option<u64>,
    nodes: Vec<AccessibilityNode>,
    focus: FocusOwner,
    published: bool,
    closed: bool,
}
impl AccessibilityPublisher {
    pub fn new(generation: u64, window_id: String) -> Result<Self, AccessibilityError> {
        if generation == 0 || !valid_id(&window_id) {
            return Err(AccessibilityError::WrongWindow);
        }
        Ok(Self {
            generation,
            window_id,
            revision: None,
            nodes: Vec::new(),
            focus: FocusOwner::None,
            published: false,
            closed: false,
        })
    }

    /// Call on the UI owner after observing actual layout/focus. A rejected
    /// publication revokes actions until a complete fresh observation arrives.
    pub fn publish_semantic_tree(
        &mut self,
        window_generation: u64,
        revision: u64,
        nodes: Vec<AccessibilityNode>,
        focus: FocusOwner,
    ) -> Result<AccessibilityReceipt, AccessibilityError> {
        self.published = false;
        self.nodes.clear();
        self.focus = FocusOwner::None;
        if self.closed {
            return Err(AccessibilityError::Closed);
        }
        if window_generation != self.generation {
            return Err(AccessibilityError::StaleGeneration);
        }
        if self.revision.is_some_and(|old| revision <= old) {
            return Err(AccessibilityError::StaleRevision);
        }
        validate_nodes(&nodes, &focus)?;
        let receipt = AccessibilityReceipt {
            window_generation,
            revision,
            node_count: nodes.len(),
            provider: "gpui-accesskit",
            os_verified: false,
        };
        self.revision = Some(revision);
        self.nodes = nodes;
        self.focus = focus;
        self.published = true;
        Ok(receipt)
    }

    /// This admission result is synchronous, not a transferable capability.
    /// Execute immediately on the same UI turn, after checking window lifetime.
    pub fn admit(
        &self,
        request: &AccessibilityActionRequest,
    ) -> Result<AdmittedAction, AccessibilityError> {
        if self.closed {
            return Err(AccessibilityError::Closed);
        }
        if request.context.generation != self.generation {
            return Err(AccessibilityError::StaleGeneration);
        }
        if request.context.window_id != self.window_id || !valid_id(&request.context.action_id) {
            return Err(AccessibilityError::WrongWindow);
        }
        if !self.published {
            return Err(AccessibilityError::Unpublished);
        }
        if self.revision != Some(request.revision) {
            return Err(AccessibilityError::StaleRevision);
        }
        let node = self
            .nodes
            .iter()
            .find(|node| node.id == request.control_id)
            .ok_or(AccessibilityError::UnknownControl)?;
        if node.role == AccessibilityRole::BrowserBoundary {
            return Err(AccessibilityError::BrowserBoundary);
        }
        if !node.enabled {
            return Err(AccessibilityError::Disabled);
        }
        match request.action {
            AccessibilityAction::Focus if !node.focusable => {
                return Err(AccessibilityError::NotFocusable);
            }
            AccessibilityAction::Invoke if node.role != AccessibilityRole::Button => {
                return Err(AccessibilityError::UnsupportedAction);
            }
            AccessibilityAction::SetSelection { .. }
                if !matches!(
                    node.role,
                    AccessibilityRole::Tab | AccessibilityRole::ListItem
                ) =>
            {
                return Err(AccessibilityError::UnsupportedAction);
            }
            _ => {}
        }
        Ok(AdmittedAction {
            context: request.context.clone(),
            revision: request.revision,
            control_id: node.id.clone(),
            action: request.action,
        })
    }
    /// Read-only revision state for bounded local diagnostic correlation.
    pub fn diagnostic_revision_state(&self) -> (Option<u64>, bool) {
        (self.revision, self.published)
    }
    pub fn nodes(&self) -> &[AccessibilityNode] {
        &self.nodes
    }
    pub fn focus(&self) -> &FocusOwner {
        &self.focus
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.published = false;
        self.nodes.clear();
        self.focus = FocusOwner::None;
    }
}

fn valid_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}
fn validate_nodes(
    nodes: &[AccessibilityNode],
    focus: &FocusOwner,
) -> Result<(), AccessibilityError> {
    if nodes.len() > 160 {
        return Err(AccessibilityError::InvalidNode);
    }
    let mut by_id = HashMap::new();
    for node in nodes {
        if !valid_id(&node.id)
            || node.label.is_empty()
            || node.label.len() > 512
            || node.label.chars().any(char::is_control)
            || !node.bounds.valid()
        {
            return Err(AccessibilityError::InvalidNode);
        }
        if by_id.insert(node.id.as_str(), node).is_some() {
            return Err(AccessibilityError::DuplicateId);
        }
    }
    for node in nodes {
        let mut parent = node.parent_id.as_deref();
        let mut depth = 0;
        while let Some(id) = parent {
            depth += 1;
            if depth > nodes.len() || id == node.id {
                return Err(AccessibilityError::InvalidParent);
            }
            let ancestor = by_id.get(id).ok_or(AccessibilityError::InvalidParent)?;
            if ancestor.role == AccessibilityRole::BrowserBoundary {
                return Err(AccessibilityError::BrowserDescendant);
            }
            parent = ancestor.parent_id.as_deref();
        }
    }
    match focus {
        FocusOwner::None => {}
        FocusOwner::Native(id) => {
            let n = by_id
                .get(id.as_str())
                .ok_or(AccessibilityError::InvalidFocus)?;
            if !n.enabled || !n.focusable || n.role == AccessibilityRole::BrowserBoundary {
                return Err(AccessibilityError::InvalidFocus);
            }
        }
        FocusOwner::RetainedWebview(id) => {
            let n = by_id
                .get(id.as_str())
                .ok_or(AccessibilityError::InvalidFocus)?;
            if n.role != AccessibilityRole::BrowserBoundary {
                return Err(AccessibilityError::InvalidFocus);
            }
        }
    }
    Ok(())
}
