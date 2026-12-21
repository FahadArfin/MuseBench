//! Pure transition guards for the disposable experimental update rollback.
//! A journal is evidence only. The filesystem owner must retain and recheck
//! the fixture lease, stage, directory identities and complete payload hashes.
use super::Rejected;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SCHEMA_VERSION: u8 = 1;
const PURPOSE: &str = "MuseBench experimental rollback fixture";
const MAX_BYTES: usize = 16 * 1024;

fn identifier(value: &str) -> bool {
    (1..=128).contains(&value.len()) && value.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}
fn digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PayloadIdentity {
    pub file_identity: String,
    pub sha256: String,
}
impl PayloadIdentity {
    fn valid(&self) -> bool { identifier(&self.file_identity) && digest(&self.sha256) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollbackBinding {
    pub transaction_id: String,
    pub destination_identity: String,
    pub original: PayloadIdentity,
    pub candidate: PayloadIdentity,
}
impl RollbackBinding {
    fn valid(&self) -> bool {
        identifier(&self.transaction_id) && identifier(&self.destination_identity)
            && self.original.valid() && self.candidate.valid()
            && self.original.file_identity != self.candidate.file_identity
            && self.original.sha256 != self.candidate.sha256
            && self.destination_identity != self.original.file_identity
            && self.destination_identity != self.candidate.file_identity
    }
}

/// Exact string-valued experimental uninstall registration observation. The
/// fixture consumes these values as supplied evidence; it never opens HKCU.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureRegistryValues {
    pub display_name: String,
    pub display_version: String,
    pub uninstall_string: String,
}
impl FixtureRegistryValues {
    fn valid(&self) -> bool {
        let Some(path) = self.uninstall_string.strip_prefix('"').and_then(|value| value.strip_suffix('"')) else { return false; };
        let bytes = path.as_bytes();
        self.display_name == "MuseBench Native Experimental"
            && super::Identity::experimental(&self.display_version).is_ok()
            && self.uninstall_string.len() <= 2048
            && bytes.first().is_some_and(u8::is_ascii_alphabetic)
            && path.get(1..3) == Some(":\\")
            // The experimental NSIS installer always uses this fixed suffix.
            && path.ends_with("\\Programs\\MuseBench Native Experimental\\Uninstall.exe")
            && path[3..].split('\\').all(|part| !part.is_empty() && part != "." && part != ".."
                && !part.ends_with(['.', ' '])
                && !part.chars().any(|c| c.is_control() || matches!(c, ':' | '"' | '*' | '?' | '/' | '<' | '>' | '|')))
    }
}

/// Immutable pre/postimages covered by every canonical anchored receipt. The
/// uninstaller hashes refer to the exact root Uninstall.exe in each tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureRollbackMetadata {
    pub original_registry: Option<FixtureRegistryValues>,
    pub candidate_registry: FixtureRegistryValues,
    pub original_uninstaller_sha256: String,
    pub candidate_uninstaller_sha256: String,
}
impl FixtureRollbackMetadata {
    fn valid(&self) -> bool {
        self.original_registry.as_ref().is_none_or(|original|
            original.valid() && original.uninstall_string == self.candidate_registry.uninstall_string)
            && self.candidate_registry.valid()
            && digest(&self.original_uninstaller_sha256)
            && digest(&self.candidate_uninstaller_sha256)
    }

    pub(super) fn accepts_registry(&self, phase: RollbackPhase, observed: &Option<FixtureRegistryValues>) -> bool {
        let original = observed == &self.original_registry;
        let candidate = observed.as_ref() == Some(&self.candidate_registry);
        use RollbackPhase::*;
        match phase {
            Prepared | BackupIntent | BackedUp | ActivationIntent | RestoreIntent | Restored | Cancelled => original,
            Activated | RejectIntent | RejectedCandidate | Fenced => original || candidate,
            Committed => candidate,
        }
    }
}

