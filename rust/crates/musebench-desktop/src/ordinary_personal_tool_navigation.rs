//! Bounded decision state for the fixed Personal navigation controls.
//!
//! This module does not inspect a document or perform input. Its caller must
//! obtain observations from the selected WebView, check the official document
//! and dock ownership, and fence each callback to the same tab and document.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Tool {
    Search,
    Feed,
    Library,
    Spaces,
}

impl Tool {
    pub(super) fn from_id(id: &str) -> Option<Self> {
        match id {
            "search" => Some(Self::Search),
            "feed" => Some(Self::Feed),
            "spaces" => Some(Self::Spaces),
            "library" => Some(Self::Library),
            _ => None,
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Feed => "feed",
            Self::Library => "library",
            Self::Spaces => "spaces",
        }
    }

    /// These are the original dock-scoped controls, never user-supplied CSS.
    pub(super) fn selector(self) -> &'static str {
        match self {
            Self::Search => "[data-testid=\"hatch-nav-search\"]",
            // Prefer a dedicated Spaces destination. Older docks group spaces in Library.
            Self::Spaces => r#":is([data-testid="hatch-nav-spaces"],[role="button"][aria-label="Spaces"],button[aria-label="Spaces"],[data-hatch-dock]:not(:has([data-testid="hatch-nav-spaces"],[role="button"][aria-label="Spaces"],button[aria-label="Spaces"])) :is([role="button"],button)[aria-label="Library"])"#,
            Self::Feed => "[role=\"button\"][aria-label=\"Feed\"]",
            Self::Library => "[role=\"button\"][aria-label=\"Library\"]",
        }
    }
}

