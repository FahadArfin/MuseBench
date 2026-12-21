//! Paint-derived native authority, shared only with the owning GPUI window.
use crate::{
    accessibility::from_inspected_controls,
    app_control::{ControlHandle, InspectedControl},
};
use musebench_platform::accessibility::{AccessibilityPublisher, FocusOwner};
use std::{cell::RefCell, rc::Rc};

pub struct NativeObservation {
    pub publisher: Rc<RefCell<AccessibilityPublisher>>,
    pub revision: u64,
    pub current: Option<serde_json::Value>,
    generation: u64,
    control: ControlHandle,
    signature: Option<serde_json::Value>,
}
impl NativeObservation {
    pub fn new(
        generation: u64,
        window_id: String,
        control: ControlHandle,
    ) -> Result<Self, &'static str> {
        Ok(Self {
            publisher: Rc::new(RefCell::new(
                AccessibilityPublisher::new(generation, window_id).map_err(|_| "invalid-window")?,
            )),
            revision: 0,
            current: None,
            generation,
            control,
            signature: None,
        })
    }
    pub fn revoke(&mut self) {
        self.control.revoke_revision();
        self.current = None;
        self.signature = None;
        // The reviewed publisher revokes before validating every publication.
        // Generation zero is forbidden, so this can never publish an empty tree.
        let _ = self.publisher.borrow_mut().publish_semantic_tree(
            0,
            self.revision,
            vec![],
            FocusOwner::None,
        );
    }
    pub fn publish(
        &mut self,
        visible: bool,
        controls: Vec<InspectedControl>,
        focus: FocusOwner,
        mut inspection: serde_json::Value,
    ) -> Result<bool, &'static str> {
        if !visible || controls.is_empty() {
            self.revoke();
            return Err("window-unavailable");
        }
        let signature = serde_json::json!({"controls":controls,"focus":format!("{focus:?}"),"inspection":inspection});
        if self.signature.as_ref() == Some(&signature) {
            return Ok(false);
        }
        let nodes = match from_inspected_controls(&controls, |_| true) {
            Ok(nodes) => nodes,
            Err(_) => {
                self.revoke();
                return Err("observation-invalid");
            }
        };
        let Some(revision) = self.revision.checked_add(1) else {
            self.revoke();
            return Err("revision-exhausted");
        };
        if self
            .publisher
            .borrow_mut()
            .publish_semantic_tree(self.generation, revision, nodes, focus)
            .is_err()
        {
            self.revoke();
            return Err("observation-invalid");
        }
        inspection["revision"] = serde_json::json!(revision);
        self.current = Some(inspection);
        self.signature = Some(signature);
        self.revision = revision;
        self.control.publish_revision(revision);
        Ok(true)
    }
}