/// The complete four-slot observation, with absence established by the owner
/// rather than guessed from an unsuccessful open.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObservedState {
    pub active: Option<PayloadIdentity>,
    pub candidate: Option<PayloadIdentity>,
    pub backup: Option<PayloadIdentity>,
    pub rejected: Option<PayloadIdentity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RollbackPhase {
    Prepared,
    BackupIntent,
    BackedUp,
    ActivationIntent,
    Activated,
    RejectIntent,
    RejectedCandidate,
    RestoreIntent,
    Restored,
    Committed,
    Cancelled,
    Fenced,
}
impl RollbackPhase {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Restored | Self::Committed | Self::Cancelled | Self::Fenced)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RollbackEvent {
    BeginBackup,
    ConfirmBackup,
    BeginActivation,
    ConfirmActivation,
    BeginReject,
    ConfirmRejected,
    BeginRestore,
    ConfirmRestored,
    Commit,
    Cancel,
    Fence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackEffect {
    MoveActiveToBackup,
    MoveCandidateToActive,
    MoveActiveToRejected,
    MoveBackupToActive,
}

/// Classification of an independently reopened, completely observed stage.
/// Neither a matching intent nor a historical record automatically resumes a
/// filesystem effect; its owner still needs fresh explicit approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackRecovery {
    Stable,
    PendingEffect(RollbackEffect),
    ConfirmEffect(RollbackEvent),
    Terminal,
    FenceRequired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollbackJournal {
    schema_version: u8,
    purpose: String,
    binding: RollbackBinding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata: Option<FixtureRollbackMetadata>,
    sequence: u8,
    predecessor_sha256: Option<String>,
    event: Option<RollbackEvent>,
    phase: RollbackPhase,
    restore_from_rejected: bool,
    observed: Option<ObservedState>,
}

impl RollbackJournal {
    pub fn new(binding: RollbackBinding, observed: &ObservedState) -> Result<Self, Rejected> {
        Self::new_bound(binding, observed, None)
    }

    pub fn new_with_metadata(binding: RollbackBinding, observed: &ObservedState,
        metadata: FixtureRollbackMetadata) -> Result<Self, Rejected> {
        Self::new_bound(binding, observed, Some(metadata))
    }

    fn new_bound(binding: RollbackBinding, observed: &ObservedState,
        metadata: Option<FixtureRollbackMetadata>) -> Result<Self, Rejected> {
        let initial = Self {
            schema_version: SCHEMA_VERSION,
            purpose: PURPOSE.into(),
            binding,
            metadata,
            sequence: 0,
            predecessor_sha256: None,
            event: None,
            phase: RollbackPhase::Prepared,
            restore_from_rejected: false,
            observed: Some(observed.clone()),
        };
        initial.validate()?;
        Ok(initial)
    }

    pub fn phase(&self) -> RollbackPhase { self.phase }
    pub fn sequence(&self) -> u8 { self.sequence }
    pub fn binding(&self) -> &RollbackBinding { &self.binding }
    pub fn metadata(&self) -> Option<&FixtureRollbackMetadata> { self.metadata.as_ref() }
    pub fn event(&self) -> Option<RollbackEvent> { self.event }

    fn prepared(&self) -> ObservedState {
        ObservedState { active: Some(self.binding.original.clone()),
            candidate: Some(self.binding.candidate.clone()), backup: None, rejected: None }
    }
    fn backed_up(&self) -> ObservedState {
        ObservedState { active: None, candidate: Some(self.binding.candidate.clone()),
            backup: Some(self.binding.original.clone()), rejected: None }
    }
    fn activated(&self) -> ObservedState {
        ObservedState { active: Some(self.binding.candidate.clone()), candidate: None,
            backup: Some(self.binding.original.clone()), rejected: None }
    }
    fn rejected_candidate(&self) -> ObservedState {
        ObservedState { active: None, candidate: None, backup: Some(self.binding.original.clone()),
            rejected: Some(self.binding.candidate.clone()) }
    }
    fn before_restore(&self) -> ObservedState {
        if self.restore_from_rejected { self.rejected_candidate() } else { self.backed_up() }
    }
    fn restored(&self) -> ObservedState {
        let mut observed = self.before_restore();
        observed.active = observed.backup.take();
        observed
    }

