// Fixture-only actual shell routing and retained entity checks. No trusted input,
// READY, source identity, host cleanup claim, or runtime registration is supplied.
use super::*;

#[gpui_kit::test]
fn measurement_shell_handoff_follows_actual_visible_route_and_retained_chat(
    cx: &mut TestAppContext,
) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, _, _| {
        assert!(shell.measurement_workspace_fixture().is_err());
        shell.route("code", window, cx).expect("real Code route");
        let workspace = shell
            .measurement_workspace_fixture()
            .expect("visible retained Code workspace");
        workspace.update(cx, |workspace, _| {
            assert!(
                workspace.measurement_chat_fixture().is_err(),
                "Projects is initially selected"
            );
        });
        workspace.update(cx, |workspace, cx| {
            workspace.measurement_select_chat_fixture(window, cx)
        });
        let chat = workspace
            .read(cx)
            .measurement_chat_fixture()
            .expect("actual visible Chat entity");
        let first = chat.entity_id();
        workspace.update(cx, |workspace, cx| {
            workspace.measurement_select_projects_fixture(window, cx)
        });
        assert!(
            workspace.read(cx).measurement_chat_fixture().is_err(),
            "hidden Chat cannot authorize observation"
        );
        workspace.update(cx, |workspace, cx| {
            workspace.measurement_select_chat_fixture(window, cx)
        });
        assert_eq!(
            workspace
                .read(cx)
                .measurement_chat_fixture()
                .unwrap()
                .entity_id(),
            first,
            "reuse the existing Chat entity"
        );
        shell.route("work", window, cx).expect("leave Code route");
        assert!(
            shell.measurement_workspace_fixture().is_err(),
            "hidden workspace cannot authorize observation"
        );
        shell
            .route("code", window, cx)
            .expect("return to Code route");
        let returned = shell
            .measurement_workspace_fixture()
            .expect("retained Code workspace");
        assert_eq!(returned.entity_id(), workspace.entity_id());
        assert_eq!(
            returned
                .read(cx)
                .measurement_chat_fixture()
                .unwrap()
                .entity_id(),
            first
        );
    });
}

use crate::continuation_measurement_contract::{
    TrustedMeasurementBinding, ValidatedMeasurementPlan,
};
use crate::continuation_measurement_ledger::{MeasurementLedger, PhaseOwner};
use crate::continuation_measurement_runtime::MeasurementRunOwner;
use crate::continuation_measurement_transport::{MeasurementTransport, PhaseBinding};
use serde_json::Value;
use sha2::{Digest, Sha256};
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn plan(id: &str) -> ValidatedMeasurementPlan {
    let values: Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json"))
    .unwrap();
    let text = values["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap()["canonicalPlan"]
        .as_str()
        .unwrap();
    let trust = TrustedMeasurementBinding {
        session_id: "20261109-0000-4000-8000-000000000001".into(),
        target: "native".into(),
        source_sha256: "a".repeat(64),
        artifact_sha256: "b".repeat(64),
        corpus_sha256: "c".repeat(64),
        preparation_sha256: "d".repeat(64),
        plan_sha256: hash(text.as_bytes()),
    };
    ValidatedMeasurementPlan::parse(text.as_bytes(), &trust).unwrap()
}
fn binding(p: &ValidatedMeasurementPlan) -> PhaseBinding {
    PhaseBinding {
        contract_id: "continuation-measurement-v3-contract-2".into(),
        contract_sha256: "8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e".into(),
        source_policy_id: "code-source-v3-guard4-cadence250-policy-1".into(),
        source_policy_sha256: "f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3"
            .into(),
        session_id: "20261109-0000-4000-8000-000000000001".into(),
        target: "native".into(),
        phase_id: "synthetic-phase".into(),
        plan_sha256: p.plan_sha256().into(),
        plan_file_sha256: "994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063".into(),
        source_owner_id: "synthetic-source".into(),
        source_generation: "synthetic-source-generation".into(),
        source_pid: 6712,
        app_owner_id: "synthetic-app".into(),
        app_generation: "synthetic-app-generation".into(),
        app_pid: 456,
        app_created_at: "2026-11-10T00:00:00.000Z".into(),
    }
}

struct OwnerGuard(Rc<RefCell<MeasurementRunOwner>>);
impl Drop for OwnerGuard {
    fn drop(&mut self) {
        self.0.borrow_mut().finish_fixture();
    }
}

#[gpui_kit::test]
fn measurement_shell_retains_same_owner_and_original_profile_lease(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, folder| {
        shell.route("code", window, cx).unwrap();
        let plan = plan("full120s-code-active120");
        let transport =
            MeasurementTransport::synthetic(profile.clone(), plan.clone(), binding(&plan)).unwrap();
        let ledger = MeasurementLedger::new(
            plan,
            PhaseOwner {
                id: "synthetic-app".into(),
                generation: "synthetic-app-generation".into(),
                phase_id: "synthetic-phase".into(),
            },
            0,
        )
        .unwrap();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_fixture(
            profile.clone(),
            transport,
            ledger,
            std::time::Instant::now(),
        )));
        // Bounded best-effort teardown on panic; independent outer Job supplies containment.
        let guard = OwnerGuard(owner.clone());
        let before = Rc::strong_count(&owner);
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .expect("retain the actual owner");
        assert_eq!(
            Rc::strong_count(&owner),
            before + 1,
            "shell retains the exact owner"
        );
        assert!(
            shell
                .measurement_attach_owner_fixture(owner.clone())
                .is_err(),
            "duplicate attachment must not reset the owner"
        );
        assert_eq!(Rc::strong_count(&owner), before + 1);
        assert!(
            musebench_platform::profile::PilotProfile::open(folder, &folder.join("profiles/run"))
                .is_err(),
            "original profile remains exclusively held"
        );
        shell.route("work", window, cx).unwrap();
        assert_eq!(
            Rc::strong_count(&owner),
            before + 1,
            "leaving Code cannot drop the live owner"
        );
        // Guard outlives every assertion; test fixture host keeps the same profile Arc.
        drop(guard);
    });
}

// Controlled Personal service, actual retained shell and PersonalRuntime entity;
// no fixture source, native WebView, OS input or phase receipt is asserted.
#[gpui_kit::test]
fn mixed_shell_resolves_same_personal_owner_and_gates_hidden_action(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let (service, _endpoint) = crate::personal_service::channel_with_budget("work-route-fixture".into(), crate::shared_budget::SharedBudget::new());
        let actual = cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(), service, "continuation-fixture".into(), window, cx));
        let actual_id = actual.entity_id();
        shell.attach("library", NativeSurface { view: actual.into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        assert!(shell.measurement_mixed_personal(true).is_err(), "hidden action route cannot authorize input or paint");
        assert_eq!(shell.measurement_mixed_personal(false).expect("hidden source preparation resolves retained owner").entity_id(), actual_id);
        shell.route("library", window, cx).unwrap();
        assert_eq!(shell.measurement_mixed_personal(true).expect("visible exact owner resolves").entity_id(), actual_id);
        shell.route("work", window, cx).unwrap();
        assert!(shell.measurement_mixed_personal(true).is_err());
        assert_eq!(shell.measurement_mixed_personal(false).unwrap().entity_id(), actual_id, "route switch retains the original owner");
    });
}
#[gpui_kit::test]
fn mixed_shell_rejects_wrong_personal_entity_even_with_owner_label(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, _, _, _, _, _, _, _| {
        shell.attach("library", NativeSurface { view: shell.work.clone().into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        assert!(shell.measurement_mixed_personal(false).is_err(), "owner label cannot substitute for the actual entity");
    });
}

// The synthetic local phase carries no native-ready, source, paint or input authority.
#[gpui_kit::test]
fn mixed_shell_attaches_exact_root_owner_once_and_rejects_replacement(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, _, _, _, _, _, profile, _| {
        let make_owner = || {
            let p = plan("full120s-mixed-edit-personal120");
            let ledger = MeasurementLedger::new(p, PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
            Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, std::time::Instant::now()).expect("local owner fixture")))
        };
        let owner = make_owner(); let foreign = make_owner();
        assert!(shell.measurement_attach_mixed_owner(owner.clone()).is_err(), "a missing root cannot authorize attachment");
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for LocalRootGuard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let _guard = LocalRootGuard(root.clone()); // release even on the intentional RED panic
        shell.bindings.measurement_root = Some(root.clone());
        assert!(shell.measurement_attach_mixed_owner(foreign).is_err(), "foreign owner cannot replace the root owner");
        shell.measurement_attach_mixed_owner(owner.clone()).expect("attach exact root owner");
        assert!(Rc::ptr_eq(shell.measurement_owner.as_ref().unwrap(), &owner));
        assert!(shell.measurement_attach_mixed_owner(owner.clone()).is_err(), "attachment is one-use");
        assert!(Rc::ptr_eq(shell.measurement_owner.as_ref().unwrap(), &owner));
        assert!(root.borrow_mut().retire().unwrap(), "the controlled local source owns no guarded worker");
    });
}

