//! Protocol 2 closed Code request DTOs. Generated from the literal JS registry.
use crate::protocol::{valid_identifier, Revision, MAX_FRAME_BYTES};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
pub const CODE_PROTOCOL: u8 = 2;
pub const CODE_METHODS: &[&str] = &[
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HelloParamsCapabilitiesItem {
    #[serde(rename = "code.fixture.v1")]
    CodeFixtureV1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HelloParams {
    pub capabilities: Vec<HelloParamsCapabilitiesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryReadParams {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageTextReadParams {
    pub body_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateAckParams {
    pub revision: Revision,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShutdownParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeSnapshotParams {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeProjectsPageParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTasksPageParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub include_archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskReadParamsTarget {
    pub project_id: String,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeTaskReadParamsSection {
    #[serde(rename = "summary")]
    Summary,
    #[serde(rename = "runtime")]
    Runtime,
    #[serde(rename = "queue")]
    Queue,
    #[serde(rename = "activity")]
    Activity,
    #[serde(rename = "review")]
    Review,
    #[serde(rename = "session")]
    Session,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskReadParams {
    pub target: CodeTaskReadParamsTarget,
    pub section: CodeTaskReadParamsSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeProjectCreateParamsExpected {
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeProjectCreateParams {
    pub target: Option<CodeTaskReadParamsTarget>,
    pub expected: CodeProjectCreateParamsExpected,
    pub name: String,
    pub goals: String,
    pub context: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeProjectOpenParams {
    pub target: Option<CodeTaskReadParamsTarget>,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_capability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeProjectSelectParams {
    pub target: Option<CodeTaskReadParamsTarget>,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeTaskCreateParamsMode {
    #[serde(rename = "manual")]
    Manual,
    #[serde(rename = "muse")]
    Muse,
    #[serde(rename = "demo")]
    Demo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeTaskCreateParamsRunOptionsBudget {
    #[serde(rename = "standard")]
    Standard,
    #[serde(rename = "extended")]
    Extended,
    #[serde(rename = "deep")]
    Deep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeTaskCreateParamsRunOptionsReasoning {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "minimal")]
    Minimal,
    #[serde(rename = "low")]
    Low,
    #[serde(rename = "medium")]
    Medium,
    #[serde(rename = "high")]
    High,
    #[serde(rename = "xhigh")]
    Xhigh,
    #[serde(rename = "max")]
    Max,
    #[serde(rename = "ultra")]
    Ultra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeTaskCreateParamsRunOptionsApproval {
    #[serde(rename = "ask")]
    Ask,
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "never")]
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskCreateParamsRunOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<CodeTaskCreateParamsRunOptionsBudget>,
    pub reasoning: CodeTaskCreateParamsRunOptionsReasoning,
    pub approval: CodeTaskCreateParamsRunOptionsApproval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskCreateParams {
    pub target: Option<CodeTaskReadParamsTarget>,
    pub expected: CodeProjectCreateParamsExpected,
    pub request: String,
    pub mode: CodeTaskCreateParamsMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_options: Option<CodeTaskCreateParamsRunOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskRenameParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskFlagsParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeTaskDeleteParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_unarchived: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeSidebarMoveParamsKind {
    #[serde(rename = "project")]
    Project,
    #[serde(rename = "chat")]
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeSidebarMoveParamsSection {
    #[serde(rename = "projects")]
    Projects,
    #[serde(rename = "project")]
    Project,
    #[serde(rename = "pinned")]
    Pinned,
    #[serde(rename = "recents")]
    Recents,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeSidebarMoveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub kind: CodeSidebarMoveParamsKind,
    pub id: String,
    pub section: CodeSidebarMoveParamsSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeInstructionsSetParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeMemoriesSetParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeLessonProposeParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
    pub message_id: String,
    pub title: String,
    pub text: String,
    pub applicability: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeLessonDecideParamsDecision {
    #[serde(rename = "accept")]
    Accept,
    #[serde(rename = "reject")]
    Reject,
    #[serde(rename = "revoke")]
    Revoke,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeLessonDecideParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub id: String,
    pub decision: CodeLessonDecideParamsDecision,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorktreesReadParams {
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorktreeCreateParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub branch: String,
    pub base: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorktreeOpenParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorktreeRecoverParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub id: String,
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorktreeSetupParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub script: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeHistoryFindParamsCursor {
    pub message_id: String,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeHistoryFindParamsDirection {
    #[serde(rename = "next")]
    Next,
    #[serde(rename = "previous")]
    Previous,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeHistoryFindParams {
    pub project_id: String,
    pub task_id: String,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<CodeHistoryFindParamsCursor>,
    pub direction: CodeHistoryFindParamsDirection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeChatsSearchParams {
    pub query: String,
    pub include_archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextInspectParamsFilesItem {
    pub path: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextInspectParamsAnnotationsItemTargetRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextInspectParamsAnnotationsItemTargetStyles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_radius: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextInspectParamsAnnotationsItemTarget {
    pub selector: String,
    pub tag: String,
    pub title: String,
    pub text: String,
    pub rect: CodeContextInspectParamsAnnotationsItemTargetRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<CodeContextInspectParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextInspectParamsAnnotationsItem {
    pub id: String,
    pub page: String,
    pub target: CodeContextInspectParamsAnnotationsItemTarget,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_changes: Option<CodeContextInspectParamsAnnotationsItemTargetStyles>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextInspectParams {
    pub project_id: String,
    pub task_id: Option<String>,
    pub text: String,
    pub files: Vec<CodeContextInspectParamsFilesItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<CodeContextInspectParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextRecentPrepareParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextRecentStageParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextRecentRemoveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextRecentPreferenceParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeDraftSaveParamsMode {
    #[serde(rename = "chat")]
    Chat,
    #[serde(rename = "plan")]
    Plan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeDraftSaveParamsImagesItemMime {
    #[serde(rename = "image/png")]
    ImagePng,
    #[serde(rename = "image/jpeg")]
    ImageJpeg,
    #[serde(rename = "image/webp")]
    ImageWebp,
    #[serde(rename = "image/gif")]
    ImageGif,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParamsImagesItemAnnotationSource {
    pub id: String,
    pub name: String,
    pub mime: CodeDraftSaveParamsImagesItemMime,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeDraftSaveParamsImagesItemAnnotationMarksItemV0Kind {
    #[serde(rename = "comment")]
    Comment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParamsImagesItemAnnotationMarksItemV0 {
    pub kind: CodeDraftSaveParamsImagesItemAnnotationMarksItemV0Kind,
    pub x: f64,
    pub y: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeDraftSaveParamsImagesItemAnnotationMarksItemV1Kind {
    #[serde(rename = "pen")]
    Pen,
    #[serde(rename = "arrow")]
    Arrow,
    #[serde(rename = "rect")]
    Rect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParamsImagesItemAnnotationMarksItemV1 {
    pub kind: CodeDraftSaveParamsImagesItemAnnotationMarksItemV1Kind,
    pub color: String,
    pub points: Vec<CodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CodeDraftSaveParamsImagesItemAnnotationMarksItem {
    V0(CodeDraftSaveParamsImagesItemAnnotationMarksItemV0),
    V1(CodeDraftSaveParamsImagesItemAnnotationMarksItemV1),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParamsImagesItemAnnotation {
    pub source: CodeDraftSaveParamsImagesItemAnnotationSource,
    pub marks: Vec<CodeDraftSaveParamsImagesItemAnnotationMarksItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParamsImagesItem {
    pub id: String,
    pub name: String,
    pub mime: CodeDraftSaveParamsImagesItemMime,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation: Option<CodeDraftSaveParamsImagesItemAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftSaveParams {
    pub owner: CodeTaskReadParamsTarget,
    pub expected_draft_revision: Revision,
    pub text: String,
    pub mode: CodeDraftSaveParamsMode,
    pub files: Vec<CodeContextInspectParamsFilesItem>,
    pub images: Vec<CodeDraftSaveParamsImagesItem>,
    pub annotations: Vec<CodeContextInspectParamsAnnotationsItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftTransferParamsExpected {
    pub text: String,
    pub mode: CodeDraftSaveParamsMode,
    pub files: Vec<CodeContextInspectParamsFilesItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<CodeDraftSaveParamsImagesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<CodeContextInspectParamsAnnotationsItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDraftTransferParams {
    pub project_id: String,
    pub task_id: Option<String>,
    pub target_task_id: String,
    pub expected: CodeDraftTransferParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePromptsParkParams {
    pub project_id: String,
    pub task_id: Option<String>,
    pub expected: CodeDraftTransferParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePromptsRestoreParams {
    pub project_id: String,
    pub task_id: Option<String>,
    pub id: String,
    pub expected: CodeDraftTransferParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePromptsRemoveParams {
    pub project_id: String,
    pub task_id: Option<String>,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImageImportParams {
    pub owner: CodeTaskReadParamsTarget,
    pub asset_capability: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImageReadParams {
    pub project_id: String,
    pub image: CodeDraftSaveParamsImagesItem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImportPrepareParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub source_capability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImportReadParams {
    pub token: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImportSearchParams {
    pub token: String,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImportConfirmParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub token: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImportDiscardParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeImportRemoveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewDiffParams {
    pub task_id: String,
    pub path: String,
    pub revision: String,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeReviewFileParamsScope {
    #[serde(rename = "run")]
    Run,
    #[serde(rename = "all")]
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewFileParams {
    pub task_id: String,
    pub scope: CodeReviewFileParamsScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeReviewFilePageParamsScope {
    #[serde(rename = "run")]
    Run,
    #[serde(rename = "all")]
    All,
    #[serde(rename = "checkpoint")]
    Checkpoint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewFilePageParams {
    pub task_id: String,
    pub scope: CodeReviewFilePageParamsScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<String>,
    pub path: String,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewCheckpointParams {
    pub task_id: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewRunParams {
    pub task_id: String,
    pub run_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeReviewFeedbackParamsSide {
    #[serde(rename = "before")]
    Before,
    #[serde(rename = "after")]
    After,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewFeedbackParams {
    pub task_id: String,
    pub run_id: String,
    pub revision: String,
    pub path: String,
    pub side: CodeReviewFeedbackParamsSide,
    pub start: u64,
    pub end: u64,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeOutputReadParams {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeSourceNavigateParamsOperation {
    #[serde(rename = "definition")]
    Definition,
    #[serde(rename = "references")]
    References,
    #[serde(rename = "implementation")]
    Implementation,
    #[serde(rename = "hover")]
    Hover,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeSourceNavigateParams {
    pub project_id: String,
    pub operation: CodeSourceNavigateParamsOperation,
    pub path: String,
    pub line: u64,
    pub column: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePlanUpdateParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub plan: String,
    pub criteria: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePlanApproveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewMarkParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub run_id: String,
    pub revision: String,
    pub path: String,
    pub reviewed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewAcceptParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePreviewInspectParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer_lease_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeCheckpointRestoreParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub id: String,
    pub revision: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeActionsReadParams {
    pub project_id: String,
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeActionsSaveParamsDefinitionCommands {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub win32: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darwin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeActionsSaveParamsDefinition {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub commands: CodeActionsSaveParamsDefinitionCommands,
    pub timeout_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeActionsSaveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
    pub revision: String,
    pub definition: CodeActionsSaveParamsDefinition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeActionsRunParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub task_id: String,
    pub revision: String,
    pub action_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeValidationSaveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub project_id: String,
    pub scripts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeCheckRunParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub script: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeRuntimeConnectParamsTransport {
    #[serde(rename = "exec")]
    Exec,
    #[serde(rename = "msp")]
    Msp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeRuntimeConnectParamsWorkspaceToolset {
    #[serde(rename = "navigation-v1")]
    NavigationV1,
    #[serde(rename = "analysis-v1")]
    AnalysisV1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeConnectParamsToolDiscoverySourcesItem {
    pub id: String,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_binding_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeConnectParamsToolDiscovery {
    pub reviewed: bool,
    pub sources: Vec<CodeRuntimeConnectParamsToolDiscoverySourcesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeConnectParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_capability: Option<String>,
    pub transport: CodeRuntimeConnectParamsTransport,
    pub full_access: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_tools: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_toolset: Option<CodeRuntimeConnectParamsWorkspaceToolset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_discovery: Option<CodeRuntimeConnectParamsToolDiscovery>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeAccessParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub full_access: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeOptionsParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub run_options: CodeTaskCreateParamsRunOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeMessageSendParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CodeDraftSaveParamsMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<CodeContextInspectParamsFilesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<CodeDraftSaveParamsImagesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<CodeContextInspectParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeApprovalParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub session_id: String,
    pub approval_id: String,
    pub revision: u64,
    pub decision_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeRuntimeInputParamsOperation {
    #[serde(rename = "answer")]
    Answer,
    #[serde(rename = "cancel")]
    Cancel,
    #[serde(rename = "engage")]
    Engage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeInputParamsAnswersItem {
    pub question_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_labels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRuntimeInputParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub session_id: String,
    pub user_input_id: String,
    pub turn_id: String,
    pub revision: u64,
    pub operation: CodeRuntimeInputParamsOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Vec<CodeRuntimeInputParamsAnswersItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueAddParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CodeDraftSaveParamsMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<CodeContextInspectParamsFilesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<CodeDraftSaveParamsImagesItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<CodeContextInspectParamsAnnotationsItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_options: Option<CodeTaskCreateParamsRunOptions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueMoveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub id: String,
    pub before_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueBeginEditParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub id: String,
    pub expected_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueEditParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub id: String,
    pub expected_revision: u64,
    pub text: String,
    pub mode: CodeDraftSaveParamsMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<CodeContextInspectParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueSteerParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub id: String,
    pub expected_revision: u64,
    pub expected_turn_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueRemoveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeQueueEnabledParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeMessageSteerParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub expected_turn_id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<CodeContextInspectParamsAnnotationsItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeChatForkParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeChatSideParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorkflowSaveParamsWorkflowPhasesItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_checks: Option<Vec<String>>,
    pub title: String,
    pub instructions: String,
    pub budget: CodeTaskCreateParamsRunOptionsBudget,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorkflowSaveParamsWorkflow {
    pub id: String,
    pub title: String,
    pub scope: Vec<String>,
    pub checks: Vec<String>,
    pub phases: Vec<CodeWorkflowSaveParamsWorkflowPhasesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorkflowSaveParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub workflow: CodeWorkflowSaveParamsWorkflow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorkflowQueueParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
    pub task_id: String,
    pub workflow_id: String,
    pub objective: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeContextHandoffParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub id: String,
    pub source_task_id: String,
    pub target_task_id: String,
    pub text: String,
    pub files: Vec<CodeContextInspectParamsFilesItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeGoalSetParamsStatus {
    #[serde(rename = "active")]
    Active,
    #[serde(rename = "paused")]
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeGoalSetParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub objective: String,
    pub status: CodeGoalSetParamsStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeGoalContinueParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub max_rounds: u64,
    pub minutes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeReviewerCreateParamsRole {
    #[serde(rename = "correctness")]
    Correctness,
    #[serde(rename = "tests")]
    Tests,
    #[serde(rename = "investigator")]
    Investigator,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewerCreateParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub parent_task_id: String,
    pub project_id: String,
    pub role: CodeReviewerCreateParamsRole,
    pub question: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeReviewerIntegrateParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeChildInspectParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub session_id: String,
    pub item_id: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeChildSendParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub session_id: String,
    pub item_id: String,
    pub revision: u64,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeChildRetryParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub session_id: String,
    pub item_id: String,
    pub revision: u64,
    pub child_id: String,
    pub attempt: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeSessionCompactParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub session_id: String,
    pub turn_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeSessionRecoverParamsChoice {
    #[serde(rename = "continue")]
    Continue,
    #[serde(rename = "fresh")]
    Fresh,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeSessionRecoverParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub choice: CodeSessionRecoverParamsChoice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWorkStopParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub task_id: String,
    pub id: String,
    pub control_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeMcpReadParams {
    pub task_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeDiscoveryInspectParams {
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeActivityMarkParams {
    pub target: CodeTaskReadParamsTarget,
    pub expected: CodeProjectCreateParamsExpected,
    pub ids: Vec<String>,
    pub read: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CodeMethod {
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
impl CodeMethod {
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
    pub fn is_mutation(self) -> bool {
        matches!(
            self,
            Self::CodeProjectCreate
                | Self::CodeProjectOpen
                | Self::CodeProjectSelect
                | Self::CodeTaskSelect
                | Self::CodeTaskCreate
                | Self::CodeTaskRename
                | Self::CodeTaskFlags
                | Self::CodeTaskDelete
                | Self::CodeSidebarMove
                | Self::CodeInstructionsSet
                | Self::CodeMemoriesSet
                | Self::CodeLessonPropose
                | Self::CodeLessonDecide
                | Self::CodeWorktreeCreate
                | Self::CodeWorktreeOpen
                | Self::CodeWorktreeRecover
                | Self::CodeWorktreeArchive
                | Self::CodeWorktreeRestore
                | Self::CodeWorktreeSetup
                | Self::CodeContextRecentPrepare
                | Self::CodeContextRecentStage
                | Self::CodeContextRecentRemove
                | Self::CodeContextRecentPreference
                | Self::CodeDraftSave
                | Self::CodeDraftTransfer
                | Self::CodePromptsPark
                | Self::CodePromptsRestore
                | Self::CodePromptsRemove
                | Self::CodeImageImport
                | Self::CodeImportPrepare
                | Self::CodeImportConfirm
                | Self::CodeImportDiscard
                | Self::CodeImportRemove
                | Self::CodePlanUpdate
                | Self::CodePlanApprove
                | Self::CodeReviewMark
                | Self::CodeReviewAccept
                | Self::CodeCheckpointRestore
                | Self::CodeActionsSave
                | Self::CodeActionsRun
                | Self::CodeValidationSave
                | Self::CodeValidationRun
                | Self::CodeCheckRun
                | Self::CodeCheckCancel
                | Self::CodePreviewStart
                | Self::CodePreviewStop
                | Self::CodePreviewInspect
                | Self::CodeRuntimeConnect
                | Self::CodeRuntimeDisconnect
                | Self::CodeRuntimeAccess
                | Self::CodeRuntimeOptions
                | Self::CodeRuntimeModels
                | Self::CodeMessageSend
                | Self::CodeRuntimeApproval
                | Self::CodeRuntimeInput
                | Self::CodeQueueAdd
                | Self::CodeQueueMove
                | Self::CodeQueueBeginEdit
                | Self::CodeQueueEdit
                | Self::CodeQueueSend
                | Self::CodeQueueSteer
                | Self::CodeQueueRemove
                | Self::CodeQueuePause
                | Self::CodeQueueResume
                | Self::CodeQueueEnabled
                | Self::CodeMessageSteer
                | Self::CodeChatFork
                | Self::CodeChatSide
                | Self::CodeQueueSide
                | Self::CodeWorkflowSave
                | Self::CodeWorkflowDelete
                | Self::CodeWorkflowQueue
                | Self::CodeContextHandoff
                | Self::CodeGoalSet
                | Self::CodeGoalContinue
                | Self::CodeGoalPause
                | Self::CodeReviewerCreate
                | Self::CodeReviewerIntegrate
                | Self::CodeReviewerCancel
                | Self::CodeChildInspect
                | Self::CodeChildSend
                | Self::CodeChildFollowup
                | Self::CodeChildInterrupt
                | Self::CodeChildStop
                | Self::CodeChildResume
                | Self::CodeChildReopen
                | Self::CodeChildClose
                | Self::CodeChildReadResult
                | Self::CodeChildRetry
                | Self::CodeChildSkip
                | Self::CodeSessionCompact
                | Self::CodeSessionRecover
                | Self::CodeWorkStop
                | Self::CodeActivityMark
                | Self::CodeRefresh
                | Self::CodeErrorClear
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum CodeOperation {
    #[serde(rename = "hello")]
    Hello(HelloParams),
    #[serde(rename = "history.read")]
    HistoryRead(HistoryReadParams),
    #[serde(rename = "messageText.read")]
    MessageTextRead(MessageTextReadParams),
    #[serde(rename = "state.ack")]
    StateAck(StateAckParams),
    #[serde(rename = "shutdown")]
    Shutdown(ShutdownParams),
    #[serde(rename = "code.snapshot")]
    CodeSnapshot(CodeSnapshotParams),
    #[serde(rename = "code.projects.page")]
    CodeProjectsPage(CodeProjectsPageParams),
    #[serde(rename = "code.tasks.page")]
    CodeTasksPage(CodeTasksPageParams),
    #[serde(rename = "code.task.read")]
    CodeTaskRead(CodeTaskReadParams),
    #[serde(rename = "code.project.create")]
    CodeProjectCreate(CodeProjectCreateParams),
    #[serde(rename = "code.project.open")]
    CodeProjectOpen(CodeProjectOpenParams),
    #[serde(rename = "code.project.select")]
    CodeProjectSelect(CodeProjectSelectParams),
    #[serde(rename = "code.task.select")]
    CodeTaskSelect(CodeProjectSelectParams),
    #[serde(rename = "code.task.create")]
    CodeTaskCreate(CodeTaskCreateParams),
    #[serde(rename = "code.task.rename")]
    CodeTaskRename(CodeTaskRenameParams),
    #[serde(rename = "code.task.flags")]
    CodeTaskFlags(CodeTaskFlagsParams),
    #[serde(rename = "code.task.delete")]
    CodeTaskDelete(CodeTaskDeleteParams),
    #[serde(rename = "code.sidebar.move")]
    CodeSidebarMove(CodeSidebarMoveParams),
    #[serde(rename = "code.instructions.set")]
    CodeInstructionsSet(CodeInstructionsSetParams),
    #[serde(rename = "code.memories.set")]
    CodeMemoriesSet(CodeMemoriesSetParams),
    #[serde(rename = "code.lesson.propose")]
    CodeLessonPropose(CodeLessonProposeParams),
    #[serde(rename = "code.lesson.decide")]
    CodeLessonDecide(CodeLessonDecideParams),
    #[serde(rename = "code.worktrees.read")]
    CodeWorktreesRead(CodeWorktreesReadParams),
    #[serde(rename = "code.worktree.create")]
    CodeWorktreeCreate(CodeWorktreeCreateParams),
    #[serde(rename = "code.worktree.open")]
    CodeWorktreeOpen(CodeWorktreeOpenParams),
    #[serde(rename = "code.worktree.recover")]
    CodeWorktreeRecover(CodeWorktreeRecoverParams),
    #[serde(rename = "code.worktree.archive")]
    CodeWorktreeArchive(CodeWorktreeOpenParams),
    #[serde(rename = "code.worktree.restore")]
    CodeWorktreeRestore(CodeWorktreeOpenParams),
    #[serde(rename = "code.worktree.setup")]
    CodeWorktreeSetup(CodeWorktreeSetupParams),
    #[serde(rename = "code.history.find")]
    CodeHistoryFind(CodeHistoryFindParams),
    #[serde(rename = "code.chats.search")]
    CodeChatsSearch(CodeChatsSearchParams),
    #[serde(rename = "code.context.inspect")]
    CodeContextInspect(CodeContextInspectParams),
    #[serde(rename = "code.context.recent.prepare")]
    CodeContextRecentPrepare(CodeContextRecentPrepareParams),
    #[serde(rename = "code.context.recent.stage")]
    CodeContextRecentStage(CodeContextRecentStageParams),
    #[serde(rename = "code.context.recent.remove")]
    CodeContextRecentRemove(CodeContextRecentRemoveParams),
    #[serde(rename = "code.context.recent.preference")]
    CodeContextRecentPreference(CodeContextRecentPreferenceParams),
    #[serde(rename = "code.draft.save")]
    CodeDraftSave(CodeDraftSaveParams),
    #[serde(rename = "code.draft.transfer")]
    CodeDraftTransfer(CodeDraftTransferParams),
    #[serde(rename = "code.prompts.read")]
    CodePromptsRead(CodeTaskReadParamsTarget),
    #[serde(rename = "code.prompts.park")]
    CodePromptsPark(CodePromptsParkParams),
    #[serde(rename = "code.prompts.restore")]
    CodePromptsRestore(CodePromptsRestoreParams),
    #[serde(rename = "code.prompts.remove")]
    CodePromptsRemove(CodePromptsRemoveParams),
    #[serde(rename = "code.image.import")]
    CodeImageImport(CodeImageImportParams),
    #[serde(rename = "code.image.read")]
    CodeImageRead(CodeImageReadParams),
    #[serde(rename = "code.import.prepare")]
    CodeImportPrepare(CodeImportPrepareParams),
    #[serde(rename = "code.import.read")]
    CodeImportRead(CodeImportReadParams),
    #[serde(rename = "code.import.search")]
    CodeImportSearch(CodeImportSearchParams),
    #[serde(rename = "code.import.confirm")]
    CodeImportConfirm(CodeImportConfirmParams),
    #[serde(rename = "code.import.discard")]
    CodeImportDiscard(CodeImportDiscardParams),
    #[serde(rename = "code.import.remove")]
    CodeImportRemove(CodeImportRemoveParams),
    #[serde(rename = "code.review.diff")]
    CodeReviewDiff(CodeReviewDiffParams),
    #[serde(rename = "code.review.file")]
    CodeReviewFile(CodeReviewFileParams),
    #[serde(rename = "code.review.filePage")]
    CodeReviewFilePage(CodeReviewFilePageParams),
    #[serde(rename = "code.review.checkpoint")]
    CodeReviewCheckpoint(CodeReviewCheckpointParams),
    #[serde(rename = "code.review.run")]
    CodeReviewRun(CodeReviewRunParams),
    #[serde(rename = "code.review.feedback")]
    CodeReviewFeedback(CodeReviewFeedbackParams),
    #[serde(rename = "code.output.read")]
    CodeOutputRead(CodeOutputReadParams),
    #[serde(rename = "code.source.navigate")]
    CodeSourceNavigate(CodeSourceNavigateParams),
    #[serde(rename = "code.plan.update")]
    CodePlanUpdate(CodePlanUpdateParams),
    #[serde(rename = "code.plan.approve")]
    CodePlanApprove(CodePlanApproveParams),
    #[serde(rename = "code.review.mark")]
    CodeReviewMark(CodeReviewMarkParams),
    #[serde(rename = "code.review.accept")]
    CodeReviewAccept(CodeReviewAcceptParams),
    #[serde(rename = "code.checkpoint.restore")]
    CodeCheckpointRestore(CodeCheckpointRestoreParams),
    #[serde(rename = "code.actions.read")]
    CodeActionsRead(CodeActionsReadParams),
    #[serde(rename = "code.actions.save")]
    CodeActionsSave(CodeActionsSaveParams),
    #[serde(rename = "code.actions.run")]
    CodeActionsRun(CodeActionsRunParams),
    #[serde(rename = "code.validation.save")]
    CodeValidationSave(CodeValidationSaveParams),
    #[serde(rename = "code.validation.run")]
    CodeValidationRun(CodePlanApproveParams),
    #[serde(rename = "code.check.run")]
    CodeCheckRun(CodeCheckRunParams),
    #[serde(rename = "code.check.cancel")]
    CodeCheckCancel(CodePlanApproveParams),
    #[serde(rename = "code.preview.start")]
    CodePreviewStart(CodeCheckRunParams),
    #[serde(rename = "code.preview.stop")]
    CodePreviewStop(CodePlanApproveParams),
    #[serde(rename = "code.preview.inspect")]
    CodePreviewInspect(CodePreviewInspectParams),
    #[serde(rename = "code.runtime.connect")]
    CodeRuntimeConnect(CodeRuntimeConnectParams),
    #[serde(rename = "code.runtime.disconnect")]
    CodeRuntimeDisconnect(CodePlanApproveParams),
    #[serde(rename = "code.runtime.access")]
    CodeRuntimeAccess(CodeRuntimeAccessParams),
    #[serde(rename = "code.runtime.options")]
    CodeRuntimeOptions(CodeRuntimeOptionsParams),
    #[serde(rename = "code.runtime.models")]
    CodeRuntimeModels(CodePlanApproveParams),
    #[serde(rename = "code.message.send")]
    CodeMessageSend(CodeMessageSendParams),
    #[serde(rename = "code.runtime.approval")]
    CodeRuntimeApproval(CodeRuntimeApprovalParams),
    #[serde(rename = "code.runtime.input")]
    CodeRuntimeInput(CodeRuntimeInputParams),
    #[serde(rename = "code.queue.add")]
    CodeQueueAdd(CodeQueueAddParams),
    #[serde(rename = "code.queue.move")]
    CodeQueueMove(CodeQueueMoveParams),
    #[serde(rename = "code.queue.beginEdit")]
    CodeQueueBeginEdit(CodeQueueBeginEditParams),
    #[serde(rename = "code.queue.edit")]
    CodeQueueEdit(CodeQueueEditParams),
    #[serde(rename = "code.queue.send")]
    CodeQueueSend(CodeQueueBeginEditParams),
    #[serde(rename = "code.queue.steer")]
    CodeQueueSteer(CodeQueueSteerParams),
    #[serde(rename = "code.queue.remove")]
    CodeQueueRemove(CodeQueueRemoveParams),
    #[serde(rename = "code.queue.pause")]
    CodeQueuePause(CodePlanApproveParams),
    #[serde(rename = "code.queue.resume")]
    CodeQueueResume(CodePlanApproveParams),
    #[serde(rename = "code.queue.enabled")]
    CodeQueueEnabled(CodeQueueEnabledParams),
    #[serde(rename = "code.message.steer")]
    CodeMessageSteer(CodeMessageSteerParams),
    #[serde(rename = "code.chat.fork")]
    CodeChatFork(CodeChatForkParams),
    #[serde(rename = "code.chat.side")]
    CodeChatSide(CodeChatSideParams),
    #[serde(rename = "code.queue.side")]
    CodeQueueSide(CodeQueueBeginEditParams),
    #[serde(rename = "code.workflow.save")]
    CodeWorkflowSave(CodeWorkflowSaveParams),
    #[serde(rename = "code.workflow.delete")]
    CodeWorkflowDelete(CodeImportRemoveParams),
    #[serde(rename = "code.workflow.queue")]
    CodeWorkflowQueue(CodeWorkflowQueueParams),
    #[serde(rename = "code.context.handoff")]
    CodeContextHandoff(CodeContextHandoffParams),
    #[serde(rename = "code.goal.set")]
    CodeGoalSet(CodeGoalSetParams),
    #[serde(rename = "code.goal.continue")]
    CodeGoalContinue(CodeGoalContinueParams),
    #[serde(rename = "code.goal.pause")]
    CodeGoalPause(CodePlanApproveParams),
    #[serde(rename = "code.reviewer.create")]
    CodeReviewerCreate(CodeReviewerCreateParams),
    #[serde(rename = "code.reviewer.integrate")]
    CodeReviewerIntegrate(CodeReviewerIntegrateParams),
    #[serde(rename = "code.reviewer.cancel")]
    CodeReviewerCancel(CodePlanApproveParams),
    #[serde(rename = "code.child.inspect")]
    CodeChildInspect(CodeChildInspectParams),
    #[serde(rename = "code.child.send")]
    CodeChildSend(CodeChildSendParams),
    #[serde(rename = "code.child.followup")]
    CodeChildFollowup(CodeChildSendParams),
    #[serde(rename = "code.child.interrupt")]
    CodeChildInterrupt(CodeChildInspectParams),
    #[serde(rename = "code.child.stop")]
    CodeChildStop(CodeChildInspectParams),
    #[serde(rename = "code.child.resume")]
    CodeChildResume(CodeChildInspectParams),
    #[serde(rename = "code.child.reopen")]
    CodeChildReopen(CodeChildInspectParams),
    #[serde(rename = "code.child.close")]
    CodeChildClose(CodeChildInspectParams),
    #[serde(rename = "code.child.readResult")]
    CodeChildReadResult(CodeChildInspectParams),
    #[serde(rename = "code.child.retry")]
    CodeChildRetry(CodeChildRetryParams),
    #[serde(rename = "code.child.skip")]
    CodeChildSkip(CodeChildRetryParams),
    #[serde(rename = "code.session.compact")]
    CodeSessionCompact(CodeSessionCompactParams),
    #[serde(rename = "code.session.recover")]
    CodeSessionRecover(CodeSessionRecoverParams),
    #[serde(rename = "code.work.stop")]
    CodeWorkStop(CodeWorkStopParams),
    #[serde(rename = "code.mcp.read")]
    CodeMcpRead(CodeMcpReadParams),
    #[serde(rename = "code.discovery.inspect")]
    CodeDiscoveryInspect(CodeDiscoveryInspectParams),
    #[serde(rename = "code.activity.read")]
    CodeActivityRead(CodeProjectsPageParams),
    #[serde(rename = "code.activity.mark")]
    CodeActivityMark(CodeActivityMarkParams),
    #[serde(rename = "code.refresh")]
    CodeRefresh(CodePlanApproveParams),
    #[serde(rename = "code.error.clear")]
    CodeErrorClear(CodePlanApproveParams),
}
impl CodeOperation {
    pub fn method(&self) -> CodeMethod {
        match self {
            Self::Hello(_) => CodeMethod::Hello,
            Self::HistoryRead(_) => CodeMethod::HistoryRead,
            Self::MessageTextRead(_) => CodeMethod::MessageTextRead,
            Self::StateAck(_) => CodeMethod::StateAck,
            Self::Shutdown(_) => CodeMethod::Shutdown,
            Self::CodeSnapshot(_) => CodeMethod::CodeSnapshot,
            Self::CodeProjectsPage(_) => CodeMethod::CodeProjectsPage,
            Self::CodeTasksPage(_) => CodeMethod::CodeTasksPage,
            Self::CodeTaskRead(_) => CodeMethod::CodeTaskRead,
            Self::CodeProjectCreate(_) => CodeMethod::CodeProjectCreate,
            Self::CodeProjectOpen(_) => CodeMethod::CodeProjectOpen,
            Self::CodeProjectSelect(_) => CodeMethod::CodeProjectSelect,
            Self::CodeTaskSelect(_) => CodeMethod::CodeTaskSelect,
            Self::CodeTaskCreate(_) => CodeMethod::CodeTaskCreate,
            Self::CodeTaskRename(_) => CodeMethod::CodeTaskRename,
            Self::CodeTaskFlags(_) => CodeMethod::CodeTaskFlags,
            Self::CodeTaskDelete(_) => CodeMethod::CodeTaskDelete,
            Self::CodeSidebarMove(_) => CodeMethod::CodeSidebarMove,
            Self::CodeInstructionsSet(_) => CodeMethod::CodeInstructionsSet,
            Self::CodeMemoriesSet(_) => CodeMethod::CodeMemoriesSet,
            Self::CodeLessonPropose(_) => CodeMethod::CodeLessonPropose,
            Self::CodeLessonDecide(_) => CodeMethod::CodeLessonDecide,
            Self::CodeWorktreesRead(_) => CodeMethod::CodeWorktreesRead,
            Self::CodeWorktreeCreate(_) => CodeMethod::CodeWorktreeCreate,
            Self::CodeWorktreeOpen(_) => CodeMethod::CodeWorktreeOpen,
            Self::CodeWorktreeRecover(_) => CodeMethod::CodeWorktreeRecover,
            Self::CodeWorktreeArchive(_) => CodeMethod::CodeWorktreeArchive,
            Self::CodeWorktreeRestore(_) => CodeMethod::CodeWorktreeRestore,
            Self::CodeWorktreeSetup(_) => CodeMethod::CodeWorktreeSetup,
            Self::CodeHistoryFind(_) => CodeMethod::CodeHistoryFind,
            Self::CodeChatsSearch(_) => CodeMethod::CodeChatsSearch,
            Self::CodeContextInspect(_) => CodeMethod::CodeContextInspect,
            Self::CodeContextRecentPrepare(_) => CodeMethod::CodeContextRecentPrepare,
            Self::CodeContextRecentStage(_) => CodeMethod::CodeContextRecentStage,
            Self::CodeContextRecentRemove(_) => CodeMethod::CodeContextRecentRemove,
            Self::CodeContextRecentPreference(_) => CodeMethod::CodeContextRecentPreference,
            Self::CodeDraftSave(_) => CodeMethod::CodeDraftSave,
            Self::CodeDraftTransfer(_) => CodeMethod::CodeDraftTransfer,
            Self::CodePromptsRead(_) => CodeMethod::CodePromptsRead,
            Self::CodePromptsPark(_) => CodeMethod::CodePromptsPark,
            Self::CodePromptsRestore(_) => CodeMethod::CodePromptsRestore,
            Self::CodePromptsRemove(_) => CodeMethod::CodePromptsRemove,
            Self::CodeImageImport(_) => CodeMethod::CodeImageImport,
            Self::CodeImageRead(_) => CodeMethod::CodeImageRead,
            Self::CodeImportPrepare(_) => CodeMethod::CodeImportPrepare,
            Self::CodeImportRead(_) => CodeMethod::CodeImportRead,
            Self::CodeImportSearch(_) => CodeMethod::CodeImportSearch,
            Self::CodeImportConfirm(_) => CodeMethod::CodeImportConfirm,
            Self::CodeImportDiscard(_) => CodeMethod::CodeImportDiscard,
            Self::CodeImportRemove(_) => CodeMethod::CodeImportRemove,
            Self::CodeReviewDiff(_) => CodeMethod::CodeReviewDiff,
            Self::CodeReviewFile(_) => CodeMethod::CodeReviewFile,
            Self::CodeReviewFilePage(_) => CodeMethod::CodeReviewFilePage,
            Self::CodeReviewCheckpoint(_) => CodeMethod::CodeReviewCheckpoint,
            Self::CodeReviewRun(_) => CodeMethod::CodeReviewRun,
            Self::CodeReviewFeedback(_) => CodeMethod::CodeReviewFeedback,
            Self::CodeOutputRead(_) => CodeMethod::CodeOutputRead,
            Self::CodeSourceNavigate(_) => CodeMethod::CodeSourceNavigate,
            Self::CodePlanUpdate(_) => CodeMethod::CodePlanUpdate,
            Self::CodePlanApprove(_) => CodeMethod::CodePlanApprove,
            Self::CodeReviewMark(_) => CodeMethod::CodeReviewMark,
            Self::CodeReviewAccept(_) => CodeMethod::CodeReviewAccept,
            Self::CodeCheckpointRestore(_) => CodeMethod::CodeCheckpointRestore,
            Self::CodeActionsRead(_) => CodeMethod::CodeActionsRead,
            Self::CodeActionsSave(_) => CodeMethod::CodeActionsSave,
            Self::CodeActionsRun(_) => CodeMethod::CodeActionsRun,
            Self::CodeValidationSave(_) => CodeMethod::CodeValidationSave,
            Self::CodeValidationRun(_) => CodeMethod::CodeValidationRun,
            Self::CodeCheckRun(_) => CodeMethod::CodeCheckRun,
            Self::CodeCheckCancel(_) => CodeMethod::CodeCheckCancel,
            Self::CodePreviewStart(_) => CodeMethod::CodePreviewStart,
            Self::CodePreviewStop(_) => CodeMethod::CodePreviewStop,
            Self::CodePreviewInspect(_) => CodeMethod::CodePreviewInspect,
            Self::CodeRuntimeConnect(_) => CodeMethod::CodeRuntimeConnect,
            Self::CodeRuntimeDisconnect(_) => CodeMethod::CodeRuntimeDisconnect,
            Self::CodeRuntimeAccess(_) => CodeMethod::CodeRuntimeAccess,
            Self::CodeRuntimeOptions(_) => CodeMethod::CodeRuntimeOptions,
            Self::CodeRuntimeModels(_) => CodeMethod::CodeRuntimeModels,
            Self::CodeMessageSend(_) => CodeMethod::CodeMessageSend,
            Self::CodeRuntimeApproval(_) => CodeMethod::CodeRuntimeApproval,
            Self::CodeRuntimeInput(_) => CodeMethod::CodeRuntimeInput,
            Self::CodeQueueAdd(_) => CodeMethod::CodeQueueAdd,
            Self::CodeQueueMove(_) => CodeMethod::CodeQueueMove,
            Self::CodeQueueBeginEdit(_) => CodeMethod::CodeQueueBeginEdit,
            Self::CodeQueueEdit(_) => CodeMethod::CodeQueueEdit,
            Self::CodeQueueSend(_) => CodeMethod::CodeQueueSend,
            Self::CodeQueueSteer(_) => CodeMethod::CodeQueueSteer,
            Self::CodeQueueRemove(_) => CodeMethod::CodeQueueRemove,
            Self::CodeQueuePause(_) => CodeMethod::CodeQueuePause,
            Self::CodeQueueResume(_) => CodeMethod::CodeQueueResume,
            Self::CodeQueueEnabled(_) => CodeMethod::CodeQueueEnabled,
            Self::CodeMessageSteer(_) => CodeMethod::CodeMessageSteer,
            Self::CodeChatFork(_) => CodeMethod::CodeChatFork,
            Self::CodeChatSide(_) => CodeMethod::CodeChatSide,
            Self::CodeQueueSide(_) => CodeMethod::CodeQueueSide,
            Self::CodeWorkflowSave(_) => CodeMethod::CodeWorkflowSave,
            Self::CodeWorkflowDelete(_) => CodeMethod::CodeWorkflowDelete,
            Self::CodeWorkflowQueue(_) => CodeMethod::CodeWorkflowQueue,
            Self::CodeContextHandoff(_) => CodeMethod::CodeContextHandoff,
            Self::CodeGoalSet(_) => CodeMethod::CodeGoalSet,
            Self::CodeGoalContinue(_) => CodeMethod::CodeGoalContinue,
            Self::CodeGoalPause(_) => CodeMethod::CodeGoalPause,
            Self::CodeReviewerCreate(_) => CodeMethod::CodeReviewerCreate,
            Self::CodeReviewerIntegrate(_) => CodeMethod::CodeReviewerIntegrate,
            Self::CodeReviewerCancel(_) => CodeMethod::CodeReviewerCancel,
            Self::CodeChildInspect(_) => CodeMethod::CodeChildInspect,
            Self::CodeChildSend(_) => CodeMethod::CodeChildSend,
            Self::CodeChildFollowup(_) => CodeMethod::CodeChildFollowup,
            Self::CodeChildInterrupt(_) => CodeMethod::CodeChildInterrupt,
            Self::CodeChildStop(_) => CodeMethod::CodeChildStop,
            Self::CodeChildResume(_) => CodeMethod::CodeChildResume,
            Self::CodeChildReopen(_) => CodeMethod::CodeChildReopen,
            Self::CodeChildClose(_) => CodeMethod::CodeChildClose,
            Self::CodeChildReadResult(_) => CodeMethod::CodeChildReadResult,
            Self::CodeChildRetry(_) => CodeMethod::CodeChildRetry,
            Self::CodeChildSkip(_) => CodeMethod::CodeChildSkip,
            Self::CodeSessionCompact(_) => CodeMethod::CodeSessionCompact,
            Self::CodeSessionRecover(_) => CodeMethod::CodeSessionRecover,
            Self::CodeWorkStop(_) => CodeMethod::CodeWorkStop,
            Self::CodeMcpRead(_) => CodeMethod::CodeMcpRead,
            Self::CodeDiscoveryInspect(_) => CodeMethod::CodeDiscoveryInspect,
            Self::CodeActivityRead(_) => CodeMethod::CodeActivityRead,
            Self::CodeActivityMark(_) => CodeMethod::CodeActivityMark,
            Self::CodeRefresh(_) => CodeMethod::CodeRefresh,
            Self::CodeErrorClear(_) => CodeMethod::CodeErrorClear,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRequest {
    pub protocol: u8,
    pub generation: String,
    pub kind: String,
    pub request_id: String,
    #[serde(flatten)]
    pub operation: CodeOperation,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodeRequestWire {
    protocol: u8,
    generation: String,
    kind: String,
    request_id: String,
    #[serde(flatten)]
    operation: CodeOperation,
}
impl<'de> Deserialize<'de> for CodeRequest {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        validate_request_value(&value).map_err(serde::de::Error::custom)?;
        let wire: CodeRequestWire =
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
impl CodeRequest {
    pub fn new(
        generation: String,
        request_id: String,
        operation: CodeOperation,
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
fn schema_for(method: CodeMethod) -> &'static Schema {
    match method {
        CodeMethod::Hello => &Schema::Object(&[(
            "capabilities",
            false,
            Schema::Array(&Schema::Enum("[\"code.fixture.v1\"]"), 0, 1),
        )]),
        CodeMethod::HistoryRead => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("cursor", true, Schema::Text(1, 4096)),
            ("pageSize", true, Schema::Integer(1, 100)),
        ]),
        CodeMethod::MessageTextRead => &Schema::Object(&[
            ("bodyRef", false, Schema::Text(1, 4096)),
            ("cursor", true, Schema::Text(1, 4096)),
        ]),
        CodeMethod::StateAck => &Schema::Object(&[("revision", false, Schema::Revision)]),
        CodeMethod::Shutdown => &Schema::Object(&[("reason", true, Schema::Text(0, 200))]),
        CodeMethod::CodeSnapshot => &Schema::Object(&[]),
        CodeMethod::CodeProjectsPage => &Schema::Object(&[
            ("cursor", true, Schema::Text(1, 4096)),
            ("pageSize", true, Schema::Integer(1, 100)),
        ]),
        CodeMethod::CodeTasksPage => &Schema::Object(&[
            ("cursor", true, Schema::Text(1, 4096)),
            ("pageSize", true, Schema::Integer(1, 100)),
            ("projectId", true, Schema::Id),
            ("includeArchived", false, Schema::Bool),
        ]),
        CodeMethod::CodeTaskRead => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "section",
                false,
                Schema::Enum(
                    "[\"summary\",\"runtime\",\"queue\",\"activity\",\"review\",\"session\"]",
                ),
            ),
            ("cursor", true, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeProjectCreate => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Nullable(&Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ])),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("name", false, Schema::Text(1, 200)),
            ("goals", false, Schema::Text(0, 16000)),
            ("context", false, Schema::Text(0, 16000)),
        ]),
        CodeMethod::CodeProjectOpen => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Nullable(&Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ])),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectCapability", false, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeProjectSelect => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Nullable(&Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ])),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeTaskSelect => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Nullable(&Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ])),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeTaskCreate => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Nullable(&Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ])),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("request", false, Schema::Text(1, 16000)),
            (
                "mode",
                false,
                Schema::Enum("[\"manual\",\"muse\",\"demo\"]"),
            ),
            (
                "runOptions",
                true,
                Schema::Object(&[
                    ("model", true, Schema::Text(1, 200)),
                    (
                        "budget",
                        true,
                        Schema::Enum("[\"standard\",\"extended\",\"deep\"]"),
                    ),
                    (
                        "reasoning",
                        false,
                        Schema::Enum(
                            "[\"none\",\"minimal\",\"low\",\"medium\",\"high\",\"xhigh\",\"max\",\"ultra\"]",
                        ),
                    ),
                    (
                        "approval",
                        false,
                        Schema::Enum("[\"ask\",\"auto\",\"never\"]"),
                    ),
                ]),
            ),
        ]),
        CodeMethod::CodeTaskRename => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", true, Schema::Id),
            ("title", false, Schema::Text(1, 100)),
        ]),
        CodeMethod::CodeTaskFlags => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
            ("pinned", true, Schema::Bool),
            ("archived", true, Schema::Bool),
        ]),
        CodeMethod::CodeTaskDelete => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
            ("allowUnarchived", true, Schema::Bool),
        ]),
        CodeMethod::CodeSidebarMove => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("kind", false, Schema::Enum("[\"project\",\"chat\"]")),
            ("id", false, Schema::Id),
            (
                "section",
                false,
                Schema::Enum("[\"projects\",\"project\",\"pinned\",\"recents\"]"),
            ),
            ("projectId", true, Schema::Id),
            ("beforeId", true, Schema::Nullable(&Schema::Id)),
        ]),
        CodeMethod::CodeInstructionsSet => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("text", false, Schema::Text(0, 4000)),
        ]),
        CodeMethod::CodeMemoriesSet => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("text", false, Schema::Text(0, 1500)),
        ]),
        CodeMethod::CodeLessonPropose => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("messageId", false, Schema::Id),
            ("title", false, Schema::Text(1, 100)),
            ("text", false, Schema::Text(1, 1500)),
            ("applicability", false, Schema::Text(1, 200)),
        ]),
        CodeMethod::CodeLessonDecide => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("id", false, Schema::Id),
            (
                "decision",
                false,
                Schema::Enum("[\"accept\",\"reject\",\"revoke\"]"),
            ),
        ]),
        CodeMethod::CodeWorktreesRead => &Schema::Object(&[("projectId", false, Schema::Id)]),
        CodeMethod::CodeWorktreeCreate => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("branch", false, Schema::Text(1, 200)),
            ("base", false, Schema::Text(1, 200)),
        ]),
        CodeMethod::CodeWorktreeOpen => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeWorktreeRecover => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("id", false, Schema::Id),
            ("branch", false, Schema::Text(1, 200)),
        ]),
        CodeMethod::CodeWorktreeArchive => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeWorktreeRestore => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeWorktreeSetup => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("script", false, Schema::Text(1, 200)),
        ]),
        CodeMethod::CodeHistoryFind => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("query", false, Schema::Text(1, 1000)),
            (
                "cursor",
                true,
                Schema::Object(&[
                    ("messageId", false, Schema::Id),
                    ("offset", false, Schema::Integer(0, 9007199254740991)),
                ]),
            ),
            ("direction", false, Schema::Enum("[\"next\",\"previous\"]")),
        ]),
        CodeMethod::CodeChatsSearch => &Schema::Object(&[
            ("query", false, Schema::Text(0, 200)),
            ("includeArchived", false, Schema::Bool),
            ("cursor", true, Schema::Text(1, 4096)),
            ("pageSize", true, Schema::Integer(1, 100)),
        ]),
        CodeMethod::CodeContextInspect => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Nullable(&Schema::Id)),
            ("text", false, Schema::Text(0, 16000)),
            (
                "files",
                false,
                Schema::Array(
                    &Schema::Object(&[
                        ("path", false, Schema::Relative),
                        ("hash", false, Schema::Hash),
                    ]),
                    0,
                    100,
                ),
            ),
            (
                "annotations",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Id),
                        ("page", false, Schema::Text(1, 4000)),
                        (
                            "target",
                            false,
                            Schema::Object(&[
                                ("selector", false, Schema::Text(1, 4000)),
                                ("tag", false, Schema::Text(1, 100)),
                                ("title", false, Schema::Text(0, 4000)),
                                ("text", false, Schema::Text(0, 8000)),
                                (
                                    "rect",
                                    false,
                                    Schema::Object(&[
                                        ("x", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("y", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("width", false, Schema::Number(0.0, 10000000.0)),
                                        ("height", false, Schema::Number(0.0, 10000000.0)),
                                    ]),
                                ),
                                (
                                    "styles",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                        ),
                        ("note", false, Schema::Text(0, 4000)),
                        (
                            "styleChanges",
                            true,
                            Schema::Object(&[
                                ("color", true, Schema::Text(1, 200)),
                                ("backgroundColor", true, Schema::Text(1, 200)),
                                ("opacity", true, Schema::Text(1, 200)),
                                ("fontFamily", true, Schema::Text(1, 200)),
                                ("fontSize", true, Schema::Text(1, 200)),
                                ("fontWeight", true, Schema::Text(1, 200)),
                                ("lineHeight", true, Schema::Text(1, 200)),
                                ("letterSpacing", true, Schema::Text(1, 200)),
                                ("padding", true, Schema::Text(1, 200)),
                                ("margin", true, Schema::Text(1, 200)),
                                ("borderRadius", true, Schema::Text(1, 200)),
                                ("width", true, Schema::Text(1, 200)),
                                ("height", true, Schema::Text(1, 200)),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
        ]),
        CodeMethod::CodeContextRecentPrepare => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("count", false, Schema::Enum("[2,4,8]")),
        ]),
        CodeMethod::CodeContextRecentStage => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("digest", false, Schema::Hash),
        ]),
        CodeMethod::CodeContextRecentRemove => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
        ]),
        CodeMethod::CodeContextRecentPreference => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("enabled", false, Schema::Bool),
        ]),
        CodeMethod::CodeDraftSave => &Schema::Object(&[
            (
                "owner",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            ("expectedDraftRevision", false, Schema::Revision),
            ("text", false, Schema::Text(0, 16000)),
            ("mode", false, Schema::Enum("[\"chat\",\"plan\"]")),
            (
                "files",
                false,
                Schema::Array(
                    &Schema::Object(&[
                        ("path", false, Schema::Relative),
                        ("hash", false, Schema::Hash),
                    ]),
                    0,
                    100,
                ),
            ),
            (
                "images",
                false,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Hash),
                        ("name", false, Schema::Text(1, 255)),
                        (
                            "mime",
                            false,
                            Schema::Enum(
                                "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                            ),
                        ),
                        ("bytes", false, Schema::Integer(1, 20971520)),
                        (
                            "annotation",
                            true,
                            Schema::Object(&[
                                (
                                    "source",
                                    false,
                                    Schema::Object(&[
                                        ("id", false, Schema::Hash),
                                        ("name", false, Schema::Text(1, 255)),
                                        (
                                            "mime",
                                            false,
                                            Schema::Enum(
                                                "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                            ),
                                        ),
                                        ("bytes", false, Schema::Integer(1, 20971520)),
                                    ]),
                                ),
                                (
                                    "marks",
                                    false,
                                    Schema::Array(
                                        &Schema::Union(&[
                                            Schema::Object(&[
                                                ("kind", false, Schema::Enum("[\"comment\"]")),
                                                ("x", false, Schema::Number(0.0, 1.0)),
                                                ("y", false, Schema::Number(0.0, 1.0)),
                                                ("text", false, Schema::Text(1, 4000)),
                                            ]),
                                            Schema::Object(&[
                                                (
                                                    "kind",
                                                    false,
                                                    Schema::Enum("[\"pen\",\"arrow\",\"rect\"]"),
                                                ),
                                                ("color", false, Schema::Text(1, 30)),
                                                (
                                                    "points",
                                                    false,
                                                    Schema::Array(
                                                        &Schema::Object(&[
                                                            ("x", false, Schema::Number(0.0, 1.0)),
                                                            ("y", false, Schema::Number(0.0, 1.0)),
                                                        ]),
                                                        0,
                                                        1000,
                                                    ),
                                                ),
                                            ]),
                                        ]),
                                        0,
                                        100,
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
            (
                "annotations",
                false,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Id),
                        ("page", false, Schema::Text(1, 4000)),
                        (
                            "target",
                            false,
                            Schema::Object(&[
                                ("selector", false, Schema::Text(1, 4000)),
                                ("tag", false, Schema::Text(1, 100)),
                                ("title", false, Schema::Text(0, 4000)),
                                ("text", false, Schema::Text(0, 8000)),
                                (
                                    "rect",
                                    false,
                                    Schema::Object(&[
                                        ("x", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("y", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("width", false, Schema::Number(0.0, 10000000.0)),
                                        ("height", false, Schema::Number(0.0, 10000000.0)),
                                    ]),
                                ),
                                (
                                    "styles",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                        ),
                        ("note", false, Schema::Text(0, 4000)),
                        (
                            "styleChanges",
                            true,
                            Schema::Object(&[
                                ("color", true, Schema::Text(1, 200)),
                                ("backgroundColor", true, Schema::Text(1, 200)),
                                ("opacity", true, Schema::Text(1, 200)),
                                ("fontFamily", true, Schema::Text(1, 200)),
                                ("fontSize", true, Schema::Text(1, 200)),
                                ("fontWeight", true, Schema::Text(1, 200)),
                                ("lineHeight", true, Schema::Text(1, 200)),
                                ("letterSpacing", true, Schema::Text(1, 200)),
                                ("padding", true, Schema::Text(1, 200)),
                                ("margin", true, Schema::Text(1, 200)),
                                ("borderRadius", true, Schema::Text(1, 200)),
                                ("width", true, Schema::Text(1, 200)),
                                ("height", true, Schema::Text(1, 200)),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
        ]),
        CodeMethod::CodeDraftTransfer => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Nullable(&Schema::Id)),
            ("targetTaskId", false, Schema::Id),
            (
                "expected",
                false,
                Schema::Object(&[
                    ("text", false, Schema::Text(0, 16000)),
                    ("mode", false, Schema::Enum("[\"chat\",\"plan\"]")),
                    (
                        "files",
                        false,
                        Schema::Array(
                            &Schema::Object(&[
                                ("path", false, Schema::Relative),
                                ("hash", false, Schema::Hash),
                            ]),
                            0,
                            100,
                        ),
                    ),
                    (
                        "images",
                        true,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Hash),
                                ("name", false, Schema::Text(1, 255)),
                                (
                                    "mime",
                                    false,
                                    Schema::Enum(
                                        "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                    ),
                                ),
                                ("bytes", false, Schema::Integer(1, 20971520)),
                                (
                                    "annotation",
                                    true,
                                    Schema::Object(&[
                                        (
                                            "source",
                                            false,
                                            Schema::Object(&[
                                                ("id", false, Schema::Hash),
                                                ("name", false, Schema::Text(1, 255)),
                                                (
                                                    "mime",
                                                    false,
                                                    Schema::Enum(
                                                        "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                                    ),
                                                ),
                                                ("bytes", false, Schema::Integer(1, 20971520)),
                                            ]),
                                        ),
                                        (
                                            "marks",
                                            false,
                                            Schema::Array(
                                                &Schema::Union(&[
                                                    Schema::Object(&[
                                                        (
                                                            "kind",
                                                            false,
                                                            Schema::Enum("[\"comment\"]"),
                                                        ),
                                                        ("x", false, Schema::Number(0.0, 1.0)),
                                                        ("y", false, Schema::Number(0.0, 1.0)),
                                                        ("text", false, Schema::Text(1, 4000)),
                                                    ]),
                                                    Schema::Object(&[
                                                        (
                                                            "kind",
                                                            false,
                                                            Schema::Enum(
                                                                "[\"pen\",\"arrow\",\"rect\"]",
                                                            ),
                                                        ),
                                                        ("color", false, Schema::Text(1, 30)),
                                                        (
                                                            "points",
                                                            false,
                                                            Schema::Array(
                                                                &Schema::Object(&[
                                                                    (
                                                                        "x",
                                                                        false,
                                                                        Schema::Number(0.0, 1.0),
                                                                    ),
                                                                    (
                                                                        "y",
                                                                        false,
                                                                        Schema::Number(0.0, 1.0),
                                                                    ),
                                                                ]),
                                                                0,
                                                                1000,
                                                            ),
                                                        ),
                                                    ]),
                                                ]),
                                                0,
                                                100,
                                            ),
                                        ),
                                    ]),
                                ),
                            ]),
                            0,
                            20,
                        ),
                    ),
                    (
                        "annotations",
                        true,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Id),
                                ("page", false, Schema::Text(1, 4000)),
                                (
                                    "target",
                                    false,
                                    Schema::Object(&[
                                        ("selector", false, Schema::Text(1, 4000)),
                                        ("tag", false, Schema::Text(1, 100)),
                                        ("title", false, Schema::Text(0, 4000)),
                                        ("text", false, Schema::Text(0, 8000)),
                                        (
                                            "rect",
                                            false,
                                            Schema::Object(&[
                                                (
                                                    "x",
                                                    false,
                                                    Schema::Number(-10000000.0, 10000000.0),
                                                ),
                                                (
                                                    "y",
                                                    false,
                                                    Schema::Number(-10000000.0, 10000000.0),
                                                ),
                                                ("width", false, Schema::Number(0.0, 10000000.0)),
                                                ("height", false, Schema::Number(0.0, 10000000.0)),
                                            ]),
                                        ),
                                        (
                                            "styles",
                                            true,
                                            Schema::Object(&[
                                                ("color", true, Schema::Text(1, 200)),
                                                ("backgroundColor", true, Schema::Text(1, 200)),
                                                ("opacity", true, Schema::Text(1, 200)),
                                                ("fontFamily", true, Schema::Text(1, 200)),
                                                ("fontSize", true, Schema::Text(1, 200)),
                                                ("fontWeight", true, Schema::Text(1, 200)),
                                                ("lineHeight", true, Schema::Text(1, 200)),
                                                ("letterSpacing", true, Schema::Text(1, 200)),
                                                ("padding", true, Schema::Text(1, 200)),
                                                ("margin", true, Schema::Text(1, 200)),
                                                ("borderRadius", true, Schema::Text(1, 200)),
                                                ("width", true, Schema::Text(1, 200)),
                                                ("height", true, Schema::Text(1, 200)),
                                            ]),
                                        ),
                                    ]),
                                ),
                                ("note", false, Schema::Text(0, 4000)),
                                (
                                    "styleChanges",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                            0,
                            20,
                        ),
                    ),
                    ("updatedAt", true, Schema::Text(0, 40)),
                ]),
            ),
        ]),
        CodeMethod::CodePromptsRead => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Nullable(&Schema::Id)),
        ]),
        CodeMethod::CodePromptsPark => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Nullable(&Schema::Id)),
            (
                "expected",
                false,
                Schema::Object(&[
                    ("text", false, Schema::Text(0, 16000)),
                    ("mode", false, Schema::Enum("[\"chat\",\"plan\"]")),
                    (
                        "files",
                        false,
                        Schema::Array(
                            &Schema::Object(&[
                                ("path", false, Schema::Relative),
                                ("hash", false, Schema::Hash),
                            ]),
                            0,
                            100,
                        ),
                    ),
                    (
                        "images",
                        true,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Hash),
                                ("name", false, Schema::Text(1, 255)),
                                (
                                    "mime",
                                    false,
                                    Schema::Enum(
                                        "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                    ),
                                ),
                                ("bytes", false, Schema::Integer(1, 20971520)),
                                (
                                    "annotation",
                                    true,
                                    Schema::Object(&[
                                        (
                                            "source",
                                            false,
                                            Schema::Object(&[
                                                ("id", false, Schema::Hash),
                                                ("name", false, Schema::Text(1, 255)),
                                                (
                                                    "mime",
                                                    false,
                                                    Schema::Enum(
                                                        "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                                    ),
                                                ),
                                                ("bytes", false, Schema::Integer(1, 20971520)),
                                            ]),
                                        ),
                                        (
                                            "marks",
                                            false,
                                            Schema::Array(
                                                &Schema::Union(&[
                                                    Schema::Object(&[
                                                        (
                                                            "kind",
                                                            false,
                                                            Schema::Enum("[\"comment\"]"),
                                                        ),
                                                        ("x", false, Schema::Number(0.0, 1.0)),
                                                        ("y", false, Schema::Number(0.0, 1.0)),
                                                        ("text", false, Schema::Text(1, 4000)),
                                                    ]),
                                                    Schema::Object(&[
                                                        (
                                                            "kind",
                                                            false,
                                                            Schema::Enum(
                                                                "[\"pen\",\"arrow\",\"rect\"]",
                                                            ),
                                                        ),
                                                        ("color", false, Schema::Text(1, 30)),
                                                        (
                                                            "points",
                                                            false,
                                                            Schema::Array(
                                                                &Schema::Object(&[
                                                                    (
                                                                        "x",
                                                                        false,
                                                                        Schema::Number(0.0, 1.0),
                                                                    ),
                                                                    (
                                                                        "y",
                                                                        false,
                                                                        Schema::Number(0.0, 1.0),
                                                                    ),
                                                                ]),
                                                                0,
                                                                1000,
                                                            ),
                                                        ),
                                                    ]),
                                                ]),
                                                0,
                                                100,
                                            ),
                                        ),
                                    ]),
                                ),
                            ]),
                            0,
                            20,
                        ),
                    ),
                    (
                        "annotations",
                        true,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Id),
                                ("page", false, Schema::Text(1, 4000)),
                                (
                                    "target",
                                    false,
                                    Schema::Object(&[
                                        ("selector", false, Schema::Text(1, 4000)),
                                        ("tag", false, Schema::Text(1, 100)),
                                        ("title", false, Schema::Text(0, 4000)),
                                        ("text", false, Schema::Text(0, 8000)),
                                        (
                                            "rect",
                                            false,
                                            Schema::Object(&[
                                                (
                                                    "x",
                                                    false,
                                                    Schema::Number(-10000000.0, 10000000.0),
                                                ),
                                                (
                                                    "y",
                                                    false,
                                                    Schema::Number(-10000000.0, 10000000.0),
                                                ),
                                                ("width", false, Schema::Number(0.0, 10000000.0)),
                                                ("height", false, Schema::Number(0.0, 10000000.0)),
                                            ]),
                                        ),
                                        (
                                            "styles",
                                            true,
                                            Schema::Object(&[
                                                ("color", true, Schema::Text(1, 200)),
                                                ("backgroundColor", true, Schema::Text(1, 200)),
                                                ("opacity", true, Schema::Text(1, 200)),
                                                ("fontFamily", true, Schema::Text(1, 200)),
                                                ("fontSize", true, Schema::Text(1, 200)),
                                                ("fontWeight", true, Schema::Text(1, 200)),
                                                ("lineHeight", true, Schema::Text(1, 200)),
                                                ("letterSpacing", true, Schema::Text(1, 200)),
                                                ("padding", true, Schema::Text(1, 200)),
                                                ("margin", true, Schema::Text(1, 200)),
                                                ("borderRadius", true, Schema::Text(1, 200)),
                                                ("width", true, Schema::Text(1, 200)),
                                                ("height", true, Schema::Text(1, 200)),
                                            ]),
                                        ),
                                    ]),
                                ),
                                ("note", false, Schema::Text(0, 4000)),
                                (
                                    "styleChanges",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                            0,
                            20,
                        ),
                    ),
                    ("updatedAt", true, Schema::Text(0, 40)),
                ]),
            ),
        ]),
        CodeMethod::CodePromptsRestore => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Nullable(&Schema::Id)),
            ("id", false, Schema::Id),
            (
                "expected",
                false,
                Schema::Object(&[
                    ("text", false, Schema::Text(0, 16000)),
                    ("mode", false, Schema::Enum("[\"chat\",\"plan\"]")),
                    (
                        "files",
                        false,
                        Schema::Array(
                            &Schema::Object(&[
                                ("path", false, Schema::Relative),
                                ("hash", false, Schema::Hash),
                            ]),
                            0,
                            100,
                        ),
                    ),
                    (
                        "images",
                        true,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Hash),
                                ("name", false, Schema::Text(1, 255)),
                                (
                                    "mime",
                                    false,
                                    Schema::Enum(
                                        "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                    ),
                                ),
                                ("bytes", false, Schema::Integer(1, 20971520)),
                                (
                                    "annotation",
                                    true,
                                    Schema::Object(&[
                                        (
                                            "source",
                                            false,
                                            Schema::Object(&[
                                                ("id", false, Schema::Hash),
                                                ("name", false, Schema::Text(1, 255)),
                                                (
                                                    "mime",
                                                    false,
                                                    Schema::Enum(
                                                        "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                                    ),
                                                ),
                                                ("bytes", false, Schema::Integer(1, 20971520)),
                                            ]),
                                        ),
                                        (
                                            "marks",
                                            false,
                                            Schema::Array(
                                                &Schema::Union(&[
                                                    Schema::Object(&[
                                                        (
                                                            "kind",
                                                            false,
                                                            Schema::Enum("[\"comment\"]"),
                                                        ),
                                                        ("x", false, Schema::Number(0.0, 1.0)),
                                                        ("y", false, Schema::Number(0.0, 1.0)),
                                                        ("text", false, Schema::Text(1, 4000)),
                                                    ]),
                                                    Schema::Object(&[
                                                        (
                                                            "kind",
                                                            false,
                                                            Schema::Enum(
                                                                "[\"pen\",\"arrow\",\"rect\"]",
                                                            ),
                                                        ),
                                                        ("color", false, Schema::Text(1, 30)),
                                                        (
                                                            "points",
                                                            false,
                                                            Schema::Array(
                                                                &Schema::Object(&[
                                                                    (
                                                                        "x",
                                                                        false,
                                                                        Schema::Number(0.0, 1.0),
                                                                    ),
                                                                    (
                                                                        "y",
                                                                        false,
                                                                        Schema::Number(0.0, 1.0),
                                                                    ),
                                                                ]),
                                                                0,
                                                                1000,
                                                            ),
                                                        ),
                                                    ]),
                                                ]),
                                                0,
                                                100,
                                            ),
                                        ),
                                    ]),
                                ),
                            ]),
                            0,
                            20,
                        ),
                    ),
                    (
                        "annotations",
                        true,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Id),
                                ("page", false, Schema::Text(1, 4000)),
                                (
                                    "target",
                                    false,
                                    Schema::Object(&[
                                        ("selector", false, Schema::Text(1, 4000)),
                                        ("tag", false, Schema::Text(1, 100)),
                                        ("title", false, Schema::Text(0, 4000)),
                                        ("text", false, Schema::Text(0, 8000)),
                                        (
                                            "rect",
                                            false,
                                            Schema::Object(&[
                                                (
                                                    "x",
                                                    false,
                                                    Schema::Number(-10000000.0, 10000000.0),
                                                ),
                                                (
                                                    "y",
                                                    false,
                                                    Schema::Number(-10000000.0, 10000000.0),
                                                ),
                                                ("width", false, Schema::Number(0.0, 10000000.0)),
                                                ("height", false, Schema::Number(0.0, 10000000.0)),
                                            ]),
                                        ),
                                        (
                                            "styles",
                                            true,
                                            Schema::Object(&[
                                                ("color", true, Schema::Text(1, 200)),
                                                ("backgroundColor", true, Schema::Text(1, 200)),
                                                ("opacity", true, Schema::Text(1, 200)),
                                                ("fontFamily", true, Schema::Text(1, 200)),
                                                ("fontSize", true, Schema::Text(1, 200)),
                                                ("fontWeight", true, Schema::Text(1, 200)),
                                                ("lineHeight", true, Schema::Text(1, 200)),
                                                ("letterSpacing", true, Schema::Text(1, 200)),
                                                ("padding", true, Schema::Text(1, 200)),
                                                ("margin", true, Schema::Text(1, 200)),
                                                ("borderRadius", true, Schema::Text(1, 200)),
                                                ("width", true, Schema::Text(1, 200)),
                                                ("height", true, Schema::Text(1, 200)),
                                            ]),
                                        ),
                                    ]),
                                ),
                                ("note", false, Schema::Text(0, 4000)),
                                (
                                    "styleChanges",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                            0,
                            20,
                        ),
                    ),
                    ("updatedAt", true, Schema::Text(0, 40)),
                ]),
            ),
        ]),
        CodeMethod::CodePromptsRemove => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Nullable(&Schema::Id)),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeImageImport => &Schema::Object(&[
            (
                "owner",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            ("assetCapability", false, Schema::Text(1, 4096)),
            ("name", false, Schema::Text(1, 255)),
        ]),
        CodeMethod::CodeImageRead => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            (
                "image",
                false,
                Schema::Object(&[
                    ("id", false, Schema::Hash),
                    ("name", false, Schema::Text(1, 255)),
                    (
                        "mime",
                        false,
                        Schema::Enum("[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]"),
                    ),
                    ("bytes", false, Schema::Integer(1, 20971520)),
                    (
                        "annotation",
                        true,
                        Schema::Object(&[
                            (
                                "source",
                                false,
                                Schema::Object(&[
                                    ("id", false, Schema::Hash),
                                    ("name", false, Schema::Text(1, 255)),
                                    (
                                        "mime",
                                        false,
                                        Schema::Enum(
                                            "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                        ),
                                    ),
                                    ("bytes", false, Schema::Integer(1, 20971520)),
                                ]),
                            ),
                            (
                                "marks",
                                false,
                                Schema::Array(
                                    &Schema::Union(&[
                                        Schema::Object(&[
                                            ("kind", false, Schema::Enum("[\"comment\"]")),
                                            ("x", false, Schema::Number(0.0, 1.0)),
                                            ("y", false, Schema::Number(0.0, 1.0)),
                                            ("text", false, Schema::Text(1, 4000)),
                                        ]),
                                        Schema::Object(&[
                                            (
                                                "kind",
                                                false,
                                                Schema::Enum("[\"pen\",\"arrow\",\"rect\"]"),
                                            ),
                                            ("color", false, Schema::Text(1, 30)),
                                            (
                                                "points",
                                                false,
                                                Schema::Array(
                                                    &Schema::Object(&[
                                                        ("x", false, Schema::Number(0.0, 1.0)),
                                                        ("y", false, Schema::Number(0.0, 1.0)),
                                                    ]),
                                                    0,
                                                    1000,
                                                ),
                                            ),
                                        ]),
                                    ]),
                                    0,
                                    100,
                                ),
                            ),
                        ]),
                    ),
                ]),
            ),
            ("cursor", true, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeImportPrepare => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("sourceCapability", false, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeImportRead => &Schema::Object(&[
            ("token", false, Schema::Text(1, 4096)),
            ("id", false, Schema::Id),
            ("before", true, Schema::Id),
            ("messageId", true, Schema::Id),
            ("offset", true, Schema::Integer(0, 9007199254740991)),
            ("limit", true, Schema::Integer(1, 20)),
        ]),
        CodeMethod::CodeImportSearch => &Schema::Object(&[
            ("token", false, Schema::Text(1, 4096)),
            ("query", false, Schema::Text(0, 200)),
            ("cursor", true, Schema::Text(1, 4096)),
            ("pageSize", true, Schema::Integer(1, 100)),
        ]),
        CodeMethod::CodeImportConfirm => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("token", false, Schema::Text(1, 4096)),
            ("ids", false, Schema::Array(&Schema::Id, 0, 100)),
        ]),
        CodeMethod::CodeImportDiscard => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("token", false, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeImportRemove => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeReviewDiff => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("path", false, Schema::Relative),
            ("revision", false, Schema::Text(1, 4096)),
            ("beforeHash", false, Schema::Nullable(&Schema::Hash)),
            ("afterHash", false, Schema::Nullable(&Schema::Hash)),
            ("checkpointId", true, Schema::Id),
        ]),
        CodeMethod::CodeReviewFile => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("scope", false, Schema::Enum("[\"run\",\"all\"]")),
            ("runId", true, Schema::Id),
        ]),
        CodeMethod::CodeReviewFilePage => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("scope", false, Schema::Enum("[\"run\",\"all\",\"checkpoint\"]")),
            ("runId", true, Schema::Id),
            ("checkpointId", true, Schema::Id),
            ("path", false, Schema::Relative),
            ("revision", false, Schema::Text(1, 4096)),
            ("cursor", true, Schema::Text(1, 4096)),
            ("limit", true, Schema::Integer(1, 100)),
        ]),
        CodeMethod::CodeReviewCheckpoint => {
            &Schema::Object(&[("taskId", false, Schema::Id), ("id", false, Schema::Id)])
        }
        CodeMethod::CodeReviewRun => {
            &Schema::Object(&[("taskId", false, Schema::Id), ("runId", false, Schema::Id)])
        }
        CodeMethod::CodeReviewFeedback => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("runId", false, Schema::Id),
            ("revision", false, Schema::Text(1, 4096)),
            ("path", false, Schema::Relative),
            ("side", false, Schema::Enum("[\"before\",\"after\"]")),
            ("start", false, Schema::Integer(1, 9007199254740991)),
            ("end", false, Schema::Integer(1, 9007199254740991)),
            ("note", false, Schema::Text(1, 4000)),
        ]),
        CodeMethod::CodeOutputRead => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("id", true, Schema::Id),
            ("offset", true, Schema::Integer(0, 9007199254740991)),
            ("query", true, Schema::Text(0, 1000)),
        ]),
        CodeMethod::CodeSourceNavigate => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            (
                "operation",
                false,
                Schema::Enum("[\"definition\",\"references\",\"implementation\",\"hover\"]"),
            ),
            ("path", false, Schema::Relative),
            ("line", false, Schema::Integer(1, 9007199254740991)),
            ("column", false, Schema::Integer(1, 9007199254740991)),
        ]),
        CodeMethod::CodePlanUpdate => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("plan", false, Schema::Text(0, 16000)),
            (
                "criteria",
                false,
                Schema::Array(&Schema::Text(1, 1000), 0, 20),
            ),
        ]),
        CodeMethod::CodePlanApprove => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeReviewMark => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("runId", false, Schema::Id),
            ("revision", false, Schema::Text(1, 4096)),
            ("path", false, Schema::Relative),
            ("reviewed", false, Schema::Bool),
        ]),
        CodeMethod::CodeReviewAccept => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("revision", false, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeCheckpointRestore => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            ("revision", false, Schema::Text(1, 4096)),
            ("paths", false, Schema::Array(&Schema::Relative, 0, 100)),
        ]),
        CodeMethod::CodeActionsRead => &Schema::Object(&[
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
        ]),
        CodeMethod::CodeActionsSave => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("revision", false, Schema::Text(1, 4096)),
            (
                "definition",
                false,
                Schema::Object(&[
                    ("id", false, Schema::Text(1, 80)),
                    ("name", false, Schema::Text(1, 80)),
                    ("cwd", false, Schema::Relative),
                    (
                        "commands",
                        false,
                        Schema::Object(&[
                            ("win32", true, Schema::Text(1, 4000)),
                            ("darwin", true, Schema::Text(1, 4000)),
                            ("linux", true, Schema::Text(1, 4000)),
                        ]),
                    ),
                    ("timeoutSeconds", false, Schema::Integer(1, 600)),
                ]),
            ),
        ]),
        CodeMethod::CodeActionsRun => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("revision", false, Schema::Text(1, 4096)),
            ("actionId", false, Schema::Id),
        ]),
        CodeMethod::CodeValidationSave => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("projectId", false, Schema::Id),
            (
                "scripts",
                false,
                Schema::Array(&Schema::Text(1, 200), 0, 100),
            ),
        ]),
        CodeMethod::CodeValidationRun => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeCheckRun => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("script", false, Schema::Text(1, 200)),
        ]),
        CodeMethod::CodeCheckCancel => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodePreviewStart => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("script", false, Schema::Text(1, 200)),
        ]),
        CodeMethod::CodePreviewStop => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodePreviewInspect => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("revision", false, Schema::Text(1, 4096)),
            ("viewerLeaseId", true, Schema::Text(1, 128)),
        ]),
        CodeMethod::CodeRuntimeConnect => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("binaryCapability", true, Schema::Text(1, 4096)),
            ("transport", false, Schema::Enum("[\"exec\",\"msp\"]")),
            ("fullAccess", false, Schema::Bool),
            ("workspaceTools", true, Schema::Bool),
            (
                "workspaceToolset",
                true,
                Schema::Enum("[\"navigation-v1\",\"analysis-v1\"]"),
            ),
            (
                "toolDiscovery",
                true,
                Schema::Object(&[
                    ("reviewed", false, Schema::Enum("[true]")),
                    (
                        "sources",
                        false,
                        Schema::Array(
                            &Schema::Object(&[
                                ("id", false, Schema::Id),
                                ("revision", false, Schema::Text(1, 4096)),
                                ("authBindingRevision", true, Schema::Text(1, 4096)),
                            ]),
                            0,
                            100,
                        ),
                    ),
                ]),
            ),
        ]),
        CodeMethod::CodeRuntimeDisconnect => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeRuntimeAccess => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("fullAccess", false, Schema::Bool),
        ]),
        CodeMethod::CodeRuntimeOptions => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            (
                "runOptions",
                false,
                Schema::Object(&[
                    ("model", true, Schema::Text(1, 200)),
                    (
                        "budget",
                        true,
                        Schema::Enum("[\"standard\",\"extended\",\"deep\"]"),
                    ),
                    (
                        "reasoning",
                        false,
                        Schema::Enum(
                            "[\"none\",\"minimal\",\"low\",\"medium\",\"high\",\"xhigh\",\"max\",\"ultra\"]",
                        ),
                    ),
                    (
                        "approval",
                        false,
                        Schema::Enum("[\"ask\",\"auto\",\"never\"]"),
                    ),
                ]),
            ),
        ]),
        CodeMethod::CodeRuntimeModels => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeMessageSend => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("text", false, Schema::Text(0, 16000)),
            ("mode", true, Schema::Enum("[\"chat\",\"plan\"]")),
            (
                "files",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("path", false, Schema::Relative),
                        ("hash", false, Schema::Hash),
                    ]),
                    0,
                    100,
                ),
            ),
            (
                "images",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Hash),
                        ("name", false, Schema::Text(1, 255)),
                        (
                            "mime",
                            false,
                            Schema::Enum(
                                "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                            ),
                        ),
                        ("bytes", false, Schema::Integer(1, 20971520)),
                        (
                            "annotation",
                            true,
                            Schema::Object(&[
                                (
                                    "source",
                                    false,
                                    Schema::Object(&[
                                        ("id", false, Schema::Hash),
                                        ("name", false, Schema::Text(1, 255)),
                                        (
                                            "mime",
                                            false,
                                            Schema::Enum(
                                                "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                            ),
                                        ),
                                        ("bytes", false, Schema::Integer(1, 20971520)),
                                    ]),
                                ),
                                (
                                    "marks",
                                    false,
                                    Schema::Array(
                                        &Schema::Union(&[
                                            Schema::Object(&[
                                                ("kind", false, Schema::Enum("[\"comment\"]")),
                                                ("x", false, Schema::Number(0.0, 1.0)),
                                                ("y", false, Schema::Number(0.0, 1.0)),
                                                ("text", false, Schema::Text(1, 4000)),
                                            ]),
                                            Schema::Object(&[
                                                (
                                                    "kind",
                                                    false,
                                                    Schema::Enum("[\"pen\",\"arrow\",\"rect\"]"),
                                                ),
                                                ("color", false, Schema::Text(1, 30)),
                                                (
                                                    "points",
                                                    false,
                                                    Schema::Array(
                                                        &Schema::Object(&[
                                                            ("x", false, Schema::Number(0.0, 1.0)),
                                                            ("y", false, Schema::Number(0.0, 1.0)),
                                                        ]),
                                                        0,
                                                        1000,
                                                    ),
                                                ),
                                            ]),
                                        ]),
                                        0,
                                        100,
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
            (
                "annotations",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Id),
                        ("page", false, Schema::Text(1, 4000)),
                        (
                            "target",
                            false,
                            Schema::Object(&[
                                ("selector", false, Schema::Text(1, 4000)),
                                ("tag", false, Schema::Text(1, 100)),
                                ("title", false, Schema::Text(0, 4000)),
                                ("text", false, Schema::Text(0, 8000)),
                                (
                                    "rect",
                                    false,
                                    Schema::Object(&[
                                        ("x", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("y", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("width", false, Schema::Number(0.0, 10000000.0)),
                                        ("height", false, Schema::Number(0.0, 10000000.0)),
                                    ]),
                                ),
                                (
                                    "styles",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                        ),
                        ("note", false, Schema::Text(0, 4000)),
                        (
                            "styleChanges",
                            true,
                            Schema::Object(&[
                                ("color", true, Schema::Text(1, 200)),
                                ("backgroundColor", true, Schema::Text(1, 200)),
                                ("opacity", true, Schema::Text(1, 200)),
                                ("fontFamily", true, Schema::Text(1, 200)),
                                ("fontSize", true, Schema::Text(1, 200)),
                                ("fontWeight", true, Schema::Text(1, 200)),
                                ("lineHeight", true, Schema::Text(1, 200)),
                                ("letterSpacing", true, Schema::Text(1, 200)),
                                ("padding", true, Schema::Text(1, 200)),
                                ("margin", true, Schema::Text(1, 200)),
                                ("borderRadius", true, Schema::Text(1, 200)),
                                ("width", true, Schema::Text(1, 200)),
                                ("height", true, Schema::Text(1, 200)),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
        ]),
        CodeMethod::CodeRuntimeApproval => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("sessionId", false, Schema::Id),
            ("approvalId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
            ("decisionToken", false, Schema::Text(1, 4096)),
        ]),
        CodeMethod::CodeRuntimeInput => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("userInputId", false, Schema::Id),
            ("turnId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
            (
                "operation",
                false,
                Schema::Enum("[\"answer\",\"cancel\",\"engage\"]"),
            ),
            (
                "answers",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("questionId", false, Schema::Id),
                        ("selectedLabel", true, Schema::Text(0, 1000)),
                        (
                            "selectedLabels",
                            true,
                            Schema::Array(&Schema::Text(0, 1000), 0, 100),
                        ),
                        ("freeText", true, Schema::Text(0, 16000)),
                    ]),
                    0,
                    100,
                ),
            ),
        ]),
        CodeMethod::CodeQueueAdd => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("text", false, Schema::Text(0, 16000)),
            ("mode", true, Schema::Enum("[\"chat\",\"plan\"]")),
            (
                "files",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("path", false, Schema::Relative),
                        ("hash", false, Schema::Hash),
                    ]),
                    0,
                    100,
                ),
            ),
            (
                "images",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Hash),
                        ("name", false, Schema::Text(1, 255)),
                        (
                            "mime",
                            false,
                            Schema::Enum(
                                "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                            ),
                        ),
                        ("bytes", false, Schema::Integer(1, 20971520)),
                        (
                            "annotation",
                            true,
                            Schema::Object(&[
                                (
                                    "source",
                                    false,
                                    Schema::Object(&[
                                        ("id", false, Schema::Hash),
                                        ("name", false, Schema::Text(1, 255)),
                                        (
                                            "mime",
                                            false,
                                            Schema::Enum(
                                                "[\"image/png\",\"image/jpeg\",\"image/webp\",\"image/gif\"]",
                                            ),
                                        ),
                                        ("bytes", false, Schema::Integer(1, 20971520)),
                                    ]),
                                ),
                                (
                                    "marks",
                                    false,
                                    Schema::Array(
                                        &Schema::Union(&[
                                            Schema::Object(&[
                                                ("kind", false, Schema::Enum("[\"comment\"]")),
                                                ("x", false, Schema::Number(0.0, 1.0)),
                                                ("y", false, Schema::Number(0.0, 1.0)),
                                                ("text", false, Schema::Text(1, 4000)),
                                            ]),
                                            Schema::Object(&[
                                                (
                                                    "kind",
                                                    false,
                                                    Schema::Enum("[\"pen\",\"arrow\",\"rect\"]"),
                                                ),
                                                ("color", false, Schema::Text(1, 30)),
                                                (
                                                    "points",
                                                    false,
                                                    Schema::Array(
                                                        &Schema::Object(&[
                                                            ("x", false, Schema::Number(0.0, 1.0)),
                                                            ("y", false, Schema::Number(0.0, 1.0)),
                                                        ]),
                                                        0,
                                                        1000,
                                                    ),
                                                ),
                                            ]),
                                        ]),
                                        0,
                                        100,
                                    ),
                                ),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
            (
                "annotations",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Id),
                        ("page", false, Schema::Text(1, 4000)),
                        (
                            "target",
                            false,
                            Schema::Object(&[
                                ("selector", false, Schema::Text(1, 4000)),
                                ("tag", false, Schema::Text(1, 100)),
                                ("title", false, Schema::Text(0, 4000)),
                                ("text", false, Schema::Text(0, 8000)),
                                (
                                    "rect",
                                    false,
                                    Schema::Object(&[
                                        ("x", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("y", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("width", false, Schema::Number(0.0, 10000000.0)),
                                        ("height", false, Schema::Number(0.0, 10000000.0)),
                                    ]),
                                ),
                                (
                                    "styles",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                        ),
                        ("note", false, Schema::Text(0, 4000)),
                        (
                            "styleChanges",
                            true,
                            Schema::Object(&[
                                ("color", true, Schema::Text(1, 200)),
                                ("backgroundColor", true, Schema::Text(1, 200)),
                                ("opacity", true, Schema::Text(1, 200)),
                                ("fontFamily", true, Schema::Text(1, 200)),
                                ("fontSize", true, Schema::Text(1, 200)),
                                ("fontWeight", true, Schema::Text(1, 200)),
                                ("lineHeight", true, Schema::Text(1, 200)),
                                ("letterSpacing", true, Schema::Text(1, 200)),
                                ("padding", true, Schema::Text(1, 200)),
                                ("margin", true, Schema::Text(1, 200)),
                                ("borderRadius", true, Schema::Text(1, 200)),
                                ("width", true, Schema::Text(1, 200)),
                                ("height", true, Schema::Text(1, 200)),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
            (
                "runOptions",
                true,
                Schema::Object(&[
                    ("model", true, Schema::Text(1, 200)),
                    (
                        "budget",
                        true,
                        Schema::Enum("[\"standard\",\"extended\",\"deep\"]"),
                    ),
                    (
                        "reasoning",
                        false,
                        Schema::Enum(
                            "[\"none\",\"minimal\",\"low\",\"medium\",\"high\",\"xhigh\",\"max\",\"ultra\"]",
                        ),
                    ),
                    (
                        "approval",
                        false,
                        Schema::Enum("[\"ask\",\"auto\",\"never\"]"),
                    ),
                ]),
            ),
        ]),
        CodeMethod::CodeQueueMove => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            ("beforeId", false, Schema::Nullable(&Schema::Id)),
        ]),
        CodeMethod::CodeQueueBeginEdit => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            (
                "expectedRevision",
                false,
                Schema::Integer(0, 9007199254740991),
            ),
        ]),
        CodeMethod::CodeQueueEdit => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            (
                "expectedRevision",
                false,
                Schema::Integer(0, 9007199254740991),
            ),
            ("text", false, Schema::Text(0, 16000)),
            ("mode", false, Schema::Enum("[\"chat\",\"plan\"]")),
            (
                "annotations",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Id),
                        ("page", false, Schema::Text(1, 4000)),
                        (
                            "target",
                            false,
                            Schema::Object(&[
                                ("selector", false, Schema::Text(1, 4000)),
                                ("tag", false, Schema::Text(1, 100)),
                                ("title", false, Schema::Text(0, 4000)),
                                ("text", false, Schema::Text(0, 8000)),
                                (
                                    "rect",
                                    false,
                                    Schema::Object(&[
                                        ("x", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("y", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("width", false, Schema::Number(0.0, 10000000.0)),
                                        ("height", false, Schema::Number(0.0, 10000000.0)),
                                    ]),
                                ),
                                (
                                    "styles",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                        ),
                        ("note", false, Schema::Text(0, 4000)),
                        (
                            "styleChanges",
                            true,
                            Schema::Object(&[
                                ("color", true, Schema::Text(1, 200)),
                                ("backgroundColor", true, Schema::Text(1, 200)),
                                ("opacity", true, Schema::Text(1, 200)),
                                ("fontFamily", true, Schema::Text(1, 200)),
                                ("fontSize", true, Schema::Text(1, 200)),
                                ("fontWeight", true, Schema::Text(1, 200)),
                                ("lineHeight", true, Schema::Text(1, 200)),
                                ("letterSpacing", true, Schema::Text(1, 200)),
                                ("padding", true, Schema::Text(1, 200)),
                                ("margin", true, Schema::Text(1, 200)),
                                ("borderRadius", true, Schema::Text(1, 200)),
                                ("width", true, Schema::Text(1, 200)),
                                ("height", true, Schema::Text(1, 200)),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
        ]),
        CodeMethod::CodeQueueSend => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            (
                "expectedRevision",
                false,
                Schema::Integer(0, 9007199254740991),
            ),
        ]),
        CodeMethod::CodeQueueSteer => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            (
                "expectedRevision",
                false,
                Schema::Integer(0, 9007199254740991),
            ),
            ("expectedTurnId", false, Schema::Id),
        ]),
        CodeMethod::CodeQueueRemove => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
            ("taskId", true, Schema::Id),
            (
                "expectedRevision",
                true,
                Schema::Integer(0, 9007199254740991),
            ),
        ]),
        CodeMethod::CodeQueuePause => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeQueueResume => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeQueueEnabled => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("enabled", false, Schema::Bool),
        ]),
        CodeMethod::CodeMessageSteer => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("expectedTurnId", false, Schema::Id),
            ("text", false, Schema::Text(0, 16000)),
            (
                "annotations",
                true,
                Schema::Array(
                    &Schema::Object(&[
                        ("id", false, Schema::Id),
                        ("page", false, Schema::Text(1, 4000)),
                        (
                            "target",
                            false,
                            Schema::Object(&[
                                ("selector", false, Schema::Text(1, 4000)),
                                ("tag", false, Schema::Text(1, 100)),
                                ("title", false, Schema::Text(0, 4000)),
                                ("text", false, Schema::Text(0, 8000)),
                                (
                                    "rect",
                                    false,
                                    Schema::Object(&[
                                        ("x", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("y", false, Schema::Number(-10000000.0, 10000000.0)),
                                        ("width", false, Schema::Number(0.0, 10000000.0)),
                                        ("height", false, Schema::Number(0.0, 10000000.0)),
                                    ]),
                                ),
                                (
                                    "styles",
                                    true,
                                    Schema::Object(&[
                                        ("color", true, Schema::Text(1, 200)),
                                        ("backgroundColor", true, Schema::Text(1, 200)),
                                        ("opacity", true, Schema::Text(1, 200)),
                                        ("fontFamily", true, Schema::Text(1, 200)),
                                        ("fontSize", true, Schema::Text(1, 200)),
                                        ("fontWeight", true, Schema::Text(1, 200)),
                                        ("lineHeight", true, Schema::Text(1, 200)),
                                        ("letterSpacing", true, Schema::Text(1, 200)),
                                        ("padding", true, Schema::Text(1, 200)),
                                        ("margin", true, Schema::Text(1, 200)),
                                        ("borderRadius", true, Schema::Text(1, 200)),
                                        ("width", true, Schema::Text(1, 200)),
                                        ("height", true, Schema::Text(1, 200)),
                                    ]),
                                ),
                            ]),
                        ),
                        ("note", false, Schema::Text(0, 4000)),
                        (
                            "styleChanges",
                            true,
                            Schema::Object(&[
                                ("color", true, Schema::Text(1, 200)),
                                ("backgroundColor", true, Schema::Text(1, 200)),
                                ("opacity", true, Schema::Text(1, 200)),
                                ("fontFamily", true, Schema::Text(1, 200)),
                                ("fontSize", true, Schema::Text(1, 200)),
                                ("fontWeight", true, Schema::Text(1, 200)),
                                ("lineHeight", true, Schema::Text(1, 200)),
                                ("letterSpacing", true, Schema::Text(1, 200)),
                                ("padding", true, Schema::Text(1, 200)),
                                ("margin", true, Schema::Text(1, 200)),
                                ("borderRadius", true, Schema::Text(1, 200)),
                                ("width", true, Schema::Text(1, 200)),
                                ("height", true, Schema::Text(1, 200)),
                            ]),
                        ),
                    ]),
                    0,
                    20,
                ),
            ),
        ]),
        CodeMethod::CodeChatFork => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", true, Schema::Id),
            ("messageId", true, Schema::Id),
        ]),
        CodeMethod::CodeChatSide => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("text", true, Schema::Text(0, 16000)),
        ]),
        CodeMethod::CodeQueueSide => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            (
                "expectedRevision",
                false,
                Schema::Integer(0, 9007199254740991),
            ),
        ]),
        CodeMethod::CodeWorkflowSave => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            (
                "workflow",
                false,
                Schema::Object(&[
                    ("id", false, Schema::Text(1, 100)),
                    ("title", false, Schema::Text(1, 100)),
                    ("scope", false, Schema::Array(&Schema::Relative, 0, 20)),
                    ("checks", false, Schema::Array(&Schema::Text(1, 500), 1, 10)),
                    (
                        "phases",
                        false,
                        Schema::Array(
                            &Schema::Object(&[
                                (
                                    "requiredChecks",
                                    true,
                                    Schema::Array(&Schema::Text(1, 80), 1, 10),
                                ),
                                ("title", false, Schema::Text(1, 100)),
                                ("instructions", false, Schema::Text(1, 3000)),
                                (
                                    "budget",
                                    false,
                                    Schema::Enum("[\"standard\",\"extended\",\"deep\"]"),
                                ),
                            ]),
                            1,
                            4,
                        ),
                    ),
                ]),
            ),
        ]),
        CodeMethod::CodeWorkflowDelete => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
        ]),
        CodeMethod::CodeWorkflowQueue => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
            ("taskId", false, Schema::Id),
            ("workflowId", false, Schema::Id),
            ("objective", false, Schema::Text(1, 3000)),
        ]),
        CodeMethod::CodeContextHandoff => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("id", false, Schema::Id),
            ("sourceTaskId", false, Schema::Id),
            ("targetTaskId", false, Schema::Id),
            ("text", false, Schema::Text(0, 16000)),
            (
                "files",
                false,
                Schema::Array(
                    &Schema::Object(&[
                        ("path", false, Schema::Relative),
                        ("hash", false, Schema::Hash),
                    ]),
                    0,
                    100,
                ),
            ),
        ]),
        CodeMethod::CodeGoalSet => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("objective", false, Schema::Text(1, 1000)),
            ("status", false, Schema::Enum("[\"active\",\"paused\"]")),
        ]),
        CodeMethod::CodeGoalContinue => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("maxRounds", false, Schema::Integer(1, 8)),
            ("minutes", false, Schema::Integer(1, 60)),
        ]),
        CodeMethod::CodeGoalPause => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeReviewerCreate => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("parentTaskId", false, Schema::Id),
            ("projectId", false, Schema::Id),
            (
                "role",
                false,
                Schema::Enum("[\"correctness\",\"tests\",\"investigator\"]"),
            ),
            ("question", false, Schema::Text(1, 2000)),
        ]),
        CodeMethod::CodeReviewerIntegrate => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
        ]),
        CodeMethod::CodeReviewerCancel => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeChildInspect => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildSend => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
            ("body", false, Schema::Text(1, 8000)),
        ]),
        CodeMethod::CodeChildFollowup => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
            ("body", false, Schema::Text(1, 8000)),
        ]),
        CodeMethod::CodeChildInterrupt => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildStop => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildResume => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildReopen => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildClose => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildReadResult => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildRetry => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
            ("childId", false, Schema::Id),
            ("attempt", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeChildSkip => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("itemId", false, Schema::Id),
            ("revision", false, Schema::Integer(0, 9007199254740991)),
            ("childId", false, Schema::Id),
            ("attempt", false, Schema::Integer(0, 9007199254740991)),
        ]),
        CodeMethod::CodeSessionCompact => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
            ("turnId", false, Schema::Id),
        ]),
        CodeMethod::CodeSessionRecover => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("choice", false, Schema::Enum("[\"continue\",\"fresh\"]")),
        ]),
        CodeMethod::CodeWorkStop => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("taskId", false, Schema::Id),
            ("id", false, Schema::Id),
            ("controlId", false, Schema::Id),
        ]),
        CodeMethod::CodeMcpRead => &Schema::Object(&[
            ("taskId", false, Schema::Id),
            ("sessionId", false, Schema::Id),
        ]),
        CodeMethod::CodeDiscoveryInspect => &Schema::Object(&[("taskId", false, Schema::Id)]),
        CodeMethod::CodeActivityRead => &Schema::Object(&[
            ("cursor", true, Schema::Text(1, 4096)),
            ("pageSize", true, Schema::Integer(1, 100)),
        ]),
        CodeMethod::CodeActivityMark => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
            ("ids", false, Schema::Array(&Schema::Id, 0, 100)),
            ("read", false, Schema::Bool),
        ]),
        CodeMethod::CodeRefresh => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
        CodeMethod::CodeErrorClear => &Schema::Object(&[
            (
                "target",
                false,
                Schema::Object(&[
                    ("projectId", false, Schema::Id),
                    ("taskId", false, Schema::Nullable(&Schema::Id)),
                ]),
            ),
            (
                "expected",
                false,
                Schema::Object(&[("selection", false, Schema::Text(1, 4096))]),
            ),
        ]),
    }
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
    let method: CodeMethod = serde_json::from_value(o.get("method").cloned().ok_or_else(invalid)?)
        .map_err(|_| invalid())?;
    let p = o.get("params").ok_or_else(invalid)?;
    if !valid_schema(schema_for(method), p)
        || serde_json::to_vec(value).map_err(|_| invalid())?.len() > MAX_FRAME_BYTES
    {
        return Err(invalid());
    }
    if let Some(target) = p.get("target").filter(|v| !v.is_null()) {
        if p.get("projectId")
            .is_some_and(|id| Some(id) != target.get("projectId"))
            && !matches!(
                method,
                CodeMethod::CodeSidebarMove | CodeMethod::CodeReviewerCreate
            )
        {
            return Err(invalid());
        }
        if p.get("taskId")
            .is_some_and(|id| Some(id) != target.get("taskId"))
            && method != CodeMethod::CodeReviewerIntegrate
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

// RESPONSE DTOS

pub type Target = CodeTaskReadParamsTarget;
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
pub enum CodeData<T> {
    Reference(ContentRef),
    Inline(T),
}
pub type CodeText = CodeData<String>;
pub type CodeList<T> = CodeData<Vec<T>>;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodePage<T> {
    pub items: Vec<CodeData<T>>,
    pub next_cursor: Option<String>,
}
macro_rules! dto {($name:ident {$($field:ident:$ty:ty),*$(,)?})=>{#[derive(Debug,Clone,Serialize,Deserialize)] #[serde(rename_all="camelCase",deny_unknown_fields)] pub struct $name {$(pub $field:$ty),*}};}
dto!(CodeAvailability {available:bool,reason:Option<String>});
dto!(CodeCapabilities {fixture:bool,real_providers:bool,methods:Vec<CodeMethod>,availability:BTreeMap<CodeMethod,CodeAvailability>});
dto!(CodeHello {protocol:u8,generation:String,methods:Vec<CodeMethod>,capabilities:CodeCapabilities});
dto!(CodeScript {
    name: String,
    command: CodeText
});
dto!(CodeLesson {id:String,title:CodeText,text:CodeText,applicability:CodeText,status:String,source_task_id:Option<String>,source_message_id:Option<String>,created_at:Option<String>,updated_at:Option<String>});
dto!(CodeProject {id:String,name:String,demo:Option<bool>,branch:Option<String>,repository_url:Option<String>,instructions:Option<CodeText>,validation_scripts:Option<CodeList<String>>,scripts:CodeList<CodeScript>,lessons:CodeList<CodeLesson>});
dto!(CodeTask {id:String,project_id:String,title:String,mode:Option<String>,created_at:Option<String>,updated_at:Option<String>,accepted_revision:Option<String>,pinned:Option<bool>,archived:Option<bool>,archived_at:Option<String>,runtime_busy:Option<bool>,runtime_status:Option<String>,runtime_complete:Option<bool>});
dto!(CodeWorkflowPhase {title:String,instructions:CodeText,budget:String,required_checks:Option<CodeList<String>>});
dto!(CodeWorkflow {id:String,title:String,scope:CodeList<String>,checks:CodeList<CodeText>,phases:CodeList<CodeWorkflowPhase>});
dto!(CodeSnapshot {revision:Revision,selection:String,active:Option<Target>,projects:CodePage<CodeProject>,tasks:CodePage<CodeTask>,memories:CodeText,workflows:CodeList<CodeWorkflow>,capabilities:CodeCapabilities});
dto!(CodeFileRef {
    path: String,
    hash: String
});
dto!(CodeImageBase {
    id: String,
    name: String,
    mime: String,
    bytes: u64
});
dto!(CodePoint { x: f64, y: f64 });
dto!(CodeImageMark {kind:String,x:Option<f64>,y:Option<f64>,text:Option<CodeText>,color:Option<String>,points:Option<CodeList<CodePoint>>});
dto!(CodeImageAnnotation {source:CodeImageBase,marks:CodeList<CodeImageMark>});
dto!(CodeImage {id:String,name:String,mime:String,bytes:u64,annotation:Option<CodeImageAnnotation>});
dto!(CodeStyles {color:Option<String>,background_color:Option<String>,opacity:Option<String>,font_family:Option<String>,font_size:Option<String>,font_weight:Option<String>,line_height:Option<String>,letter_spacing:Option<String>,padding:Option<String>,margin:Option<String>,border_radius:Option<String>,width:Option<String>,height:Option<String>});
dto!(CodeRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64
});
dto!(CodeAnnotationTarget {selector:String,tag:String,title:CodeText,text:CodeText,rect:CodeRect,styles:Option<CodeStyles>});
dto!(CodeAnnotation {id:String,page:String,target:CodeAnnotationTarget,note:CodeText,style_changes:Option<CodeStyles>});
dto!(CodeDraft {text:CodeText,mode:String,updated_at:Option<String>,files:CodeList<CodeFileRef>,images:CodeList<CodeImage>,annotations:Option<CodeList<CodeAnnotation>>});
dto!(CodePromptEntry {
    id: String,
    draft: CodeDraft
});
dto!(CodeShelf {draft:Option<CodeDraft>,entries:CodeList<CodePromptEntry>,draft_revision:Revision});
dto!(CodeRunOptions {model:Option<String>,budget:Option<String>,reasoning:Option<String>,approval:Option<String>});
dto!(CodeQueueWorkflow {
    id: String,
    title: String,
    phase: String,
    index: u64,
    total: u64
});
dto!(CodeQueueHandoff {
    id: String,
    source_task_id: String,
    source_title: String
});
dto!(CodeQueueItem {id:String,revision:Option<u64>,text:CodeText,mode:String,files:CodeList<CodeFileRef>,images:CodeList<CodeImage>,annotations:CodeList<CodeAnnotation>,updated_at:Option<String>,at:Option<String>,delivery:Option<String>,required_checks:Option<CodeList<String>>,run_options:CodeRunOptions,workflow:Option<CodeQueueWorkflow>,handoff:Option<CodeQueueHandoff>});
dto!(CodeWork {id:String,task_id:String,project_id:String,title:String,project_name:String,label:String,kind:String,can_stop:bool,control_id:Option<String>});
dto!(CodeActivity {id:String,task_id:String,source:Option<String>,source_id:Option<String>,kind:String,at:String,read_at:Option<String>,title:String,project_name:String});
dto!(CodeSourceFile {path:String,status:Option<String>,additions:Option<u64>,deletions:Option<u64>,before:Option<CodeText>,after:Option<CodeText>,binary:Option<bool>,approximate:Option<bool>,omitted:Option<bool>,before_hash:Option<String>,after_hash:Option<String>,revision:Option<String>,checkpoint_id:Option<String>,restorable:Option<bool>,stale:Option<bool>,reviewed:Option<bool>});
dto!(CodeCheck {id:String,script:Option<String>,status:String,revision:String,exit_code:Option<i64>,log:Option<CodeText>,started_at:Option<String>,ended_at:Option<String>});
dto!(CodeCheckpointSummary {
    id: String,
    task_id: String,
    title: String,
    revision: String,
    created_at: String
});
dto!(CodeNativeSession {id:Option<String>,seeded:Option<bool>,status:Option<String>,transport:Option<String>,full_access:Option<bool>,workspace_tools:Option<bool>,workspace_toolset:Option<String>});
dto!(CodeGoalDriver {id:Option<String>,armed:Option<bool>,phase:Option<String>,reason:Option<CodeText>,rounds:Option<u64>,max_rounds:Option<u64>,deadline:Option<u64>,minutes:Option<u64>,repeated_failures:Option<u64>,last_failure:Option<CodeText>});
dto!(CodeGoal {
    objective: CodeText,
    status: String,
    driver: CodeGoalDriver
});
dto!(CodeExecutionReceipt {id:String,phase:Option<String>,result:Option<String>,acceptance:Option<String>,delivery:Option<String>,created_at:Option<String>,updated_at:Option<String>,run_id:Option<String>,native_session_id:Option<String>,host_version:Option<String>,prompt_hash:Option<String>,revision:Option<String>,reason:Option<String>});
dto!(CodeSummarySection {id:String,project_id:String,title:String,mode:Option<String>,created_at:Option<String>,updated_at:Option<String>,accepted_revision:Option<String>,pinned:Option<bool>,archived:Option<bool>,archived_at:Option<String>,runtime_busy:Option<bool>,runtime_status:Option<String>,runtime_complete:Option<bool>,request:Option<CodeText>,plan:Option<CodeText>,criteria:Option<CodeList<CodeText>>,plan_approved:Option<bool>,revision:Option<String>,baseline_revision:Option<String>,preview_revision:Option<String>,draft:Option<CodeDraft>});
dto!(CodeQueueSection {queue_enabled:Option<bool>,queue_paused:Option<bool>,queue_hold:Option<bool>,queue_error:Option<CodeText>,items:CodeList<CodeQueueItem>});
dto!(CodeActivitySection {items:CodeList<CodeWork>,events:CodeList<CodeActivity>});
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodePreviewStatusKind {
    Stopped,
    Starting,
    Running,
    Failed,
    Unavailable,
}
dto!(CodePreviewViewer {
    lease_id: String,
    url: String
});
dto!(CodePreviewStatus {status:CodePreviewStatusKind,script:Option<String>,revision:Option<String>,viewer:Option<CodePreviewViewer>});
dto!(CodeReviewSection {revision:String,plan_approved:bool,accepted_revision:Option<String>,preview_revision:Option<String>,preview_status:Option<CodePreviewStatus>,changes:CodeList<CodeSourceFile>,check:Option<CodeCheck>,checks:CodeList<CodeCheck>,checkpoints:CodeList<CodeCheckpointSummary>});
dto!(CodeCompactionReceipt {command_id:String,session_id:String,turn_id:String,status:String,reason:Option<CodeText>,at:Option<String>,item_id:Option<String>,tokens_before:Option<u64>,tokens_after:Option<u64>,summarized_through:Option<String>});
dto!(CodeForkRelease {
    outcome: String,
    view_cursor: String
});
dto!(CodeForkReceipt {session_id:Option<String>,source_session_id:Option<String>,command_id:String,last_turn_id:Option<String>,child_session_id:Option<String>,leave_command_id:Option<String>,status:String,at:Option<String>,reason:Option<CodeText>,release:Option<CodeForkRelease>});
dto!(CodeInputPrompt { revision: u64 });
dto!(CodeInputReceipt {command_id:String,session_id:String,user_input_id:String,turn_id:String,operation:String,status:String,at:Option<String>,reason:Option<CodeText>,prompt:Option<CodeInputPrompt>});
dto!(CodeSteeringReceipt {command_id:String,turn_id:String,status:String,text:Option<CodeText>,at:Option<String>});
dto!(CodeReviewContract {parent_task_id:String,parent_project_id:String,source_revision:String,input_revision:String,role:String,question:CodeText,budget:String,created_at:String,integrated_at:Option<String>});
dto!(CodeRecentContext {count:u64,auto_prepare:bool,prepared:Option<CodeRecentCapsule>,staged_digest:Option<String>});
dto!(CodeSessionSection {native_session:CodeNativeSession,goal:Option<CodeGoal>,recent_context:Option<CodeRecentContext>,fork_receipts:CodeList<CodeForkReceipt>,compaction_receipts:CodeList<CodeCompactionReceipt>,input_receipts:CodeList<CodeInputReceipt>,steering_receipts:CodeList<CodeSteeringReceipt>,review_contract:Option<CodeReviewContract>,review_children:CodeList<String>,execution_receipts:CodeList<CodeExecutionReceipt>});
dto!(CodeChildAttempt {child_id:String,attempt:u64,status:String,terminal:Option<String>,label:Option<String>,failure_reason:Option<CodeText>});
dto!(CodeChildResult {summary:Option<CodeText>,text:Option<CodeText>,error_kind:Option<String>});
dto!(CodeChild {item_id:String,turn_id:Option<String>,kind:String,revision:u64,status:String,control_status:Option<String>,objective:Option<CodeText>,label:Option<String>,fallback_text:Option<CodeText>,truncated:Option<bool>,controls_unavailable:Option<bool>,child_session_id:Option<String>,actions:CodeList<String>,children:CodeList<CodeChildAttempt>,result:CodeChildResult});
dto!(CodeChildren {items:CodeList<CodeChild>,truncated:bool});
dto!(CodeApprovalChoice {label:Option<String>,description:Option<CodeText>,choice_id:Option<String>,scope:Option<String>,decision:Option<String>,decision_token:Option<String>});
dto!(CodeQuestionOption {label:String,description:Option<CodeText>});
dto!(CodeQuestionSelection {mode:Option<String>,min_selections:Option<u64>,max_selections:Option<u64>});
dto!(CodeQuestion {id:String,header:Option<String>,question:CodeText,options:CodeList<CodeQuestionOption>,selection:CodeQuestionSelection});
dto!(CodePending {kind:String,session_id:Option<String>,approval_id:Option<String>,user_input_id:Option<String>,turn_id:Option<String>,revision:Option<u64>,title:Option<String>,description:Option<CodeText>,available_choices:CodeList<CodeApprovalChoice>,questions:CodeList<CodeQuestion>});
dto!(CodeRuntimeSection {status:Option<String>,reason:Option<CodeText>,sdk_version:Option<String>,host_version:Option<String>,session_id:Option<String>,native_session_id:Option<String>,permission_verified:Option<bool>,cleanup:Option<String>,transport:Option<String>,full_access:Option<bool>,effective_full_access:Option<bool>,effective_shell_enabled:Option<bool>,shell_enabled:Option<bool>,shell_unavailable_reason:Option<String>,turn_id:Option<String>,root_turn_id:Option<String>,input_accepted:Option<bool>,run_id:Option<String>,planning:Option<bool>,operation_busy:Option<bool>,foreground_active:Option<bool>,children_busy:Option<bool>,child_work_pending:Option<u64>,session_seeded:Option<bool>,durable_sessions:Option<bool>,images_supported:Option<bool>,models_supported:Option<bool>,hooks_supported:Option<bool>,questions_supported:Option<bool>,steering_supported:Option<bool>,child_controls_supported:Option<bool>,compaction_supported:Option<bool>,interactive_available:Option<bool>,workspace_tools:Option<bool>,workspace_toolset:Option<String>,model_id:Option<String>,model_catalog:Option<CodeModelCatalog>,simulation:bool,live_verified:bool,run_options:CodeRunOptions,children:CodeChildren,pending:Option<CodePending>});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CodeSectionValue {
    Summary(Box<CodeSummarySection>),
    Runtime(Box<CodeRuntimeSection>),
    Queue(Box<CodeQueueSection>),
    Activity(Box<CodeActivitySection>),
    Review(Box<CodeReviewSection>),
    Session(Box<CodeSessionSection>),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeSection {
    Summary,
    Runtime,
    Queue,
    Activity,
    Review,
    Session,
}
dto!(CodeSectionPage {section:CodeSection,target:Target,revision:String,items:Vec<CodeData<CodeSectionValue>>,next_cursor:Option<String>});
dto!(CodeWorktree {id:String,branch:String,base:Option<String>,commit:Option<String>,created_at:Option<String>,status:String,available:Option<bool>,locked:Option<bool>,archive_commit:Option<String>,archived_at:Option<String>,recovered_from:Option<String>});
dto!(CodeWorktrees {branch:Option<String>,head:Option<String>,dirty:bool,items:CodeList<CodeWorktree>});
dto!(CodeImportedSummary {format:Option<String>,source_name:Option<String>,source_digest:Option<String>,imported_at:Option<String>,message_count:Option<u64>,omitted_messages:Option<u64>,omitted_blocks:Option<u64>,simulation:Option<bool>});
dto!(CodeChatSearchRow {id:String,project_id:Option<String>,title:String,mode:Option<String>,created_at:Option<String>,updated_at:Option<String>,accepted_revision:Option<String>,pinned:Option<bool>,archived:Option<bool>,archived_at:Option<String>,runtime_busy:Option<bool>,runtime_status:Option<String>,runtime_complete:Option<bool>,project_name:Option<String>,snippet:Option<CodeText>,message_id:Option<String>,offset:Option<u64>,at:Option<String>,imported:Option<CodeImportedSummary>});
dto!(CodeHistoryHit {message_id:String,role:String,offset:u64,length:u64,excerpt_offset:u64,excerpt:CodeText,capture_truncated:Option<bool>});
dto!(CodeHistoryFind {coverage:String,wrapped:bool,hit:Option<CodeHistoryHit>});
dto!(CodeContextAttachment {
    path: String,
    hash: String,
    text: CodeText
});
dto!(CodeContextFile {
    path: String,
    hash: String,
    characters: u64
});
dto!(CodeContext {characters:u64,estimated_tokens:u64,included_messages:u64,omitted_messages:u64,truncated_messages:u64,file_count:u64,replayed_files:u64,limit:u64,prompt:CodeText,history_mode:Option<String>,attachments:CodeList<CodeContextAttachment>,files:CodeList<CodeContextFile>});
dto!(CodeFileHistory {run_id:String,captured_at:Option<String>,status:String});
dto!(CodeFileReviewRow {path:String,status:String,before_hash:Option<String>,after_hash:Option<String>,before_size:Option<u64>,after_size:Option<u64>,binary:Option<bool>,available:bool,reason:Option<String>,counts_known:Option<bool>,additions:Option<u64>,deletions:Option<u64>,history:CodeList<CodeFileHistory>});
dto!(CodeFileReview {task_id:String,scope:String,run_id:Option<String>,revision:String,status:String,reason:Option<String>,captured_at:Option<String>,files:CodeList<CodeFileReviewRow>});
dto!(CodeDiffLine {kind:String,old_line:Option<u64>,new_line:Option<u64>,text:CodeText,no_newline:Option<bool>,continued:Option<bool>,ending:Option<bool>});
dto!(CodeFilePage {path:String,revision:String,status:String,reason:Option<String>,next_cursor:Option<String>,total_rows:Option<u64>,additions:Option<u64>,deletions:Option<u64>,approximate:Option<bool>,rows:CodeList<CodeDiffLine>});
dto!(CodeRestoreOperation {
    id: String,
    status: String,
    completed: u64,
    total: u64
});
dto!(CodeCheckpoint {revision:String,files:CodeList<CodeSourceFile>,operations:CodeList<CodeRestoreOperation>});
dto!(CodeRunReview {task_id:String,run_id:String,status:String,revision:Option<String>,reason:Option<String>,created_at:Option<String>,captured_at:Option<String>,omitted_files:Option<u64>,sample:Option<bool>,files:CodeList<CodeSourceFile>});
dto!(CodeFeedback {text:CodeText,revision:Option<String>,task_id:Option<String>,run_id:Option<String>,path:Option<String>});
dto!(CodeOutputSummary {
    id: String,
    label: String,
    status: String,
    received: u64,
    length: u64,
    capture_truncated: bool,
    source_truncated: bool
});
dto!(CodeOutputMatch {
    offset: u64,
    length: u64
});
dto!(CodeOutputSelection {id:String,label:String,status:String,received:u64,length:u64,capture_truncated:bool,source_truncated:bool,offset:u64,text:CodeText,r#match:Option<CodeOutputMatch>});
dto!(CodeOutput {items:CodeList<CodeOutputSummary>,selected:Option<CodeOutputSelection>});
dto!(CodeActionCommands {win32:Option<String>,darwin:Option<String>,linux:Option<String>});
dto!(CodeAction {id:String,name:String,cwd:String,timeout_seconds:u64,command:Option<CodeText>,shell:Option<String>,supported:bool,commands:CodeActionCommands});
dto!(CodeActions {project_id:String,task_id:String,platform:String,revision:String,sample:Option<bool>,actions:CodeList<CodeAction>});
dto!(CodeMcpServer {name:String,source:Option<String>,transport:Option<String>,oauth:Option<bool>});
dto!(CodeMcp {session_id:String,read_at:Option<String>,omitted:Option<u64>,simulation:Option<bool>,servers:CodeList<CodeMcpServer>});
dto!(CodeSourceAuth {status:Option<String>,reason:Option<String>});
dto!(CodeDiscoverySource {id:String,name:String,revision:String,transport:Option<String>,header_keys:Option<CodeList<String>>,environment_keys:Option<CodeList<String>>,eligible:bool,reason:Option<String>,auth_eligible:Option<bool>,auth_binding_revision:Option<String>,auth:CodeSourceAuth});
dto!(CodeDiscovery {owner_id:String,rows:CodeList<CodeDiscoverySource>});
dto!(CodeImportConversation {id:String,title:String,format:String,message_count:u64,text_bytes:u64,index_terms:u64,omitted_messages:u64,omitted_blocks:u64,snippet:Option<CodeText>,duplicate:bool});
dto!(CodeImportPreview {token:String,source_name:String,source_digest:String,expires_at:String,skipped_conversations:u64,text_bytes:u64,simulation:Option<bool>,conversations:CodeList<CodeImportConversation>});
dto!(CodeImportConfirmation {imported:u64,skipped:u64,ids:CodeList<String>,preview:CodeImportPreview});
dto!(CodeImportMessage {id:String,role:String,text:CodeText,at:Option<String>,text_length:u64,offset:u64,capture_truncated:Option<bool>,files:CodeList<CodeFileRef>,images:CodeList<CodeImage>});
dto!(CodeImportRead {total:u64,before:Option<String>,coverage:String,messages:CodeList<CodeImportMessage>});
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CodeImageChunkKind {
    #[serde(rename = "imageChunk")]
    ImageChunk,
}
dto!(CodeImageChunk {kind:CodeImageChunkKind,image_id:String,hash:String,mime:String,offset:u64,total_bytes:u64,base64:String,next_cursor:Option<String>});
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CodeContentChunkKind {
    #[serde(rename = "contentChunk")]
    ContentChunk,
}
dto!(CodeContentChunk {kind:CodeContentChunkKind,body_ref:String,encoding:ContentEncoding,hash:String,offset:u64,total_characters:u64,text:String,next_cursor:Option<String>});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CodeTextChunk {
    Content(CodeContentChunk),
    History(crate::protocol::TextChunk),
}
dto!(CodeLocation {path:String,line:u64,column:u64,end_line:Option<u64>,end_column:Option<u64>});
dto!(CodeHover {path:String,line:u64,column:u64,end_line:Option<u64>,end_column:Option<u64>,display:CodeText,documentation:CodeText});
dto!(CodeSemanticSkipped {
    symlinks: u64,
    directories: u64
});
dto!(CodeSemanticScope {files:u64,bytes:u64,entries:u64,config:String,standard_library:bool,excluded_directories:CodeList<String>,skipped:CodeSemanticSkipped});
dto!(CodeSemantic {operation:String,path:String,line:u64,column:u64,status:Option<String>,reason:Option<String>,revision:Option<String>,truncated:bool,text:Option<CodeText>,snapshot:String,engine:String,elapsed_ms:u64,items:CodeList<CodeLocation>,hover:Option<CodeHover>,scope:CodeSemanticScope});
dto!(CodeChildSession {session_id:String,kind:Option<String>,status:Option<String>,model_id:Option<String>,provider_id:Option<String>});
dto!(CodeChildHistoryItem {item_id:String,kind:String,status:Option<String>,tool:Option<String>,text:CodeText,shortened:Option<bool>,recorded_at:Option<String>});
dto!(CodeChildHistory {mode:String,available:bool,shortened:Option<bool>,reason:Option<String>,total_items:Option<u64>,omitted_items:Option<u64>,items:CodeList<CodeChildHistoryItem>});
dto!(CodeTokens {prompt_tokens:Option<u64>,output_tokens:Option<u64>,total_tokens:Option<u64>});
dto!(CodeChildWorktree {base_commit:Option<String>,head_commit:Option<String>,ownership:Option<String>,cleanup_policy:Option<String>,cleanup_state:Option<String>,parent_dirty_excluded:Option<bool>});
dto!(CodeChildData {
    session: CodeChildSession,
    history: CodeChildHistory,
    tokens: CodeTokens,
    worktree: CodeChildWorktree
});
dto!(CodeChildInspection {session_id:String,item_id:String,revision:u64,child_session_id:String,status:String,read_at:Option<String>,data:CodeChildData});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeOutcome {
    Applied,
    Rejected,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeErrorCode {
    Invalid,
    Stale,
    Conflict,
    Unavailable,
    Denied,
    Unknown,
    Capacity,
}
dto!(CodeError {
    code: CodeErrorCode,
    message: String
});
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MutationReceipt<T> {
    pub operation_id: String,
    pub method: CodeMethod,
    pub target: Option<Target>,
    pub outcome: CodeOutcome,
    pub state_revision: Revision,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<CodeData<T>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CodeError>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum UnavailableEvidence {}
dto!(CodeRecentCapsuleCompaction {
    item_id: String,
    revision: u64
});
dto!(CodeRecentCapsuleSourcesItem {
    id: String,
    hash: String
});
dto!(CodeRecentCapsule {version:u64,project_id:String,task_id:String,session_id:String,compaction:CodeRecentCapsuleCompaction,count:u64,section:CodeText,sources:CodeList<CodeRecentCapsuleSourcesItem>,source_digest:String,digest:String});
dto!(CodeModel {id:String,label:Option<String>,description:Option<CodeText>,efforts:Option<CodeList<String>>,default_effort:Option<String>,is_default:Option<bool>,context_limit:Option<u64>});
dto!(CodeModelCatalog {source:Option<String>,models:CodeList<CodeModel>,status:Option<String>,reason:Option<String>,updated_at:Option<String>});
dto!(CodeProjectCreateEvidence { project_id: String });
dto!(CodeTaskSelectEvidence {
    project_id: String,
    task_id: String
});
dto!(CodeTaskRenameEvidence {
    task_id: String,
    title: String
});
dto!(CodeTaskFlagsEvidence {
    task_id: String,
    pinned: bool,
    archived: bool
});
dto!(CodeTaskDeleteEvidence {
    task_id: String,
    deleted: bool
});
dto!(CodeSidebarMoveEvidence {
    id: String,
    kind: String,
    section: CodeText,
    project_id: Option<String>
});
dto!(CodeInstructionsSetEvidence {
    project_id: String,
    text: CodeText
});
dto!(CodeMemoriesSetEvidence { text: CodeText });
dto!(CodeLessonProposeEvidence {
    project_id: String,
    lesson_id: String,
    status: String
});
dto!(CodeWorktreeCreateEvidence {
    project_id: String,
    worktree_id: String,
    branch: String,
    status: String
});
dto!(CodeWorktreeOpenEvidence {
    project_id: String,
    worktree_id: String,
    branch: String
});
dto!(CodeWorktreeSetupEvidence {
    task_id: String,
    check_id: String,
    revision: String,
    status: String
});
dto!(CodeContextRecentPrepareEvidence {
    task_id: String,
    prepared: CodeRecentCapsule
});
dto!(CodeContextRecentStageEvidence {
    task_id: String,
    digest: String
});
dto!(CodeContextRecentRemoveEvidence {task_id:String,staged_digest:Option<String>});
dto!(CodeContextRecentPreferenceEvidence {
    task_id: String,
    enabled: bool
});
dto!(CodeDraftSaveEvidence {owner:Target,draft:Option<CodeDraft>});
dto!(CodeImportDiscardEvidence {
    token: String,
    discarded: bool
});
dto!(CodeImportRemoveEvidence {
    id: String,
    removed: bool
});
dto!(CodePlanUpdateEvidence {task_id:String,plan:CodeText,criteria:CodeList<String>,approved:bool});
dto!(CodePlanApproveEvidence {
    task_id: String,
    revision: String,
    approved: bool
});
dto!(CodeReviewMarkEvidence {
    task_id: String,
    run_id: String,
    revision: String,
    path: String,
    reviewed: bool
});
dto!(CodeReviewAcceptEvidence {
    task_id: String,
    revision: String,
    checkpoint_id: String
});
dto!(CodeCheckpointRestoreEvidence {task_id:String,checkpoint_id:String,revision:String,paths:CodeList<String>});
dto!(CodeActionsSaveEvidence {
    action_id: String,
    revision: String
});
dto!(CodeActionsRunEvidence {
    task_id: String,
    check_id: String,
    action_id: String,
    definition_revision: String,
    status: String
});
dto!(CodeValidationSaveEvidence {project_id:String,scripts:CodeList<String>});
dto!(CodeCheckCancelEvidence {
    task_id: String,
    check_id: String,
    status: String
});
dto!(CodePreviewStartEvidence {
    task_id: String,
    script: String,
    status: String
});
dto!(CodePreviewStopEvidence {
    task_id: String,
    stopped: bool
});
dto!(CodePreviewInspectEvidence {
    task_id: String,
    revision: String,
    inspected: bool
});
dto!(CodeRuntimeConnectEvidence {
    task_id: Option<String>,
    session_id: String,
    transport: String,
    full_access: bool
});
dto!(CodeRuntimeDisconnectEvidence {
    task_id: Option<String>,
    disconnected: bool,
    cleanup: String
});
dto!(CodeRuntimeAccessEvidence {
    task_id: String,
    full_access: bool,
    session_id: String
});
dto!(CodeRuntimeOptionsEvidence {
    task_id: String,
    run_options: CodeRunOptions
});
dto!(CodeRuntimeModelsEvidence {
    catalog: CodeModelCatalog
});
dto!(CodeMessageSendEvidence {
    task_id: String,
    receipt_id: Option<String>,
    run_id: Option<String>,
    message_id: Option<String>,
    acceptance: String
});
dto!(CodeRuntimeInputEvidence {
    task_id: String,
    command_id: String,
    session_id: String,
    user_input_id: String,
    turn_id: String,
    operation: String,
    status: String
});
dto!(CodeQueueAddEvidence {
    task_id: String,
    queued_id: String,
    revision: u64
});
dto!(CodeQueueMoveEvidence {
    task_id: String,
    queued_id: String,
    before_id: Option<String>
});
dto!(CodeQueueBeginEditEvidence {
    task_id: String,
    paused: bool,
    queued_id: String
});
dto!(CodeQueueSendEvidence {
    task_id: String,
    queued_id: String,
    receipt_id: String,
    run_id: Option<String>,
    acceptance: String
});
dto!(CodeQueueSteerEvidence {
    task_id: String,
    command_id: String,
    turn_id: String,
    status: String,
    queued_id: String
});
dto!(CodeQueueRemoveEvidence {
    task_id: String,
    queued_id: String,
    removed: bool
});
dto!(CodeQueuePauseEvidence {
    task_id: String,
    paused: bool
});
dto!(CodeQueueResumeEvidence {task_id:String,queued_id:String,receipt_id:String,run_id:Option<String>,acceptance:String});
dto!(CodeMessageSteerEvidence {
    task_id: String,
    command_id: String,
    turn_id: String,
    status: String
});
dto!(CodeChatForkEvidence {
    project_id: String,
    task_id: String,
    source_task_id: String,
    relation: String
});
dto!(CodeWorkflowSaveEvidence {
    workflow_id: String
});
dto!(CodeWorkflowDeleteEvidence {
    workflow_id: String,
    deleted: bool
});
dto!(CodeWorkflowQueueEvidence {task_id:String,workflow_id:String,request_id:String,digest:String,queued_ids:CodeList<String>});
dto!(CodeContextHandoffEvidence {
    source_task_id: String,
    target_task_id: String,
    request_id: String,
    digest: String,
    queued_id: String
});
dto!(CodeGoalSetEvidence {
    task_id: String,
    objective: String,
    status: String
});
dto!(CodeGoalContinueEvidence {
    task_id: String,
    driver_id: String,
    armed: bool,
    max_rounds: u64,
    deadline: u64
});
dto!(CodeGoalPauseEvidence {
    task_id: String,
    armed: bool
});
dto!(CodeReviewerCreateEvidence {
    task_id: String,
    parent_task_id: String,
    source_revision: String,
    receipt_id: String,
    acceptance: String
});
dto!(CodeReviewerIntegrateEvidence {task_id:String,reviewer_task_id:String,source_revision:String,draft:Option<CodeDraft>});
dto!(CodeReviewerCancelEvidence {task_id:String,reviewer_task_ids:CodeList<String>,stopped:bool});
dto!(CodeChildSendEvidence {
    task_id: String,
    command_id: String,
    session_id: String,
    item_id: String,
    revision: u64,
    action: String,
    status: String
});
dto!(CodeChildRetryEvidence {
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
dto!(CodeSessionCompactEvidence {
    task_id: String,
    session_id: String,
    turn_id: String,
    command_id: String,
    admission: String,
    status: String
});
dto!(CodeSessionRecoverEvidence {task_id:String,choice:String,session_id:Option<String>});
dto!(CodeWorkStopEvidence {
    task_id: String,
    id: String,
    control_id: String,
    stopped: bool
});
dto!(CodeActivityMarkEvidence {ids:CodeList<String>,read:bool});
dto!(CodeRefreshEvidence {
    task_id: Option<String>,
    revision: Option<String>,
    project_id: Option<String>
});
dto!(CodeErrorClearEvidence { cleared: bool });
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum CodeResult {
    Hello(CodeData<CodeHello>),
    HistoryRead(CodeData<crate::protocol::HistoryPage>),
    MessageTextRead(CodeData<CodeTextChunk>),
    StateAck(CodeData<crate::protocol::AckReceipt>),
    Shutdown(CodeData<crate::protocol::ShutdownReceipt>),
    CodeSnapshot(CodeData<CodeSnapshot>),
    CodeProjectsPage(CodeData<CodePage<CodeProject>>),
    CodeTasksPage(CodeData<CodePage<CodeTask>>),
    CodeTaskRead(CodeData<CodeSectionPage>),
    CodeProjectCreate(MutationReceipt<CodeProjectCreateEvidence>),
    CodeProjectOpen(MutationReceipt<CodeProjectCreateEvidence>),
    CodeProjectSelect(MutationReceipt<CodeProjectCreateEvidence>),
    CodeTaskSelect(MutationReceipt<CodeTaskSelectEvidence>),
    CodeTaskCreate(MutationReceipt<CodeTaskSelectEvidence>),
    CodeTaskRename(MutationReceipt<CodeTaskRenameEvidence>),
    CodeTaskFlags(MutationReceipt<CodeTaskFlagsEvidence>),
    CodeTaskDelete(MutationReceipt<CodeTaskDeleteEvidence>),
    CodeSidebarMove(MutationReceipt<CodeSidebarMoveEvidence>),
    CodeInstructionsSet(MutationReceipt<CodeInstructionsSetEvidence>),
    CodeMemoriesSet(MutationReceipt<CodeMemoriesSetEvidence>),
    CodeLessonPropose(MutationReceipt<CodeLessonProposeEvidence>),
    CodeLessonDecide(MutationReceipt<CodeLessonProposeEvidence>),
    CodeWorktreesRead(CodeData<CodeWorktrees>),
    CodeWorktreeCreate(MutationReceipt<CodeWorktreeCreateEvidence>),
    CodeWorktreeOpen(MutationReceipt<CodeWorktreeOpenEvidence>),
    CodeWorktreeRecover(MutationReceipt<CodeWorktreeCreateEvidence>),
    CodeWorktreeArchive(MutationReceipt<CodeWorktreeCreateEvidence>),
    CodeWorktreeRestore(MutationReceipt<CodeWorktreeCreateEvidence>),
    CodeWorktreeSetup(MutationReceipt<CodeWorktreeSetupEvidence>),
    CodeHistoryFind(CodeData<CodeHistoryFind>),
    CodeChatsSearch(CodeData<CodePage<CodeChatSearchRow>>),
    CodeContextInspect(CodeData<CodeContext>),
    CodeContextRecentPrepare(MutationReceipt<CodeContextRecentPrepareEvidence>),
    CodeContextRecentStage(MutationReceipt<CodeContextRecentStageEvidence>),
    CodeContextRecentRemove(MutationReceipt<CodeContextRecentRemoveEvidence>),
    CodeContextRecentPreference(MutationReceipt<CodeContextRecentPreferenceEvidence>),
    CodeDraftSave(MutationReceipt<CodeDraftSaveEvidence>),
    CodeDraftTransfer(MutationReceipt<CodeShelf>),
    CodePromptsRead(CodeData<CodeShelf>),
    CodePromptsPark(MutationReceipt<CodeShelf>),
    CodePromptsRestore(MutationReceipt<CodeShelf>),
    CodePromptsRemove(MutationReceipt<CodeShelf>),
    CodeImageImport(MutationReceipt<CodeImage>),
    CodeImageRead(CodeData<CodeImageChunk>),
    CodeImportPrepare(MutationReceipt<CodeImportPreview>),
    CodeImportRead(CodeData<CodeImportRead>),
    CodeImportSearch(CodeData<CodePage<CodeImportConversation>>),
    CodeImportConfirm(MutationReceipt<CodeImportConfirmation>),
    CodeImportDiscard(MutationReceipt<CodeImportDiscardEvidence>),
    CodeImportRemove(MutationReceipt<CodeImportRemoveEvidence>),
    CodeReviewDiff(CodeData<CodeSourceFile>),
    CodeReviewFile(CodeData<CodeFileReview>),
    CodeReviewFilePage(CodeData<CodeFilePage>),
    CodeReviewCheckpoint(CodeData<CodeCheckpoint>),
    CodeReviewRun(CodeData<CodeRunReview>),
    CodeReviewFeedback(CodeData<CodeFeedback>),
    CodeOutputRead(CodeData<CodeOutput>),
    CodeSourceNavigate(CodeData<CodeSemantic>),
    CodePlanUpdate(MutationReceipt<CodePlanUpdateEvidence>),
    CodePlanApprove(MutationReceipt<CodePlanApproveEvidence>),
    CodeReviewMark(MutationReceipt<CodeReviewMarkEvidence>),
    CodeReviewAccept(MutationReceipt<CodeReviewAcceptEvidence>),
    CodeCheckpointRestore(MutationReceipt<CodeCheckpointRestoreEvidence>),
    CodeActionsRead(CodeData<CodeActions>),
    CodeActionsSave(MutationReceipt<CodeActionsSaveEvidence>),
    CodeActionsRun(MutationReceipt<CodeActionsRunEvidence>),
    CodeValidationSave(MutationReceipt<CodeValidationSaveEvidence>),
    CodeValidationRun(MutationReceipt<CodeWorktreeSetupEvidence>),
    CodeCheckRun(MutationReceipt<CodeWorktreeSetupEvidence>),
    CodeCheckCancel(MutationReceipt<CodeCheckCancelEvidence>),
    CodePreviewStart(MutationReceipt<CodePreviewStartEvidence>),
    CodePreviewStop(MutationReceipt<CodePreviewStopEvidence>),
    CodePreviewInspect(MutationReceipt<CodePreviewInspectEvidence>),
    CodeRuntimeConnect(MutationReceipt<CodeRuntimeConnectEvidence>),
    CodeRuntimeDisconnect(MutationReceipt<CodeRuntimeDisconnectEvidence>),
    CodeRuntimeAccess(MutationReceipt<CodeRuntimeAccessEvidence>),
    CodeRuntimeOptions(MutationReceipt<CodeRuntimeOptionsEvidence>),
    CodeRuntimeModels(MutationReceipt<CodeRuntimeModelsEvidence>),
    CodeMessageSend(MutationReceipt<CodeMessageSendEvidence>),
    CodeRuntimeApproval(MutationReceipt<UnavailableEvidence>),
    CodeRuntimeInput(MutationReceipt<CodeRuntimeInputEvidence>),
    CodeQueueAdd(MutationReceipt<CodeQueueAddEvidence>),
    CodeQueueMove(MutationReceipt<CodeQueueMoveEvidence>),
    CodeQueueBeginEdit(MutationReceipt<CodeQueueBeginEditEvidence>),
    CodeQueueEdit(MutationReceipt<CodeQueueAddEvidence>),
    CodeQueueSend(MutationReceipt<CodeQueueSendEvidence>),
    CodeQueueSteer(MutationReceipt<CodeQueueSteerEvidence>),
    CodeQueueRemove(MutationReceipt<CodeQueueRemoveEvidence>),
    CodeQueuePause(MutationReceipt<CodeQueuePauseEvidence>),
    CodeQueueResume(MutationReceipt<CodeQueueResumeEvidence>),
    CodeQueueEnabled(MutationReceipt<CodeContextRecentPreferenceEvidence>),
    CodeMessageSteer(MutationReceipt<CodeMessageSteerEvidence>),
    CodeChatFork(MutationReceipt<CodeChatForkEvidence>),
    CodeChatSide(MutationReceipt<CodeChatForkEvidence>),
    CodeQueueSide(MutationReceipt<CodeChatForkEvidence>),
    CodeWorkflowSave(MutationReceipt<CodeWorkflowSaveEvidence>),
    CodeWorkflowDelete(MutationReceipt<CodeWorkflowDeleteEvidence>),
    CodeWorkflowQueue(MutationReceipt<CodeWorkflowQueueEvidence>),
    CodeContextHandoff(MutationReceipt<CodeContextHandoffEvidence>),
    CodeGoalSet(MutationReceipt<CodeGoalSetEvidence>),
    CodeGoalContinue(MutationReceipt<CodeGoalContinueEvidence>),
    CodeGoalPause(MutationReceipt<CodeGoalPauseEvidence>),
    CodeReviewerCreate(MutationReceipt<CodeReviewerCreateEvidence>),
    CodeReviewerIntegrate(MutationReceipt<CodeReviewerIntegrateEvidence>),
    CodeReviewerCancel(MutationReceipt<CodeReviewerCancelEvidence>),
    CodeChildInspect(MutationReceipt<CodeChildInspection>),
    CodeChildSend(MutationReceipt<CodeChildSendEvidence>),
    CodeChildFollowup(MutationReceipt<CodeChildSendEvidence>),
    CodeChildInterrupt(MutationReceipt<CodeChildSendEvidence>),
    CodeChildStop(MutationReceipt<CodeChildSendEvidence>),
    CodeChildResume(MutationReceipt<UnavailableEvidence>),
    CodeChildReopen(MutationReceipt<CodeChildSendEvidence>),
    CodeChildClose(MutationReceipt<CodeChildSendEvidence>),
    CodeChildReadResult(MutationReceipt<CodeChildSendEvidence>),
    CodeChildRetry(MutationReceipt<CodeChildRetryEvidence>),
    CodeChildSkip(MutationReceipt<CodeChildRetryEvidence>),
    CodeSessionCompact(MutationReceipt<CodeSessionCompactEvidence>),
    CodeSessionRecover(MutationReceipt<CodeSessionRecoverEvidence>),
    CodeWorkStop(MutationReceipt<CodeWorkStopEvidence>),
    CodeMcpRead(CodeData<CodeMcp>),
    CodeDiscoveryInspect(CodeData<CodeDiscovery>),
    CodeActivityRead(CodeData<CodePage<CodeActivity>>),
    CodeActivityMark(MutationReceipt<CodeActivityMarkEvidence>),
    CodeRefresh(MutationReceipt<CodeRefreshEvidence>),
    CodeErrorClear(MutationReceipt<CodeErrorClearEvidence>),
}
impl CodeResult {
    pub fn method(&self) -> CodeMethod {
        match self {
            Self::Hello(_) => CodeMethod::Hello,
            Self::HistoryRead(_) => CodeMethod::HistoryRead,
            Self::MessageTextRead(_) => CodeMethod::MessageTextRead,
            Self::StateAck(_) => CodeMethod::StateAck,
            Self::Shutdown(_) => CodeMethod::Shutdown,
            Self::CodeSnapshot(_) => CodeMethod::CodeSnapshot,
            Self::CodeProjectsPage(_) => CodeMethod::CodeProjectsPage,
            Self::CodeTasksPage(_) => CodeMethod::CodeTasksPage,
            Self::CodeTaskRead(_) => CodeMethod::CodeTaskRead,
            Self::CodeProjectCreate(_) => CodeMethod::CodeProjectCreate,
            Self::CodeProjectOpen(_) => CodeMethod::CodeProjectOpen,
            Self::CodeProjectSelect(_) => CodeMethod::CodeProjectSelect,
            Self::CodeTaskSelect(_) => CodeMethod::CodeTaskSelect,
            Self::CodeTaskCreate(_) => CodeMethod::CodeTaskCreate,
            Self::CodeTaskRename(_) => CodeMethod::CodeTaskRename,
            Self::CodeTaskFlags(_) => CodeMethod::CodeTaskFlags,
            Self::CodeTaskDelete(_) => CodeMethod::CodeTaskDelete,
            Self::CodeSidebarMove(_) => CodeMethod::CodeSidebarMove,
            Self::CodeInstructionsSet(_) => CodeMethod::CodeInstructionsSet,
            Self::CodeMemoriesSet(_) => CodeMethod::CodeMemoriesSet,
            Self::CodeLessonPropose(_) => CodeMethod::CodeLessonPropose,
            Self::CodeLessonDecide(_) => CodeMethod::CodeLessonDecide,
            Self::CodeWorktreesRead(_) => CodeMethod::CodeWorktreesRead,
            Self::CodeWorktreeCreate(_) => CodeMethod::CodeWorktreeCreate,
            Self::CodeWorktreeOpen(_) => CodeMethod::CodeWorktreeOpen,
            Self::CodeWorktreeRecover(_) => CodeMethod::CodeWorktreeRecover,
            Self::CodeWorktreeArchive(_) => CodeMethod::CodeWorktreeArchive,
            Self::CodeWorktreeRestore(_) => CodeMethod::CodeWorktreeRestore,
            Self::CodeWorktreeSetup(_) => CodeMethod::CodeWorktreeSetup,
            Self::CodeHistoryFind(_) => CodeMethod::CodeHistoryFind,
            Self::CodeChatsSearch(_) => CodeMethod::CodeChatsSearch,
            Self::CodeContextInspect(_) => CodeMethod::CodeContextInspect,
            Self::CodeContextRecentPrepare(_) => CodeMethod::CodeContextRecentPrepare,
            Self::CodeContextRecentStage(_) => CodeMethod::CodeContextRecentStage,
            Self::CodeContextRecentRemove(_) => CodeMethod::CodeContextRecentRemove,
            Self::CodeContextRecentPreference(_) => CodeMethod::CodeContextRecentPreference,
            Self::CodeDraftSave(_) => CodeMethod::CodeDraftSave,
            Self::CodeDraftTransfer(_) => CodeMethod::CodeDraftTransfer,
            Self::CodePromptsRead(_) => CodeMethod::CodePromptsRead,
            Self::CodePromptsPark(_) => CodeMethod::CodePromptsPark,
            Self::CodePromptsRestore(_) => CodeMethod::CodePromptsRestore,
            Self::CodePromptsRemove(_) => CodeMethod::CodePromptsRemove,
            Self::CodeImageImport(_) => CodeMethod::CodeImageImport,
            Self::CodeImageRead(_) => CodeMethod::CodeImageRead,
            Self::CodeImportPrepare(_) => CodeMethod::CodeImportPrepare,
            Self::CodeImportRead(_) => CodeMethod::CodeImportRead,
            Self::CodeImportSearch(_) => CodeMethod::CodeImportSearch,
            Self::CodeImportConfirm(_) => CodeMethod::CodeImportConfirm,
            Self::CodeImportDiscard(_) => CodeMethod::CodeImportDiscard,
            Self::CodeImportRemove(_) => CodeMethod::CodeImportRemove,
            Self::CodeReviewDiff(_) => CodeMethod::CodeReviewDiff,
            Self::CodeReviewFile(_) => CodeMethod::CodeReviewFile,
            Self::CodeReviewFilePage(_) => CodeMethod::CodeReviewFilePage,
            Self::CodeReviewCheckpoint(_) => CodeMethod::CodeReviewCheckpoint,
            Self::CodeReviewRun(_) => CodeMethod::CodeReviewRun,
            Self::CodeReviewFeedback(_) => CodeMethod::CodeReviewFeedback,
            Self::CodeOutputRead(_) => CodeMethod::CodeOutputRead,
            Self::CodeSourceNavigate(_) => CodeMethod::CodeSourceNavigate,
            Self::CodePlanUpdate(_) => CodeMethod::CodePlanUpdate,
            Self::CodePlanApprove(_) => CodeMethod::CodePlanApprove,
            Self::CodeReviewMark(_) => CodeMethod::CodeReviewMark,
            Self::CodeReviewAccept(_) => CodeMethod::CodeReviewAccept,
            Self::CodeCheckpointRestore(_) => CodeMethod::CodeCheckpointRestore,
            Self::CodeActionsRead(_) => CodeMethod::CodeActionsRead,
            Self::CodeActionsSave(_) => CodeMethod::CodeActionsSave,
            Self::CodeActionsRun(_) => CodeMethod::CodeActionsRun,
            Self::CodeValidationSave(_) => CodeMethod::CodeValidationSave,
            Self::CodeValidationRun(_) => CodeMethod::CodeValidationRun,
            Self::CodeCheckRun(_) => CodeMethod::CodeCheckRun,
            Self::CodeCheckCancel(_) => CodeMethod::CodeCheckCancel,
            Self::CodePreviewStart(_) => CodeMethod::CodePreviewStart,
            Self::CodePreviewStop(_) => CodeMethod::CodePreviewStop,
            Self::CodePreviewInspect(_) => CodeMethod::CodePreviewInspect,
            Self::CodeRuntimeConnect(_) => CodeMethod::CodeRuntimeConnect,
            Self::CodeRuntimeDisconnect(_) => CodeMethod::CodeRuntimeDisconnect,
            Self::CodeRuntimeAccess(_) => CodeMethod::CodeRuntimeAccess,
            Self::CodeRuntimeOptions(_) => CodeMethod::CodeRuntimeOptions,
            Self::CodeRuntimeModels(_) => CodeMethod::CodeRuntimeModels,
            Self::CodeMessageSend(_) => CodeMethod::CodeMessageSend,
            Self::CodeRuntimeApproval(_) => CodeMethod::CodeRuntimeApproval,
            Self::CodeRuntimeInput(_) => CodeMethod::CodeRuntimeInput,
            Self::CodeQueueAdd(_) => CodeMethod::CodeQueueAdd,
            Self::CodeQueueMove(_) => CodeMethod::CodeQueueMove,
            Self::CodeQueueBeginEdit(_) => CodeMethod::CodeQueueBeginEdit,
            Self::CodeQueueEdit(_) => CodeMethod::CodeQueueEdit,
            Self::CodeQueueSend(_) => CodeMethod::CodeQueueSend,
            Self::CodeQueueSteer(_) => CodeMethod::CodeQueueSteer,
            Self::CodeQueueRemove(_) => CodeMethod::CodeQueueRemove,
            Self::CodeQueuePause(_) => CodeMethod::CodeQueuePause,
            Self::CodeQueueResume(_) => CodeMethod::CodeQueueResume,
            Self::CodeQueueEnabled(_) => CodeMethod::CodeQueueEnabled,
            Self::CodeMessageSteer(_) => CodeMethod::CodeMessageSteer,
            Self::CodeChatFork(_) => CodeMethod::CodeChatFork,
            Self::CodeChatSide(_) => CodeMethod::CodeChatSide,
            Self::CodeQueueSide(_) => CodeMethod::CodeQueueSide,
            Self::CodeWorkflowSave(_) => CodeMethod::CodeWorkflowSave,
            Self::CodeWorkflowDelete(_) => CodeMethod::CodeWorkflowDelete,
            Self::CodeWorkflowQueue(_) => CodeMethod::CodeWorkflowQueue,
            Self::CodeContextHandoff(_) => CodeMethod::CodeContextHandoff,
            Self::CodeGoalSet(_) => CodeMethod::CodeGoalSet,
            Self::CodeGoalContinue(_) => CodeMethod::CodeGoalContinue,
            Self::CodeGoalPause(_) => CodeMethod::CodeGoalPause,
            Self::CodeReviewerCreate(_) => CodeMethod::CodeReviewerCreate,
            Self::CodeReviewerIntegrate(_) => CodeMethod::CodeReviewerIntegrate,
            Self::CodeReviewerCancel(_) => CodeMethod::CodeReviewerCancel,
            Self::CodeChildInspect(_) => CodeMethod::CodeChildInspect,
            Self::CodeChildSend(_) => CodeMethod::CodeChildSend,
            Self::CodeChildFollowup(_) => CodeMethod::CodeChildFollowup,
            Self::CodeChildInterrupt(_) => CodeMethod::CodeChildInterrupt,
            Self::CodeChildStop(_) => CodeMethod::CodeChildStop,
            Self::CodeChildResume(_) => CodeMethod::CodeChildResume,
            Self::CodeChildReopen(_) => CodeMethod::CodeChildReopen,
            Self::CodeChildClose(_) => CodeMethod::CodeChildClose,
            Self::CodeChildReadResult(_) => CodeMethod::CodeChildReadResult,
            Self::CodeChildRetry(_) => CodeMethod::CodeChildRetry,
            Self::CodeChildSkip(_) => CodeMethod::CodeChildSkip,
            Self::CodeSessionCompact(_) => CodeMethod::CodeSessionCompact,
            Self::CodeSessionRecover(_) => CodeMethod::CodeSessionRecover,
            Self::CodeWorkStop(_) => CodeMethod::CodeWorkStop,
            Self::CodeMcpRead(_) => CodeMethod::CodeMcpRead,
            Self::CodeDiscoveryInspect(_) => CodeMethod::CodeDiscoveryInspect,
            Self::CodeActivityRead(_) => CodeMethod::CodeActivityRead,
            Self::CodeActivityMark(_) => CodeMethod::CodeActivityMark,
            Self::CodeRefresh(_) => CodeMethod::CodeRefresh,
            Self::CodeErrorClear(_) => CodeMethod::CodeErrorClear,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeResponse {
    pub protocol: u8,
    pub generation: String,
    pub kind: String,
    pub request_id: String,
    pub method: CodeMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<CodeResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CodeError>,
}
impl<'de> Deserialize<'de> for CodeResponse {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        Self::from_value(value).map_err(serde::de::Error::custom)
    }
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
            text.len() <= max
        }
        Value::Array(rows) => {
            rows.len()
                <= if key == "methods" {
                    CODE_METHODS.len()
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
impl CodeResponse {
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
            || serde_json::to_vec(&value).map_err(|e| e.to_string())?.len()
                > crate::protocol::MAX_FRAME_BYTES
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
        let method: CodeMethod =
            serde_json::from_value(o.get("method").cloned().ok_or("Missing method")?)
                .map_err(|e| e.to_string())?;
        let (result, error) = if let Some(error) = o.get("error") {
            (
                None,
                Some(serde_json::from_value(error.clone()).map_err(|e| e.to_string())?),
            )
        } else {
            let result = o.get("result").ok_or("Missing result")?;
            if !bounded_response_value(result, "", 0, method == CodeMethod::MessageTextRead) {
                return Err("Invalid bounded response content".into());
            }
            if serde_json::to_vec(result).map_err(|e| e.to_string())?.len() > 512 * 1024 {
                return Err("Response budget exceeded".into());
            }
            let result = match method {
                CodeMethod::Hello => CodeResult::Hello(
                    serde_json::from_value::<CodeData<CodeHello>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::HistoryRead => CodeResult::HistoryRead(
                    serde_json::from_value::<CodeData<crate::protocol::HistoryPage>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::MessageTextRead => CodeResult::MessageTextRead(
                    serde_json::from_value::<CodeData<CodeTextChunk>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::StateAck => CodeResult::StateAck(
                    serde_json::from_value::<CodeData<crate::protocol::AckReceipt>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::Shutdown => CodeResult::Shutdown(
                    serde_json::from_value::<CodeData<crate::protocol::ShutdownReceipt>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeSnapshot => CodeResult::CodeSnapshot(
                    serde_json::from_value::<CodeData<CodeSnapshot>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeProjectsPage => CodeResult::CodeProjectsPage(
                    serde_json::from_value::<CodeData<CodePage<CodeProject>>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTasksPage => CodeResult::CodeTasksPage(
                    serde_json::from_value::<CodeData<CodePage<CodeTask>>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTaskRead => CodeResult::CodeTaskRead(
                    serde_json::from_value::<CodeData<CodeSectionPage>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeProjectCreate => CodeResult::CodeProjectCreate(
                    serde_json::from_value::<MutationReceipt<CodeProjectCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeProjectOpen => CodeResult::CodeProjectOpen(
                    serde_json::from_value::<MutationReceipt<CodeProjectCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeProjectSelect => CodeResult::CodeProjectSelect(
                    serde_json::from_value::<MutationReceipt<CodeProjectCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTaskSelect => CodeResult::CodeTaskSelect(
                    serde_json::from_value::<MutationReceipt<CodeTaskSelectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTaskCreate => CodeResult::CodeTaskCreate(
                    serde_json::from_value::<MutationReceipt<CodeTaskSelectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTaskRename => CodeResult::CodeTaskRename(
                    serde_json::from_value::<MutationReceipt<CodeTaskRenameEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTaskFlags => CodeResult::CodeTaskFlags(
                    serde_json::from_value::<MutationReceipt<CodeTaskFlagsEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeTaskDelete => CodeResult::CodeTaskDelete(
                    serde_json::from_value::<MutationReceipt<CodeTaskDeleteEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeSidebarMove => CodeResult::CodeSidebarMove(
                    serde_json::from_value::<MutationReceipt<CodeSidebarMoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeInstructionsSet => CodeResult::CodeInstructionsSet(
                    serde_json::from_value::<MutationReceipt<CodeInstructionsSetEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeMemoriesSet => CodeResult::CodeMemoriesSet(
                    serde_json::from_value::<MutationReceipt<CodeMemoriesSetEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeLessonPropose => CodeResult::CodeLessonPropose(
                    serde_json::from_value::<MutationReceipt<CodeLessonProposeEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeLessonDecide => CodeResult::CodeLessonDecide(
                    serde_json::from_value::<MutationReceipt<CodeLessonProposeEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreesRead => CodeResult::CodeWorktreesRead(
                    serde_json::from_value::<CodeData<CodeWorktrees>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreeCreate => CodeResult::CodeWorktreeCreate(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreeOpen => CodeResult::CodeWorktreeOpen(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeOpenEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreeRecover => CodeResult::CodeWorktreeRecover(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreeArchive => CodeResult::CodeWorktreeArchive(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreeRestore => CodeResult::CodeWorktreeRestore(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorktreeSetup => CodeResult::CodeWorktreeSetup(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeSetupEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeHistoryFind => CodeResult::CodeHistoryFind(
                    serde_json::from_value::<CodeData<CodeHistoryFind>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChatsSearch => CodeResult::CodeChatsSearch(
                    serde_json::from_value::<CodeData<CodePage<CodeChatSearchRow>>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeContextInspect => CodeResult::CodeContextInspect(
                    serde_json::from_value::<CodeData<CodeContext>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeContextRecentPrepare => CodeResult::CodeContextRecentPrepare(
                    serde_json::from_value::<MutationReceipt<CodeContextRecentPrepareEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeContextRecentStage => CodeResult::CodeContextRecentStage(
                    serde_json::from_value::<MutationReceipt<CodeContextRecentStageEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeContextRecentRemove => CodeResult::CodeContextRecentRemove(
                    serde_json::from_value::<MutationReceipt<CodeContextRecentRemoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeContextRecentPreference => CodeResult::CodeContextRecentPreference(
                    serde_json::from_value::<MutationReceipt<CodeContextRecentPreferenceEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeDraftSave => CodeResult::CodeDraftSave(
                    serde_json::from_value::<MutationReceipt<CodeDraftSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeDraftTransfer => CodeResult::CodeDraftTransfer(
                    serde_json::from_value::<MutationReceipt<CodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePromptsRead => CodeResult::CodePromptsRead(
                    serde_json::from_value::<CodeData<CodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePromptsPark => CodeResult::CodePromptsPark(
                    serde_json::from_value::<MutationReceipt<CodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePromptsRestore => CodeResult::CodePromptsRestore(
                    serde_json::from_value::<MutationReceipt<CodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePromptsRemove => CodeResult::CodePromptsRemove(
                    serde_json::from_value::<MutationReceipt<CodeShelf>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImageImport => CodeResult::CodeImageImport(
                    serde_json::from_value::<MutationReceipt<CodeImage>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImageRead => CodeResult::CodeImageRead(
                    serde_json::from_value::<CodeData<CodeImageChunk>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImportPrepare => CodeResult::CodeImportPrepare(
                    serde_json::from_value::<MutationReceipt<CodeImportPreview>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImportRead => CodeResult::CodeImportRead(
                    serde_json::from_value::<CodeData<CodeImportRead>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImportSearch => CodeResult::CodeImportSearch(
                    serde_json::from_value::<CodeData<CodePage<CodeImportConversation>>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImportConfirm => CodeResult::CodeImportConfirm(
                    serde_json::from_value::<MutationReceipt<CodeImportConfirmation>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImportDiscard => CodeResult::CodeImportDiscard(
                    serde_json::from_value::<MutationReceipt<CodeImportDiscardEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeImportRemove => CodeResult::CodeImportRemove(
                    serde_json::from_value::<MutationReceipt<CodeImportRemoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewDiff => CodeResult::CodeReviewDiff(
                    serde_json::from_value::<CodeData<CodeSourceFile>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewFile => CodeResult::CodeReviewFile(
                    serde_json::from_value::<CodeData<CodeFileReview>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewFilePage => CodeResult::CodeReviewFilePage(
                    serde_json::from_value::<CodeData<CodeFilePage>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewCheckpoint => CodeResult::CodeReviewCheckpoint(
                    serde_json::from_value::<CodeData<CodeCheckpoint>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewRun => CodeResult::CodeReviewRun(
                    serde_json::from_value::<CodeData<CodeRunReview>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewFeedback => CodeResult::CodeReviewFeedback(
                    serde_json::from_value::<CodeData<CodeFeedback>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeOutputRead => CodeResult::CodeOutputRead(
                    serde_json::from_value::<CodeData<CodeOutput>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeSourceNavigate => CodeResult::CodeSourceNavigate(
                    serde_json::from_value::<CodeData<CodeSemantic>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePlanUpdate => CodeResult::CodePlanUpdate(
                    serde_json::from_value::<MutationReceipt<CodePlanUpdateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePlanApprove => CodeResult::CodePlanApprove(
                    serde_json::from_value::<MutationReceipt<CodePlanApproveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewMark => CodeResult::CodeReviewMark(
                    serde_json::from_value::<MutationReceipt<CodeReviewMarkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewAccept => CodeResult::CodeReviewAccept(
                    serde_json::from_value::<MutationReceipt<CodeReviewAcceptEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeCheckpointRestore => CodeResult::CodeCheckpointRestore(
                    serde_json::from_value::<MutationReceipt<CodeCheckpointRestoreEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeActionsRead => CodeResult::CodeActionsRead(
                    serde_json::from_value::<CodeData<CodeActions>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeActionsSave => CodeResult::CodeActionsSave(
                    serde_json::from_value::<MutationReceipt<CodeActionsSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeActionsRun => CodeResult::CodeActionsRun(
                    serde_json::from_value::<MutationReceipt<CodeActionsRunEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeValidationSave => CodeResult::CodeValidationSave(
                    serde_json::from_value::<MutationReceipt<CodeValidationSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeValidationRun => CodeResult::CodeValidationRun(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeSetupEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeCheckRun => CodeResult::CodeCheckRun(
                    serde_json::from_value::<MutationReceipt<CodeWorktreeSetupEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeCheckCancel => CodeResult::CodeCheckCancel(
                    serde_json::from_value::<MutationReceipt<CodeCheckCancelEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePreviewStart => CodeResult::CodePreviewStart(
                    serde_json::from_value::<MutationReceipt<CodePreviewStartEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePreviewStop => CodeResult::CodePreviewStop(
                    serde_json::from_value::<MutationReceipt<CodePreviewStopEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodePreviewInspect => CodeResult::CodePreviewInspect(
                    serde_json::from_value::<MutationReceipt<CodePreviewInspectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeConnect => CodeResult::CodeRuntimeConnect(
                    serde_json::from_value::<MutationReceipt<CodeRuntimeConnectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeDisconnect => CodeResult::CodeRuntimeDisconnect(
                    serde_json::from_value::<MutationReceipt<CodeRuntimeDisconnectEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeAccess => CodeResult::CodeRuntimeAccess(
                    serde_json::from_value::<MutationReceipt<CodeRuntimeAccessEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeOptions => CodeResult::CodeRuntimeOptions(
                    serde_json::from_value::<MutationReceipt<CodeRuntimeOptionsEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeModels => CodeResult::CodeRuntimeModels(
                    serde_json::from_value::<MutationReceipt<CodeRuntimeModelsEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeMessageSend => CodeResult::CodeMessageSend(
                    serde_json::from_value::<MutationReceipt<CodeMessageSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeApproval => CodeResult::CodeRuntimeApproval(
                    serde_json::from_value::<MutationReceipt<UnavailableEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRuntimeInput => CodeResult::CodeRuntimeInput(
                    serde_json::from_value::<MutationReceipt<CodeRuntimeInputEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueAdd => CodeResult::CodeQueueAdd(
                    serde_json::from_value::<MutationReceipt<CodeQueueAddEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueMove => CodeResult::CodeQueueMove(
                    serde_json::from_value::<MutationReceipt<CodeQueueMoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueBeginEdit => CodeResult::CodeQueueBeginEdit(
                    serde_json::from_value::<MutationReceipt<CodeQueueBeginEditEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueEdit => CodeResult::CodeQueueEdit(
                    serde_json::from_value::<MutationReceipt<CodeQueueAddEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueSend => CodeResult::CodeQueueSend(
                    serde_json::from_value::<MutationReceipt<CodeQueueSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueSteer => CodeResult::CodeQueueSteer(
                    serde_json::from_value::<MutationReceipt<CodeQueueSteerEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueRemove => CodeResult::CodeQueueRemove(
                    serde_json::from_value::<MutationReceipt<CodeQueueRemoveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueuePause => CodeResult::CodeQueuePause(
                    serde_json::from_value::<MutationReceipt<CodeQueuePauseEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueResume => CodeResult::CodeQueueResume(
                    serde_json::from_value::<MutationReceipt<CodeQueueResumeEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueEnabled => CodeResult::CodeQueueEnabled(
                    serde_json::from_value::<MutationReceipt<CodeContextRecentPreferenceEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeMessageSteer => CodeResult::CodeMessageSteer(
                    serde_json::from_value::<MutationReceipt<CodeMessageSteerEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChatFork => CodeResult::CodeChatFork(
                    serde_json::from_value::<MutationReceipt<CodeChatForkEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChatSide => CodeResult::CodeChatSide(
                    serde_json::from_value::<MutationReceipt<CodeChatForkEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeQueueSide => CodeResult::CodeQueueSide(
                    serde_json::from_value::<MutationReceipt<CodeChatForkEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorkflowSave => CodeResult::CodeWorkflowSave(
                    serde_json::from_value::<MutationReceipt<CodeWorkflowSaveEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorkflowDelete => CodeResult::CodeWorkflowDelete(
                    serde_json::from_value::<MutationReceipt<CodeWorkflowDeleteEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorkflowQueue => CodeResult::CodeWorkflowQueue(
                    serde_json::from_value::<MutationReceipt<CodeWorkflowQueueEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeContextHandoff => CodeResult::CodeContextHandoff(
                    serde_json::from_value::<MutationReceipt<CodeContextHandoffEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeGoalSet => CodeResult::CodeGoalSet(
                    serde_json::from_value::<MutationReceipt<CodeGoalSetEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeGoalContinue => CodeResult::CodeGoalContinue(
                    serde_json::from_value::<MutationReceipt<CodeGoalContinueEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeGoalPause => CodeResult::CodeGoalPause(
                    serde_json::from_value::<MutationReceipt<CodeGoalPauseEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewerCreate => CodeResult::CodeReviewerCreate(
                    serde_json::from_value::<MutationReceipt<CodeReviewerCreateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewerIntegrate => CodeResult::CodeReviewerIntegrate(
                    serde_json::from_value::<MutationReceipt<CodeReviewerIntegrateEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeReviewerCancel => CodeResult::CodeReviewerCancel(
                    serde_json::from_value::<MutationReceipt<CodeReviewerCancelEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildInspect => CodeResult::CodeChildInspect(
                    serde_json::from_value::<MutationReceipt<CodeChildInspection>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildSend => CodeResult::CodeChildSend(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildFollowup => CodeResult::CodeChildFollowup(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildInterrupt => CodeResult::CodeChildInterrupt(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildStop => CodeResult::CodeChildStop(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildResume => CodeResult::CodeChildResume(
                    serde_json::from_value::<MutationReceipt<UnavailableEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildReopen => CodeResult::CodeChildReopen(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildClose => CodeResult::CodeChildClose(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildReadResult => CodeResult::CodeChildReadResult(
                    serde_json::from_value::<MutationReceipt<CodeChildSendEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildRetry => CodeResult::CodeChildRetry(
                    serde_json::from_value::<MutationReceipt<CodeChildRetryEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeChildSkip => CodeResult::CodeChildSkip(
                    serde_json::from_value::<MutationReceipt<CodeChildRetryEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeSessionCompact => CodeResult::CodeSessionCompact(
                    serde_json::from_value::<MutationReceipt<CodeSessionCompactEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeSessionRecover => CodeResult::CodeSessionRecover(
                    serde_json::from_value::<MutationReceipt<CodeSessionRecoverEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeWorkStop => CodeResult::CodeWorkStop(
                    serde_json::from_value::<MutationReceipt<CodeWorkStopEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeMcpRead => CodeResult::CodeMcpRead(
                    serde_json::from_value::<CodeData<CodeMcp>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeDiscoveryInspect => CodeResult::CodeDiscoveryInspect(
                    serde_json::from_value::<CodeData<CodeDiscovery>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeActivityRead => CodeResult::CodeActivityRead(
                    serde_json::from_value::<CodeData<CodePage<CodeActivity>>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeActivityMark => CodeResult::CodeActivityMark(
                    serde_json::from_value::<MutationReceipt<CodeActivityMarkEvidence>>(
                        result.clone(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeRefresh => CodeResult::CodeRefresh(
                    serde_json::from_value::<MutationReceipt<CodeRefreshEvidence>>(result.clone())
                        .map_err(|e| e.to_string())?,
                ),
                CodeMethod::CodeErrorClear => CodeResult::CodeErrorClear(
                    serde_json::from_value::<MutationReceipt<CodeErrorClearEvidence>>(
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
dto!(CodeInvalidation {revision:Revision,changed_task_ids:Vec<String>,resync:bool});

pub struct CodeMutationIdentity<'a> {
    pub operation_id: &'a str,
    pub method: CodeMethod,
    pub target: &'a Option<Target>,
    pub outcome: &'a CodeOutcome,
    pub has_value: bool,
    pub has_error: bool,
}
impl CodeResult {
    pub fn mutation_identity(&self) -> Option<CodeMutationIdentity<'_>> {
        match self {
            Self::CodeProjectCreate(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeProjectOpen(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeProjectSelect(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskSelect(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskCreate(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskRename(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskFlags(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeTaskDelete(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeSidebarMove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeInstructionsSet(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeMemoriesSet(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeLessonPropose(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeLessonDecide(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeCreate(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeOpen(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeRecover(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeArchive(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeRestore(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorktreeSetup(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentPrepare(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentStage(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentRemove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextRecentPreference(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeDraftSave(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeDraftTransfer(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePromptsPark(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePromptsRestore(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePromptsRemove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImageImport(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportPrepare(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportConfirm(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportDiscard(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeImportRemove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePlanUpdate(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePlanApprove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewMark(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewAccept(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeCheckpointRestore(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeActionsSave(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeActionsRun(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeValidationSave(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeValidationRun(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeCheckRun(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeCheckCancel(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePreviewStart(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePreviewStop(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodePreviewInspect(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeConnect(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeDisconnect(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeAccess(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeOptions(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeModels(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeMessageSend(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeApproval(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRuntimeInput(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueAdd(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueMove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueBeginEdit(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueEdit(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueSend(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueSteer(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueRemove(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueuePause(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueResume(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueEnabled(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeMessageSteer(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChatFork(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChatSide(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeQueueSide(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkflowSave(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkflowDelete(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkflowQueue(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeContextHandoff(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeGoalSet(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeGoalContinue(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeGoalPause(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewerCreate(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewerIntegrate(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeReviewerCancel(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildInspect(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildSend(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildFollowup(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildInterrupt(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildStop(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildResume(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildReopen(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildClose(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildReadResult(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildRetry(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeChildSkip(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeSessionCompact(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeSessionRecover(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeWorkStop(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeActivityMark(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeRefresh(r) => Some(CodeMutationIdentity {
                operation_id: &r.operation_id,
                method: r.method,
                target: &r.target,
                outcome: &r.outcome,
                has_value: r.value.is_some(),
                has_error: r.error.is_some(),
            }),
            Self::CodeErrorClear(r) => Some(CodeMutationIdentity {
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