    fn expected(&self) -> Option<ObservedState> {
        use RollbackPhase::*;
        Some(match self.phase {
            Prepared | BackupIntent | Cancelled => self.prepared(),
            BackedUp | ActivationIntent => self.backed_up(),
            Activated | RejectIntent | Committed => self.activated(),
            RejectedCandidate => self.rejected_candidate(),
            RestoreIntent => self.before_restore(),
            Restored => self.restored(),
            Fenced => return None,
        })
    }

    fn validate(&self) -> Result<(), Rejected> {
        use RollbackEvent as E;
        use RollbackPhase as P;
        if self.schema_version != SCHEMA_VERSION || self.purpose != PURPOSE || !self.binding.valid()
            || self.metadata.as_ref().is_some_and(|metadata| !metadata.valid())
            || self.predecessor_sha256.as_deref().is_some_and(|v| !digest(v))
            || (self.sequence == 0) != self.predecessor_sha256.is_none()
            || self.observed != self.expected()
        { return Err(Rejected); }
        let valid = match (self.phase, self.event, self.sequence, self.restore_from_rejected) {
            (P::Prepared, None, 0, false)
            | (P::BackupIntent, Some(E::BeginBackup), 1, false)
            | (P::BackedUp, Some(E::ConfirmBackup), 2, false)
            | (P::ActivationIntent, Some(E::BeginActivation), 3, false)
            | (P::Activated, Some(E::ConfirmActivation), 4, false)
            | (P::RejectIntent, Some(E::BeginReject), 5, false)
            | (P::RejectedCandidate, Some(E::ConfirmRejected), 6, false)
            | (P::RestoreIntent, Some(E::BeginRestore), 3, false)
            | (P::RestoreIntent, Some(E::BeginRestore), 7, true)
            | (P::Restored, Some(E::ConfirmRestored), 4, false)
            | (P::Restored, Some(E::ConfirmRestored), 8, true)
            | (P::Committed, Some(E::Commit), 5, false)
            | (P::Cancelled, Some(E::Cancel), 1, false)
            | (P::Fenced, Some(E::Fence), 1..=7, false)
            | (P::Fenced, Some(E::Fence), 8, true) => true,
            _ => false,
        };
        if valid { Ok(()) } else { Err(Rejected) }
    }

    /// Returns a fresh receipt to persist exclusively before any effect.
    /// Completion events accept only the exact post-effect layout. An unknown
    /// outcome must become a terminal fence, never an implicit rollback.
    pub fn transition(&self, event: RollbackEvent, observed: &ObservedState) -> Result<Self, Rejected> {
        self.validate()?;
        if self.phase.terminal() { return Err(Rejected); }
        use RollbackEvent as E;
        use RollbackPhase as P;
        let phase = match (self.phase, event) {
            (P::Prepared, E::BeginBackup) => P::BackupIntent,
            (P::BackupIntent, E::ConfirmBackup) => P::BackedUp,
            (P::BackedUp, E::BeginActivation) => P::ActivationIntent,
            (P::ActivationIntent, E::ConfirmActivation) => P::Activated,
            (P::Activated, E::BeginReject) => P::RejectIntent,
            (P::RejectIntent, E::ConfirmRejected) => P::RejectedCandidate,
            (P::BackedUp | P::RejectedCandidate, E::BeginRestore) => P::RestoreIntent,
            (P::RestoreIntent, E::ConfirmRestored) => P::Restored,
            (P::Activated, E::Commit) => P::Committed,
            (P::Prepared, E::Cancel) => P::Cancelled,
            (_, E::Fence) => P::Fenced,
            _ => return Err(Rejected),
        };
        let next = Self {
            schema_version: self.schema_version,
            purpose: self.purpose.clone(),
            binding: self.binding.clone(),
            metadata: self.metadata.clone(),
            sequence: self.sequence.checked_add(1).ok_or(Rejected)?,
            predecessor_sha256: Some(format!("{:x}", Sha256::digest(self.encode()?))),
            event: Some(event),
            phase,
            restore_from_rejected: self.restore_from_rejected || self.phase == P::RejectedCandidate && event == E::BeginRestore,
            observed: (event != E::Fence).then(|| observed.clone()),
        };
        next.validate()?;
        Ok(next)
    }