#[gpui_kit::test]
fn mixed_shell_prepares_actual_personal_owner_on_same_retained_root(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let p = plan("full120s-mixed-edit-personal120");
        let ledger = MeasurementLedger::new(p, PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let origin = std::time::Instant::now();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, origin).expect("local owner fixture")));
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for LocalRootGuard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let _guard = LocalRootGuard(root.clone()); shell.bindings.measurement_root = Some(root.clone());
        shell.measurement_attach_mixed_owner(owner.clone()).expect("same retained owner");
        let (service, _endpoint) = crate::personal_service::channel_with_budget("work-route-fixture".into(), crate::shared_budget::SharedBudget::new());
        let actual = cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(), service, "continuation-fixture".into(), window, cx));
        let actual_id = actual.entity_id();
        shell.attach("library", NativeSurface { view: actual.clone().into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        let before = actual.read(cx).measurement_destination_preparation_calls_fixture();
        let source_before = actual.read(cx).measurement_preparation_calls_fixture();
        assert!(!shell.measurement_mixed_prepare(std::time::Instant::now(), cx).expect("actual unprepared owner remains pending"));
        assert_eq!(actual.read(cx).measurement_destination_preparation_calls_fixture(), before + 1, "shell first calls destination preparation on the actual retained Personal owner");
        assert_eq!(actual.read(cx).measurement_preparation_calls_fixture(), source_before, "source reads wait until destinations are prepared");
        assert_eq!(shell.measurement_mixed_personal(false).unwrap().entity_id(), actual_id);
        assert_eq!(owner.borrow().ledger_snapshot_fixture().event_count, 0, "preparation cannot mint readiness or phase receipt");
        assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
        assert!(root.borrow_mut().retire().unwrap());
    });
}

// Real WorkDestination constructor and retained shell entity. This exercises
// routing/identity only; it does not claim editor WebView or source proof.
#[gpui_kit::test]
fn mixed_shell_timer_drives_prephase_on_actual_retained_personal_owner(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let p = plan("full120s-mixed-edit-personal120");
        let ledger = MeasurementLedger::new(p, PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let origin = std::time::Instant::now();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, origin).expect("local owner fixture")));
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for LocalRootGuard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let _guard = LocalRootGuard(root.clone()); shell.bindings.measurement_root = Some(root.clone());
        shell.measurement_attach_mixed_owner(owner.clone()).expect("same retained owner");
        let (service, _endpoint) = crate::personal_service::channel_with_budget("work-route-fixture".into(), crate::shared_budget::SharedBudget::new());
        let actual = cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(), service, "continuation-fixture".into(), window, cx));
        let actual_id = actual.entity_id();
        shell.attach("library", NativeSurface { view: actual.clone().into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        let before = actual.read(cx).measurement_destination_preparation_calls_fixture();
        let source_before = actual.read(cx).measurement_preparation_calls_fixture();
        shell.measurement_mixed_tick(std::time::Instant::now(), window, cx).expect("prephase remains pending");
        assert_eq!(actual.read(cx).measurement_destination_preparation_calls_fixture(), before + 1, "shell first calls destination preparation on the actual retained Personal owner");
        assert_eq!(actual.read(cx).measurement_preparation_calls_fixture(), source_before, "source reads wait until destinations are prepared");
        assert_eq!(shell.measurement_mixed_personal(false).unwrap().entity_id(), actual_id);
        assert_eq!(owner.borrow().ledger_snapshot_fixture().event_count, 0, "preparation cannot mint readiness or phase receipt");
        assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
        assert!(root.borrow_mut().retire().unwrap());
    });
}

// Real WorkDestination constructor and retained shell entity. This exercises
// routing/identity only; it does not claim editor WebView or source proof.
#[gpui_kit::test]
fn mixed_shell_timer_attaches_only_the_root_retained_owner(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let p = plan("full120s-mixed-edit-personal120");
        let ledger = MeasurementLedger::new(p, PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let origin = std::time::Instant::now();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, origin).expect("local owner fixture")));
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for LocalRootGuard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let _guard = LocalRootGuard(root.clone()); shell.bindings.measurement_root = Some(root.clone());
        assert!(shell.measurement_owner.is_none(), "shell starts unattached");
        let (service, _endpoint) = crate::personal_service::channel_with_budget("work-route-fixture".into(), crate::shared_budget::SharedBudget::new());
        let actual = cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(), service, "continuation-fixture".into(), window, cx));
        let actual_id = actual.entity_id();
        shell.attach("library", NativeSurface { view: actual.clone().into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        let before = actual.read(cx).measurement_destination_preparation_calls_fixture();
        let source_before = actual.read(cx).measurement_preparation_calls_fixture();
        shell.measurement_mixed_tick(std::time::Instant::now(), window, cx).expect("prephase remains pending");
        assert!(Rc::ptr_eq(shell.measurement_owner.as_ref().expect("root owner automatically attached"), &owner));
        assert_eq!(actual.read(cx).measurement_destination_preparation_calls_fixture(), before + 1, "shell first calls destination preparation on the actual retained Personal owner");
        assert_eq!(actual.read(cx).measurement_preparation_calls_fixture(), source_before, "source reads wait until destinations are prepared");
        assert_eq!(shell.measurement_mixed_personal(false).unwrap().entity_id(), actual_id);
        assert_eq!(owner.borrow().ledger_snapshot_fixture().event_count, 0, "preparation cannot mint readiness or phase receipt");
        assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
        assert!(root.borrow_mut().retire().unwrap());
    });
}

