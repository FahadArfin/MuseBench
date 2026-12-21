//! Disposable fixture storage. Receipts describe ownership; only retained handles authorize it.
mod inventory;
pub(crate) use inventory::SUPPORTED_DDL;
mod closed_code;
pub use closed_code::clone_closed_code;
mod lease;
mod snapshot;
mod sqlite;
mod review;
pub(crate) mod sites_launch_settings;
#[cfg(windows)]
pub use review::{prepare_local_migration_batch, LocalMigrationBatch};
pub use review::{review_migration_snapshot, rehearse_migration_snapshot, MigrationReview, MigrationRehearsal, reconcile_migration_drafts, DraftReconciliation, prepare_draft_conflicts, DraftConflictReview, DraftConflict, DraftResolution, prepare_local_migration, review_local_migration_source, prepare_local_migration_from_review, prepare_local_rollback, LocalMigrationChoice, LocalMigrationSourceReview, LocalMigrationPreparation, LocalMigrationCommit, LocalMigrationRollback};
pub(crate) use review::verify_migration_profile_ready;
#[cfg(windows)]
pub(crate) use review::verify_work_export;
#[cfg(all(test,windows))]
pub(crate) use review::test_work_input_cache;
#[cfg(windows)]
pub(crate) use review::{portable_preferences_payload, portable_finance_manifest, portable_pins_payload};
#[cfg(windows)]
pub(crate) use review::initialize_missing_migration_controller;
pub use lease::{FixtureCapability, LeaseMode, OwnerReceipt, ProfileLease, StorageError};
pub use snapshot::{
    snapshot_controller, JournalStage, OwnedStagePath, ProfileCaptureReceipt, ProfileFileReceipt,
    ProfileSnapshotHost, SnapshotJob, SnapshotReceipt, VerifiedSnapshot,
};
pub use sqlite::{
    inspect_owned_store, read_table_page, write_fixture_draft, DraftKey, DraftWriteReceipt,
    ExpectedDraftBytes, RawJson, StoreSession,
};

pub mod local_migration_code;

#[cfg(all(test, windows))]
pub(crate) use review::{publish_migration_outputs_with_boundary, MigrationOutputFile, MigrationOutputDirectory};