    /// The persisted intent permits exactly one effect only after a fresh
    /// complete pre-layout observation. The already completed layout must be
    /// confirmed through transition instead; it never permits repeating an effect.
    pub fn authorize_effect(&self, observed: &ObservedState) -> Result<RollbackEffect, Rejected> {
        self.validate()?;
        if self.expected().as_ref() != Some(observed) { return Err(Rejected); }
        use RollbackEffect as E;
        use RollbackPhase as P;
        match self.phase {
            P::BackupIntent => Ok(E::MoveActiveToBackup),
            P::ActivationIntent => Ok(E::MoveCandidateToActive),
            P::RejectIntent => Ok(E::MoveActiveToRejected),
            P::RestoreIntent => Ok(E::MoveBackupToActive),
            _ => Err(Rejected),
        }
    }

    /// True only for the exact complete layout represented by this validated
    /// record. A fenced receipt makes no claim about current layout.
    pub fn matches_observed(&self, observed: &ObservedState) -> bool {
        self.validate().is_ok() && self.expected().as_ref() == Some(observed)
    }

    pub fn pending_confirmation(&self) -> Option<RollbackEvent> {
        use RollbackEvent as E;
        use RollbackPhase as P;
        match self.phase {
            P::BackupIntent => Some(E::ConfirmBackup),
            P::ActivationIntent => Some(E::ConfirmActivation),
            P::RejectIntent => Some(E::ConfirmRejected),
            P::RestoreIntent => Some(E::ConfirmRestored),
            _ => None,
        }
    }

    /// Reopening an intent accepts one of two exact observations. Seeing the
    /// pre-layout leaves the effect pending; seeing the post-layout permits
    /// only the corresponding journal confirmation. Partial and foreign
    /// layouts require a fence. A terminal receipt cannot grant a new effect.
    pub fn classify_recovery(&self, observed: &ObservedState) -> Result<RollbackRecovery, Rejected> {
        self.validate()?;
        if self.phase == RollbackPhase::Fenced {
            return Ok(RollbackRecovery::Terminal);
        }
        if self.matches_observed(observed) {
            if self.phase.terminal() {
                return Ok(RollbackRecovery::Terminal);
            }
            return Ok(match self.pending_confirmation() {
                Some(_) => RollbackRecovery::PendingEffect(self.authorize_effect(observed)?),
                None => RollbackRecovery::Stable,
            });
        }
        if let Some(confirmation) = self.pending_confirmation() {
            if self.transition(confirmation, observed).is_ok() {
                return Ok(RollbackRecovery::ConfirmEffect(confirmation));
            }
        }
        Ok(RollbackRecovery::FenceRequired)
    }

    /// Journal-only recovery. A confirmed post-layout can append the exact
    /// confirmation; an unmatched live layout can append a terminal fence.
    /// A matching pre-layout cannot create a new intent or perform an effect.
    /// A mismatched terminal receipt remains terminal and returns rejection.
    pub fn recovery_successor(&self, observed: &ObservedState) -> Result<Option<Self>, Rejected> {
        match self.classify_recovery(observed)? {
            RollbackRecovery::ConfirmEffect(event) => self.transition(event, observed).map(Some),
            RollbackRecovery::FenceRequired => self.transition(RollbackEvent::Fence, observed).map(Some),
            RollbackRecovery::Stable | RollbackRecovery::PendingEffect(_) | RollbackRecovery::Terminal => Ok(None),
        }
    }

    pub fn verify_successor(&self, next: &Self, event: RollbackEvent, observed: &ObservedState) -> Result<(), Rejected> {
        if &self.transition(event, observed)? == next { Ok(()) } else { Err(Rejected) }
    }

    /// Validate an entire append-only record chain from the independently
    /// verified initial receipt. Historical observations alone grant no action.
    pub fn verify_chain_successor(&self, next: &Self) -> Result<(), Rejected> {
        self.verify_successor(next, next.event.ok_or(Rejected)?,
            next.observed.as_ref().unwrap_or(&ObservedState::default()))
    }