// Real WorkDestination constructor and retained shell entity. This exercises
// routing/identity only; it does not claim editor WebView or source proof.
#[gpui_kit::test]
fn mixed_shell_resolves_same_actual_work_editor_and_gates_hidden_route(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let p = plan("full120s-mixed-edit-personal120");
        let ledger = MeasurementLedger::new(p, PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, std::time::Instant::now()).expect("local owner fixture")));
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for LocalRootGuard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let _guard = LocalRootGuard(root.clone()); shell.bindings.measurement_root = Some(root.clone());
        shell.measurement_attach_mixed_owner(owner).expect("attach exact run owner");
        let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
        shell.bindings.work_navigation = Some(crate::work_destination::measurement_test_constructor(profile.clone(), "work-route-fixture".into(), bundle, shell.bindings.lifecycle.clone()));
        let item = "20261106-0000-4000-8000-000000000004".to_string();
        shell.work_navigation(WorkNavigation::OpenEditor(item.clone()), window, cx);
        let attached = shell.attached.get("workDestination").unwrap_or_else(|| panic!("real Work destination not attached: {}", shell.status));
        let actual = attached.view.clone().downcast::<crate::work_destination::WorkDestination>().expect("real Work destination entity");
        let actual_id = actual.entity_id();
        let resolved = shell.measurement_mixed_work(cx).expect("visible retained editor resolves");
        assert_eq!(resolved.entity_id(), actual_id);
        assert_eq!(resolved.read(cx).measurement_editor_item().as_deref(), Some(item.as_str()));
        shell.route("work", window, cx).unwrap();
        assert!(shell.measurement_mixed_work(cx).is_err(), "hidden editor cannot authorize action or paint");
        shell.route("workDestination", window, cx).unwrap();
        assert_eq!(shell.measurement_mixed_work(cx).unwrap().entity_id(), actual_id, "return reuses the single retained owner");
        actual.update(cx, |owner, _| owner.measurement_replace_item_fixture("other-retained-item".into()));
        assert!(shell.measurement_mixed_work(cx).is_err(), "changed item cannot replace the originally bound editor");
    });
}
#[gpui_kit::test]
fn mixed_shell_rejects_wrong_work_entity_even_with_owner_label(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, _, cx, _, _, _, _, _| {
        shell.attach("workDestination", NativeSurface { view: shell.work.clone().into(), owner_id: "native-work-not-an-editor".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        shell.route = "workDestination".into();
        assert!(shell.measurement_mixed_work(cx).is_err(), "label cannot substitute for actual WorkDestination");
    });
}

// Actual shell/retained Personal owner, controlled listener and paint. No OS or WebView proof.
#[gpui_kit::test]
fn mixed_operator_handoff_uses_same_real_owner_once_without_admitting_receipt(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let pre = std::time::Instant::now().checked_sub(std::time::Duration::from_millis(12_002)).unwrap();
        let ledger = MeasurementLedger::new(plan("full120s-mixed-edit-personal120"), PhaseOwner { id:"synthetic-app".into(), generation:"synthetic-app-generation".into(), phase_id:"synthetic-phase".into() }, 0).unwrap();
        let owner=Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(),ledger,pre).unwrap()));
        let root=Rc::new(RefCell::new(crate::MeasurementRoot::default()));root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);impl Drop for LocalRootGuard {fn drop(&mut self){let _=self.0.borrow_mut().retire();}}
        let _guard=LocalRootGuard(root.clone());shell.bindings.measurement_root=Some(root.clone());shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        let (service,_endpoint)=crate::personal_service::channel_with_budget("fix1".into(),crate::shared_budget::SharedBudget::new());
        let personal=cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(),service,"continuation-fixture".into(),window,cx));
        shell.attach("library",NativeSurface { view:personal.clone().into(),owner_id:"personal-library".into(),close:Rc::new(|_,_,_|None) }).unwrap();shell.route("library",window,cx).unwrap();shell.window_visible=true;
        let (mut active, action)=crate::personal_runtime::measurement_operator_ledger_fixture();
        personal.update(cx,|actual,_| actual.measurement_seed_operator_fixture(&action,&mut active));
        let before=active.snapshot().actions_completed;owner.borrow_mut().measurement_seed_running_input_fixture(active);
        shell.observation.current=Some(serde_json::json!({"selection":{}}));shell.control.publish_revision(shell.observation.revision);
        let inspect=|shell: &mut ContinuationShell, window: &mut Window, cx: &mut Context<ContinuationShell>, id: &str| {
            // Controlled cached inspection: route() revokes it; this is not a paint witness.
            shell.observation.current=Some(serde_json::json!({"selection":{}}));shell.control.publish_revision(shell.observation.revision);
            let pending=shell.control.submit(SemanticRequest { request_id:id.into(),window_generation:shell.identity.generation.clone(),expected_revision:shell.observation.revision,deadline_ms:now_ms()+6000,operation:SemanticOperation::InspectUi,args:SemanticArgs::Empty(EmptyArgs {}) }).unwrap();
            let call=shell.requests.try_claim(shell.observation.revision,now_ms()).unwrap();shell.dispatch(call,window,cx);pending.wait().unwrap().value
        };
        shell.route("work",window,cx).unwrap();let hidden=inspect(shell,window,cx,"instruction-hidden");assert!(hidden.get("measurementInput").is_none(),"hidden Personal route cannot expose input");shell.route("library",window,cx).unwrap();shell.window_visible=true;
        let first=inspect(shell,window,cx,"instruction-first");assert_eq!(first["measurementInput"]["actionId"],action.id);assert_eq!(first["measurementInput"]["kind"],"personal-type");assert_eq!(first["measurementInput"]["text"],action.operation.input_text().unwrap());
        let second=inspect(shell,window,cx,"instruction-repeat");assert!(second.get("measurementInput").is_none(),"discarded instruction cannot be reissued");
        assert_eq!(owner.borrow().ledger_snapshot_fixture().actions_completed,before,"inspection never admits a receipt");
        shell.measurement_owner=None;assert!(root.borrow_mut().retire().unwrap());
    });
}

// Controlled host data, actual shell and CodeContext. No trusted input or native paint claim.
#[gpui_kit::test]
fn mixed_shell_startup_calls_the_actual_retained_chat_owner(cx: &mut TestAppContext) {
    use crate::code_service::{CodeCommand, CodeServiceHandle};
    use musebench_core::{code_protocol::*, code_state::*, model::*};
    use std::time::{Duration, Instant};
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let mut service = CodeServiceHandle::new(shell.host.clone(), "work-route-fixture".into());
        let mut send = |operation: CodeOperation, target: Option<Target>| -> CodeResponse {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match service.send(CodeCommand { selection_epoch: 0, target: target.clone(), operation: operation.clone() }) {
                    Ok(()) => break,
                    Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => panic!("fixture admission failed: {error:?}"),
                }
            }
            loop {
                for event in service.poll() { if let CodeEvent::Completed { result, .. } = event { return *result.unwrap(); } }
                assert!(Instant::now() < deadline, "fixture response timeout");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let snapshot = |response: CodeResponse| match response.result.unwrap() { CodeResult::CodeSnapshot(CodeData::Inline(s)) => s, _ => panic!("fixture snapshot") };
        let initial = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let created = send(CodeOperation::CodeProjectCreate(CodeProjectCreateParams { target: initial.active, expected: CodeProjectCreateParamsExpected { selection: initial.selection }, name: "Mixed startup fixture".into(), goals: "Fixture".into(), context: String::new() }), None);
        assert!(matches!(created.result, Some(CodeResult::CodeProjectCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        let selected = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let target = selected.active.clone();
        let created = send(CodeOperation::CodeTaskCreate(CodeTaskCreateParams { target: target.clone(), expected: CodeProjectCreateParamsExpected { selection: selected.selection }, request: "Mixed local task".into(), mode: CodeTaskCreateParamsMode::Manual, run_options: None }), target);
        assert!(matches!(created.result, Some(CodeResult::CodeTaskCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        drop(send); drop(service);
        let ledger = MeasurementLedger::new(plan("full120s-mixed-edit-personal120"), PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, Instant::now()).unwrap()));
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        struct Guard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for Guard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let _guard = Guard(root.clone()); shell.bindings.measurement_root = Some(root);
        shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        shell.route("code", window, cx).unwrap();
        let workspace = shell.measurement_workspace().unwrap();
        workspace.update(cx, |workspace, cx| workspace.measurement_select_chat_fixture(window, cx));
        let chat = workspace.read(cx).measurement_chat().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if chat.update(cx, |chat, cx| chat.measurement_startup_poll_fixture(window, cx)) { break; }
            assert!(Instant::now() < deadline, "actual Chat did not settle");
            std::thread::sleep(Duration::from_millis(5));
        }
        let focus = shell.measurement_startup_focus_instruction(Instant::now(), window, cx).expect("same-owner focus guidance").expect("unfocused actual composer");
        assert_eq!(focus["kind"], "startup-focus");
        assert_eq!(focus["accessibilityId"], "code.chat.composer");
        assert_eq!(focus["viewId"], format!("code-composer-{}", chat.read(cx).measurement_startup_composer_id_fixture().expect("actual composer")));
        chat.update(cx, |chat, cx| chat.measurement_startup_focus_fixture(window, cx));
        assert!(shell.measurement_startup_instruction(Instant::now(), window, cx).expect("actual owner startup route").is_none(), "initial arm needs a later paint");
        assert!(chat.read(cx).measurement_startup_attached_fixture(), "the retained actual Chat must receive startup attachment");
        assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
    });
}
// Controlled local owner; an unavailable startup directive must not block ordinary inspection.
fn mixed_inspection_without_startup_case(cx: &mut TestAppContext, running: bool) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let pre=std::time::Instant::now();
        let ledger=MeasurementLedger::new(plan("full120s-mixed-edit-personal120"),PhaseOwner{id:"synthetic-app".into(),generation:"synthetic-app-generation".into(),phase_id:"synthetic-phase".into()},0).unwrap();
        let owner=Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(),ledger,pre).unwrap()));
        let root=Rc::new(RefCell::new(crate::MeasurementRoot::default()));root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);impl Drop for LocalRootGuard{fn drop(&mut self){let _=self.0.borrow_mut().retire();}}
        let _guard=LocalRootGuard(root.clone());shell.bindings.measurement_root=Some(root.clone());shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        shell.route("code",window,cx).unwrap();shell.window_visible=true;
        let inspect=|shell:&mut ContinuationShell,window:&mut Window,cx:&mut Context<ContinuationShell>,id:&str|{
            shell.observation.current=Some(serde_json::json!({"selection":{}}));shell.control.publish_revision(shell.observation.revision);
            let pending=shell.control.submit(SemanticRequest{request_id:id.into(),window_generation:shell.identity.generation.clone(),expected_revision:shell.observation.revision,deadline_ms:now_ms()+6000,operation:SemanticOperation::InspectUi,args:SemanticArgs::Empty(EmptyArgs{})}).unwrap();
            let call=shell.requests.try_claim(shell.observation.revision,now_ms()).unwrap();shell.dispatch(call,window,cx);pending.wait().expect("ordinary inspection remains available").value
        };
        if running { let (ledger,_)=crate::personal_runtime::measurement_operator_ledger_fixture();owner.borrow_mut().measurement_seed_running_input_fixture(ledger); }
        assert!(inspect(shell,window,cx,if running {"startup-after"} else {"startup-before"}).get("measurementInput").is_none());
        shell.measurement_owner=None;assert!(root.borrow_mut().retire().unwrap());
    });
}

