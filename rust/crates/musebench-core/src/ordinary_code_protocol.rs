//! C0 generated ordinary Code contract. No native owner or worker registration.
use crate::protocol::{valid_identifier, Revision, MAX_FRAME_BYTES};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
pub const ORDINARY_CODE_PROTOCOL: u8 = 2;
pub const ORDINARY_CODE_SCOPE: &str = "ordinary-code-v1";
pub const ORDINARY_CODE_METHODS: &[&str] = &[
    "hello",
    "history.read",
    "messageText.read",
    "state.ack",
    "shutdown",
    "code.snapshot",
    "code.projects.page",
    "code.tasks.page",
    "code.task.read",
    "code.project.create",
    "code.project.open",
    "code.project.select",
    "code.task.select",
    "code.task.create",
    "code.task.rename",
    "code.task.flags",
    "code.task.delete",
    "code.sidebar.move",
    "code.instructions.set",
    "code.memories.set",
    "code.lesson.propose",
    "code.lesson.decide",
    "code.worktrees.read",
    "code.worktree.create",
    "code.worktree.open",
    "code.worktree.recover",
    "code.worktree.archive",
    "code.worktree.restore",
    "code.worktree.setup",
    "code.history.find",
    "code.chats.search",
    "code.context.inspect",
    "code.context.recent.prepare",
    "code.context.recent.stage",
    "code.context.recent.remove",
    "code.context.recent.preference",
    "code.draft.save",
    "code.draft.transfer",
    "code.prompts.read",
    "code.prompts.park",
    "code.prompts.restore",
    "code.prompts.remove",
    "code.image.import",
    "code.image.read",
    "code.import.prepare",
    "code.import.read",
    "code.import.search",
    "code.import.confirm",
    "code.import.discard",
    "code.import.remove",
    "code.review.diff",
    "code.review.file",
    "code.review.filePage",
    "code.review.checkpoint",
    "code.review.run",
    "code.review.feedback",
    "code.output.read",
    "code.source.navigate",
    "code.plan.update",
    "code.plan.approve",
    "code.review.mark",
    "code.review.accept",
    "code.checkpoint.restore",
    "code.actions.read",
    "code.actions.save",
    "code.actions.run",
    "code.validation.save",
    "code.validation.run",
    "code.check.run",
    "code.check.cancel",
    "code.preview.start",
    "code.preview.stop",
    "code.preview.inspect",
    "code.runtime.connect",
    "code.runtime.disconnect",
    "code.runtime.access",
    "code.runtime.options",
    "code.runtime.models",
    "code.message.send",
    "code.runtime.approval",
    "code.runtime.input",
    "code.queue.add",
    "code.queue.move",
    "code.queue.beginEdit",
    "code.queue.edit",
    "code.queue.send",
    "code.queue.steer",
    "code.queue.remove",
    "code.queue.pause",
    "code.queue.resume",
    "code.queue.enabled",
    "code.message.steer",
    "code.chat.fork",
    "code.chat.side",
    "code.queue.side",
    "code.workflow.save",
    "code.workflow.delete",
    "code.workflow.queue",
    "code.context.handoff",
    "code.goal.set",
    "code.goal.continue",
    "code.goal.pause",
    "code.reviewer.create",
    "code.reviewer.integrate",
    "code.reviewer.cancel",
    "code.child.inspect",
    "code.child.send",
    "code.child.followup",
    "code.child.interrupt",
    "code.child.stop",
    "code.child.resume",
    "code.child.reopen",
    "code.child.close",
    "code.child.readResult",
    "code.child.retry",
    "code.child.skip",
    "code.session.compact",
    "code.session.recover",
    "code.work.stop",
    "code.mcp.read",
    "code.discovery.inspect",
    "code.activity.read",
    "code.activity.mark",
    "code.refresh",
    "code.error.clear",
];
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryHelloParams {
    #[serde(rename = "capabilities")]
    pub capabilities: Vec<OrdinaryHelloParamsCapabilitiesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryHelloParamsCapabilitiesItem {
    #[serde(rename = "code.ordinary.exec.v1")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryHistoryReadParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pageSize")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryMessageTextReadParams {
    #[serde(rename = "bodyRef")]
    pub body_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryStateAckParams {
    #[serde(rename = "revision")]
    pub revision: Revision,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryShutdownParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "reason")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSnapshotParams {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectsPageParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pageSize")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTasksPageParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pageSize")]
    pub page_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(rename = "includeArchived")]
    pub include_archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskReadParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeTaskReadParamsTarget,
    #[serde(rename = "section")]
    pub section: OrdinaryCodeTaskReadParamsSection,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskReadParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeTaskReadParamsSection {
    #[serde(rename = "summary")]
    V0,
    #[serde(rename = "runtime")]
    V1,
    #[serde(rename = "queue")]
    V2,
    #[serde(rename = "activity")]
    V3,
    #[serde(rename = "review")]
    V4,
    #[serde(rename = "session")]
    V5,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectCreateParams {
    #[serde(rename = "target")]
    pub target: Option<OrdinaryCodeProjectCreateParamsTarget>,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeProjectCreateParamsExpected,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "goals")]
    pub goals: String,
    #[serde(rename = "context")]
    pub context: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "template")]
    pub template: Option<OrdinaryCodeProjectCreateParamsTemplate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectCreateParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectCreateParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeProjectCreateParamsTemplate {
    #[serde(rename = "tea-store")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectOpenParams {
    #[serde(rename = "target")]
    pub target: Option<OrdinaryCodeProjectOpenParamsTarget>,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeProjectOpenParamsExpected,
    #[serde(rename = "projectCapability")]
    pub project_capability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectOpenParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectOpenParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectSelectParams {
    #[serde(rename = "target")]
    pub target: Option<OrdinaryCodeProjectSelectParamsTarget>,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeProjectSelectParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectSelectParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeProjectSelectParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskSelectParams {
    #[serde(rename = "target")]
    pub target: Option<OrdinaryCodeTaskSelectParamsTarget>,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeTaskSelectParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "searchProjectId")]
    pub search_project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "searchArchived")]
    pub search_archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskSelectParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskSelectParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskCreateParams {
    #[serde(rename = "target")]
    pub target: Option<OrdinaryCodeTaskCreateParamsTarget>,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeTaskCreateParamsExpected,
    #[serde(rename = "request")]
    pub request: String,
    #[serde(rename = "mode")]
    pub mode: OrdinaryCodeTaskCreateParamsMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "runOptions")]
    pub run_options: Option<OrdinaryCodeTaskCreateParamsRunOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskCreateParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskCreateParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeTaskCreateParamsMode {
    #[serde(rename = "manual")]
    V0,
    #[serde(rename = "muse")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskCreateParamsRunOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "budget")]
    pub budget: Option<OrdinaryCodeTaskCreateParamsRunOptionsBudget>,
    #[serde(rename = "reasoning")]
    pub reasoning: OrdinaryCodeTaskCreateParamsRunOptionsReasoning,
    #[serde(rename = "approval")]
    pub approval: OrdinaryCodeTaskCreateParamsRunOptionsApproval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeTaskCreateParamsRunOptionsBudget {
    #[serde(rename = "standard")]
    V0,
    #[serde(rename = "extended")]
    V1,
    #[serde(rename = "deep")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeTaskCreateParamsRunOptionsReasoning {
    #[serde(rename = "none")]
    V0,
    #[serde(rename = "minimal")]
    V1,
    #[serde(rename = "low")]
    V2,
    #[serde(rename = "medium")]
    V3,
    #[serde(rename = "high")]
    V4,
    #[serde(rename = "xhigh")]
    V5,
    #[serde(rename = "max")]
    V6,
    #[serde(rename = "ultra")]
    V7,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeTaskCreateParamsRunOptionsApproval {
    #[serde(rename = "ask")]
    V0,
    #[serde(rename = "auto")]
    V1,
    #[serde(rename = "never")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskRenameParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeTaskRenameParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeTaskRenameParamsExpected,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "id")]
    pub id: Option<String>,
    #[serde(rename = "title")]
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskRenameParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskRenameParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskFlagsParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeTaskFlagsParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeTaskFlagsParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pinned")]
    pub pinned: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "archived")]
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskFlagsParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskFlagsParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskDeleteParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeTaskDeleteParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeTaskDeleteParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "allowUnarchived")]
    pub allow_unarchived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskDeleteParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeTaskDeleteParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSidebarMoveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeSidebarMoveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeSidebarMoveParamsExpected,
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeSidebarMoveParamsKind,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "section")]
    pub section: OrdinaryCodeSidebarMoveParamsSection,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "beforeId")]
    pub before_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSidebarMoveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSidebarMoveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeSidebarMoveParamsKind {
    #[serde(rename = "project")]
    V0,
    #[serde(rename = "chat")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeSidebarMoveParamsSection {
    #[serde(rename = "projects")]
    V0,
    #[serde(rename = "project")]
    V1,
    #[serde(rename = "pinned")]
    V2,
    #[serde(rename = "recents")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeInstructionsSetParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeInstructionsSetParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeInstructionsSetParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeInstructionsSetParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeInstructionsSetParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMemoriesSetParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeMemoriesSetParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeMemoriesSetParamsExpected,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMemoriesSetParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMemoriesSetParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeLessonProposeParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeLessonProposeParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeLessonProposeParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "messageId")]
    pub message_id: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "applicability")]
    pub applicability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeLessonProposeParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeLessonProposeParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeLessonDecideParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeLessonDecideParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeLessonDecideParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "decision")]
    pub decision: OrdinaryCodeLessonDecideParamsDecision,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeLessonDecideParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeLessonDecideParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeLessonDecideParamsDecision {
    #[serde(rename = "accept")]
    V0,
    #[serde(rename = "reject")]
    V1,
    #[serde(rename = "revoke")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreesReadParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeCreateParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorktreeCreateParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorktreeCreateParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "branch")]
    pub branch: String,
    #[serde(rename = "base")]
    pub base: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeCreateParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeCreateParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeOpenParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorktreeOpenParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorktreeOpenParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeOpenParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeOpenParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeRecoverParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorktreeRecoverParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorktreeRecoverParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "branch")]
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeRecoverParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeRecoverParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeArchiveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorktreeArchiveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorktreeArchiveParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeArchiveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeArchiveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeRestoreParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorktreeRestoreParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorktreeRestoreParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeRestoreParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeRestoreParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeSetupParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorktreeSetupParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorktreeSetupParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "script")]
    pub script: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeSetupParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorktreeSetupParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeHistoryFindParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "query")]
    pub query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<OrdinaryCodeHistoryFindParamsCursor>,
    #[serde(rename = "direction")]
    pub direction: OrdinaryCodeHistoryFindParamsDirection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeHistoryFindParamsCursor {
    #[serde(rename = "messageId")]
    pub message_id: String,
    #[serde(rename = "offset")]
    pub offset: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeHistoryFindParamsDirection {
    #[serde(rename = "next")]
    V0,
    #[serde(rename = "previous")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatsSearchParams {
    #[serde(rename = "query")]
    pub query: String,
    #[serde(rename = "includeArchived")]
    pub include_archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pageSize")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "files")]
    pub files: Vec<OrdinaryCodeContextInspectParamsFilesItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodeContextInspectParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParamsFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParamsAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeContextInspectParamsAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeContextInspectParamsAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParamsAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeContextInspectParamsAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeContextInspectParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParamsAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParamsAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextInspectParamsAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentPrepareParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeContextRecentPrepareParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeContextRecentPrepareParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "count")]
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentPrepareParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentPrepareParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentStageParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeContextRecentStageParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeContextRecentStageParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "digest")]
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentStageParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentStageParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentRemoveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeContextRecentRemoveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeContextRecentRemoveParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentRemoveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentRemoveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentPreferenceParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeContextRecentPreferenceParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeContextRecentPreferenceParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "enabled")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentPreferenceParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextRecentPreferenceParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParams {
    #[serde(rename = "owner")]
    pub owner: OrdinaryCodeDraftSaveParamsOwner,
    #[serde(rename = "expectedDraftRevision")]
    pub expected_draft_revision: Revision,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "mode")]
    pub mode: OrdinaryCodeDraftSaveParamsMode,
    #[serde(rename = "files")]
    pub files: Vec<OrdinaryCodeDraftSaveParamsFilesItem>,
    #[serde(rename = "images")]
    pub images: Vec<OrdinaryCodeDraftSaveParamsImagesItem>,
    #[serde(rename = "annotations")]
    pub annotations: Vec<OrdinaryCodeDraftSaveParamsAnnotationsItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "textOnly")]
    pub text_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "previousMode")]
    pub previous_mode: Option<OrdinaryCodeDraftSaveParamsPreviousMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "selection")]
    pub selection: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsOwner {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftSaveParamsMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsImagesItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeDraftSaveParamsImagesItemMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodeDraftSaveParamsImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftSaveParamsImagesItemMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsImagesItemAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodeDraftSaveParamsImagesItemAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsImagesItemAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeDraftSaveParamsImagesItemAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftSaveParamsImagesItemAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItem {
    V0(OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV0),
    V1(OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points: Vec<OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeDraftSaveParamsAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeDraftSaveParamsAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeDraftSaveParamsAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeDraftSaveParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftSaveParamsAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftSaveParamsPreviousMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(rename = "targetTaskId")]
    pub target_task_id: String,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeDraftTransferParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpected {
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "mode")]
    pub mode: OrdinaryCodeDraftTransferParamsExpectedMode,
    #[serde(rename = "files")]
    pub files: Vec<OrdinaryCodeDraftTransferParamsExpectedFilesItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "images")]
    pub images: Option<Vec<OrdinaryCodeDraftTransferParamsExpectedImagesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodeDraftTransferParamsExpectedAnnotationsItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "updatedAt")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftTransferParamsExpectedMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedImagesItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeDraftTransferParamsExpectedImagesItemMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftTransferParamsExpectedImagesItemMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItem {
    V0(OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV0),
    V1(OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points:
        Vec<OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedImagesItemAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDraftTransferParamsExpectedAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsReadParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePromptsParkParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpected {
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "mode")]
    pub mode: OrdinaryCodePromptsParkParamsExpectedMode,
    #[serde(rename = "files")]
    pub files: Vec<OrdinaryCodePromptsParkParamsExpectedFilesItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "images")]
    pub images: Option<Vec<OrdinaryCodePromptsParkParamsExpectedImagesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodePromptsParkParamsExpectedAnnotationsItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "updatedAt")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsParkParamsExpectedMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedImagesItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodePromptsParkParamsExpectedImagesItemMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsParkParamsExpectedImagesItemMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItem {
    V0(OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV0),
    V1(OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points: Vec<OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedImagesItemAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodePromptsParkParamsExpectedAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodePromptsParkParamsExpectedAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodePromptsParkParamsExpectedAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodePromptsParkParamsExpectedAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsParkParamsExpectedAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePromptsRestoreParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpected {
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "mode")]
    pub mode: OrdinaryCodePromptsRestoreParamsExpectedMode,
    #[serde(rename = "files")]
    pub files: Vec<OrdinaryCodePromptsRestoreParamsExpectedFilesItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "images")]
    pub images: Option<Vec<OrdinaryCodePromptsRestoreParamsExpectedImagesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "updatedAt")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsRestoreParamsExpectedMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedImagesItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodePromptsRestoreParamsExpectedImagesItemMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsRestoreParamsExpectedImagesItemMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItem {
    V0(OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV0),
    V1(OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points:
        Vec<OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedImagesItemAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRestoreParamsExpectedAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePromptsRemoveParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageImportParams {
    #[serde(rename = "owner")]
    pub owner: OrdinaryCodeImageImportParamsOwner,
    #[serde(rename = "assetCapability")]
    pub asset_capability: String,
    #[serde(rename = "name")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageImportParamsOwner {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "image")]
    pub image: OrdinaryCodeImageReadParamsImage,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParamsImage {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeImageReadParamsImageMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodeImageReadParamsImageAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeImageReadParamsImageMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParamsImageAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodeImageReadParamsImageAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodeImageReadParamsImageAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParamsImageAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeImageReadParamsImageAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeImageReadParamsImageAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeImageReadParamsImageAnnotationMarksItem {
    V0(OrdinaryCodeImageReadParamsImageAnnotationMarksItemV0),
    V1(OrdinaryCodeImageReadParamsImageAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParamsImageAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeImageReadParamsImageAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeImageReadParamsImageAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParamsImageAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeImageReadParamsImageAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points: Vec<OrdinaryCodeImageReadParamsImageAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeImageReadParamsImageAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImageReadParamsImageAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportPrepareParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeImportPrepareParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeImportPrepareParamsExpected,
    #[serde(rename = "sourceCapability")]
    pub source_capability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportPrepareParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportPrepareParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportReadParams {
    #[serde(rename = "token")]
    pub token: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "before")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "messageId")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "offset")]
    pub offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "limit")]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportSearchParams {
    #[serde(rename = "token")]
    pub token: String,
    #[serde(rename = "query")]
    pub query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pageSize")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportConfirmParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeImportConfirmParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeImportConfirmParamsExpected,
    #[serde(rename = "token")]
    pub token: String,
    #[serde(rename = "ids")]
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportConfirmParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportConfirmParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportDiscardParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeImportDiscardParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeImportDiscardParamsExpected,
    #[serde(rename = "token")]
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportDiscardParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportDiscardParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportRemoveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeImportRemoveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeImportRemoveParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportRemoveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeImportRemoveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewDiffParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(rename = "beforeHash")]
    pub before_hash: Option<String>,
    #[serde(rename = "afterHash")]
    pub after_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "checkpointId")]
    pub checkpoint_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewFileParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "scope")]
    pub scope: OrdinaryCodeReviewFileParamsScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "runId")]
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeReviewFileParamsScope {
    #[serde(rename = "run")]
    V0,
    #[serde(rename = "all")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewFilePageParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "scope")]
    pub scope: OrdinaryCodeReviewFilePageParamsScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "runId")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "checkpointId")]
    pub checkpoint_id: Option<String>,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "limit")]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeReviewFilePageParamsScope {
    #[serde(rename = "run")]
    V0,
    #[serde(rename = "all")]
    V1,
    #[serde(rename = "checkpoint")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewCheckpointParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewRunParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "runId")]
    pub run_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewFeedbackParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "side")]
    pub side: OrdinaryCodeReviewFeedbackParamsSide,
    #[serde(rename = "start")]
    pub start: u64,
    #[serde(rename = "end")]
    pub end: u64,
    #[serde(rename = "note")]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeReviewFeedbackParamsSide {
    #[serde(rename = "before")]
    V0,
    #[serde(rename = "after")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeOutputReadParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "id")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "offset")]
    pub offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "query")]
    pub query: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSourceNavigateParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "operation")]
    pub operation: OrdinaryCodeSourceNavigateParamsOperation,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "line")]
    pub line: u64,
    #[serde(rename = "column")]
    pub column: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeSourceNavigateParamsOperation {
    #[serde(rename = "definition")]
    V0,
    #[serde(rename = "references")]
    V1,
    #[serde(rename = "implementation")]
    V2,
    #[serde(rename = "hover")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePlanUpdateParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodePlanUpdateParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePlanUpdateParamsExpected,
    #[serde(rename = "plan")]
    pub plan: String,
    #[serde(rename = "criteria")]
    pub criteria: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePlanUpdateParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePlanUpdateParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePlanApproveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodePlanApproveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePlanApproveParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePlanApproveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePlanApproveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewMarkParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeReviewMarkParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeReviewMarkParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "reviewed")]
    pub reviewed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewMarkParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewMarkParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewAcceptParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeReviewAcceptParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeReviewAcceptParamsExpected,
    #[serde(rename = "revision")]
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewAcceptParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewAcceptParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckpointRestoreParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeCheckpointRestoreParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeCheckpointRestoreParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(rename = "paths")]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckpointRestoreParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckpointRestoreParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsReadParams {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsSaveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeActionsSaveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeActionsSaveParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(rename = "definition")]
    pub definition: OrdinaryCodeActionsSaveParamsDefinition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsSaveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsSaveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsSaveParamsDefinition {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "cwd")]
    pub cwd: String,
    #[serde(rename = "commands")]
    pub commands: OrdinaryCodeActionsSaveParamsDefinitionCommands,
    #[serde(rename = "timeoutSeconds")]
    pub timeout_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsSaveParamsDefinitionCommands {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "win32")]
    pub win32: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "darwin")]
    pub darwin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "linux")]
    pub linux: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsRunParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeActionsRunParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeActionsRunParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(rename = "actionId")]
    pub action_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsRunParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActionsRunParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeValidationSaveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeValidationSaveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeValidationSaveParamsExpected,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "scripts")]
    pub scripts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeValidationSaveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeValidationSaveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeValidationRunParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeValidationRunParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeValidationRunParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeValidationRunParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeValidationRunParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckRunParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeCheckRunParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeCheckRunParamsExpected,
    #[serde(rename = "script")]
    pub script: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckRunParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckRunParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckCancelParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeCheckCancelParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeCheckCancelParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckCancelParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeCheckCancelParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewStartParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodePreviewStartParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePreviewStartParamsExpected,
    #[serde(rename = "script")]
    pub script: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewStartParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewStartParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewStopParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodePreviewStopParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePreviewStopParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewStopParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewStopParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewInspectParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodePreviewInspectParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodePreviewInspectParamsExpected,
    #[serde(rename = "revision")]
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "viewerLeaseId")]
    pub viewer_lease_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewInspectParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodePreviewInspectParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeConnectParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeConnectParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeConnectParamsExpected,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "binaryCapability")]
    pub binary_capability: Option<String>,
    #[serde(rename = "transport")]
    pub transport: OrdinaryCodeRuntimeConnectParamsTransport,
    #[serde(rename = "fullAccess")]
    pub full_access: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "workspaceTools")]
    pub workspace_tools: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeConnectParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeConnectParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeRuntimeConnectParamsTransport {
    #[serde(rename = "exec")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeDisconnectParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeDisconnectParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeDisconnectParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeDisconnectParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeDisconnectParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeAccessParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeAccessParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeAccessParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "fullAccess")]
    pub full_access: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeAccessParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeAccessParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeOptionsParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeOptionsParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeOptionsParamsExpected,
    #[serde(rename = "runOptions")]
    pub run_options: OrdinaryCodeRuntimeOptionsParamsRunOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeOptionsParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeOptionsParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeOptionsParamsRunOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "budget")]
    pub budget: Option<OrdinaryCodeRuntimeOptionsParamsRunOptionsBudget>,
    #[serde(rename = "reasoning")]
    pub reasoning: OrdinaryCodeRuntimeOptionsParamsRunOptionsReasoning,
    #[serde(rename = "approval")]
    pub approval: OrdinaryCodeRuntimeOptionsParamsRunOptionsApproval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeRuntimeOptionsParamsRunOptionsBudget {
    #[serde(rename = "standard")]
    V0,
    #[serde(rename = "extended")]
    V1,
    #[serde(rename = "deep")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeRuntimeOptionsParamsRunOptionsReasoning {
    #[serde(rename = "none")]
    V0,
    #[serde(rename = "minimal")]
    V1,
    #[serde(rename = "low")]
    V2,
    #[serde(rename = "medium")]
    V3,
    #[serde(rename = "high")]
    V4,
    #[serde(rename = "xhigh")]
    V5,
    #[serde(rename = "max")]
    V6,
    #[serde(rename = "ultra")]
    V7,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeRuntimeOptionsParamsRunOptionsApproval {
    #[serde(rename = "ask")]
    V0,
    #[serde(rename = "auto")]
    V1,
    #[serde(rename = "never")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeModelsParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeModelsParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeModelsParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeModelsParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeModelsParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeMessageSendParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeMessageSendParamsExpected,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "mode")]
    pub mode: Option<OrdinaryCodeMessageSendParamsMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "files")]
    pub files: Option<Vec<OrdinaryCodeMessageSendParamsFilesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "images")]
    pub images: Option<Vec<OrdinaryCodeMessageSendParamsImagesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodeMessageSendParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeMessageSendParamsMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsImagesItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeMessageSendParamsImagesItemMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodeMessageSendParamsImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeMessageSendParamsImagesItemMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsImagesItemAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodeMessageSendParamsImagesItemAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsImagesItemAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeMessageSendParamsImagesItemAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeMessageSendParamsImagesItemAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItem {
    V0(OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV0),
    V1(OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points: Vec<OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsImagesItemAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeMessageSendParamsAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeMessageSendParamsAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeMessageSendParamsAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeMessageSendParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSendParamsAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeApprovalParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeApprovalParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeApprovalParamsExpected,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "approvalId")]
    pub approval_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
    #[serde(rename = "decisionToken")]
    pub decision_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeApprovalParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeApprovalParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeInputParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRuntimeInputParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRuntimeInputParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "userInputId")]
    pub user_input_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
    #[serde(rename = "operation")]
    pub operation: OrdinaryCodeRuntimeInputParamsOperation,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "answers")]
    pub answers: Option<Vec<OrdinaryCodeRuntimeInputParamsAnswersItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeInputParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeInputParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeRuntimeInputParamsOperation {
    #[serde(rename = "answer")]
    V0,
    #[serde(rename = "cancel")]
    V1,
    #[serde(rename = "engage")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRuntimeInputParamsAnswersItem {
    #[serde(rename = "questionId")]
    pub question_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "selectedLabel")]
    pub selected_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "selectedLabels")]
    pub selected_labels: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "freeText")]
    pub free_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueAddParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueAddParamsExpected,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "mode")]
    pub mode: Option<OrdinaryCodeQueueAddParamsMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "files")]
    pub files: Option<Vec<OrdinaryCodeQueueAddParamsFilesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "images")]
    pub images: Option<Vec<OrdinaryCodeQueueAddParamsImagesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodeQueueAddParamsAnnotationsItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "runOptions")]
    pub run_options: Option<OrdinaryCodeQueueAddParamsRunOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsImagesItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeQueueAddParamsImagesItemMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotation")]
    pub annotation: Option<OrdinaryCodeQueueAddParamsImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsImagesItemMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsImagesItemAnnotation {
    #[serde(rename = "source")]
    pub source: OrdinaryCodeQueueAddParamsImagesItemAnnotationSource,
    #[serde(rename = "marks")]
    pub marks: Vec<OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsImagesItemAnnotationSource {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "mime")]
    pub mime: OrdinaryCodeQueueAddParamsImagesItemAnnotationSourceMime,
    #[serde(rename = "bytes")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsImagesItemAnnotationSourceMime {
    #[serde(rename = "image/png")]
    V0,
    #[serde(rename = "image/jpeg")]
    V1,
    #[serde(rename = "image/webp")]
    V2,
    #[serde(rename = "image/gif")]
    V3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItem {
    V0(OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV0),
    V1(OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV0 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV0Kind,
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "text")]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    V0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV1 {
    #[serde(rename = "kind")]
    pub kind: OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV1Kind,
    #[serde(rename = "color")]
    pub color: String,
    #[serde(rename = "points")]
    pub points: Vec<OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    V0,
    #[serde(rename = "arrow")]
    V1,
    #[serde(rename = "rect")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsImagesItemAnnotationMarksItemV1PointsItem {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueAddParamsAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeQueueAddParamsAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeQueueAddParamsAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeQueueAddParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueAddParamsRunOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "budget")]
    pub budget: Option<OrdinaryCodeQueueAddParamsRunOptionsBudget>,
    #[serde(rename = "reasoning")]
    pub reasoning: OrdinaryCodeQueueAddParamsRunOptionsReasoning,
    #[serde(rename = "approval")]
    pub approval: OrdinaryCodeQueueAddParamsRunOptionsApproval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsRunOptionsBudget {
    #[serde(rename = "standard")]
    V0,
    #[serde(rename = "extended")]
    V1,
    #[serde(rename = "deep")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsRunOptionsReasoning {
    #[serde(rename = "none")]
    V0,
    #[serde(rename = "minimal")]
    V1,
    #[serde(rename = "low")]
    V2,
    #[serde(rename = "medium")]
    V3,
    #[serde(rename = "high")]
    V4,
    #[serde(rename = "xhigh")]
    V5,
    #[serde(rename = "max")]
    V6,
    #[serde(rename = "ultra")]
    V7,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueAddParamsRunOptionsApproval {
    #[serde(rename = "ask")]
    V0,
    #[serde(rename = "auto")]
    V1,
    #[serde(rename = "never")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueMoveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueMoveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueMoveParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "beforeId")]
    pub before_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueMoveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueMoveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueBeginEditParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueBeginEditParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueBeginEditParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "expectedRevision")]
    pub expected_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueBeginEditParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueBeginEditParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueEditParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueEditParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "expectedRevision")]
    pub expected_revision: u64,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "mode")]
    pub mode: OrdinaryCodeQueueEditParamsMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodeQueueEditParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeQueueEditParamsMode {
    #[serde(rename = "chat")]
    V0,
    #[serde(rename = "plan")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueEditParamsAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeQueueEditParamsAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeQueueEditParamsAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeQueueEditParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEditParamsAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSendParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueSendParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueSendParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "expectedRevision")]
    pub expected_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSendParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSendParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSteerParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueSteerParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueSteerParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "expectedRevision")]
    pub expected_revision: u64,
    #[serde(rename = "expectedTurnId")]
    pub expected_turn_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSteerParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSteerParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueRemoveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueRemoveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueRemoveParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "expectedRevision")]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueRemoveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueRemoveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueuePauseParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueuePauseParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueuePauseParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueuePauseParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueuePauseParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueResumeParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueResumeParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueResumeParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueResumeParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueResumeParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEnabledParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueEnabledParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueEnabledParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "enabled")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEnabledParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueEnabledParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeMessageSteerParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeMessageSteerParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "expectedTurnId")]
    pub expected_turn_id: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "annotations")]
    pub annotations: Option<Vec<OrdinaryCodeMessageSteerParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsAnnotationsItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "page")]
    pub page: String,
    #[serde(rename = "target")]
    pub target: OrdinaryCodeMessageSteerParamsAnnotationsItemTarget,
    #[serde(rename = "note")]
    pub note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styleChanges")]
    pub style_changes: Option<OrdinaryCodeMessageSteerParamsAnnotationsItemStyleChanges>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsAnnotationsItemTarget {
    #[serde(rename = "selector")]
    pub selector: String,
    #[serde(rename = "tag")]
    pub tag: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "rect")]
    pub rect: OrdinaryCodeMessageSteerParamsAnnotationsItemTargetRect,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "styles")]
    pub styles: Option<OrdinaryCodeMessageSteerParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsAnnotationsItemTargetRect {
    #[serde(rename = "x")]
    pub x: f64,
    #[serde(rename = "y")]
    pub y: f64,
    #[serde(rename = "width")]
    pub width: f64,
    #[serde(rename = "height")]
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsAnnotationsItemTargetStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMessageSteerParamsAnnotationsItemStyleChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "color")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "backgroundColor")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "opacity")]
    pub opacity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontFamily")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontSize")]
    pub font_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "fontWeight")]
    pub font_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "lineHeight")]
    pub line_height: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "letterSpacing")]
    pub letter_spacing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "padding")]
    pub padding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "margin")]
    pub margin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "borderRadius")]
    pub border_radius: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "width")]
    pub width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "height")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatForkParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChatForkParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChatForkParamsExpected,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "messageId")]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatForkParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatForkParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatSideParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChatSideParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChatSideParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "text")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatSideParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChatSideParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSideParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeQueueSideParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeQueueSideParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "expectedRevision")]
    pub expected_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSideParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeQueueSideParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowSaveParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorkflowSaveParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorkflowSaveParamsExpected,
    #[serde(rename = "workflow")]
    pub workflow: OrdinaryCodeWorkflowSaveParamsWorkflow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowSaveParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowSaveParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowSaveParamsWorkflow {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "scope")]
    pub scope: Vec<String>,
    #[serde(rename = "checks")]
    pub checks: Vec<String>,
    #[serde(rename = "phases")]
    pub phases: Vec<OrdinaryCodeWorkflowSaveParamsWorkflowPhasesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowSaveParamsWorkflowPhasesItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "requiredChecks")]
    pub required_checks: Option<Vec<String>>,
    #[serde(rename = "title")]
    pub title: String,
    #[serde(rename = "instructions")]
    pub instructions: String,
    #[serde(rename = "budget")]
    pub budget: OrdinaryCodeWorkflowSaveParamsWorkflowPhasesItemBudget,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeWorkflowSaveParamsWorkflowPhasesItemBudget {
    #[serde(rename = "standard")]
    V0,
    #[serde(rename = "extended")]
    V1,
    #[serde(rename = "deep")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowDeleteParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorkflowDeleteParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorkflowDeleteParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowDeleteParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowDeleteParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowQueueParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorkflowQueueParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorkflowQueueParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "workflowId")]
    pub workflow_id: String,
    #[serde(rename = "objective")]
    pub objective: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowQueueParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkflowQueueParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextHandoffParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeContextHandoffParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeContextHandoffParamsExpected,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "sourceTaskId")]
    pub source_task_id: String,
    #[serde(rename = "targetTaskId")]
    pub target_task_id: String,
    #[serde(rename = "text")]
    pub text: String,
    #[serde(rename = "files")]
    pub files: Vec<OrdinaryCodeContextHandoffParamsFilesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextHandoffParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextHandoffParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeContextHandoffParamsFilesItem {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "hash")]
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalSetParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeGoalSetParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeGoalSetParamsExpected,
    #[serde(rename = "objective")]
    pub objective: String,
    #[serde(rename = "status")]
    pub status: OrdinaryCodeGoalSetParamsStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalSetParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalSetParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeGoalSetParamsStatus {
    #[serde(rename = "active")]
    V0,
    #[serde(rename = "paused")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalContinueParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeGoalContinueParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeGoalContinueParamsExpected,
    #[serde(rename = "maxRounds")]
    pub max_rounds: u64,
    #[serde(rename = "minutes")]
    pub minutes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalContinueParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalContinueParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalPauseParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeGoalPauseParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeGoalPauseParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalPauseParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeGoalPauseParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerCreateParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeReviewerCreateParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeReviewerCreateParamsExpected,
    #[serde(rename = "parentTaskId")]
    pub parent_task_id: String,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "role")]
    pub role: OrdinaryCodeReviewerCreateParamsRole,
    #[serde(rename = "question")]
    pub question: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerCreateParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerCreateParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeReviewerCreateParamsRole {
    #[serde(rename = "correctness")]
    V0,
    #[serde(rename = "tests")]
    V1,
    #[serde(rename = "investigator")]
    V2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerIntegrateParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeReviewerIntegrateParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeReviewerIntegrateParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerIntegrateParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerIntegrateParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerCancelParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeReviewerCancelParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeReviewerCancelParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerCancelParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeReviewerCancelParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildInspectParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildInspectParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildInspectParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildInspectParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildInspectParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildSendParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildSendParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildSendParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
    #[serde(rename = "body")]
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildSendParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildSendParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildFollowupParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildFollowupParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildFollowupParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
    #[serde(rename = "body")]
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildFollowupParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildFollowupParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildInterruptParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildInterruptParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildInterruptParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildInterruptParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildInterruptParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildStopParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildStopParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildStopParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildStopParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildStopParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildResumeParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildResumeParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildResumeParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildResumeParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildResumeParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildReopenParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildReopenParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildReopenParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildReopenParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildReopenParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildCloseParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildCloseParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildCloseParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildCloseParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildCloseParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildReadResultParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildReadResultParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildReadResultParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildReadResultParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildReadResultParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildRetryParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildRetryParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildRetryParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
    #[serde(rename = "childId")]
    pub child_id: String,
    #[serde(rename = "attempt")]
    pub attempt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildRetryParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildRetryParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildSkipParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeChildSkipParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeChildSkipParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "revision")]
    pub revision: u64,
    #[serde(rename = "childId")]
    pub child_id: String,
    #[serde(rename = "attempt")]
    pub attempt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildSkipParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeChildSkipParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSessionCompactParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeSessionCompactParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeSessionCompactParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSessionCompactParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSessionCompactParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSessionRecoverParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeSessionRecoverParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeSessionRecoverParamsExpected,
    #[serde(rename = "choice")]
    pub choice: OrdinaryCodeSessionRecoverParamsChoice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSessionRecoverParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeSessionRecoverParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeSessionRecoverParamsChoice {
    #[serde(rename = "continue")]
    V0,
    #[serde(rename = "fresh")]
    V1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkStopParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeWorkStopParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeWorkStopParamsExpected,
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "controlId")]
    pub control_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkStopParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeWorkStopParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeMcpReadParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeDiscoveryInspectParams {
    #[serde(rename = "taskId")]
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActivityReadParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "cursor")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "pageSize")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActivityMarkParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeActivityMarkParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeActivityMarkParamsExpected,
    #[serde(rename = "ids")]
    pub ids: Vec<String>,
    #[serde(rename = "read")]
    pub read: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActivityMarkParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeActivityMarkParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRefreshParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeRefreshParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeRefreshParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRefreshParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeRefreshParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeErrorClearParams {
    #[serde(rename = "target")]
    pub target: OrdinaryCodeErrorClearParamsTarget,
    #[serde(rename = "expected")]
    pub expected: OrdinaryCodeErrorClearParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeErrorClearParamsTarget {
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(rename = "taskId")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdinaryCodeErrorClearParamsExpected {
    #[serde(rename = "selection")]
    pub selection: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OrdinaryCodeMethod {
    #[serde(rename = "hello")]
    Hello,
    #[serde(rename = "history.read")]
    HistoryRead,
    #[serde(rename = "messageText.read")]
    MessageTextRead,
    #[serde(rename = "state.ack")]
    StateAck,
    #[serde(rename = "shutdown")]
    Shutdown,
    #[serde(rename = "code.snapshot")]
    CodeSnapshot,
    #[serde(rename = "code.projects.page")]
    CodeProjectsPage,
    #[serde(rename = "code.tasks.page")]
    CodeTasksPage,
    #[serde(rename = "code.task.read")]
    CodeTaskRead,
    #[serde(rename = "code.project.create")]
    CodeProjectCreate,
    #[serde(rename = "code.project.open")]
    CodeProjectOpen,
    #[serde(rename = "code.project.select")]
    CodeProjectSelect,
    #[serde(rename = "code.task.select")]
    CodeTaskSelect,
    #[serde(rename = "code.task.create")]
    CodeTaskCreate,
    #[serde(rename = "code.task.rename")]
    CodeTaskRename,
    #[serde(rename = "code.task.flags")]
    CodeTaskFlags,
    #[serde(rename = "code.task.delete")]
    CodeTaskDelete,
    #[serde(rename = "code.sidebar.move")]
    CodeSidebarMove,
    #[serde(rename = "code.instructions.set")]
    CodeInstructionsSet,
    #[serde(rename = "code.memories.set")]
    CodeMemoriesSet,
    #[serde(rename = "code.lesson.propose")]
    CodeLessonPropose,
    #[serde(rename = "code.lesson.decide")]
    CodeLessonDecide,
    #[serde(rename = "code.worktrees.read")]
    CodeWorktreesRead,
    #[serde(rename = "code.worktree.create")]
    CodeWorktreeCreate,
    #[serde(rename = "code.worktree.open")]
    CodeWorktreeOpen,
    #[serde(rename = "code.worktree.recover")]
    CodeWorktreeRecover,
    #[serde(rename = "code.worktree.archive")]
    CodeWorktreeArchive,
    #[serde(rename = "code.worktree.restore")]
    CodeWorktreeRestore,
    #[serde(rename = "code.worktree.setup")]
    CodeWorktreeSetup,
    #[serde(rename = "code.history.find")]
    CodeHistoryFind,
    #[serde(rename = "code.chats.search")]
    CodeChatsSearch,
    #[serde(rename = "code.context.inspect")]
    CodeContextInspect,
    #[serde(rename = "code.context.recent.prepare")]
    CodeContextRecentPrepare,
    #[serde(rename = "code.context.recent.stage")]
    CodeContextRecentStage,
    #[serde(rename = "code.context.recent.remove")]
    CodeContextRecentRemove,
    #[serde(rename = "code.context.recent.preference")]
    CodeContextRecentPreference,
    #[serde(rename = "code.draft.save")]
    CodeDraftSave,
    #[serde(rename = "code.draft.transfer")]
    CodeDraftTransfer,
    #[serde(rename = "code.prompts.read")]
    CodePromptsRead,
    #[serde(rename = "code.prompts.park")]
    CodePromptsPark,
    #[serde(rename = "code.prompts.restore")]
    CodePromptsRestore,
    #[serde(rename = "code.prompts.remove")]
    CodePromptsRemove,
    #[serde(rename = "code.image.import")]
    CodeImageImport,
    #[serde(rename = "code.image.read")]
    CodeImageRead,
    #[serde(rename = "code.import.prepare")]
    CodeImportPrepare,
    #[serde(rename = "code.import.read")]
    CodeImportRead,
    #[serde(rename = "code.import.search")]
    CodeImportSearch,
    #[serde(rename = "code.import.confirm")]
    CodeImportConfirm,
    #[serde(rename = "code.import.discard")]
    CodeImportDiscard,
    #[serde(rename = "code.import.remove")]
    CodeImportRemove,
    #[serde(rename = "code.review.diff")]
    CodeReviewDiff,
    #[serde(rename = "code.review.file")]
    CodeReviewFile,
    #[serde(rename = "code.review.filePage")]
    CodeReviewFilePage,
    #[serde(rename = "code.review.checkpoint")]
    CodeReviewCheckpoint,
    #[serde(rename = "code.review.run")]
    CodeReviewRun,
    #[serde(rename = "code.review.feedback")]
    CodeReviewFeedback,
    #[serde(rename = "code.output.read")]
    CodeOutputRead,
    #[serde(rename = "code.source.navigate")]
    CodeSourceNavigate,
    #[serde(rename = "code.plan.update")]
    CodePlanUpdate,
    #[serde(rename = "code.plan.approve")]
    CodePlanApprove,
    #[serde(rename = "code.review.mark")]
    CodeReviewMark,
    #[serde(rename = "code.review.accept")]
    CodeReviewAccept,
    #[serde(rename = "code.checkpoint.restore")]
    CodeCheckpointRestore,
    #[serde(rename = "code.actions.read")]
    CodeActionsRead,
    #[serde(rename = "code.actions.save")]
    CodeActionsSave,
    #[serde(rename = "code.actions.run")]
    CodeActionsRun,
    #[serde(rename = "code.validation.save")]
    CodeValidationSave,
    #[serde(rename = "code.validation.run")]
    CodeValidationRun,
    #[serde(rename = "code.check.run")]
    CodeCheckRun,
    #[serde(rename = "code.check.cancel")]
    CodeCheckCancel,
    #[serde(rename = "code.preview.start")]
    CodePreviewStart,
    #[serde(rename = "code.preview.stop")]
    CodePreviewStop,
    #[serde(rename = "code.preview.inspect")]
    CodePreviewInspect,
    #[serde(rename = "code.runtime.connect")]
    CodeRuntimeConnect,
    #[serde(rename = "code.runtime.disconnect")]
    CodeRuntimeDisconnect,
    #[serde(rename = "code.runtime.access")]
    CodeRuntimeAccess,
    #[serde(rename = "code.runtime.options")]
    CodeRuntimeOptions,
    #[serde(rename = "code.runtime.models")]
    CodeRuntimeModels,
    #[serde(rename = "code.message.send")]
    CodeMessageSend,
    #[serde(rename = "code.runtime.approval")]
    CodeRuntimeApproval,
    #[serde(rename = "code.runtime.input")]
    CodeRuntimeInput,
    #[serde(rename = "code.queue.add")]
    CodeQueueAdd,
    #[serde(rename = "code.queue.move")]
    CodeQueueMove,
    #[serde(rename = "code.queue.beginEdit")]
    CodeQueueBeginEdit,
    #[serde(rename = "code.queue.edit")]
    CodeQueueEdit,
    #[serde(rename = "code.queue.send")]
    CodeQueueSend,
    #[serde(rename = "code.queue.steer")]
    CodeQueueSteer,
    #[serde(rename = "code.queue.remove")]
    CodeQueueRemove,
    #[serde(rename = "code.queue.pause")]
    CodeQueuePause,
    #[serde(rename = "code.queue.resume")]
    CodeQueueResume,
    #[serde(rename = "code.queue.enabled")]
    CodeQueueEnabled,
    #[serde(rename = "code.message.steer")]
    CodeMessageSteer,
    #[serde(rename = "code.chat.fork")]
    CodeChatFork,
    #[serde(rename = "code.chat.side")]
    CodeChatSide,
    #[serde(rename = "code.queue.side")]
    CodeQueueSide,
    #[serde(rename = "code.workflow.save")]
    CodeWorkflowSave,
    #[serde(rename = "code.workflow.delete")]
    CodeWorkflowDelete,
    #[serde(rename = "code.workflow.queue")]
    CodeWorkflowQueue,
    #[serde(rename = "code.context.handoff")]
    CodeContextHandoff,
    #[serde(rename = "code.goal.set")]
    CodeGoalSet,
    #[serde(rename = "code.goal.continue")]
    CodeGoalContinue,
    #[serde(rename = "code.goal.pause")]
    CodeGoalPause,
    #[serde(rename = "code.reviewer.create")]
    CodeReviewerCreate,
    #[serde(rename = "code.reviewer.integrate")]
    CodeReviewerIntegrate,
    #[serde(rename = "code.reviewer.cancel")]
    CodeReviewerCancel,
    #[serde(rename = "code.child.inspect")]
    CodeChildInspect,
    #[serde(rename = "code.child.send")]
    CodeChildSend,
    #[serde(rename = "code.child.followup")]
    CodeChildFollowup,
    #[serde(rename = "code.child.interrupt")]
    CodeChildInterrupt,
    #[serde(rename = "code.child.stop")]
    CodeChildStop,
    #[serde(rename = "code.child.resume")]
    CodeChildResume,
    #[serde(rename = "code.child.reopen")]
    CodeChildReopen,
    #[serde(rename = "code.child.close")]
    CodeChildClose,
    #[serde(rename = "code.child.readResult")]
    CodeChildReadResult,
    #[serde(rename = "code.child.retry")]
    CodeChildRetry,
    #[serde(rename = "code.child.skip")]
    CodeChildSkip,
    #[serde(rename = "code.session.compact")]
    CodeSessionCompact,
    #[serde(rename = "code.session.recover")]
    CodeSessionRecover,
    #[serde(rename = "code.work.stop")]
    CodeWorkStop,
    #[serde(rename = "code.mcp.read")]
    CodeMcpRead,
    #[serde(rename = "code.discovery.inspect")]
    CodeDiscoveryInspect,
    #[serde(rename = "code.activity.read")]
    CodeActivityRead,
    #[serde(rename = "code.activity.mark")]
    CodeActivityMark,
    #[serde(rename = "code.refresh")]
    CodeRefresh,
    #[serde(rename = "code.error.clear")]
    CodeErrorClear,
}
impl OrdinaryCodeMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hello => "hello",
            Self::HistoryRead => "history.read",
            Self::MessageTextRead => "messageText.read",
            Self::StateAck => "state.ack",
            Self::Shutdown => "shutdown",
            Self::CodeSnapshot => "code.snapshot",
            Self::CodeProjectsPage => "code.projects.page",
            Self::CodeTasksPage => "code.tasks.page",
            Self::CodeTaskRead => "code.task.read",
            Self::CodeProjectCreate => "code.project.create",
            Self::CodeProjectOpen => "code.project.open",
            Self::CodeProjectSelect => "code.project.select",
            Self::CodeTaskSelect => "code.task.select",
            Self::CodeTaskCreate => "code.task.create",
            Self::CodeTaskRename => "code.task.rename",
            Self::CodeTaskFlags => "code.task.flags",
            Self::CodeTaskDelete => "code.task.delete",
            Self::CodeSidebarMove => "code.sidebar.move",
            Self::CodeInstructionsSet => "code.instructions.set",
            Self::CodeMemoriesSet => "code.memories.set",
            Self::CodeLessonPropose => "code.lesson.propose",
            Self::CodeLessonDecide => "code.lesson.decide",
            Self::CodeWorktreesRead => "code.worktrees.read",
            Self::CodeWorktreeCreate => "code.worktree.create",
            Self::CodeWorktreeOpen => "code.worktree.open",
            Self::CodeWorktreeRecover => "code.worktree.recover",
            Self::CodeWorktreeArchive => "code.worktree.archive",
            Self::CodeWorktreeRestore => "code.worktree.restore",
            Self::CodeWorktreeSetup => "code.worktree.setup",
            Self::CodeHistoryFind => "code.history.find",
            Self::CodeChatsSearch => "code.chats.search",
            Self::CodeContextInspect => "code.context.inspect",
            Self::CodeContextRecentPrepare => "code.context.recent.prepare",
            Self::CodeContextRecentStage => "code.context.recent.stage",
            Self::CodeContextRecentRemove => "code.context.recent.remove",
            Self::CodeContextRecentPreference => "code.context.recent.preference",
            Self::CodeDraftSave => "code.draft.save",
            Self::CodeDraftTransfer => "code.draft.transfer",
            Self::CodePromptsRead => "code.prompts.read",
            Self::CodePromptsPark => "code.prompts.park",
            Self::CodePromptsRestore => "code.prompts.restore",
            Self::CodePromptsRemove => "code.prompts.remove",
            Self::CodeImageImport => "code.image.import",
            Self::CodeImageRead => "code.image.read",
            Self::CodeImportPrepare => "code.import.prepare",
            Self::CodeImportRead => "code.import.read",
            Self::CodeImportSearch => "code.import.search",
            Self::CodeImportConfirm => "code.import.confirm",
            Self::CodeImportDiscard => "code.import.discard",
            Self::CodeImportRemove => "code.import.remove",
            Self::CodeReviewDiff => "code.review.diff",
            Self::CodeReviewFile => "code.review.file",
            Self::CodeReviewFilePage => "code.review.filePage",
            Self::CodeReviewCheckpoint => "code.review.checkpoint",
            Self::CodeReviewRun => "code.review.run",
            Self::CodeReviewFeedback => "code.review.feedback",
            Self::CodeOutputRead => "code.output.read",
            Self::CodeSourceNavigate => "code.source.navigate",
            Self::CodePlanUpdate => "code.plan.update",
            Self::CodePlanApprove => "code.plan.approve",
            Self::CodeReviewMark => "code.review.mark",
            Self::CodeReviewAccept => "code.review.accept",
            Self::CodeCheckpointRestore => "code.checkpoint.restore",
            Self::CodeActionsRead => "code.actions.read",
            Self::CodeActionsSave => "code.actions.save",
            Self::CodeActionsRun => "code.actions.run",
            Self::CodeValidationSave => "code.validation.save",
            Self::CodeValidationRun => "code.validation.run",
            Self::CodeCheckRun => "code.check.run",
            Self::CodeCheckCancel => "code.check.cancel",
            Self::CodePreviewStart => "code.preview.start",
            Self::CodePreviewStop => "code.preview.stop",
            Self::CodePreviewInspect => "code.preview.inspect",
            Self::CodeRuntimeConnect => "code.runtime.connect",
            Self::CodeRuntimeDisconnect => "code.runtime.disconnect",
            Self::CodeRuntimeAccess => "code.runtime.access",
            Self::CodeRuntimeOptions => "code.runtime.options",
            Self::CodeRuntimeModels => "code.runtime.models",
            Self::CodeMessageSend => "code.message.send",
            Self::CodeRuntimeApproval => "code.runtime.approval",
            Self::CodeRuntimeInput => "code.runtime.input",
            Self::CodeQueueAdd => "code.queue.add",
            Self::CodeQueueMove => "code.queue.move",
            Self::CodeQueueBeginEdit => "code.queue.beginEdit",
            Self::CodeQueueEdit => "code.queue.edit",
            Self::CodeQueueSend => "code.queue.send",
            Self::CodeQueueSteer => "code.queue.steer",
            Self::CodeQueueRemove => "code.queue.remove",
            Self::CodeQueuePause => "code.queue.pause",
            Self::CodeQueueResume => "code.queue.resume",
            Self::CodeQueueEnabled => "code.queue.enabled",
            Self::CodeMessageSteer => "code.message.steer",
            Self::CodeChatFork => "code.chat.fork",
            Self::CodeChatSide => "code.chat.side",
            Self::CodeQueueSide => "code.queue.side",
            Self::CodeWorkflowSave => "code.workflow.save",
            Self::CodeWorkflowDelete => "code.workflow.delete",
            Self::CodeWorkflowQueue => "code.workflow.queue",
            Self::CodeContextHandoff => "code.context.handoff",
            Self::CodeGoalSet => "code.goal.set",
            Self::CodeGoalContinue => "code.goal.continue",
            Self::CodeGoalPause => "code.goal.pause",
            Self::CodeReviewerCreate => "code.reviewer.create",
            Self::CodeReviewerIntegrate => "code.reviewer.integrate",
            Self::CodeReviewerCancel => "code.reviewer.cancel",
            Self::CodeChildInspect => "code.child.inspect",
            Self::CodeChildSend => "code.child.send",
            Self::CodeChildFollowup => "code.child.followup",
            Self::CodeChildInterrupt => "code.child.interrupt",
            Self::CodeChildStop => "code.child.stop",
            Self::CodeChildResume => "code.child.resume",
            Self::CodeChildReopen => "code.child.reopen",
            Self::CodeChildClose => "code.child.close",
            Self::CodeChildReadResult => "code.child.readResult",
            Self::CodeChildRetry => "code.child.retry",
            Self::CodeChildSkip => "code.child.skip",
            Self::CodeSessionCompact => "code.session.compact",
            Self::CodeSessionRecover => "code.session.recover",
            Self::CodeWorkStop => "code.work.stop",
            Self::CodeMcpRead => "code.mcp.read",
            Self::CodeDiscoveryInspect => "code.discovery.inspect",
            Self::CodeActivityRead => "code.activity.read",
            Self::CodeActivityMark => "code.activity.mark",
            Self::CodeRefresh => "code.refresh",
            Self::CodeErrorClear => "code.error.clear",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum OrdinaryCodeOperation {
    #[serde(rename = "hello")]
    Hello(OrdinaryHelloParams),
    #[serde(rename = "history.read")]
    HistoryRead(OrdinaryHistoryReadParams),
    #[serde(rename = "messageText.read")]
    MessageTextRead(OrdinaryMessageTextReadParams),
    #[serde(rename = "state.ack")]
    StateAck(OrdinaryStateAckParams),
    #[serde(rename = "shutdown")]
    Shutdown(OrdinaryShutdownParams),
    #[serde(rename = "code.snapshot")]
    CodeSnapshot(OrdinaryCodeSnapshotParams),
    #[serde(rename = "code.projects.page")]
    CodeProjectsPage(OrdinaryCodeProjectsPageParams),
    #[serde(rename = "code.tasks.page")]
    CodeTasksPage(OrdinaryCodeTasksPageParams),
    #[serde(rename = "code.task.read")]
    CodeTaskRead(OrdinaryCodeTaskReadParams),
    #[serde(rename = "code.project.create")]
    CodeProjectCreate(OrdinaryCodeProjectCreateParams),
    #[serde(rename = "code.project.open")]
    CodeProjectOpen(OrdinaryCodeProjectOpenParams),
    #[serde(rename = "code.project.select")]
    CodeProjectSelect(OrdinaryCodeProjectSelectParams),
    #[serde(rename = "code.task.select")]
    CodeTaskSelect(OrdinaryCodeTaskSelectParams),
    #[serde(rename = "code.task.create")]
    CodeTaskCreate(OrdinaryCodeTaskCreateParams),
    #[serde(rename = "code.task.rename")]
    CodeTaskRename(OrdinaryCodeTaskRenameParams),
    #[serde(rename = "code.task.flags")]
    CodeTaskFlags(OrdinaryCodeTaskFlagsParams),
    #[serde(rename = "code.task.delete")]
    CodeTaskDelete(OrdinaryCodeTaskDeleteParams),
    #[serde(rename = "code.sidebar.move")]
    CodeSidebarMove(OrdinaryCodeSidebarMoveParams),
    #[serde(rename = "code.instructions.set")]
    CodeInstructionsSet(OrdinaryCodeInstructionsSetParams),
    #[serde(rename = "code.memories.set")]
    CodeMemoriesSet(OrdinaryCodeMemoriesSetParams),
    #[serde(rename = "code.lesson.propose")]
    CodeLessonPropose(OrdinaryCodeLessonProposeParams),
    #[serde(rename = "code.lesson.decide")]
    CodeLessonDecide(OrdinaryCodeLessonDecideParams),
    #[serde(rename = "code.worktrees.read")]
    CodeWorktreesRead(OrdinaryCodeWorktreesReadParams),
    #[serde(rename = "code.worktree.create")]
    CodeWorktreeCreate(OrdinaryCodeWorktreeCreateParams),
    #[serde(rename = "code.worktree.open")]
    CodeWorktreeOpen(OrdinaryCodeWorktreeOpenParams),
    #[serde(rename = "code.worktree.recover")]
    CodeWorktreeRecover(OrdinaryCodeWorktreeRecoverParams),
    #[serde(rename = "code.worktree.archive")]
    CodeWorktreeArchive(OrdinaryCodeWorktreeArchiveParams),
    #[serde(rename = "code.worktree.restore")]
    CodeWorktreeRestore(OrdinaryCodeWorktreeRestoreParams),
    #[serde(rename = "code.worktree.setup")]
    CodeWorktreeSetup(OrdinaryCodeWorktreeSetupParams),
    #[serde(rename = "code.history.find")]
    CodeHistoryFind(OrdinaryCodeHistoryFindParams),
    #[serde(rename = "code.chats.search")]
    CodeChatsSearch(OrdinaryCodeChatsSearchParams),
    #[serde(rename = "code.context.inspect")]
    CodeContextInspect(OrdinaryCodeContextInspectParams),
    #[serde(rename = "code.context.recent.prepare")]
    CodeContextRecentPrepare(OrdinaryCodeContextRecentPrepareParams),
    #[serde(rename = "code.context.recent.stage")]
    CodeContextRecentStage(OrdinaryCodeContextRecentStageParams),
    #[serde(rename = "code.context.recent.remove")]
    CodeContextRecentRemove(OrdinaryCodeContextRecentRemoveParams),
    #[serde(rename = "code.context.recent.preference")]
    CodeContextRecentPreference(OrdinaryCodeContextRecentPreferenceParams),
    #[serde(rename = "code.draft.save")]
    CodeDraftSave(OrdinaryCodeDraftSaveParams),
    #[serde(rename = "code.draft.transfer")]
    CodeDraftTransfer(OrdinaryCodeDraftTransferParams),
    #[serde(rename = "code.prompts.read")]
    CodePromptsRead(OrdinaryCodePromptsReadParams),
    #[serde(rename = "code.prompts.park")]
    CodePromptsPark(OrdinaryCodePromptsParkParams),
    #[serde(rename = "code.prompts.restore")]
    CodePromptsRestore(OrdinaryCodePromptsRestoreParams),
    #[serde(rename = "code.prompts.remove")]
    CodePromptsRemove(OrdinaryCodePromptsRemoveParams),
    #[serde(rename = "code.image.import")]
    CodeImageImport(OrdinaryCodeImageImportParams),
    #[serde(rename = "code.image.read")]
    CodeImageRead(OrdinaryCodeImageReadParams),
    #[serde(rename = "code.import.prepare")]
    CodeImportPrepare(OrdinaryCodeImportPrepareParams),
    #[serde(rename = "code.import.read")]
    CodeImportRead(OrdinaryCodeImportReadParams),
    #[serde(rename = "code.import.search")]
    CodeImportSearch(OrdinaryCodeImportSearchParams),
    #[serde(rename = "code.import.confirm")]
    CodeImportConfirm(OrdinaryCodeImportConfirmParams),
    #[serde(rename = "code.import.discard")]
    CodeImportDiscard(OrdinaryCodeImportDiscardParams),
    #[serde(rename = "code.import.remove")]
    CodeImportRemove(OrdinaryCodeImportRemoveParams),
    #[serde(rename = "code.review.diff")]
    CodeReviewDiff(OrdinaryCodeReviewDiffParams),
    #[serde(rename = "code.review.file")]
    CodeReviewFile(OrdinaryCodeReviewFileParams),
    #[serde(rename = "code.review.filePage")]
    CodeReviewFilePage(OrdinaryCodeReviewFilePageParams),
    #[serde(rename = "code.review.checkpoint")]
    CodeReviewCheckpoint(OrdinaryCodeReviewCheckpointParams),
    #[serde(rename = "code.review.run")]
    CodeReviewRun(OrdinaryCodeReviewRunParams),
    #[serde(rename = "code.review.feedback")]
    CodeReviewFeedback(OrdinaryCodeReviewFeedbackParams),
    #[serde(rename = "code.output.read")]
    CodeOutputRead(OrdinaryCodeOutputReadParams),
    #[serde(rename = "code.source.navigate")]
    CodeSourceNavigate(OrdinaryCodeSourceNavigateParams),
    #[serde(rename = "code.plan.update")]
    CodePlanUpdate(OrdinaryCodePlanUpdateParams),
    #[serde(rename = "code.plan.approve")]
    CodePlanApprove(OrdinaryCodePlanApproveParams),
    #[serde(rename = "code.review.mark")]
    CodeReviewMark(OrdinaryCodeReviewMarkParams),
    #[serde(rename = "code.review.accept")]
    CodeReviewAccept(OrdinaryCodeReviewAcceptParams),
    #[serde(rename = "code.checkpoint.restore")]
    CodeCheckpointRestore(OrdinaryCodeCheckpointRestoreParams),
    #[serde(rename = "code.actions.read")]
    CodeActionsRead(OrdinaryCodeActionsReadParams),
    #[serde(rename = "code.actions.save")]
    CodeActionsSave(OrdinaryCodeActionsSaveParams),
    #[serde(rename = "code.actions.run")]
    CodeActionsRun(OrdinaryCodeActionsRunParams),
    #[serde(rename = "code.validation.save")]
    CodeValidationSave(OrdinaryCodeValidationSaveParams),
    #[serde(rename = "code.validation.run")]
    CodeValidationRun(OrdinaryCodeValidationRunParams),
    #[serde(rename = "code.check.run")]
    CodeCheckRun(OrdinaryCodeCheckRunParams),
    #[serde(rename = "code.check.cancel")]
    CodeCheckCancel(OrdinaryCodeCheckCancelParams),
    #[serde(rename = "code.preview.start")]
    CodePreviewStart(OrdinaryCodePreviewStartParams),
    #[serde(rename = "code.preview.stop")]
    CodePreviewStop(OrdinaryCodePreviewStopParams),
    #[serde(rename = "code.preview.inspect")]
    CodePreviewInspect(OrdinaryCodePreviewInspectParams),
    #[serde(rename = "code.runtime.connect")]
    CodeRuntimeConnect(OrdinaryCodeRuntimeConnectParams),
    #[serde(rename = "code.runtime.disconnect")]
    CodeRuntimeDisconnect(OrdinaryCodeRuntimeDisconnectParams),
    #[serde(rename = "code.runtime.access")]
    CodeRuntimeAccess(OrdinaryCodeRuntimeAccessParams),
    #[serde(rename = "code.runtime.options")]
    CodeRuntimeOptions(OrdinaryCodeRuntimeOptionsParams),
    #[serde(rename = "code.runtime.models")]
    CodeRuntimeModels(OrdinaryCodeRuntimeModelsParams),
    #[serde(rename = "code.message.send")]
    CodeMessageSend(OrdinaryCodeMessageSendParams),
    #[serde(rename = "code.runtime.approval")]
    CodeRuntimeApproval(OrdinaryCodeRuntimeApprovalParams),
    #[serde(rename = "code.runtime.input")]
    CodeRuntimeInput(OrdinaryCodeRuntimeInputParams),
    #[serde(rename = "code.queue.add")]
    CodeQueueAdd(OrdinaryCodeQueueAddParams),
    #[serde(rename = "code.queue.move")]
    CodeQueueMove(OrdinaryCodeQueueMoveParams),
    #[serde(rename = "code.queue.beginEdit")]
    CodeQueueBeginEdit(OrdinaryCodeQueueBeginEditParams),
    #[serde(rename = "code.queue.edit")]
    CodeQueueEdit(OrdinaryCodeQueueEditParams),
    #[serde(rename = "code.queue.send")]
    CodeQueueSend(OrdinaryCodeQueueSendParams),
    #[serde(rename = "code.queue.steer")]
    CodeQueueSteer(OrdinaryCodeQueueSteerParams),
    #[serde(rename = "code.queue.remove")]
    CodeQueueRemove(OrdinaryCodeQueueRemoveParams),
    #[serde(rename = "code.queue.pause")]
    CodeQueuePause(OrdinaryCodeQueuePauseParams),
    #[serde(rename = "code.queue.resume")]
    CodeQueueResume(OrdinaryCodeQueueResumeParams),
    #[serde(rename = "code.queue.enabled")]
    CodeQueueEnabled(OrdinaryCodeQueueEnabledParams),
    #[serde(rename = "code.message.steer")]
    CodeMessageSteer(OrdinaryCodeMessageSteerParams),
    #[serde(rename = "code.chat.fork")]
    CodeChatFork(OrdinaryCodeChatForkParams),
    #[serde(rename = "code.chat.side")]
    CodeChatSide(OrdinaryCodeChatSideParams),
    #[serde(rename = "code.queue.side")]
    CodeQueueSide(OrdinaryCodeQueueSideParams),
    #[serde(rename = "code.workflow.save")]
    CodeWorkflowSave(OrdinaryCodeWorkflowSaveParams),
    #[serde(rename = "code.workflow.delete")]
    CodeWorkflowDelete(OrdinaryCodeWorkflowDeleteParams),
    #[serde(rename = "code.workflow.queue")]
    CodeWorkflowQueue(OrdinaryCodeWorkflowQueueParams),
    #[serde(rename = "code.context.handoff")]
    CodeContextHandoff(OrdinaryCodeContextHandoffParams),
    #[serde(rename = "code.goal.set")]
    CodeGoalSet(OrdinaryCodeGoalSetParams),
    #[serde(rename = "code.goal.continue")]
    CodeGoalContinue(OrdinaryCodeGoalContinueParams),
    #[serde(rename = "code.goal.pause")]
    CodeGoalPause(OrdinaryCodeGoalPauseParams),
    #[serde(rename = "code.reviewer.create")]
    CodeReviewerCreate(OrdinaryCodeReviewerCreateParams),
    #[serde(rename = "code.reviewer.integrate")]
    CodeReviewerIntegrate(OrdinaryCodeReviewerIntegrateParams),
    #[serde(rename = "code.reviewer.cancel")]
    CodeReviewerCancel(OrdinaryCodeReviewerCancelParams),
    #[serde(rename = "code.child.inspect")]
    CodeChildInspect(OrdinaryCodeChildInspectParams),
    #[serde(rename = "code.child.send")]
    CodeChildSend(OrdinaryCodeChildSendParams),
    #[serde(rename = "code.child.followup")]
    CodeChildFollowup(OrdinaryCodeChildFollowupParams),
    #[serde(rename = "code.child.interrupt")]
    CodeChildInterrupt(OrdinaryCodeChildInterruptParams),
    #[serde(rename = "code.child.stop")]
    CodeChildStop(OrdinaryCodeChildStopParams),
    #[serde(rename = "code.child.resume")]
    CodeChildResume(OrdinaryCodeChildResumeParams),
    #[serde(rename = "code.child.reopen")]
    CodeChildReopen(OrdinaryCodeChildReopenParams),
    #[serde(rename = "code.child.close")]
    CodeChildClose(OrdinaryCodeChildCloseParams),
    #[serde(rename = "code.child.readResult")]
    CodeChildReadResult(OrdinaryCodeChildReadResultParams),
    #[serde(rename = "code.child.retry")]
    CodeChildRetry(OrdinaryCodeChildRetryParams),
    #[serde(rename = "code.child.skip")]
    CodeChildSkip(OrdinaryCodeChildSkipParams),
    #[serde(rename = "code.session.compact")]
    CodeSessionCompact(OrdinaryCodeSessionCompactParams),
    #[serde(rename = "code.session.recover")]
    CodeSessionRecover(OrdinaryCodeSessionRecoverParams),
    #[serde(rename = "code.work.stop")]
    CodeWorkStop(OrdinaryCodeWorkStopParams),
    #[serde(rename = "code.mcp.read")]
    CodeMcpRead(OrdinaryCodeMcpReadParams),
    #[serde(rename = "code.discovery.inspect")]
    CodeDiscoveryInspect(OrdinaryCodeDiscoveryInspectParams),
    #[serde(rename = "code.activity.read")]
    CodeActivityRead(OrdinaryCodeActivityReadParams),
    #[serde(rename = "code.activity.mark")]
    CodeActivityMark(OrdinaryCodeActivityMarkParams),
    #[serde(rename = "code.refresh")]
    CodeRefresh(OrdinaryCodeRefreshParams),
    #[serde(rename = "code.error.clear")]
    CodeErrorClear(OrdinaryCodeErrorClearParams),
}
impl OrdinaryCodeOperation {
    pub fn method(&self) -> OrdinaryCodeMethod {
        match self {
            Self::Hello(_) => OrdinaryCodeMethod::Hello,
            Self::HistoryRead(_) => OrdinaryCodeMethod::HistoryRead,
            Self::MessageTextRead(_) => OrdinaryCodeMethod::MessageTextRead,
            Self::StateAck(_) => OrdinaryCodeMethod::StateAck,
            Self::Shutdown(_) => OrdinaryCodeMethod::Shutdown,
            Self::CodeSnapshot(_) => OrdinaryCodeMethod::CodeSnapshot,
            Self::CodeProjectsPage(_) => OrdinaryCodeMethod::CodeProjectsPage,
            Self::CodeTasksPage(_) => OrdinaryCodeMethod::CodeTasksPage,
            Self::CodeTaskRead(_) => OrdinaryCodeMethod::CodeTaskRead,
            Self::CodeProjectCreate(_) => OrdinaryCodeMethod::CodeProjectCreate,
            Self::CodeProjectOpen(_) => OrdinaryCodeMethod::CodeProjectOpen,
            Self::CodeProjectSelect(_) => OrdinaryCodeMethod::CodeProjectSelect,
            Self::CodeTaskSelect(_) => OrdinaryCodeMethod::CodeTaskSelect,
            Self::CodeTaskCreate(_) => OrdinaryCodeMethod::CodeTaskCreate,
            Self::CodeTaskRename(_) => OrdinaryCodeMethod::CodeTaskRename,
            Self::CodeTaskFlags(_) => OrdinaryCodeMethod::CodeTaskFlags,
            Self::CodeTaskDelete(_) => OrdinaryCodeMethod::CodeTaskDelete,
            Self::CodeSidebarMove(_) => OrdinaryCodeMethod::CodeSidebarMove,
            Self::CodeInstructionsSet(_) => OrdinaryCodeMethod::CodeInstructionsSet,
            Self::CodeMemoriesSet(_) => OrdinaryCodeMethod::CodeMemoriesSet,
            Self::CodeLessonPropose(_) => OrdinaryCodeMethod::CodeLessonPropose,
            Self::CodeLessonDecide(_) => OrdinaryCodeMethod::CodeLessonDecide,
            Self::CodeWorktreesRead(_) => OrdinaryCodeMethod::CodeWorktreesRead,
            Self::CodeWorktreeCreate(_) => OrdinaryCodeMethod::CodeWorktreeCreate,
            Self::CodeWorktreeOpen(_) => OrdinaryCodeMethod::CodeWorktreeOpen,
            Self::CodeWorktreeRecover(_) => OrdinaryCodeMethod::CodeWorktreeRecover,
            Self::CodeWorktreeArchive(_) => OrdinaryCodeMethod::CodeWorktreeArchive,
            Self::CodeWorktreeRestore(_) => OrdinaryCodeMethod::CodeWorktreeRestore,
            Self::CodeWorktreeSetup(_) => OrdinaryCodeMethod::CodeWorktreeSetup,
            Self::CodeHistoryFind(_) => OrdinaryCodeMethod::CodeHistoryFind,
            Self::CodeChatsSearch(_) => OrdinaryCodeMethod::CodeChatsSearch,
            Self::CodeContextInspect(_) => OrdinaryCodeMethod::CodeContextInspect,
            Self::CodeContextRecentPrepare(_) => OrdinaryCodeMethod::CodeContextRecentPrepare,
            Self::CodeContextRecentStage(_) => OrdinaryCodeMethod::CodeContextRecentStage,
            Self::CodeContextRecentRemove(_) => OrdinaryCodeMethod::CodeContextRecentRemove,
            Self::CodeContextRecentPreference(_) => OrdinaryCodeMethod::CodeContextRecentPreference,
            Self::CodeDraftSave(_) => OrdinaryCodeMethod::CodeDraftSave,
            Self::CodeDraftTransfer(_) => OrdinaryCodeMethod::CodeDraftTransfer,
            Self::CodePromptsRead(_) => OrdinaryCodeMethod::CodePromptsRead,
            Self::CodePromptsPark(_) => OrdinaryCodeMethod::CodePromptsPark,
            Self::CodePromptsRestore(_) => OrdinaryCodeMethod::CodePromptsRestore,
            Self::CodePromptsRemove(_) => OrdinaryCodeMethod::CodePromptsRemove,
            Self::CodeImageImport(_) => OrdinaryCodeMethod::CodeImageImport,
            Self::CodeImageRead(_) => OrdinaryCodeMethod::CodeImageRead,
            Self::CodeImportPrepare(_) => OrdinaryCodeMethod::CodeImportPrepare,
            Self::CodeImportRead(_) => OrdinaryCodeMethod::CodeImportRead,
            Self::CodeImportSearch(_) => OrdinaryCodeMethod::CodeImportSearch,
            Self::CodeImportConfirm(_) => OrdinaryCodeMethod::CodeImportConfirm,
            Self::CodeImportDiscard(_) => OrdinaryCodeMethod::CodeImportDiscard,
            Self::CodeImportRemove(_) => OrdinaryCodeMethod::CodeImportRemove,
            Self::CodeReviewDiff(_) => OrdinaryCodeMethod::CodeReviewDiff,
            Self::CodeReviewFile(_) => OrdinaryCodeMethod::CodeReviewFile,
            Self::CodeReviewFilePage(_) => OrdinaryCodeMethod::CodeReviewFilePage,
            Self::CodeReviewCheckpoint(_) => OrdinaryCodeMethod::CodeReviewCheckpoint,
            Self::CodeReviewRun(_) => OrdinaryCodeMethod::CodeReviewRun,
            Self::CodeReviewFeedback(_) => OrdinaryCodeMethod::CodeReviewFeedback,
            Self::CodeOutputRead(_) => OrdinaryCodeMethod::CodeOutputRead,
            Self::CodeSourceNavigate(_) => OrdinaryCodeMethod::CodeSourceNavigate,
            Self::CodePlanUpdate(_) => OrdinaryCodeMethod::CodePlanUpdate,
            Self::CodePlanApprove(_) => OrdinaryCodeMethod::CodePlanApprove,
            Self::CodeReviewMark(_) => OrdinaryCodeMethod::CodeReviewMark,
            Self::CodeReviewAccept(_) => OrdinaryCodeMethod::CodeReviewAccept,
            Self::CodeCheckpointRestore(_) => OrdinaryCodeMethod::CodeCheckpointRestore,
            Self::CodeActionsRead(_) => OrdinaryCodeMethod::CodeActionsRead,
            Self::CodeActionsSave(_) => OrdinaryCodeMethod::CodeActionsSave,
            Self::CodeActionsRun(_) => OrdinaryCodeMethod::CodeActionsRun,
            Self::CodeValidationSave(_) => OrdinaryCodeMethod::CodeValidationSave,
            Self::CodeValidationRun(_) => OrdinaryCodeMethod::CodeValidationRun,
            Self::CodeCheckRun(_) => OrdinaryCodeMethod::CodeCheckRun,
            Self::CodeCheckCancel(_) => OrdinaryCodeMethod::CodeCheckCancel,
            Self::CodePreviewStart(_) => OrdinaryCodeMethod::CodePreviewStart,
            Self::CodePreviewStop(_) => OrdinaryCodeMethod::CodePreviewStop,
            Self::CodePreviewInspect(_) => OrdinaryCodeMethod::CodePreviewInspect,
            Self::CodeRuntimeConnect(_) => OrdinaryCodeMethod::CodeRuntimeConnect,
            Self::CodeRuntimeDisconnect(_) => OrdinaryCodeMethod::CodeRuntimeDisconnect,
            Self::CodeRuntimeAccess(_) => OrdinaryCodeMethod::CodeRuntimeAccess,
            Self::CodeRuntimeOptions(_) => OrdinaryCodeMethod::CodeRuntimeOptions,
            Self::CodeRuntimeModels(_) => OrdinaryCodeMethod::CodeRuntimeModels,
            Self::CodeMessageSend(_) => OrdinaryCodeMethod::CodeMessageSend,
            Self::CodeRuntimeApproval(_) => OrdinaryCodeMethod::CodeRuntimeApproval,
            Self::CodeRuntimeInput(_) => OrdinaryCodeMethod::CodeRuntimeInput,
            Self::CodeQueueAdd(_) => OrdinaryCodeMethod::CodeQueueAdd,
            Self::CodeQueueMove(_) => OrdinaryCodeMethod::CodeQueueMove,
            Self::CodeQueueBeginEdit(_) => OrdinaryCodeMethod::CodeQueueBeginEdit,
            Self::CodeQueueEdit(_) => OrdinaryCodeMethod::CodeQueueEdit,
            Self::CodeQueueSend(_) => OrdinaryCodeMethod::CodeQueueSend,
            Self::CodeQueueSteer(_) => OrdinaryCodeMethod::CodeQueueSteer,
            Self::CodeQueueRemove(_) => OrdinaryCodeMethod::CodeQueueRemove,
            Self::CodeQueuePause(_) => OrdinaryCodeMethod::CodeQueuePause,
            Self::CodeQueueResume(_) => OrdinaryCodeMethod::CodeQueueResume,
            Self::CodeQueueEnabled(_) => OrdinaryCodeMethod::CodeQueueEnabled,
            Self::CodeMessageSteer(_) => OrdinaryCodeMethod::CodeMessageSteer,
            Self::CodeChatFork(_) => OrdinaryCodeMethod::CodeChatFork,
            Self::CodeChatSide(_) => OrdinaryCodeMethod::CodeChatSide,
            Self::CodeQueueSide(_) => OrdinaryCodeMethod::CodeQueueSide,
            Self::CodeWorkflowSave(_) => OrdinaryCodeMethod::CodeWorkflowSave,
            Self::CodeWorkflowDelete(_) => OrdinaryCodeMethod::CodeWorkflowDelete,
            Self::CodeWorkflowQueue(_) => OrdinaryCodeMethod::CodeWorkflowQueue,
            Self::CodeContextHandoff(_) => OrdinaryCodeMethod::CodeContextHandoff,
            Self::CodeGoalSet(_) => OrdinaryCodeMethod::CodeGoalSet,
            Self::CodeGoalContinue(_) => OrdinaryCodeMethod::CodeGoalContinue,
            Self::CodeGoalPause(_) => OrdinaryCodeMethod::CodeGoalPause,
            Self::CodeReviewerCreate(_) => OrdinaryCodeMethod::CodeReviewerCreate,
            Self::CodeReviewerIntegrate(_) => OrdinaryCodeMethod::CodeReviewerIntegrate,
            Self::CodeReviewerCancel(_) => OrdinaryCodeMethod::CodeReviewerCancel,
            Self::CodeChildInspect(_) => OrdinaryCodeMethod::CodeChildInspect,
            Self::CodeChildSend(_) => OrdinaryCodeMethod::CodeChildSend,
            Self::CodeChildFollowup(_) => OrdinaryCodeMethod::CodeChildFollowup,
            Self::CodeChildInterrupt(_) => OrdinaryCodeMethod::CodeChildInterrupt,
            Self::CodeChildStop(_) => OrdinaryCodeMethod::CodeChildStop,
            Self::CodeChildResume(_) => OrdinaryCodeMethod::CodeChildResume,
            Self::CodeChildReopen(_) => OrdinaryCodeMethod::CodeChildReopen,
            Self::CodeChildClose(_) => OrdinaryCodeMethod::CodeChildClose,
            Self::CodeChildReadResult(_) => OrdinaryCodeMethod::CodeChildReadResult,
            Self::CodeChildRetry(_) => OrdinaryCodeMethod::CodeChildRetry,
            Self::CodeChildSkip(_) => OrdinaryCodeMethod::CodeChildSkip,
            Self::CodeSessionCompact(_) => OrdinaryCodeMethod::CodeSessionCompact,
            Self::CodeSessionRecover(_) => OrdinaryCodeMethod::CodeSessionRecover,
            Self::CodeWorkStop(_) => OrdinaryCodeMethod::CodeWorkStop,
            Self::CodeMcpRead(_) => OrdinaryCodeMethod::CodeMcpRead,
            Self::CodeDiscoveryInspect(_) => OrdinaryCodeMethod::CodeDiscoveryInspect,
            Self::CodeActivityRead(_) => OrdinaryCodeMethod::CodeActivityRead,
            Self::CodeActivityMark(_) => OrdinaryCodeMethod::CodeActivityMark,
            Self::CodeRefresh(_) => OrdinaryCodeMethod::CodeRefresh,
            Self::CodeErrorClear(_) => OrdinaryCodeMethod::CodeErrorClear,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrdinaryCodeRequest {
    pub protocol: u8,
    pub generation: String,
    pub kind: String,
    pub request_id: String,
    #[serde(flatten)]
    pub operation: OrdinaryCodeOperation,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrdinaryCodeRequestWire {
    protocol: u8,
    generation: String,
    kind: String,
    request_id: String,
    #[serde(flatten)]
    operation: OrdinaryCodeOperation,
}
impl<'de> Deserialize<'de> for OrdinaryCodeRequest {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        validate_request_value(&value).map_err(serde::de::Error::custom)?;
        let wire: OrdinaryCodeRequestWire =
            serde_json::from_value(value).map_err(serde::de::Error::custom)?;
        Ok(Self {
            protocol: wire.protocol,
            generation: wire.generation,
            kind: wire.kind,
            request_id: wire.request_id,
            operation: wire.operation,
        })
    }
}
impl OrdinaryCodeRequest {
    pub fn new(
        generation: String,
        request_id: String,
        operation: OrdinaryCodeOperation,
    ) -> Result<Self, String> {
        let request = Self {
            protocol: 2,
            generation,
            kind: "request".into(),
            request_id,
            operation,
        };
        request.validate()?;
        Ok(request)
    }
    pub fn validate(&self) -> Result<(), String> {
        validate_request_value(&serde_json::to_value(self).map_err(|e| e.to_string())?)
    }
    pub fn validate_for_generation(&self, generation: &str) -> Result<(), String> {
        self.validate()?;
        if self.generation != generation {
            return Err("Protocol generation changed".into());
        }
        Ok(())
    }
}
impl OrdinaryCodeRequest {
    pub fn validate_for_scope(&self, generation: &str, expected_scope: &str) -> Result<(), String> {
        validate_for_scope(expected_scope)?;
        self.validate_for_generation(generation)
    }
}
pub fn validate_for_scope(expected_scope: &str) -> Result<(), String> {
    if expected_scope != ORDINARY_CODE_SCOPE {
        return Err("Parent-selected ordinary scope is required".into());
    }
    Ok(())
}
enum Schema {
    Text(usize, usize),
    Id,
    Revision,
    Hash,
    Relative,
    Bool,
    Integer(u64, u64),
    Number(f64, f64),
    Enum(&'static str),
    Array(&'static Schema, usize, usize),
    Object(&'static [(&'static str, bool, Schema)]),
    Union(&'static [Schema]),
    Nullable(&'static Schema),
}
fn schema_for(method: OrdinaryCodeMethod) -> &'static Schema {
    match method{OrdinaryCodeMethod::Hello=>&Schema::Object(&[("capabilities",false,Schema::Array(&Schema::Enum("[\"code.ordinary.exec.v1\"]"),1,1))]),
OrdinaryCodeMethod::HistoryRead=>&Schema::Object(&[("taskId",false,Schema::Id),("cursor",true,Schema::Text(1,4096)),("pageSize",true,Schema::Integer(1,100))]),
OrdinaryCodeMethod::MessageTextRead=>&Schema::Object(&[("bodyRef",false,Schema::Text(1,4096)),("cursor",true,Schema::Text(1,4096))]),
OrdinaryCodeMethod::StateAck=>&Schema::Object(&[("revision",false,Schema::Revision)]),
OrdinaryCodeMethod::Shutdown=>&Schema::Object(&[("reason",true,Schema::Text(0,200))]),
OrdinaryCodeMethod::CodeSnapshot=>&Schema::Object(&[]),
OrdinaryCodeMethod::CodeProjectsPage=>&Schema::Object(&[("cursor",true,Schema::Text(1,4096)),("pageSize",true,Schema::Integer(1,100))]),
OrdinaryCodeMethod::CodeTasksPage=>&Schema::Object(&[("cursor",true,Schema::Text(1,4096)),("pageSize",true,Schema::Integer(1,100)),("projectId",true,Schema::Id),("includeArchived",false,Schema::Bool)]),
OrdinaryCodeMethod::CodeTaskRead=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("section",false,Schema::Enum("[\"summary\",\"runtime\",\"queue\",\"activity\",\"review\",\"session\"]")),("cursor",true,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeProjectCreate=>&Schema::Object(&[("target",false,Schema::Nullable(&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))]))),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("name",false,Schema::Text(1,200)),("goals",false,Schema::Text(0,16000)),("context",false,Schema::Text(0,16000)),("template",true,Schema::Enum("[\"tea-store\"]"))]),
OrdinaryCodeMethod::CodeProjectOpen=>&Schema::Object(&[("target",false,Schema::Nullable(&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))]))),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectCapability",false,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeProjectSelect=>&Schema::Object(&[("target",false,Schema::Nullable(&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))]))),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeTaskSelect=>&Schema::Object(&[("target",false,Schema::Nullable(&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))]))),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id),("searchProjectId",true,Schema::Id),("searchArchived",true,Schema::Bool)]),
OrdinaryCodeMethod::CodeTaskCreate=>&Schema::Object(&[("target",false,Schema::Nullable(&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))]))),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("request",false,Schema::Text(1,16000)),("mode",false,Schema::Enum("[\"manual\",\"muse\"]")),("runOptions",true,Schema::Object(&[("budget",true,Schema::Enum("[\"standard\",\"extended\",\"deep\"]")),("reasoning",false,Schema::Enum("[\"none\",\"minimal\",\"low\",\"medium\",\"high\",\"xhigh\",\"max\",\"ultra\"]")),("approval",false,Schema::Enum("[\"ask\",\"auto\",\"never\"]"))]))]),
OrdinaryCodeMethod::CodeTaskRename=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",true,Schema::Id),("title",false,Schema::Text(1,100))]),
OrdinaryCodeMethod::CodeTaskFlags=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id),("pinned",true,Schema::Bool),("archived",true,Schema::Bool)]),
OrdinaryCodeMethod::CodeTaskDelete=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id),("allowUnarchived",true,Schema::Bool)]),
OrdinaryCodeMethod::CodeSidebarMove=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("kind",false,Schema::Enum("[\"project\",\"chat\"]")),("id",false,Schema::Id),("section",false,Schema::Enum("[\"projects\",\"project\",\"pinned\",\"recents\"]")),("projectId",true,Schema::Id),("beforeId",true,Schema::Nullable(&Schema::Id))]),
OrdinaryCodeMethod::CodeInstructionsSet=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("text",false,Schema::Text(0,4000))]),
OrdinaryCodeMethod::CodeMemoriesSet=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("text",false,Schema::Text(0,1500))]),
OrdinaryCodeMethod::CodeLessonPropose=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id),("messageId",false,Schema::Id),("title",false,Schema::Text(1,100)),("text",false,Schema::Text(1,1500)),("applicability",false,Schema::Text(1,200))]),
OrdinaryCodeMethod::CodeLessonDecide=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("id",false,Schema::Id),("decision",false,Schema::Enum("[\"accept\",\"reject\",\"revoke\"]"))]),
OrdinaryCodeMethod::CodeWorktreesRead=>&Schema::Object(&[("projectId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeWorktreeCreate=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("branch",false,Schema::Text(1,200)),("base",false,Schema::Text(1,200))]),
OrdinaryCodeMethod::CodeWorktreeOpen=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeWorktreeRecover=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("id",false,Schema::Id),("branch",false,Schema::Text(1,200))]),
OrdinaryCodeMethod::CodeWorktreeArchive=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeWorktreeRestore=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeWorktreeSetup=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("script",false,Schema::Text(1,200))]),
OrdinaryCodeMethod::CodeHistoryFind=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Id),("query",false,Schema::Text(1,1000)),("cursor",true,Schema::Object(&[("messageId",false,Schema::Id),("offset",false,Schema::Integer(0,9007199254740991))])),("direction",false,Schema::Enum("[\"next\",\"previous\"]"))]),
OrdinaryCodeMethod::CodeChatsSearch=>&Schema::Object(&[("query",false,Schema::Text(0,200)),("includeArchived",false,Schema::Bool),("cursor",true,Schema::Text(1,4096)),("pageSize",true,Schema::Integer(1,100))]),
OrdinaryCodeMethod::CodeContextInspect=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id)),("text",false,Schema::Text(0,16000)),("files",false,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20))]),
OrdinaryCodeMethod::CodeContextRecentPrepare=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id),("count",false,Schema::Enum("[2,4,8]"))]),
OrdinaryCodeMethod::CodeContextRecentStage=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id),("digest",false,Schema::Hash)]),
OrdinaryCodeMethod::CodeContextRecentRemove=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeContextRecentPreference=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id),("enabled",false,Schema::Bool)]),
OrdinaryCodeMethod::CodeDraftSave=>&Schema::Object(&[("owner",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expectedDraftRevision",false,Schema::Revision),("text",false,Schema::Text(0,16000)),("mode",false,Schema::Enum("[\"chat\",\"plan\"]")),("files",false,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("images",false,Schema::Array(&Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))]),0,20)),("annotations",false,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20)),("textOnly",true,Schema::Enum("[true]")),("previousMode",true,Schema::Enum("[\"chat\",\"plan\"]")),("selection",true,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeDraftTransfer=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id)),("targetTaskId",false,Schema::Id),("expected",false,Schema::Object(&[("text",false,Schema::Text(0,16000)),("mode",false,Schema::Enum("[\"chat\",\"plan\"]")),("files",false,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("images",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))]),0,20)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20)),("updatedAt",true,Schema::Text(0,40))]))]),
OrdinaryCodeMethod::CodePromptsRead=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))]),
OrdinaryCodeMethod::CodePromptsPark=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id)),("expected",false,Schema::Object(&[("text",false,Schema::Text(0,16000)),("mode",false,Schema::Enum("[\"chat\",\"plan\"]")),("files",false,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("images",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))]),0,20)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20)),("updatedAt",true,Schema::Text(0,40))]))]),
OrdinaryCodeMethod::CodePromptsRestore=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id)),("id",false,Schema::Id),("expected",false,Schema::Object(&[("text",false,Schema::Text(0,16000)),("mode",false,Schema::Enum("[\"chat\",\"plan\"]")),("files",false,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("images",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))]),0,20)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20)),("updatedAt",true,Schema::Text(0,40))]))]),
OrdinaryCodeMethod::CodePromptsRemove=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id)),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeImageImport=>&Schema::Object(&[("owner",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("assetCapability",false,Schema::Text(1,4096)),("name",false,Schema::Text(1,255))]),
OrdinaryCodeMethod::CodeImageRead=>&Schema::Object(&[("projectId",false,Schema::Id),("image",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))])),("cursor",true,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeImportPrepare=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("sourceCapability",false,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeImportRead=>&Schema::Object(&[("token",false,Schema::Text(1,4096)),("id",false,Schema::Id),("before",true,Schema::Id),("messageId",true,Schema::Id),("offset",true,Schema::Integer(0,9007199254740991)),("limit",true,Schema::Integer(1,20))]),
OrdinaryCodeMethod::CodeImportSearch=>&Schema::Object(&[("token",false,Schema::Text(1,4096)),("query",false,Schema::Text(0,200)),("cursor",true,Schema::Text(1,4096)),("pageSize",true,Schema::Integer(1,100))]),
OrdinaryCodeMethod::CodeImportConfirm=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("token",false,Schema::Text(1,4096)),("ids",false,Schema::Array(&Schema::Id,0,100))]),
OrdinaryCodeMethod::CodeImportDiscard=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("token",false,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeImportRemove=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeReviewDiff=>&Schema::Object(&[("taskId",false,Schema::Id),("path",false,Schema::Relative),("revision",false,Schema::Text(1,4096)),("beforeHash",false,Schema::Nullable(&Schema::Hash)),("afterHash",false,Schema::Nullable(&Schema::Hash)),("checkpointId",true,Schema::Id)]),
OrdinaryCodeMethod::CodeReviewFile=>&Schema::Object(&[("taskId",false,Schema::Id),("scope",false,Schema::Enum("[\"run\",\"all\"]")),("runId",true,Schema::Id)]),
OrdinaryCodeMethod::CodeReviewFilePage=>&Schema::Object(&[("taskId",false,Schema::Id),("scope",false,Schema::Enum("[\"run\",\"all\",\"checkpoint\"]")),("runId",true,Schema::Id),("checkpointId",true,Schema::Id),("path",false,Schema::Relative),("revision",false,Schema::Text(1,4096)),("cursor",true,Schema::Text(1,4096)),("limit",true,Schema::Integer(1,100))]),
OrdinaryCodeMethod::CodeReviewCheckpoint=>&Schema::Object(&[("taskId",false,Schema::Id),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeReviewRun=>&Schema::Object(&[("taskId",false,Schema::Id),("runId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeReviewFeedback=>&Schema::Object(&[("taskId",false,Schema::Id),("runId",false,Schema::Id),("revision",false,Schema::Text(1,4096)),("path",false,Schema::Relative),("side",false,Schema::Enum("[\"before\",\"after\"]")),("start",false,Schema::Integer(1,9007199254740991)),("end",false,Schema::Integer(1,9007199254740991)),("note",false,Schema::Text(1,4000))]),
OrdinaryCodeMethod::CodeOutputRead=>&Schema::Object(&[("taskId",false,Schema::Id),("id",true,Schema::Id),("offset",true,Schema::Integer(0,9007199254740991)),("query",true,Schema::Text(0,1000))]),
OrdinaryCodeMethod::CodeSourceNavigate=>&Schema::Object(&[("projectId",false,Schema::Id),("operation",false,Schema::Enum("[\"definition\",\"references\",\"implementation\",\"hover\"]")),("path",false,Schema::Relative),("line",false,Schema::Integer(1,9007199254740991)),("column",false,Schema::Integer(1,9007199254740991))]),
OrdinaryCodeMethod::CodePlanUpdate=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("plan",false,Schema::Text(0,16000)),("criteria",false,Schema::Array(&Schema::Text(1,1000),0,20))]),
OrdinaryCodeMethod::CodePlanApprove=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeReviewMark=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("runId",false,Schema::Id),("revision",false,Schema::Text(1,4096)),("path",false,Schema::Relative),("reviewed",false,Schema::Bool)]),
OrdinaryCodeMethod::CodeReviewAccept=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("revision",false,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeCheckpointRestore=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("revision",false,Schema::Text(1,4096)),("paths",false,Schema::Array(&Schema::Relative,0,100))]),
OrdinaryCodeMethod::CodeActionsRead=>&Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeActionsSave=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id),("revision",false,Schema::Text(1,4096)),("definition",false,Schema::Object(&[("id",false,Schema::Text(1,80)),("name",false,Schema::Text(1,80)),("cwd",false,Schema::Relative),("commands",false,Schema::Object(&[("win32",true,Schema::Text(1,4000)),("darwin",true,Schema::Text(1,4000)),("linux",true,Schema::Text(1,4000))])),("timeoutSeconds",false,Schema::Integer(1,600))]))]),
OrdinaryCodeMethod::CodeActionsRun=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("taskId",false,Schema::Id),("revision",false,Schema::Text(1,4096)),("actionId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeValidationSave=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("projectId",false,Schema::Id),("scripts",false,Schema::Array(&Schema::Text(1,200),0,100))]),
OrdinaryCodeMethod::CodeValidationRun=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeCheckRun=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("script",false,Schema::Text(1,200))]),
OrdinaryCodeMethod::CodeCheckCancel=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodePreviewStart=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("script",false,Schema::Text(1,200))]),
OrdinaryCodeMethod::CodePreviewStop=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodePreviewInspect=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("revision",false,Schema::Text(1,4096)),("viewerLeaseId",true,Schema::Text(1,128))]),
OrdinaryCodeMethod::CodeRuntimeConnect=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("binaryCapability",true,Schema::Text(1,4096)),("transport",false,Schema::Enum("[\"exec\"]")),("fullAccess",false,Schema::Bool),("workspaceTools",true,Schema::Enum("[false]"))]),
OrdinaryCodeMethod::CodeRuntimeDisconnect=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeRuntimeAccess=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("fullAccess",false,Schema::Bool)]),
OrdinaryCodeMethod::CodeRuntimeOptions=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("runOptions",false,Schema::Object(&[("budget",true,Schema::Enum("[\"standard\",\"extended\",\"deep\"]")),("reasoning",false,Schema::Enum("[\"none\",\"minimal\",\"low\",\"medium\",\"high\",\"xhigh\",\"max\",\"ultra\"]")),("approval",false,Schema::Enum("[\"ask\",\"auto\",\"never\"]"))]))]),
OrdinaryCodeMethod::CodeRuntimeModels=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeMessageSend=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("text",false,Schema::Text(0,16000)),("mode",true,Schema::Enum("[\"chat\",\"plan\"]")),("files",true,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("images",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))]),0,20)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20))]),
OrdinaryCodeMethod::CodeRuntimeApproval=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("sessionId",false,Schema::Id),("approvalId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991)),("decisionToken",false,Schema::Text(1,4096))]),
OrdinaryCodeMethod::CodeRuntimeInput=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("userInputId",false,Schema::Id),("turnId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991)),("operation",false,Schema::Enum("[\"answer\",\"cancel\",\"engage\"]")),("answers",true,Schema::Array(&Schema::Object(&[("questionId",false,Schema::Id),("selectedLabel",true,Schema::Text(0,1000)),("selectedLabels",true,Schema::Array(&Schema::Text(0,1000),0,100)),("freeText",true,Schema::Text(0,16000))]),0,100))]),
OrdinaryCodeMethod::CodeQueueAdd=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("text",false,Schema::Text(0,16000)),("mode",true,Schema::Enum("[\"chat\",\"plan\"]")),("files",true,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100)),("images",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520)),("annotation",true,Schema::Object(&[("source",false,Schema::Object(&[("id",false,Schema::Hash),("name",false,Schema::Text(1,255)),("mime",false,Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]")),("bytes",false,Schema::Integer(1,20971520))])),("marks",false,Schema::Array(&Schema::Union(&[Schema::Object(&[("kind",false,Schema::Enum("[\"comment\"]")),("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0)),("text",false,Schema::Text(1,4000))]),Schema::Object(&[("kind",false,Schema::Enum("[\"pen\",\"arrow\",\"rect\"]")),("color",false,Schema::Text(1,30)),("points",false,Schema::Array(&Schema::Object(&[("x",false,Schema::Number(0.0,1.0)),("y",false,Schema::Number(0.0,1.0))]),0,1000))])]),0,100))]))]),0,20)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20)),("runOptions",true,Schema::Object(&[("budget",true,Schema::Enum("[\"standard\",\"extended\",\"deep\"]")),("reasoning",false,Schema::Enum("[\"none\",\"minimal\",\"low\",\"medium\",\"high\",\"xhigh\",\"max\",\"ultra\"]")),("approval",false,Schema::Enum("[\"ask\",\"auto\",\"never\"]"))]))]),
OrdinaryCodeMethod::CodeQueueMove=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("beforeId",false,Schema::Nullable(&Schema::Id))]),
OrdinaryCodeMethod::CodeQueueBeginEdit=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("expectedRevision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeQueueEdit=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("expectedRevision",false,Schema::Integer(0,9007199254740991)),("text",false,Schema::Text(0,16000)),("mode",false,Schema::Enum("[\"chat\",\"plan\"]")),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20))]),
OrdinaryCodeMethod::CodeQueueSend=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("expectedRevision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeQueueSteer=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("expectedRevision",false,Schema::Integer(0,9007199254740991)),("expectedTurnId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeQueueRemove=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id),("taskId",true,Schema::Id),("expectedRevision",true,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeQueuePause=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeQueueResume=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeQueueEnabled=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("enabled",false,Schema::Bool)]),
OrdinaryCodeMethod::CodeMessageSteer=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("expectedTurnId",false,Schema::Id),("text",false,Schema::Text(0,16000)),("annotations",true,Schema::Array(&Schema::Object(&[("id",false,Schema::Id),("page",false,Schema::Text(1,4000)),("target",false,Schema::Object(&[("selector",false,Schema::Text(1,4000)),("tag",false,Schema::Text(1,100)),("title",false,Schema::Text(0,4000)),("text",false,Schema::Text(0,8000)),("rect",false,Schema::Object(&[("x",false,Schema::Number(-10000000.0,10000000.0)),("y",false,Schema::Number(-10000000.0,10000000.0)),("width",false,Schema::Number(0.0,10000000.0)),("height",false,Schema::Number(0.0,10000000.0))])),("styles",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))])),("note",false,Schema::Text(0,4000)),("styleChanges",true,Schema::Object(&[("color",true,Schema::Text(1,200)),("backgroundColor",true,Schema::Text(1,200)),("opacity",true,Schema::Text(1,200)),("fontFamily",true,Schema::Text(1,200)),("fontSize",true,Schema::Text(1,200)),("fontWeight",true,Schema::Text(1,200)),("lineHeight",true,Schema::Text(1,200)),("letterSpacing",true,Schema::Text(1,200)),("padding",true,Schema::Text(1,200)),("margin",true,Schema::Text(1,200)),("borderRadius",true,Schema::Text(1,200)),("width",true,Schema::Text(1,200)),("height",true,Schema::Text(1,200))]))]),0,20))]),
OrdinaryCodeMethod::CodeChatFork=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",true,Schema::Id),("messageId",true,Schema::Id)]),
OrdinaryCodeMethod::CodeChatSide=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("text",true,Schema::Text(0,16000))]),
OrdinaryCodeMethod::CodeQueueSide=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("expectedRevision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeWorkflowSave=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("workflow",false,Schema::Object(&[("id",false,Schema::Text(1,100)),("title",false,Schema::Text(1,100)),("scope",false,Schema::Array(&Schema::Relative,0,20)),("checks",false,Schema::Array(&Schema::Text(1,500),1,10)),("phases",false,Schema::Array(&Schema::Object(&[("requiredChecks",true,Schema::Array(&Schema::Text(1,80),1,10)),("title",false,Schema::Text(1,100)),("instructions",false,Schema::Text(1,3000)),("budget",false,Schema::Enum("[\"standard\",\"extended\",\"deep\"]"))]),1,4))]))]),
OrdinaryCodeMethod::CodeWorkflowDelete=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id)]),
OrdinaryCodeMethod::CodeWorkflowQueue=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id),("taskId",false,Schema::Id),("workflowId",false,Schema::Id),("objective",false,Schema::Text(1,3000))]),
OrdinaryCodeMethod::CodeContextHandoff=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("id",false,Schema::Id),("sourceTaskId",false,Schema::Id),("targetTaskId",false,Schema::Id),("text",false,Schema::Text(0,16000)),("files",false,Schema::Array(&Schema::Object(&[("path",false,Schema::Relative),("hash",false,Schema::Hash)]),0,100))]),
OrdinaryCodeMethod::CodeGoalSet=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("objective",false,Schema::Text(1,1000)),("status",false,Schema::Enum("[\"active\",\"paused\"]"))]),
OrdinaryCodeMethod::CodeGoalContinue=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("maxRounds",false,Schema::Integer(1,8)),("minutes",false,Schema::Integer(1,60))]),
OrdinaryCodeMethod::CodeGoalPause=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeReviewerCreate=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("parentTaskId",false,Schema::Id),("projectId",false,Schema::Id),("role",false,Schema::Enum("[\"correctness\",\"tests\",\"investigator\"]")),("question",false,Schema::Text(1,2000))]),
OrdinaryCodeMethod::CodeReviewerIntegrate=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeReviewerCancel=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeChildInspect=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildSend=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991)),("body",false,Schema::Text(1,8000))]),
OrdinaryCodeMethod::CodeChildFollowup=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991)),("body",false,Schema::Text(1,8000))]),
OrdinaryCodeMethod::CodeChildInterrupt=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildStop=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildResume=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildReopen=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildClose=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildReadResult=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildRetry=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991)),("childId",false,Schema::Id),("attempt",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeChildSkip=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("itemId",false,Schema::Id),("revision",false,Schema::Integer(0,9007199254740991)),("childId",false,Schema::Id),("attempt",false,Schema::Integer(0,9007199254740991))]),
OrdinaryCodeMethod::CodeSessionCompact=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("sessionId",false,Schema::Id),("turnId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeSessionRecover=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("choice",false,Schema::Enum("[\"continue\",\"fresh\"]"))]),
OrdinaryCodeMethod::CodeWorkStop=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("taskId",false,Schema::Id),("id",false,Schema::Id),("controlId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeMcpRead=>&Schema::Object(&[("taskId",false,Schema::Id),("sessionId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeDiscoveryInspect=>&Schema::Object(&[("taskId",false,Schema::Id)]),
OrdinaryCodeMethod::CodeActivityRead=>&Schema::Object(&[("cursor",true,Schema::Text(1,4096)),("pageSize",true,Schema::Integer(1,100))]),
OrdinaryCodeMethod::CodeActivityMark=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))])),("ids",false,Schema::Array(&Schema::Id,0,100)),("read",false,Schema::Bool)]),
OrdinaryCodeMethod::CodeRefresh=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),
OrdinaryCodeMethod::CodeErrorClear=>&Schema::Object(&[("target",false,Schema::Object(&[("projectId",false,Schema::Id),("taskId",false,Schema::Nullable(&Schema::Id))])),("expected",false,Schema::Object(&[("selection",false,Schema::Text(1,4096))]))]),}
}
fn valid_schema(schema: &Schema, value: &Value) -> bool {
    match schema {
        Schema::Text(min, max) => value.as_str().is_some_and(|s| {
            let n = s.encode_utf16().count();
            n >= *min && n <= *max && !s.contains('\0')
        }),
        Schema::Id => value.as_str().is_some_and(valid_identifier),
        Schema::Revision => serde_json::from_value::<Revision>(value.clone()).is_ok(),
        Schema::Hash => value.as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }),
        Schema::Relative => value.as_str().is_some_and(|s| {
            !s.is_empty()
                && s.encode_utf16().count() <= 4096
                && !s.starts_with(['/', '\\'])
                && !(s.as_bytes().get(1) == Some(&b':') && s.as_bytes()[0].is_ascii_alphabetic())
                && !s.chars().any(|c| c <= '\u{1f}')
                && !s.split(['/', '\\']).any(|p| p == "..")
        }),
        Schema::Bool => value.is_boolean(),
        Schema::Integer(min, max) => value.as_u64().is_some_and(|n| n >= *min && n <= *max),
        Schema::Number(min, max) => value
            .as_f64()
            .is_some_and(|n| n.is_finite() && n >= *min && n <= *max),
        Schema::Enum(json) => {
            serde_json::from_str::<Vec<Value>>(json).is_ok_and(|values| values.contains(value))
        }
        Schema::Nullable(inner) => value.is_null() || valid_schema(inner, value),
        Schema::Array(inner, min, max) => value.as_array().is_some_and(|a| {
            a.len() >= *min && a.len() <= *max && a.iter().all(|v| valid_schema(inner, v))
        }),
        Schema::Object(fields) => value.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| fields.iter().any(|(name, _, _)| name == k))
                && fields.iter().all(|(name, optional, schema)| {
                    o.get(*name).map_or(*optional, |v| valid_schema(schema, v))
                })
        }),
        Schema::Union(variants) => variants.iter().any(|s| valid_schema(s, value)),
    }
}
pub fn validate_request_value(value: &Value) -> Result<(), String> {
    let invalid = || "Invalid closed Code request".to_string();
    let o = value.as_object().ok_or_else(invalid)?;
    if o.len() != 6
        || !o.keys().all(|k| {
            [
                "protocol",
                "generation",
                "kind",
                "requestId",
                "method",
                "params",
            ]
            .contains(&k.as_str())
        })
        || o.get("protocol") != Some(&Value::from(2))
        || o.get("kind") != Some(&Value::from("request"))
        || !["generation", "requestId"].iter().all(|k| {
            o.get(*k)
                .and_then(Value::as_str)
                .is_some_and(valid_identifier)
        })
    {
        return Err(invalid());
    }
    let method: OrdinaryCodeMethod =
        serde_json::from_value(o.get("method").cloned().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
    let p = o.get("params").ok_or_else(invalid)?;
    if !valid_schema(schema_for(method), p)
        || !fits_wire_budget(value, MAX_FRAME_BYTES)
    {
        return Err(invalid());
    }
    if let Some(target) = p.get("target").filter(|v| !v.is_null()) {
        if p.get("projectId")
            .is_some_and(|id| Some(id) != target.get("projectId"))
            && !matches!(
                method,
                OrdinaryCodeMethod::CodeSidebarMove | OrdinaryCodeMethod::CodeReviewerCreate
            )
        {
            return Err(invalid());
        }
        if p.get("taskId")
            .is_some_and(|id| Some(id) != target.get("taskId"))
            && method != OrdinaryCodeMethod::CodeReviewerIntegrate
        {
            return Err(invalid());
        }
        for field in ["parentTaskId", "sourceTaskId"] {
            if p.get(field)
                .is_some_and(|id| Some(id) != target.get("taskId"))
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeScope {
    #[serde(rename = "ordinary-code-v1")]
    Ordinary,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeCredentialMode {
    #[serde(rename = "cli-owned")]
    CliOwned,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeExecTransport {
    #[serde(rename = "exec")]
    Exec,
}
// RESPONSE DTOS

pub type Target = OrdinaryCodeTaskReadParamsTarget;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContentRef {
    pub kind: ContentRefKind,
    pub body_ref: String,
    pub encoding: ContentEncoding,
    pub bytes: u64,
    pub characters: u64,
    pub hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ContentRefKind {
    #[serde(rename = "contentRef")]
    ContentRef,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ContentEncoding {
    #[serde(rename = "utf8")]
    Utf8,
    #[serde(rename = "json")]
    Json,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeData<T> {
    Reference(ContentRef),
    Inline(T),
}
pub type OrdinaryCodeText = OrdinaryCodeData<String>;
pub type OrdinaryCodeList<T> = OrdinaryCodeData<Vec<T>>;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrdinaryCodePage<T> {
    pub items: Vec<OrdinaryCodeData<T>>,
    pub next_cursor: Option<String>,
}
macro_rules! dto {($name:ident {$($field:ident:$ty:ty),*$(,)?})=>{#[derive(Debug,Clone,Serialize,Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] pub struct $name {$(pub $field:$ty),*}};}
dto!(OrdinaryCodeAvailability {available:bool,reason:Option<String>});
dto!(OrdinaryCodeCapabilities {scope:OrdinaryCodeScope,credential_mode:OrdinaryCodeCredentialMode,transport:OrdinaryCodeExecTransport,models:bool,msp:bool,app_tools:bool,public_web_mcp:bool,external_runtime_adapter:OrdinaryCodeAvailability,methods:Vec<OrdinaryCodeMethod>,availability:BTreeMap<OrdinaryCodeMethod,OrdinaryCodeAvailability>});
dto!(OrdinaryCodeHello {protocol:u8,generation:String,methods:Vec<OrdinaryCodeMethod>,capabilities:OrdinaryCodeCapabilities});
dto!(OrdinaryCodeScript {
    name: String,
    command: OrdinaryCodeText
});
dto!(OrdinaryCodeLesson {id:String,title:OrdinaryCodeText,text:OrdinaryCodeText,applicability:OrdinaryCodeText,status:String,source_task_id:Option<String>,source_message_id:Option<String>,created_at:Option<String>,updated_at:Option<String>});
dto!(OrdinaryCodeProject {id:String,name:String,demo:Option<bool>,branch:Option<String>,repository_url:Option<String>,instructions:Option<OrdinaryCodeText>,validation_scripts:Option<OrdinaryCodeList<String>>,scripts:OrdinaryCodeList<OrdinaryCodeScript>,lessons:OrdinaryCodeList<OrdinaryCodeLesson>});
dto!(OrdinaryCodeTask {id:String,project_id:String,title:String,mode:Option<String>,created_at:Option<String>,updated_at:Option<String>,accepted_revision:Option<String>,pinned:Option<bool>,archived:Option<bool>,archived_at:Option<String>,runtime_busy:Option<bool>,runtime_status:Option<String>,runtime_complete:Option<bool>});
dto!(OrdinaryCodeWorkflowPhase {title:String,instructions:OrdinaryCodeText,budget:String,required_checks:Option<OrdinaryCodeList<String>>});
dto!(OrdinaryCodeWorkflow {id:String,title:String,scope:OrdinaryCodeList<String>,checks:OrdinaryCodeList<OrdinaryCodeText>,phases:OrdinaryCodeList<OrdinaryCodeWorkflowPhase>});
dto!(OrdinaryCodeSnapshot {revision:Revision,selection:String,active:Option<Target>,projects:OrdinaryCodePage<OrdinaryCodeProject>,tasks:OrdinaryCodePage<OrdinaryCodeTask>,memories:OrdinaryCodeText,workflows:OrdinaryCodeList<OrdinaryCodeWorkflow>,capabilities:OrdinaryCodeCapabilities,source_error:Option<String>});
dto!(OrdinaryCodeFileRef {
    path: String,
    hash: String
});
dto!(OrdinaryCodeImageBase {
    id: String,
    name: String,
    mime: String,
    bytes: u64
});
dto!(OrdinaryCodePoint { x: f64, y: f64 });
dto!(OrdinaryCodeImageMark {kind:String,x:Option<f64>,y:Option<f64>,text:Option<OrdinaryCodeText>,color:Option<String>,points:Option<OrdinaryCodeList<OrdinaryCodePoint>>});
dto!(OrdinaryCodeImageAnnotation {source:OrdinaryCodeImageBase,marks:OrdinaryCodeList<OrdinaryCodeImageMark>});
dto!(OrdinaryCodeImage {id:String,name:String,mime:String,bytes:u64,annotation:Option<OrdinaryCodeImageAnnotation>});
dto!(OrdinaryCodeStyles {color:Option<String>,background_color:Option<String>,opacity:Option<String>,font_family:Option<String>,font_size:Option<String>,font_weight:Option<String>,line_height:Option<String>,letter_spacing:Option<String>,padding:Option<String>,margin:Option<String>,border_radius:Option<String>,width:Option<String>,height:Option<String>});
dto!(OrdinaryCodeRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64
});
dto!(OrdinaryCodeAnnotationTarget {selector:String,tag:String,title:OrdinaryCodeText,text:OrdinaryCodeText,rect:OrdinaryCodeRect,styles:Option<OrdinaryCodeStyles>});
dto!(OrdinaryCodeAnnotation {id:String,page:String,target:OrdinaryCodeAnnotationTarget,note:OrdinaryCodeText,style_changes:Option<OrdinaryCodeStyles>});
dto!(OrdinaryCodeDraft {text:OrdinaryCodeText,mode:String,updated_at:Option<String>,files:OrdinaryCodeList<OrdinaryCodeFileRef>,images:OrdinaryCodeList<OrdinaryCodeImage>,annotations:Option<OrdinaryCodeList<OrdinaryCodeAnnotation>>});
dto!(OrdinaryCodePromptEntry {
    id: String,
    draft: OrdinaryCodeDraft
});
dto!(OrdinaryCodeShelf {draft:Option<OrdinaryCodeDraft>,entries:OrdinaryCodeList<OrdinaryCodePromptEntry>,draft_revision:Revision});
dto!(OrdinaryCodeRunOptions {budget:Option<String>,reasoning:Option<String>,approval:Option<String>});
dto!(OrdinaryCodeQueueWorkflow {
    id: String,
    title: String,
    phase: String,
    index: u64,
    total: u64
});
dto!(OrdinaryCodeQueueHandoff {
    id: String,
    source_task_id: String,
    source_title: String
});
dto!(OrdinaryCodeQueueItem {id:String,revision:Option<u64>,text:OrdinaryCodeText,mode:String,files:OrdinaryCodeList<OrdinaryCodeFileRef>,images:OrdinaryCodeList<OrdinaryCodeImage>,annotations:OrdinaryCodeList<OrdinaryCodeAnnotation>,updated_at:Option<String>,at:Option<String>,delivery:Option<String>,required_checks:Option<OrdinaryCodeList<String>>,run_options:OrdinaryCodeQueueRunOptions,workflow:Option<OrdinaryCodeQueueWorkflow>,handoff:Option<OrdinaryCodeQueueHandoff>});
dto!(OrdinaryCodeWork {id:String,task_id:String,project_id:String,title:String,project_name:String,label:String,kind:String,can_stop:bool,control_id:Option<String>});
dto!(OrdinaryCodeActivity {id:String,task_id:String,source:Option<String>,source_id:Option<String>,kind:String,at:String,read_at:Option<String>,title:String,project_name:String});
dto!(OrdinaryCodeSourceFile {path:String,status:Option<String>,additions:Option<u64>,deletions:Option<u64>,before:Option<OrdinaryCodeText>,after:Option<OrdinaryCodeText>,binary:Option<bool>,approximate:Option<bool>,omitted:Option<bool>,before_hash:Option<String>,after_hash:Option<String>,revision:Option<String>,checkpoint_id:Option<String>,restorable:Option<bool>,stale:Option<bool>,reviewed:Option<bool>});
dto!(OrdinaryCodeCheck {id:String,script:Option<String>,status:String,revision:String,exit_code:Option<i64>,log:Option<OrdinaryCodeText>,started_at:Option<String>,ended_at:Option<String>});
dto!(OrdinaryCodeCheckpointSummary {
    id: String,
    task_id: String,
    title: String,
    revision: String,
    created_at: String
});
dto!(OrdinaryCodeNativeSession {id:Option<String>,seeded:Option<bool>,status:Option<String>,transport:Option<String>,full_access:Option<bool>,workspace_tools:Option<bool>,workspace_toolset:Option<String>});
dto!(OrdinaryCodeGoalDriver {id:Option<String>,armed:Option<bool>,phase:Option<String>,reason:Option<OrdinaryCodeText>,rounds:Option<u64>,max_rounds:Option<u64>,deadline:Option<u64>,minutes:Option<u64>,repeated_failures:Option<u64>,last_failure:Option<OrdinaryCodeText>});
dto!(OrdinaryCodeGoal {
    objective: OrdinaryCodeText,
    status: String,
    driver: OrdinaryCodeGoalDriver
});
dto!(OrdinaryCodeExecutionReceipt {id:String,phase:Option<String>,result:Option<String>,acceptance:Option<String>,delivery:Option<String>,created_at:Option<String>,updated_at:Option<String>,run_id:Option<String>,native_session_id:Option<String>,host_version:Option<String>,prompt_hash:Option<String>,revision:Option<String>,reason:Option<String>});
dto!(OrdinaryCodeSummarySection {id:String,project_id:String,title:String,mode:Option<String>,created_at:Option<String>,updated_at:Option<String>,accepted_revision:Option<String>,pinned:Option<bool>,archived:Option<bool>,archived_at:Option<String>,runtime_busy:Option<bool>,runtime_status:Option<String>,runtime_complete:Option<bool>,request:Option<OrdinaryCodeText>,plan:Option<OrdinaryCodeText>,criteria:Option<OrdinaryCodeList<OrdinaryCodeText>>,plan_approved:Option<bool>,revision:Option<String>,baseline_revision:Option<String>,preview_revision:Option<String>,draft:Option<OrdinaryCodeDraft>});
dto!(OrdinaryCodeQueueSection {queue_enabled:Option<bool>,queue_paused:Option<bool>,queue_hold:Option<bool>,queue_error:Option<OrdinaryCodeText>,items:OrdinaryCodeList<OrdinaryCodeQueueItem>});
dto!(OrdinaryCodeActivitySection {items:OrdinaryCodeList<OrdinaryCodeWork>,events:OrdinaryCodeList<OrdinaryCodeActivity>});
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrdinaryCodePreviewStatusKind {
    Stopped,
    Starting,
    Running,
    Failed,
    Unavailable,
}
dto!(OrdinaryCodePreviewViewer {
    lease_id: String,
    url: String
});
dto!(OrdinaryCodePreviewStatus {status:OrdinaryCodePreviewStatusKind,script:Option<String>,revision:Option<String>,viewer:Option<OrdinaryCodePreviewViewer>});
dto!(OrdinaryCodeReviewSection {revision:String,plan_approved:bool,accepted_revision:Option<String>,preview_revision:Option<String>,preview_status:Option<OrdinaryCodePreviewStatus>,changes:OrdinaryCodeList<OrdinaryCodeSourceFile>,check:Option<OrdinaryCodeCheck>,checks:OrdinaryCodeList<OrdinaryCodeCheck>,checkpoints:OrdinaryCodeList<OrdinaryCodeCheckpointSummary>});
dto!(OrdinaryCodeCompactionReceipt {command_id:String,session_id:String,turn_id:String,status:String,reason:Option<OrdinaryCodeText>,at:Option<String>,item_id:Option<String>,tokens_before:Option<u64>,tokens_after:Option<u64>,summarized_through:Option<String>});
dto!(OrdinaryCodeForkRelease {
    outcome: String,
    view_cursor: String
});
dto!(OrdinaryCodeForkReceipt {session_id:Option<String>,source_session_id:Option<String>,command_id:String,last_turn_id:Option<String>,child_session_id:Option<String>,leave_command_id:Option<String>,status:String,at:Option<String>,reason:Option<OrdinaryCodeText>,release:Option<OrdinaryCodeForkRelease>});
dto!(OrdinaryCodeInputPrompt { revision: u64 });
dto!(OrdinaryCodeInputReceipt {command_id:String,session_id:String,user_input_id:String,turn_id:String,operation:String,status:String,at:Option<String>,reason:Option<OrdinaryCodeText>,prompt:Option<OrdinaryCodeInputPrompt>});
dto!(OrdinaryCodeSteeringReceipt {command_id:String,turn_id:String,status:String,text:Option<OrdinaryCodeText>,at:Option<String>});
dto!(OrdinaryCodeReviewContract {parent_task_id:String,parent_project_id:String,source_revision:String,input_revision:String,role:String,question:OrdinaryCodeText,budget:String,created_at:String,integrated_at:Option<String>});
dto!(OrdinaryCodeRecentContext {count:u64,auto_prepare:bool,prepared:Option<OrdinaryCodeRecentCapsule>,staged_digest:Option<String>});
dto!(OrdinaryCodeSessionSection {native_session:OrdinaryCodeNativeSession,goal:Option<OrdinaryCodeGoal>,recent_context:Option<OrdinaryCodeRecentContext>,fork_receipts:OrdinaryCodeList<OrdinaryCodeForkReceipt>,compaction_receipts:OrdinaryCodeList<OrdinaryCodeCompactionReceipt>,input_receipts:OrdinaryCodeList<OrdinaryCodeInputReceipt>,steering_receipts:OrdinaryCodeList<OrdinaryCodeSteeringReceipt>,review_contract:Option<OrdinaryCodeReviewContract>,review_children:OrdinaryCodeList<String>,execution_receipts:OrdinaryCodeList<OrdinaryCodeExecutionReceipt>,run_options:Option<OrdinaryCodeRunOptions>});
dto!(OrdinaryCodeChildAttempt {child_id:String,attempt:u64,status:String,terminal:Option<String>,label:Option<String>,failure_reason:Option<OrdinaryCodeText>});
dto!(OrdinaryCodeChildResult {summary:Option<OrdinaryCodeText>,text:Option<OrdinaryCodeText>,error_kind:Option<String>});
dto!(OrdinaryCodeChild {item_id:String,turn_id:Option<String>,kind:String,revision:u64,status:String,control_status:Option<String>,objective:Option<OrdinaryCodeText>,label:Option<String>,fallback_text:Option<OrdinaryCodeText>,truncated:Option<bool>,controls_unavailable:Option<bool>,child_session_id:Option<String>,actions:OrdinaryCodeList<String>,children:OrdinaryCodeList<OrdinaryCodeChildAttempt>,result:OrdinaryCodeChildResult});
dto!(OrdinaryCodeChildren {items:OrdinaryCodeList<OrdinaryCodeChild>,truncated:bool});
dto!(OrdinaryCodeApprovalChoice {label:Option<String>,description:Option<OrdinaryCodeText>,choice_id:Option<String>,scope:Option<String>,decision:Option<String>,decision_token:Option<String>});
dto!(OrdinaryCodeQuestionOption {label:String,description:Option<OrdinaryCodeText>});
dto!(OrdinaryCodeQuestionSelection {mode:Option<String>,min_selections:Option<u64>,max_selections:Option<u64>});
dto!(OrdinaryCodeQuestion {id:String,header:Option<String>,question:OrdinaryCodeText,options:OrdinaryCodeList<OrdinaryCodeQuestionOption>,selection:OrdinaryCodeQuestionSelection});
dto!(OrdinaryCodePending {kind:String,session_id:Option<String>,approval_id:Option<String>,user_input_id:Option<String>,turn_id:Option<String>,revision:Option<u64>,title:Option<String>,description:Option<OrdinaryCodeText>,available_choices:OrdinaryCodeList<OrdinaryCodeApprovalChoice>,questions:OrdinaryCodeList<OrdinaryCodeQuestion>});
dto!(OrdinaryCodeRuntimeSection {scope:OrdinaryCodeScope,status:Option<String>,reason:Option<OrdinaryCodeText>,sdk_version:Option<String>,host_version:Option<String>,session_id:Option<String>,native_session_id:Option<String>,permission_verified:Option<bool>,cleanup:Option<String>,transport:Option<OrdinaryCodeExecTransport>,full_access:Option<bool>,effective_full_access:Option<bool>,effective_shell_enabled:Option<bool>,shell_enabled:Option<bool>,shell_unavailable_reason:Option<String>,turn_id:Option<String>,root_turn_id:Option<String>,input_accepted:Option<bool>,run_id:Option<String>,planning:Option<bool>,operation_busy:Option<bool>,foreground_active:Option<bool>,children_busy:Option<bool>,child_work_pending:Option<u64>,session_seeded:Option<bool>,durable_sessions:Option<bool>,images_supported:Option<bool>,models_supported:Option<bool>,hooks_supported:Option<bool>,questions_supported:Option<bool>,steering_supported:Option<bool>,child_controls_supported:Option<bool>,compaction_supported:Option<bool>,interactive_available:Option<bool>,workspace_tools:Option<bool>,live_verified:bool,run_options:OrdinaryCodeRunOptions,children:OrdinaryCodeChildren,pending:Option<OrdinaryCodePending>});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeSectionValue {
    Summary(Box<OrdinaryCodeSummarySection>),
    Runtime(Box<OrdinaryCodeRuntimeSection>),
    Queue(Box<OrdinaryCodeQueueSection>),
    Activity(Box<OrdinaryCodeActivitySection>),
    Review(Box<OrdinaryCodeReviewSection>),
    Session(Box<OrdinaryCodeSessionSection>),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrdinaryCodeSection {
    Summary,
    Runtime,
    Queue,
    Activity,
    Review,
    Session,
}
dto!(OrdinaryCodeSectionPage {section:OrdinaryCodeSection,target:Target,revision:String,items:Vec<OrdinaryCodeData<OrdinaryCodeSectionValue>>,next_cursor:Option<String>});
dto!(OrdinaryCodeWorktree {id:String,branch:String,base:Option<String>,commit:Option<String>,created_at:Option<String>,status:String,available:Option<bool>,locked:Option<bool>,archive_commit:Option<String>,archived_at:Option<String>,recovered_from:Option<String>});
dto!(OrdinaryCodeWorktrees {branch:Option<String>,head:Option<String>,dirty:Option<bool>,items:OrdinaryCodeList<OrdinaryCodeWorktree>});
dto!(OrdinaryCodeImportedSummary {format:Option<String>,source_name:Option<String>,source_digest:Option<String>,imported_at:Option<String>,message_count:Option<u64>,omitted_messages:Option<u64>,omitted_blocks:Option<u64>,simulation:Option<bool>});
dto!(OrdinaryCodeChatSearchRow {id:String,project_id:Option<String>,title:String,mode:Option<String>,created_at:Option<String>,updated_at:Option<String>,accepted_revision:Option<String>,pinned:Option<bool>,archived:Option<bool>,archived_at:Option<String>,runtime_busy:Option<bool>,runtime_status:Option<String>,runtime_complete:Option<bool>,project_name:Option<String>,snippet:Option<OrdinaryCodeText>,message_id:Option<String>,offset:Option<u64>,at:Option<String>,imported:Option<OrdinaryCodeImportedSummary>});
dto!(OrdinaryCodeHistoryHit {message_id:String,role:String,offset:u64,length:u64,excerpt_offset:u64,excerpt:OrdinaryCodeText,capture_truncated:Option<bool>});
dto!(OrdinaryCodeHistoryFind {coverage:String,wrapped:bool,hit:Option<OrdinaryCodeHistoryHit>});
dto!(OrdinaryCodeContextAttachment {
    path: String,
    hash: String,
    text: OrdinaryCodeText
});
dto!(OrdinaryCodeContextFile {
    path: String,
    hash: String,
    characters: u64
});
dto!(OrdinaryCodeContext {characters:u64,estimated_tokens:u64,included_messages:u64,omitted_messages:u64,truncated_messages:u64,file_count:u64,replayed_files:u64,limit:u64,prompt:OrdinaryCodeText,history_mode:Option<String>,attachments:OrdinaryCodeList<OrdinaryCodeContextAttachment>,files:OrdinaryCodeList<OrdinaryCodeContextFile>});
dto!(OrdinaryCodeFileHistory {run_id:String,captured_at:Option<String>,status:String});
dto!(OrdinaryCodeFileReviewRow {path:String,status:String,before_hash:Option<String>,after_hash:Option<String>,before_size:Option<u64>,after_size:Option<u64>,binary:Option<bool>,available:bool,reason:Option<String>,counts_known:Option<bool>,additions:Option<u64>,deletions:Option<u64>,history:OrdinaryCodeList<OrdinaryCodeFileHistory>});
dto!(OrdinaryCodeFileReview {task_id:String,scope:String,run_id:Option<String>,revision:String,status:String,reason:Option<String>,captured_at:Option<String>,files:OrdinaryCodeList<OrdinaryCodeFileReviewRow>});
dto!(OrdinaryCodeDiffLine {kind:String,old_line:Option<u64>,new_line:Option<u64>,text:OrdinaryCodeText,no_newline:Option<bool>,continued:Option<bool>,ending:Option<bool>});
dto!(OrdinaryCodeFilePage {path:String,revision:String,status:String,reason:Option<String>,next_cursor:Option<String>,total_rows:Option<u64>,additions:Option<u64>,deletions:Option<u64>,approximate:Option<bool>,rows:OrdinaryCodeList<OrdinaryCodeDiffLine>});
dto!(OrdinaryCodeRestoreOperation {id:String,status:String,completed:u64,total:u64,pending:Option<String>});
dto!(OrdinaryCodeCheckpoint {revision:String,files:OrdinaryCodeList<OrdinaryCodeSourceFile>,operations:OrdinaryCodeList<OrdinaryCodeRestoreOperation>});
dto!(OrdinaryCodeRunReview {task_id:String,run_id:String,status:String,revision:Option<String>,reason:Option<String>,created_at:Option<String>,captured_at:Option<String>,omitted_files:Option<u64>,sample:Option<bool>,files:OrdinaryCodeList<OrdinaryCodeSourceFile>});
dto!(OrdinaryCodeFeedback {text:OrdinaryCodeText,revision:Option<String>,task_id:Option<String>,run_id:Option<String>,path:Option<String>});
dto!(OrdinaryCodeOutputSummary {
    id: String,
    label: String,
    status: String,
    received: u64,
    length: u64,
    capture_truncated: bool,
    source_truncated: bool
});
dto!(OrdinaryCodeOutputMatch {
    offset: u64,
    length: u64
});
dto!(OrdinaryCodeOutputSelection {id:String,label:String,status:String,received:u64,length:u64,capture_truncated:bool,source_truncated:bool,offset:u64,text:OrdinaryCodeText,r#match:Option<OrdinaryCodeOutputMatch>});
dto!(OrdinaryCodeOutput {items:OrdinaryCodeList<OrdinaryCodeOutputSummary>,selected:Option<OrdinaryCodeOutputSelection>});
dto!(OrdinaryCodeActionCommands {win32:Option<String>,darwin:Option<String>,linux:Option<String>});
dto!(OrdinaryCodeAction {id:String,name:String,cwd:String,timeout_seconds:u64,command:Option<OrdinaryCodeText>,shell:Option<String>,supported:bool,commands:OrdinaryCodeActionCommands});
dto!(OrdinaryCodeActions {project_id:String,task_id:String,platform:String,revision:String,sample:Option<bool>,actions:OrdinaryCodeList<OrdinaryCodeAction>});
dto!(OrdinaryCodeMcpServer {name:String,source:Option<String>,transport:Option<String>,oauth:Option<bool>});
dto!(OrdinaryCodeMcp {session_id:String,read_at:Option<String>,omitted:Option<u64>,simulation:Option<bool>,servers:OrdinaryCodeList<OrdinaryCodeMcpServer>});
dto!(OrdinaryCodeSourceAuth {status:Option<String>,reason:Option<String>});
dto!(OrdinaryCodeDiscoverySource {id:String,name:String,revision:String,transport:Option<String>,header_keys:Option<OrdinaryCodeList<String>>,environment_keys:Option<OrdinaryCodeList<String>>,eligible:bool,reason:Option<String>,auth_eligible:Option<bool>,auth_binding_revision:Option<String>,auth:OrdinaryCodeSourceAuth});
dto!(OrdinaryCodeDiscovery {owner_id:String,rows:OrdinaryCodeList<OrdinaryCodeDiscoverySource>});
dto!(OrdinaryCodeImportConversation {id:String,title:String,format:String,message_count:u64,text_bytes:u64,index_terms:u64,omitted_messages:u64,omitted_blocks:u64,snippet:Option<OrdinaryCodeText>,duplicate:bool});
dto!(OrdinaryCodeImportPreview {token:String,source_name:String,source_digest:String,expires_at:String,skipped_conversations:u64,text_bytes:u64,simulation:Option<bool>,conversations:OrdinaryCodeList<OrdinaryCodeImportConversation>});
dto!(OrdinaryCodeImportConfirmation {imported:u64,skipped:u64,ids:OrdinaryCodeList<String>,preview:OrdinaryCodeImportPreview});
dto!(OrdinaryCodeImportMessage {id:String,role:String,text:OrdinaryCodeText,at:Option<String>,text_length:u64,offset:u64,capture_truncated:Option<bool>,files:OrdinaryCodeList<OrdinaryCodeFileRef>,images:OrdinaryCodeList<OrdinaryCodeImage>});
dto!(OrdinaryCodeImportRead {total:u64,before:Option<String>,coverage:String,messages:OrdinaryCodeList<OrdinaryCodeImportMessage>});
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeImageChunkKind {
    #[serde(rename = "imageChunk")]
    ImageChunk,
}
dto!(OrdinaryCodeImageChunk {kind:OrdinaryCodeImageChunkKind,image_id:String,hash:String,mime:String,offset:u64,total_bytes:u64,base64:String,next_cursor:Option<String>});
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OrdinaryCodeContentChunkKind {
    #[serde(rename = "contentChunk")]
    ContentChunk,
}
dto!(OrdinaryCodeContentChunk {kind:OrdinaryCodeContentChunkKind,body_ref:String,encoding:ContentEncoding,hash:String,offset:u64,total_characters:u64,text:String,next_cursor:Option<String>});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrdinaryCodeTextChunk {
    Content(OrdinaryCodeContentChunk),
    History(crate::protocol::TextChunk),
}
dto!(OrdinaryCodeLocation {path:String,line:u64,column:u64,end_line:Option<u64>,end_column:Option<u64>});
dto!(OrdinaryCodeHover {path:String,line:u64,column:u64,end_line:Option<u64>,end_column:Option<u64>,display:OrdinaryCodeText,documentation:OrdinaryCodeText});
dto!(OrdinaryCodeSemanticSkipped {
    symlinks: u64,
    directories: u64
});
dto!(OrdinaryCodeSemanticScope {files:u64,bytes:u64,entries:u64,config:String,standard_library:bool,excluded_directories:OrdinaryCodeList<String>,skipped:OrdinaryCodeSemanticSkipped});
dto!(OrdinaryCodeSemantic {operation:String,path:String,line:u64,column:u64,status:Option<String>,reason:Option<String>,revision:Option<String>,truncated:bool,text:Option<OrdinaryCodeText>,snapshot:String,engine:String,elapsed_ms:u64,items:OrdinaryCodeList<OrdinaryCodeLocation>,hover:Option<OrdinaryCodeHover>,scope:OrdinaryCodeSemanticScope});
dto!(OrdinaryCodeChildSession {session_id:String,kind:Option<String>,status:Option<String>,model_id:Option<String>,provider_id:Option<String>});
dto!(OrdinaryCodeChildHistoryItem {item_id:String,kind:String,status:Option<String>,tool:Option<String>,text:OrdinaryCodeText,shortened:Option<bool>,recorded_at:Option<String>});
dto!(OrdinaryCodeChildHistory {mode:String,available:bool,shortened:Option<bool>,reason:Option<String>,total_items:Option<u64>,omitted_items:Option<u64>,items:OrdinaryCodeList<OrdinaryCodeChildHistoryItem>});
dto!(OrdinaryCodeTokens {prompt_tokens:Option<u64>,output_tokens:Option<u64>,total_tokens:Option<u64>});
dto!(OrdinaryCodeChildWorktree {base_commit:Option<String>,head_commit:Option<String>,ownership:Option<String>,cleanup_policy:Option<String>,cleanup_state:Option<String>,parent_dirty_excluded:Option<bool>});
dto!(OrdinaryCodeChildData {
    session: OrdinaryCodeChildSession,
    history: OrdinaryCodeChildHistory,
    tokens: OrdinaryCodeTokens,
    worktree: OrdinaryCodeChildWorktree
});
dto!(OrdinaryCodeChildInspection {session_id:String,item_id:String,revision:u64,child_session_id:String,status:String,read_at:Option<String>,data:OrdinaryCodeChildData});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrdinaryCodeOutcome {
    Applied,
    Rejected,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrdinaryCodeErrorCode {
    Invalid,
    Stale,
    Conflict,
    Unavailable,
    Denied,
    Unknown,
    Capacity,
}
dto!(OrdinaryCodeError {
    code: OrdinaryCodeErrorCode,
    message: String
});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MutationReceipt<T> {
    pub operation_id: String,
    pub method: OrdinaryCodeMethod,
    pub target: Option<Target>,
    pub outcome: OrdinaryCodeOutcome,
    pub state_revision: Revision,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<OrdinaryCodeData<T>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<OrdinaryCodeError>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum UnavailableEvidence {}
dto!(OrdinaryCodeRecentCapsuleCompaction {
    item_id: String,
    revision: u64
});
dto!(OrdinaryCodeRecentCapsuleSourcesItem {
    id: String,
    hash: String
});
dto!(OrdinaryCodeRecentCapsule {version:u64,project_id:String,task_id:String,session_id:String,compaction:OrdinaryCodeRecentCapsuleCompaction,count:u64,section:OrdinaryCodeText,sources:OrdinaryCodeList<OrdinaryCodeRecentCapsuleSourcesItem>,source_digest:String,digest:String});
dto!(OrdinaryCodeModel {id:String,label:Option<String>,description:Option<OrdinaryCodeText>,efforts:Option<OrdinaryCodeList<String>>,default_effort:Option<String>,is_default:Option<bool>,context_limit:Option<u64>});
dto!(OrdinaryCodeModelCatalog {source:Option<String>,models:OrdinaryCodeList<OrdinaryCodeModel>,status:Option<String>,reason:Option<String>,updated_at:Option<String>});
dto!(OrdinaryCodeProjectCreateEvidence { project_id: String });
dto!(OrdinaryCodeTaskSelectEvidence {
    project_id: String,
    task_id: String
});
dto!(OrdinaryCodeTaskRenameEvidence {
    task_id: String,
    title: String
});
dto!(OrdinaryCodeTaskFlagsEvidence {
    task_id: String,
    pinned: bool,
    archived: bool
});
dto!(OrdinaryCodeTaskDeleteEvidence {
    task_id: String,
    deleted: bool
});
dto!(OrdinaryCodeSidebarMoveEvidence {
    id: String,
    kind: String,
    section: OrdinaryCodeText,
    project_id: Option<String>
});
dto!(OrdinaryCodeInstructionsSetEvidence {
    project_id: String,
    text: OrdinaryCodeText
});
dto!(OrdinaryCodeMemoriesSetEvidence {
    text: OrdinaryCodeText
});
dto!(OrdinaryCodeLessonProposeEvidence {
    project_id: String,
    lesson_id: String,
    status: String
});
dto!(OrdinaryCodeWorktreeCreateEvidence {
    project_id: String,
    worktree_id: String,
    branch: String,
    status: String
});
dto!(OrdinaryCodeWorktreeOpenEvidence {
    project_id: String,
    worktree_id: String,
    branch: String
});
dto!(OrdinaryCodeWorktreeSetupEvidence {
    task_id: String,
    check_id: String,
    revision: String,
    status: String
});
dto!(OrdinaryCodeContextRecentPrepareEvidence {
    task_id: String,
    prepared: OrdinaryCodeRecentCapsule
});
dto!(OrdinaryCodeContextRecentStageEvidence {
    task_id: String,
    digest: String
});
dto!(OrdinaryCodeContextRecentRemoveEvidence {task_id:String,staged_digest:Option<String>});
dto!(OrdinaryCodeContextRecentPreferenceEvidence {
    task_id: String,
    enabled: bool
});
dto!(OrdinaryCodeDraftSaveEvidence {owner:Target,draft:Option<OrdinaryCodeDraft>});
dto!(OrdinaryCodeImportDiscardEvidence {
    token: String,
    discarded: bool
});
dto!(OrdinaryCodeImportRemoveEvidence {
    id: String,
    removed: bool
});
dto!(OrdinaryCodePlanUpdateEvidence {task_id:String,plan:OrdinaryCodeText,criteria:OrdinaryCodeList<String>,approved:bool});
dto!(OrdinaryCodePlanApproveEvidence {
    task_id: String,
    revision: String,
    approved: bool
});
dto!(OrdinaryCodeReviewMarkEvidence {
    task_id: String,
    run_id: String,
    revision: String,
    path: String,
    reviewed: bool
});
dto!(OrdinaryCodeReviewAcceptEvidence {
    task_id: String,
    revision: String,
    checkpoint_id: String
});
dto!(OrdinaryCodeCheckpointRestoreEvidence {task_id:String,checkpoint_id:String,revision:String,paths:OrdinaryCodeList<String>});
dto!(OrdinaryCodeActionsSaveEvidence {
    action_id: String,
    revision: String
});
dto!(OrdinaryCodeActionsRunEvidence {
    task_id: String,
    check_id: String,
    action_id: String,
    definition_revision: String,
    status: String
});
dto!(OrdinaryCodeValidationSaveEvidence {project_id:String,scripts:OrdinaryCodeList<String>});
dto!(OrdinaryCodeCheckCancelEvidence {
    task_id: String,
    check_id: String,
    status: String
});
dto!(OrdinaryCodePreviewStartEvidence {
    task_id: String,
    script: String,
    status: String
});
dto!(OrdinaryCodePreviewStopEvidence {
    task_id: String,
    stopped: bool
});
dto!(OrdinaryCodePreviewInspectEvidence {
    task_id: String,
    revision: String,
    inspected: bool
});
dto!(OrdinaryCodeRuntimeConnectEvidence {
    task_id: Option<String>,
    session_id: String,
    transport: String,
    full_access: bool
});
dto!(OrdinaryCodeRuntimeDisconnectEvidence {
    task_id: Option<String>,
    disconnected: bool,
    cleanup: String
});
dto!(OrdinaryCodeRuntimeAccessEvidence {
    task_id: String,
    full_access: bool,
    session_id: String
});
dto!(OrdinaryCodeRuntimeOptionsEvidence {
    task_id: String,
    run_options: OrdinaryCodeRunOptions
});
dto!(OrdinaryCodeRuntimeModelsEvidence {
    catalog: OrdinaryCodeModelCatalog
});
dto!(OrdinaryCodeMessageSendEvidence {
    task_id: String,
    receipt_id: Option<String>,
    run_id: Option<String>,
    message_id: Option<String>,
    acceptance: String
});
dto!(OrdinaryCodeRuntimeInputEvidence {
    task_id: String,
    command_id: String,
    session_id: String,
    user_input_id: String,
    turn_id: String,
    operation: String,
    status: String
});
dto!(OrdinaryCodeQueueAddEvidence {
    task_id: String,
    queued_id: String,
    revision: u64
});
dto!(OrdinaryCodeQueueMoveEvidence {
    task_id: String,
    queued_id: String,
    before_id: Option<String>
});
dto!(OrdinaryCodeQueueBeginEditEvidence {
    task_id: String,
    paused: bool,
    queued_id: String
});
dto!(OrdinaryCodeQueueSendEvidence {
    task_id: String,
    queued_id: String,
    receipt_id: String,
    run_id: Option<String>,
    acceptance: String
});
dto!(OrdinaryCodeQueueSteerEvidence {
    task_id: String,
    command_id: String,
    turn_id: String,
    status: String,
    queued_id: String
});
dto!(OrdinaryCodeQueueRemoveEvidence {
    task_id: String,
    queued_id: String,
    removed: bool
});
dto!(OrdinaryCodeQueuePauseEvidence {
    task_id: String,
    paused: bool
});
dto!(OrdinaryCodeQueueResumeEvidence {task_id:String,queued_id:String,receipt_id:String,run_id:Option<String>,acceptance:String});
dto!(OrdinaryCodeMessageSteerEvidence {
    task_id: String,
    command_id: String,
    turn_id: String,
    status: String
});
dto!(OrdinaryCodeChatForkEvidence {
    project_id: String,
    task_id: String,
    source_task_id: String,
    relation: String
});
dto!(OrdinaryCodeWorkflowSaveEvidence {
    workflow_id: String
});
dto!(OrdinaryCodeWorkflowDeleteEvidence {
    workflow_id: String,
    deleted: bool
});
dto!(OrdinaryCodeWorkflowQueueEvidence {task_id:String,workflow_id:String,request_id:String,digest:String,queued_ids:OrdinaryCodeList<String>});
dto!(OrdinaryCodeContextHandoffEvidence {
    source_task_id: String,
    target_task_id: String,
    request_id: String,
    digest: String,
    queued_id: String
});
dto!(OrdinaryCodeGoalSetEvidence {
    task_id: String,
    objective: String,
    status: String
});
dto!(OrdinaryCodeGoalContinueEvidence {
    task_id: String,
    driver_id: String,
    armed: bool,
    max_rounds: u64,
    deadline: u64
});
dto!(OrdinaryCodeGoalPauseEvidence {
    task_id: String,
    armed: bool
});
dto!(OrdinaryCodeReviewerCreateEvidence {
    task_id: String,
    parent_task_id: String,
    source_revision: String,
    receipt_id: String,
    acceptance: String
});
dto!(OrdinaryCodeReviewerIntegrateEvidence {task_id:String,reviewer_task_id:String,source_revision:String,draft:Option<OrdinaryCodeDraft>});
dto!(OrdinaryCodeReviewerCancelEvidence {task_id:String,reviewer_task_ids:OrdinaryCodeList<String>,stopped:bool});
dto!(OrdinaryCodeChildSendEvidence {
    task_id: String,
    command_id: String,
    session_id: String,
    item_id: String,
    revision: u64,
    action: String,
    status: String
});
dto!(OrdinaryCodeChildRetryEvidence {
    task_id: String,
    command_id: String,
    session_id: String,
    item_id: String,
    revision: u64,
    action: String,
    status: String,
    child_id: String,
    attempt: u64
});
dto!(OrdinaryCodeSessionCompactEvidence {
    task_id: String,
    session_id: String,
    turn_id: String,
    command_id: String,
    admission: String,
    status: String
});
dto!(OrdinaryCodeSessionRecoverEvidence {task_id:String,choice:String,session_id:Option<String>});
dto!(OrdinaryCodeWorkStopEvidence {
    task_id: String,
    id: String,
    control_id: String,
    stopped: bool
});
dto!(OrdinaryCodeActivityMarkEvidence {ids:OrdinaryCodeList<String>,read:bool});
dto!(OrdinaryCodeRefreshEvidence {
    task_id: Option<String>,
    revision: Option<String>,
    project_id: Option<String>
});
dto!(OrdinaryCodeErrorClearEvidence { cleared: bool });
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum OrdinaryCodeResult {
    Hello(OrdinaryCodeData<OrdinaryCodeHello>),
    HistoryRead(OrdinaryCodeData<crate::protocol::HistoryPage>),
    MessageTextRead(OrdinaryCodeData<OrdinaryCodeTextChunk>),
    StateAck(OrdinaryCodeData<crate::protocol::AckReceipt>),
    Shutdown(OrdinaryCodeData<crate::protocol::ShutdownReceipt>),
    CodeSnapshot(OrdinaryCodeData<OrdinaryCodeSnapshot>),
    CodeProjectsPage(OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeProject>>),
    CodeTasksPage(OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeTask>>),
    CodeTaskRead(OrdinaryCodeData<OrdinaryCodeSectionPage>),
    CodeProjectCreate(MutationReceipt<OrdinaryCodeProjectCreateEvidence>),
    CodeProjectOpen(MutationReceipt<OrdinaryCodeProjectCreateEvidence>),
    CodeProjectSelect(MutationReceipt<OrdinaryCodeProjectCreateEvidence>),
    CodeTaskSelect(MutationReceipt<OrdinaryCodeTaskSelectEvidence>),
    CodeTaskCreate(MutationReceipt<OrdinaryCodeTaskSelectEvidence>),
    CodeTaskRename(MutationReceipt<OrdinaryCodeTaskRenameEvidence>),
    CodeTaskFlags(MutationReceipt<OrdinaryCodeTaskFlagsEvidence>),
    CodeTaskDelete(MutationReceipt<OrdinaryCodeTaskDeleteEvidence>),
    CodeSidebarMove(MutationReceipt<OrdinaryCodeSidebarMoveEvidence>),
    CodeInstructionsSet(MutationReceipt<OrdinaryCodeInstructionsSetEvidence>),
    CodeMemoriesSet(MutationReceipt<OrdinaryCodeMemoriesSetEvidence>),
    CodeLessonPropose(MutationReceipt<OrdinaryCodeLessonProposeEvidence>),
    CodeLessonDecide(MutationReceipt<OrdinaryCodeLessonProposeEvidence>),
    CodeWorktreesRead(OrdinaryCodeData<OrdinaryCodeWorktrees>),
    CodeWorktreeCreate(MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>),
    CodeWorktreeOpen(MutationReceipt<OrdinaryCodeWorktreeOpenEvidence>),
    CodeWorktreeRecover(MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>),
    CodeWorktreeArchive(MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>),
    CodeWorktreeRestore(MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>),
    CodeWorktreeSetup(MutationReceipt<OrdinaryCodeWorktreeSetupEvidence>),
    CodeHistoryFind(OrdinaryCodeData<OrdinaryCodeHistoryFind>),
    CodeChatsSearch(OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeChatSearchRow>>),
    CodeContextInspect(OrdinaryCodeData<OrdinaryCodeContext>),
    CodeContextRecentPrepare(MutationReceipt<OrdinaryCodeContextRecentPrepareEvidence>),
    CodeContextRecentStage(MutationReceipt<OrdinaryCodeContextRecentStageEvidence>),
    CodeContextRecentRemove(MutationReceipt<OrdinaryCodeContextRecentRemoveEvidence>),
    CodeContextRecentPreference(MutationReceipt<OrdinaryCodeContextRecentPreferenceEvidence>),
    CodeDraftSave(MutationReceipt<OrdinaryCodeDraftSaveEvidence>),
    CodeDraftTransfer(MutationReceipt<OrdinaryCodeShelf>),
    CodePromptsRead(OrdinaryCodeData<OrdinaryCodeShelf>),
    CodePromptsPark(MutationReceipt<OrdinaryCodeShelf>),
    CodePromptsRestore(MutationReceipt<OrdinaryCodeShelf>),
    CodePromptsRemove(MutationReceipt<OrdinaryCodeShelf>),
    CodeImageImport(MutationReceipt<OrdinaryCodeImage>),
    CodeImageRead(OrdinaryCodeData<OrdinaryCodeImageChunk>),
    CodeImportPrepare(MutationReceipt<OrdinaryCodeImportPreview>),
    CodeImportRead(OrdinaryCodeData<OrdinaryCodeImportRead>),
    CodeImportSearch(OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeImportConversation>>),
    CodeImportConfirm(MutationReceipt<OrdinaryCodeImportConfirmation>),
    CodeImportDiscard(MutationReceipt<OrdinaryCodeImportDiscardEvidence>),
    CodeImportRemove(MutationReceipt<OrdinaryCodeImportRemoveEvidence>),
    CodeReviewDiff(OrdinaryCodeData<OrdinaryCodeSourceFile>),
    CodeReviewFile(OrdinaryCodeData<OrdinaryCodeFileReview>),
    CodeReviewFilePage(OrdinaryCodeData<OrdinaryCodeFilePage>),
    CodeReviewCheckpoint(OrdinaryCodeData<OrdinaryCodeCheckpoint>),
    CodeReviewRun(OrdinaryCodeData<OrdinaryCodeRunReview>),
    CodeReviewFeedback(OrdinaryCodeData<OrdinaryCodeFeedback>),
    CodeOutputRead(OrdinaryCodeData<OrdinaryCodeOutput>),
    CodeSourceNavigate(OrdinaryCodeData<OrdinaryCodeSemantic>),
    CodePlanUpdate(MutationReceipt<OrdinaryCodePlanUpdateEvidence>),
    CodePlanApprove(MutationReceipt<OrdinaryCodePlanApproveEvidence>),
    CodeReviewMark(MutationReceipt<OrdinaryCodeReviewMarkEvidence>),
    CodeReviewAccept(MutationReceipt<OrdinaryCodeReviewAcceptEvidence>),
    CodeCheckpointRestore(MutationReceipt<OrdinaryCodeCheckpointRestoreEvidence>),
    CodeActionsRead(OrdinaryCodeData<OrdinaryCodeActions>),
    CodeActionsSave(MutationReceipt<OrdinaryCodeActionsSaveEvidence>),
    CodeActionsRun(MutationReceipt<OrdinaryCodeActionsRunEvidence>),
    CodeValidationSave(MutationReceipt<OrdinaryCodeValidationSaveEvidence>),
    CodeValidationRun(MutationReceipt<OrdinaryCodeWorktreeSetupEvidence>),
    CodeCheckRun(MutationReceipt<OrdinaryCodeWorktreeSetupEvidence>),
    CodeCheckCancel(MutationReceipt<OrdinaryCodeCheckCancelEvidence>),
    CodePreviewStart(MutationReceipt<OrdinaryCodePreviewStartEvidence>),
    CodePreviewStop(MutationReceipt<OrdinaryCodePreviewStopEvidence>),
    CodePreviewInspect(MutationReceipt<OrdinaryCodePreviewInspectEvidence>),
    CodeRuntimeConnect(MutationReceipt<OrdinaryCodeRuntimeConnectEvidence>),
    CodeRuntimeDisconnect(MutationReceipt<OrdinaryCodeRuntimeDisconnectEvidence>),
    CodeRuntimeAccess(MutationReceipt<OrdinaryCodeRuntimeAccessEvidence>),
    CodeRuntimeOptions(MutationReceipt<OrdinaryCodeRuntimeOptionsEvidence>),
    CodeRuntimeModels(MutationReceipt<OrdinaryCodeRuntimeModelsEvidence>),
    CodeMessageSend(MutationReceipt<OrdinaryCodeMessageSendEvidence>),
    CodeRuntimeApproval(MutationReceipt<UnavailableEvidence>),
    CodeRuntimeInput(MutationReceipt<OrdinaryCodeRuntimeInputEvidence>),
    CodeQueueAdd(MutationReceipt<OrdinaryCodeQueueAddEvidence>),
    CodeQueueMove(MutationReceipt<OrdinaryCodeQueueMoveEvidence>),
    CodeQueueBeginEdit(MutationReceipt<OrdinaryCodeQueueBeginEditEvidence>),
    CodeQueueEdit(MutationReceipt<OrdinaryCodeQueueAddEvidence>),
    CodeQueueSend(MutationReceipt<OrdinaryCodeQueueSendEvidence>),
    CodeQueueSteer(MutationReceipt<OrdinaryCodeQueueSteerEvidence>),
    CodeQueueRemove(MutationReceipt<OrdinaryCodeQueueRemoveEvidence>),
    CodeQueuePause(MutationReceipt<OrdinaryCodeQueuePauseEvidence>),
    CodeQueueResume(MutationReceipt<OrdinaryCodeQueueResumeEvidence>),
    CodeQueueEnabled(MutationReceipt<OrdinaryCodeContextRecentPreferenceEvidence>),
    CodeMessageSteer(MutationReceipt<OrdinaryCodeMessageSteerEvidence>),
    CodeChatFork(MutationReceipt<OrdinaryCodeChatForkEvidence>),
    CodeChatSide(MutationReceipt<OrdinaryCodeChatForkEvidence>),
    CodeQueueSide(MutationReceipt<OrdinaryCodeChatForkEvidence>),
    CodeWorkflowSave(MutationReceipt<OrdinaryCodeWorkflowSaveEvidence>),
    CodeWorkflowDelete(MutationReceipt<OrdinaryCodeWorkflowDeleteEvidence>),
    CodeWorkflowQueue(MutationReceipt<OrdinaryCodeWorkflowQueueEvidence>),
    CodeContextHandoff(MutationReceipt<OrdinaryCodeContextHandoffEvidence>),
    CodeGoalSet(MutationReceipt<OrdinaryCodeGoalSetEvidence>),
    CodeGoalContinue(MutationReceipt<OrdinaryCodeGoalContinueEvidence>),
    CodeGoalPause(MutationReceipt<OrdinaryCodeGoalPauseEvidence>),
    CodeReviewerCreate(MutationReceipt<OrdinaryCodeReviewerCreateEvidence>),
    CodeReviewerIntegrate(MutationReceipt<OrdinaryCodeReviewerIntegrateEvidence>),
    CodeReviewerCancel(MutationReceipt<OrdinaryCodeReviewerCancelEvidence>),
    CodeChildInspect(MutationReceipt<OrdinaryCodeChildInspection>),
    CodeChildSend(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildFollowup(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildInterrupt(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildStop(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildResume(MutationReceipt<UnavailableEvidence>),
    CodeChildReopen(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildClose(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildReadResult(MutationReceipt<OrdinaryCodeChildSendEvidence>),
    CodeChildRetry(MutationReceipt<OrdinaryCodeChildRetryEvidence>),
    CodeChildSkip(MutationReceipt<OrdinaryCodeChildRetryEvidence>),
    CodeSessionCompact(MutationReceipt<OrdinaryCodeSessionCompactEvidence>),
    CodeSessionRecover(MutationReceipt<OrdinaryCodeSessionRecoverEvidence>),
    CodeWorkStop(MutationReceipt<OrdinaryCodeWorkStopEvidence>),
    CodeMcpRead(OrdinaryCodeData<OrdinaryCodeMcp>),
    CodeDiscoveryInspect(OrdinaryCodeData<OrdinaryCodeDiscovery>),
    CodeActivityRead(OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeActivity>>),
    CodeActivityMark(MutationReceipt<OrdinaryCodeActivityMarkEvidence>),
    CodeRefresh(MutationReceipt<OrdinaryCodeRefreshEvidence>),
    CodeErrorClear(MutationReceipt<OrdinaryCodeErrorClearEvidence>),
}
impl OrdinaryCodeResult {
    pub fn method(&self) -> OrdinaryCodeMethod {
        match self {
            Self::Hello(_) => OrdinaryCodeMethod::Hello,
            Self::HistoryRead(_) => OrdinaryCodeMethod::HistoryRead,
            Self::MessageTextRead(_) => OrdinaryCodeMethod::MessageTextRead,
            Self::StateAck(_) => OrdinaryCodeMethod::StateAck,
            Self::Shutdown(_) => OrdinaryCodeMethod::Shutdown,
            Self::CodeSnapshot(_) => OrdinaryCodeMethod::CodeSnapshot,
            Self::CodeProjectsPage(_) => OrdinaryCodeMethod::CodeProjectsPage,
            Self::CodeTasksPage(_) => OrdinaryCodeMethod::CodeTasksPage,
            Self::CodeTaskRead(_) => OrdinaryCodeMethod::CodeTaskRead,
            Self::CodeProjectCreate(_) => OrdinaryCodeMethod::CodeProjectCreate,
            Self::CodeProjectOpen(_) => OrdinaryCodeMethod::CodeProjectOpen,
            Self::CodeProjectSelect(_) => OrdinaryCodeMethod::CodeProjectSelect,
            Self::CodeTaskSelect(_) => OrdinaryCodeMethod::CodeTaskSelect,
            Self::CodeTaskCreate(_) => OrdinaryCodeMethod::CodeTaskCreate,
            Self::CodeTaskRename(_) => OrdinaryCodeMethod::CodeTaskRename,
            Self::CodeTaskFlags(_) => OrdinaryCodeMethod::CodeTaskFlags,
            Self::CodeTaskDelete(_) => OrdinaryCodeMethod::CodeTaskDelete,
            Self::CodeSidebarMove(_) => OrdinaryCodeMethod::CodeSidebarMove,
            Self::CodeInstructionsSet(_) => OrdinaryCodeMethod::CodeInstructionsSet,
            Self::CodeMemoriesSet(_) => OrdinaryCodeMethod::CodeMemoriesSet,
            Self::CodeLessonPropose(_) => OrdinaryCodeMethod::CodeLessonPropose,
            Self::CodeLessonDecide(_) => OrdinaryCodeMethod::CodeLessonDecide,
            Self::CodeWorktreesRead(_) => OrdinaryCodeMethod::CodeWorktreesRead,
            Self::CodeWorktreeCreate(_) => OrdinaryCodeMethod::CodeWorktreeCreate,
            Self::CodeWorktreeOpen(_) => OrdinaryCodeMethod::CodeWorktreeOpen,
            Self::CodeWorktreeRecover(_) => OrdinaryCodeMethod::CodeWorktreeRecover,
            Self::CodeWorktreeArchive(_) => OrdinaryCodeMethod::CodeWorktreeArchive,
            Self::CodeWorktreeRestore(_) => OrdinaryCodeMethod::CodeWorktreeRestore,
            Self::CodeWorktreeSetup(_) => OrdinaryCodeMethod::CodeWorktreeSetup,
            Self::CodeHistoryFind(_) => OrdinaryCodeMethod::CodeHistoryFind,
            Self::CodeChatsSearch(_) => OrdinaryCodeMethod::CodeChatsSearch,
            Self::CodeContextInspect(_) => OrdinaryCodeMethod::CodeContextInspect,
            Self::CodeContextRecentPrepare(_) => OrdinaryCodeMethod::CodeContextRecentPrepare,
            Self::CodeContextRecentStage(_) => OrdinaryCodeMethod::CodeContextRecentStage,
            Self::CodeContextRecentRemove(_) => OrdinaryCodeMethod::CodeContextRecentRemove,
            Self::CodeContextRecentPreference(_) => OrdinaryCodeMethod::CodeContextRecentPreference,
            Self::CodeDraftSave(_) => OrdinaryCodeMethod::CodeDraftSave,
            Self::CodeDraftTransfer(_) => OrdinaryCodeMethod::CodeDraftTransfer,
            Self::CodePromptsRead(_) => OrdinaryCodeMethod::CodePromptsRead,
            Self::CodePromptsPark(_) => OrdinaryCodeMethod::CodePromptsPark,
            Self::CodePromptsRestore(_) => OrdinaryCodeMethod::CodePromptsRestore,
            Self::CodePromptsRemove(_) => OrdinaryCodeMethod::CodePromptsRemove,
            Self::CodeImageImport(_) => OrdinaryCodeMethod::CodeImageImport,
            Self::CodeImageRead(_) => OrdinaryCodeMethod::CodeImageRead,
            Self::CodeImportPrepare(_) => OrdinaryCodeMethod::CodeImportPrepare,
            Self::CodeImportRead(_) => OrdinaryCodeMethod::CodeImportRead,
            Self::CodeImportSearch(_) => OrdinaryCodeMethod::CodeImportSearch,
            Self::CodeImportConfirm(_) => OrdinaryCodeMethod::CodeImportConfirm,
            Self::CodeImportDiscard(_) => OrdinaryCodeMethod::CodeImportDiscard,
            Self::CodeImportRemove(_) => OrdinaryCodeMethod::CodeImportRemove,
            Self::CodeReviewDiff(_) => OrdinaryCodeMethod::CodeReviewDiff,
            Self::CodeReviewFile(_) => OrdinaryCodeMethod::CodeReviewFile,
            Self::CodeReviewFilePage(_) => OrdinaryCodeMethod::CodeReviewFilePage,
            Self::CodeReviewCheckpoint(_) => OrdinaryCodeMethod::CodeReviewCheckpoint,
            Self::CodeReviewRun(_) => OrdinaryCodeMethod::CodeReviewRun,
            Self::CodeReviewFeedback(_) => OrdinaryCodeMethod::CodeReviewFeedback,
            Self::CodeOutputRead(_) => OrdinaryCodeMethod::CodeOutputRead,
            Self::CodeSourceNavigate(_) => OrdinaryCodeMethod::CodeSourceNavigate,
            Self::CodePlanUpdate(_) => OrdinaryCodeMethod::CodePlanUpdate,
            Self::CodePlanApprove(_) => OrdinaryCodeMethod::CodePlanApprove,
            Self::CodeReviewMark(_) => OrdinaryCodeMethod::CodeReviewMark,
            Self::CodeReviewAccept(_) => OrdinaryCodeMethod::CodeReviewAccept,
            Self::CodeCheckpointRestore(_) => OrdinaryCodeMethod::CodeCheckpointRestore,
            Self::CodeActionsRead(_) => OrdinaryCodeMethod::CodeActionsRead,
            Self::CodeActionsSave(_) => OrdinaryCodeMethod::CodeActionsSave,
            Self::CodeActionsRun(_) => OrdinaryCodeMethod::CodeActionsRun,
            Self::CodeValidationSave(_) => OrdinaryCodeMethod::CodeValidationSave,
            Self::CodeValidationRun(_) => OrdinaryCodeMethod::CodeValidationRun,
            Self::CodeCheckRun(_) => OrdinaryCodeMethod::CodeCheckRun,
            Self::CodeCheckCancel(_) => OrdinaryCodeMethod::CodeCheckCancel,
            Self::CodePreviewStart(_) => OrdinaryCodeMethod::CodePreviewStart,
            Self::CodePreviewStop(_) => OrdinaryCodeMethod::CodePreviewStop,
            Self::CodePreviewInspect(_) => OrdinaryCodeMethod::CodePreviewInspect,
            Self::CodeRuntimeConnect(_) => OrdinaryCodeMethod::CodeRuntimeConnect,
            Self::CodeRuntimeDisconnect(_) => OrdinaryCodeMethod::CodeRuntimeDisconnect,
            Self::CodeRuntimeAccess(_) => OrdinaryCodeMethod::CodeRuntimeAccess,
            Self::CodeRuntimeOptions(_) => OrdinaryCodeMethod::CodeRuntimeOptions,
            Self::CodeRuntimeModels(_) => OrdinaryCodeMethod::CodeRuntimeModels,
            Self::CodeMessageSend(_) => OrdinaryCodeMethod::CodeMessageSend,
            Self::CodeRuntimeApproval(_) => OrdinaryCodeMethod::CodeRuntimeApproval,
            Self::CodeRuntimeInput(_) => OrdinaryCodeMethod::CodeRuntimeInput,
            Self::CodeQueueAdd(_) => OrdinaryCodeMethod::CodeQueueAdd,
            Self::CodeQueueMove(_) => OrdinaryCodeMethod::CodeQueueMove,
            Self::CodeQueueBeginEdit(_) => OrdinaryCodeMethod::CodeQueueBeginEdit,
            Self::CodeQueueEdit(_) => OrdinaryCodeMethod::CodeQueueEdit,
            Self::CodeQueueSend(_) => OrdinaryCodeMethod::CodeQueueSend,
            Self::CodeQueueSteer(_) => OrdinaryCodeMethod::CodeQueueSteer,
            Self::CodeQueueRemove(_) => OrdinaryCodeMethod::CodeQueueRemove,
            Self::CodeQueuePause(_) => OrdinaryCodeMethod::CodeQueuePause,
            Self::CodeQueueResume(_) => OrdinaryCodeMethod::CodeQueueResume,
            Self::CodeQueueEnabled(_) => OrdinaryCodeMethod::CodeQueueEnabled,
            Self::CodeMessageSteer(_) => OrdinaryCodeMethod::CodeMessageSteer,
            Self::CodeChatFork(_) => OrdinaryCodeMethod::CodeChatFork,
            Self::CodeChatSide(_) => OrdinaryCodeMethod::CodeChatSide,
            Self::CodeQueueSide(_) => OrdinaryCodeMethod::CodeQueueSide,
            Self::CodeWorkflowSave(_) => OrdinaryCodeMethod::CodeWorkflowSave,
            Self::CodeWorkflowDelete(_) => OrdinaryCodeMethod::CodeWorkflowDelete,
            Self::CodeWorkflowQueue(_) => OrdinaryCodeMethod::CodeWorkflowQueue,
            Self::CodeContextHandoff(_) => OrdinaryCodeMethod::CodeContextHandoff,
            Self::CodeGoalSet(_) => OrdinaryCodeMethod::CodeGoalSet,
            Self::CodeGoalContinue(_) => OrdinaryCodeMethod::CodeGoalContinue,
            Self::CodeGoalPause(_) => OrdinaryCodeMethod::CodeGoalPause,
            Self::CodeReviewerCreate(_) => OrdinaryCodeMethod::CodeReviewerCreate,
            Self::CodeReviewerIntegrate(_) => OrdinaryCodeMethod::CodeReviewerIntegrate,
            Self::CodeReviewerCancel(_) => OrdinaryCodeMethod::CodeReviewerCancel,
            Self::CodeChildInspect(_) => OrdinaryCodeMethod::CodeChildInspect,
            Self::CodeChildSend(_) => OrdinaryCodeMethod::CodeChildSend,
            Self::CodeChildFollowup(_) => OrdinaryCodeMethod::CodeChildFollowup,
            Self::CodeChildInterrupt(_) => OrdinaryCodeMethod::CodeChildInterrupt,
            Self::CodeChildStop(_) => OrdinaryCodeMethod::CodeChildStop,
            Self::CodeChildResume(_) => OrdinaryCodeMethod::CodeChildResume,
            Self::CodeChildReopen(_) => OrdinaryCodeMethod::CodeChildReopen,
            Self::CodeChildClose(_) => OrdinaryCodeMethod::CodeChildClose,
            Self::CodeChildReadResult(_) => OrdinaryCodeMethod::CodeChildReadResult,
            Self::CodeChildRetry(_) => OrdinaryCodeMethod::CodeChildRetry,
            Self::CodeChildSkip(_) => OrdinaryCodeMethod::CodeChildSkip,
            Self::CodeSessionCompact(_) => OrdinaryCodeMethod::CodeSessionCompact,
            Self::CodeSessionRecover(_) => OrdinaryCodeMethod::CodeSessionRecover,
            Self::CodeWorkStop(_) => OrdinaryCodeMethod::CodeWorkStop,
            Self::CodeMcpRead(_) => OrdinaryCodeMethod::CodeMcpRead,
            Self::CodeDiscoveryInspect(_) => OrdinaryCodeMethod::CodeDiscoveryInspect,
            Self::CodeActivityRead(_) => OrdinaryCodeMethod::CodeActivityRead,
            Self::CodeActivityMark(_) => OrdinaryCodeMethod::CodeActivityMark,
            Self::CodeRefresh(_) => OrdinaryCodeMethod::CodeRefresh,
            Self::CodeErrorClear(_) => OrdinaryCodeMethod::CodeErrorClear,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrdinaryCodeResponse {
    pub protocol: u8,
    pub generation: String,
    pub kind: String,
    pub request_id: String,
    pub method: OrdinaryCodeMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<OrdinaryCodeResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<OrdinaryCodeError>,
}
impl<'de> Deserialize<'de> for OrdinaryCodeResponse {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
}
// Count actual UTF-8 bytes and JSON escapes without allocating a second copy
// of the whole message. Stop the serializer as soon as the budget is spent.
fn fits_wire_budget(value: &Value, limit: usize) -> bool {
    struct Budget(usize);
    impl std::io::Write for Budget {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.checked_sub(buf.len())
                .ok_or(std::io::ErrorKind::WriteZero)?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Budget(limit), value).is_ok()
}

#[cfg(test)]
#[test]
fn code_wire_budget_counts_encoded_bytes_and_escapes() {
    let value = serde_json::json!({"nested": ["\n", "Ω", "\u{0001}", 42]});
    let len = serde_json::to_vec(&value).unwrap().len();
    assert!(fits_wire_budget(&value, len));
    assert!(!fits_wire_budget(&value, len - 1));
    assert!(!fits_wire_budget(&Value::Null, 0));
}

// Enforce wire/content budgets before allocating method-specific DTO collections.
fn bounded_response_value(value: &Value, key: &str, depth: usize, text_chunk: bool) -> bool {
    if depth > 64 {
        return false;
    }
    match value {
        Value::String(text) => {
            let max = if key == "base64" {
                87384
            } else if text_chunk && key == "text" {
                32768
            } else {
                16384
            };
            ordinary_string_allowed(text, max)
        }
        Value::Array(rows) => {
            rows.len()
                <= if key == "methods" {
                    ORDINARY_CODE_METHODS.len()
                } else {
                    100
                }
                && rows
                    .iter()
                    .all(|row| bounded_response_value(row, "", depth + 1, text_chunk))
        }
        Value::Object(fields) => {
            if let Some(kind) = fields.get("kind").and_then(Value::as_str) {
                if kind == "contentRef" {
                    if !fields
                        .get("bodyRef")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.starts_with("code-content:") && s.len() <= 4096)
                        || !fields.get("hash").and_then(Value::as_str).is_some_and(|s| {
                            s.len() == 64
                                && s.bytes()
                                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                        })
                        || !fields
                            .get("bytes")
                            .and_then(Value::as_u64)
                            .is_some_and(|n| n <= 32 * 1024 * 1024)
                        || !fields
                            .get("characters")
                            .and_then(Value::as_u64)
                            .is_some_and(|n| n <= 32 * 1024 * 1024)
                    {
                        return false;
                    }
                } else if kind == "contentChunk" {
                    let offset = fields.get("offset").and_then(Value::as_u64);
                    let total = fields.get("totalCharacters").and_then(Value::as_u64);
                    let text = fields.get("text").and_then(Value::as_str);
                    if !matches!((offset,total,text),(Some(a),Some(b),Some(t)) if a<=b&&b<=32*1024*1024&&t.encode_utf16().count()<=8192&&a+t.encode_utf16().count() as u64<=b)
                    {
                        return false;
                    }
                } else if kind == "imageChunk" {
                    let offset = fields.get("offset").and_then(Value::as_u64);
                    let total = fields.get("totalBytes").and_then(Value::as_u64);
                    let encoded = fields.get("base64").and_then(Value::as_str);
                    if !matches!((offset,total,encoded),(Some(a),Some(b),Some(t)) if a<=b&&b<=8*1024*1024&&t.len()%4==0&&t.bytes().all(|c|c.is_ascii_alphanumeric()||b"+/=".contains(&c)))
                    {
                        return false;
                    }
                }
            }
            fields
                .iter()
                .all(|(key, row)| bounded_response_value(row, key, depth + 1, text_chunk))
        }
        _ => true,
    }
}
impl OrdinaryCodeResponse {
    pub fn from_value(value: Value) -> Result<Self, String> {
        let o = value.as_object().ok_or("Invalid response")?;
        if o.len() != 6
            || !o.keys().all(|k| {
                [
                    "protocol",
                    "generation",
                    "kind",
                    "requestId",
                    "method",
                    "result",
                    "error",
                ]
                .contains(&k.as_str())
            })
            || o.get("protocol") != Some(&Value::from(2))
            || o.get("kind") != Some(&Value::from("response"))
            || o.contains_key("result") == o.contains_key("error")
            || !fits_wire_budget(&value, crate::protocol::MAX_FRAME_BYTES)
        {
            return Err("Invalid Code response envelope".into());
        }
        let generation = o
            .get("generation")
            .and_then(Value::as_str)
            .filter(|s| valid_identifier(s))
            .ok_or("Invalid generation")?
            .to_owned();
        let request_id = o
            .get("requestId")
            .and_then(Value::as_str)
            .filter(|s| valid_identifier(s))
            .ok_or("Invalid request ID")?
            .to_owned();
        let method: OrdinaryCodeMethod =
            serde_json::from_value(o.get("method").cloned().ok_or("Missing method")?)
                .map_err(|e| e.to_string())?;
        if let Some(reason) = ordinary_unavailable_reason(method) {
            if o.get("result").is_some()
                || o.get("error")
                    .and_then(|e| e.get("code"))
                    .and_then(Value::as_str)
                    != Some("unavailable")
                || o.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    != Some(reason)
            {
                return Err("Unavailable ordinary method has no admitted result".into());
            }
        }
        if let Some(error) = o.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .ok_or("Invalid ordinary error message")?;
            if !ordinary_string_allowed(message, 16384) {
                return Err("Invalid ordinary error message".into());
            }
        }
        let (result, error) = if let Some(error) = o.get("error") {
            (
                None,
                Some(serde_json::from_value(error.clone()).map_err(|e| e.to_string())?),
            )
        } else {
            let result = o.get("result").ok_or("Missing result")?;
            if !bounded_response_value(result, "", 0, method == OrdinaryCodeMethod::MessageTextRead)
            {
                return Err("Invalid bounded response content".into());
            }
            if !fits_wire_budget(result, 512 * 1024) {
                return Err("Response budget exceeded".into());
            }
            ordinary_result_facts(method, result, &generation)?;
            let result = match method {
                OrdinaryCodeMethod::Hello => OrdinaryCodeResult::Hello(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeHello>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::HistoryRead => OrdinaryCodeResult::HistoryRead(
                    serde_json::from_value::<OrdinaryCodeData<crate::protocol::HistoryPage>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::MessageTextRead => OrdinaryCodeResult::MessageTextRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeTextChunk>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::StateAck => OrdinaryCodeResult::StateAck(
                    serde_json::from_value::<OrdinaryCodeData<crate::protocol::AckReceipt>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::Shutdown => OrdinaryCodeResult::Shutdown(
                    serde_json::from_value::<OrdinaryCodeData<crate::protocol::ShutdownReceipt>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeSnapshot => OrdinaryCodeResult::CodeSnapshot(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeSnapshot>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeProjectsPage => {
                    OrdinaryCodeResult::CodeProjectsPage(
                        serde_json::from_value::<
                            OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeProject>>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeTasksPage => OrdinaryCodeResult::CodeTasksPage(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeTask>>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeTaskRead => OrdinaryCodeResult::CodeTaskRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeSectionPage>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeProjectCreate => OrdinaryCodeResult::CodeProjectCreate(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeProjectCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeProjectOpen => OrdinaryCodeResult::CodeProjectOpen(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeProjectCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeProjectSelect => OrdinaryCodeResult::CodeProjectSelect(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeProjectCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeTaskSelect => OrdinaryCodeResult::CodeTaskSelect(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeTaskSelectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeTaskCreate => OrdinaryCodeResult::CodeTaskCreate(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeTaskSelectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeTaskRename => OrdinaryCodeResult::CodeTaskRename(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeTaskRenameEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeTaskFlags => OrdinaryCodeResult::CodeTaskFlags(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeTaskFlagsEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeTaskDelete => OrdinaryCodeResult::CodeTaskDelete(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeTaskDeleteEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeSidebarMove => OrdinaryCodeResult::CodeSidebarMove(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeSidebarMoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeInstructionsSet => OrdinaryCodeResult::CodeInstructionsSet(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeInstructionsSetEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeMemoriesSet => OrdinaryCodeResult::CodeMemoriesSet(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeMemoriesSetEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeLessonPropose => OrdinaryCodeResult::CodeLessonPropose(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeLessonProposeEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeLessonDecide => OrdinaryCodeResult::CodeLessonDecide(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeLessonProposeEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreesRead => OrdinaryCodeResult::CodeWorktreesRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeWorktrees>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreeCreate => OrdinaryCodeResult::CodeWorktreeCreate(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreeOpen => OrdinaryCodeResult::CodeWorktreeOpen(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeOpenEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreeRecover => OrdinaryCodeResult::CodeWorktreeRecover(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreeArchive => OrdinaryCodeResult::CodeWorktreeArchive(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreeRestore => OrdinaryCodeResult::CodeWorktreeRestore(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorktreeSetup => OrdinaryCodeResult::CodeWorktreeSetup(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeSetupEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeHistoryFind => OrdinaryCodeResult::CodeHistoryFind(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeHistoryFind>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChatsSearch => OrdinaryCodeResult::CodeChatsSearch(
                    serde_json::from_value::<
                        OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeChatSearchRow>>,
                    >(result.clone())
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeContextInspect => OrdinaryCodeResult::CodeContextInspect(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeContext>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeContextRecentPrepare => {
                    OrdinaryCodeResult::CodeContextRecentPrepare(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeContextRecentPrepareEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeContextRecentStage => {
                    OrdinaryCodeResult::CodeContextRecentStage(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeContextRecentStageEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeContextRecentRemove => {
                    OrdinaryCodeResult::CodeContextRecentRemove(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeContextRecentRemoveEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeContextRecentPreference => {
                    OrdinaryCodeResult::CodeContextRecentPreference(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeContextRecentPreferenceEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeDraftSave => OrdinaryCodeResult::CodeDraftSave(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeDraftSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeDraftTransfer => OrdinaryCodeResult::CodeDraftTransfer(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePromptsRead => OrdinaryCodeResult::CodePromptsRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePromptsPark => OrdinaryCodeResult::CodePromptsPark(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePromptsRestore => OrdinaryCodeResult::CodePromptsRestore(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePromptsRemove => OrdinaryCodeResult::CodePromptsRemove(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImageImport => OrdinaryCodeResult::CodeImageImport(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeImage>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImageRead => OrdinaryCodeResult::CodeImageRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeImageChunk>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImportPrepare => OrdinaryCodeResult::CodeImportPrepare(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeImportPreview>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImportRead => OrdinaryCodeResult::CodeImportRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeImportRead>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImportSearch => OrdinaryCodeResult::CodeImportSearch(
                    serde_json::from_value::<
                        OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeImportConversation>>,
                    >(result.clone())
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImportConfirm => OrdinaryCodeResult::CodeImportConfirm(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeImportConfirmation>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImportDiscard => OrdinaryCodeResult::CodeImportDiscard(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeImportDiscardEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeImportRemove => OrdinaryCodeResult::CodeImportRemove(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeImportRemoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewDiff => OrdinaryCodeResult::CodeReviewDiff(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeSourceFile>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewFile => OrdinaryCodeResult::CodeReviewFile(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeFileReview>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewFilePage => OrdinaryCodeResult::CodeReviewFilePage(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeFilePage>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewCheckpoint => {
                    OrdinaryCodeResult::CodeReviewCheckpoint(
                        serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeCheckpoint>>(
                            result.clone(),
                        )
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeReviewRun => OrdinaryCodeResult::CodeReviewRun(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeRunReview>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewFeedback => OrdinaryCodeResult::CodeReviewFeedback(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeFeedback>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeOutputRead => OrdinaryCodeResult::CodeOutputRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeOutput>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeSourceNavigate => OrdinaryCodeResult::CodeSourceNavigate(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeSemantic>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePlanUpdate => OrdinaryCodeResult::CodePlanUpdate(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodePlanUpdateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePlanApprove => OrdinaryCodeResult::CodePlanApprove(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodePlanApproveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewMark => OrdinaryCodeResult::CodeReviewMark(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeReviewMarkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewAccept => OrdinaryCodeResult::CodeReviewAccept(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeReviewAcceptEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeCheckpointRestore => {
                    OrdinaryCodeResult::CodeCheckpointRestore(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeCheckpointRestoreEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeActionsRead => OrdinaryCodeResult::CodeActionsRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeActions>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeActionsSave => OrdinaryCodeResult::CodeActionsSave(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeActionsSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeActionsRun => OrdinaryCodeResult::CodeActionsRun(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeActionsRunEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeValidationSave => OrdinaryCodeResult::CodeValidationSave(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeValidationSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeValidationRun => OrdinaryCodeResult::CodeValidationRun(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeSetupEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeCheckRun => OrdinaryCodeResult::CodeCheckRun(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorktreeSetupEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeCheckCancel => OrdinaryCodeResult::CodeCheckCancel(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeCheckCancelEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePreviewStart => OrdinaryCodeResult::CodePreviewStart(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodePreviewStartEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePreviewStop => OrdinaryCodeResult::CodePreviewStop(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodePreviewStopEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodePreviewInspect => OrdinaryCodeResult::CodePreviewInspect(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodePreviewInspectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRuntimeConnect => OrdinaryCodeResult::CodeRuntimeConnect(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeConnectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRuntimeDisconnect => {
                    OrdinaryCodeResult::CodeRuntimeDisconnect(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeRuntimeDisconnectEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeRuntimeAccess => OrdinaryCodeResult::CodeRuntimeAccess(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeAccessEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRuntimeOptions => OrdinaryCodeResult::CodeRuntimeOptions(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeOptionsEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRuntimeModels => OrdinaryCodeResult::CodeRuntimeModels(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeModelsEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeMessageSend => OrdinaryCodeResult::CodeMessageSend(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeMessageSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRuntimeApproval => OrdinaryCodeResult::CodeRuntimeApproval(
                    serde_json::from_value::<MutationReceipt<UnavailableEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRuntimeInput => OrdinaryCodeResult::CodeRuntimeInput(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeInputEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueAdd => OrdinaryCodeResult::CodeQueueAdd(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueAddEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueMove => OrdinaryCodeResult::CodeQueueMove(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueMoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueBeginEdit => OrdinaryCodeResult::CodeQueueBeginEdit(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueBeginEditEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueEdit => OrdinaryCodeResult::CodeQueueEdit(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueAddEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueSend => OrdinaryCodeResult::CodeQueueSend(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueSteer => OrdinaryCodeResult::CodeQueueSteer(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueSteerEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueRemove => OrdinaryCodeResult::CodeQueueRemove(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueRemoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueuePause => OrdinaryCodeResult::CodeQueuePause(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueuePauseEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueResume => OrdinaryCodeResult::CodeQueueResume(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueResumeEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueEnabled => OrdinaryCodeResult::CodeQueueEnabled(
                    serde_json::from_value::<
                        MutationReceipt<OrdinaryCodeContextRecentPreferenceEvidence>,
                    >(result.clone())
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeMessageSteer => OrdinaryCodeResult::CodeMessageSteer(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeMessageSteerEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChatFork => OrdinaryCodeResult::CodeChatFork(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChatForkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChatSide => OrdinaryCodeResult::CodeChatSide(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChatForkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeQueueSide => OrdinaryCodeResult::CodeQueueSide(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChatForkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorkflowSave => OrdinaryCodeResult::CodeWorkflowSave(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorkflowSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorkflowDelete => OrdinaryCodeResult::CodeWorkflowDelete(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorkflowDeleteEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorkflowQueue => OrdinaryCodeResult::CodeWorkflowQueue(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorkflowQueueEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeContextHandoff => OrdinaryCodeResult::CodeContextHandoff(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeContextHandoffEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeGoalSet => OrdinaryCodeResult::CodeGoalSet(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeGoalSetEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeGoalContinue => OrdinaryCodeResult::CodeGoalContinue(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeGoalContinueEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeGoalPause => OrdinaryCodeResult::CodeGoalPause(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeGoalPauseEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewerCreate => OrdinaryCodeResult::CodeReviewerCreate(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeReviewerCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeReviewerIntegrate => {
                    OrdinaryCodeResult::CodeReviewerIntegrate(
                        serde_json::from_value::<
                            MutationReceipt<OrdinaryCodeReviewerIntegrateEvidence>,
                        >(result.clone())
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeReviewerCancel => OrdinaryCodeResult::CodeReviewerCancel(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeReviewerCancelEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildInspect => OrdinaryCodeResult::CodeChildInspect(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildInspection>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildSend => OrdinaryCodeResult::CodeChildSend(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildFollowup => OrdinaryCodeResult::CodeChildFollowup(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildInterrupt => OrdinaryCodeResult::CodeChildInterrupt(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildStop => OrdinaryCodeResult::CodeChildStop(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildResume => OrdinaryCodeResult::CodeChildResume(
                    serde_json::from_value::<MutationReceipt<UnavailableEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildReopen => OrdinaryCodeResult::CodeChildReopen(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildClose => OrdinaryCodeResult::CodeChildClose(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildReadResult => OrdinaryCodeResult::CodeChildReadResult(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildRetry => OrdinaryCodeResult::CodeChildRetry(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildRetryEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeChildSkip => OrdinaryCodeResult::CodeChildSkip(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeChildRetryEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeSessionCompact => OrdinaryCodeResult::CodeSessionCompact(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeSessionCompactEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeSessionRecover => OrdinaryCodeResult::CodeSessionRecover(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeSessionRecoverEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeWorkStop => OrdinaryCodeResult::CodeWorkStop(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeWorkStopEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeMcpRead => OrdinaryCodeResult::CodeMcpRead(
                    serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeMcp>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeDiscoveryInspect => {
                    OrdinaryCodeResult::CodeDiscoveryInspect(
                        serde_json::from_value::<OrdinaryCodeData<OrdinaryCodeDiscovery>>(
                            result.clone(),
                        )
                        .map_err(|e| e.to_string())?,
                    )
                }
                OrdinaryCodeMethod::CodeActivityRead => OrdinaryCodeResult::CodeActivityRead(
                    serde_json::from_value::<
                        OrdinaryCodeData<OrdinaryCodePage<OrdinaryCodeActivity>>,
                    >(result.clone())
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeActivityMark => OrdinaryCodeResult::CodeActivityMark(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeActivityMarkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeRefresh => OrdinaryCodeResult::CodeRefresh(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeRefreshEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                OrdinaryCodeMethod::CodeErrorClear => OrdinaryCodeResult::CodeErrorClear(
                    serde_json::from_value::<MutationReceipt<OrdinaryCodeErrorClearEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
            };
            (Some(result), None)
        };
        Ok(Self {
            protocol: 2,
            generation,
            kind: "response".into(),
            request_id,
            method,
            result,
            error,
        })
    }
}
dto!(OrdinaryCodeInvalidation {revision:Revision,changed_task_ids:Vec<String>,resync:bool});

pub struct OrdinaryCodeMutationIdentity<'a> {
    pub operation_id: &'a str,
    pub method: OrdinaryCodeMethod,
    pub target: &'a Option<Target>,
    pub outcome: &'a OrdinaryCodeOutcome,
    pub has_value: bool,
    pub has_error: bool,
}
impl OrdinaryCodeResult {
    pub fn mutation_identity(&self) -> Option<OrdinaryCodeMutationIdentity<'_>> {
        match self {
            Self::CodeProjectCreate(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeProjectOpen(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeProjectSelect(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskSelect(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskCreate(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskRename(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskFlags(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskDelete(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeSidebarMove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeInstructionsSet(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeMemoriesSet(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeLessonPropose(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeLessonDecide(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeCreate(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeOpen(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeRecover(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeArchive(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeRestore(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeSetup(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentPrepare(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentStage(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentRemove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentPreference(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeDraftSave(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeDraftTransfer(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePromptsPark(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePromptsRestore(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePromptsRemove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImageImport(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportPrepare(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportConfirm(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportDiscard(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportRemove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePlanUpdate(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePlanApprove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewMark(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewAccept(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeCheckpointRestore(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeActionsSave(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeActionsRun(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeValidationSave(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeValidationRun(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeCheckRun(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeCheckCancel(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePreviewStart(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePreviewStop(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePreviewInspect(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeConnect(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeDisconnect(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeAccess(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeOptions(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeModels(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeMessageSend(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeApproval(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeInput(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueAdd(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueMove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueBeginEdit(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueEdit(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueSend(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueSteer(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueRemove(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueuePause(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueResume(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueEnabled(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeMessageSteer(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChatFork(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChatSide(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueSide(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkflowSave(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkflowDelete(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkflowQueue(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextHandoff(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeGoalSet(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeGoalContinue(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeGoalPause(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewerCreate(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewerIntegrate(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewerCancel(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildInspect(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildSend(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildFollowup(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildInterrupt(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildStop(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildResume(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildReopen(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildClose(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildReadResult(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildRetry(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildSkip(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeSessionCompact(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeSessionRecover(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkStop(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeActivityMark(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRefresh(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeErrorClear(r) => Some(OrdinaryCodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            _ => None,
        }
    }
}

dto!(OrdinaryCodeQueueRunOptions {model:Option<String>,budget:Option<String>,reasoning:Option<String>,approval:Option<String>});

fn ordinary_string_allowed(text: &str, max: usize) -> bool {
    text.len() <= max && !text.contains('\0')
}
fn ordinary_unavailable_reason(method: OrdinaryCodeMethod) -> Option<&'static str> {
    match method {
        OrdinaryCodeMethod::CodeRuntimeApproval => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeRuntimeInput => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeQueueSteer => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeQueueResume => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeMessageSteer => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeGoalContinue => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeReviewerCreate => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildInspect => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildSend => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildFollowup => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildInterrupt => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildStop => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildResume => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildReopen => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildClose => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildReadResult => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildRetry => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeChildSkip => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeSessionCompact => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        OrdinaryCodeMethod::CodeMcpRead => {
            Some("This operation is unavailable in ordinary exec-only Code.")
        }
        _ => None,
    }
}
fn ordinary_eligible(method: &str) -> bool {
    matches!(
        method,
        "hello"
            | "history.read"
            | "messageText.read"
            | "state.ack"
            | "shutdown"
            | "code.snapshot"
            | "code.projects.page"
            | "code.tasks.page"
            | "code.task.read"
            | "code.project.create"
            | "code.project.open"
            | "code.project.select"
            | "code.task.select"
            | "code.task.create"
            | "code.task.rename"
            | "code.task.flags"
            | "code.task.delete"
            | "code.sidebar.move"
            | "code.instructions.set"
            | "code.memories.set"
            | "code.lesson.propose"
            | "code.lesson.decide"
            | "code.worktrees.read"
            | "code.worktree.create"
            | "code.worktree.open"
            | "code.worktree.recover"
            | "code.worktree.archive"
            | "code.worktree.restore"
            | "code.worktree.setup"
            | "code.history.find"
            | "code.chats.search"
            | "code.context.inspect"
            | "code.context.recent.prepare"
            | "code.context.recent.stage"
            | "code.context.recent.remove"
            | "code.context.recent.preference"
            | "code.draft.save"
            | "code.draft.transfer"
            | "code.prompts.read"
            | "code.prompts.park"
            | "code.prompts.restore"
            | "code.prompts.remove"
            | "code.image.import"
            | "code.image.read"
            | "code.import.prepare"
            | "code.import.read"
            | "code.import.search"
            | "code.import.confirm"
            | "code.import.discard"
            | "code.import.remove"
            | "code.review.diff"
            | "code.review.file"
            | "code.review.filePage"
            | "code.review.checkpoint"
            | "code.review.run"
            | "code.review.feedback"
            | "code.output.read"
            | "code.source.navigate"
            | "code.plan.update"
            | "code.plan.approve"
            | "code.review.mark"
            | "code.review.accept"
            | "code.checkpoint.restore"
            | "code.actions.read"
            | "code.actions.save"
            | "code.actions.run"
            | "code.validation.save"
            | "code.validation.run"
            | "code.check.run"
            | "code.check.cancel"
            | "code.preview.start"
            | "code.preview.stop"
            | "code.preview.inspect"
            | "code.runtime.connect"
            | "code.runtime.disconnect"
            | "code.runtime.access"
            | "code.runtime.options"
            | "code.runtime.models"
            | "code.message.send"
            | "code.queue.add"
            | "code.queue.move"
            | "code.queue.beginEdit"
            | "code.queue.edit"
            | "code.queue.send"
            | "code.queue.remove"
            | "code.queue.pause"
            | "code.queue.enabled"
            | "code.chat.fork"
            | "code.chat.side"
            | "code.queue.side"
            | "code.workflow.save"
            | "code.workflow.delete"
            | "code.workflow.queue"
            | "code.context.handoff"
            | "code.goal.set"
            | "code.goal.pause"
            | "code.reviewer.integrate"
            | "code.reviewer.cancel"
            | "code.session.recover"
            | "code.work.stop"
            | "code.discovery.inspect"
            | "code.activity.read"
            | "code.activity.mark"
            | "code.refresh"
            | "code.error.clear"
    )
}
fn ordinary_capabilities(value: &Value) -> Result<(), String> {
    let invalid = || "Invalid ordinary capabilities".to_string();
    for key in ["models", "msp", "appTools", "publicWebMcp"] {
        if value.get(key) != Some(&Value::Bool(false)) {
            return Err(invalid());
        }
    }
    if value.get("scope").and_then(Value::as_str) != Some(ORDINARY_CODE_SCOPE)
        || value.get("transport").and_then(Value::as_str) != Some("exec")
        || value.get("credentialMode").and_then(Value::as_str) != Some("cli-owned")
    {
        return Err(invalid());
    }
    let methods = value
        .get("methods")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let mut seen = std::collections::BTreeSet::new();
    for method in methods {
        let name = method.as_str().ok_or_else(invalid)?;
        if !ordinary_eligible(name) || !seen.insert(name) {
            return Err(invalid());
        }
    }
    let availability = value
        .get("availability")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    if availability.len() != ORDINARY_CODE_METHODS.len() {
        return Err(invalid());
    }
    for method in ORDINARY_CODE_METHODS {
        if availability
            .get(*method)
            .and_then(|row| row.get("available"))
            .and_then(Value::as_bool)
            != Some(seen.contains(method))
        {
            return Err(invalid());
        }
    }
    Ok(())
}
fn ordinary_result_facts(
    method: OrdinaryCodeMethod,
    result: &Value,
    generation: &str,
) -> Result<(), String> {
    if method == OrdinaryCodeMethod::Hello {
        if result.get("protocol") != Some(&Value::from(2))
            || result.get("generation").and_then(Value::as_str) != Some(generation)
            || result.get("methods") != result.get("capabilities").and_then(|c| c.get("methods"))
        {
            return Err("Ordinary hello identity mismatch".into());
        }
        ordinary_capabilities(result.get("capabilities").ok_or("Missing capabilities")?)?;
    }
    if method == OrdinaryCodeMethod::CodeSnapshot
        && result.get("kind").and_then(Value::as_str) != Some("contentRef")
    {
        ordinary_capabilities(result.get("capabilities").ok_or("Missing capabilities")?)?;
    }
    if method == OrdinaryCodeMethod::CodeSnapshot {
        if let Some(error) = result.get("sourceError").filter(|v| !v.is_null()) {
            if error
                .as_str()
                .is_none_or(|text| text.is_empty() || text.len() > 4096)
            {
                return Err("Invalid bounded original controller error".into());
            }
        }
    }
    if method == OrdinaryCodeMethod::CodeTaskRead {
        let section = result
            .get("section")
            .and_then(Value::as_str)
            .ok_or("Missing section")?;
        for item in result
            .get("items")
            .and_then(Value::as_array)
            .ok_or("Missing section items")?
        {
            if item.get("kind").and_then(Value::as_str) == Some("contentRef") {
                continue;
            }
            let valid = match section {
                "summary" => {
                    serde_json::from_value::<OrdinaryCodeSummarySection>(item.clone()).is_ok()
                }
                "runtime" => {
                    serde_json::from_value::<OrdinaryCodeRuntimeSection>(item.clone()).is_ok()
                }
                "queue" => serde_json::from_value::<OrdinaryCodeQueueSection>(item.clone()).is_ok(),
                "activity" => {
                    serde_json::from_value::<OrdinaryCodeActivitySection>(item.clone()).is_ok()
                }
                "review" => {
                    serde_json::from_value::<OrdinaryCodeReviewSection>(item.clone()).is_ok()
                }
                "session" => {
                    serde_json::from_value::<OrdinaryCodeSessionSection>(item.clone()).is_ok()
                }
                _ => false,
            };
            if !valid {
                return Err("Ordinary section mismatch".into());
            }
            if section == "runtime" {
                for key in [
                    "modelsSupported",
                    "hooksSupported",
                    "questionsSupported",
                    "steeringSupported",
                    "childControlsSupported",
                    "compactionSupported",
                    "interactiveAvailable",
                    "workspaceTools",
                ] {
                    if item
                        .get(key)
                        .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
                    {
                        return Err("Unsupported ordinary runtime capability".into());
                    }
                }
            }
        }
    }
    Ok(())
}
impl OrdinaryCodeResponse {
    pub fn validate_for_scope(&self, generation: &str, expected_scope: &str) -> Result<(), String> {
        validate_for_scope(expected_scope)?;
        if self.generation != generation {
            return Err("Protocol generation changed".into());
        }
        Self::from_value(serde_json::to_value(self).map_err(|e| e.to_string())?).map(|_| ())
    }
}