    pub fn encode(&self) -> Result<Vec<u8>, Rejected> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| Rejected)?;
        if bytes.len() > MAX_BYTES { Err(Rejected) } else { Ok(bytes) }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Rejected> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES { return Err(Rejected); }
        let record: Self = serde_json::from_slice(bytes).map_err(|_| Rejected)?;
        if record.encode()?.as_slice() != bytes { return Err(Rejected); }
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> RollbackBinding {
        RollbackBinding {
            transaction_id: "stage-0123".into(),
            destination_identity: "1:10".into(),
            original: PayloadIdentity { file_identity: "1:11".into(), sha256: "a".repeat(64) },
            candidate: PayloadIdentity { file_identity: "1:12".into(), sha256: "b".repeat(64) },
        }
    }
    fn initial() -> (RollbackJournal, ObservedState) {
        let binding = binding();
        let observed = ObservedState { active: Some(binding.original.clone()),
            candidate: Some(binding.candidate.clone()), backup: None, rejected: None };
        (RollbackJournal::new(binding, &observed).unwrap(), observed)
    }
    fn advance(current: &RollbackJournal, event: RollbackEvent, observed: &ObservedState) -> RollbackJournal {
        let next = current.transition(event, observed).unwrap();
        assert_eq!(RollbackJournal::decode(&next.encode().unwrap()).unwrap(), next);
        current.verify_successor(&next, event, observed).unwrap();
        current.verify_chain_successor(&next).unwrap();
        next
    }

    #[test]
    fn exact_rollback_intents_bind_pre_and_post_layouts_and_retain_both_payloads() {
        use RollbackEffect as A;
        use RollbackEvent as E;
        let (prepared, mut state) = initial();
        assert!(prepared.authorize_effect(&state).is_err());
        assert!(prepared.transition(E::ConfirmBackup, &state).is_err());

        let intent = advance(&prepared, E::BeginBackup, &state);
        assert_eq!(intent.authorize_effect(&state), Ok(A::MoveActiveToBackup));
        assert!(intent.transition(E::ConfirmBackup, &state).is_err());
        state.backup = state.active.take();
        assert!(intent.authorize_effect(&state).is_err());
        let backed_up = advance(&intent, E::ConfirmBackup, &state);

        let intent = advance(&backed_up, E::BeginActivation, &state);
        assert_eq!(intent.authorize_effect(&state), Ok(A::MoveCandidateToActive));
        state.active = state.candidate.take();
        let activated = advance(&intent, E::ConfirmActivation, &state);
        assert!(activated.transition(E::BeginRestore, &state).is_err());

        let intent = advance(&activated, E::BeginReject, &state);
        assert_eq!(intent.authorize_effect(&state), Ok(A::MoveActiveToRejected));
        state.rejected = state.active.take();
        let rejected = advance(&intent, E::ConfirmRejected, &state);

        let intent = advance(&rejected, E::BeginRestore, &state);
        assert_eq!(intent.authorize_effect(&state), Ok(A::MoveBackupToActive));
        state.active = state.backup.take();
        let restored = advance(&intent, E::ConfirmRestored, &state);
        assert_eq!(restored.phase(), RollbackPhase::Restored);
        assert_eq!(state.active.as_ref(), Some(&restored.binding().original));
        assert_eq!(state.rejected.as_ref(), Some(&restored.binding().candidate));
        assert!(restored.transition(E::BeginBackup, &state).is_err());
    }