#[gpui_kit::test]
fn mixed_inspection_available_before_origin_without_startup(cx: &mut TestAppContext) { mixed_inspection_without_startup_case(cx,false); }
#[gpui_kit::test]
fn mixed_inspection_available_after_origin_without_startup(cx: &mut TestAppContext) { mixed_inspection_without_startup_case(cx,true); }


// Real retained WorkDestination and ledger; focus callback outcomes are controlled,
// not native WebView focus, trusted input or presentation evidence.
fn mixed_work_operator_inspection_case(cx: &mut TestAppContext, matching: bool) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let pre=std::time::Instant::now().checked_sub(std::time::Duration::from_millis(2002)).unwrap();
        let waiting=MeasurementLedger::new(plan("full120s-mixed-edit-personal120"),PhaseOwner{id:"synthetic-app".into(),generation:"synthetic-app-generation".into(),phase_id:"synthetic-phase".into()},0).unwrap();
        let owner=Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(),waiting,pre).unwrap()));
        let root=Rc::new(RefCell::new(crate::MeasurementRoot::default()));root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);impl Drop for LocalRootGuard{fn drop(&mut self){let _=self.0.borrow_mut().retire();}}
        let _guard=LocalRootGuard(root.clone());shell.bindings.measurement_root=Some(root.clone());shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        let bundle=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
        shell.bindings.work_navigation=Some(crate::work_destination::measurement_test_constructor(profile.clone(),"work-route-fixture".into(),bundle,shell.bindings.lifecycle.clone()));
        let item="20261106-0000-4000-8000-000000000004";shell.work_navigation(WorkNavigation::OpenEditor(item.into()),window,cx);
        let work=shell.measurement_mixed_work(cx).expect("actual retained Work editor");
        let (ledger,action,request)=crate::work_destination::receipt_tests::operator_ledger_fixture(item);let before=ledger.snapshot().actions_completed;
        work.update(cx,|actual,_| actual.measurement_seed_operator_fixture(&action,request.clone(),vec![None,Some(matching)]));
        owner.borrow_mut().measurement_seed_running_input_fixture(ledger);shell.window_visible=true;
        let inspect=|shell:&mut ContinuationShell,window:&mut Window,cx:&mut Context<ContinuationShell>,id:&str|{
            shell.observation.current=Some(serde_json::json!({"selection":{}}));shell.control.publish_revision(shell.observation.revision);
            let pending=shell.control.submit(SemanticRequest{request_id:id.into(),window_generation:shell.identity.generation.clone(),expected_revision:shell.observation.revision,deadline_ms:now_ms()+6000,operation:SemanticOperation::InspectUi,args:SemanticArgs::Empty(EmptyArgs{})}).unwrap();
            let call=shell.requests.try_claim(shell.observation.revision,now_ms()).unwrap();shell.dispatch(call,window,cx);pending.wait().expect("ordinary inspection available").value
        };
        assert!(inspect(shell,window,cx,"work-pending").get("measurementInput").is_none(),"pending focus callback cannot yield instruction");
        let second=inspect(shell,window,cx,"work-result");
        if matching {assert_eq!(second["measurementInput"]["actionId"],action.id);assert_eq!(second["measurementInput"]["inputSerial"],request.input_serial);assert_eq!(second["measurementInput"]["text"],action.operation.input_text().unwrap());} else {assert!(second.get("measurementInput").is_none(),"mismatched focus/paint cannot yield instruction");}
        assert!(inspect(shell,window,cx,"work-repeat").get("measurementInput").is_none(),"owner take must not reissue");
        assert_eq!(owner.borrow().ledger_snapshot_fixture().actions_completed,before,"operator inspection cannot admit a receipt");
        shell.measurement_owner=None;
        let retirement = root.borrow_mut().retire();
        if matching { assert!(retirement.unwrap()); } else { assert_eq!(retirement.unwrap_err(), "measurement outcome unresolved"); }
    });
}
#[gpui_kit::test]
fn mixed_work_inspection_waits_for_matching_callback_and_delivers_once(cx: &mut TestAppContext){mixed_work_operator_inspection_case(cx,true);}
#[gpui_kit::test]
fn mixed_work_inspection_rejects_mismatched_focus_or_paint(cx: &mut TestAppContext){mixed_work_operator_inspection_case(cx,false);}

// Scheduling order against a real ledger; callbacks below are controlled, not native owner proof.
#[::core::prelude::v1::test]
fn mixed_scheduler_attempts_activity_before_the_due_canonical_action() {
    use crate::continuation_measurement_ledger::{Observation, PhaseAdmission, ReadyReceipt, StartReceipt, ViewIdentity};
    let mut ledger = MeasurementLedger::new(plan("full120s-mixed-edit-personal120"), PhaseOwner { id: "owner".into(), generation: "generation".into(), phase_id: "phase".into() }, 0).unwrap();
    let observation = |ledger: &MeasurementLedger, sequence| Observation { binding: ledger.binding(), observation_id: format!("schedule-{sequence}"), sequence, unknown: false, receipt_sha256: "e".repeat(64) };
    let view = ViewIdentity { id: "fixture-view".into(), epoch: 1 };
    ledger.admit_ready(1, ReadyReceipt { observation: observation(&ledger,1), view, trusted: true, committed: true, visible: true, focused: true, editable: true }).unwrap();
    ledger.start_phase(2, StartReceipt { observation: observation(&ledger,2), admission: PhaseAdmission::PreparedLocal }).unwrap();
    let order = RefCell::new(Vec::new());
    let progressed = ContinuationShell::measurement_schedule_step(2, &mut ledger, |_, _, step| {
        match step {
            MixedScheduleStep::Activity => order.borrow_mut().push("activity"),
            MixedScheduleStep::Action(action) => { order.borrow_mut().push("action"); assert_eq!(action.operation, crate::continuation_measurement_contract::MeasurementOperation::EditorOpen); }
        }
        Ok(false)
    }).expect("canonical step");
    assert!(!progressed);
    assert_eq!(&*order.borrow(), &["activity", "action"]);
    assert_eq!(ledger.snapshot().actions_completed, 0);
}

#[::core::prelude::v1::test]
fn mixed_scheduler_never_admits_an_action_after_activity_error() {
    let mut ledger = MeasurementLedger::new(plan("full120s-mixed-edit-personal120"), PhaseOwner { id: "owner".into(), generation: "generation".into(), phase_id: "phase".into() }, 0).unwrap();
    let called = std::cell::Cell::new(false);
    let result = ContinuationShell::measurement_schedule_step(0, &mut ledger, |_, _, step| match step {
        MixedScheduleStep::Activity => Err("activity unresolved".into()),
        MixedScheduleStep::Action(_) => { called.set(true); Ok(false) },
    });
    assert!(result.is_err()); assert!(!called.get());
}

