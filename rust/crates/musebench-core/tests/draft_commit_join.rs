use musebench_core::{code_protocol::{CodeDraftSaveParams,CodeDraftSaveEvidence,CodeMethod,CodeShelf,MutationReceipt},model::{PromptShelfState,DraftSaveState}};
use serde_json::json;

fn prepared(outcome: &str, evidence_text: &str) -> PromptShelfState {
    let initial: CodeDraftSaveParams=serde_json::from_value(json!({"owner":{"projectId":"p","taskId":"t"},"expectedDraftRevision":"1","text":"before","mode":"chat","files":[],"images":[],"annotations":[]})).unwrap();
    let mut model=PromptShelfState::new("source-generation".into(),initial);
    model.edit_text("saved words").unwrap();model.begin("save-1",CodeMethod::CodeDraftSave).unwrap();
    let mut value=json!({"operationId":"save-1","method":"code.draft.save","target":{"projectId":"p","taskId":"t"},"outcome":outcome,"stateRevision":"2"});
    if outcome=="applied" {value["value"]=json!({"owner":{"projectId":"p","taskId":"t"},"draft":{"text":evidence_text,"mode":"chat","files":[],"images":[],"annotations":[]}});} else {value["error"]=json!({"code":"unknown","message":"unconfirmed"});}
    let receipt:MutationReceipt<CodeDraftSaveEvidence>=serde_json::from_value(value).unwrap();let _=model.saved(receipt);model
}
fn shelf(text:&str,revision:&str)->CodeShelf{serde_json::from_value(json!({"draft":{"text":text,"mode":"chat","files":[],"images":[],"annotations":[]},"entries":[],"draftRevision":revision})).unwrap()}
#[test]
fn exact_causal_save_yields_one_confirmation() {
    let mut model=prepared("applied","saved words");
    assert!(model.load_read(shelf("saved words","2"),true).unwrap());
    assert!(model.take_verified_draft_commit().is_none());
    assert!(!model.load_read(shelf("saved words","2"),false).unwrap());
    let fact=model.take_verified_draft_commit().unwrap();
    assert_eq!(fact.operation_id,"save-1");assert_eq!(fact.revision.0,2);
    assert!(model.take_verified_draft_commit().is_none());
}
#[test]
fn mismatched_or_unconfirmed_input_never_confirms() {
    let mut mismatch=prepared("applied","different");assert!(mismatch.is_unknown());assert!(mismatch.take_verified_draft_commit().is_none());
    let mut unknown=prepared("unknown","");assert!(unknown.is_unknown());let _=unknown.load_read(shelf("saved words","2"),false);assert!(unknown.take_verified_draft_commit().is_none());
    for (text,revision) in [("different","2"),("saved words","0")] {let mut model=prepared("applied","saved words");assert!(model.load_read(shelf(text,revision),false).is_err());assert_eq!(model.state,DraftSaveState::Conflict);assert!(model.take_verified_draft_commit().is_none());assert_eq!(model.draft.text,"saved words");}
}

#[test]
fn empty_plan_normalizes_to_null_without_unknown_or_commit_fact() {
    let initial:CodeDraftSaveParams=serde_json::from_value(json!({"owner":{"projectId":"p","taskId":"t"},"expectedDraftRevision":"1","text":"before","mode":"plan","files":[],"images":[],"annotations":[]})).unwrap();
    let mut model=PromptShelfState::new("source-generation".into(),initial);model.edit_text("").unwrap();model.begin("clear",CodeMethod::CodeDraftSave).unwrap();
    let receipt:MutationReceipt<CodeDraftSaveEvidence>=serde_json::from_value(json!({"operationId":"clear","method":"code.draft.save","target":{"projectId":"p","taskId":"t"},"outcome":"applied","stateRevision":"2","value":{"owner":{"projectId":"p","taskId":"t"},"draft":null}})).unwrap();
    model.saved(receipt).unwrap();assert!(!model.is_unknown());
    let read:CodeShelf=serde_json::from_value(json!({"draft":null,"entries":[],"draftRevision":"2"})).unwrap();
    assert!(!model.load_read(read,false).unwrap());assert!(!model.is_pending());assert!(!model.is_dirty());assert!(model.take_verified_draft_commit().is_none());
}

#[test]
fn matching_causally_read_idempotent_save_can_keep_revision() {
    let mut model=prepared("applied","saved words");
    assert!(!model.load_read(shelf("saved words","1"),false).unwrap());
    let fact=model.take_verified_draft_commit().unwrap();
    assert_eq!(fact.operation_id,"save-1");assert_eq!(fact.revision.0,1);
    assert!(model.take_verified_draft_commit().is_none());
}

#[test]
fn causal_content_conflict_can_be_reviewed_without_losing_edits() {
    let mut model=prepared("applied","saved words");
    assert!(model.load_read(shelf("other writer","2"),false).is_err());
    assert_eq!(model.draft.text,"saved words");
    assert!(model.can_review_conflict());
    assert!(model.take_verified_draft_commit().is_none());
    model.review_conflict().unwrap();
    assert_eq!(model.draft.expected_draft_revision.0,2);
    assert!(model.is_dirty());
    model.begin("reviewed-save",CodeMethod::CodeDraftSave).unwrap();
    let mut unchanged_revision=prepared("applied","saved words");
    assert!(unchanged_revision.load_read(shelf("other writer","1"),false).is_err());
    assert!(unchanged_revision.can_review_conflict());
    assert!(unchanged_revision.take_verified_draft_commit().is_none());
    assert_eq!(unchanged_revision.draft.text,"saved words");
    let mut stale=prepared("applied","saved words");
    assert!(stale.load_read(shelf("other writer","0"),false).is_err());
    assert!(!stale.can_review_conflict());
    assert_eq!(stale.draft.expected_draft_revision.0,1);
}