    #[test]
    fn recovery_classifies_every_pending_pre_and_post_layout_without_replay() {
        use RollbackEffect as A;
        use RollbackEvent as E;
        use RollbackRecovery as R;
        let (prepared, mut state) = initial();
        assert_eq!(prepared.classify_recovery(&state), Ok(R::Stable));
        assert!(prepared.recovery_successor(&state).unwrap().is_none());

        let stages = [
            (E::BeginBackup, E::ConfirmBackup, A::MoveActiveToBackup),
            (E::BeginActivation, E::ConfirmActivation, A::MoveCandidateToActive),
            (E::BeginReject, E::ConfirmRejected, A::MoveActiveToRejected),
            (E::BeginRestore, E::ConfirmRestored, A::MoveBackupToActive),
        ];
        let mut journal = prepared;
        for (begin, confirm, effect) in stages {
            let intent = advance(&journal, begin, &state);
            assert_eq!(intent.classify_recovery(&state), Ok(R::PendingEffect(effect)));
            assert!(intent.recovery_successor(&state).unwrap().is_none());
            assert_eq!(intent.pending_confirmation(), Some(confirm));
            let mut foreign = state.clone();
            foreign.backup = Some(PayloadIdentity { file_identity: "1:99".into(), sha256: "a".repeat(64) });
            assert_eq!(intent.classify_recovery(&foreign), Ok(R::FenceRequired));
            let fence = intent.recovery_successor(&foreign).unwrap().unwrap();
            assert_eq!(fence.phase(), RollbackPhase::Fenced);
            assert_eq!(fence.classify_recovery(&state), Ok(R::Terminal));
            assert!(fence.recovery_successor(&state).unwrap().is_none());
            match effect {
                A::MoveActiveToBackup => state.backup = state.active.take(),
                A::MoveCandidateToActive => state.active = state.candidate.take(),
                A::MoveActiveToRejected => state.rejected = state.active.take(),
                A::MoveBackupToActive => state.active = state.backup.take(),
            }
            assert!(intent.authorize_effect(&state).is_err());
            assert_eq!(intent.classify_recovery(&state), Ok(R::ConfirmEffect(confirm)));
            journal = intent.recovery_successor(&state).unwrap().unwrap();
            intent.verify_chain_successor(&journal).unwrap();
        }
        assert_eq!(journal.phase(), RollbackPhase::Restored);
        assert_eq!(journal.classify_recovery(&state), Ok(R::Terminal));
        assert_eq!(journal.classify_recovery(&ObservedState::default()), Ok(R::FenceRequired));
        assert!(journal.recovery_successor(&ObservedState::default()).is_err());
    }

    #[test]
    fn recovery_restore_before_activation_requires_candidate_in_original_slot() {
        use RollbackEvent as E;
        use RollbackRecovery as R;
        let (prepared, mut state) = initial();
        let intent = advance(&prepared, E::BeginBackup, &state);
        state.backup = state.active.take();
        let backed_up = advance(&intent, E::ConfirmBackup, &state);
        let restore = advance(&backed_up, E::BeginRestore, &state);
        state.active = state.backup.take();
        assert_eq!(restore.classify_recovery(&state), Ok(R::ConfirmEffect(E::ConfirmRestored)));
        let mut wrong = state.clone();
        wrong.rejected = wrong.candidate.take();
        assert_eq!(restore.classify_recovery(&wrong), Ok(R::FenceRequired));
    }

    #[test]
    fn restore_before_activation_and_foreign_observations_are_distinct() {
        use RollbackEvent as E;
        let (prepared, mut state) = initial();
        let intent = advance(&prepared, E::BeginBackup, &state);
        let foreign = ObservedState { active: Some(PayloadIdentity {
            file_identity: "1:99".into(), sha256: "a".repeat(64) }), ..state.clone() };
        assert!(intent.authorize_effect(&foreign).is_err());
        let fenced = advance(&intent, E::Fence, &foreign);
        assert!(fenced.authorize_effect(&state).is_err());
        assert!(fenced.transition(E::ConfirmBackup, &state).is_err());
        state.backup = state.active.take();
        let backed_up = advance(&intent, E::ConfirmBackup, &state);
        let restore = advance(&backed_up, E::BeginRestore, &state);
        state.active = state.backup.take();
        let restored = advance(&restore, E::ConfirmRestored, &state);
        assert_eq!(restored.phase(), RollbackPhase::Restored);
        assert_eq!(state.candidate.as_ref(), Some(&restored.binding().candidate));

        let mut forged = restore.encode().unwrap();
        forged.extend_from_slice(b" ");
        assert!(RollbackJournal::decode(&forged).is_err());
        assert!(prepared.verify_chain_successor(&restored).is_err());
    }
}
