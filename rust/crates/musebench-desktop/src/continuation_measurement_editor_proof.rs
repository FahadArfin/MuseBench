//! Private editor measurement evidence. Only the guarded editor owner calls mint in production.
use crate::continuation_measurement_ledger::{ReceiptBinding, ViewIdentity};

#[cfg_attr(test, derive(Clone))]
pub(crate) struct EditorOpenFacts {
    pub phase: ReceiptBinding,
    pub action_id: String,
    pub item_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub observer_serial: u64,
    pub paint_serial: u64,
    pub saved_revision: u64,
    pub edit_sequence: u64,
    pub saved_sequence: u64,
    pub title: String,
    pub document_sha256: String,
    pub content_sha256: String,
    pub snapshot_source: String,
    pub dirty: bool,
    pub outcome_unknown: bool,
    pub pending_mutations: u64,
    pub pending_transfers: u64,
    pub pending_drafts: u64,
    pub pending_asset_streams: u64,
    pub flush_state: String,
}
/// Single-use; constructor is an internal trusted-code boundary, not a Rust friend restriction.
pub(crate) struct EditorOpenProof {
    facts: EditorOpenFacts,
}
impl EditorOpenProof {
    pub(crate) fn mint(facts: EditorOpenFacts) -> Self {
        Self { facts }
    }
    pub(crate) fn facts(&self) -> &EditorOpenFacts {
        &self.facts
    }
    pub(crate) fn into_facts(self) -> EditorOpenFacts {
        self.facts
    }
}

// Tests-first declarations only. No production constructor/mint exists yet.
#[derive(Clone, Debug)]
pub(crate) enum EditorMutationJoin {
    Baseline,
    Input {
        input_serial: u64,
        observation_id: String,
        observation_sequence: u64,
    },
    Command {
        operation: crate::continuation_measurement_contract::MeasurementOperation,
        callback_sequence: u64,
    },
}
pub(crate) struct EditorMutationFacts {
    pub snapshot: EditorOpenFacts,
    pub join: EditorMutationJoin,
    pub retained_sequence: Option<u64>,
    pub non_title_sha256: Option<String>,
}
pub(crate) struct EditorMutationProof {
    pub(crate) facts: EditorMutationFacts,
}
impl EditorMutationProof {
    pub(crate) fn mint(facts: EditorMutationFacts) -> Self {
        Self { facts }
    }
    #[cfg(test)]
    pub(crate) fn test_mint(facts: EditorMutationFacts) -> Self {
        Self::mint(facts)
    }
}
pub(crate) struct EditorInputPermit {
    pub(crate) action_id: String,
    pub(crate) input_serial: u64,
    pub(crate) observation_id: String,
    pub(crate) observation_sequence: u64,
    pub(crate) layout_epoch: u64,
}
pub(crate) struct EditorCommandProof {
    pub(crate) action_id: String,
    pub(crate) callback_sequence: u64,
}
impl EditorCommandProof {
    pub(crate) fn mint(action_id: String, callback_sequence: u64) -> Self {
        Self {
            action_id,
            callback_sequence,
        }
    }
    #[cfg(test)]
    pub(crate) fn test_mint(action_id: String, callback_sequence: u64) -> Self {
        Self::mint(action_id, callback_sequence)
    }
}
pub(crate) struct EditorCompletionProof {
    pub(crate) observation: EditorMutationProof,
    pub(crate) input: Option<EditorInputPermit>,
    pub(crate) command: Option<EditorCommandProof>,
}
impl EditorCompletionProof {
    pub(crate) fn input(observation: EditorMutationProof, input: EditorInputPermit) -> Self {
        Self {
            observation,
            input: Some(input),
            command: None,
        }
    }
    #[cfg(test)]
    pub(crate) fn test_input(observation: EditorMutationProof, input: EditorInputPermit) -> Self {
        Self::input(observation, input)
    }
    pub(crate) fn command(observation: EditorMutationProof, command: EditorCommandProof) -> Self {
        Self {
            observation,
            input: None,
            command: Some(command),
        }
    }
    #[cfg(test)]
    pub(crate) fn test_command(
        observation: EditorMutationProof,
        command: EditorCommandProof,
    ) -> Self {
        Self::command(observation, command)
    }
}

/// Single-use checked input evidence; production mint is reserved for the actual editor owner.
pub(crate) struct EditorInputEvidence {
    pub(crate) action_id: String,
    pub(crate) view: ViewIdentity,
    pub(crate) source_id: String,
    pub(crate) revision: u64,
    pub(crate) input_serial: u64,
    pub(crate) content_sha256: String,
    pub(crate) layout_epoch: u64,
}
// Move-only fresh source observation, separate from ledger action completion.
pub(crate) struct PreparedEditorFacts {
    pub(crate) phase: ReceiptBinding,
    pub(crate) action_id: String,
    pub(crate) item_id: String,
    pub(crate) kind: String,
    pub(crate) saved_revision: u64,
    pub(crate) document_sha256: String,
    pub(crate) generation: String,
    pub(crate) view: ViewIdentity,
    pub(crate) paint_serial: u64,
    pub(crate) observer_serial: u64,
}
pub(crate) struct PreparedEditorWitness { facts: PreparedEditorFacts }
impl PreparedEditorWitness {
    pub(crate) fn mint(facts: PreparedEditorFacts) -> Self { Self { facts } }
    pub(crate) fn facts(&self) -> &PreparedEditorFacts { &self.facts }
    pub(crate) fn into_facts(self) -> PreparedEditorFacts { self.facts }
}
