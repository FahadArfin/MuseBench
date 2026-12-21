//! One-shot operator instructions only; never input, source, paint or process authority.
use crate::continuation_measurement_contract::MeasurementAction;
use crate::continuation_measurement_ledger::InputRequest;

#[derive(Clone, PartialEq, Eq)]
struct RequestKey {
    action_id: String, view_id: String, view_epoch: u64, source_id: String,
    baseline_revision: u64, input_serial: u64, layout_epoch: u64,
}
impl RequestKey {
    fn from_request(request: &InputRequest) -> Result<Self, &'static str> {
        use crate::continuation_measurement_contract::valid_text;
        if !valid_text(&request.action_id) || !valid_text(&request.view.id)
            || !valid_text(&request.source_id) || request.view.epoch == 0
            || request.input_serial == 0 || request.layout_epoch == 0 {
            return Err("invalid operator request");
        }
        Ok(Self { action_id: request.action_id.clone(), view_id: request.view.id.clone(),
            view_epoch: request.view.epoch, source_id: request.source_id.clone(),
            baseline_revision: request.baseline_revision, input_serial: request.input_serial,
            layout_epoch: request.layout_epoch })
    }
    fn diagnostic(&self, kind: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"kind":kind,"actionId":self.action_id,"viewId":self.view_id,
            "viewEpoch":self.view_epoch,"sourceId":self.source_id,
            "baselineRevision":self.baseline_revision,"inputSerial":self.input_serial,
            "layoutEpoch":self.layout_epoch,"text":text})
    }
}