// Diagnostic errors preserve ordinary read-only inspection and expose no instruction.
#[gpui_kit::test]
fn mixed_inspection_reports_unavailable_on_owner_mismatch_without_input(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell,window,cx,_,_,_,profile,_| {
        let ledger=MeasurementLedger::new(plan("full120s-mixed-edit-personal120"),PhaseOwner{id:"synthetic-app".into(),generation:"synthetic-app-generation".into(),phase_id:"synthetic-phase".into()},0).unwrap();
        let owner=Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(),ledger,std::time::Instant::now()).unwrap()));
        let root=Rc::new(RefCell::new(crate::MeasurementRoot::default()));root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);impl Drop for LocalRootGuard{fn drop(&mut self){let _=self.0.borrow_mut().retire();}}
        let _guard=LocalRootGuard(root.clone());shell.bindings.measurement_root=Some(root.clone());shell.measurement_attach_mixed_owner(owner).unwrap();
        shell.bindings.measurement_root=Some(Rc::new(RefCell::new(crate::MeasurementRoot::default())));
        shell.observation.current=Some(serde_json::json!({"selection":{"route":"work"}}));shell.control.publish_revision(shell.observation.revision);
        let pending=shell.control.submit(SemanticRequest{request_id:"inspect-owner-mismatch".into(),window_generation:shell.identity.generation.clone(),expected_revision:shell.observation.revision,deadline_ms:now_ms()+6000,operation:SemanticOperation::InspectUi,args:SemanticArgs::Empty(EmptyArgs{})}).unwrap();
        let call=shell.requests.try_claim(shell.observation.revision,now_ms()).unwrap();shell.dispatch(call,window,cx);let result=pending.wait().expect("ordinary inspection stays available").value;
        assert_eq!(result["selection"]["route"],"work");assert_eq!(result["measurementStatus"],"unavailable");assert!(result.get("measurementInput").is_none());
        shell.measurement_owner=None;shell.bindings.measurement_root=Some(root.clone());assert!(root.borrow_mut().retire().unwrap());
    });
}

// Real retained WorkDestination and ledger; focus callback outcomes are controlled,
// not native WebView focus, trusted input or presentation evidence.
fn mixed_work_command_inspection_case(cx: &mut TestAppContext, index: usize, matching: bool) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let elapsed=2 + (index as u64)*2000; let pre=std::time::Instant::now().checked_sub(std::time::Duration::from_millis(elapsed)).unwrap();
        let waiting=MeasurementLedger::new(plan("full120s-mixed-edit-personal120"),PhaseOwner{id:"synthetic-app".into(),generation:"synthetic-app-generation".into(),phase_id:"synthetic-phase".into()},0).unwrap();
        let owner=Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(),waiting,pre).unwrap()));
        let root=Rc::new(RefCell::new(crate::MeasurementRoot::default()));root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);impl Drop for LocalRootGuard{fn drop(&mut self){let _=self.0.borrow_mut().retire();}}
        let _guard=LocalRootGuard(root.clone());shell.bindings.measurement_root=Some(root.clone());shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        let bundle=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
        shell.bindings.work_navigation=Some(crate::work_destination::measurement_test_constructor(profile.clone(),"work-route-fixture".into(),bundle,shell.bindings.lifecycle.clone()));
        let item="20261106-0000-4000-8000-000000000004";shell.work_navigation(WorkNavigation::OpenEditor(item.into()),window,cx);
        let work=shell.measurement_mixed_work(cx).expect("actual retained Work editor");
        let (ledger,action)=crate::work_destination::receipt_tests::command_operator_ledger_fixture(item,index);let before=ledger.snapshot().actions_completed;
        work.update(cx,|actual,_| actual.measurement_seed_command_operator_fixture(&action,vec![None,None,Some(matching)]));
        owner.borrow_mut().measurement_seed_running_input_fixture(ledger);shell.window_visible=true;
        let inspect=|shell:&mut ContinuationShell,window:&mut Window,cx:&mut Context<ContinuationShell>,id:&str|{
            shell.observation.current=Some(serde_json::json!({"selection":{}}));shell.control.publish_revision(shell.observation.revision);
            let pending=shell.control.submit(SemanticRequest{request_id:id.into(),window_generation:shell.identity.generation.clone(),expected_revision:shell.observation.revision,deadline_ms:now_ms()+6000,operation:SemanticOperation::InspectUi,args:SemanticArgs::Empty(EmptyArgs{})}).unwrap();
            let call=shell.requests.try_claim(shell.observation.revision,now_ms()).unwrap();shell.dispatch(call,window,cx);pending.wait().expect("ordinary inspection available").value
        };
        assert!(inspect(shell,window,cx,"work-pending").get("measurementInput").is_none(),"pending focus callback cannot yield instruction");
        assert!(inspect(shell,window,cx,"command-armed").get("measurementInput").is_none(),"second pending poll cannot yield instruction");
        let second=inspect(shell,window,cx,"work-result");
        if matching {assert_eq!(second["measurementInput"]["actionId"],action.id);assert!(second["measurementInput"]["commandSerial"].as_u64().unwrap_or(0)>0);assert_eq!(second["measurementInput"]["kind"],match index {2=>"editor-undo",3=>"editor-redo",_=>"editor-save"});} else {assert!(second.get("measurementInput").is_none(),"mismatched focus/paint cannot yield instruction");}
        assert!(inspect(shell,window,cx,"work-repeat").get("measurementInput").is_none(),"owner take must not reissue");
        assert_eq!(owner.borrow().ledger_snapshot_fixture().actions_completed,before,"operator inspection cannot admit a receipt");
        shell.measurement_owner=None;
        let retirement = root.borrow_mut().retire();
        if matching { assert!(retirement.unwrap()); } else { assert_eq!(retirement.unwrap_err(), "measurement outcome unresolved"); }
    });
}
#[gpui_kit::test]
fn mixed_work_command_undo_waits_and_delivers_once(cx: &mut TestAppContext){mixed_work_command_inspection_case(cx,2,true);}
#[gpui_kit::test]
fn mixed_work_command_redo_waits_and_delivers_once(cx: &mut TestAppContext){mixed_work_command_inspection_case(cx,3,true);}
#[gpui_kit::test]
fn mixed_work_command_save_waits_and_delivers_once(cx: &mut TestAppContext){mixed_work_command_inspection_case(cx,4,true);}
#[gpui_kit::test]
fn mixed_work_command_rejects_mismatched_owner_or_paint(cx: &mut TestAppContext){mixed_work_command_inspection_case(cx,2,false);}

