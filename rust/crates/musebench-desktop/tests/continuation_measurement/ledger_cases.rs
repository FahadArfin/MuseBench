//! Pure supplied-contract tests. No runtime registration, UI, I/O transport or physical input proof.
use crate::{continuation_measurement_contract,continuation_measurement_editor_proof,continuation_measurement_ledger};
use continuation_measurement_contract::*;
use continuation_measurement_ledger::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
const FIXTURES: &str = include_str!("../fixtures/continuation_measurement_contract2.json");
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn vectors() -> Value {
    serde_json::from_str(FIXTURES).unwrap()
}
fn wire(id: &str) -> String {
    vectors()["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap()["canonicalPlan"]
        .as_str()
        .unwrap()
        .into()
}
fn trusted(bytes: &[u8]) -> TrustedMeasurementBinding {
    TrustedMeasurementBinding {
        session_id: "20261109-0000-4000-8000-000000000001".into(),
        target: "native".into(),
        source_sha256: "a".repeat(64),
        artifact_sha256: "b".repeat(64),
        corpus_sha256: "c".repeat(64),
        preparation_sha256: "d".repeat(64),
        plan_sha256: digest(bytes),
    }
}
fn parse(id: &str) -> ValidatedMeasurementPlan {
    let s = wire(id);
    ValidatedMeasurementPlan::parse(s.as_bytes(), &trusted(s.as_bytes()))
        .expect("actual strict native C2 parser is required")
}
fn profile(id: &str) -> ValidatedMeasurementPlan {
    parse(&format!("full120s-{id}"))
}
fn owner() -> PhaseOwner {
    PhaseOwner {
        id: "native-phase-owner".into(),
        generation: "generation-1".into(),
        phase_id: "measurement-phase-1".into(),
    }
}
fn observation(ledger: &MeasurementLedger, sequence: u64) -> Observation {
    Observation {
        binding: ledger.binding(),
        observation_id: format!("observation-{sequence}"),
        sequence,
        unknown: false,
        receipt_sha256: "e".repeat(64),
    }
}
fn view(id: &str, epoch: u64) -> ViewIdentity {
    ViewIdentity {
        id: id.into(),
        epoch,
    }
}
fn ready(ledger: &MeasurementLedger, sequence: u64) -> ReadyReceipt {
    ReadyReceipt {
        observation: observation(ledger, sequence),
        view: view("code-composer", 1),
        trusted: true,
        committed: true,
        visible: true,
        focused: true,
        editable: true,
    }
}
fn admission(plan: &ValidatedMeasurementPlan) -> PhaseAdmission {
    match plan.phase_source() {
        PhaseSource::PreparedLocal => PhaseAdmission::PreparedLocal,
        PhaseSource::GuardedCode { .. } => PhaseAdmission::GuardedCodeActive {
            active_sha256: "f".repeat(64),
            first_payloads: 4,
        },
    }
}
struct Driver {
    plan: ValidatedMeasurementPlan,
    ledger: MeasurementLedger,
    sequence: u64,
    origin: u64,
    next_bucket: usize,
    layout: u64,
    revisions: BTreeMap<String, u64>,
}
impl Driver {
    fn new(id: &str) -> Self {
        let plan = parse(id);
        let mut ledger = MeasurementLedger::new(plan.clone(), owner(), 0).unwrap();
        let r = ready(&ledger, 1);
        ledger.admit_ready(500, r).unwrap();
        let r = StartReceipt {
            observation: observation(&ledger, 2),
            admission: admission(&plan),
        };
        let start = ledger.start_phase(700, r).unwrap();
        assert_eq!(start.origin_ms, 700);
        Self {
            plan,
            ledger,
            sequence: 2,
            origin: 700,
            next_bucket: 0,
            layout: 0,
            revisions: BTreeMap::new(),
        }
    }
    fn obs(&mut self) -> Observation {
        self.sequence += 1;
        observation(&self.ledger, self.sequence)
    }
    fn next_layout(&mut self) -> u64 {
        self.layout += 1;
        self.layout
    }
    fn receipt(&mut self, a: &MeasurementAction) -> ActionReceipt {
        let who = a.operation.owner();
        let source_id = format!("{who:?}-source");
        let baseline = *self.revisions.get(&source_id).unwrap_or(&0);
        let observation = self.obs();
        let layout_epoch = self.next_layout();
        ActionReceipt {
            observation,
            action_id: a.id.clone(),
            operation: a.operation.clone(),
            owner: who,
            view: view(&format!("{who:?}-view"), 1),
            source_id,
            baseline_revision: baseline,
            revision: baseline + 1,
            layout_epoch,
        }
    }
    fn complete(&mut self, a: &MeasurementAction, at: u64) {
        let now = self.origin + at;
        let who = a.operation.owner();
        let source_id = format!("{who:?}-source");
        let v = view(&format!("{who:?}-view"), 1);
        let mut baseline = *self.revisions.get(&source_id).unwrap_or(&0);

        if a.operation == MeasurementOperation::EditorOpen {
            let mut r = self.receipt(a);
            r.baseline_revision = baseline;
            r.revision = baseline;
            let proof = continuation_measurement_editor_proof::EditorOpenProof::mint(
                continuation_measurement_editor_proof::EditorOpenFacts {
                    phase: self.ledger.binding(),
                    action_id: a.id.clone(),
                    item_id: "editor-item".into(),
                    view: r.view.clone(),
                    source_id: source_id.clone(),
                    observer_serial: u64::from(a.index) * 2 + 1,
                    paint_serial: r.layout_epoch,
                    saved_revision: baseline,
                    edit_sequence: u64::from(a.cycle) * 3,
                    saved_sequence: u64::from(a.cycle) * 3,
                    title: if a.cycle == 0 {
                        "Original".into()
                    } else {
                        format!("Measurement design {}", a.cycle - 1)
                    },
                    document_sha256: "a".repeat(64),
                    content_sha256: digest(if a.cycle == 0 {
                        "Original".into()
                    } else {
                        format!("Measurement design {}", a.cycle - 1)
                    }),
                    snapshot_source: "source-saved-document".into(),
                    dirty: false,
                    outcome_unknown: false,
                    pending_mutations: 0,
                    pending_transfers: 0,
                    pending_drafts: 0,
                    pending_asset_streams: 0,
                    flush_state: "idle".into(),
                },
            );
            self.ledger.admit_editor_open(now, r, proof).unwrap();
            return;
        }
        if matches!(
            a.operation,
            MeasurementOperation::EditorTitle(_)
                | MeasurementOperation::EditorUndo
                | MeasurementOperation::EditorRedo
                | MeasurementOperation::EditorSave
        ) {
            use continuation_measurement_editor_proof::{
                EditorCommandProof, EditorCompletionProof, EditorMutationFacts, EditorMutationJoin,
                EditorMutationProof, EditorOpenFacts,
            };
            let initial = if a.cycle == 0 {
                "Original".into()
            } else {
                format!("Measurement design {}", a.cycle - 1)
            };
            let target = format!("Measurement design {}", a.cycle);
            let (before, after, offset) = match &a.operation {
                MeasurementOperation::EditorTitle(_) => (initial.clone(), target.clone(), 0),
                MeasurementOperation::EditorUndo => (target.clone(), initial.clone(), 1),
                MeasurementOperation::EditorRedo => (initial.clone(), target.clone(), 2),
                _ => (target.clone(), target.clone(), 3),
            };
            if a.operation == MeasurementOperation::EditorSave {
                baseline += 1;
            }
            let prev_seq = u64::from(a.cycle) * 3 + offset;
            let prev_saved = offset == 0 || offset == 3;
            let mk = |phase, serial, paint, revision, edit, title: &str, saved, join| {
                EditorMutationProof::test_mint(EditorMutationFacts {
                    snapshot: EditorOpenFacts {
                        phase,
                        action_id: a.id.clone(),
                        item_id: "editor-item".into(),
                        view: v.clone(),
                        source_id: source_id.clone(),
                        observer_serial: serial,
                        paint_serial: paint,
                        saved_revision: revision,
                        edit_sequence: edit,
                        saved_sequence: if saved { edit } else { u64::from(a.cycle) * 3 },
                        title: title.into(),
                        document_sha256: "a".repeat(64),
                        content_sha256: digest(title),
                        snapshot_source: if saved {
                            "source-saved-document"
                        } else {
                            "host-retained-draft"
                        }
                        .into(),
                        dirty: !saved,
                        outcome_unknown: false,
                        pending_mutations: 0,
                        pending_transfers: 0,
                        pending_drafts: 0,
                        pending_asset_streams: 0,
                        flush_state: "idle".into(),
                    },
                    join,
                    retained_sequence: (!saved).then_some(edit),
                    non_title_sha256: Some("9".repeat(64)),
                })
            };
            let serial = u64::from(a.index) * 2 + 2;
            let base = mk(
                self.ledger.binding(),
                serial,
                self.layout,
                baseline,
                prev_seq,
                &before,
                prev_saved,
                EditorMutationJoin::Baseline,
            );
            self.ledger.arm_editor(now, &a.id, base).unwrap();
            let completion = if let MeasurementOperation::EditorTitle(text) = &a.operation {
                let l0 = self.next_layout();
                self.ledger
                    .arm_input(
                        now,
                        InputRequest {
                            action_id: a.id.clone(),
                            view: v.clone(),
                            source_id: source_id.clone(),
                            baseline_revision: baseline,
                            input_serial: a.index as u64 + 1,
                            layout_epoch: l0,
                        },
                    )
                    .unwrap();
                let observation = self.obs();
                let observation_id = observation.observation_id.clone();
                let observation_sequence = observation.sequence;
                let l1 = self.next_layout();
                let permit = self
                    .ledger
                    .admit_editor_input(
                        now,
                        InputReceipt {
                            observation,
                            action_id: a.id.clone(),
                            view: v.clone(),
                            source_id: source_id.clone(),
                            revision: baseline,
                            input_serial: a.index as u64 + 1,
                            content_sha256: digest(text),
                            layout_epoch: l1,
                            handler_observed: true,
                            visible: true,
                            focused: true,
                            editable: true,
                        },
                    )
                    .unwrap();
                let r = self.receipt(a);
                let final_proof = mk(
                    self.ledger.binding(),
                    serial + 1,
                    r.layout_epoch,
                    baseline,
                    prev_seq + 1,
                    &after,
                    false,
                    EditorMutationJoin::Input {
                        input_serial: a.index as u64 + 1,
                        observation_id,
                        observation_sequence,
                    },
                );
                (
                    r,
                    EditorCompletionProof::test_input(final_proof, permit),
                    baseline,
                )
            } else {
                let mut r = self.receipt(a);
                let saved = a.operation == MeasurementOperation::EditorSave;
                let revision = baseline;
                let edit = prev_seq + u64::from(!saved);
                r.revision = revision;
                let cb = a.index as u64 + 1;
                let final_proof = mk(
                    self.ledger.binding(),
                    serial + 1,
                    r.layout_epoch,
                    revision,
                    edit,
                    &after,
                    saved,
                    EditorMutationJoin::Command {
                        operation: a.operation.clone(),
                        callback_sequence: cb,
                    },
                );
                (
                    r,
                    EditorCompletionProof::test_command(
                        final_proof,
                        EditorCommandProof::test_mint(a.id.clone(), cb),
                    ),
                    revision,
                )
            };
            let (mut r, proof, revision) = completion;
            r.baseline_revision = baseline;
            r.revision = revision;
            self.ledger.admit_editor(now, r, proof).unwrap();
            self.revisions.insert(source_id, revision);
            return;
        }
        // Repair fixture: ordinary autosave already persisted the same payload; explicit
        // CodeSave owns a new ticket/readback but does not invent another revision.
        if a.operation == MeasurementOperation::CodeSave {
            let (request, completion) = self.code_save_facts(a);
            self.ledger.arm_code_save(now, request).unwrap();
            let mut r = self.receipt(a);
            r.revision = completion.readback_revision;
            let revision = r.revision;
            self.ledger.admit_code_save(now, r, completion).unwrap();
            self.revisions.insert(source_id, revision);
            return;
        }
        if let Some(text) = a.operation.input_text() {
            let layout_epoch = self.next_layout();
            let q = InputRequest {
                action_id: a.id.clone(),
                view: v.clone(),
                source_id: source_id.clone(),
                baseline_revision: baseline,
                input_serial: a.index as u64 + 1,
                layout_epoch,
            };
            self.ledger.arm_input(now, q).unwrap();
            let observation = self.obs();
            let layout_epoch = self.next_layout();
            let q = InputReceipt {
                observation,
                action_id: a.id.clone(),
                view: v,
                source_id: source_id.clone(),
                revision: baseline + 1,
                input_serial: a.index as u64 + 1,
                content_sha256: digest(text.as_bytes()),
                layout_epoch,
                handler_observed: true,
                visible: true,
                focused: true,
                editable: true,
            };
            self.ledger.admit_input(now, q).unwrap();
        }
        let r = self.receipt(a);
        let revision = r.revision;
        self.ledger.admit_action(now, r).unwrap();
        self.revisions.insert(source_id, revision);
    }

    fn code_save_facts(&mut self, a: &MeasurementAction) -> (CodeSaveRequest, CodeSaveCompletion) {
        let source_id = "Code-source".to_string();
        let baseline = *self.revisions.get(&source_id).unwrap_or(&0);
        let text = self
            .plan
            .actions()
            .iter()
            .find_map(|p| {
                if p.cycle == a.cycle {
                    p.operation
                        .input_text()
                        .filter(|_| matches!(p.operation, MeasurementOperation::CodeDraft(_)))
                        .map(str::to_owned)
                } else {
                    None
                }
            })
            .unwrap();
        let payload=digest(serde_json::to_vec(&serde_json::json!({"text":text,"mode":"chat","files":[],"images":[],"annotations":[]})).unwrap());
        let subject = CodeDraftSubject {
            generation: self.ledger.binding().owner.generation,
            project_id: "fixture-project-history".into(),
            task_id: Some("fixture-history".into()),
        };
        let operation_id = format!("save-ticket-{}", a.id);
        let applied = digest(format!("applied-{}", a.id));
        let layout_epoch = self.next_layout();
        let request = CodeSaveRequest {
            action_id: a.id.clone(),
            source_id,
            view: view("Code-view", 1),
            subject: subject.clone(),
            operation_id: operation_id.clone(),
            baseline_revision: baseline,
            text_sha256: digest(text),
            payload_sha256: payload.clone(),
            layout_epoch,
        };
        let completion = CodeSaveCompletion {
            operation_id,
            subject: subject.clone(),
            method: "code.draft.save".into(),
            outcome: CodeSaveOutcome::Applied,
            applied_payload_sha256: payload.clone(),
            applied_receipt_sha256: applied.clone(),
            readback_operation_id: format!("readback-{}", a.id),
            readback_subject: subject,
            readback_method: "code.prompts.read".into(),
            readback_parent_receipt_sha256: applied,
            readback_revision: baseline,
            readback_payload_sha256: payload,
            readback_receipt_sha256: digest(format!("readback-{}", a.id)),
        };
        (request, completion)
    }
    fn buckets_through(&mut self, at: u64) {
        while self.next_bucket < self.plan.bucket_count() && self.next_bucket as u64 * 10000 <= at {
            let i = self.next_bucket;
            let who = match self.plan.profile_id() {
                "code-active120" => MeasurementOwner::Code,
                "work-finance-active120" => {
                    if i.is_multiple_of(2) {
                        MeasurementOwner::WorkLibrary
                    } else {
                        MeasurementOwner::Finance
                    }
                }
                "mixed-edit-personal120" => {
                    if i.is_multiple_of(2) {
                        MeasurementOwner::Editor
                    } else {
                        MeasurementOwner::Personal
                    }
                }
                _ => panic!("idle/startup has no activity"),
            };
            let observation = self.obs();
            let layout_epoch = self.next_layout();
            let r = ActivityReceipt {
                observation,
                bucket_index: i,
                progress: i as u64 + 1,
                owner: who,
                view: view(&format!("{who:?}-view"), 1),
                layout_epoch,
            };
            self.ledger
                .admit_activity(self.origin + i as u64 * 10000, r)
                .unwrap();
            self.next_bucket += 1;
        }
    }
    fn prefix(&mut self, n: usize) {
        let actions = self.plan.actions().to_vec();
        for a in actions.iter().take(n) {
            self.buckets_through(a.at_ms);
            self.complete(a, a.at_ms);
        }
    }
    fn all(&mut self) {
        self.prefix(self.plan.actions().len());
        if self.plan.duration_ms() > 0 {
            self.buckets_through(self.plan.duration_ms() - 1);
        }
    }
}
#[test]
fn reviewed_vectors_parse_into_native_fixed_types_and_routes() {
    let v = vectors();
    assert_eq!(
        v["definitionSha256"],
        "8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e"
    );
    for r in v["runs"].as_array().unwrap() {
        let raw = r["canonicalPlan"].as_str().unwrap();
        assert_eq!(digest(raw), r["planSha256"].as_str().unwrap());
        let p = ValidatedMeasurementPlan::parse(raw.as_bytes(), &trusted(raw.as_bytes())).unwrap();
        let j: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(p.actions().len(), j["actions"].as_array().unwrap().len());
        assert_eq!(p.duration_ms(), j["durationMs"].as_u64().unwrap());
        assert_eq!(
            p.event_budget(),
            j["eventBudget"].as_u64().unwrap() as usize
        );
        assert!(p.event_budget() <= 512);
        assert_eq!(p.plan_sha256(), r["planSha256"].as_str().unwrap());
        for (i, a) in p.actions().iter().enumerate() {
            assert_eq!(a.index, i as u16);
            assert_eq!(a.id, j["actions"][i]["id"].as_str().unwrap());
            assert_eq!(a.at_ms, j["actions"][i]["atMs"].as_u64().unwrap());
            assert!(a.at_ms < a.deadline_ms);
        }
    }
    assert!(matches!(
        profile("code-active120").actions()[0].operation,
        MeasurementOperation::CodeSelect(0)
    ));
    assert_eq!(
        profile("work-finance-active120").actions()[0]
            .operation
            .owner(),
        MeasurementOwner::WorkLibrary
    );
    assert_eq!(
        profile("mixed-edit-personal120").actions()[0]
            .operation
            .owner(),
        MeasurementOwner::Editor
    );
}
#[test]
fn strict_parser_rejects_contract_hash_binding_and_self_attested_authority() {
    let good = wire("full120s-code-active120");
    for bad in [
        good.replace(
            "continuation-measurement-v3-contract-2",
            "continuation-measurement-v3-contract-1",
        ),
        good.replace(
            "8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e",
            &"0".repeat(64),
        ),
        good.replace(
            "f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3",
            &"1".repeat(64),
        ),
        good.replace(
            "59bf35ab0974e1fdeba37670c11813a95b918eac303c303dcf736509f0d57abc",
            &"2".repeat(64),
        ),
        good.replace("\"enabled\":false", "\"enabled\":true"),
        format!("{},\"runtimeAdmission\":true}}", good.trim_end_matches('}')),
    ] {
        assert_ne!(bad, good, "negative must actually mutate bytes");
        assert!(ValidatedMeasurementPlan::parse(bad.as_bytes(), &trusted(bad.as_bytes())).is_err());
    }
    for field in 0..7 {
        let mut b = trusted(good.as_bytes());
        match field {
            0 => b.session_id = "20261109-0000-4000-8000-000000000002".into(),
            1 => b.target = "electron".into(),
            2 => b.source_sha256 = "f".repeat(64),
            3 => b.artifact_sha256 = "f".repeat(64),
            4 => b.corpus_sha256 = "f".repeat(64),
            5 => b.preparation_sha256 = "f".repeat(64),
            _ => b.plan_sha256 = "f".repeat(64),
        }
        assert!(ValidatedMeasurementPlan::parse(good.as_bytes(), &b).is_err());
    }
    let electron = good.replace("\"target\":\"native\"", "\"target\":\"electron\"");
    let mut b = trusted(electron.as_bytes());
    b.target = "electron".into();
    assert!(ValidatedMeasurementPlan::parse(electron.as_bytes(), &b).is_err());
}
#[test]
fn action_order_values_counts_deadlines_and_phase_dispatch_are_compiled() {
    let good = wire("full120s-code-active120");
    let marker = "\"actions\":[";
    let start = good.find(marker).unwrap() + marker.len();
    let end = good[start..].find("],\"activity\"").unwrap() + start;
    let mut chunks: Vec<String> = good[start..end]
        .split("},{")
        .map(|s| format!("{{{}}}", s.trim_start_matches('{').trim_end_matches('}')))
        .collect();
    chunks.swap(0, 1);
    let swapped_ids = format!("{}{}{}", &good[..start], chunks.join(","), &good[end..]);
    for bad in [
        swapped_ids,
        good.replacen("\"atMs\":0", "\"atMs\":1", 1),
        good.replacen("\"deadlineMs\":18000", "\"deadlineMs\":18001", 1),
        good.replace(
            "Measurement Code 0 café 漢字",
            "Measurement Code 0 cafe 漢字",
        ),
        good.replace("\"historyWindow\":600", "\"historyWindow\":601"),
        good.replace("\"sourceDurationMs\":124000", "\"sourceDurationMs\":120000"),
        good.replace("\"eventBudget\":216", "\"eventBudget\":513"),
    ] {
        assert_ne!(bad, good);
        serde_json::from_str::<Value>(&bad).expect("mutated action vector remains valid JSON");
        assert!(ValidatedMeasurementPlan::parse(bad.as_bytes(), &trusted(bad.as_bytes())).is_err());
    }
    for r in vectors()["runs"].as_array().unwrap() {
        let p = parse(r["id"].as_str().unwrap());
        let active = p.profile_id() == "code-active120";
        assert_eq!(
            matches!(p.phase_source(), PhaseSource::GuardedCode { .. }),
            active
        );
        if let PhaseSource::GuardedCode { source_duration_ms } = p.phase_source() {
            assert_eq!(source_duration_ms, p.duration_ms() + 4000);
        }
    }
}
#[test]
fn parser_rejects_duplicate_unknown_noninteger_oversized_and_nonutf8_data() {
    let good = wire("full120s-code-active120");
    let duplicate = good.replacen("{", "{\"schemaVersion\":3,", 1);
    let nested = good.replace("\"history\":10000", "\"history\":9999,\"history\":10000");
    for bad in [
        duplicate,
        nested,
        good.replacen("\"durationMs\":120000", "\"durationMs\":120000.5", 1),
        format!("{good} true"),
        format!("{good}{}", " ".repeat(16385 - good.len())),
    ] {
        assert!(ValidatedMeasurementPlan::parse(bad.as_bytes(), &trusted(bad.as_bytes())).is_err());
    }
    let bad = [0xff, 0xfe, 0xfd];
    assert!(ValidatedMeasurementPlan::parse(&bad, &trusted(&bad)).is_err());
}
#[test]
fn readiness_boundary_and_one_origin_are_independent_of_late_ready_observation() {
    for at in [60000, 60001] {
        let mut l = MeasurementLedger::new(profile("code-idle120"), owner(), 0).unwrap();
        let r = ready(&l, 1);
        assert_eq!(l.admit_ready(at, r).is_ok(), at == 60000);
    }
    let p = profile("code-idle120");
    let mut l = MeasurementLedger::new(p, owner(), 0).unwrap();
    let r = ready(&l, 1);
    l.admit_ready(60000, r).unwrap();
    let r = StartReceipt {
        observation: observation(&l, 2),
        admission: PhaseAdmission::PreparedLocal,
    };
    assert!(l.start_phase(60001, r).is_err());
    let mut d = Driver::new("full120s-code-idle120");
    let r = StartReceipt {
        observation: d.obs(),
        admission: PhaseAdmission::PreparedLocal,
    };
    assert!(d.ledger.start_phase(701, r).is_err());
    assert_eq!(d.ledger.snapshot().phase_origin_ms, Some(700));
    assert_eq!(d.ledger.snapshot().status, LedgerStatus::Failed);
}
#[test]
fn startup_requires_claimed_real_focused_committed_editable_input() {
    for bit in 0..6 {
        let mut l = MeasurementLedger::new(profile("code-idle120"), owner(), 0).unwrap();
        let mut r = ready(&l, 1);
        match bit {
            0 => r.trusted = false,
            1 => r.committed = false,
            2 => r.visible = false,
            3 => r.focused = false,
            4 => r.editable = false,
            _ => r.observation.unknown = true,
        }
        assert!(l.admit_ready(0, r).is_err());
        assert_eq!(l.snapshot().status, LedgerStatus::Failed);
    }
}
#[test]
fn only_active_code_accepts_guarded_source_admission() {
    for id in [
        "code-active120",
        "code-idle120",
        "work-finance-active120",
        "mixed-edit-personal120",
    ] {
        let p = profile(id);
        let mut l = MeasurementLedger::new(p.clone(), owner(), 0).unwrap();
        let r = ready(&l, 1);
        l.admit_ready(0, r).unwrap();
        let wrong = if id == "code-active120" {
            PhaseAdmission::PreparedLocal
        } else {
            PhaseAdmission::GuardedCodeActive {
                active_sha256: "e".repeat(64),
                first_payloads: 4,
            }
        };
        let r = StartReceipt {
            observation: observation(&l, 2),
            admission: wrong,
        };
        assert!(l.start_phase(0, r).is_err());
    }
    for count in [0, 3, 5] {
        let mut l = MeasurementLedger::new(profile("code-active120"), owner(), 0).unwrap();
        let r = ready(&l, 1);
        l.admit_ready(0, r).unwrap();
        let r = StartReceipt {
            observation: observation(&l, 2),
            admission: PhaseAdmission::GuardedCodeActive {
                active_sha256: "e".repeat(64),
                first_payloads: count,
            },
        };
        assert!(l.start_phase(0, r).is_err());
    }
}
#[test]
fn all_fixed_profiles_complete_with_full_action_and_bucket_accounting_without_runtime_proof() {
    for r in vectors()["runs"].as_array().unwrap() {
        let mut d = Driver::new(r["id"].as_str().unwrap());
        d.all();
        let duration = d.plan.duration_ms();
        if duration > 0 {
            assert_eq!(
                d.ledger.request_finish(d.origin + duration - 1).unwrap(),
                FinishState::Pending
            );
        }
        assert_eq!(
            d.ledger.request_finish(d.origin + duration).unwrap(),
            FinishState::Complete {
                active_window_duration_ms: duration,
                end_observation_elapsed_ms: duration
            }
        );
        let s = d.ledger.snapshot();
        assert_eq!(s.actions_completed, d.plan.actions().len());
        assert_eq!(s.buckets_completed, d.plan.bucket_count());
        assert_eq!(
            s.event_count,
            3 + d.plan.actions().len()
                + 2 * d
                    .plan
                    .actions()
                    .iter()
                    .filter(|a| a.operation.input_text().is_some())
                    .count()
                + d.plan.bucket_count()
                + d.plan
                    .actions()
                    .iter()
                    .filter(|a| a.operation == MeasurementOperation::CodeSave)
                    .count()
        );
        assert!(s.event_count <= s.event_budget && s.event_budget <= 512);
        assert!(
            !s.runtime_acceptance && !s.presentation_verified && !s.continuous_activity_verified
        );
        let count = s.event_count;
        assert!(matches!(
            d.ledger.request_finish(d.origin + duration + 1).unwrap(),
            FinishState::Complete { .. }
        ));
        assert_eq!(d.ledger.snapshot().event_count, count);
    }
}
#[test]
fn raw_end_observation_jitter_does_not_expand_the_fixed_active_window() {
    for elapsed in [120016, 125000, 125001] {
        let mut d = Driver::new("full120s-code-idle120");
        let result = d.ledger.request_finish(d.origin + elapsed);
        if elapsed <= 125000 {
            assert_eq!(
                result.unwrap(),
                FinishState::Complete {
                    active_window_duration_ms: 120000,
                    end_observation_elapsed_ms: elapsed
                }
            );
            assert_eq!(
                d.ledger.snapshot().end_observation_elapsed_ms,
                Some(elapsed)
            );
        } else {
            assert!(result.is_err());
            assert_eq!(d.ledger.snapshot().status, LedgerStatus::Failed);
        }
    }
    let mut d = Driver::new("diagnostic30s-code-idle120");
    assert_eq!(
        d.ledger.request_finish(d.origin + 35000).unwrap(),
        FinishState::Complete {
            active_window_duration_ms: 30000,
            end_observation_elapsed_ms: 35000
        }
    );
    let mut d = Driver::new("diagnostic30s-code-idle120");
    assert!(d.ledger.request_finish(d.origin + 35001).is_err());
}
#[test]
fn every_action_accepts_its_deadline_but_rejects_one_ms_after_it() {
    for id in [
        "code-active120",
        "work-finance-active120",
        "mixed-edit-personal120",
    ] {
        let count = profile(id).actions().len();
        for index in 0..count {
            for late in [false, true] {
                let mut d = Driver::new(&format!("full120s-{id}"));
                d.prefix(index);
                let a = d.plan.actions()[index].clone();
                d.buckets_through(a.deadline_ms.saturating_sub(1));
                let now = d.origin + a.deadline_ms + u64::from(late);
                if late {
                    assert!(d.ledger.due_action(now).is_err(), "{id} {index}");
                    assert_eq!(d.ledger.snapshot().status, LedgerStatus::Failed);
                } else {
                    assert_eq!(d.ledger.due_action(now).unwrap().unwrap().id, a.id);
                    d.complete(&a, a.deadline_ms);
                }
            }
        }
    }
}
#[test]
fn missing_activity_cannot_be_repaired_at_or_after_half_open_bucket_end() {
    for at in [9999, 10000] {
        let mut d = Driver::new("full120s-code-active120");
        let r = ActivityReceipt {
            observation: d.obs(),
            bucket_index: 0,
            progress: 1,
            owner: MeasurementOwner::Code,
            view: view("code", 1),
            layout_epoch: 1,
        };
        assert_eq!(
            d.ledger.admit_activity(d.origin + at, r).is_ok(),
            at == 9999
        );
    }
    let mut d = Driver::new("full120s-code-active120");
    assert!(d.ledger.request_finish(d.origin + 120000).is_err());
    let s = d.ledger.snapshot();
    assert_eq!(s.actions_completed, 0);
    assert_eq!(s.buckets_completed, 0);
}
#[test]
fn action_receipts_bind_current_action_operation_owner_view_and_source_revision() {
    for bit in 0..6 {
        let mut d = Driver::new("full120s-code-active120");
        d.buckets_through(0);
        let a = d.plan.actions()[0].clone();
        let mut r = d.receipt(&a);
        match bit {
            0 => r.action_id = "code-active120-2".into(),
            1 => r.operation = MeasurementOperation::CodeSave,
            2 => r.owner = MeasurementOwner::Finance,
            3 => r.view.epoch = 0,
            4 => r.source_id.clear(),
            _ => r.observation.unknown = true,
        }
        assert!(d.ledger.admit_action(d.origin, r).is_err());
    }
    let mut d = Driver::new("full120s-code-active120");
    d.buckets_through(0);
    let a = d.plan.actions()[0].clone();
    let r = d.receipt(&a);
    let old = r.clone();
    d.ledger.admit_action(d.origin, r).unwrap();
    let mut old = old;
    old.observation = d.obs();
    assert!(d.ledger.admit_action(d.origin + 4000, old).is_err());
}
#[test]
fn receipt_identity_sequence_phase_owner_and_replay_are_closed() {
    for bit in 0..9 {
        let mut d = Driver::new("full120s-code-active120");
        d.buckets_through(0);
        let a = d.plan.actions()[0].clone();
        let mut r = d.receipt(&a);
        match bit {
            0 => r.observation.binding.session_id.push('x'),
            1 => r.observation.binding.target = "electron".into(),
            2 => r.observation.binding.plan_sha256 = "0".repeat(64),
            3 => r.observation.binding.owner.id.push('x'),
            4 => r.observation.binding.owner.generation.push('x'),
            5 => r.observation.binding.owner.phase_id.push('x'),
            6 => r.observation.sequence += 1,
            7 => r.observation.observation_id = "observation-1".into(),
            _ => r.observation.receipt_sha256 = "F".repeat(64),
        }
        assert!(d.ledger.admit_action(d.origin, r).is_err());
    }
}
#[test]
fn view_epochs_and_source_revisions_are_independent_and_readonly_equality_is_valid() {
    let mut d = Driver::new("full120s-code-active120");
    d.buckets_through(0);
    let a = d.plan.actions()[0].clone();
    let mut r = d.receipt(&a);
    r.view = view("old-view", 9);
    r.source_id = "old-source".into();
    r.baseline_revision = 8;
    r.revision = 8;
    d.ledger.admit_action(d.origin, r).unwrap();
    let a = d.plan.actions()[1].clone();
    let mut r = d.receipt(&a);
    r.view = view("different-view", 1);
    r.source_id = "different-source".into();
    r.baseline_revision = 0;
    r.revision = 0;
    d.ledger.admit_action(d.origin + 4000, r).unwrap();
    for stale_view in [false, true] {
        let mut d = Driver::new("full120s-code-active120");
        d.buckets_through(0);
        let a = d.plan.actions()[0].clone();
        let mut r = d.receipt(&a);
        r.view.epoch = 2;
        r.baseline_revision = 5;
        r.revision = 5;
        d.ledger.admit_action(d.origin, r).unwrap();
        let a = d.plan.actions()[1].clone();
        let mut r = d.receipt(&a);
        if stale_view {
            r.view.epoch = 1;
            r.baseline_revision = 5;
            r.revision = 5;
        } else {
            r.view.epoch = 2;
            r.baseline_revision = 4;
            r.revision = 4;
        }
        assert!(d.ledger.admit_action(d.origin + 4000, r).is_err());
    }
}
#[test]
fn input_completion_requires_fresh_matching_request_handler_and_layout_not_final_text_only() {
    let mut d = Driver::new("full120s-code-active120");
    d.prefix(2);
    let a = d.plan.actions()[2].clone();
    let r = d.receipt(&a);
    assert!(d.ledger.admit_action(d.origin + a.at_ms, r).is_err());
    for bit in 0..9 {
        let mut d = Driver::new("full120s-code-active120");
        d.prefix(2);
        let a = d.plan.actions()[2].clone();
        let v = view("Code-view", 1);
        let q = InputRequest {
            action_id: a.id.clone(),
            view: v.clone(),
            source_id: "Code-source".into(),
            baseline_revision: 2,
            input_serial: 3,
            layout_epoch: 20,
        };
        d.ledger.arm_input(d.origin + a.at_ms, q).unwrap();
        let mut r = InputReceipt {
            observation: d.obs(),
            action_id: a.id.clone(),
            view: v,
            source_id: "Code-source".into(),
            revision: 3,
            input_serial: 3,
            content_sha256: digest(a.operation.input_text().unwrap()),
            layout_epoch: 21,
            handler_observed: true,
            visible: true,
            focused: true,
            editable: true,
        };
        match bit {
            0 => r.action_id.push('x'),
            1 => r.view.epoch += 1,
            2 => r.input_serial += 1,
            3 => r.content_sha256 = digest(format!("\"{}\"", a.operation.input_text().unwrap())),
            4 => r.source_id.push('x'),
            5 => r.handler_observed = false,
            6 => r.focused = false,
            7 => r.layout_epoch = 20,
            _ => r.revision = 1,
        }
        assert!(d.ledger.admit_input(d.origin + a.at_ms, r).is_err());
    }
}
#[test]
fn input_arm_cannot_change_a_pending_action_or_reuse_a_serial() {
    let mut d = Driver::new("full120s-code-active120");
    d.prefix(2);
    let a = d.plan.actions()[2].clone();
    let q = InputRequest {
        action_id: a.id.clone(),
        view: view("Code-view", 1),
        source_id: "Code-source".into(),
        baseline_revision: 2,
        input_serial: 3,
        layout_epoch: 20,
    };
    d.ledger.arm_input(d.origin + a.at_ms, q.clone()).unwrap();
    assert!(d.ledger.arm_input(d.origin + a.at_ms, q).is_err());
}
#[test]
fn focus_budget_and_event_counts_are_finite_and_failure_is_sticky() {
    let mut d = Driver::new("full120s-code-active120");
    let first = d.plan.actions()[0].id.clone();
    for _ in 0..40 {
        let r = FocusReceipt {
            observation: d.obs(),
            action_id: first.clone(),
            view: view("focus-view", 1),
        };
        d.ledger.admit_focus_retry(d.origin, r).unwrap();
    }
    assert_eq!(d.ledger.snapshot().focus_retries, 40);
    let before = d.ledger.snapshot().event_count;
    let r = FocusReceipt {
        observation: d.obs(),
        action_id: first,
        view: view("focus-view", 1),
    };
    assert!(d.ledger.admit_focus_retry(d.origin, r).is_err());
    let s = d.ledger.snapshot();
    assert_eq!(s.event_count, before + 1);
    assert!(s.event_count <= s.event_budget && s.event_budget <= 512);
    let failure = s.failure.clone();
    assert!(d.ledger.fail("replacement failure").is_err());
    assert_eq!(d.ledger.snapshot().failure, failure);
    assert!(d.ledger.due_action(d.origin).is_err());
    assert_eq!(d.ledger.snapshot().event_count, s.event_count);
}
#[test]
fn idle_has_zero_actions_buckets_and_no_guarded_stream_admission() {
    let p = profile("code-idle120");
    assert!(p.actions().is_empty());
    assert_eq!(p.bucket_count(), 0);
    assert_eq!(p.phase_source(), PhaseSource::PreparedLocal);
    let mut d = Driver::new("full120s-code-idle120");
    assert!(d.ledger.due_action(d.origin + 119999).unwrap().is_none());
    assert_eq!(
        d.ledger.request_finish(d.origin + 120000).unwrap(),
        FinishState::Complete {
            active_window_duration_ms: 120000,
            end_observation_elapsed_ms: 120000
        }
    );
}
#[test]
fn clock_regression_overflow_and_bad_owner_do_not_create_a_second_lifecycle() {
    let mut d = Driver::new("full120s-code-idle120");
    assert!(d.ledger.due_action(699).is_err());
    let mut d = Driver::new("full120s-code-idle120");
    assert!(d.ledger.request_finish(u64::MAX).is_err());
    let mut bad = owner();
    bad.id.clear();
    assert!(MeasurementLedger::new(profile("code-idle120"), bad, 0).is_err());
}

#[test]
fn admitted_input_cannot_complete_through_another_view_source_or_older_layout() {
    for bit in 0..4 {
        let mut d = Driver::new("full120s-code-active120");
        d.prefix(2);
        let a = d.plan.actions()[2].clone();
        let v = view("Code-view", 1);
        let q = InputRequest {
            action_id: a.id.clone(),
            view: v.clone(),
            source_id: "Code-source".into(),
            baseline_revision: 2,
            input_serial: 3,
            layout_epoch: 20,
        };
        d.ledger.arm_input(d.origin + a.at_ms, q).unwrap();
        let r = InputReceipt {
            observation: d.obs(),
            action_id: a.id.clone(),
            view: v,
            source_id: "Code-source".into(),
            revision: 3,
            input_serial: 3,
            content_sha256: digest(a.operation.input_text().unwrap()),
            layout_epoch: 21,
            handler_observed: true,
            visible: true,
            focused: true,
            editable: true,
        };
        d.ledger.admit_input(d.origin + a.at_ms, r).unwrap();
        let mut r = d.receipt(&a);
        r.layout_epoch = 22;
        match bit {
            0 => r.view.id = "different-view".into(),
            1 => r.source_id = "different-source".into(),
            2 => r.revision = 2,
            _ => r.layout_epoch = 21,
        }
        assert!(d.ledger.admit_action(d.origin + a.at_ms, r).is_err());
    }
}
#[test]
fn a_later_input_action_cannot_reuse_a_prior_action_input_serial() {
    let mut d = Driver::new("full120s-code-active120");
    d.prefix(6);
    let a = d.plan.actions()[6].clone();
    let r = InputRequest {
        action_id: a.id,
        view: view("Code-view", 1),
        source_id: "Code-source".into(),
        baseline_revision: 6,
        input_serial: 3,
        layout_epoch: 100,
    };
    assert!(d.ledger.arm_input(d.origin + a.at_ms, r).is_err());
}
#[test]
fn activity_requires_new_progress_layout_and_the_declared_current_owner() {
    for bit in 0..4 {
        let mut d = Driver::new("full120s-code-active120");
        d.prefix(1);
        let mut r = ActivityReceipt {
            observation: d.obs(),
            bucket_index: 1,
            progress: 2,
            owner: MeasurementOwner::Code,
            view: view("Code-view", 1),
            layout_epoch: 100,
        };
        match bit {
            0 => r.bucket_index = 0,
            1 => r.progress = 1,
            2 => r.owner = MeasurementOwner::Finance,
            _ => r.layout_epoch = 1,
        }
        assert!(d.ledger.admit_activity(d.origin + 10000, r).is_err());
    }
}
#[test]
fn read_only_query_and_local_text_input_need_fresh_handler_not_a_fabricated_source_revision() {
    for (id, index) in [("work-finance-active120", 0), ("mixed-edit-personal120", 6)] {
        let mut d = Driver::new(&format!("full120s-{id}"));
        d.prefix(index);
        let a = d.plan.actions()[index].clone();
        d.buckets_through(a.at_ms);
        let who = a.operation.owner();
        let source_id = format!("{who:?}-source");
        let v = view(&format!("{who:?}-view"), 1);
        let baseline = *d.revisions.get(&source_id).unwrap_or(&0);
        let layout_epoch = d.next_layout();
        let q = InputRequest {
            action_id: a.id.clone(),
            view: v.clone(),
            source_id: source_id.clone(),
            baseline_revision: baseline,
            input_serial: a.index as u64 + 1,
            layout_epoch,
        };
        d.ledger.arm_input(d.origin + a.at_ms, q).unwrap();
        let observation = d.obs();
        let layout_epoch = d.next_layout();
        let r = InputReceipt {
            observation,
            action_id: a.id.clone(),
            view: v,
            source_id: source_id.clone(),
            revision: baseline,
            input_serial: a.index as u64 + 1,
            content_sha256: digest(a.operation.input_text().unwrap()),
            layout_epoch,
            handler_observed: true,
            visible: true,
            focused: true,
            editable: true,
        };
        d.ledger.admit_input(d.origin + a.at_ms, r).unwrap();
        let mut r = d.receipt(&a);
        r.baseline_revision = baseline;
        r.revision = baseline;
        d.ledger.admit_action(d.origin + a.at_ms, r).unwrap();
    }
}
#[test]
fn bounded_receipt_fields_and_terminal_immutability_are_fail_closed() {
    for huge in [true, false] {
        let mut d = Driver::new("full120s-code-active120");
        d.buckets_through(0);
        let a = d.plan.actions()[0].clone();
        let mut r = d.receipt(&a);
        r.observation.observation_id = if huge {
            "x".repeat(4097)
        } else {
            "line\nbreak".into()
        };
        assert!(d.ledger.admit_action(d.origin, r).is_err());
    }
    let mut d = Driver::new("full120s-code-idle120");
    d.ledger.request_finish(d.origin + 120000).unwrap();
    let before = d.ledger.snapshot();
    assert!(d.ledger.fail("after complete").is_err());
    let after = d.ledger.snapshot();
    assert_eq!(after.status, LedgerStatus::Complete);
    assert_eq!(after.event_count, before.event_count);
    assert_eq!(after.failure, before.failure);
}

// These save facts are supplied pure fixtures, not authenticated CodeService data.
fn at_first_save() -> (
    Driver,
    MeasurementAction,
    CodeSaveRequest,
    CodeSaveCompletion,
) {
    let mut d = Driver::new("full120s-code-active120");
    d.prefix(3);
    let a = d.plan.actions()[3].clone();
    assert_eq!(a.operation, MeasurementOperation::CodeSave);
    d.buckets_through(a.at_ms);
    let (q, c) = d.code_save_facts(&a);
    (d, a, q, c)
}
#[test]
fn generic_code_save_cannot_bypass_ticket_and_causal_readback_even_with_newer_revision() {
    // Decisive behavioral RED uses the unchanged old admit_action, not a new stub.
    let (mut d, a, _, _) = at_first_save();
    let r = d.receipt(&a);
    assert!(r.revision > r.baseline_revision);
    assert!(
        d.ledger.admit_action(d.origin + a.at_ms, r).is_err(),
        "generic CodeSave must not accept an invented revision without save/readback facts"
    );
    assert_eq!(d.ledger.snapshot().status, LedgerStatus::Failed);
}
#[test]
fn qualified_code_save_accepts_idempotent_or_newer_readback_without_runtime_authority() {
    for advance in [0, 1] {
        let (mut d, a, q, mut c) = at_first_save();
        d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
        c.readback_revision += advance;
        let mut r = d.receipt(&a);
        r.revision = c.readback_revision;
        d.ledger.admit_code_save(d.origin + a.at_ms, r, c).unwrap();
        assert_eq!(d.ledger.snapshot().actions_completed, 4);
        assert!(!d.ledger.snapshot().runtime_acceptance);
    }
}
#[test]
fn code_save_completion_requires_an_arm_and_no_generic_completion_after_arm() {
    let (mut d, a, _, c) = at_first_save();
    let mut r = d.receipt(&a);
    r.revision = c.readback_revision;
    assert!(d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_err());
    let (mut d, a, q, _) = at_first_save();
    d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
    let r = d.receipt(&a);
    assert!(d.ledger.admit_action(d.origin + a.at_ms, r).is_err());
}
#[test]
fn code_save_arm_is_one_due_action_with_preceding_draft_identity_and_bounded_fields() {
    for bit in 0..15 {
        let (mut d, a, mut q, _) = at_first_save();
        match bit {
            0 => q.action_id.push('x'),
            1 => q.source_id = "other-source".into(),
            2 => q.view.id = "other-view".into(),
            3 => q.view.epoch += 1,
            4 => q.baseline_revision -= 1,
            5 => q.text_sha256 = digest("wrong text"),
            6 => q.payload_sha256 = "F".repeat(64),
            7 => q.operation_id.clear(),
            8 => q.operation_id = "x".repeat(4097),
            9 => q.operation_id = "line\nbreak".into(),
            10 => q.subject.generation.clear(),
            11 => q.subject.project_id.clear(),
            12 => q.subject.task_id = Some(String::new()),
            13 => q.subject.project_id = "x".repeat(4097),
            _ => q.layout_epoch = 0,
        }
        assert!(
            d.ledger.arm_code_save(d.origin + a.at_ms, q).is_err(),
            "arm case {bit}"
        );
        assert_eq!(d.ledger.snapshot().status, LedgerStatus::Failed);
    }
    let (mut d, a, q, _) = at_first_save();
    d.ledger
        .arm_code_save(d.origin + a.at_ms, q.clone())
        .unwrap();
    assert!(d.ledger.arm_code_save(d.origin + a.at_ms, q).is_err());
    let mut d = Driver::new("full120s-code-active120");
    d.buckets_through(0);
    let save = d.plan.actions()[3].clone();
    let (q, _) = d.code_save_facts(&save);
    assert!(d.ledger.arm_code_save(d.origin, q).is_err());
}
#[test]
fn code_save_completion_binds_both_tickets_subject_methods_payloads_and_applied_parent() {
    for bit in 0..20 {
        let (mut d, a, q, mut c) = at_first_save();
        d.ledger
            .arm_code_save(d.origin + a.at_ms, q.clone())
            .unwrap();
        let mut r = d.receipt(&a);
        r.revision = c.readback_revision;
        match bit {
            0 => c.operation_id.push('x'),
            1 => c.subject.project_id.push('x'),
            2 => c.subject.task_id = None,
            3 => c.subject.generation.push('x'),
            4 => c.method = "code.prompts.read".into(),
            5 => c.outcome = CodeSaveOutcome::Rejected,
            6 => c.outcome = CodeSaveOutcome::Unknown,
            7 => c.applied_payload_sha256 = digest("other"),
            8 => c.applied_receipt_sha256 = "F".repeat(64),
            9 => c.readback_operation_id = q.operation_id,
            10 => c.readback_operation_id.clear(),
            11 => c.readback_subject.task_id = None,
            12 => c.readback_method = "code.draft.save".into(),
            13 => c.readback_parent_receipt_sha256 = digest("other applied"),
            14 => c.readback_payload_sha256 = digest("other payload"),
            15 => c.readback_receipt_sha256.clear(),
            16 => c.readback_revision -= 1,
            17 => r.revision += 1,
            18 => c.readback_operation_id = "x".repeat(4097),
            _ => c.readback_subject.generation.push('x'),
        }
        assert!(
            d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_err(),
            "completion case {bit}"
        );
        assert_eq!(d.ledger.snapshot().status, LedgerStatus::Failed);
    }
}
#[test]
fn qualified_save_retains_action_observation_owner_source_view_and_later_layout_checks() {
    for bit in 0..9 {
        let (mut d, a, q, c) = at_first_save();
        d.ledger
            .arm_code_save(d.origin + a.at_ms, q.clone())
            .unwrap();
        let mut r = d.receipt(&a);
        r.revision = c.readback_revision;
        match bit {
            0 => r.action_id.push('x'),
            1 => r.operation = MeasurementOperation::CodeDraft("wrong".into()),
            2 => r.owner = MeasurementOwner::Finance,
            3 => r.source_id.push('x'),
            4 => r.view.epoch += 1,
            5 => r.layout_epoch = q.layout_epoch,
            6 => r.observation.unknown = true,
            7 => r.observation.sequence += 1,
            _ => r.observation.binding.owner.generation.push('x'),
        }
        assert!(
            d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_err(),
            "receipt case {bit}"
        );
    }
}
#[test]
fn code_save_unknown_is_sticky_and_deadline_is_not_extended_for_readback() {
    let (mut d, a, q, mut c) = at_first_save();
    d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
    let mut r = d.receipt(&a);
    r.revision = c.readback_revision;
    c.outcome = CodeSaveOutcome::Unknown;
    assert!(d
        .ledger
        .admit_code_save(d.origin + a.at_ms, r.clone(), c.clone())
        .is_err());
    let failure = d.ledger.snapshot().failure;
    c.outcome = CodeSaveOutcome::Applied;
    assert!(d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_err());
    assert_eq!(d.ledger.snapshot().failure, failure);
    for late in [false, true] {
        let (mut d, a, q, c) = at_first_save();
        d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
        d.buckets_through(a.deadline_ms.saturating_sub(1));
        let mut r = d.receipt(&a);
        r.revision = c.readback_revision;
        assert_eq!(
            d.ledger
                .admit_code_save(d.origin + a.deadline_ms + u64::from(late), r, c)
                .is_ok(),
            !late
        );
    }
}
#[test]
fn save_and_readback_tickets_are_not_reused_in_later_cycles_or_across_roles() {
    for role in 0..4 {
        let mut d = Driver::new("full120s-code-active120");
        let first = d.plan.actions()[3].clone();
        let first_save = format!("save-ticket-{}", first.id);
        let first_read = format!("readback-{}", first.id);
        d.prefix(7);
        let a = d.plan.actions()[7].clone();
        assert_eq!(a.operation, MeasurementOperation::CodeSave);
        d.buckets_through(a.at_ms);
        let (mut q, mut c) = d.code_save_facts(&a);
        match role {
            0 => {
                q.operation_id = first_save.clone();
                c.operation_id = first_save;
            }
            1 => {
                q.operation_id = first_read.clone();
                c.operation_id = first_read;
            }
            2 => c.readback_operation_id = first_save,
            _ => c.readback_operation_id = first_read,
        }
        if role < 2 {
            assert!(d.ledger.arm_code_save(d.origin + a.at_ms, q).is_err());
        } else {
            d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
            let mut r = d.receipt(&a);
            r.revision = c.readback_revision;
            assert!(d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_err());
        }
    }
}

fn complete_supplied_save(
    mut d: Driver,
    a: MeasurementAction,
    q: CodeSaveRequest,
    c: CodeSaveCompletion,
) -> Driver {
    d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
    let mut r = d.receipt(&a);
    r.revision = c.readback_revision;
    d.ledger.admit_code_save(d.origin + a.at_ms, r, c).unwrap();
    assert_eq!(d.ledger.snapshot().actions_completed, 4);
    assert!(!d.ledger.snapshot().runtime_acceptance);
    d
}
#[test]
fn save_identifiers_accept_exact_200_utf16_units_and_reject_201() {
    for bit in 0..4 {
        for over in [false, true] {
            let (mut d, a, mut q, mut c) = at_first_save();
            let id = "x".repeat(200 + usize::from(over));
            match bit {
                0 => {
                    q.operation_id = id.clone();
                    c.operation_id = id;
                }
                1 => {
                    q.subject.project_id = id;
                    c.subject = q.subject.clone();
                    c.readback_subject = q.subject.clone();
                }
                2 => {
                    q.subject.task_id = Some(id);
                    c.subject = q.subject.clone();
                    c.readback_subject = q.subject.clone();
                }
                _ => c.readback_operation_id = id,
            }
            if !over {
                complete_supplied_save(d, a, q, c);
            } else if bit < 3 {
                assert!(d.ledger.arm_code_save(d.origin + a.at_ms, q).is_err());
            } else {
                d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
                let mut r = d.receipt(&a);
                r.revision = c.readback_revision;
                assert!(d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_err());
            }
        }
    }
}
#[test]
fn code_identifier_bound_is_utf16_not_utf8_or_unicode_scalar_count() {
    for id in ["漢".repeat(200), "😀".repeat(100)] {
        assert_eq!(id.encode_utf16().count(), 200);
        assert!(id.len() > 200);
        for bit in 0..4 {
            let (d, a, mut q, mut c) = at_first_save();
            match bit {
                0 => {
                    q.operation_id = id.clone();
                    c.operation_id = id.clone();
                }
                1 => {
                    q.subject.project_id = id.clone();
                    c.subject = q.subject.clone();
                    c.readback_subject = q.subject.clone();
                }
                2 => {
                    q.subject.task_id = Some(id.clone());
                    c.subject = q.subject.clone();
                    c.readback_subject = q.subject.clone();
                }
                _ => c.readback_operation_id = id.clone(),
            }
            complete_supplied_save(d, a, q, c);
        }
    }
    for id in [
        format!("{}x", "漢".repeat(200)),
        format!("{}x", "😀".repeat(100)),
    ] {
        assert_eq!(id.encode_utf16().count(), 201);
        let (mut d, a, mut q, _) = at_first_save();
        q.operation_id = id;
        assert!(d.ledger.arm_code_save(d.origin + a.at_ms, q).is_err());
    }
}
#[test]
fn save_generation_identity_retains_exact_shared_128_utf8_byte_bound() {
    for over in [false, true] {
        let (mut d, a, mut q, mut c) = at_first_save();
        let generation = format!("{}{}", "é".repeat(64), if over { "x" } else { "" });
        assert_eq!(generation.len(), 128 + usize::from(over));
        q.subject.generation = generation;
        c.subject = q.subject.clone();
        c.readback_subject = q.subject.clone();
        if over {
            assert!(d.ledger.arm_code_save(d.origin + a.at_ms, q).is_err());
        } else {
            complete_supplied_save(d, a, q, c);
        }
    }
}
fn completion_retained_string_bytes(c: &CodeSaveCompletion) -> usize {
    let subject = |s: &CodeDraftSubject| {
        s.generation.len() + s.project_id.len() + s.task_id.as_ref().map_or(0, String::len)
    };
    c.operation_id.len()
        + subject(&c.subject)
        + c.method.len()
        + c.applied_payload_sha256.len()
        + c.applied_receipt_sha256.len()
        + c.readback_operation_id.len()
        + subject(&c.readback_subject)
        + c.readback_method.len()
        + c.readback_parent_receipt_sha256.len()
        + c.readback_payload_sha256.len()
        + c.readback_receipt_sha256.len()
}
#[test]
fn supplied_completion_retained_string_byte_cap_is_exact_4096_not_wire_size() {
    for over in [false, true] {
        let (mut d, a, mut q, mut c) = at_first_save();
        q.subject = CodeDraftSubject {
            generation: "g".repeat(128),
            project_id: "漢".repeat(200),
            task_id: Some("字".repeat(200)),
        };
        q.operation_id = "あ".repeat(200);
        c.operation_id = q.operation_id.clone();
        c.subject = q.subject.clone();
        c.readback_subject = q.subject.clone();
        c.readback_operation_id =
            format!("{}{}", "い".repeat(162), if over { "xxx" } else { "xx" });
        assert_eq!(
            completion_retained_string_bytes(&c),
            4096 + usize::from(over)
        );
        assert!(c.readback_operation_id.encode_utf16().count() <= 200);
        d.ledger.arm_code_save(d.origin + a.at_ms, q).unwrap();
        let mut r = d.receipt(&a);
        r.revision = c.readback_revision;
        assert_eq!(
            d.ledger.admit_code_save(d.origin + a.at_ms, r, c).is_ok(),
            !over
        );
    }
}

// Task 6 tests-first: generic admission cannot bypass the required owner-bound
// clean-source EditorOpen baseline. No synthetic owner proof is constructed.
#[test]
fn mixed_editor_open_generic_admission_cannot_skip_owner_source_baseline() {
    let mut d = Driver::new("full120s-mixed-edit-personal120");
    let action = d.plan.actions()[0].clone();
    assert_eq!(action.operation, MeasurementOperation::EditorOpen);
    let receipt = d.receipt(&action);
    assert!(
        d.ledger.admit_action(d.origin, receipt).is_err(),
        "generic EditorOpen must not advance without the fresh clean owner source baseline"
    );
    assert_eq!(d.ledger.snapshot().actions_completed, 0);
}

// Pure fixture: candidate eligibility cannot establish an actual native paint.
#[test]
fn code_activity_requires_new_admitted_action_and_current_bucket() {
    let mut driver=Driver::new("full120s-code-active120");
    let action=driver.plan.actions()[0].clone();
    assert!(action.at_ms<10_000);
    let now=driver.origin+action.at_ms;
    assert!(driver.ledger.measurement_activity_candidate(now).is_none());
    driver.complete(&action,action.at_ms);
    let (bucket,progress,owner,action_id,view,source,_) = driver.ledger.measurement_activity_candidate(now).expect("accepted Code action seeds only its current bucket");
    assert_eq!(bucket,0);assert_eq!(owner,MeasurementOwner::Code);assert_eq!(action_id,action.id);
    assert!(!source.is_empty());
    let fresh=driver.next_layout();
    assert!(driver.ledger.measurement_activity_paint_is_fresh(&view,fresh));
    let obs=driver.obs();
    driver.ledger.admit_activity(now,ActivityReceipt{observation:obs,bucket_index:bucket,progress,owner,view,layout_epoch:fresh}).unwrap();
    assert!(driver.ledger.measurement_activity_candidate(now).is_none());
    assert!(driver.ledger.measurement_activity_candidate(driver.origin+10_000).is_none(),"old action cannot count for next bucket");
}
