use super::*;
#[cfg(windows)]
use crate::continuation_measurement_transport::PhaseBinding;
use crate::{
    continuation_measurement_contract::digest,
    continuation_measurement_ledger::{LedgerSnapshot, Observation},
};
use musebench_platform::profile::WorkspacePhaseSlot;
use serde_json::{json, Value};
use std::thread::{self, JoinHandle};

// The observer may use only a LastAction publication committed before the
// original ledger accepts END. Publication failure never authorizes a phase.
const SLOTS: [&str; 3] = [
    "workspace-started",
    "workspace-last-action",
    "workspace-ended",
];

struct Publication {
    worker: JoinHandle<bool>,
    sha256: String,
    deadline: Instant,
}

pub(super) struct WorkspacePhase {
    binding: Value,
    preparation: String,
    committed: Vec<String>,
    pending: Option<Publication>,
    failure: Option<&'static str>,
}

impl WorkspacePhase {
    #[cfg(windows)]
    pub(super) fn new(binding: &PhaseBinding, preparation: &str) -> Self {
        let b = binding;
        Self {
            binding: json!({"contractId":b.contract_id,"contractSha256":b.contract_sha256,
                "sessionId":b.session_id,"target":b.target,"phaseId":b.phase_id,
                "planSha256":b.plan_sha256,"planFileSha256":b.plan_file_sha256,
                "sourceOwnerId":b.source_owner_id,"sourceGeneration":b.source_generation,"sourcePid":b.source_pid,
                "appOwnerId":b.app_owner_id,"appGeneration":b.app_generation,"appPid":b.app_pid,"appCreatedAt":b.app_created_at}),
            preparation: preparation.into(),
            committed: Vec::with_capacity(SLOTS.len()),
            pending: None,
            failure: None,
        }
    }

    fn publish(&mut self, profile: &Arc<PilotProfile>, index: usize, payload: Value, now: Instant) {
        if self.failure.is_some() || self.pending.is_some() || self.committed.len() != index {
            return;
        }
        let slot = match index {
            0 => WorkspacePhaseSlot::Started,
            1 => WorkspacePhaseSlot::LastAction,
            2 => WorkspacePhaseSlot::Ended,
            _ => return,
        };
        let Ok(bytes) = serde_json::to_vec(
            &json!({"schemaVersion":1,"scope":"continuation-workspace-ui-phase-v3",
            "kind":SLOTS[index],"sequence":index+1,"predecessorSha256":self.committed.last(),
            "binding":self.binding,"payload":payload}),
        ) else {
            self.failure = Some("publication-encoding");
            return;
        };
        let sha256 = digest(&bytes);
        let profile = profile.clone();
        let Some(deadline) = now.checked_add(Duration::from_secs(5)) else {
            self.failure = Some("publication-clock");
            return;
        };
        match thread::Builder::new()
            .name("workspace-phase-publication".into())
            .spawn(move || profile.publish_workspace_phase(slot, &bytes).is_ok())
        {
            Ok(worker) => {
                self.pending = Some(Publication {
                    worker,
                    sha256,
                    deadline,
                })
            }
            Err(_) => self.failure = Some("publication-worker"),
        }
    }

    pub(super) fn poll(&mut self, now: Instant) {
        let Some(current) = self.pending.as_ref() else {
            return;
        };
        if now > current.deadline {
            self.failure.get_or_insert("publication-timeout");
        }
        if !current.worker.is_finished() {
            return;
        }
        let current = self.pending.take().expect("settled workspace publication");
        if current.worker.join().unwrap_or(false) {
            self.committed.push(current.sha256);
        } else {
            self.failure.get_or_insert("publication-unconfirmed");
        }
    }

    pub(super) fn started(
        &mut self,
        profile: &Arc<PilotProfile>,
        origin: u64,
        observation: &Observation,
        now: Instant,
    ) {
        self.publish(profile, 0, json!({"originMs":origin,"preparationSha256":self.preparation,
            "observationSequence":observation.sequence,"observationSha256":observation.receipt_sha256}), now);
    }

    pub(super) fn last_action(
        &mut self,
        profile: &Arc<PilotProfile>,
        ledger: &MeasurementLedger,
        now: Instant,
    ) {
        self.poll(now);
        if self.committed.len() != 1 || self.pending.is_some() || self.failure.is_some() {
            return;
        }
        let Some((id, at, observation)) = ledger.accepted_workspace_last_action() else {
            return;
        };
        let snapshot = ledger.snapshot();
        self.publish(profile, 1, json!({"originMs":snapshot.phase_origin_ms,"atMs":at,"actionId":id,
            "actionsCompleted":snapshot.actions_completed,"observationSequence":observation.sequence,
            "observationSha256":observation.receipt_sha256}), now);
    }

    pub(super) fn before_end(&mut self, now: Instant) {
        self.poll(now);
        if self.committed.len() != 2 || self.pending.is_some() {
            self.failure
                .get_or_insert("last-action-not-committed-before-end");
        }
    }

    pub(super) fn ended(
        &mut self,
        profile: &Arc<PilotProfile>,
        snapshot: LedgerSnapshot,
        now: Instant,
    ) {
        self.publish(profile, 2, json!({"originMs":snapshot.phase_origin_ms,"endObservationElapsedMs":snapshot.end_observation_elapsed_ms,
            "actionsCompleted":snapshot.actions_completed,"bucketsCompleted":snapshot.buckets_completed,
            "activeWindowDurationMs":snapshot.active_window_duration_ms}), now);
    }

    pub(super) fn drained(&mut self, now: Instant) -> bool {
        self.poll(now);
        self.pending.is_none()
    }

    pub(super) fn report(&self) -> Value {
        json!({"scope":"native-prepared-workspace-causal-phase-v3",
            "status":if self.failure.is_none() && self.committed.len()==SLOTS.len() {"complete"} else {"unavailable"},
            "failure":self.failure,"phaseRecords":SLOTS.iter().zip(&self.committed)
                .map(|(kind, sha256)| json!({"kind":kind,"sha256":sha256})).collect::<Vec<_>>()})
    }
}