fn mixed_work_command_callback_case(cx: &mut TestAppContext, mode: u8) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        let index=2; let elapsed=2 + (index as u64)*2000; let pre=std::time::Instant::now().checked_sub(std::time::Duration::from_millis(elapsed)).unwrap();
        let waiting=MeasurementLedger::new(plan("full120s-mixed-edit-personal120"),PhaseOwner{id:"synthetic-app".into(),generation:"synthetic-app-generation".into(),phase_id:"synthetic-phase".into()},0).unwrap();
        let owner=Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(),waiting,pre).unwrap()));
        let root=Rc::new(RefCell::new(crate::MeasurementRoot::default()));root.borrow_mut().retain(owner.clone()).unwrap();
        struct LocalRootGuard(Rc<RefCell<crate::MeasurementRoot>>);impl Drop for LocalRootGuard{fn drop(&mut self){let _=self.0.borrow_mut().retire();}}
        let _guard=LocalRootGuard(root.clone());shell.bindings.measurement_root=Some(root.clone());shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        let bundle=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
        shell.bindings.work_navigation=Some(crate::work_destination::measurement_test_constructor(profile.clone(),"work-route-fixture".into(),bundle,shell.bindings.lifecycle.clone()));
        let item="20261106-0000-4000-8000-000000000004";shell.work_navigation(WorkNavigation::OpenEditor(item.into()),window,cx);
        let work=shell.measurement_mixed_work(cx).expect("actual retained Work editor");
        let (ledger,action)=crate::work_destination::receipt_tests::command_operator_ledger_fixture(item,index);let before=ledger.snapshot().actions_completed;
        let response=serde_json::json!({"actionId":action.id,"operation":"undo","viewId":"editor-view","epoch":1,"commandSerial":1,"commandIssueGate":true,"commandArmed":true,"commandTrusted":false,"commandPremature":mode==1,"commandActivated":false,"invoked":false});
        let mut activation=response.clone(); activation["commandActivated"]=serde_json::json!(mode==0);
        let outcomes=if mode==1 { vec![Some(response)] } else { vec![None,Some(response),None,Some(activation)] };
        work.update(cx,|actual,_| actual.measurement_seed_command_callback_fixture(&action,outcomes));
        owner.borrow_mut().measurement_seed_running_input_fixture(ledger);shell.window_visible=true;
        let inspect=|shell:&mut ContinuationShell,window:&mut Window,cx:&mut Context<ContinuationShell>,id:&str|{
            shell.observation.current=Some(serde_json::json!({"selection":{}}));shell.control.publish_revision(shell.observation.revision);
            let pending=shell.control.submit(SemanticRequest{request_id:id.into(),window_generation:shell.identity.generation.clone(),expected_revision:shell.observation.revision,deadline_ms:now_ms()+6000,operation:SemanticOperation::InspectUi,args:SemanticArgs::Empty(EmptyArgs{})}).unwrap();
            let call=shell.requests.try_claim(shell.observation.revision,now_ms()).unwrap();shell.dispatch(call,window,cx);pending.wait().expect("ordinary inspection available").value
        };
        if mode==1 {
            let value=inspect(shell,window,cx,"command-premature");
            assert!(value.get("measurementInput").is_none(),"premature trusted event cannot issue directive");
            assert_eq!(value["measurementStatus"],"unavailable");
        } else {
            assert!(inspect(shell,window,cx,"command-before-arm").get("measurementInput").is_none());
            assert!(inspect(shell,window,cx,"command-arm-ack").get("measurementInput").is_none(),"arm alone is not activation");
            assert!(inspect(shell,window,cx,"command-activation-pending").get("measurementInput").is_none());
            let ready=inspect(shell,window,cx,"command-activation-ack");
            if mode==2 { assert!(ready.get("measurementInput").is_none()); assert_eq!(ready["measurementStatus"],"unavailable"); }
            else { assert_eq!(ready["measurementInput"]["actionId"],action.id); assert_eq!(ready["measurementInput"]["commandSerial"],1); assert_eq!(ready["measurementInput"]["kind"],"editor-undo"); }
        }
        assert!(inspect(shell,window,cx,"command-repeat").get("measurementInput").is_none());
        assert_eq!(owner.borrow().ledger_snapshot_fixture().actions_completed,before,"operator inspection cannot admit a receipt");
        shell.measurement_owner=None;
        let retirement = root.borrow_mut().retire();
        if mode!=0 { assert_eq!(retirement.unwrap_err(), "measurement outcome unresolved"); } else { assert!(retirement.unwrap()); }
    });
}
#[gpui_kit::test]
fn mixed_work_command_callback_requires_actual_activation_ack(cx: &mut TestAppContext){mixed_work_command_callback_case(cx,0);}
#[gpui_kit::test]
fn mixed_work_command_callback_premature_event_fences_owner(cx: &mut TestAppContext){mixed_work_command_callback_case(cx,1);}
#[gpui_kit::test]
fn mixed_work_command_callback_rejects_stale_activation_ack(cx: &mut TestAppContext){mixed_work_command_callback_case(cx,2);}