/// Evidence obtained from one selected, visible and authorized document.
/// The route is an opaque digest of its validated same-origin URL; it is not a
/// destination supplied by a caller. Dialog IDs identify visible nodes only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Observation {
    pub(super) tab: u64,
    pub(super) document: u64,
    pub(super) authorized: bool,
    pub(super) visible: bool,
    pub(super) route: [u8; 32],
    pub(super) control: Option<Control>,
    pub(super) dialogs: BTreeSet<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Control {
    /// The caller must establish exactly one visible matching control within
    /// the official dock before constructing this value.
    pub(super) node: u64,
    pub(super) enabled: bool,
    pub(super) active: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Decision {
    /// Send one fixed activation to the identified control, after rechecking
    /// its identity and document ownership immediately before dispatch.
    Activate(u64),
    /// An existing active Feed/Library, or a confirmed postcondition.
    Complete,
    /// No action was sent and the reviewed control was unavailable.
    Unavailable,
    /// An action may have been sent; do not retry it automatically.
    Uncertain,
    /// The action was sent but no positive evidence has arrived yet.
    Wait,
}

#[derive(Debug)]
enum Phase {
    Initial,
    Attempted {
        route: [u8; 32],
        dialogs: BTreeSet<u64>,
        was_active: bool,
    },
    Finished,
}

pub(super) struct Navigation {
    tool: Tool,
    tab: u64,
    document: u64,
    phase: Phase,
}

impl Navigation {
    pub(super) fn new(tool: Tool, tab: u64, document: u64) -> Self {
        Self {
            tool,
            tab,
            document,
            phase: Phase::Initial,
        }
    }

    pub(super) fn observe(&mut self, observation: Observation) -> Decision {
        let valid = observation.tab == self.tab
            && observation.document == self.document
            && observation.authorized
            && observation.visible
            && observation.dialogs.len() <= 32;
        match &self.phase {
            Phase::Finished => return Decision::Unavailable,
            Phase::Initial if !valid => {
                self.phase = Phase::Finished;
                return Decision::Unavailable;
            }
            Phase::Attempted { .. } if !valid => {
                self.phase = Phase::Finished;
                return Decision::Uncertain;
            }
            _ => {}
        }
        match &self.phase {
            Phase::Initial => {
                let Some(control) = observation.control.filter(|c| c.node != 0) else {
                    self.phase = Phase::Finished;
                    return Decision::Unavailable;
                };
                if self.tool != Tool::Search && control.active {
                    self.phase = Phase::Finished;
                    return Decision::Complete;
                }
                if !control.enabled {
                    self.phase = Phase::Finished;
                    return Decision::Unavailable;
                }
                self.phase = Phase::Attempted {
                    route: observation.route,
                    dialogs: observation.dialogs,
                    was_active: control.active,
                };
                Decision::Activate(control.node)
            }
            Phase::Attempted {
                route,
                dialogs,
                was_active,
            } => {
                let activated =
                    !was_active && observation.control.is_some_and(|c| c.node != 0 && c.active);
                let changed = observation.route != *route;
                let opened = observation
                    .dialogs
                    .iter()
                    .any(|id| *id != 0 && !dialogs.contains(id));
                if activated || changed || opened {
                    self.phase = Phase::Finished;
                    Decision::Complete
                } else {
                    Decision::Wait
                }
            }
            Phase::Finished => Decision::Unavailable,
        }
    }

    pub(super) fn expire(&mut self) -> Decision {
        let result = match self.phase {
            Phase::Attempted { .. } => Decision::Uncertain,
            Phase::Initial | Phase::Finished => Decision::Unavailable,
        };
        self.phase = Phase::Finished;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Observation {
        Observation {
            tab: 3,
            document: 8,
            authorized: true,
            visible: true,
            route: [1; 32],
            control: Some(Control {
                node: 12,
                enabled: true,
                active: false,
            }),
            dialogs: BTreeSet::new(),
        }
    }

    #[test]
    fn fixed_tools_and_already_active_are_bounded() {
        assert_eq!(Tool::from_id("search"), Some(Tool::Search));
        assert_eq!(Tool::from_id(Tool::Spaces.id()), Some(Tool::Spaces));
        assert_eq!(Tool::from_id("settings"), None);
        assert_eq!(
            Tool::Search.selector(),
            "[data-testid=\"hatch-nav-search\"]"
        );
        assert_eq!(
            Tool::Feed.selector(),
            "[role=\"button\"][aria-label=\"Feed\"]"
        );
        assert_eq!(
            Tool::Library.selector(),
            "[role=\"button\"][aria-label=\"Library\"]"
        );
        let mut n = Navigation::new(Tool::Feed, 3, 8);
        let mut o = sample();
        o.control.as_mut().unwrap().active = true;
        assert_eq!(n.observe(o), Decision::Complete);
        assert_eq!(n.observe(sample()), Decision::Unavailable);
    }

    #[test]
    fn one_activation_needs_positive_postcondition() {
        let mut n = Navigation::new(Tool::Library, 3, 8);
        assert_eq!(n.observe(sample()), Decision::Activate(12));
        assert_eq!(n.observe(sample()), Decision::Wait);
        let mut o = sample();
        o.control.as_mut().unwrap().active = true;
        assert_eq!(n.observe(o), Decision::Complete);
        assert_eq!(n.observe(sample()), Decision::Unavailable);
    }

    #[test]
    fn new_dialog_or_same_document_route_can_confirm_search() {
        for dialog in [true, false] {
            let mut n = Navigation::new(Tool::Search, 3, 8);
            assert_eq!(n.observe(sample()), Decision::Activate(12));
            let mut o = sample();
            if dialog {
                o.dialogs.insert(99);
            } else {
                o.route = [2; 32];
            }
            assert_eq!(n.observe(o), Decision::Complete);
        }
    }

    #[test]
    fn unauthorized_or_hidden_documents_never_dispatch_or_confirm() {
        let mut n = Navigation::new(Tool::Search, 3, 8);
        let mut o = sample();
        o.authorized = false;
        assert_eq!(n.observe(o), Decision::Unavailable);
        let mut n = Navigation::new(Tool::Search, 3, 8);
        assert_eq!(n.observe(sample()), Decision::Activate(12));
        let mut o = sample();
        o.visible = false;
        o.route = [2; 32];
        assert_eq!(n.observe(o), Decision::Uncertain);
        assert_eq!(n.observe(sample()), Decision::Unavailable);
    }

    #[test]
    fn replaced_document_and_timeout_are_uncertain_after_dispatch() {
        let mut n = Navigation::new(Tool::Search, 3, 8);
        assert_eq!(n.observe(sample()), Decision::Activate(12));
        let mut o = sample();
        o.document = 9;
        assert_eq!(n.observe(o), Decision::Uncertain);
        let mut n = Navigation::new(Tool::Feed, 3, 8);
        assert_eq!(n.observe(sample()), Decision::Activate(12));
        assert_eq!(n.expire(), Decision::Uncertain);
        assert_eq!(n.observe(sample()), Decision::Unavailable);
    }
}