// This state only suppresses repeated operator instructions; it cannot issue or
// consume input, paint, readiness, or source receipts.
#[derive(Default)]
pub(crate) struct InputHandoff {
    startup: Option<RequestKey>,
    last: Option<(MeasurementAction, RequestKey)>,
}
impl InputHandoff {
    pub(crate) fn issue_startup(&mut self, request: &InputRequest) -> Result<Option<serde_json::Value>, &'static str> {
        let key = RequestKey::from_request(request)?;
        if key.action_id != "startup" { return Err("invalid startup operator request"); }
        if let Some(previous) = &self.startup {
            return if previous == &key { Ok(None) } else { Err("startup operator request changed") };
        }
        let result = key.diagnostic("code-startup", crate::continuation_measurement_code::STARTUP_INPUT);
        self.startup = Some(key);
        Ok(Some(result))
    }
    pub(crate) fn issue_command(&mut self, action: &MeasurementAction, request: &crate::work_destination::EditorCommandRequest) -> Result<Option<serde_json::Value>, &'static str> {
        use crate::continuation_measurement_contract::MeasurementOperation as Op;
        let kind = match &action.operation { Op::EditorUndo => "editor-undo", Op::EditorRedo => "editor-redo", Op::EditorSave => "editor-save", _ => return Err("invalid operator command") };
        if request.action_id != action.id || request.operation != action.operation { return Err("operator command mismatch"); }
        let input = InputRequest { action_id: request.action_id.clone(), view: request.view.clone(), source_id: request.source_id.clone(), baseline_revision: request.baseline_revision, input_serial: request.command_serial, layout_epoch: request.layout_epoch };
        let key = RequestKey::from_request(&input)?;
        if let Some((previous, prior_key)) = &self.last {
            if action.index < previous.index { return Err("operator action replay"); }
            if action.index == previous.index { return if action == previous && &key == prior_key { Ok(None) } else { Err("operator request changed") }; }
        }
        let result = serde_json::json!({"kind":kind,"actionId":key.action_id,"viewId":key.view_id,"viewEpoch":key.view_epoch,"sourceId":key.source_id,"baselineRevision":key.baseline_revision,"commandSerial":key.input_serial,"layoutEpoch":key.layout_epoch});
        self.last = Some((action.clone(), key));
        Ok(Some(result))
    }
    pub(crate) fn issue(&mut self, action: &MeasurementAction, request: &InputRequest, text: &str) -> Result<Option<serde_json::Value>, &'static str> {
        use crate::continuation_measurement_contract::MeasurementOperation;
        let kind = match &action.operation {
            MeasurementOperation::CodeDraft(expected) if expected == text => "code-draft",
            MeasurementOperation::LibraryQuery(expected) if expected == text => "library-query",
            MeasurementOperation::FinanceQuery(expected) if expected == text => "finance-query",
            MeasurementOperation::PersonalType(expected) if expected == text => "personal-type",
            MeasurementOperation::EditorTitle(expected) if expected == text => "editor-title",
            _ => return Err("invalid operator action or text"),
        };
        let key = RequestKey::from_request(request)?;
        if key.action_id != action.id { return Err("operator action mismatch"); }
        if let Some((previous, prior_key)) = &self.last {
            if action.index < previous.index { return Err("operator action replay"); }
            if action.index == previous.index {
                return if action == previous && &key == prior_key { Ok(None) }
                    else { Err("operator request changed") };
            }
        }
        let result = key.diagnostic(kind, text);
        self.last = Some((action.clone(), key));
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::continuation_measurement_contract::MeasurementOperation;
    use crate::continuation_measurement_ledger::ViewIdentity;
    fn action(operation: MeasurementOperation)->MeasurementAction { MeasurementAction { index: 4, id: "mixed-action-4".into(), cycle: 1, at_ms: 4000, deadline_ms: 6000, operation } }
    fn request()->InputRequest { InputRequest { action_id:"mixed-action-4".into(), view:ViewIdentity{id:"actual-retained-view".into(),epoch:1}, source_id:"fixture-source".into(),baseline_revision:2,input_serial:7,layout_epoch:11 } }
    #[test]
    fn canonical_personal_directive_has_exact_owner_action_and_input_identity_once() {
        let mut h=InputHandoff::default();let a=action(MeasurementOperation::PersonalType("hello \u{03bb}".into()));let q=request();
        let d=h.issue(&a,&q,"hello \u{03bb}").unwrap().unwrap();assert_eq!(d["kind"],"personal-type");assert_eq!(d["actionId"],a.id);assert_eq!(d["inputSerial"],q.input_serial);assert_eq!(d["viewId"],q.view.id);assert_eq!(d["viewEpoch"],q.view.epoch);assert_eq!(d["layoutEpoch"],q.layout_epoch);assert_eq!(d["text"],"hello \u{03bb}");assert!(h.issue(&a,&q,"hello \u{03bb}").unwrap().is_none());
    }
    #[test]
    fn canonical_editor_title_directive_is_one_use_and_does_not_accept_foreign_request() {
        let mut h=InputHandoff::default();let a=action(MeasurementOperation::EditorTitle("Title \u{2713}".into()));let q=request();let mut bad=q.clone();bad.action_id="other".into();assert!(h.issue(&a,&bad,"Title \u{2713}").is_err());
        let mut h=InputHandoff::default();let d=h.issue(&a,&q,"Title \u{2713}").unwrap().unwrap();assert_eq!(d["kind"],"editor-title");assert_eq!(d["text"],"Title \u{2713}");assert!(h.issue(&a,&q,"Title \u{2713}").unwrap().is_none());
    }
    #[test]
    fn rejects_changed_text_or_second_serial_for_same_action_and_other_operations() {
        let a=action(MeasurementOperation::PersonalType("hello".into()));let q=request();assert!(InputHandoff::default().issue(&a,&q,"forged").is_err());
        let mut h=InputHandoff::default();h.issue(&a,&q,"hello").unwrap();let mut altered=q.clone();altered.input_serial+=1;assert!(h.issue(&a,&altered,"hello").is_err());
        assert!(InputHandoff::default().issue(&action(MeasurementOperation::EditorSave),&q,"hello").is_err());
    }
    #[test]
    fn changed_owner_binding_never_reissues_and_new_action_cannot_replay_prior() {
        let a=action(MeasurementOperation::EditorTitle("first".into()));let q=request();
        for changed in 0..4 {let mut h=InputHandoff::default();h.issue(&a,&q,"first").unwrap();let mut other=q.clone();match changed {0=>other.view.id="foreign".into(),1=>other.view.epoch+=1,2=>other.source_id="foreign".into(),_=>other.layout_epoch+=1};assert!(h.issue(&a,&other,"first").is_err());}
        let mut h=InputHandoff::default();h.issue(&a,&q,"first").unwrap();let mut next=a.clone();next.index+=1;next.id="mixed-action-5".into();next.operation=MeasurementOperation::PersonalType("second".into());let mut n=q.clone();n.action_id=next.id.clone();n.input_serial+=1;assert!(h.issue(&next,&n,"second").unwrap().is_some());assert!(h.issue(&a,&q,"first").is_err());
    }

    #[test]
    fn startup_directive_uses_only_fixed_text_and_exact_request_once() {
        let mut q=request();q.action_id="startup".into();let mut h=InputHandoff::default();
        let d=h.issue_startup(&q).unwrap().unwrap();assert_eq!(d["kind"],"code-startup");assert_eq!(d["actionId"],"startup");assert_eq!(d["inputSerial"],q.input_serial);assert_eq!(d["text"],crate::continuation_measurement_code::STARTUP_INPUT);assert!(h.issue_startup(&q).unwrap().is_none());
        let mut foreign=q.clone();foreign.input_serial+=1;assert!(h.issue_startup(&foreign).is_err());
    }


    #[test]
    fn command_directives_bind_exact_action_and_are_one_shot() {
        for (op, kind) in [(MeasurementOperation::EditorUndo, "editor-undo"), (MeasurementOperation::EditorRedo, "editor-redo"), (MeasurementOperation::EditorSave, "editor-save")] {
            let a=action(op.clone()); let q=crate::work_destination::EditorCommandRequest { action_id:a.id.clone(), operation:op, view:ViewIdentity{id:"view".into(),epoch:1}, source_id:"item".into(),command_serial:8,layout_epoch:9,baseline_revision:10 };
            let mut h=InputHandoff::default();let d=h.issue_command(&a,&q).unwrap().unwrap();assert_eq!(d["kind"],kind);assert_eq!(d["commandSerial"],8);assert!(h.issue_command(&a,&q).unwrap().is_none());
            let mut changed=q.clone();changed.command_serial+=1;assert!(h.issue_command(&a,&changed).is_err());changed=q.clone();changed.view.epoch+=1;assert!(h.issue_command(&a,&changed).is_err());
            changed=q.clone();changed.operation=MeasurementOperation::EditorTitle("foreign".into());assert!(InputHandoff::default().issue_command(&a,&changed).is_err());
        }
    }
    #[test]
    fn text_and_command_share_action_replay_fence() {
        let a=action(MeasurementOperation::EditorTitle("first".into()));let q=request();let mut h=InputHandoff::default();h.issue(&a,&q,"first").unwrap();
        let mut next=a.clone();next.index+=1;next.id="mixed-action-5".into();next.operation=MeasurementOperation::EditorUndo;
        let cmd=crate::work_destination::EditorCommandRequest{action_id:next.id.clone(),operation:next.operation.clone(),view:q.view.clone(),source_id:q.source_id.clone(),command_serial:9,layout_epoch:q.layout_epoch,baseline_revision:q.baseline_revision};
        assert!(h.issue_command(&next,&cmd).unwrap().is_some());assert!(h.issue(&a,&q,"first").is_err());
    }
}