// Actual retained Work owner with controlled source callbacks; not a live WebView proof.
#[gpui_kit::test]
fn mixed_prepared_editor_owner_requires_fresh_exact_source_before_start(cx: &mut TestAppContext) {
    use crate::continuation_measurement_runtime::PreparedEditorTarget;
    for case in 0..12 {
        with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
            let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
            shell.bindings.work_navigation = Some(crate::work_destination::measurement_test_constructor(profile.clone(), "work-route-fixture".into(), bundle, shell.bindings.lifecycle.clone()));
            let item = "20261106-0000-4000-8000-000000000000".to_string();
            shell.work_navigation(WorkNavigation::OpenEditor(item.clone()), window, cx);
            let work = shell.attached.get("workDestination").expect("actual Work destination").view.clone().downcast::<crate::work_destination::WorkDestination>().unwrap();
            let (mut ledger, _, mut facts) = crate::work_destination::receipt_tests::fixture();
            let action = ledger.due_action(2).unwrap().unwrap();
            facts.item_id = item.clone(); facts.source_id = item.clone(); facts.saved_revision = 0;
            let target = PreparedEditorTarget { item_id: item, kind: "design".into(), revision: 0, document_sha256: facts.document_sha256.clone() };
            let mut source = musebench_core::editor::EditorSource { generation: "work-route-fixture".into(), view_id: facts.view.id.clone(), navigation_epoch: facts.view.epoch, url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(), top_frame: true };
            let mut kind = "design".to_string();
            match case {
                1 => facts.item_id = "foreign-item".into(),
                2 => facts.saved_revision = 1,
                3 => facts.document_sha256 = "f".repeat(64),
                4 => kind = "image".into(),
                5 => facts.dirty = true,
                6 => facts.pending_mutations = 1,
                7 => source.navigation_epoch += 1,
                8 => facts.phase.owner.id = "foreign-owner".into(),
                9 => facts.action_id = "foreign-action".into(),
                10 => source.url = "http://127.0.0.1/foreign".into(),
                11 => source.top_frame = false,
                _ => {}
            }
            let outcome = (facts.clone(), source.clone(), kind.clone());
            work.update(cx, |work, _| work.measurement_seed_prepared_observer_fixture(if case == 0 { vec![None, Some(outcome)] } else { vec![Some(outcome)] }));
            if case == 0 {
                assert!(work.update(cx, |work, cx| work.measurement_prepare_editor_target(&action, ledger.binding(), &target, window, cx)).unwrap().is_none(), "pending observer cannot mint a witness");
                let witness = work.update(cx, |work, cx| work.measurement_prepare_editor_target(&action, ledger.binding(), &target, window, cx)).unwrap().expect("matching source and target");
                assert_eq!(witness.facts().item_id, target.item_id);
                assert_eq!(witness.facts().saved_revision, target.revision);
                assert_eq!(witness.facts().document_sha256, target.document_sha256);
                facts.observer_serial += 1; facts.document_sha256 = "f".repeat(64);
                work.update(cx, |work, _| work.measurement_seed_prepared_observer_fixture(vec![Some((facts, source, kind))]));
                assert!(work.update(cx, |work, cx| work.measurement_prepare_editor_target(&action, ledger.binding(), &target, window, cx)).is_err(), "fresh reobservation detects intervening source change");
            } else {
                assert!(work.update(cx, |work, cx| work.measurement_prepare_editor_target(&action, ledger.binding(), &target, window, cx)).is_err(), "mismatched source case {case}");
            }
            assert_eq!(ledger.snapshot().actions_completed, 0, "prephase source observation cannot complete a ledger action");
        });
    }
}
// Multi-cycle synthetic GPUI input, actual retained shell/Chat; no native physical-input claim.
#[gpui_kit::test]
fn mixed_shell_retained_chat_proof_survives_real_draw_cycles_and_rejects_later_edits(cx: &mut TestAppContext) {
    use crate::code_service::{CodeCommand, CodeServiceHandle};
    use musebench_core::{code_protocol::*, code_state::*, model::*};
    use std::time::{Duration, Instant};
    with_shell_visual_measurement_route_fixture(cx, |visual, shell, profile, _| {
        struct Guard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for Guard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let origin = Instant::now();
        let (chat, owner, _guard) = visual.update(|window, cx| shell.update(cx, |shell, cx| {
        let mut service = CodeServiceHandle::new(shell.host.clone(), "work-route-fixture".into());
        let mut send = |operation: CodeOperation, target: Option<Target>| -> CodeResponse {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match service.send(CodeCommand { selection_epoch: 0, target: target.clone(), operation: operation.clone() }) {
                    Ok(()) => break,
                    Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => panic!("fixture admission failed: {error:?}"),
                }
            }
            loop {
                for event in service.poll() { if let CodeEvent::Completed { result, .. } = event { return *result.unwrap(); } }
                assert!(Instant::now() < deadline, "fixture response timeout");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let snapshot = |response: CodeResponse| match response.result.unwrap() { CodeResult::CodeSnapshot(CodeData::Inline(s)) => s, _ => panic!("fixture snapshot") };
        let initial = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let created = send(CodeOperation::CodeProjectCreate(CodeProjectCreateParams { target: initial.active, expected: CodeProjectCreateParamsExpected { selection: initial.selection }, name: "Mixed startup fixture".into(), goals: "Fixture".into(), context: String::new() }), None);
        assert!(matches!(created.result, Some(CodeResult::CodeProjectCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        let selected = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let target = selected.active.clone();
        let created = send(CodeOperation::CodeTaskCreate(CodeTaskCreateParams { target: target.clone(), expected: CodeProjectCreateParamsExpected { selection: selected.selection }, request: "Mixed local task".into(), mode: CodeTaskCreateParamsMode::Manual, run_options: None }), target);
        assert!(matches!(created.result, Some(CodeResult::CodeTaskCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        drop(send); drop(service);
        let ledger = MeasurementLedger::new(plan("full120s-mixed-edit-personal120"), PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_prepared_local_fixture(profile.clone(), ledger, origin).unwrap()));
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        let guard = Guard(root.clone());
        shell.bindings.measurement_root = Some(root.clone()); shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        shell.route("code", window, cx).unwrap();
        let workspace = shell.measurement_workspace().unwrap(); workspace.update(cx, |workspace, cx| workspace.measurement_select_chat_fixture(window, cx));
        let chat = workspace.read(cx).measurement_chat().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop { if chat.update(cx, |chat, cx| chat.measurement_startup_poll_fixture(window, cx)) { break; } assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(5)); }
        assert!(chat.update(cx, |chat, cx| chat.measurement_startup_focus_fixture(window, cx)));
        (chat, owner, guard)
        }));
        let draw = |visual: &mut gpui_kit::VisualTestContext| { visual.update(|window, _| window.activate_window()); visual.cx.run_until_parked(); visual.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); visual.cx.run_until_parked(); };
        draw(visual);
        visual.update(|window, cx| shell.update(cx, |shell, cx| { assert!(shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap().is_none()); }));
        draw(visual);
        let request = visual.update(|window, cx| shell.update(cx, |shell, cx| shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap()));
        assert!(request.is_none(), "arming needs a subsequent paint");
        draw(visual);
        let request = visual.update(|window, cx| shell.update(cx, |shell, cx| shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap()));
        assert!(request.is_some(), "actual retained Chat becomes armed");
        visual.update(|window, cx| chat.update(cx, |chat, cx| assert!(chat.measurement_startup_input_fixture(crate::continuation_measurement_code::STARTUP_INPUT, window, cx))));
        draw(visual);
        let proof = visual.update(|window, cx| chat.update(cx, |chat, cx| chat.measurement_take_startup_input(window, cx).unwrap())).expect("real handler and later paint mint local input proof");
        assert!(visual.update(|_, cx| chat.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).is_some());
        visual.update(|window, cx| chat.update(cx, |chat, cx| { assert!(chat.measurement_startup_input_fixture("changed", window, cx)); assert!(chat.measurement_startup_input_fixture(crate::continuation_measurement_code::STARTUP_INPUT, window, cx)); }));
        draw(visual);
        assert!(visual.update(|_, cx| chat.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).is_none(), "edit and restore cannot revive retained proof");
        assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
    });
}

// Multi-cycle synthetic GPUI input, actual retained shell/Chat; no native physical-input claim.
#[gpui_kit::test]
fn mixed_shell_actual_owner_joins_code_work_and_three_personal_sources_once(cx: &mut TestAppContext) {
    use crate::code_service::{CodeCommand, CodeServiceHandle};
    use musebench_core::{code_protocol::*, code_state::*, model::*};
    use std::time::{Duration, Instant};
    with_verified_shell_visual_route_fixture(cx, |visual, shell, profile, verified, _| {
        struct Guard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for Guard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let (chat, owner, _guard) = visual.update(|window, cx| shell.update(cx, |shell, cx| {
        let mut service = CodeServiceHandle::new(shell.host.clone(), "work-route-fixture".into());
        let mut send = |operation: CodeOperation, target: Option<Target>| -> CodeResponse {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match service.send(CodeCommand { selection_epoch: 0, target: target.clone(), operation: operation.clone() }) {
                    Ok(()) => break,
                    Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => panic!("fixture admission failed: {error:?}"),
                }
            }
            loop {
                for event in service.poll() { if let CodeEvent::Completed { result, .. } = event { return *result.unwrap(); } }
                assert!(Instant::now() < deadline, "fixture response timeout");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let snapshot = |response: CodeResponse| match response.result.unwrap() { CodeResult::CodeSnapshot(CodeData::Inline(s)) => s, _ => panic!("fixture snapshot") };
        let initial = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let created = send(CodeOperation::CodeProjectCreate(CodeProjectCreateParams { target: initial.active, expected: CodeProjectCreateParamsExpected { selection: initial.selection }, name: "Mixed startup fixture".into(), goals: "Fixture".into(), context: String::new() }), None);
        assert!(matches!(created.result, Some(CodeResult::CodeProjectCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        let selected = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let target = selected.active.clone();
        let created = send(CodeOperation::CodeTaskCreate(CodeTaskCreateParams { target: target.clone(), expected: CodeProjectCreateParamsExpected { selection: selected.selection }, request: "Mixed local task".into(), mode: CodeTaskCreateParamsMode::Manual, run_options: None }), target);
        assert!(matches!(created.result, Some(CodeResult::CodeTaskCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        drop(send); drop(service);
        let owner = verified.clone();
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        let guard = Guard(root.clone());
        shell.bindings.measurement_root = Some(root.clone()); shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        shell.route("code", window, cx).unwrap();
        let workspace = shell.measurement_workspace().unwrap(); workspace.update(cx, |workspace, cx| workspace.measurement_select_chat_fixture(window, cx));
        let chat = workspace.read(cx).measurement_chat().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop { if chat.update(cx, |chat, cx| chat.measurement_startup_poll_fixture(window, cx)) { break; } assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(5)); }
        assert!(chat.update(cx, |chat, cx| chat.measurement_startup_focus_fixture(window, cx)));
        (chat, owner, guard)
        }));
        let draw = |visual: &mut gpui_kit::VisualTestContext| { visual.update(|window, _| window.activate_window()); visual.cx.run_until_parked(); visual.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); visual.cx.run_until_parked(); };
        draw(visual);
        visual.update(|window, cx| shell.update(cx, |shell, cx| { assert!(shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap().is_none()); }));
        draw(visual);
        let request = visual.update(|window, cx| shell.update(cx, |shell, cx| shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap()));
        assert!(request.is_none(), "arming needs a subsequent paint");
        draw(visual);
        let request = visual.update(|window, cx| shell.update(cx, |shell, cx| shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap()));
        assert!(request.is_some(), "actual retained Chat becomes armed");
        visual.update(|window, cx| chat.update(cx, |chat, cx| assert!(chat.measurement_startup_input_fixture(crate::continuation_measurement_code::STARTUP_INPUT, window, cx))));
        draw(visual);
        let proof = visual.update(|window, cx| chat.update(cx, |chat, cx| chat.measurement_take_startup_input(window, cx).unwrap())).expect("real Code handler and later paint");
        visual.update(|window, cx| shell.update(cx, |shell, cx| {
            let (service, endpoint) = crate::personal_service::channel_with_budget("work-route-fixture".into(), crate::shared_budget::SharedBudget::new());
            let personal = cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(), service, "continuation-fixture".into(), window, cx));
            personal.update(cx, |personal, _| personal.measurement_settle_service_fixture(&endpoint));
            shell.attach("library", NativeSurface { view: personal.clone().into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
            let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
            shell.bindings.work_navigation = Some(crate::work_destination::measurement_test_constructor(profile.clone(), "work-route-fixture".into(), bundle, shell.bindings.lifecycle.clone()));
            let (action, phase, target) = owner.borrow_mut().measurement_mixed_editor_preparation(Instant::now()).unwrap();
            shell.route("work", window, cx).unwrap();
            shell.work_navigation(WorkNavigation::OpenEditor(target.item_id.clone()), window, cx);
            let work = shell.attached.get("workDestination").unwrap().view.clone().downcast::<crate::work_destination::WorkDestination>().unwrap();
            let (_, _, mut facts) = crate::work_destination::receipt_tests::fixture();
            facts.phase = phase; facts.action_id = action.id; facts.item_id = target.item_id.clone(); facts.source_id = target.item_id.clone(); facts.saved_revision = target.revision; facts.document_sha256 = target.document_sha256;
            let source = musebench_core::editor::EditorSource { generation: "work-route-fixture".into(), view_id: facts.view.id.clone(), navigation_epoch: facts.view.epoch, url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(), top_frame: true };
            let mut later = facts.clone(); later.observer_serial += 1;
            work.update(cx, |work, _| work.measurement_seed_prepared_observer_fixture(vec![Some((facts, source.clone(), "design".into())), Some((later, source, "design".into()))]));
            shell.measurement_prephase_proof = Some(proof); shell.measurement_prephase_stage = 3;
            shell.measurement_mixed_prephase(Instant::now(), window, cx).unwrap();
            assert_eq!(shell.measurement_prephase_stage, 3, "missing Personal sources must remain pending");
            assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
            personal.update(cx, |personal, _| personal.measurement_seed_documents_fixture());
            shell.measurement_mixed_prephase(Instant::now(), window, cx).unwrap();
            assert_eq!(shell.measurement_prephase_stage, 4, "all three controlled current sources start the same owner");
            let start = owner.borrow().ledger_snapshot_fixture().phase_origin_ms.expect("one origin");
            assert!(shell.measurement_mixed_prephase(Instant::now(), window, cx).is_err(), "startup cannot run twice after origin");
            assert_eq!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms, Some(start), "repeat cannot create another origin");
        }));
    });
}

// Multi-cycle synthetic GPUI input, actual retained shell/Chat; no native physical-input claim.
#[gpui_kit::test]
fn mixed_shell_automatic_prephase_joins_controlled_sources_once(cx: &mut TestAppContext) {
    use crate::code_service::{CodeCommand, CodeServiceHandle};
    use musebench_core::{code_protocol::*, code_state::*, model::*};
    use std::time::{Duration, Instant};
    with_verified_shell_visual_route_fixture(cx, |visual, shell, profile, verified, _| {
        struct Guard(Rc<RefCell<crate::MeasurementRoot>>);
        impl Drop for Guard { fn drop(&mut self) { let _ = self.0.borrow_mut().retire(); } }
        let (chat, owner, _guard) = visual.update(|window, cx| shell.update(cx, |shell, cx| {
        let mut service = CodeServiceHandle::new(shell.host.clone(), "work-route-fixture".into());
        let mut send = |operation: CodeOperation, target: Option<Target>| -> CodeResponse {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match service.send(CodeCommand { selection_epoch: 0, target: target.clone(), operation: operation.clone() }) {
                    Ok(()) => break,
                    Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => panic!("fixture admission failed: {error:?}"),
                }
            }
            loop {
                for event in service.poll() { if let CodeEvent::Completed { result, .. } = event { return *result.unwrap(); } }
                assert!(Instant::now() < deadline, "fixture response timeout");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let snapshot = |response: CodeResponse| match response.result.unwrap() { CodeResult::CodeSnapshot(CodeData::Inline(s)) => s, _ => panic!("fixture snapshot") };
        let initial = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let created = send(CodeOperation::CodeProjectCreate(CodeProjectCreateParams { target: initial.active, expected: CodeProjectCreateParamsExpected { selection: initial.selection }, name: "Mixed startup fixture".into(), goals: "Fixture".into(), context: String::new() }), None);
        assert!(matches!(created.result, Some(CodeResult::CodeProjectCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        let selected = snapshot(send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), None));
        let target = selected.active.clone();
        let created = send(CodeOperation::CodeTaskCreate(CodeTaskCreateParams { target: target.clone(), expected: CodeProjectCreateParamsExpected { selection: selected.selection }, request: "Mixed local task".into(), mode: CodeTaskCreateParamsMode::Manual, run_options: None }), target);
        assert!(matches!(created.result, Some(CodeResult::CodeTaskCreate(MutationReceipt { outcome: CodeOutcome::Applied, .. }))));
        drop(send); drop(service);
        let owner = verified.clone();
        let root = Rc::new(RefCell::new(crate::MeasurementRoot::default())); root.borrow_mut().retain(owner.clone()).unwrap();
        let guard = Guard(root.clone());
        shell.bindings.measurement_root = Some(root.clone()); shell.measurement_attach_mixed_owner(owner.clone()).unwrap();
        let (service, endpoint) = crate::personal_service::channel_with_budget("work-route-fixture".into(), crate::shared_budget::SharedBudget::new());
        let personal = cx.new(|cx| crate::personal_runtime::PersonalRuntime::new(profile.clone(), service, "continuation-fixture".into(), window, cx));
        personal.update(cx, |personal, _| { personal.measurement_settle_service_fixture(&endpoint); personal.measurement_seed_documents_fixture(); });
        shell.attach("library", NativeSurface { view: personal.into(), owner_id: "personal-library".into(), close: Rc::new(|_, _, _| None) }).unwrap();
        let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join("dist-editor");
        shell.bindings.work_navigation = Some(crate::work_destination::measurement_test_constructor(profile.clone(), "work-route-fixture".into(), bundle, shell.bindings.lifecycle.clone()));
        shell.measurement_mixed_tick(Instant::now(), window, cx).unwrap();
        assert_eq!(shell.measurement_prephase_stage, 1, "automatic tick starts Work preparation");
        let (action, phase, target) = owner.borrow_mut().measurement_mixed_editor_preparation(Instant::now()).unwrap();
        let work = shell.attached.get("workDestination").unwrap().view.clone().downcast::<crate::work_destination::WorkDestination>().unwrap();
        let (_, _, mut facts) = crate::work_destination::receipt_tests::fixture();
        facts.phase = phase; facts.action_id = action.id; facts.item_id = target.item_id.clone(); facts.source_id = target.item_id.clone(); facts.saved_revision = target.revision; facts.document_sha256 = target.document_sha256;
        let source = musebench_core::editor::EditorSource { generation: "work-route-fixture".into(), view_id: facts.view.id.clone(), navigation_epoch: facts.view.epoch, url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(), top_frame: true };
        let mut later = facts.clone(); later.observer_serial += 1;
        work.update(cx, |work, _| work.measurement_seed_prepared_observer_fixture(vec![Some((facts, source.clone(), "design".into())), Some((later, source, "design".into()))]));
        shell.measurement_mixed_tick(Instant::now(), window, cx).unwrap();
        assert_eq!(shell.measurement_prephase_stage, 2, "fresh Work observation routes to Code");
        let workspace = shell.measurement_workspace().unwrap(); workspace.update(cx, |workspace, cx| workspace.measurement_select_chat_fixture(window, cx));
        let chat = workspace.read(cx).measurement_chat().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop { if chat.update(cx, |chat, cx| chat.measurement_startup_poll_fixture(window, cx)) { break; } assert!(Instant::now() < deadline); std::thread::sleep(Duration::from_millis(5)); }
        assert!(chat.update(cx, |chat, cx| chat.measurement_startup_focus_fixture(window, cx)));
        (chat, owner, guard)
        }));
        let draw = |visual: &mut gpui_kit::VisualTestContext| { visual.update(|window, _| window.activate_window()); visual.cx.run_until_parked(); visual.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); visual.cx.run_until_parked(); };
        draw(visual);
        visual.update(|window, cx| shell.update(cx, |shell, cx| { assert!(shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap().is_none()); }));
        draw(visual);
        let request = visual.update(|window, cx| shell.update(cx, |shell, cx| shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap()));
        assert!(request.is_none(), "arming needs a subsequent paint");
        draw(visual);
        let request = visual.update(|window, cx| shell.update(cx, |shell, cx| shell.measurement_startup_instruction(Instant::now(), window, cx).unwrap()));
        assert!(request.is_some(), "actual retained Chat becomes armed");
        visual.update(|window, cx| chat.update(cx, |chat, cx| assert!(chat.measurement_startup_input_fixture(crate::continuation_measurement_code::STARTUP_INPUT, window, cx))));
        draw(visual);
        visual.update(|window, cx| shell.update(cx, |shell, cx| {
            assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_none());
            shell.measurement_mixed_tick(Instant::now(), window, cx).unwrap();
            assert_eq!(shell.measurement_prephase_stage, 4, "automatic shell tick takes actual Code proof and joins controlled current sources");
            assert!(owner.borrow().ledger_snapshot_fixture().phase_origin_ms.is_some());
        }));
    });
}
