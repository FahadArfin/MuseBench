//! Disposable ordinary Code view. No fixture host or provider capabilities.
#[path="ordinary_code_preview.rs"]
mod local_preview;
#[path="ordinary_managed_git_view.rs"]
mod managed_git_view;
use crate::accessibility::DirectButtonActivation;
use crate::ordinary_code_actor::{OrdinaryClose, OrdinaryCodeActor, OrdinaryEvent, OrdinaryTicket, RecoveryTicket, RetirementTicket, WorkPage, WorkTicket, WorkPreview, WorkPreviewTicket, WorkRenameTicket, WorkCreateTicket, WorkCreateResult, WorkQuery, OfficeExportTicket, OfficeExportResult, TemplatePage, TemplateTicket, TemplateItem, BrandPage, BrandKit, BrandTicket, SavedAssetPage, SavedAssetTicket, SavedRasterTicket, SavedJobPage, SavedJobTicket};
use crate::ordinary_code_actor::{DraftAttachmentRemoval,DraftAttachmentTicket};
use gpui_kit::{component::{button::Button,input::{Input,InputEvent,InputState,Textarea,TextareaState},Disableable},prelude::FluentBuilder,*};
use musebench_core::{ordinary_code_protocol::*,protocol::{HistoryPage,MessagePreview,Revision}};
use std::time::Duration;
use musebench_bridge::HostError;
use musebench_platform::ordinary_profile::{OrdinaryRecoveryRead,OrdinaryRecoveryError};

#[path="ordinary_stopped_close.rs"]
mod stopped_close;
#[path="ordinary_full_spaces_parked.rs"]
mod full_spaces_parked;
#[path="ordinary_message_format.rs"]
mod message_format;
#[path="ordinary_draft_image_view.rs"] mod draft_image_preview;
#[path="ordinary_draft_file_view.rs"] mod draft_file_view;
#[path="ordinary_draft_image_upload_view.rs"] mod draft_image_upload;

#[path="ordinary_render_view.rs"] mod saved_media_render;

#[path="ordinary_personal_view.rs"] mod ordinary_personal;

#[path="ordinary_editor_view.rs"]
mod ordinary_editor;

#[path="ordinary_finance_view.rs"]
mod finance;
pub(crate) use finance::saved_report_details;
#[path="ordinary_sites_view.rs"] pub(crate) mod sites;
use sites::SitesControls;
#[path="ordinary_sites_preview_view.rs"] pub(crate) mod sites_preview;
#[path="ordinary_spaces_view.rs"] pub(crate) mod spaces;
use spaces::SpacesControls;

#[path="ordinary_memories.rs"]
mod memories;

#[path="ordinary_appearance.rs"]
mod appearance;

#[path="ordinary_worktree_restore.rs"]
mod worktree_restore;
#[path="ordinary_speech_view.rs"]
mod speech;
#[path="ordinary_schedules_view.rs"] mod schedules;
#[path="ordinary_handoff_view.rs"]
mod handoff;
#[path="ordinary_recent_context_view.rs"]
mod recent_context;
#[path="ordinary_draft_context_view.rs"]
mod draft_context;
#[path="ordinary_project_declarations_view.rs"] mod declarations;
#[path="ordinary_context_view.rs"]
mod saved_context;
#[path="ordinary_task_details.rs"]
mod task_details;
#[path="ordinary_queue_view.rs"] mod saved_queue;
#[path="ordinary_queue_add_view.rs"] mod queue_add;
#[path="ordinary_journal_view.rs"] mod journal;
#[path="ordinary_exec_plan_view.rs"] mod exec_plan_ui;
#[path="ordinary_transcript_view.rs"] mod transcript_export;
#[path="ordinary_side_chat_view.rs"] mod side_chats;
#[path="ordinary_source_navigation.rs"] mod source_navigation;
#[path="ordinary_conversation_import_view.rs"] mod conversation_import;
#[path="ordinary_muse_cli_picker.rs"] mod muse_cli_picker;
#[path="ordinary_office_import_view.rs"] mod office_import;
#[path="ordinary_imported_view.rs"]
mod imported_history;
#[path="ordinary_draft_attachments.rs"]
mod draft_attachments;
#[path="ordinary_tool_groups.rs"] mod tool_groups;
pub(crate) use tool_groups::{ToolGroup,TOOL_GROUPS};
// A referenced or shortened field cannot authorize an edit of the complete record.
fn incomplete_projection(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(fields) => {
            fields.get("kind").is_some_and(|kind| kind == "contentRef")
                || ["truncated", "shortened"]
                    .iter()
                    .any(|key| fields.get(*key).and_then(|v| v.as_bool()) == Some(true))
                || fields.values().any(incomplete_projection)
        }
        serde_json::Value::Array(items) => items.iter().any(incomplete_projection),
        _ => false,
    }
}

enum Pending { ExecPlan(exec_plan_ui::InFlight), JournalSend(PromptRefresh), ReviewerIntegrate, PreviewStart, PreviewStop, PreviewInspect, PreviewAccept, CreateTutorial, ReviewFiles(Target,String,usize), ReviewPage(Target,String,usize,String), SourceOpen(source_navigation::Open), SourceQuery, CapturedOutput(captured_output::Request), ImportRemove, Workflow, SideReview(side_chats::SideReview), SideCreate(Target), QueueAdd(PromptRefresh), QueueMutation, PlanUpdate(saved_plan::SavedPlan), PlanApprove(String), StopLocalCheck, Worktrees(Target,String), WorktreeOpen, WorktreeRestore, Memories(String), ActionsRead(Target,String), ActionsSave, RuntimeOptions, ModelCatalog(Target,String), ExecChange { owner:Target, selection:String, connect:bool }, GoalSet, GoalPause, Details { target:Target, selection:String, section:task_details::Section }, ArchivedTasks(String,bool), ChatArchive(bool), ProjectInstructions(String), ChatMetadata(Option<String>), Find { query:String, serial:u64, target:Target, selection:String }, Context { message_id:String, serial:u64, target:Target, selection:String }, Search {query:String,serial:u64,target:Option<Target>,selection:String,append:bool}, Prompt(PromptRefresh), Snapshot(bool), Projects, Tasks, Select, CreateProject, CreateTask, Shelf(Option<bool>), History { older: bool }, Text(String), Save(String,bool), Ack }
struct PromptRefresh { target:Target, selection:String, baseline:String }
struct HistoryReveal { message_id:String, target:Target, selection:String, query_serial:u64, epoch:u64 }
#[derive(Debug, PartialEq, Eq)]
enum RevealStep { Show(usize), LoadOlder, Unavailable }
fn reveal_current(reveal:&HistoryReveal, target:Option<&Target>, selection:&str, serial:u64, epoch:u64)->bool {
    reveal.epoch==epoch && reveal.query_serial==serial && reveal.selection==selection
        && target.is_some_and(|target| target.project_id==reveal.target.project_id && target.task_id==reveal.target.task_id)
}
fn reveal_step(messages:&[MessagePreview], message_id:&str, has_cursor:bool)->RevealStep {
    if let Some(index)=messages.iter().position(|message|message.id==message_id) { RevealStep::Show(index) }
    else if has_cursor && messages.len()<500 { RevealStep::LoadOlder }
    else { RevealStep::Unavailable }
}
fn preserve_prompt_input(baseline:&str,actual:&str,composing:bool)->bool { composing || baseline!=actual }
fn attachment_rows(message: &MessagePreview, scope: &str, owner: &str) -> Vec<AnyElement> {
    message.attachments.iter().enumerate().map(|(index, attachment)| {
        let name = attachment.name.trim();
        let name = if name.is_empty() { "Unnamed attachment" } else { name };
        let mime = attachment.mime.trim();
        let label = if mime.is_empty() { name.to_owned() } else { format!("{name} · {mime}") };
        let accessible = format!("Attachment {} for {owner}, {label}", index + 1);
        let id = SharedString::from(format!("ordinary.{scope}.attachment.{}.{index}", message.id));
        div().id(id).role(Role::Group).aria_label(accessible)
            .child(format!("Attachment · {label}")).into_any_element()
    }).collect()
}
fn accessible_message_role(role:&str)->&'static str {match role {"user"=>"you","assistant"=>"assistant","system"=>"system","tool"=>"tool",_=>"message"}}
#[path="ordinary_accessible_text.rs"] mod accessible_text;
use accessible_text::accessible_message_chunks;
// Format only structured fields supplied by the retained review projection.
// Logs and file bodies stay with the source and are never interpreted as proof.
fn review_label(value:&str)->String {let mut chars=value.chars();let mut out:String=chars.by_ref().take(512).collect();if chars.next().is_some(){out.push_str("…");}out}
fn review_rows(review:&OrdinaryCodeReviewSection)->Vec<String>{
    let mut rows=vec![format!("Saved source revision: {}",review_label(&review.revision)),format!("Plan approved: {}",if review.plan_approved{"yes"}else{"no"})];
    rows.push(format!("Accepted revision: {}",review.accepted_revision.as_deref().map(review_label).unwrap_or_else(||"none recorded".into())));
    rows.push(format!("Preview revision: {}",review.preview_revision.as_deref().map(review_label).unwrap_or_else(||"none recorded".into())));
    match &review.changes {
        OrdinaryCodeData::Inline(items) if items.is_empty()=>rows.push("No saved changed files.".into()),
        OrdinaryCodeData::Inline(items)=>for item in items.iter().take(100){let mut line=format!("File: {} · {}",review_label(&item.path),item.status.as_deref().map(review_label).unwrap_or_else(||"status unavailable".into()));if let (Some(a),Some(d))=(item.additions,item.deletions){line.push_str(&format!(" · +{a} / -{d}"));}if let Some(reviewed)=item.reviewed{line.push_str(if reviewed{" · reviewed"}else{" · not reviewed"});}if item.stale==Some(true){line.push_str(" · stale");}rows.push(line);},
        OrdinaryCodeData::Reference(_)=>rows.push("Saved file list is too large to display here.".into()),
    }
    let check_line=|prefix:&str,check:&OrdinaryCodeCheck|format!("{}: {} · {} · revision {}{}",prefix,check.script.as_deref().map(review_label).unwrap_or_else(||review_label(&check.id)),review_label(&check.status),review_label(&check.revision),check.exit_code.map(|code|format!(" · exit {code}")).unwrap_or_default());
    if let Some(check)=&review.check{rows.push(check_line("Current saved check",check));}
    match &review.checks {
        OrdinaryCodeData::Inline(items) if items.is_empty()&&review.check.is_none()=>rows.push("No saved check results.".into()),
        OrdinaryCodeData::Inline(items)=>for check in items.iter().take(100){rows.push(check_line("Saved check",check));},
        OrdinaryCodeData::Reference(_)=>rows.push("Saved check list is too large to display here.".into()),
    }
    match &review.checkpoints {
        OrdinaryCodeData::Inline(items) if items.is_empty()=>rows.push("No saved checkpoints.".into()),
        OrdinaryCodeData::Inline(items)=>for checkpoint in items.iter().take(100){rows.push(format!("Checkpoint: {} · revision {} · {}",review_label(&checkpoint.title),review_label(&checkpoint.revision),review_label(&checkpoint.created_at)));},
        OrdinaryCodeData::Reference(_)=>rows.push("Saved checkpoint list is too large to display here.".into()),
    }
    rows
}
struct RecoveryInsertion { target:Target, selection:String, after:String, revision:Revision, mode:String, recovery:OrdinaryRecoveryRead }
fn js_whitespace(c:char)->bool { matches!(c, '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}') }
fn prompt_editable(draft:&OrdinaryCodeDraft)->bool {
    // The mutation type accepts complete attachment records. Paged content
    // references, including references nested in annotations, cannot decode.
    serde_json::to_value(draft)
        .and_then(serde_json::from_value::<OrdinaryCodePromptsParkParamsExpected>)
        .is_ok()
}
fn draft_attachment_count<T>(items:&OrdinaryCodeList<T>)->String {
    match items {
        OrdinaryCodeData::Inline(items)=>items.len().to_string(),
        OrdinaryCodeData::Reference(reference)=>match reference.records {
            Some(records) if records<=9_007_199_254_740_991=>format!("{records} reported (details not loaded)"),
            _=>"count unavailable (details not loaded)".into(),
        },
    }
}
// This is a summary of the reviewed source, never authority to replace an
// attachment. Text-only saves retain even opaque source records unchanged.
fn current_draft_shelf<'a>(reviewed:Option<&'a (Target,String,OrdinaryCodeShelf)>,target:Option<&Target>,selection:Option<&str>,revision:Option<Revision>,stale:bool)->Option<&'a (Target,String,OrdinaryCodeShelf)> {
    reviewed.filter(|(owner,reviewed_selection,shelf)|!stale
        && target.is_some_and(|target|target.project_id==owner.project_id&&target.task_id==owner.task_id)
        && selection==Some(reviewed_selection.as_str())&&revision==Some(shelf.draft_revision))
}
fn draft_attachment_summary(reviewed:Option<&(Target,String,OrdinaryCodeShelf)>,target:Option<&Target>,selection:Option<&str>,revision:Option<Revision>,stale:bool)->String {
    let current=current_draft_shelf(reviewed,target,selection,revision,stale);
    let Some((_,_,shelf))=current else {return "Draft attachment summary unavailable until the selected draft is refreshed.".into();};
    let (files,images,annotations,mode)=match shelf.draft.as_ref() {
        Some(draft)=>(draft_attachment_count(&draft.files),draft_attachment_count(&draft.images),draft.annotations.as_ref().map(draft_attachment_count).unwrap_or_else(||"0".into()),match draft.mode.as_str(){"plan"=>"plan","chat"=>"chat",_=>"unavailable"}),
        None=>("0".into(),"0".into(),"0".into(),"chat"),
    };
    format!("Files: {files} · Images: {images} · Browser annotations: {annotations}. Saved mode: {mode}. Text edits keep these attachments and their metadata. Review saved draft attachments to remove an item.")
}
// Full insertion only; overflow remains in recovery.
fn append_recovery(before:&str,words:&str)->Option<String>{
    if words.is_empty(){return None;}
    let space=!before.is_empty()&&!before.chars().last().is_some_and(js_whitespace)&&!words.chars().next().is_some_and(js_whitespace);
    let units=before.encode_utf16().count().checked_add(words.encode_utf16().count())?.checked_add(usize::from(space))?;
    if units>16000{return None;}Some(format!("{before}{}{words}",if space{" "}else{""}))
}
#[path="ordinary_validation_view.rs"] mod local_validation;
#[path="ordinary_lesson_view.rs"] mod local_lessons;
#[path="ordinary_chat_lifecycle_view.rs"] mod chat_lifecycle;
#[path="ordinary_project_open_view.rs"] mod existing_project;
#[path="ordinary_review_run_view.rs"] mod saved_run;
#[path="ordinary_captured_output.rs"] mod captured_output;
#[path="ordinary_plan_view.rs"] mod saved_plan;
#[path="ordinary_workflow_view.rs"] mod workflow;
pub struct OrdinaryCodeView {
    preview_ui:local_preview::PreviewUi,
    validation: local_validation::ValidationUi,
    lesson_ui: local_lessons::LessonUi,
    lifecycle: chat_lifecycle::LifecycleUi,
    project_picker: existing_project::ProjectPicker,
    workflow_ui: workflow::WorkflowUi,
    draft_transfer: handoff::TransferUi,
    handoff: handoff::HandoffUi,
    draft_context: draft_context::DraftContextUi,
    recent_context: recent_context::RecentUi,
    saved_run_review: saved_run::ReviewUi,
    captured_outputs:captured_output::OutputUi,
    plan_editor: Option<saved_plan::PlanEditor>,
    formatted_message: Option<message_format::FormattedMessage>,
    actor: OrdinaryCodeActor, editor:ordinary_editor::OrdinaryEditorUi, finance:finance::FinanceUi, sites:sites::SitesUi, sites_preview:sites_preview::SitesPreviewUi, spaces:spaces::SpacesUi, parked_spaces_review:Option<[u8;32]>, appearance:appearance::AppearanceUi, memories:memories::MemoriesUi, speech:speech::SpeechUi, snapshot:Option<OrdinaryCodeSnapshot>, tools_group:Option<ToolGroup>,
    declarations: declarations::DeclarationsUi,
    context_section: saved_context::Section, schedules:schedules::SchedulesUi,
    sidebar_hidden: bool, search_all_chats: bool, search_archived: bool,
    work_scroll: ScrollHandle, work_page_start: ScrollAnchor,
    worktrees:Option<(Target,String,Vec<OrdinaryCodeWorktree>)>, worktree_unknown:bool, worktree_restore:worktree_restore::RestoreState, managed_git:managed_git_view::ManagedGitUi,
    projects:Vec<OrdinaryCodeProject>, tasks:Vec<OrdinaryCodeTask>, archived_tasks:Vec<OrdinaryCodeTask>, archived_cursor:Option<String>, archived_project:Option<String>, show_archived:bool, archive_confirm:Option<(Target,String)>, projects_cursor:Option<String>, tasks_cursor:Option<String>,
    history:Vec<MessagePreview>, history_cursor:Option<String>, history_scroll:ScrollHandle, history_anchor:Option<String>, history_total:u64, bodies:std::collections::BTreeMap<String,String>, body_revisions:std::collections::BTreeMap<String,String>, body_complete:std::collections::BTreeSet<String>, body_truncated:std::collections::BTreeSet<String>, text_cursor:Option<String>, text_ref:Option<String>,
    image_note:Entity<InputState>, input:Entity<TextareaState>, instructions_input:Entity<TextareaState>, action_input:Entity<TextareaState>, goal_input:Entity<TextareaState>, project_input:Entity<InputState>, chat_input:Entity<InputState>, rename_input:Entity<InputState>, find_input:Entity<InputState>, work_input:Entity<InputState>, work_rename_input:Entity<InputState>, asset_input:Entity<InputState>, _subscriptions:Vec<Subscription>, project_name:String, chat_request:String, rename_title:String, rename_owner:Option<(Target,String)>, instructions_text:String, instructions_saved:String, instructions_owner:Option<(Target,String)>, action_text:String, goal_text:String, goal_saved:String, actions_review:Option<(Target,String,OrdinaryCodeActions)>, actions_uncertain:bool, instructions_uncertain:bool, metadata_uncertain:bool, metadata_reviewing:bool, syncing:bool, draft:String, saved:String, draft_revision:Option<Revision>, draft_mode:String,
    editable:bool, stale:bool, closing:bool, creation_uncertain:bool, creation_reviewed:bool, tutorial_review:Option<(serde_json::Value,String,u64)>, actor_stopped:bool, stopped_close:stopped_close::StoppedClose, close_started:bool, retained_draft:Option<(Target,String)>, close_ticket:Option<OrdinaryClose>, close_result:Option<bool>,
    recovery_request:Option<(Target,String,u64,RecoveryTicket)>, recovery_text:Option<String>, recovery_message:Option<String>, recovery_insertion:Option<RecoveryInsertion>, recovery_confirmation_waiting:bool, recovery_read:Option<OrdinaryRecoveryRead>, retirement_candidate:Option<RecoveryInsertion>, retirement_ticket:Option<RetirementTicket>, retirement_unknown:bool,
    details:Option<task_details::Details>, saved_queue:saved_queue::QueueUi,queue_add:queue_add::QueueAddUi,side_chats:side_chats::SideChatUi,source_navigation:source_navigation::SourceUi,
    transcript:transcript_export::ExportUi, conversation_import:conversation_import::ImportUi, muse_cli:muse_cli_picker::Picker, catalog_view:Option<muse_cli_picker::CatalogView>,plan_connection:Option<(Target,String)>,runtime_notice:Option<(Target,String,String)>,runtime_reread:Option<(Target,String)>, office_import:office_import::OfficeImportUi, imported_history:imported_history::ImportedHistory, find_query:String, find_serial:u64, find_result:Option<OrdinaryCodeHistoryFind>, history_reveal:Option<HistoryReveal>, history_context:Option<(String,Vec<MessagePreview>)>, search_rows:Vec<OrdinaryCodeChatSearchRow>, search_cursor:Option<String>, reviewed_shelf:Option<(Target,String,OrdinaryCodeShelf)>, draft_image:Option<draft_image_preview::Preview>,draft_annotation_ticket:Option<crate::ordinary_code_actor::DraftImageAttachTicket>,draft_attachment_removal:Option<DraftAttachmentTicket>,draft_files:draft_file_view::Picker,draft_image_picker:draft_image_upload::Picker, attachment_review:Option<(Target,String,Revision)>, attachment_detail:Option<draft_attachments::DetailReview>, prompt_review_required:bool, prompt_refresh:Option<PromptRefresh>, prompt_refresh_blocked:bool,
    work_rename_owner:Option<(String,Revision,u64)>, work_edit_paragraph:Option<(String,String)>, work_rename_text:String, work_rename_ticket:Option<(String,WorkRenameTicket)>, work_rename_unknown:bool, work_create_ticket:Option<WorkCreateTicket>, work_create_open:Option<WorkCreateResult>, work_create_unknown:bool,
    personal:ordinary_personal::OrdinaryPersonalUi,
    media_render:saved_media_render::RenderUi,
    saved_export_intent:Option<(String,Revision,u64,&'static str)>, office_export_ticket:Option<OfficeExportTicket>,
    editor_open_intent:Option<(String,Revision,u64,bool,&'static str)>, work_page:Option<WorkPage>, work_ticket:Option<WorkTicket>, work_selected:Option<String>, work_refresh:bool, work_preview:Option<WorkPreview>, work_open_ticket:Option<WorkPreviewTicket>, work_query:WorkQuery, work_scope:u64, work_ticket_scope:u64, work_open_scope:u64, work_touched:bool, work_expanded:bool, work_search_pending:bool, template_mode:bool, template_favorites:bool, template_page:Option<TemplatePage>, template_detail:Option<TemplateItem>, template_ticket:Option<(u64,bool,TemplateTicket)>, template_search_pending:bool, brand_mode:bool, brand_page:Option<BrandPage>, brand_detail:Option<BrandKit>, brand_ticket:Option<(u64,bool,BrandTicket)>, brand_search_pending:bool, job_mode:bool, job_page:Option<SavedJobPage>, job_ticket:Option<(u64,SavedJobTicket)>, job_search_pending:bool,
    asset_open:bool, asset_query:String, asset_scope:u64, asset_page:Option<SavedAssetPage>, asset_ticket:Option<(u64,bool,SavedAssetTicket)>, asset_search_pending:bool, asset_image:Option<(String,std::sync::Arc<Image>)>, asset_image_ticket:Option<(u64,String,SavedRasterTicket)>,
    pending:Option<(Pending,OrdinaryTicket,u64)>, pending_ack:Option<Revision>, event_epoch:u64, actions_refresh_after_snapshot:bool, session_refresh_after_snapshot:bool, status:String,
}
impl OrdinaryCodeView {
    pub(crate) fn show_startup_group(&mut self,group:Option<ToolGroup>){self.tools_group=group;}
    pub(crate) fn show_startup_personal(&mut self){self.personal.open_when_ready=true;}
    pub fn new(actor:OrdinaryCodeActor,window:&mut Window,cx:&mut Context<Self>)->Self {
        let input=cx.new(|cx|TextareaState::new(window,cx).auto_grow(3,6).placeholder("Write a draft; Enter inserts a new line"));
        let subscription=cx.subscribe_in(&input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing&&this.editable{this.draft=input.read(cx).value().to_string();this.retirement_candidate=None;if this.draft.encode_utf16().count()>16000{this.status="Draft exceeds the supported limit. Shorten it before saving.".into();}if this.recovery_insertion.as_ref().is_some_and(|v|v.after!=this.draft){this.recovery_insertion=None;this.recovery_message=Some("Draft changed. Original recovery remains available for review.".into());}cx.notify();}});
        let finance=finance::FinanceUi::new(window,cx);
        let sites=sites::SitesUi::new(window,cx);
        let spaces=spaces::SpacesUi::new(window,cx);
        let spaces_query_sub=cx.subscribe_in(&spaces.page_search,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let spaces_discussion_sub=cx.subscribe_in(&spaces.discussion_search,window,|this,field,event,w,cx|{
            if matches!(event,InputEvent::PressEnter{secondary:false,shift:false})
                && this.tools_group==Some(ToolGroup::Spaces) && !this.closing && !this.actor_stopped
                && &this.spaces.discussion_search==field {
                this.spaces.find_loaded_comments(w,cx);
                cx.notify();
            } else if matches!(event,InputEvent::Change){cx.notify();}
        });
        let spaces_name_sub=cx.subscribe_in(&spaces.name,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let spaces_display_sub=cx.subscribe_in(&spaces.display,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let spaces_title_sub=cx.subscribe_in(&spaces.title,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let spaces_body_sub=cx.subscribe_in(&spaces.body,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let spaces_comment_sub=cx.subscribe_in(&spaces.comment,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let sites_search_subscription=cx.subscribe_in(&sites.search,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let sites_title_subscription=cx.subscribe_in(&sites.title,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let sites_text_subscription=cx.subscribe_in(&sites.text,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let sites_metadata_slug_subscription=cx.subscribe_in(&sites.metadata_slug,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let sites_metadata_title_subscription=cx.subscribe_in(&sites.metadata_title,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let sites_metadata_description_subscription=cx.subscribe_in(&sites.metadata_description,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
        let finance_input_subscription=cx.subscribe_in(&finance.input,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.changed();cx.notify();}});
        let finance_filter_query_subscription=cx.subscribe_in(&finance.filter_query,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.filter_changed();cx.notify();}});
        let finance_filter_month_subscription=cx.subscribe_in(&finance.filter_month,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.filter_changed();cx.notify();}});
        let finance_filter_currency_subscription=cx.subscribe_in(&finance.filter_currency,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.filter_changed();cx.notify();}});
        let finance_month_subscription=cx.subscribe_in(&finance.overview.month,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.overview.changed();cx.notify();}});
        let finance_account_subscription=cx.subscribe_in(&finance.account,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.changed();cx.notify();}});
        let finance_currency_subscription=cx.subscribe_in(&finance.currency,window,|this,_,event,_,cx|{if matches!(event,InputEvent::Change){this.finance.changed();cx.notify();}});
        let memories=memories::MemoriesUi::new(window,cx);
        let memories_subscription=cx.subscribe_in(&memories.input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{this.memories.text=input.read(cx).value().to_string();cx.notify();}});
        let instructions_input=cx.new(|cx|TextareaState::new(window,cx).auto_grow(2,6).placeholder("Instructions for this project"));
        let instructions_subscription=cx.subscribe_in(&instructions_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{this.instructions_text=input.read(cx).value().to_string();cx.notify();}});
        let action_input=cx.new(|cx|TextareaState::new(window,cx).auto_grow(5,12).placeholder("One named project action definition as JSON"));
        let action_subscription=cx.subscribe_in(&action_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{this.action_text=input.read(cx).value().to_string();cx.notify();}});
        let goal_input=cx.new(|cx|TextareaState::new(window,cx).auto_grow(2,5).placeholder("Local goal for this chat (up to 1,000 characters)"));
        let goal_subscription=cx.subscribe_in(&goal_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{this.goal_text=input.read(cx).value().to_string();cx.notify();}});
        let project_input=cx.new(|cx|InputState::new(window,cx).placeholder("Project name").validate(|text,_|text.chars().count()<=80));
        let chat_input=cx.new(|cx|InputState::new(window,cx).placeholder("New chat request").validate(|text,_|text.encode_utf16().count()<=12000));
        let rename_input=cx.new(|cx|InputState::new(window,cx).placeholder("New chat title").validate(|text,_|text.encode_utf16().count()<=100));
        let rename_subscription=cx.subscribe_in(&rename_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{let next=input.read(cx).value().to_string();if next.is_empty(){this.rename_owner=None;}else if this.rename_title.is_empty(){this.rename_owner=this.snapshot.as_ref().and_then(|s|s.active.clone().map(|owner|(owner,s.selection.clone())));}this.rename_title=next;cx.notify();}});
        let image_note=cx.new(|cx|InputState::new(window,cx).placeholder("Image comment").validate(|text,_|text.encode_utf16().count()<=1000&&!text.contains('\0')));
        let find_input=cx.new(|cx|InputState::new(window,cx).placeholder("Find in this chat").validate(|text,_|text.encode_utf16().count()<=500));
        let find_subscription=cx.subscribe_in(&find_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change){this.find_query=input.read(cx).value().to_string();this.find_serial=this.find_serial.saturating_add(1);this.find_result=None;this.history_reveal=None;this.history_context=None;this.search_rows.clear();this.imported_history.invalidate();this.search_cursor=None;cx.notify();}});
        let work_input=cx.new(|cx|InputState::new(window,cx).placeholder("Search saved Work").validate(|text,_|text.encode_utf16().count()<=500&&!text.contains('\0')));
        let work_subscription=cx.subscribe_in(&work_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.closing {let query=input.read(cx).value().to_string();if this.work_query.query!=query{this.work_query.query=query;this.reset_work_scope();}cx.notify();}});
        let work_rename_input=cx.new(|cx|InputState::new(window,cx).placeholder("New Work title").validate(|text,_|text.len()<=4000&&!text.chars().any(|c|c.is_control())));
        let work_rename_subscription=cx.subscribe_in(&work_rename_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.closing{this.work_rename_text=input.read(cx).value().to_string();cx.notify();}});
        let asset_input=cx.new(|cx|InputState::new(window,cx).placeholder("Search saved assets").validate(|text,_|text.encode_utf16().count()<=200&&!text.contains('\0')));
        let asset_subscription=cx.subscribe_in(&asset_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.closing {let query=input.read(cx).value().to_string();if this.asset_query!=query{this.asset_query=query;this.reset_asset_scope();}cx.notify();}});
        let project_subscription=cx.subscribe_in(&project_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{this.project_name=input.read(cx).value().to_string();cx.notify();}});
        let chat_subscription=cx.subscribe_in(&chat_input,window,|this,input,event,_,cx|{if matches!(event,InputEvent::Change)&&!this.syncing&&!this.closing{this.chat_request=input.read(cx).value().to_string();cx.notify();}});
        let appearance=appearance::AppearanceUi::new(&actor);
        let appearance_subscription=cx.observe_window_appearance(window,|this,window,cx|{if let Some(value)=&this.appearance.current{if value.theme=="system"{crate::settings_destination::apply_appearance_preferences(&value.as_preferences(),window,cx);cx.notify();}}});
        let weak=cx.entity().downgrade();window.on_window_should_close(cx,move|window,cx|{let _=weak.update(cx,|this,cx|{this.begin_close(window,cx);cx.notify();});false});
        cx.spawn_in(window,async move|this,cx|loop{cx.background_executor().timer(Duration::from_millis(25)).await;if this.update_in(cx,|this,window,cx|this.poll(window,cx)).is_err(){break;}}).detach();
        let work_scroll = ScrollHandle::new();
        let work_page_start = ScrollAnchor::for_handle(work_scroll.clone());
        let personal=ordinary_personal::OrdinaryPersonalUi::new(&actor);
        let mut this=Self{preview_ui:Default::default(),workflow_ui:Default::default(),actor,personal,formatted_message:None,validation:Default::default(),lesson_ui:Default::default(),lifecycle:Default::default(),project_picker:Default::default(),draft_transfer:Default::default(),handoff:Default::default(),draft_context:Default::default(),recent_context:Default::default(),saved_run_review:Default::default(),captured_outputs:Default::default(),plan_editor:None,media_render:Default::default(),editor:Default::default(),finance,sites,sites_preview:Default::default(),spaces,parked_spaces_review:None,appearance,memories,work_scroll,work_page_start,speech:Default::default(),snapshot:None,tools_group:None,declarations:Default::default(),context_section:Default::default(),schedules:Default::default(),sidebar_hidden:false,search_all_chats:false,search_archived:false,worktrees:None,worktree_unknown:false,worktree_restore:Default::default(),managed_git:Default::default(),projects:vec![],tasks:vec![],archived_tasks:vec![],archived_cursor:None,archived_project:None,show_archived:false,archive_confirm:None,projects_cursor:None,tasks_cursor:None,history:vec![],history_cursor:None,history_scroll:ScrollHandle::new(),history_anchor:None,history_total:0,bodies:Default::default(),body_revisions:Default::default(),body_complete:Default::default(),body_truncated:Default::default(),text_cursor:None,text_ref:None,image_note,input,instructions_input,action_input,goal_input,project_input,chat_input,rename_input,find_input,work_input,work_rename_input,asset_input,_subscriptions:vec![spaces_query_sub,spaces_discussion_sub,spaces_name_sub,spaces_display_sub,spaces_title_sub,spaces_body_sub,spaces_comment_sub,sites_search_subscription,sites_title_subscription,sites_text_subscription,sites_metadata_title_subscription,sites_metadata_description_subscription,sites_metadata_slug_subscription,finance_filter_query_subscription,finance_filter_month_subscription,finance_filter_currency_subscription,finance_input_subscription,finance_currency_subscription,finance_account_subscription,finance_month_subscription,appearance_subscription,work_rename_subscription,memories_subscription,subscription,instructions_subscription,action_subscription,goal_subscription,project_subscription,chat_subscription,rename_subscription,find_subscription,work_subscription,asset_subscription],project_name:String::new(),chat_request:String::new(),rename_title:String::new(),rename_owner:None,instructions_text:String::new(),instructions_saved:String::new(),instructions_owner:None,action_text:String::new(),goal_text:String::new(),goal_saved:String::new(),actions_review:None,actions_uncertain:false,instructions_uncertain:false,metadata_uncertain:false,metadata_reviewing:false,syncing:false,draft:String::new(),saved:String::new(),draft_revision:None,draft_mode:"chat".into(),editable:false,stale:false,closing:false,creation_uncertain:false,creation_reviewed:false,tutorial_review:None,actor_stopped:false,stopped_close:Default::default(),close_started:false,retained_draft:None,close_ticket:None,close_result:None,recovery_request:None,recovery_text:None,recovery_message:None,recovery_insertion:None,recovery_confirmation_waiting:false,recovery_read:None,retirement_candidate:None,retirement_ticket:None,retirement_unknown:false,details:None,transcript:Default::default(),conversation_import:Default::default(),muse_cli:Default::default(),catalog_view:None,plan_connection:None,runtime_notice:None,runtime_reread:None,office_import:Default::default(),saved_queue:Default::default(),queue_add:Default::default(),side_chats:Default::default(),source_navigation:Default::default(),imported_history:Default::default(),find_query:String::new(),find_serial:0,find_result:None,history_reveal:None,history_context:None,search_rows:vec![],search_cursor:None,reviewed_shelf:None,draft_image:None,draft_annotation_ticket:None,draft_attachment_removal:None,draft_files:Default::default(),draft_image_picker:Default::default(),attachment_review:None,attachment_detail:None,prompt_review_required:false,prompt_refresh:None,prompt_refresh_blocked:false,work_rename_owner:None,work_edit_paragraph:None,work_rename_text:String::new(),work_rename_ticket:None,work_rename_unknown:false,work_create_ticket:None,work_create_open:None,work_create_unknown:false,saved_export_intent:None,office_export_ticket:None,editor_open_intent:None,work_page:None,work_ticket:None,work_selected:None,work_refresh:false,work_preview:None,work_open_ticket:None,work_query:WorkQuery::default(),work_scope:0,work_ticket_scope:0,work_open_scope:0,work_touched:false,work_expanded:false,work_search_pending:false,template_mode:false,template_favorites:false,template_page:None,template_detail:None,template_ticket:None,template_search_pending:false,brand_mode:false,brand_page:None,brand_detail:None,brand_ticket:None,brand_search_pending:false,job_mode:false,job_page:None,job_ticket:None,job_search_pending:false,asset_open:false,asset_query:String::new(),asset_scope:0,asset_page:None,asset_ticket:None,asset_search_pending:false,asset_image:None,asset_image_ticket:None,pending:None,pending_ack:None,event_epoch:0,actions_refresh_after_snapshot:false,session_refresh_after_snapshot:false,status:"Opening ordinary Code…".into()};
        this.refresh();this
    }
    fn send(&mut self,kind:Pending,op:OrdinaryCodeOperation){if self.pending.is_some(){return;}match self.actor.submit(op){Ok(ticket)=>self.pending=Some((kind,ticket,self.event_epoch)),Err(_)=>self.status="The ordinary Code owner is unavailable.".into()}}
    fn active(&self)->Option<Target>{self.snapshot.as_ref()?.active.clone()}
    fn attachment_shelf(&self)->Option<&(Target,String,OrdinaryCodeShelf)> {
        current_draft_shelf(self.reviewed_shelf.as_ref(),self.snapshot.as_ref().and_then(|snapshot|snapshot.active.as_ref()),self.snapshot.as_ref().map(|snapshot|snapshot.selection.as_str()),self.draft_revision,self.stale||self.actor_stopped)
    }
    fn toggle_attachment_review(&mut self) {
        self.close_draft_file_picker();
        let next=self.attachment_shelf().and_then(|loaded|{
            if self.attachment_review.as_ref().is_some_and(|review|draft_attachments::matches(review,loaded)){None}
            else{Some((loaded.0.clone(),loaded.1.clone(),loaded.2.draft_revision))}
        });
        self.draft_image=None;self.attachment_review=next;self.attachment_detail=None;
    }
    fn review_attachment_detail(&mut self,detail:draft_attachments::Detail){
        if self.closing||self.actor_stopped||self.stale||self.pending.is_some(){return;}
        let Some(loaded)=self.attachment_shelf()else{return;};
        if !self.attachment_review.as_ref().is_some_and(|r|draft_attachments::matches(r,loaded))||!draft_attachments::choices(loaded.2.draft.as_ref()).iter().any(|(choice,_)|*choice==detail){return;}
        let binding=(loaded.0.clone(),loaded.1.clone(),loaded.2.draft_revision);
        self.draft_image=None;
        self.attachment_detail=Some(draft_attachments::DetailReview{binding,detail});
    }
    fn remove_draft_attachment(&mut self, removal: DraftAttachmentRemoval, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.actor_stopped || self.stale || self.pending.is_some()
            || self.draft_attachment_removal.is_some() || self.dirty() || self.retained_draft.is_some()
            || self.input.read(cx).value().as_ref() != self.saved.as_str()
        {
            return;
        }
        if self.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
            return;
        }
        let Some(shelf) = self.attachment_shelf() else { return; };
        if !self.attachment_review.as_ref().is_some_and(|review| draft_attachments::matches(review, shelf))
            || shelf.0.project_id != removal.owner.project_id || shelf.0.task_id != removal.owner.task_id
            || shelf.1 != removal.selection || shelf.2.draft_revision != removal.revision
        {
            return;
        }
        self.draft_image = None;
        match self.actor.remove_draft_attachment(removal) {
            Ok(ticket) => {
                self.draft_attachment_removal = Some(ticket);
                self.status = "Removing the saved attachment…".into();
            }
            Err(_) => self.status = "Attachment removal is unavailable.".into(),
        }
    }
    fn poll_draft_attachment_removal(&mut self) -> bool {
        let Some(result) = self.draft_attachment_removal.as_ref().and_then(DraftAttachmentTicket::poll) else {
            return false;
        };
        self.draft_attachment_removal = None;
        self.reviewed_shelf = None;
        self.attachment_review = None;
        self.attachment_detail = None;
        self.stale = true;
        self.status = match result {
            Ok(()) => "Attachment removed. Reloading the saved draft…",
            Err(HostError::Rejected) => "Attachment removal was rejected. Reloading the saved draft…",
            Err(_) => "Attachment removal was unconfirmed. Review the saved draft before retrying.",
        }.into();
        true
    }
    fn dirty(&self)->bool{self.draft!=self.saved}
    fn instructions_dirty(&self)->bool{self.instructions_text!=self.instructions_saved}
    fn review_recovery(&mut self){
        if self.closing||self.stale||self.actor_stopped||self.pending.is_some()||self.recovery_request.is_some(){return;}
        let (Some(target),Some(snapshot))=(self.active(),self.snapshot.as_ref())else{return;};
        let selection=snapshot.selection.clone();self.recovery_read=None;self.retirement_candidate=None;self.recovery_text=None;self.recovery_message=Some("Loading recovered speech…".into());
        match self.actor.review_recovery(target.clone()){Ok(ticket)=>self.recovery_request=Some((target,selection,self.event_epoch,ticket)),Err(_)=>self.recovery_message=Some("Recovered speech is unavailable.".into())}
    }
    fn insert_recovery(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.closing||self.stale||self.actor_stopped||self.pending.is_some()||self.recovery_request.is_some()||self.recovery_insertion.is_some()||self.retained_draft.is_some()||!self.editable{return;}
        let (Some(target),Some(snapshot),Some(revision),Some(words))=(self.active(),self.snapshot.as_ref(),self.draft_revision,self.recovery_text.as_ref())else{return;};
        if !self.recovery_read.as_ref().is_some_and(|read|read.text()==Some(words.as_str())){self.recovery_message=Some("Review recovered speech again before inserting it.".into());return;}
        let selection=snapshot.selection.clone();let actual=self.input.read(cx).value().to_string();
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        if composing||actual!=self.draft {self.recovery_message=Some("Finish editing before inserting recovered speech.".into());return;}
        let Some(after)=append_recovery(&actual,words) else {self.recovery_message=Some("This text cannot fit in the draft. Copy it for manual review.".into());return;};
        let Some(recovery)=self.recovery_read.take()else{return;};
        self.retirement_candidate=None;
        self.syncing=true;self.input.update(cx,|input,cx|input.replace_all(after.clone(),window,cx));self.syncing=false;
        let observed=self.input.read(cx).value().to_string();self.draft=observed.clone();
        if observed!=after {self.retained_draft=Some((target,actual));self.recovery_message=Some("The editor changed the text. The original draft and recovery remain available to copy.".into());return;}
        self.recovery_insertion=Some(RecoveryInsertion{target,selection,after,revision,mode:self.draft_mode.clone(),recovery});
        self.recovery_message=Some("Inserted into the draft. Save it explicitly; the original recovery is still kept.".into());
    }
    fn retire_recovery(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.closing||self.stale||self.actor_stopped||self.pending.is_some()||self.speech.busy()||self.retirement_ticket.is_some()||self.retirement_unknown{return;}
        let Some(candidate)=self.retirement_candidate.take()else{return;};
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        let actual=self.input.read(cx).value().to_string();
        if composing||actual!=candidate.after||self.draft!=candidate.after||self.saved!=candidate.after||self.draft_mode!=candidate.mode||!self.draft_revision.is_some_and(|revision|revision>=candidate.revision)||!self.snapshot.as_ref().is_some_and(|s|s.selection==candidate.selection&&s.active.as_ref().is_some_and(|a|a.project_id==candidate.target.project_id&&a.task_id==candidate.target.task_id)){self.recovery_message=Some("The draft or selected chat changed. Original recovery remains available for review.".into());return;}
        match self.actor.retire_recovery(candidate.recovery){Ok(ticket)=>{self.retirement_ticket=Some(ticket);self.recovery_message=Some("Removing the confirmed words from recovery…".into());},Err(musebench_bridge::HostError::Rejected)=>self.recovery_message=Some("Recovery update was not started. Review recovery again.".into()),Err(_)=>{self.retirement_unknown=true;self.recovery_message=Some("Recovery update could not be confirmed. Keep this window open.".into());}}
    }
    fn refresh(&mut self){self.send(Pending::Snapshot(false),OrdinaryCodeOperation::CodeSnapshot(OrdinaryCodeSnapshotParams{}));}
    fn work_page_controls(&self, preview: &WorkPreview, index: u64, position: &str, busy: bool, cx: &mut Context<Self>) -> Div {
        let number = format!("Text page {index}");
        let prefix = format!("ordinary.work.preview.{position}");
        let mut row = div().flex().items_center().gap_2().child(
            div().id(SharedString::from(format!("{prefix}.page"))).role(Role::Status)
                .aria_label(number.clone()).child(number));
        for (key, label, cursor) in [("previous", "Previous text page", &preview.previous_cursor),
            ("next", "Next text page", &preview.next_cursor)] {
            let cursor = cursor.clone();
            let (id, library, document) = (preview.item_id.clone(), preview.library_revision, preview.document_revision);
            row = row.child(Button::new(SharedString::from(format!("{prefix}.{key}"))).label(label)
                .disabled(busy || cursor.is_none()).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(cursor) = &cursor {
                        match this.actor.work_open(id.clone(), library, document, Some(cursor.clone()), None) {
                            Ok(ticket) => { this.work_open_scope = this.work_scope; this.work_open_ticket = Some(ticket); }
                            Err(_) => this.status = "Work text page was not admitted.".into(),
                        }
                        cx.notify();
                    }
                })));
        }
        row
    }
    fn keyboard_navigation(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.personal.shown || self.sites_preview.active() || self.editor.active()
            || self.media_render.active() || self.work_rename_owner.is_some() || self.work_rename_ticket.is_some() || self.work_create_ticket.is_some()
            || event.prefer_character_input || event.is_held { return; }
        let key = event.keystroke.key.as_str();
        let modifiers = &event.keystroke.modifiers;
        if modifiers.alt || modifiers.platform { return; }
        if let Some(search) = self.focused_draft_file_search(window, cx) {
            let escape = !modifiers.control && !modifiers.shift && key == "escape";
            let navigation = modifiers.control && !modifiers.shift && matches!(key, "b" | "f" | "k" | "n");
            if (escape || navigation) && search.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
                return;
            }
            if escape && !self.draft_files_busy() {
                self.close_draft_file_picker();
                if self.editable { self.input.update(cx, |input, cx| input.focus(window, cx)); }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if modifiers.control && !modifiers.shift && matches!(key, "b" | "f" | "k" | "n") {
            // Keep an IME's marked text with the surface that owns it. These
            // shortcuts can otherwise hide that field and move focus to Code.
            let section_composing = match self.tools_group {
                Some(ToolGroup::Finance) => self.finance.composing(window, cx) || self.finance.overview.composing(window, cx),
                Some(ToolGroup::Sites) => self.sites.composing(window, cx),
                Some(ToolGroup::Spaces) => self.spaces.composing(window, cx),
                _ => false,
            };
            if section_composing || [&self.input, &self.instructions_input, &self.memories.input].iter().any(|field|
                field.read(cx).focus_handle(cx).is_focused(window) && field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
                || [&self.project_input, &self.chat_input, &self.rename_input, &self.find_input, &self.work_input,
                    &self.work_rename_input, &self.asset_input, &self.finance.filter_query, &self.finance.filter_month,
                    &self.finance.filter_currency].iter().any(|field| field.read(cx).focus_handle(cx).is_focused(window)
                        && field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())) { return; }
        }
        if key=="escape" && !modifiers.control && !modifiers.shift && self.tools_group==Some(ToolGroup::Search) && self.imported_history.shown(){
            if self.find_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some()){return;}
            self.imported_history.dismiss();self.find_input.update(cx,|input,cx|input.focus(window,cx));
        } else if modifiers.control && !modifiers.shift && key == "b" {
            self.sidebar_hidden = !self.sidebar_hidden;
        } else if modifiers.control && !modifiers.shift && matches!(key, "f" | "k" | "n") {
            if self.speech.busy() { return; }
            let (group, field) = if key == "n" {
                if self.active().is_none() || self.pending.is_some() || self.stale { return; }
                (ToolGroup::Project, self.chat_input.clone())
            } else {
                self.search_all_chats = key == "k";
                (ToolGroup::Search, self.find_input.clone())
            };
            self.tools_group = Some(group);
            if key == "k" { self.search_chats(false); }
            field.update(cx, |input, cx| input.focus(window, cx));
        } else if self.tools_group == Some(ToolGroup::Search) && !modifiers.control
            && matches!(key, "enter" | "escape") && self.find_input.read(cx).focus_handle(cx).is_focused(window) {
            if self.find_input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) { return; }
            if key == "escape" {
                self.tools_group = None;
                if self.editable { self.input.update(cx, |input, cx| input.focus(window, cx)); }
            } else if self.pending.is_none() && !self.stale && (self.search_all_chats || !self.find_query.is_empty()) {
                if self.search_all_chats { self.search_chats(false); } else { self.find_history(modifiers.shift); }
            }
        } else { return; }
        cx.stop_propagation();
        cx.notify();
    }
    fn shelf(&mut self,causal:Option<bool>){if let Some(owner)=self.active(){self.send(Pending::Shelf(causal),OrdinaryCodeOperation::CodePromptsRead(OrdinaryCodePromptsReadParams{project_id:owner.project_id,task_id:owner.task_id}));}}
    fn find_history(&mut self, previous: bool) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.find_query.is_empty()
            || !self.available(OrdinaryCodeMethod::CodeHistoryFind)
        {
            return;
        }
        self.history_reveal = None;
        self.history_context = None;
        let (Some(target), Some(snapshot)) = (self.active(), self.snapshot.as_ref()) else {
            return;
        };
        let Some(task_id) = target.task_id.clone() else {
            return;
        };
        let cursor = self
            .find_result
            .as_ref()
            .and_then(|v| v.hit.as_ref())
            .map(|hit| OrdinaryCodeHistoryFindParamsCursor {
                message_id: hit.message_id.clone(),
                offset: hit.offset,
            });
        let query = self.find_query.clone();
        let selection = snapshot.selection.clone();
        self.send(
            Pending::Find {
                query: query.clone(),
                serial: self.find_serial,
                target: target.clone(),
                selection,
            },
            OrdinaryCodeOperation::CodeHistoryFind(OrdinaryCodeHistoryFindParams {
                project_id: target.project_id,
                task_id,
                query,
                cursor,
                direction: if previous {
                    OrdinaryCodeHistoryFindParamsDirection::V1
                } else {
                    OrdinaryCodeHistoryFindParamsDirection::V0
                },
            }),
        );
    }
    fn search_draft_blocked(saved:&str,tracked:&str,actual:&str,composing:bool)->bool {composing||tracked!=saved||actual!=saved}
    fn open_search_chat(&mut self, id:String, project_id:String, window:&mut Window, cx:&mut Context<Self>) {
        let Some(row)=self.search_rows.iter().find(|row|row.id==id && row.project_id.as_deref()==Some(project_id.as_str()) && row.imported.is_none()) else { return; };
        let archived=row.archived==Some(true);
        if archived && !self.search_archived { return; }
        self.open_saved_target(id,project_id,archived,window,cx);
    }
    pub(super) fn open_saved_target(&mut self, id:String, project_id:String, archived:bool, window:&mut Window, cx:&mut Context<Self>) {
        if self.actor_stopped || self.stale || self.closing || self.pending.is_some() || self.retained_draft.is_some() || self.recovery_insertion.is_some() || !self.available(OrdinaryCodeMethod::CodeTaskSelect) { return; }
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        let actual=self.input.read(cx).value().to_string();
        if Self::search_draft_blocked(&self.saved,&self.draft,&actual,composing) {self.status="Finish or save the current draft before opening another chat.".into();return;}
        let composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        let actual=self.instructions_input.read(cx).value().to_string();
        if composing||actual!=self.instructions_saved||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain {self.instructions_text=actual;self.status="Finish or discard project instructions before switching.".into();return;}
        let Some(snapshot)=self.snapshot.as_ref() else{return;};
        let target=snapshot.active.clone().map(|v|OrdinaryCodeTaskSelectParamsTarget{project_id:v.project_id,task_id:v.task_id});
        let expected=OrdinaryCodeTaskSelectParamsExpected{selection:snapshot.selection.clone()};
        self.send(Pending::Select,OrdinaryCodeOperation::CodeTaskSelect(OrdinaryCodeTaskSelectParams{target,expected,id,search_project_id:Some(project_id),search_archived:archived.then_some(true)}));
    }
    fn search_chats(&mut self, append: bool) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.find_query.encode_utf16().count() > 200
            || !self.available(OrdinaryCodeMethod::CodeChatsSearch)
        {
            return;
        }
        self.search_all_chats = true;
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let cursor = if append {
            let Some(value) = self.search_cursor.clone() else {
                return;
            };
            Some(value)
        } else {
            None
        };
        let query = self.find_query.clone();
        let selection = snapshot.selection.clone();
        let target = snapshot.active.clone();
        self.send(
            Pending::Search {
                query: query.clone(),
                serial: self.find_serial,
                target,
                selection,
                append,
            },
            OrdinaryCodeOperation::CodeChatsSearch(OrdinaryCodeChatsSearchParams {
                query,
                include_archived: self.search_archived,
                cursor,
                page_size: Some(30),
            }),
        );
    }
    fn prompt_action(
        &mut self,
        kind: &str,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.speech.busy()
            || self.retirement_ticket.is_some()
            || self.retirement_unknown
            || self.recovery_insertion.is_some()
            || self.retained_draft.is_some()
            || !self.editable
            || self.dirty()
        {
            return;
        }
        let composing = self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        if composing || self.input.read(cx).value().as_ref() != self.saved.as_str() {
            self.status = "Finish and save the current draft first.".into();
            return;
        }
        let Some((owner, selection, shelf)) = self.reviewed_shelf.as_ref() else {
            return;
        };
        if !self.snapshot.as_ref().is_some_and(|s| {
            s.selection == *selection
                && s.active
                    .as_ref()
                    .is_some_and(|a| a.project_id == owner.project_id && a.task_id == owner.task_id)
        }) {
            return;
        }
        if matches!(kind,"park"|"restore") && shelf.draft.as_ref().is_some_and(|draft|!prompt_editable(draft)) {
            self.status="Open the existing editor to update a draft with partially loaded attachments or text.".into();
            return;
        }
        let empty =
            serde_json::json!({"text":"","mode":"chat","files":[],"images":[],"annotations":[]});
        let value = match &shelf.draft {
            Some(d) => match serde_json::to_value(d) {
                Ok(v) => v,
                Err(_) => return,
            },
            None => empty,
        };
        if value["text"].as_str() != Some(self.saved.as_str())
            || value["mode"].as_str() != Some(self.draft_mode.as_str())
        {
            return;
        }
        let target = owner.clone();
        let refresh = PromptRefresh { target: target.clone(), selection: selection.clone(), baseline: self.saved.clone() };
        let shelf = shelf.clone();
        let operation = match kind {
            "park" if shelf.draft.is_some() => {
                let Ok(expected) = serde_json::from_value(value) else {
                    return;
                };
                OrdinaryCodeOperation::CodePromptsPark(OrdinaryCodePromptsParkParams {
                    project_id: target.project_id,
                    task_id: target.task_id,
                    expected,
                })
            }
            "restore" => {
                let Some(id) = id else {
                    return;
                };
                let OrdinaryCodeData::Inline(rows) = &shelf.entries else {
                    return;
                };
                let Some(entry) = rows.iter().find(|entry| entry.id == id) else {
                    return;
                };
                if !prompt_editable(&entry.draft) {
                    self.status =
                        "Open the existing editor to restore this partially loaded saved prompt."
                            .into();
                    return;
                }
                let Ok(expected) = serde_json::from_value(value) else {
                    return;
                };
                OrdinaryCodeOperation::CodePromptsRestore(OrdinaryCodePromptsRestoreParams {
                    project_id: target.project_id,
                    task_id: target.task_id,
                    id,
                    expected,
                })
            }
            "remove" => {
                let Some(id) = id else {
                    return;
                };
                let OrdinaryCodeData::Inline(rows) = &shelf.entries else {
                    return;
                };
                if !rows.iter().any(|entry| entry.id == id) {
                    return;
                }
                OrdinaryCodeOperation::CodePromptsRemove(OrdinaryCodePromptsRemoveParams {
                    project_id: target.project_id,
                    task_id: target.task_id,
                    id,
                })
            }
            _ => return,
        };
        if !self.available(operation.method()) {
            return;
        }
        match self.actor.submit_prompt(operation, shelf) {
            Ok(ticket) => {
                self.pending = Some((Pending::Prompt(refresh), ticket, self.event_epoch));
                self.reviewed_shelf = None;
                self.retirement_candidate = None;
                self.status = "Updating saved prompts…".into();
            }
            Err(_) => self.status = "Saved prompt update was not admitted.".into(),
        }
    }
    fn visible_history_anchor(&self) -> Option<String> {
        // The first scroll child contains the heading and paging action.
        let row = self.history_scroll.top_item().saturating_sub(1);
        self.history.get(row).map(|message| message.id.clone())
    }

    fn apply_history_page(&mut self, page: HistoryPage, older: bool) -> bool {
        let anchor = if older { self.visible_history_anchor() } else { self.history_anchor.take() };
        let count = if older { self.history.len().saturating_add(page.messages.len()) } else { page.messages.len() };
        if count > 500 {
            self.history_cursor = None;
            self.status = "History display limit reached. Reopen the chat to refresh.".into();
            return false;
        }
        if count as u64 > page.total || (older && self.history_total != page.total) {
            self.history_cursor = None;
            self.status = "Chat history changed. Reopen the chat to refresh.".into();
            return false;
        }
        self.history_cursor = page.next_cursor;
        self.history_total = page.total;
        // Source pages are chronological, and their cursors point backwards.
        let mut entries = page.messages;
        if older { entries.append(&mut self.history); }
        self.history = entries;
        if let Some(index) = anchor.and_then(|id| self.history.iter().position(|row| row.id == id)) {
            self.history_scroll.scroll_to_top_of_item(index + 1);
        } else {
            self.history_scroll.scroll_to_bottom();
        }
        true
    }

    fn open_history_context(&mut self) {
        if self.pending.is_some() || self.stale || self.closing || self.actor_stopped { return; }
        let (Some(hit),Some(snapshot))=(self.find_result.as_ref().and_then(|result|result.hit.as_ref()),self.snapshot.as_ref()) else {return;};
        let Some(target)=snapshot.active.clone().filter(|target|target.task_id.is_some()) else {return;};
        let message_id=hit.message_id.clone();let selection=snapshot.selection.clone();
        let cursor=format!("context:{message_id}");let task_id=target.task_id.clone().expect("selected task");
        self.history_context=None;
        self.send(Pending::Context {message_id,serial:self.find_serial,target,selection},OrdinaryCodeOperation::HistoryRead(OrdinaryHistoryReadParams {task_id,cursor:Some(cursor),page_size:Some(15)}));
    }
    fn reveal_history_match(&mut self) {
        if self.pending.is_some() || self.stale || self.closing || self.actor_stopped { return; }
        let (Some(hit), Some(snapshot)) = (self.find_result.as_ref().and_then(|result|result.hit.as_ref()), self.snapshot.as_ref()) else { return; };
        let Some(target)=snapshot.active.clone().filter(|target|target.task_id.is_some()) else { return; };
        self.history_reveal=Some(HistoryReveal { message_id:hit.message_id.clone(), target, selection:snapshot.selection.clone(), query_serial:self.find_serial, epoch:self.event_epoch });
        self.advance_history_reveal();
    }
    fn advance_history_reveal(&mut self) {
        let Some(reveal)=self.history_reveal.as_ref() else { return; };
        let current=!self.stale && !self.closing && !self.actor_stopped
            && self.snapshot.as_ref().is_some_and(|snapshot| reveal_current(reveal,snapshot.active.as_ref(),&snapshot.selection,self.find_serial,self.event_epoch));
        if !current { self.history_reveal=None; return; }
        match reveal_step(&self.history,&reveal.message_id,self.history_cursor.is_some()) {
            RevealStep::Show(index) => {
                self.history_scroll.scroll_to_top_of_item(index+1);
                self.history_reveal=None;
                self.status="Showing the matching message in loaded chat history.".into();
            }
            RevealStep::LoadOlder => {
                let cursor=self.history_cursor.clone();
                self.status="Loading earlier messages to show the match…".into();
                self.history(cursor);
                if self.pending.is_none() { self.history_reveal=None; }
            }
            RevealStep::Unavailable => {
                self.history_reveal=None;
                self.status=if self.history.len()>=500 {"The match is outside the 500-message history display limit. Its saved excerpt remains above."} else {"The matching message is no longer in the available history. Its saved excerpt remains above."}.into();
            }
        }
    }
    fn history(&mut self,cursor:Option<String>){if let Some(task)=self.active().and_then(|v|v.task_id){let page_size=if cursor.is_some(){30usize.min(500usize.saturating_sub(self.history.len()))}else{30};if page_size==0{return;}self.send(Pending::History { older: cursor.is_some() },OrdinaryCodeOperation::HistoryRead(OrdinaryHistoryReadParams{task_id:task,cursor,page_size:Some(page_size as u64)}));}}
    fn select(&mut self,id:String,project:bool,window:&mut Window,cx:&mut Context<Self>){if self.work_rename_owner.is_some()||self.work_rename_ticket.is_some()||self.work_create_ticket.is_some()||self.work_create_unknown{return;}let composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.instructions_input.read(cx).value().to_string();if composing||actual!=self.instructions_saved{self.instructions_text=actual;self.status="Finish or discard project instructions before switching.".into();return;}if self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.dirty()||self.stale||self.pending.is_some()||self.closing{return;}let Some(snapshot)=self.snapshot.as_ref() else{return;};let expected=snapshot.selection.clone();let target=snapshot.active.clone();
        let op=if project{OrdinaryCodeOperation::CodeProjectSelect(OrdinaryCodeProjectSelectParams{target:target.map(|v|OrdinaryCodeProjectSelectParamsTarget{project_id:v.project_id,task_id:v.task_id}),expected:OrdinaryCodeProjectSelectParamsExpected{selection:expected},id})}else{OrdinaryCodeOperation::CodeTaskSelect(OrdinaryCodeTaskSelectParams{target:target.map(|v|OrdinaryCodeTaskSelectParamsTarget{project_id:v.project_id,task_id:v.task_id}),expected:OrdinaryCodeTaskSelectParamsExpected{selection:expected},id,search_project_id:None,search_archived:None})};self.send(Pending::Select,op);
    }
    fn available(&self,method:OrdinaryCodeMethod)->bool{self.snapshot.as_ref().and_then(|s|s.capabilities.availability.get(&method)).is_some_and(|v|v.available)}
    fn create_tutorial(&mut self){
        if self.pending.is_some()||self.closing||self.stale||self.dirty()||self.creation_uncertain||!self.available(OrdinaryCodeMethod::CodeProjectCreate){return;}
        let Some(snapshot)=self.snapshot.as_ref() else{return;};
        let Some((owner,selection,epoch))=self.tutorial_review.take() else{return;};
        let active=serde_json::to_value(&snapshot.active).unwrap_or(serde_json::Value::Null);
        if owner!=active||selection!=snapshot.selection||epoch!=self.event_epoch {self.status="The selected source changed. Review the tutorial copy again.".into();return;}
        let value=serde_json::json!({"method":"code.project.create","params":{"target":active,"expected":{"selection":selection},"name":"Willow & Leaf tutorial","goals":"","context":"","template":"tea-store"}});
        match serde_json::from_value::<OrdinaryCodeOperation>(value){Ok(operation)=>self.send(Pending::CreateTutorial,operation),Err(_)=>self.status="Tutorial creation is unavailable until the source contract is updated.".into()};
    }
    fn create_project(&mut self,window:&mut Window,cx:&mut Context<Self>){let composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.instructions_input.read(cx).value().to_string();if composing||actual!=self.instructions_saved{self.instructions_text=actual;return;}if self.instructions_uncertain||self.pending.is_some()||self.closing||self.stale||self.dirty()||self.creation_uncertain||!self.available(OrdinaryCodeMethod::CodeProjectCreate){return;}let name=self.project_name.trim().to_owned();if name.is_empty()||name.chars().count()>80{return;}let Some(snapshot)=self.snapshot.as_ref()else{return;};let target=snapshot.active.clone().map(|v|OrdinaryCodeProjectCreateParamsTarget{project_id:v.project_id,task_id:v.task_id});let expected=OrdinaryCodeProjectCreateParamsExpected{selection:snapshot.selection.clone()};let value=serde_json::json!({"method":"code.project.create","params":{"target":target,"expected":expected,"name":name,"goals":"","context":""}});if let Ok(operation)=serde_json::from_value::<OrdinaryCodeOperation>(value){self.send(Pending::CreateProject,operation);}else{self.status="Project creation input is unavailable.".into();}}
    fn create_chat(&mut self,muse:bool,window:&mut Window,cx:&mut Context<Self>){let composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.instructions_input.read(cx).value().to_string();if composing||actual!=self.instructions_saved{self.instructions_text=actual;return;}if self.instructions_uncertain||self.pending.is_some()||self.closing||self.stale||self.dirty()||self.creation_uncertain||!self.available(OrdinaryCodeMethod::CodeTaskCreate){return;}let request=self.chat_request.trim().to_owned();if request.is_empty()||request.encode_utf16().count()>12000{return;}let Some(snapshot)=self.snapshot.as_ref()else{return;};let Some(target)=snapshot.active.clone()else{return;};let target=Some(OrdinaryCodeTaskCreateParamsTarget{project_id:target.project_id,task_id:target.task_id});let expected=OrdinaryCodeTaskCreateParamsExpected{selection:snapshot.selection.clone()};self.send(Pending::CreateTask,OrdinaryCodeOperation::CodeTaskCreate(OrdinaryCodeTaskCreateParams{target,expected,request,mode:if muse{OrdinaryCodeTaskCreateParamsMode::V1}else{OrdinaryCodeTaskCreateParamsMode::V0},run_options:None}));}
    fn save_memories(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||self.memories.uncertain||self.dirty()||self.instructions_dirty()||self.instructions_uncertain||!self.memories.dirty()||!self.available(OrdinaryCodeMethod::CodeMemoriesSet){return;}
        let composing=self.memories.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.memories.input.read(cx).value().to_string();
        let draft_composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        if composing||draft_composing||self.input.read(cx).value().as_ref()!=self.saved.as_str()||actual!=self.memories.text||actual.encode_utf16().count()>1500||actual!=actual.trim_matches(js_whitespace){self.status="Finish editing and remove surrounding spaces before saving memories.".into();return;}
        let Some((owner,selection))=self.memories.owner.clone() else{return;};if !self.snapshot.as_ref().is_some_and(|s|s.selection==selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id)){return;}
        self.send(Pending::Memories(actual.clone()),OrdinaryCodeOperation::CodeMemoriesSet(OrdinaryCodeMemoriesSetParams{target:OrdinaryCodeMemoriesSetParamsTarget{project_id:owner.project_id,task_id:owner.task_id},expected:OrdinaryCodeMemoriesSetParamsExpected{selection},text:actual}));
    }
    fn discard_memories_and_reload(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.closing||self.actor_stopped||self.dirty(){return;}self.syncing=true;self.memories.input.update(cx,|input,cx|input.set_value(self.memories.saved.clone(),window,cx));self.syncing=false;self.memories.text=self.memories.saved.clone();self.memories.uncertain=false;self.memories.owner=None;self.stale=true;self.status="Reloading workspace memories…".into();
    }
    fn save_instructions(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.dirty()||!self.instructions_dirty()||!self.available(OrdinaryCodeMethod::CodeInstructionsSet){return;}
        let composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        let draft_composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        let actual=self.instructions_input.read(cx).value().to_string();
        if composing||draft_composing||actual!=self.instructions_text||self.input.read(cx).value().as_ref()!=self.saved.as_str()||actual.trim_matches(js_whitespace)!=actual||actual.encode_utf16().count()>4000 {self.status="Finish composing; use at most 4,000 characters without surrounding spaces.".into();return;}
        let Some((owner,selection))=self.instructions_owner.clone() else{return;};
        if !self.snapshot.as_ref().is_some_and(|s|s.selection==selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id)){self.status="The selected project changed. Keep your instructions and reload.".into();return;}
        self.send(Pending::ProjectInstructions(actual.clone()),OrdinaryCodeOperation::CodeInstructionsSet(OrdinaryCodeInstructionsSetParams{target:OrdinaryCodeInstructionsSetParamsTarget{project_id:owner.project_id.clone(),task_id:owner.task_id},expected:OrdinaryCodeInstructionsSetParamsExpected{selection},project_id:owner.project_id,text:actual}));
    }
    fn read_actions(&mut self){
        if self.pending.is_some()||self.stale||self.closing||self.actor_stopped||!self.available(OrdinaryCodeMethod::CodeActionsRead){return;}
        let (Some(owner),Some(snapshot))=(self.active(),self.snapshot.as_ref())else{return;};let Some(task_id)=owner.task_id.clone()else{return;};
        self.actions_review=None;self.actions_uncertain=false;
        self.send(Pending::ActionsRead(owner.clone(),snapshot.selection.clone()),OrdinaryCodeOperation::CodeActionsRead(OrdinaryCodeActionsReadParams{project_id:owner.project_id,task_id}));
    }
    fn save_action(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.stale||self.closing||self.actor_stopped||self.actions_uncertain||self.dirty()||self.instructions_dirty()||self.memories.dirty()||self.memories.uncertain||!self.available(OrdinaryCodeMethod::CodeActionsSave){return;}
        let (Some((owner,selection,review)),Some(snapshot))=(self.actions_review.clone(),self.snapshot.as_ref())else{return;};
        if !self.snapshot.as_ref().is_some_and(|s|s.selection==selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id)){self.status="The selected project or chat changed. Read the action definitions again.".into();return;}
        let composing=self.action_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        let actual=self.action_input.read(cx).value();
        if composing || actual.as_ref()!=self.action_text.as_str(){self.status="Finish composing the action definition before saving.".into();return;}
        let definition=match parse_action_definition(&actual){Ok(value)=>value,Err(message)=>{self.status=message.into();return;}};
        let target=OrdinaryCodeActionsSaveParamsTarget{project_id:owner.project_id.clone(),task_id:owner.task_id.clone()};let expected=OrdinaryCodeActionsSaveParamsExpected{selection:selection.clone()};
        self.send(Pending::ActionsSave,OrdinaryCodeOperation::CodeActionsSave(OrdinaryCodeActionsSaveParams{target,expected,project_id:owner.project_id,task_id:owner.task_id.unwrap_or_default(),revision:review.revision,definition}));
    }
    fn save_goal(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.dirty()||!self.available(OrdinaryCodeMethod::CodeGoalSet){return;}
        let composing=self.goal_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let objective=self.goal_input.read(cx).value().to_string();if composing||objective!=self.goal_text||objective.trim()!=objective||objective.encode_utf16().count()>1000{self.status="Finish composing and use a goal up to 1,000 characters without surrounding spaces.".into();return;}
        let (Some(owner),Some(snapshot))=(self.active(),self.snapshot.as_ref())else{return;};let Some(task_id)=owner.task_id else{return;};let target=OrdinaryCodeGoalSetParamsTarget{project_id:owner.project_id,task_id:Some(task_id)};
        self.send(Pending::GoalSet,OrdinaryCodeOperation::CodeGoalSet(OrdinaryCodeGoalSetParams{target,expected:OrdinaryCodeGoalSetParamsExpected{selection:snapshot.selection.clone()},objective,status:OrdinaryCodeGoalSetParamsStatus::V1}));
    }
    fn pause_goal(&mut self){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||!self.available(OrdinaryCodeMethod::CodeGoalPause){return;}
        let (Some(owner),Some(snapshot))=(self.active(),self.snapshot.as_ref())else{return;};let Some(task_id)=owner.task_id else{return;};
        self.send(Pending::GoalPause,OrdinaryCodeOperation::CodeGoalPause(OrdinaryCodeGoalPauseParams{target:OrdinaryCodeGoalPauseParamsTarget{project_id:owner.project_id,task_id:Some(task_id)},expected:OrdinaryCodeGoalPauseParamsExpected{selection:snapshot.selection.clone()}}));
    }
    fn save_run_options(&mut self,budget:Option<&str>,reasoning:&str,approval:&str){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||!self.available(OrdinaryCodeMethod::CodeRuntimeOptions){return;}
        let (Some(owner),Some(snapshot))=(self.active(),self.snapshot.as_ref())else{return;};let Some(task_id)=owner.task_id else{return;};
        let run_options:OrdinaryCodeRuntimeOptionsParamsRunOptions=match serde_json::from_value(serde_json::json!({"budget":budget.unwrap_or("standard"),"reasoning":reasoning,"approval":approval})){Ok(value)=>value,Err(_)=>return};
        self.send(Pending::RuntimeOptions,OrdinaryCodeOperation::CodeRuntimeOptions(OrdinaryCodeRuntimeOptionsParams{target:OrdinaryCodeRuntimeOptionsParamsTarget{project_id:owner.project_id,task_id:Some(task_id)},expected:OrdinaryCodeRuntimeOptionsParamsExpected{selection:snapshot.selection.clone()},run_options}));
    }
    fn discard_instructions_and_reload(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.actor_stopped||self.closing||self.dirty(){return;}
        if self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some()){self.status="Finish composing before discarding instructions.".into();return;}
        self.syncing=true;self.instructions_input.update(cx,|input,cx|input.set_value(self.instructions_saved.clone(),window,cx));self.syncing=false;
        self.instructions_text=self.instructions_input.read(cx).value().to_string();if self.instructions_dirty(){self.status="The editor changed the text; copy your instructions before continuing.".into();return;}
        self.instructions_uncertain=false;self.stale=true;self.status="Reloading the selected project...".into();
    }
    fn selected_task(&self)->Option<&OrdinaryCodeTask>{let owner=self.active()?;let id=owner.task_id.as_ref()?;self.tasks.iter().chain(self.archived_tasks.iter()).find(|task|&task.id==id&&task.project_id==owner.project_id)}
    fn chat_metadata(&mut self,rename:bool,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||self.metadata_uncertain||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.dirty()||self.speech.busy(){return;}
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        if composing||self.input.read(cx).value().as_ref()!=self.saved.as_str(){self.status="Finish and save the current draft first.".into();return;}
        let Some(task)=self.selected_task() else{return;};if task.archived!=Some(false){return;}let id=task.id.clone();let pinned=task.pinned;
        let Some(snapshot)=self.snapshot.as_ref() else{return;};let Some(owner)=snapshot.active.clone() else{return;};let selection=snapshot.selection.clone();
        let op=if rename {
            if !self.available(OrdinaryCodeMethod::CodeTaskRename)||!self.rename_owner.as_ref().is_some_and(|(bound,review)|bound.project_id==owner.project_id&&bound.task_id==owner.task_id&&review==&selection){self.status="Chat selection changed. Clear the title and review the selected chat.".into();return;}
            let rename_composing=self.rename_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
            let title=self.rename_input.read(cx).value().to_string();
            if rename_composing||title!=self.rename_title||title.is_empty()||title.trim_matches(js_whitespace)!=title||title.encode_utf16().count()>100{self.status="Enter a title without surrounding spaces, up to 100 characters.".into();return;}
            OrdinaryCodeOperation::CodeTaskRename(OrdinaryCodeTaskRenameParams{target:OrdinaryCodeTaskRenameParamsTarget{project_id:owner.project_id,task_id:owner.task_id},expected:OrdinaryCodeTaskRenameParamsExpected{selection},id:Some(id),title})
        }else{
            if !self.available(OrdinaryCodeMethod::CodeTaskFlags){return;}let Some(pinned)=pinned else{return;};
            OrdinaryCodeOperation::CodeTaskFlags(OrdinaryCodeTaskFlagsParams{target:OrdinaryCodeTaskFlagsParamsTarget{project_id:owner.project_id,task_id:owner.task_id},expected:OrdinaryCodeTaskFlagsParamsExpected{selection},id,pinned:Some(!pinned),archived:None})
        };let submitted=if rename{Some(self.rename_title.clone())}else{None};self.send(Pending::ChatMetadata(submitted),op);
    }
    fn load_archived(&mut self, append:bool){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||!self.available(OrdinaryCodeMethod::CodeTasksPage){return;}
        let Some(owner)=self.active() else{return;};let project=owner.project_id;
        let cursor=if append {if self.archived_project.as_ref()!=Some(&project){return;}let Some(cursor)=self.archived_cursor.clone() else{return;};Some(cursor)} else {None};
        self.send(Pending::ArchivedTasks(project.clone(),append),OrdinaryCodeOperation::CodeTasksPage(OrdinaryCodeTasksPageParams{cursor,page_size:Some(50),project_id:Some(project),include_archived:true}));
    }
    fn chat_archive(&mut self,archived:bool,window:&mut Window,cx:&mut Context<Self>){
        if self.pending.is_some()||self.closing||self.stale||self.actor_stopped||self.metadata_uncertain||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.dirty()||self.speech.busy()||!self.available(OrdinaryCodeMethod::CodeTaskFlags){return;}
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
        if composing||self.input.read(cx).value().as_ref()!=self.saved.as_str(){self.status="Finish and save the current draft first.".into();return;}
        let Some(task)=self.selected_task() else{return;};if task.archived!=Some(!archived){return;}let id=task.id.clone();
        let Some(snapshot)=self.snapshot.as_ref() else{return;};let Some(owner)=snapshot.active.clone() else{return;};let selection=snapshot.selection.clone();
        if archived&&!self.archive_confirm.as_ref().is_some_and(|(bound,review)|bound.project_id==owner.project_id&&bound.task_id==owner.task_id&&review==&selection){return;}
        self.archive_confirm=None;
        self.send(Pending::ChatArchive(archived),OrdinaryCodeOperation::CodeTaskFlags(OrdinaryCodeTaskFlagsParams{target:OrdinaryCodeTaskFlagsParamsTarget{project_id:owner.project_id,task_id:owner.task_id},expected:OrdinaryCodeTaskFlagsParamsExpected{selection},id,pinned:None,archived:Some(archived)}));
    }
    fn clear_forms(&mut self,window:&mut Window,cx:&mut Context<Self>){self.syncing=true;self.project_input.update(cx,|v,cx|v.set_value(String::new(),window,cx));self.chat_input.update(cx,|v,cx|v.set_value(String::new(),window,cx));self.rename_input.update(cx,|v,cx|v.set_value(String::new(),window,cx));self.syncing=false;self.project_name.clear();self.chat_request.clear();self.rename_title.clear();self.rename_owner=None;}
    fn save(&mut self,window:&mut Window,cx:&mut Context<Self>)->bool{if self.speech.busy()||!self.editable||self.stale||self.pending.is_some(){return false;}let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());if composing||self.input.read(cx).value().as_ref()!=self.draft.as_str(){self.status="Finish editing before saving.".into();return false;}if self.draft.encode_utf16().count()>16000{self.status="Draft exceeds the supported limit. Shorten it before saving.".into();return false;}let(Some(owner),Some(revision))=(self.active(),self.draft_revision)else{return false;};let sent=self.draft.clone();let join=self.recovery_insertion.as_ref().is_some_and(|v|v.target.project_id==owner.project_id&&v.target.task_id==owner.task_id&&v.revision==revision&&v.after==sent&&v.mode==self.draft_mode&&self.snapshot.as_ref().is_some_and(|s|s.selection==v.selection));let mode=if self.draft_mode=="plan"{OrdinaryCodeDraftSaveParamsMode::V1}else{OrdinaryCodeDraftSaveParamsMode::V0};
        self.send(Pending::Save(sent.clone(),join),OrdinaryCodeOperation::CodeDraftSave(OrdinaryCodeDraftSaveParams{owner:OrdinaryCodeDraftSaveParamsOwner{project_id:owner.project_id,task_id:owner.task_id},expected_draft_revision:revision,text:sent,mode,files:vec![],images:vec![],annotations:vec![],text_only:Some(true),previous_mode:None,selection:self.snapshot.as_ref().map(|s|s.selection.clone())}));
        self.pending.is_some()
    }
    fn text(&mut self,body:String,cursor:Option<String>){self.send(Pending::Text(body.clone()),OrdinaryCodeOperation::MessageTextRead(OrdinaryMessageTextReadParams{body_ref:body,cursor}));}
    // Recovery keeps the old text separate until a fresh shelf has been read.
    fn keep_draft_and_reload(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.actor_stopped||self.close_started||self.close_ticket.is_some()||self.pending.is_some()||self.retained_draft.is_some()||(!self.dirty()&&!self.prompt_refresh_blocked){return;}
        if self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some()){self.status="Finish composing before keeping this draft.".into();return;}
        self.draft=self.input.read(cx).value().to_string();
        let Some(owner)=self.active() else {self.status="The draft has no current owner; copy it before leaving.".into();return;};
        self.retained_draft=Some((owner,self.draft.clone()));
        self.saved=self.draft.clone();self.prompt_refresh=None;self.prompt_refresh_blocked=false;
        self.closing=false;self.close_result=None;self.editable=false;self.stale=true;
        self.status="Draft retained. Loading current source; restore it explicitly after reload.".into();
    }
    fn restore_retained(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.closing||self.actor_stopped||self.close_started||self.stale||self.pending.is_some()||!self.editable||self.draft_revision.is_none()||self.dirty(){return;}
        let Some((owner,text))=self.retained_draft.as_ref() else{return;};
        let Some(active)=self.active() else{return;};
        if owner.project_id!=active.project_id||owner.task_id!=active.task_id {self.status="Retained draft belongs to a different chat; select that chat or copy it.".into();return;}
        let text=text.clone();let owner=owner.clone();
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());if composing{self.status="Finish composing before restoring the draft.".into();return;}
        self.syncing=true;self.input.update(cx,|input,cx|input.replace_all(text.clone(),window,cx));self.syncing=false;
        let observed=self.input.read(cx).value().to_string();self.draft=observed.clone();
        if observed==text{self.retained_draft=None;self.status="Retained draft restored. Review it and save explicitly.".into();}else{self.retained_draft=Some((owner,text));self.status="The editor changed the text; the original draft remains available to copy.".into();}
    }
    /// The shell must keep polling and may exit only after true; false means retain the owner.
    pub fn begin_close(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if let Some((Pending::ExecPlan(turn),_,_))=&self.pending {turn.stop();self.status="Stopping the selected turn before closing. Waiting for its cleanup receipt…".into();cx.notify();return;}
        if matches!(self.pending.as_ref().map(|(kind,_,_)|kind),Some(Pending::ReviewerIntegrate)){self.status="Wait for the reviewer integration receipt before closing.".into();cx.notify();return;}
        if self.preview_ui.active(){if matches!(self.pending.as_ref().map(|(kind,_,_)|kind),Some(Pending::PreviewInspect)){self.status="Wait for preview inspection confirmation.".into();cx.notify();return;}self.preview_ui.close();self.status="Closing the tutorial viewer. Try closing again once it is released.".into();cx.notify();return;}
        if matches!(self.pending.as_ref().map(|(kind,_,_)|kind),Some(Pending::SideCreate(_))){self.status="Wait for the chat context change receipt before closing.".into();cx.notify();return;}
        if self.draft_transfer.busy(){self.status="Wait for the draft transfer request before closing.".into();cx.notify();return;}
        if self.handoff.busy(){self.status="Wait for the handoff request before closing.".into();cx.notify();return;}
        if self.declarations.busy(){self.status="Wait for project declarations before closing.".into();cx.notify();return;}
        if self.draft_context.busy(){self.status="Wait for the saved draft context inspection before closing.".into();cx.notify();return;}
        if self.recent_context.busy(){self.status="Wait for the recent context request before closing.".into();cx.notify();return;}
        if self.saved_run_review.busy(){self.status="Wait for the captured review request before closing.".into();cx.notify();return;}
        if self.managed_git.busy(){self.status="Wait for the owned managed Git terminal receipt before closing.".into();cx.notify();return;}
        if self.lifecycle.busy(){self.status="Wait for the chat lifecycle receipt before closing.".into();cx.notify();return;}
        if self.lesson_ui.blocks_close(){self.tools_group=Some(ToolGroup::Context);self.status="Finish or discard the lesson proposal before closing.".into();cx.notify();return;}
        if self.validation.busy(){self.status="Wait for the validation configuration or checkpoint request before closing.".into();cx.notify();return;}
        if self.project_picker.busy(){self.status="Wait for the native project folder request before closing.".into();cx.notify();return;}
        if self.queue_edit_open(){self.tools_group=Some(ToolGroup::Review);self.status="Save or discard the queued text edit before closing.".into();return;}
        if self.plan_blocks_close(window,cx) {cx.notify();return;}
        if self.transcript.busy(){self.status="Finish the Markdown export before closing.".into();cx.notify();return;}
        if self.workflow_edit_open(){self.status="Finish or discard workflow edits before closing.".into();cx.notify();return;}
        if self.office_import.busy(){self.status="Finish or cancel the Office import before closing.".into();cx.notify();return;}
        if self.muse_cli.busy(){self.status="Finish choosing the Muse CLI before closing.".into();cx.notify();return;}
        if self.conversation_import.busy(){self.status="Finish or discard the conversation import before closing.".into();cx.notify();return;}
        if self.draft_annotation_ticket.is_some(){self.status="Wait for image annotation to finish before closing.".into();cx.notify();return;}
        if self.image_annotation_active(){self.status="Apply or cancel the image annotation before closing.".into();cx.notify();return;}
        if self.draft_image_picker_busy(){
            self.status=self.draft_image_picker.request_close().into();cx.notify();return;
        }
        self.personal.hide(cx);
        if self.actor_stopped {
            self.closing=false;
            self.stopped_close.request_review();
            self.status="The source stopped. Review retained text before choosing whether to exit without saving.".into();
            if self.editor.active() { self.editor.request_close(false,cx); }
            if self.sites_preview.active() { self.sites_preview.request_close(false,cx); }
            self.review_parked_spaces_release(cx);
            return;
        }
        if self.media_render.active(){self.tools_group=Some(ToolGroup::Work);self.status="Wait for the media export or cancel it before closing.".into();cx.notify();return;}
        if self.sites_preview.active(){self.sites_preview.request_close(true,cx);self.status="Closing the site preview before closing this window…".into();return;}if self.office_export_ticket.is_some()||self.saved_export_intent.is_some(){self.status="Wait for the export to finish before closing.".into();return;}if self.editor.active(){self.editor.request_close(true,cx);self.status="Closing the saved document before closing this window…".into();return;}if self.spaces.busy()||self.spaces.composing(window,cx)||self.spaces.dirty(cx){self.tools_group=Some(ToolGroup::Spaces);self.status="Save or discard the local Spaces edit before closing.".into();cx.notify();return;}if self.review_parked_spaces_release(cx){return;}if self.sites.busy()||self.sites.composing(window,cx)||self.sites.dirty(cx){self.status="Save or clear the local Sites edit before closing.".into();return;}if self.finance.busy(){self.status="Wait for the Finance request to finish before closing.".into();return;}if self.finance.composing(window,cx)||self.finance.overview.composing(window,cx){self.status="Finish composing the Finance entry before closing.".into();return;}if self.finance.has_unsaved(cx){self.status="Clear the Finance import fields before closing.".into();return;}if self.appearance.ticket.is_some(){self.status="Appearance settings are still being saved or loaded.".into();return;}if self.work_create_ticket.is_some()||self.work_create_unknown{self.status="Wait for Work creation to be confirmed before closing.".into();return;}if self.work_rename_owner.is_some()||self.work_rename_ticket.is_some(){self.status="Finish or discard the Work edit before closing.".into();return;}if self.retirement_ticket.is_some()||self.retirement_unknown{self.status="Recovery update is unconfirmed. Keep this window open.".into();return;}if self.retained_draft.is_some(){self.status="Retained draft text must be restored or copied and discarded before closing.".into();return;}if self.memories.dirty()||self.memories.uncertain{self.status="Workspace memories are retained; save, copy or discard them before closing.".into();return;}if self.instructions_dirty()||self.instructions_uncertain{self.status="Unsaved project instructions are retained; save, copy or discard them before closing.".into();return;}if !self.project_name.is_empty()||!self.chat_request.is_empty()||!self.rename_title.is_empty(){self.status="Unsubmitted project or chat text is retained; clear it before closing.".into();return;}self.asset_open=false;self.reset_asset_scope();self.history_reveal=None;self.closing=true;self.editable=false;self.status="Saving and closing…".into();}
    fn reset_asset_scope(&mut self){
        self.asset_image=None;
        let Some(next)=self.asset_scope.checked_add(1) else {self.asset_open=false;self.asset_search_pending=false;self.status="Saved assets are unavailable; reopen this window.".into();return;};
        self.asset_scope=next;self.asset_page=None;self.asset_search_pending=self.asset_open;
    }
    fn submit_asset_search(&mut self){
        if !self.asset_search_pending||self.asset_ticket.is_some()||self.work_ticket.is_some()||self.work_open_ticket.is_some()||self.template_ticket.is_some()||self.brand_ticket.is_some()||self.job_ticket.is_some()||self.closing||self.actor_stopped{return;}
        let Some((id,revision,document_revision))=self.work_page.as_ref().and_then(|page|self.work_selected.as_ref().and_then(|selected|page.items.iter().find(|item|&item.id==selected&&item.document_version==Some(2)).and_then(|item|item.document_revision.map(|r|(item.id.clone(),page.revision,r))))) else {self.asset_search_pending=false;return;};
        match self.actor.assets(id,revision,document_revision,self.asset_query.clone(),None){Ok(ticket)=>{self.asset_ticket=Some((self.asset_scope,false,ticket));self.asset_search_pending=false;},Err(_)=>{self.asset_search_pending=false;self.status="Saved assets could not be opened. Try again.".into();}}
    }
    fn reset_work_scope(&mut self) {
        self.editor_open_intent=None;self.saved_export_intent=None;
        self.asset_open=false;self.reset_asset_scope();
        let Some(next)=self.work_scope.checked_add(1) else { self.work_search_pending=false;self.status="Work search is unavailable; reopen this window.".into();return; };
        self.work_scope=next;self.work_touched=true;self.work_page=None;self.work_selected=None;self.work_preview=None;self.template_page=None;self.template_detail=None;self.brand_page=None;self.brand_detail=None;self.job_page=None;self.work_search_pending=!self.template_mode&&!self.brand_mode&&!self.job_mode;self.template_search_pending=self.template_mode&&!self.brand_mode&&!self.job_mode;self.brand_search_pending=self.brand_mode&&!self.job_mode;self.job_search_pending=self.job_mode;
    }
    fn submit_work_search(&mut self) {
        if !self.work_search_pending||self.work_ticket.is_some()||self.template_ticket.is_some()||self.brand_ticket.is_some()||self.job_ticket.is_some()||self.closing||self.actor_stopped{return;}
        match self.actor.work_page(self.work_query.clone(),None) {
            Ok(ticket)=>{self.work_ticket_scope=self.work_scope;self.work_refresh=true;self.work_ticket=Some(ticket);self.work_search_pending=false;},
            Err(_)=>{self.work_search_pending=false;self.status="Work search was not admitted. Try again.".into();}
        }
    }
    fn submit_jobs_search(&mut self){
        if !self.job_search_pending||self.job_ticket.is_some()||self.brand_ticket.is_some()||self.template_ticket.is_some()||self.work_ticket.is_some()||self.work_open_ticket.is_some()||self.closing||self.actor_stopped{return;}
        match self.actor.jobs(serde_json::json!({"operation":"jobs"})){Ok(ticket)=>{self.job_ticket=Some((self.work_scope,ticket));self.job_search_pending=false;},Err(_)=>{self.job_search_pending=false;self.status="Saved jobs could not be opened. Try again.".into();}}
    }
    fn submit_brand_search(&mut self){
        if !self.brand_search_pending||self.brand_ticket.is_some()||self.template_ticket.is_some()||self.work_ticket.is_some()||self.job_ticket.is_some()||self.closing||self.actor_stopped{return;}
        match self.actor.brands(serde_json::json!({"operation":"brands"})){Ok(ticket)=>{self.brand_ticket=Some((self.work_scope,false,ticket));self.brand_search_pending=false;},Err(_)=>{self.brand_search_pending=false;self.status="Brand kits could not be opened. Try again.".into();}}
    }
    fn submit_template_search(&mut self){
        if !self.template_search_pending||self.template_ticket.is_some()||self.work_ticket.is_some()||self.brand_ticket.is_some()||self.job_ticket.is_some()||self.closing||self.actor_stopped{return;}
        let params=serde_json::json!({"operation":"templates","query":self.work_query.query,"favorites":self.template_favorites});
        match self.actor.templates(params){Ok(ticket)=>{self.template_ticket=Some((self.work_scope,false,ticket));self.template_search_pending=false;},Err(_)=>{self.template_search_pending=false;self.status="Template search was not admitted. Try again.".into();}}
    }
    fn create_work(&mut self,kind:String,title:String,template:Option<(String,String)>,cx:&mut Context<Self>){
        if self.work_create_ticket.is_some()||self.work_create_unknown||self.actor_stopped||self.closing||self.work_rename_unknown{return;}
        let (template_id,template_revision)=template.map(|(id,revision)|(Some(id),Some(revision))).unwrap_or((None,None));
        match self.actor.work_create(kind,title,template_id,template_revision){Ok(ticket)=>{self.work_create_ticket=Some(ticket);self.status="Creating and saving the Work item…".into();},Err(_)=>self.status="Work creation was not admitted.".into()};cx.notify();
    }
    fn stopped_exit_blocked(&self) -> bool {
        self.personal.active() || self.editor.active() || self.sites_preview.active() || self.speech.busy() || self.finance.busy() || self.sites.busy() || self.spaces.busy()
            || self.pending.is_some() || self.close_ticket.is_some() || self.appearance.ticket.is_some()
            || self.office_export_ticket.is_some() || self.saved_export_intent.is_some()
            || self.work_rename_ticket.is_some() || self.work_create_ticket.is_some() || self.work_create_unknown || self.retirement_ticket.is_some()
            || self.recovery_request.is_some() || self.draft_image_picker_busy()
            || self.spaces.parked_draft_counts() != (0, 0)
    }
    fn discard_stopped_and_exit(&mut self,window:&mut Window,cx:&mut Context<Self>) {
        // Explicit user intent is distinct from normal close_result=true. Do not
        // clear text, rewrite saved baselines, release leases or start a new owner.
        if self.review_parked_spaces_release(cx) { return; }
        let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some())
            || self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some())
            || self.memories.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some())
            || self.finance.composing(window,cx) || self.finance.overview.composing(window,cx)
            || self.sites.composing(window,cx) || self.spaces.composing(window,cx);
        if !self.actor_stopped || !self.stopped_close.can_exit(self.stopped_exit_blocked() || composing) {
            self.status="Cannot exit yet: finish composing and wait for all owned processes and requests to settle. Unconfirmed cleanup stays fenced.".into();
            cx.notify();
            return;
        }
        eprintln!("ordinary-stopped-exit: user_discard=true process_cleanup=true persistence=unconfirmed");
        window.remove_window();
    }
    fn copy_stopped_code_text(&mut self,cx:&mut Context<Self>) {
        let text=format!("Current Code draft:\n{}\n\nRetained Code draft:\n{}\n\nProject instructions:\n{}\n\nWorkspace memories:\n{}\n\nProject name:\n{}\n\nChat request:\n{}\n\nChat title:\n{}",
            self.input.read(cx).value(),self.retained_draft.as_ref().map(|(_,text)|text.as_str()).unwrap_or(""),
            self.instructions_input.read(cx).value(),self.memories.input.read(cx).value(),
            self.project_input.read(cx).value(),self.chat_input.read(cx).value(),self.rename_input.read(cx).value());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status="Code text copied. Review other open edits before exiting.".into();
    }
    pub fn close_result(&self)->Option<bool>{self.close_result}
    fn work_rename_current(&self, owner:&(String,Revision,u64))->bool {
        !self.template_mode && !self.brand_mode && !self.job_mode
            && self.work_selected.as_ref()==Some(&owner.0)
            && self.work_page.as_ref().is_some_and(|page|page.revision==owner.1 && page.items.iter().any(|item|item.id==owner.0 && item.document_version==Some(2) && item.document_revision==Some(owner.2)))
            && self.work_preview.as_ref().is_some_and(|preview|preview.item_id==owner.0 && preview.library_revision==owner.1 && preview.document_revision==Some(owner.2))
    }
    fn discard_work_rename(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.work_rename_ticket.is_some(){return;}
        if self.work_rename_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some()){self.status="Finish composing the Work edit before discarding it.".into();return;}
        self.work_rename_owner=None;
        self.work_edit_paragraph=None;
        self.work_rename_input.update(cx,|input,cx|input.set_value(String::new(),window,cx));
        self.work_rename_text.clear();
    }
    fn poll(&mut self,window:&mut Window,cx:&mut Context<Self>){
        self.poll_speech(window,cx);
        let personal_changed=self.personal.poll(cx);
        if self.personal.open_when_ready && self.personal.available() && !self.actor_stopped && !self.personal.parent_close {
            self.personal.open_when_ready=false;
            self.personal.open(&self.actor,window,cx);
            cx.notify();
        }
        if self.personal.parent_close&&!self.personal.active(){self.personal.parent_close=false;}
        let mut changed=self.poll_managed_git()|self.poll_lifecycle()|self.poll_lessons()|self.poll_validation()|self.poll_checkpoint_restore(window,cx)|self.poll_project_picker(window,cx)|personal_changed|self.editor.poll(&self.actor,window,cx)|self.poll_saved_run_review()|self.poll_project_declarations()|self.poll_recent_context()|self.poll_draft_context()|self.poll_handoff()|self.poll_draft_transfer();
        let preview_current=(self.preview_review_current()||matches!(self.pending.as_ref().map(|(kind,_,_)|kind),Some(Pending::PreviewInspect)))&&!self.closing&&!self.actor_stopped;
        changed|=self.preview_ui.poll(preview_current,window,cx);
        let site_owner=self.sites.preview_owner(cx);
        changed |= self.sites_preview.poll(site_owner,self.actor_stopped,window,cx);
        if let Some(message)=self.sites_preview.completed_message.take(){self.status=message;}
        if self.sites_preview.parent_close&&!self.sites_preview.active(){self.sites_preview.parent_close=false;self.begin_close(window,cx);changed=true;}
        changed |= self.media_render.poll(&self.actor);
        if self.editor.completed_edit && !self.editor.active() {
            self.editor.completed_edit=false;
            self.work_selected=None; self.work_preview=None; self.work_page=None;
            if !self.editor.parent_close {
                self.reset_work_scope();
                self.submit_work_search();
            }
            changed=true;
        }
        if self.editor.parent_close&&!self.editor.active(){self.editor.parent_close=false;self.begin_close(window,cx);changed=true;}
        changed|=self.finance.poll(window,cx);
        changed|=self.poll_finance_file_picker(window,cx);
        changed|=self.sites.poll(window,cx);
        changed|=self.spaces.poll(window,cx);
        changed|=self.poll_appearance(window,cx);
        while let Some(event)=self.actor.take_event(){changed=true;match event{OrdinaryEvent::Invalidation(v)=>{if !matches!(self.pending.as_ref().map(|(kind,_,_)|kind),Some(Pending::PreviewInspect)){self.preview_ui.invalidate();}self.source_navigation=Default::default();self.captured_outputs=Default::default();if self.editor.active(){self.editor.request_close(false,cx);}if self.asset_open {self.reset_asset_scope();}self.details=None;self.history_reveal=None;self.history_context=None;self.find_result=None;self.search_rows.clear();self.imported_history.invalidate();self.search_cursor=None;self.reviewed_shelf=None;self.retirement_candidate=None;self.recovery_read=None;self.recovery_text=None;self.recovery_message=None;self.event_epoch=self.event_epoch.saturating_add(1);self.pending_ack=Some(v.revision);self.stale=true;self.status=if self.dirty(){"The source changed while this draft is edited. Save is paused; retain this window."}else{"Refreshing changed source…"}.into();},OrdinaryEvent::WorkReady(page)=>{if !self.closing&&!self.actor_stopped&&!self.work_touched&&self.work_ticket.is_none()&&self.work_rename_owner.is_none(){self.work_page=Some(page);self.work_selected=None;}},OrdinaryEvent::Stopped{process_cleanup_confirmed}=>{self.preview_ui.invalidate();self.stopped_close.observe(process_cleanup_confirmed);if self.personal.active(){self.personal.request_close(false,cx);}if self.editor.active(){self.editor.request_close(false,cx);}if self.sites_preview.active(){self.sites_preview.request_close(false,cx);}self.asset_open=false;self.reset_asset_scope();self.details=None;self.history_reveal=None;self.imported_history.invalidate();self.work_page=None;self.work_selected=None;self.work_preview=None;self.actor_stopped=true;if self.close_result!=Some(true){self.status=if process_cleanup_confirmed {"The source stopped; its processes are closed. Saving was not confirmed. Text is retained."}else{"The source stopped and process cleanup is unconfirmed. Text and ownership are retained."}.into();self.close_result=Some(false);if self.closing{self.stopped_close.request_review();}self.closing=false;}}}}
        if let Some((kind,ticket,epoch))=self.pending.take(){if let Some(result)=ticket.poll(){changed=true;match result{Ok(response) if response.error.is_none()=>{if epoch!=self.event_epoch && !matches!(kind,Pending::ExecPlan(_)|Pending::JournalSend(_)|Pending::ImportRemove|Pending::Workflow|Pending::SideCreate(_)|Pending::ReviewerIntegrate|Pending::QueueAdd(_)|Pending::WorktreeRestore|Pending::QueueMutation|Pending::PlanUpdate(_)|Pending::Save(_,_)|Pending::Prompt(_)|Pending::Ack|Pending::PreviewStart|Pending::PreviewStop|Pending::PreviewInspect|Pending::PreviewAccept|Pending::CreateTutorial|Pending::CreateProject|Pending::CreateTask|Pending::ChatMetadata(_)|Pending::ChatArchive(_)|Pending::ProjectInstructions(_)|Pending::Memories(_)|Pending::ActionsSave|Pending::ExecChange{..}|Pending::ModelCatalog(_,_)|Pending::RuntimeOptions|Pending::GoalSet|Pending::GoalPause){self.history_reveal=None;self.stale=true;if matches!(kind,Pending::Snapshot(true)|Pending::Shelf(Some(true))){self.recovery_confirmation_waiting=false;self.recovery_insertion=None;self.recovery_message=Some("The source changed before confirmation. Original recovery remains available for review.".into());}}else{self.apply(kind,response,window,cx);}},_=>{if matches!(kind,Pending::History { .. }){self.history_reveal=None;}if matches!(kind,Pending::PreviewStart|Pending::PreviewStop|Pending::PreviewInspect|Pending::PreviewAccept){self.preview_ui.invalidate();self.stale=true;self.status="The preview operation is unconfirmed. Reload the source before retrying.".into();}else if matches!(kind,Pending::SideCreate(_)|Pending::CreateTutorial|Pending::CreateProject|Pending::CreateTask){self.creation_uncertain=true;self.creation_reviewed=false;self.status="Creation was not confirmed. It may already exist; review the source before trying again.".into();}else if matches!(kind,Pending::Workflow){self.workflow_ui.uncertain=true;self.stale=true;self.status="Workflow operation was not confirmed. Keep the edits and reopen before trying again.".into();}else if matches!(kind,Pending::SourceOpen(_)|Pending::SourceQuery){self.source_navigation_failed();}else if matches!(kind,Pending::CapturedOutput(_)){self.captured_output_failed();}else if matches!(kind,Pending::QueueAdd(_)){self.queue_add.uncertain=true;self.stale=true;self.status="Moving the draft to the queue was not confirmed. Keep the text and reopen the source before retrying.".into();}else if matches!(kind,Pending::QueueMutation){self.stale=true;self.saved_queue.uncertain=true;self.status="Queue update was not confirmed. Keep the queued text and reopen the source before retrying.".into();}else if matches!(kind,Pending::PlanApprove(_)){self.details=None;self.stale=true;self.status="Approval could not be confirmed. Reload the saved plan.".into();}else if matches!(kind,Pending::PlanUpdate(_)){self.plan_save_unconfirmed();}else if matches!(kind,Pending::Memories(_)){self.memories.uncertain=true;self.stale=true;self.status="Workspace memories update was not confirmed. Copy or discard your text, then reload.".into();}else if matches!(kind,Pending::ReviewerIntegrate){self.stale=true;self.details=None;self.status="Reviewer integration could not be confirmed. Reload and inspect the parent draft before retrying.".into();}else if matches!(kind,Pending::ActionsSave){self.actions_uncertain=true;self.stale=true;self.status="Action definition write may have completed. Keep the JSON and review the source before retrying.".into();}else if matches!(kind,Pending::ImportRemove){self.imported_history.removal_finished(true,false);self.stale=true;self.status="Removal may have completed. Reopen and review imported copies before another attempt.".into();}else if matches!(kind,Pending::WorktreeRestore){self.worktree_restore.finish(true);self.worktrees=None;self.stale=true;self.status="Worktree restoration may have completed. Reopen the source and review the worktree before another attempt.".into();}else if matches!(kind,Pending::WorktreeOpen){self.worktree_unknown=true;self.worktrees=None;self.stale=true;self.status="Worktree selection was not confirmed. Reload the source before deciding what to do.".into();}else if matches!(kind,Pending::ProjectInstructions(_)){self.instructions_uncertain=true;self.stale=true;self.status="Project instructions update was not confirmed. Copy or discard your text, then reload.".into();}else if matches!(kind,Pending::ChatMetadata(_)|Pending::ChatArchive(_)){self.metadata_uncertain=true;self.metadata_reviewing=false;self.stale=true;self.status="Chat update was not confirmed. Review the current chat before trying again.".into();}else if matches!(kind,Pending::Prompt(_)){self.stale=true;self.reviewed_shelf=None;self.status="Saved prompt update was not confirmed. Keep the draft and reload before trying again.".into();}else if matches!(kind,Pending::Save(_,_)){self.stale=true;self.status="Draft save was not confirmed. Keep your draft and reload before trying again.".into();}else{if matches!(kind,Pending::Ack|Pending::Snapshot(true)|Pending::Shelf(Some(true))){self.recovery_confirmation_waiting=false;self.recovery_insertion=None;}self.status="The source could not confirm this operation; the window retains its state.".into();}if self.closing{self.close_result=Some(false);}}}}else{self.pending=Some((kind,ticket,epoch));}}
        if let Some(ticket)=self.work_create_ticket.take(){
            if let Some(result)=ticket.poll(){changed=true;match result{
                Ok(created)=>{self.work_create_open=Some(created);self.template_mode=false;self.brand_mode=false;self.job_mode=false;self.reset_work_scope();self.status="Work item created and saved. Opening the retained editor…".into();},
                Err(HostError::Rejected|HostError::Conflict|HostError::Stale)=>self.status="Work creation was rejected; the saved library was not confirmed. Refresh it before retrying.".into(),
                Err(_)=>{self.work_create_unknown=true;self.status="Work creation outcome is unknown. Refresh and review the library before trying again.".into();}
            }}else{self.work_create_ticket=Some(ticket);}
        }
        if let Some((submitted,ticket))=self.work_rename_ticket.take(){
            if let Some(result)=ticket.poll(){changed=true;match result {
                Ok(())=>{
                    let unchanged=self.work_rename_input.read(cx).value().as_ref()==submitted.as_str();
                    let composing=self.work_rename_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                    if unchanged && !composing {self.discard_work_rename(window,cx);}
                    self.reset_work_scope();
                    self.status=if self.work_rename_owner.is_some(){"Work change saved. Your later edit is retained."}else{"Work change saved."}.into();
                },
                Err(HostError::Rejected | HostError::Conflict | HostError::Stale)=>{self.status="Work title was rejected or the item changed. Your title is retained; discard it and refresh before trying again.".into();},
                Err(_)=>{self.work_rename_unknown=true;self.status="Work change was not confirmed. Your text is retained; review the library before retrying in a new window.".into();}
            }}else{self.work_rename_ticket=Some((submitted,ticket));}
        }
        if let Some(ticket)=self.work_open_ticket.take(){
            if let Some(result)=ticket.poll(){changed=true;if self.work_open_scope!=self.work_scope { /* Superseded query. */ } else { match result {
                Ok(Some(preview)) if !self.closing && self.work_selected.as_ref()==Some(&preview.item_id) && self.work_page.as_ref().is_some_and(|page|page.revision==preview.library_revision && page.items.iter().any(|item|item.id==preview.item_id && item.document_revision==preview.document_revision))=>{
                    let new_page = (preview.page_index.is_some() || preview.slide_index.is_some()) && self.work_preview.as_ref().is_some_and(|previous| previous.item_id == preview.item_id && (previous.page_index != preview.page_index || previous.slide_index != preview.slide_index || previous.slide_mode != preview.slide_mode));
                    let editor_owner=self.editor_open_intent.take().filter(|(id,revision,document_revision,_,kind)|preview.item_id==*id&&preview.library_revision==*revision&&preview.document_revision==Some(*document_revision)&&self.work_page.as_ref().is_some_and(|page|page.revision==*revision&&page.items.iter().any(|item|item.id==*id&&item.kind==*kind&&item.document_version==Some(2)&&item.document_revision==Some(*document_revision))));
                    let export_owner=self.saved_export_intent.take().filter(|(id,revision,document_revision,format)|preview.item_id==*id&&preview.library_revision==*revision&&preview.document_revision==Some(*document_revision)&&self.work_page.as_ref().is_some_and(|page|page.revision==*revision&&page.items.iter().any(|item|item.id==*id&&item.document_version==Some(2)&&item.document_revision==Some(*document_revision)&&matches!((item.kind.as_str(),*format),("document","docx"|"pdf")|("slides","pptx"|"scene-pdf")|("image"|"design","png"|"jpeg"|"webp"|"scene-pdf"|"scene-png"|"scene-jpeg"|"scene-webp")|("video","srt"|"vtt"|"mp4")|("motion","gif"|"mp4")))));
                    self.work_preview=Some(preview);
                    if let Some((id, revision, document_revision, format)) = export_owner {
                        match format {
                            "mp4" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::Mp4),
                            "gif" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::Gif),
                            "scene-pdf" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::ScenePdf),
                            "scene-png" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::ScenePng),
                            "scene-jpeg" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::SceneJpeg),
                            "scene-webp" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::SceneWebp),
                            "pdf" => self.media_render.start(id, revision, document_revision, saved_media_render::Format::Pdf),
                            _ => match self.actor.office_export(id, revision, document_revision, format) {
                                Ok(ticket) => { self.office_export_ticket = Some(ticket); self.status = "Exporting the saved item into this native profile…".into(); }
                                Err(_) => self.status = "The export was not admitted.".into(),
                            }
                        }
                    }
                    if let Some((id,revision,document_revision,editable,kind))=editor_owner {if self.editor.open(&self.actor,(id,revision,document_revision,kind),editable).is_err(){self.status="The saved Work item could not open.".into();}}
                    if new_page && self.tools_group == Some(ToolGroup::Work) {self.work_page_start.scroll_to(window, cx);}
                },
                _=>{self.editor_open_intent=None;self.saved_export_intent=None;self.work_preview=None;self.status="The saved item changed or is unavailable. Refresh the Work library and try again.".into();}
            }}}else{self.work_open_ticket=Some(ticket);}
        }
        if let Some(ticket)=self.office_export_ticket.take() {
            if let Some(result)=ticket.poll(){changed=true;self.status=match result {
                OfficeExportResult::Saved{path,bytes,warnings}=>format!("Export saved: {path} ({bytes} bytes).{}",if warnings.is_empty(){String::new()}else{format!(" Warnings: {}",warnings.join("; "))}),
                OfficeExportResult::Failed{path:Some(path),unknown:true}=>format!("Export was not confirmed. The file may be incomplete: {path}"),
                OfficeExportResult::Failed{path:Some(path),unknown:false}=>format!("Export did not complete. The new file may be empty: {path}"),
                OfficeExportResult::Failed{path:None,..}=>"Export was not confirmed. Check the native profile before retrying.".into(),
            };}else{self.office_export_ticket=Some(ticket);}
        }
        if let Some(ticket)=self.work_ticket.take() {
            if let Some(result)=ticket.poll() {
                changed=true;
                if self.work_ticket_scope!=self.work_scope { /* Superseded query. */ }
                else { match result {
                    Ok(Some(page)) if self.work_refresh => {
                        self.work_page=Some(page);self.work_selected=None;self.work_preview=None;self.status="Work library refreshed.".into();
                        if let Some(created)=self.work_create_open.take(){
                            let selected=self.work_page.as_ref().and_then(|page|{let matches=page.revision.0.to_string()==created.library_revision;page.items.iter().find(|item|matches&&item.id==created.item_id&&item.kind==created.kind&&item.document_version==Some(2)&&item.document_revision==Some(created.document_revision)).map(|item|(page.revision,item.id.clone(),item.document_revision.unwrap_or(0),item.kind.clone()))});
                            if let Some((revision,id,document_revision,kind))=selected{
                                let kind=match kind.as_str(){"document"=>"document","slides"=>"slides","design"=>"design","image"=>"image","motion"=>"motion","video"=>"video",_=>"document"};
                                self.work_selected=Some(id.clone());self.editor_open_intent=Some((id.clone(),revision,document_revision,true,kind));self.work_open_scope=self.work_scope;
                                match self.actor.work_open(id,revision,Some(document_revision),None,None){Ok(ticket)=>self.work_open_ticket=Some(ticket),Err(_)=>{self.editor_open_intent=None;self.status="Created Work item is saved, but its editor could not be opened.".into();}}
                            }else{self.work_create_unknown=true;self.status="Created Work item could not be matched to the refreshed library. Review it before retrying.".into();}
                        }
                    },
                    Ok(Some(page)) if self.work_page.as_ref().is_some_and(|old|old.revision==page.revision && old.items.len()+page.items.len()<=500) => {
                        if let Some(old)=self.work_page.as_mut() {for item in page.items {if !old.items.iter().any(|existing|existing.id==item.id){old.items.push(item);}}old.next_cursor=page.next_cursor;}
                    }
                    _=>{self.work_page=None;self.work_selected=None;self.status="The Work library could not be refreshed.".into();}
                }}
                self.work_refresh=false;
            } else {self.work_ticket=Some(ticket);}
        }
        if let Some((scope,append,ticket))=self.asset_ticket.take(){if let Some(result)=ticket.poll(){changed=true;if scope==self.asset_scope&&self.asset_open&&!self.closing {match result {
            Ok(Some(page)) if self.work_selected.as_ref()==Some(&page.item_id)&&page.query==self.asset_query&&self.work_page.as_ref().is_some_and(|owner|owner.revision==page.library_revision&&owner.items.iter().any(|item|item.id==page.item_id&&item.document_revision==Some(page.document_revision)))=>{
                if append {if let Some(old)=self.asset_page.as_mut(){if old.item_id==page.item_id&&old.library_revision==page.library_revision&&old.document_revision==page.document_revision&&old.query==page.query&&old.items.len()+page.items.len()<=256{old.items.extend(page.items);old.next_cursor=page.next_cursor;}else{self.asset_page=None;self.status="Saved assets changed. Refresh the item.".into();}}}
                else{self.asset_page=Some(page);}
            },
            _=>{self.asset_page=None;self.status="Saved assets changed or are unavailable. Refresh the item.".into();}
        }}}else{self.asset_ticket=Some((scope,append,ticket));}}
        if let Some((scope,preview_id,ticket))=self.asset_image_ticket.take(){if let Some(result)=ticket.poll(){changed=true;if scope==self.asset_scope&&self.asset_open&&!self.closing {match result {
            Ok(Some(image)) if image.preview_id==preview_id&&self.work_selected.as_ref()==Some(&image.item_id)&&self.asset_page.as_ref().is_some_and(|page|page.item_id==image.item_id&&page.library_revision==image.library_revision&&page.document_revision==image.document_revision&&page.items.iter().any(|asset|asset.preview_id.as_ref()==Some(&preview_id)))=>{
                let format=match image.media_type.as_str(){"image/png"=>Some(ImageFormat::Png),"image/jpeg"=>Some(ImageFormat::Jpeg),"image/webp"=>Some(ImageFormat::Webp),_=>None};
                self.asset_image=format.map(|format|(preview_id,std::sync::Arc::new(Image::from_bytes(format,image.bytes))));
            },_=>{self.asset_image=None;self.status="The saved image is unavailable or changed. Refresh saved assets.".into();}
        }}}else{self.asset_image_ticket=Some((scope,preview_id,ticket));}}
        if self.asset_search_pending&&self.asset_ticket.is_none(){self.submit_asset_search();changed=true;}
        if let Some((scope,detail,ticket))=self.template_ticket.take(){if let Some(result)=ticket.poll(){changed=true;if scope==self.work_scope&&self.template_mode {match result {
            Ok(Some(page)) if detail && page.items.len()==1 && self.template_page.as_ref().is_some_and(|old|old.revision==page.revision&&old.items.iter().any(|item|item.id==page.items[0].id))=>{self.template_detail=page.items.into_iter().next();},
            Ok(Some(page)) if !detail && self.template_page.is_none()=>{self.template_page=Some(page);},
            Ok(Some(page)) if !detail && self.template_page.as_ref().is_some_and(|old|old.revision==page.revision&&old.items.len()+page.items.len()<=2020&&page.items.iter().all(|item|!old.items.iter().any(|existing|existing.id==item.id)))=>{if let Some(old)=self.template_page.as_mut(){old.items.extend(page.items);old.next_cursor=page.next_cursor;}},
            _=>{self.template_page=None;self.template_detail=None;self.status="The template catalog changed or is unavailable. Refresh it and try again.".into();}
        }}}else{self.template_ticket=Some((scope,detail,ticket));}}
        if let Some((scope,detail,ticket))=self.brand_ticket.take(){if let Some(result)=ticket.poll(){changed=true;if scope==self.work_scope&&self.brand_mode {match result {
            Ok(Some(page)) if detail&&page.items.len()==1&&self.brand_page.as_ref().is_some_and(|old|old.revision==page.revision&&old.items.iter().any(|item|item.id==page.items[0].id))=>{self.brand_detail=page.items.into_iter().next();},
            Ok(Some(page)) if !detail&&self.brand_page.is_none()=>{self.brand_page=Some(page);},
            Ok(Some(page)) if !detail&&self.brand_page.as_ref().is_some_and(|old|old.revision==page.revision&&old.items.len()+page.items.len()<=500&&page.items.iter().all(|item|!old.items.iter().any(|existing|existing.id==item.id)))=>{if let Some(old)=self.brand_page.as_mut(){old.items.extend(page.items);old.next_cursor=page.next_cursor;}},
            _=>{self.brand_page=None;self.brand_detail=None;self.status="Brand kits changed or are unavailable. Refresh and try again.".into();}
        }}}else{self.brand_ticket=Some((scope,detail,ticket));}}
        if let Some((scope,ticket))=self.job_ticket.take(){if let Some(result)=ticket.poll(){changed=true;if scope==self.work_scope&&self.job_mode&&!self.closing{match result{Ok(Some(page))=>self.job_page=Some(page),_=>{self.job_page=None;self.status="Saved jobs changed or are unavailable. Refresh and try again.".into();}}}}else{self.job_ticket=Some((scope,ticket));}}
        if self.job_search_pending&&self.job_ticket.is_none(){self.submit_jobs_search();changed=true;}
        if self.brand_search_pending && self.brand_ticket.is_none(){self.submit_brand_search();changed=true;}
        if self.template_search_pending && self.template_ticket.is_none(){self.submit_template_search();changed=true;}
        if self.work_search_pending && self.work_ticket.is_none() { self.submit_work_search();changed=true; }
        if let Some((target,selection,epoch,ticket))=self.recovery_request.take(){
            if let Some(result)=ticket.poll(){changed=true;
                let same=self.snapshot.as_ref().is_some_and(|s|s.selection==selection&&s.active.as_ref().is_some_and(|a|a.project_id==target.project_id&&a.task_id==target.task_id));
                if !self.closing&&!self.stale&&!self.actor_stopped&&same&&epoch==self.event_epoch {
                    match result {Ok(read) if read.text().is_some_and(|text|!text.is_empty())=>{self.recovery_text=read.text().map(str::to_owned);self.recovery_read=Some(read);self.recovery_message=Some("Recovered speech may already be in your draft. Review it before copying.".into());},Ok(_)=>{self.recovery_text=None;self.recovery_message=Some("No recovered speech for this chat.".into());},Err(_)=>{self.recovery_text=None;self.recovery_message=Some("Recovered speech is unavailable.".into());}}
                }else{self.recovery_text=None;self.recovery_message=None;}
            }else{self.recovery_request=Some((target,selection,epoch,ticket));}
        }
        if let Some(ticket)=self.retirement_ticket.take(){if let Some(result)=ticket.poll(){changed=true;match result{Ok(())=>{self.recovery_text=None;self.recovery_read=None;self.recovery_message=Some("Saved words removed from recovery.".into());},Err(OrdinaryRecoveryError::Unknown)=>{self.retirement_unknown=true;self.recovery_message=Some("Recovery update could not be confirmed. Keep this window open; the draft may contain duplicate words.".into());},Err(_)=>{self.recovery_message=Some("Recovery changed or could not be updated. Review it again; no removal is confirmed.".into());}}}else{self.retirement_ticket=Some(ticket);}}
        if let Some(ticket)=self.close_ticket.as_ref(){if let Some(result)=ticket.poll(){changed=true;self.close_result=Some(result.is_ok());self.close_ticket=None;}}
        if self.prompt_review_required {
            let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
            self.draft=self.input.read(cx).value().to_string();
            if !composing {self.prompt_review_required=false;changed=true;}
        }
        changed |= self.poll_draft_attachment_removal();
        changed |= self.poll_draft_files(window, cx);
        changed |= self.poll_draft_image_picker(window,cx);
        let before=(self.pending.is_some(),self.close_ticket.is_some(),self.close_result,self.pending_ack,self.editable,self.status.clone());
        if self.pending.is_none()&&self.draft_attachment_removal.is_none()&&!self.draft_files_busy()&&!self.draft_image_picker_busy()&&self.close_ticket.is_none()&&self.close_result.is_none()&&!self.speech.busy(){
            if self.closing {
                if self.spaces.parked_draft_counts() != (0, 0) {
                    self.closing = false;
                    self.close_result = None;
                    self.editable = self.draft_revision.is_some() && !self.stale;
                    self.review_parked_spaces_release(cx);
                    return;
                }
                let instructions_composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                let instructions_actual=self.instructions_input.read(cx).value().to_string();
                if instructions_composing||instructions_actual!=self.instructions_saved||self.instructions_uncertain {
                    self.instructions_text=instructions_actual;self.closing=false;self.close_result=None;self.editable=self.draft_revision.is_some()&&!self.stale;
                    self.status="Finish or copy and discard project instructions before closing.".into();cx.notify();return;
                }
                let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                let actual=self.input.read(cx).value().to_string();
                if composing||actual!=self.draft {
                    self.draft=actual;self.closing=false;self.close_result=None;
                    self.editable=self.draft_revision.is_some()&&!self.stale;
                    self.status="Finish reviewing the current draft before closing.".into();
                    if !self.stale&&self.draft_revision.is_none(){self.shelf(Some(false));}
                }else if self.dirty(){if self.stale||self.draft_revision.is_none(){self.close_result=Some(false);}else{self.editable=true;let sent=self.save(window,cx);if sent{self.editable=false;}else{self.closing=false;self.close_result=None;}}}else if self.personal.active(){
                    // Retire the retained browser only after all ordinary vetoes,
                    // IME checks and draft persistence have settled. A veto before
                    // this point leaves the same Personal owner available to reopen.
                    self.personal.request_close(true,cx);
                    self.status="Saving and closing Personal before closing this window…".into();
                }else{self.close_started=true;match self.actor.close(){Ok(ticket)=>self.close_ticket=Some(ticket),Err(_)=>self.close_result=Some(false)}}
            }
            else if let Some(revision)=self.pending_ack.take(){self.send(Pending::Ack,OrdinaryCodeOperation::StateAck(OrdinaryStateAckParams{revision}));}
            else if self.recovery_confirmation_waiting {
                let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                let actual=self.input.read(cx).value().to_string();
                if self.actor_stopped||composing||!self.recovery_insertion.as_ref().is_some_and(|v|v.after==actual){
                    self.recovery_confirmation_waiting=false;self.recovery_insertion=None;
                    self.recovery_message=Some("Draft changed before confirmation. Original recovery remains available for review.".into());
                }else{
                    self.send(Pending::Snapshot(true),OrdinaryCodeOperation::CodeSnapshot(OrdinaryCodeSnapshotParams{}));
                    if self.pending.is_none(){self.recovery_confirmation_waiting=false;self.recovery_insertion=None;}
                }
            }
            else if self.stale&&!self.dirty()&&!self.instructions_dirty()&&!self.instructions_uncertain&&!self.memories.dirty()&&!self.memories.uncertain&&!self.prompt_review_required&&!self.prompt_refresh_blocked&&!self.metadata_uncertain{let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.input.read(cx).value().to_string();if composing||actual!=self.saved{self.draft=actual;}else{self.refresh();}}
        }
        if self.close_result==Some(true){window.remove_window();return;}
        changed |= before!=(self.pending.is_some(),self.close_ticket.is_some(),self.close_result,self.pending_ack,self.editable,self.status.clone());
        changed |= self.poll_draft_image();
        changed |= self.poll_imported(window,cx);
        changed |= self.poll_transcript(window,cx);
        changed |= self.poll_conversation_import(window,cx);
        changed |= self.poll_muse_cli(window,cx);
        changed |= self.poll_runtime_reread();
        changed |= self.poll_office_import(window,cx);
        changed |= self.poll_schedules();
        if changed {cx.notify();}
    }
    fn apply(&mut self,kind:Pending,response:OrdinaryCodeResponse,window:&mut Window,cx:&mut Context<Self>){
        match (kind,response.result){
            (Pending::Find{query,serial,target,selection},Some(OrdinaryCodeResult::CodeHistoryFind(OrdinaryCodeData::Inline(found))))=>{
                if !self.stale && self.find_serial==serial && self.find_query==query && self.snapshot.as_ref().is_some_and(|s|s.selection==selection && s.active.as_ref().is_some_and(|a|a.project_id==target.project_id && a.task_id==target.task_id)) { self.find_result=Some(found); }
            },
            (Pending::Search{query,serial,target,selection,append},Some(OrdinaryCodeResult::CodeChatsSearch(OrdinaryCodeData::Inline(page))))=>{
                let same=self.snapshot.as_ref().is_some_and(|s|s.selection==selection && match (&s.active,&target){(None,None)=>true,(Some(a),Some(b))=>a.project_id==b.project_id&&a.task_id==b.task_id,_=>false});
                if !self.stale&&same&&self.find_query==query&&self.find_serial==serial {if !append{self.search_rows.clear();self.imported_history.invalidate();}for row in page.items {if let OrdinaryCodeData::Inline(row)=row {if self.search_rows.len()<500{if row.imported.is_some(){self.imported_history.grants.insert(row.id.clone(),response.request_id.clone());}self.search_rows.push(row);}else{self.status="Search display limit reached. Refine the search to see more.".into();}}}if self.search_rows.len()>=500&&page.next_cursor.is_some(){self.status="Search display limit reached. Refine the search to see more.".into();}self.search_cursor=if self.search_rows.len()>=500{None}else{page.next_cursor};}
            },
            (Pending::Prompt(refresh),Some(result))=>{
                if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){
                    let actual=self.input.read(cx).value().to_string();let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                    if actual!=self.draft||composing{self.draft=actual;self.prompt_review_required=composing;self.status="Saved prompt changed; newer draft edits remain. Keep the draft and reload.".into();}else{self.status="Saved prompts updated. Refreshing the current draft…".into();}
                    self.prompt_refresh=Some(refresh);self.stale=true;self.reviewed_shelf=None;self.recovery_insertion=None;
                }else{self.stale=true;self.reviewed_shelf=None;self.status="Saved prompt update was rejected. Review the current source.".into();}
            },
            (Pending::ReviewerIntegrate,result) => {
                if result.as_ref().and_then(|r|r.mutation_identity()).is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)) {
                    self.details=None;self.stale=true;self.status="Reviewer result added to the parent draft. Reload to open the parent chat.".into();
                } else { self.stale=true;self.status="Reviewer integration was not confirmed. Reload before retrying.".into(); }
            },
            (Pending::StopLocalCheck, result) => {
                self.details=None;
                self.stale=true;
                self.status=match result.as_ref().and_then(|r|r.mutation_identity()).map(|r|r.outcome) {
                    Some(OrdinaryCodeOutcome::Applied) => "Local project check stopped.",
                    Some(OrdinaryCodeOutcome::Rejected) => "Stop request rejected. Review current check activity.",
                    _ => "Check termination is unconfirmed. Reopen this source before retrying.",
                }.into();
            }
            (Pending::PlanApprove(revision), result) => {
                self.status = match result {
                    Some(OrdinaryCodeResult::CodePlanApprove(r)) if matches!(r.outcome,OrdinaryCodeOutcome::Applied)
                        && matches!(r.value, Some(OrdinaryCodeData::Inline(ref v)) if v.approved && v.revision==revision) => "Manual plan approved.",
                    Some(OrdinaryCodeResult::CodePlanApprove(r)) if matches!(r.outcome,OrdinaryCodeOutcome::Rejected) => "Approval was rejected. Reload the saved plan.",
                    _ => "Approval could not be confirmed. Reload the saved plan.",
                }.into();
                self.details=None; self.stale=true;
            }
            (Pending::PlanUpdate(sent),Some(OrdinaryCodeResult::CodePlanUpdate(receipt))) => self.finish_plan_save(sent,receipt,cx),
            (Pending::PlanUpdate(_),_)=>self.plan_save_unconfirmed(),
            (Pending::ActionsRead(owner,selection),Some(OrdinaryCodeResult::CodeActionsRead(OrdinaryCodeData::Inline(actions))))=>{
                if self.snapshot.as_ref().is_some_and(|s|s.selection==selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id)){self.actions_review=Some((owner,selection,actions));self.actions_uncertain=false;self.status="Project action definitions loaded. They remain unexecuted.".into();}else{self.actions_review=None;self.status="The selected project or chat changed while reading action definitions.".into();}
            },
            (Pending::ActionsRead(_,_),_)=>{self.actions_review=None;self.status="Project action definitions are unavailable or exceed supported review limits.".into();},
            (Pending::ActionsSave,Some(OrdinaryCodeResult::CodeActionsSave(receipt)))=>{
                if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.actions_uncertain=false;self.actions_refresh_after_snapshot=true;self.stale=true;self.status="Action definition saved. Checking the durable source…".into();self.refresh();}
                else{self.actions_uncertain=matches!(receipt.outcome,OrdinaryCodeOutcome::Unknown);self.status=if self.actions_uncertain{"The action definition may have been saved. Keep the JSON and reload before another write."}else{"The action definition was rejected. The command was not run."}.into();}
            },
            (Pending::ExecChange {owner,selection,connect},Some(result))=>{
                let applied=result.mutation_identity().is_some_and(|v| matches!(v.outcome,OrdinaryCodeOutcome::Applied));
                self.catalog_view=None;
                self.status=match (applied,connect) {
                    (true,true)=>"Restricted Muse CLI readiness verified.",
                    (true,false)=>"Muse CLI disconnected for this chat.",
                    (false,true)=>"The CLI did not confirm restricted readiness. Check sandbox setup and the selected profile.",
                    (false,false)=>"The selected chat did not confirm a disconnection.",
                }.into();
                self.runtime_notice=Some((owner.clone(),selection.clone(),self.status.clone()));
                self.runtime_reread=Some((owner,selection));
            },
            (Pending::ModelCatalog(target,selection),Some(OrdinaryCodeResult::CodeRuntimeModels(receipt)))=>{
                self.apply_model_catalog(target, selection, receipt);
            },
            (Pending::RuntimeOptions,Some(OrdinaryCodeResult::CodeRuntimeOptions(receipt)))=>{
                if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.session_refresh_after_snapshot=true;self.stale=true;self.status="Per-chat run settings saved. Reading them back from the selected chat…".into();self.refresh();}else{self.status="Per-chat run settings were not confirmed.".into();}
            },
            (Pending::GoalSet,Some(OrdinaryCodeResult::CodeGoalSet(receipt)))=>{
                if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.session_refresh_after_snapshot=true;self.stale=true;self.status="Paused local goal saved. Reading it back from the selected chat…".into();self.refresh();}else{self.status="The local goal was not confirmed.".into();}
            },
            (Pending::GoalPause,Some(OrdinaryCodeResult::CodeGoalPause(receipt)))=>{
                if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.session_refresh_after_snapshot=true;self.stale=true;self.status="Local goal paused. Reading the saved state back…".into();self.refresh();}else{self.status="Goal pause was not confirmed.".into();}
            },
            (Pending::Memories(submitted),Some(result))=>{
                if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){
                    let composing=self.memories.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.memories.input.read(cx).value().to_string();self.memories.saved=submitted;self.memories.text=actual;
                    self.status=if composing||self.memories.dirty(){"Workspace memories saved; newer edits are retained."}else{"Workspace memories saved. Refreshing details…"}.into();
                }else{self.memories.uncertain=true;self.status="Workspace memories were not confirmed. Copy or discard the text, then reload.".into();}self.stale=true;
            },
            (Pending::ProjectInstructions(submitted),Some(result))=>{
                if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){
                    let composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                    let actual=self.instructions_input.read(cx).value().to_string();self.instructions_saved=submitted;self.instructions_text=actual;
                    self.status=if composing||self.instructions_dirty(){"Project instructions saved; newer edits are retained."}else{"Project instructions saved. Refreshing details..."}.into();
                }else{self.status="Project instructions were rejected. Copy or discard your text, then reload.".into();}self.stale=true;
            },
            (Pending::ArchivedTasks(project,append),Some(OrdinaryCodeResult::CodeTasksPage(OrdinaryCodeData::Inline(page))))=>{
                if !self.stale&&self.active().is_some_and(|owner|owner.project_id==project){
                    if !append{self.archived_tasks.clear();self.archived_project=Some(project.clone());}
                    for item in page.items {if let OrdinaryCodeData::Inline(task)=item {if task.project_id==project&&task.archived==Some(true)&&self.archived_tasks.len()<500{self.archived_tasks.push(task);}}}
                    self.archived_cursor=if self.archived_tasks.len()>=500{None}else{page.next_cursor};
                    self.status="Archived chat list loaded.".into();
                }
            },
            (Pending::SourceOpen(open),Some(result))=>self.finish_source_file(open,&result,window,cx),
            (Pending::SourceQuery,Some(result))=>self.finish_source_query(&result),
            (Pending::SideReview(review),Some(result))=>self.finish_side_review(review,&result),
            (Pending::SideCreate(source),Some(result))=>self.finish_side_create(source,&result),
            (Pending::ExecPlan(run), result)=>self.finish_plan_request(run,result.as_ref()),
            (Pending::JournalSend(refresh), result)=>self.finish_journal_send(refresh,result.as_ref()),
            (Pending::QueueAdd(refresh),Some(result))=>self.finish_queue_add(refresh,&result),
            (Pending::Workflow,Some(result))=>self.receive_workflow(&result),
            (Pending::QueueMutation,Some(result))=>self.receive_queue_mutation(&result),
            (Pending::ChatArchive(archived),Some(result))=>{
                if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){
                    self.archived_tasks.clear();self.archived_cursor=None;self.archived_project=None;self.show_archived=true;
                    self.status=if archived{"Chat archived. Load archived chats to restore it before 30 days."}else{"Chat restored."}.into();self.stale=true;
                }else if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Unknown)){
                    self.metadata_uncertain=true;self.metadata_reviewing=false;self.stale=true;self.status="Chat update may have completed. Reload details before trying again.".into();
                }else{self.stale=true;self.status="Chat update was rejected. Review the current source.".into();}
            },
            (Pending::ChatMetadata(submitted),Some(result))=>{if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){
                let composing=self.rename_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                if let Some(title)=submitted{if !composing&&self.rename_input.read(cx).value().as_ref()==title.as_str(){self.syncing=true;self.rename_input.update(cx,|input,cx|input.set_value(String::new(),window,cx));self.syncing=false;self.rename_title.clear();self.rename_owner=None;}}
                self.status="Chat updated. Refreshing its details...".into();
            }else{self.status="Chat update was rejected. Review the current source.".into();}self.stale=true;},
            (Pending::Snapshot(confirm),Some(OrdinaryCodeResult::CodeSnapshot(OrdinaryCodeData::Inline(snapshot))))=>{
                let memories_composing=self.memories.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let memories_actual=self.memories.input.read(cx).value().to_string();
                if self.snapshot.is_some()&&(memories_composing||memories_actual!=self.memories.saved){self.memories.text=memories_actual;self.stale=true;self.status="Workspace memories changed locally. Copy or discard them before reloading.".into();return;}
                let instruction_composing=self.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let instruction_actual=self.instructions_input.read(cx).value().to_string();
                if self.snapshot.is_some()&&(instruction_composing||instruction_actual!=self.instructions_saved){self.instructions_text=instruction_actual;self.stale=true;self.status="Project instructions changed locally. Copy or discard them before reloading.".into();return;}
                let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=self.input.read(cx).value().to_string();
                if self.snapshot.is_some()&&(composing||actual!=self.saved){self.draft=actual;self.stale=true;self.metadata_reviewing=false;self.status="Finish composing and retain the draft before reloading.".into();return;}
                if self.metadata_reviewing{self.metadata_uncertain=false;self.metadata_reviewing=false;}
                if self.prompt_refresh.as_ref().is_some_and(|r|snapshot.selection!=r.selection||!snapshot.active.as_ref().is_some_and(|a|a.project_id==r.target.project_id&&a.task_id==r.target.task_id)) {
                    self.draft=self.input.read(cx).value().to_string();self.prompt_refresh_blocked=true;self.stale=true;
                    self.status="The selected chat changed. Keep the current draft before loading the new chat.".into();return;
                }
                let memories_available=snapshot.capabilities.availability.get(&OrdinaryCodeMethod::CodeMemoriesSet).is_some_and(|v|v.available);
                let memory_value=match &snapshot.memories {OrdinaryCodeData::Inline(text) if text.encode_utf16().count()<=1500=>Some(text.clone()),_=>None};
                self.memories.owner=if memories_available{memory_value.as_ref().and_then(|_|snapshot.active.clone().map(|owner|(owner,snapshot.selection.clone())))}else{None};
                let memory_text=memory_value.unwrap_or_default();self.memories.saved=memory_text.clone();self.memories.text=memory_text.clone();
                if self.memories.input.read(cx).value().as_ref()!=memory_text.as_str(){self.syncing=true;self.memories.input.update(cx,|input,cx|input.set_value(memory_text,window,cx));self.syncing=false;self.memories.text=self.memories.input.read(cx).value().to_string();}
                let project=snapshot.active.as_ref().and_then(|owner|snapshot.projects.items.iter().find_map(|row|match row{OrdinaryCodeData::Inline(project) if project.id==owner.project_id=>Some(project),_=>None}));
                let reviewed=project.and_then(|p|match &p.instructions{None=>Some(String::new()),Some(OrdinaryCodeData::Inline(text))=>Some(text.clone()),_=>None});
                self.instructions_owner=reviewed.as_ref().and_then(|_|snapshot.active.clone().map(|owner|(owner,snapshot.selection.clone())));
                let next=reviewed.unwrap_or_default();self.instructions_saved=next.clone();self.instructions_text=next.clone();
                if self.instructions_input.read(cx).value().as_ref()!=next.as_str(){self.syncing=true;self.instructions_input.update(cx,|input,cx|input.set_value(next,window,cx));self.syncing=false;let observed=self.instructions_input.read(cx).value().to_string();self.instructions_text=observed;}
                let prompt_causal=self.prompt_refresh.is_some();self.details=None;self.find_result=None;self.history_context=None;self.history_reveal=None;self.search_rows.clear();self.imported_history.invalidate();self.search_cursor=None;self.reviewed_shelf=None;if self.recovery_insertion.as_ref().is_some_and(|v|snapshot.selection!=v.selection||!snapshot.active.as_ref().is_some_and(|a|a.project_id==v.target.project_id&&a.task_id==v.target.task_id)){self.recovery_insertion=None;if confirm{self.recovery_confirmation_waiting=false;self.stale=true;self.recovery_message=Some("The selected chat changed before confirmation. Original recovery remains available for review.".into());return;}}self.recovery_confirmation_waiting=false;self.recovery_text=None;self.recovery_message=None;self.projects=snapshot.projects.items.iter().filter_map(|x|if let OrdinaryCodeData::Inline(v)=x{Some(v.clone())}else{None}).collect();self.tasks=snapshot.tasks.items.iter().filter_map(|x|if let OrdinaryCodeData::Inline(v)=x{Some(v.clone())}else{None}).collect();self.projects_cursor=snapshot.projects.next_cursor.clone();self.tasks_cursor=snapshot.tasks.next_cursor.clone();
                let same_chat = self.active().as_ref().zip(snapshot.active.as_ref()).is_some_and(|(previous, next)| {
                    previous.project_id == next.project_id && previous.task_id == next.task_id
                });
                if matches!(self.context_section, saved_context::Section::Lessons(_))
                    && self.active().as_ref().map(|owner| &owner.project_id) != snapshot.active.as_ref().map(|owner| &owner.project_id) {
                    self.context_section = saved_context::Section::Lessons(0);
                }
                self.history_anchor = if same_chat { self.visible_history_anchor() } else { None };
                self.snapshot=Some(snapshot);self.stale=false;self.editable=false;self.history.clear();self.history_cursor=None;self.history_total=0;self.bodies.clear();self.body_revisions.clear();self.body_complete.clear();self.body_truncated.clear();self.text_cursor=None;self.text_ref=None;self.draft_revision=None;self.status=if self.creation_uncertain{self.creation_reviewed=true;"Source reloaded. Check the projects and chats; the earlier creation outcome is still unknown."}else{"Ordinary Code"}.into();if !self.closing&&self.active().is_some(){self.shelf(if confirm&&self.recovery_insertion.is_some(){Some(true)}else if prompt_causal{Some(false)}else{None});}if self.actions_refresh_after_snapshot{self.actions_refresh_after_snapshot=false;self.read_actions();}if self.session_refresh_after_snapshot{self.session_refresh_after_snapshot=false;self.load_details(task_details::Section::Session);}},
            (Pending::Projects,Some(OrdinaryCodeResult::CodeProjectsPage(OrdinaryCodeData::Inline(page))))=>{if self.projects.len().saturating_add(page.items.len())>500{self.projects_cursor=None;self.status="Project display limit reached; reopen to refresh.".into();return;}self.projects.extend(page.items.into_iter().filter_map(|v|if let OrdinaryCodeData::Inline(v)=v{Some(v)}else{None}));self.projects_cursor=page.next_cursor;},
            (Pending::Tasks,Some(OrdinaryCodeResult::CodeTasksPage(OrdinaryCodeData::Inline(page))))=>{if self.tasks.len().saturating_add(page.items.len())>500{self.tasks_cursor=None;self.status="Chat display limit reached; reopen to refresh.".into();return;}self.tasks.extend(page.items.into_iter().filter_map(|v|if let OrdinaryCodeData::Inline(v)=v{Some(v)}else{None}));self.tasks_cursor=page.next_cursor;},
            (Pending::ReviewFiles(target,selection,index),Some(OrdinaryCodeResult::CodeReviewFile(data))) => { self.receive_task_review_files(target,selection,index,data); }
            (Pending::ReviewPage(target,selection,index,revision),Some(OrdinaryCodeResult::CodeReviewFilePage(data))) => { self.receive_task_review_page(target,selection,index,revision,data); }
            (Pending::Details {target, selection, section}, Some(OrdinaryCodeResult::CodeTaskRead(data))) => {
                self.receive_details(target, selection, section, data, window, cx);
            }
            (Pending::Worktrees(owner,selection),Some(OrdinaryCodeResult::CodeWorktreesRead(OrdinaryCodeData::Inline(result))))=>{
                if !self.stale&&self.snapshot.as_ref().is_some_and(|s|s.selection==selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id)) {
                    match result.items {OrdinaryCodeData::Inline(items)=>{self.worktrees=Some((owner,selection,items));self.status="Managed worktrees reviewed. Working-tree changes were not checked.".into();},_=>{self.worktrees=None;self.status="Worktree list exceeds display limits.".into();}}
                }
            },
            (Pending::CapturedOutput(request),Some(result))=>self.finish_captured_output(request,&result,window,cx),
            (Pending::ImportRemove,Some(result))=>{
                let outcome=result.mutation_identity().map(|v|v.outcome);
                let unknown=outcome.as_ref().is_none_or(|v|matches!(v,OrdinaryCodeOutcome::Unknown));
                let applied=matches!(outcome,Some(OrdinaryCodeOutcome::Applied));
                self.imported_history.removal_finished(unknown,applied);self.search_rows.clear();self.search_cursor=None;self.stale=true;
                self.status=if applied{"Imported copy removed. The original export and current chat were not changed."}else if unknown{"Removal may have completed. Reopen and review imported copies before another attempt."}else{"Imported copy removal was rejected. Search and read it again."}.into();
            },
            (Pending::WorktreeRestore,Some(result))=>{
                let outcome=result.mutation_identity().map(|v|v.outcome);
                let unknown=outcome.as_ref().is_none_or(|v|matches!(v,OrdinaryCodeOutcome::Unknown));
                self.worktree_restore.finish(unknown);self.worktrees=None;self.stale=true;
                self.status=if matches!(outcome,Some(OrdinaryCodeOutcome::Applied)){"Worktree restoration confirmed. Reload the list."}else if unknown{"Worktree restoration may have completed. Reopen the source and review the worktree before another attempt."}else{"Worktree restoration was rejected. Reload the list."}.into();
            },
            (Pending::WorktreeOpen,Some(result))=>{
                self.worktrees=None;
                if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){self.refresh();}
                else {self.worktree_unknown=result.mutation_identity().is_none_or(|v|matches!(v.outcome,OrdinaryCodeOutcome::Unknown));self.stale=true;self.status=if self.worktree_unknown{"Worktree selection was not confirmed. Reload the source before deciding what to do."}else{"Worktree selection was rejected. Reload the list."}.into();}
            },
            (Pending::Select,Some(result))=>{if result.mutation_identity().is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Applied)){self.refresh();}else{self.status="Selection was not confirmed.".into();}},
            (Pending::PreviewInspect,Some(OrdinaryCodeResult::CodePreviewInspect(receipt)))=>{self.preview_ui.invalidate();self.stale=true;self.status=if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){"Preview marked inspected for this revision."}else{"Preview inspection was not confirmed. Review the source before retrying."}.into();if !self.closing{self.refresh();}},
            (Pending::PreviewAccept,Some(OrdinaryCodeResult::CodeReviewAccept(receipt)))=>{self.preview_ui.invalidate();self.stale=true;self.status=if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){"Revision accepted and local checkpoint saved."}else{"Acceptance was not confirmed. Review the source before retrying."}.into();if !self.closing{self.refresh();}},
            (Pending::PreviewStart,Some(OrdinaryCodeResult::CodePreviewStart(receipt)))=>{self.preview_ui.invalidate();self.stale=true;self.status=if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){"Tutorial preview is starting. Reload and review its status before opening."}else{"Preview start was not confirmed. Review the source before retrying."}.into();if !self.closing{self.refresh();}},
            (Pending::PreviewStop,Some(OrdinaryCodeResult::CodePreviewStop(receipt)))=>{self.preview_ui.invalidate();self.stale=true;self.status=if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){"Tutorial preview stopped."}else{"Preview stop was not confirmed; keep this window open and review the source."}.into();if !self.closing{self.refresh();}},
            (Pending::CreateTutorial,Some(OrdinaryCodeResult::CodeProjectCreate(receipt)))=>{if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.status="Tutorial copy created. Reloading the project and chat.".into();if !self.closing{self.refresh();}}else if matches!(receipt.outcome,OrdinaryCodeOutcome::Unknown){self.creation_uncertain=true;self.creation_reviewed=false;self.status="Tutorial creation may have completed; check the project list before trying again.".into();}else{self.status="Tutorial creation was rejected. Review the source before trying again.".into();}},
            (Pending::CreateProject,Some(OrdinaryCodeResult::CodeProjectCreate(receipt)))=>{if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.syncing=true;self.project_input.update(cx,|v,cx|v.set_value(String::new(),window,cx));self.syncing=false;self.project_name.clear();if !self.closing{self.refresh();}}else if matches!(receipt.outcome,OrdinaryCodeOutcome::Unknown){self.creation_uncertain=true;self.creation_reviewed=false;self.status="Creation may have completed; check the source before trying again.".into();}else{self.status="Project creation was rejected; your text is retained.".into();}},
            (Pending::CreateTask,Some(OrdinaryCodeResult::CodeTaskCreate(receipt)))=>{if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){self.syncing=true;self.chat_input.update(cx,|v,cx|v.set_value(String::new(),window,cx));self.syncing=false;self.chat_request.clear();if !self.closing{self.refresh();}}else if matches!(receipt.outcome,OrdinaryCodeOutcome::Unknown){self.creation_uncertain=true;self.creation_reviewed=false;self.status="Creation may have completed; check the source before trying again.".into();}else{self.status="Chat creation was rejected; your text is retained.".into();}},
            (Pending::Shelf(causal),Some(OrdinaryCodeResult::CodePromptsRead(OrdinaryCodeData::Inline(shelf))))=>{if !self.stale {if let (Some(owner),Some(snapshot))=(self.active(),self.snapshot.as_ref()){self.reviewed_shelf=Some((owner,snapshot.selection.clone(),shelf.clone()));}}let composing=self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let mut verified=causal==Some(true)&&!self.stale&&!composing&&self.recovery_insertion.as_ref().is_some_and(|v|self.snapshot.as_ref().is_some_and(|s|s.selection==v.selection&&s.active.as_ref().is_some_and(|a|a.project_id==v.target.project_id&&a.task_id==v.target.task_id))&&shelf.draft_revision>=v.revision&&shelf.draft.as_ref().is_some_and(|d|d.mode==v.mode&&matches!(&d.text,OrdinaryCodeData::Inline(text) if text==&v.after)&&matches!(&d.files,OrdinaryCodeData::Inline(items) if items.is_empty())&&matches!(&d.images,OrdinaryCodeData::Inline(items) if items.is_empty())&&match &d.annotations{None=>true,Some(OrdinaryCodeData::Inline(items))=>items.is_empty(),_=>false}));self.draft_revision=Some(shelf.draft_revision);let mut text=String::new();self.editable=true;self.draft_mode="chat".into();if let Some(d)=shelf.draft {self.draft_mode=d.mode;match d.text{OrdinaryCodeData::Inline(v)=>text=v,_=>self.editable=false};if self.editable&&(!matches!(&d.files,OrdinaryCodeData::Inline(items) if items.is_empty())||!matches!(&d.images,OrdinaryCodeData::Inline(items) if items.is_empty())||!match &d.annotations {None=>true,Some(OrdinaryCodeData::Inline(items))=>items.is_empty(),_=>false}){self.status="Saving text keeps this draft’s existing attachments.".into();}}let actual=self.input.read(cx).value().to_string();let prompt_baseline=self.prompt_refresh.take();let newer_edits=if let Some(baseline)=prompt_baseline.as_ref(){preserve_prompt_input(&baseline.baseline,&actual,composing)}else{composing||(causal.is_some()&&actual!=self.saved)};self.saved=text.clone();if newer_edits{self.draft=actual;if composing{self.status="Finish composing and review the draft before saving.".into();}}else{self.draft=text.clone();if self.input.read(cx).value().as_ref()!=text.as_str(){self.syncing=true;self.input.update(cx,|input,cx|input.set_value(text.clone(),window,cx));self.syncing=false;let observed=self.input.read(cx).value().to_string();if observed!=text{verified=false;self.draft=observed;if self.retained_draft.is_none(){if let Some(owner)=self.active(){self.retained_draft=Some((owner,text.clone()));}}if self.editable{self.status="The editor changed the saved text. Copy the original and review the draft before saving.".into();}else{self.saved=self.draft.clone();self.status="The original remains saved. Copy it if needed; this draft cannot be edited here.".into();}}}}if verified{let insertion=self.recovery_insertion.take();if !newer_edits&&insertion.as_ref().is_some_and(|v|self.input.read(cx).value().as_ref()==v.after.as_str()){self.retirement_candidate=insertion;}self.recovery_message=Some(if newer_edits{"Earlier inserted words were saved and confirmed; newer edits remain. Original recovery is kept."}else{"Inserted words were saved and confirmed. Original recovery remains available for review."}.into());}else if causal==Some(true)&&self.recovery_insertion.take().is_some(){self.recovery_message=Some("The saved draft did not confirm this insertion. Original recovery remains available for review.".into());}if !self.closing&&self.active().and_then(|v|v.task_id).is_some(){self.history(None);}},
            (Pending::Context {message_id,serial,target,selection},Some(OrdinaryCodeResult::HistoryRead(OrdinaryCodeData::Inline(page)))) => {
                let current=!self.stale && !self.closing && serial==self.find_serial && self.snapshot.as_ref().is_some_and(|snapshot|snapshot.selection==selection && snapshot.active.as_ref().is_some_and(|active|active.project_id==target.project_id && active.task_id==target.task_id))
                    && self.find_result.as_ref().and_then(|result|result.hit.as_ref()).is_some_and(|hit|hit.message_id==message_id);
                if current && page.messages.len()<=15 && page.messages.iter().filter(|row|row.id==message_id).count()==1 {
                    self.history_context=Some((message_id,page.messages));self.status="Showing saved match and nearby messages.".into();
                } else {self.history_context=None;self.status="The match context changed or could not be confirmed.".into();}
            }
            (Pending::History { older }, Some(OrdinaryCodeResult::HistoryRead(OrdinaryCodeData::Inline(page)))) => {
                if self.apply_history_page(page, older) && self.history_reveal.is_some() { self.advance_history_reveal(); }
                else if self.history_reveal.is_some() { self.history_reveal=None; }
                if !older { self.reload_held_queue(); }
            }
            (Pending::Text(id),Some(OrdinaryCodeResult::MessageTextRead(OrdinaryCodeData::Inline(OrdinaryCodeTextChunk::History(chunk)))))=>{if self.body_revisions.get(&id).is_some_and(|revision|revision!=&chunk.record_revision){self.body_complete.remove(&id);self.status="Message changed while it was being read.".into();self.text_ref=None;self.text_cursor=None;return;}self.body_revisions.entry(id.clone()).or_insert(chunk.record_revision);if chunk.capture_truncated{self.body_truncated.insert(id.clone());}if self.bodies.values().map(String::len).sum::<usize>().saturating_add(chunk.text.len())>8*1024*1024||self.bodies.get(&id).map_or(0,String::len).saturating_add(chunk.text.len())>1024*1024{self.body_complete.remove(&id);self.status="Message exceeds the display limit.".into();self.text_ref=None;self.text_cursor=None;return;}let body=self.bodies.entry(id.clone()).or_default();body.push_str(&chunk.text);self.text_cursor=chunk.next_cursor;self.text_ref=self.text_cursor.as_ref().map(|_|id.clone());if self.text_cursor.is_none()&&!self.body_truncated.contains(&id)&&!self.history.iter().any(|message|message.body_ref==id&&message.capture_truncated){self.body_complete.insert(id);}},
            (Pending::Save(sent,join),Some(OrdinaryCodeResult::CodeDraftSave(receipt)))=>{if matches!(receipt.outcome,OrdinaryCodeOutcome::Applied){if !join&&self.recovery_insertion.take().is_some(){self.recovery_message=Some("A different draft was saved. Original recovery remains available for review.".into());}self.saved=sent;self.draft_revision=None;if !self.closing{if join&&self.recovery_insertion.is_some(){self.recovery_confirmation_waiting=true;self.stale=true;}else{self.shelf(Some(false));}}}else{self.stale=true;self.status="Draft save was not confirmed. Keep your draft and reload before saving again.".into();if self.closing{self.close_result=Some(false);}}},
            (Pending::Ack,Some(OrdinaryCodeResult::StateAck(_)))=>{},
            _=>{self.recovery_confirmation_waiting=false;self.status="The ordinary response could not be safely displayed.".into();if self.closing{self.close_result=Some(false);}}
        }
    }
}
impl Render for OrdinaryCodeView {
 fn render(&mut self,window:&mut Window,cx:&mut Context<Self>)->impl IntoElement {
    if let Some(view) = self.plan_workspace(cx) { return view; }
    self.discard_stale_format();
    let busy_elsewhere=self.validation.busy()||self.office_import.busy()||self.transcript.busy()||self.image_annotation_active()||self.draft_annotation_ticket.is_some()||self.editor.active()||self.sites_preview.active()||self.office_export_ticket.is_some()||self.saved_export_intent.is_some()||self.pending.is_some()||self.draft_attachment_removal.is_some()||self.draft_image_picker_busy()||self.job_ticket.is_some()||self.asset_ticket.is_some()||self.asset_image_ticket.is_some()||self.brand_ticket.is_some()||self.template_ticket.is_some()||self.work_ticket.is_some()||self.work_open_ticket.is_some()||self.work_rename_ticket.is_some()||self.work_create_ticket.is_some()||self.closing||self.recovery_request.is_some()||self.speech.busy();
    let busy=busy_elsewhere||self.draft_files_busy()||self.lesson_ui.busy()||self.lifecycle.busy()||self.declarations.busy()||self.recent_context.busy()||self.draft_context.busy()||self.handoff.busy()||self.draft_transfer.busy()||self.managed_git.busy();let work_navigation_blocked=busy||self.media_render.active()||self.work_rename_owner.is_some();let blocked=busy||self.work_rename_owner.is_some()||self.stale||self.dirty()||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain;let create_blocked=blocked||self.creation_uncertain;
    if self.tutorial_review.is_some() && !self.closing {
        return div()
            .id("ordinary.tutorial.review.details")
            .role(Role::Group)
            .aria_label("Review tutorial copy")
            .size_full().flex().flex_col().items_start().gap_2().p_3()
            .child("Create a local copy of the Tea Store tutorial?")
            .child("The copy opens in a new project with a demo chat.")
            .child(Button::new("ordinary.tutorial.confirm").label("Create tutorial copy")
                .on_activate(create_blocked || !self.available(OrdinaryCodeMethod::CodeProjectCreate),
                    cx.listener(|this, _, _, cx| { this.create_tutorial(); cx.notify(); })))
            .child(Button::new("ordinary.tutorial.cancel").label("Cancel tutorial creation")
                .on_activate(false, cx.listener(|this, _, _, cx| { this.tutorial_review = None; cx.notify(); })))
            .into_any_element();
    }
    let mut side=div().id("ordinary.projects.scroll").w_48().min_h_0().flex_shrink_0().flex().flex_col().gap_2().p_3().overflow_y_scroll().child("Projects and chats");
    for project in &self.projects{let id=project.id.clone();let label=if self.active().as_ref().is_some_and(|owner|owner.project_id==id){format!("{} (selected)",project.name)}else{project.name.clone()};side=side.child(Button::new(SharedString::from(format!("ordinary.project.{id}"))).label(label).disabled(blocked).on_click(cx.listener(move|this,_,window,cx|{this.select(id.clone(),true,window,cx);cx.notify();})));}
    if let Some(cursor)=self.projects_cursor.clone(){side=side.child(Button::new("ordinary.projects.more").label("More projects").disabled(busy).on_click(cx.listener(move|this,_,_,cx|{this.send(Pending::Projects,OrdinaryCodeOperation::CodeProjectsPage(OrdinaryCodeProjectsPageParams{cursor:Some(cursor.clone()),page_size:Some(50)}));cx.notify();})));}
    for task in &self.tasks{let id=task.id.clone();side=side.child(Button::new(SharedString::from(format!("ordinary.task.{id}"))).label(task.title.clone()).disabled(blocked).on_click(cx.listener(move|this,_,window,cx|{this.select(id.clone(),false,window,cx);cx.notify();})));}
    if let Some(cursor)=self.tasks_cursor.clone(){side=side.child(Button::new("ordinary.tasks.more").label("More chats").disabled(busy).on_click(cx.listener(move|this,_,_,cx|{let project_id=this.active().map(|v|v.project_id);this.send(Pending::Tasks,OrdinaryCodeOperation::CodeTasksPage(OrdinaryCodeTasksPageParams{cursor:Some(cursor.clone()),page_size:Some(50),project_id,include_archived:false}));cx.notify();})));}
    side=side.child(Button::new("ordinary.archive.toggle").label(if self.show_archived{"Hide archived chats"}else{"Show archived chats"}).disabled(blocked||!self.available(OrdinaryCodeMethod::CodeTasksPage)||self.active().is_none()).on_click(cx.listener(|this,_,_,cx|{this.show_archived=!this.show_archived;if this.show_archived{this.load_archived(false);}cx.notify();})));
    if self.show_archived {
        side=side.child(div().child("Archived chats are permanently deleted after 30 days. Restore before then."));
        side=side.child(Button::new("ordinary.archive.reload").label("Load archived chats").disabled(blocked||!self.available(OrdinaryCodeMethod::CodeTasksPage)||self.active().is_none()).on_click(cx.listener(|this,_,_,cx|{this.load_archived(false);cx.notify();})));
        if self.active().is_some_and(|owner|self.archived_project.as_ref()==Some(&owner.project_id)) {
            for task in &self.archived_tasks {let id=task.id.clone();side=side.child(Button::new(SharedString::from(format!("ordinary.archived.{id}"))).label(format!("Archived: {}",task.title)).disabled(blocked).on_click(cx.listener(move|this,_,window,cx|{this.archive_confirm=None;this.select(id.clone(),false,window,cx);cx.notify();})));}
            if self.archived_cursor.is_some(){side=side.child(Button::new("ordinary.archive.more").label("More archived chats").disabled(blocked).on_click(cx.listener(|this,_,_,cx|{this.load_archived(true);cx.notify();})));}
        }
    }
    let layout = div().id("ordinary.window").size_full().min_h_0().flex()
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.keyboard_navigation(event, window, cx)));
    let layout = if self.sidebar_hidden||self.personal.shown { layout } else { layout.child(side) };
    if self.personal.shown {
        let mut panel=div().id("ordinary.personal.surface").flex_1().min_w_0().min_h_0().flex().flex_col().gap_2().p_3()
            .child(div().child("Personal / Meta · offline local shell · no live account or network"))
            .child(Button::new("ordinary.personal.back").label("Back to workspace").on_click(cx.listener(|this,_,_,cx|{this.personal.hide(cx);cx.notify();})));
        if let Some(entity)=self.personal.entity(){panel=panel.child(div().flex_1().min_h_0().child(entity));}
        return layout.child(panel).into_any_element();
    }
    if self.preview_ui.active(){
        let mut panel=div().id("ordinary.preview.surface").role(Role::Group).aria_label("Local tutorial preview").flex_1().min_w_0().min_h_0().flex().flex_col().gap_2().p_3()
            .child(div().child("Local tutorial preview"))
            .child(div().id("ordinary.preview.status").role(Role::Status).aria_label(self.preview_ui.message.clone()).child(self.preview_ui.message.clone()))
            .child(Button::new("ordinary.preview.close_viewer").label("Close viewer").on_activate(self.pending.is_some(),cx.listener(|this,_,_,cx|{this.preview_ui.close();cx.notify();})));
        panel=panel.child(Button::new("ordinary.preview.inspect").label("Mark this preview inspected").on_activate(self.pending.is_some()||!self.preview_ui.can_inspect(cx)||!self.available(OrdinaryCodeMethod::CodePreviewInspect),cx.listener(|this,_,_,cx|{this.preview_inspect(cx);cx.notify();})));
        if let Some(entity)=self.preview_ui.entity(){panel=panel.child(div().flex_1().min_h_0().child(entity));}
        return layout.child(panel).into_any_element();
    }
    if self.sites_preview.active(){
        return layout.child(sites_preview::surface(self, cx)).into_any_element();
    }
    if self.editor.active(){
        let editor_heading=self.editor.heading();
        let mut panel=div().id("ordinary.work.editor").role(Role::Group).aria_label(editor_heading).flex_1().min_w_0().min_h_0().flex().flex_col().gap_2().p_3()
            .child(div().id("ordinary.editor.heading").role(Role::Heading).aria_label(editor_heading).child(editor_heading))
            .child(div().id("ordinary.editor.status").role(Role::Status).aria_label(self.editor.message.clone()).child(self.editor.message.clone()))
            .child(Button::new("ordinary.work.editor.close").label("Close saved Work editor").on_click(cx.listener(|this,_,_,cx|{this.editor.request_close(false,cx);cx.notify();})));
        if let Some(entity)=self.editor.entity(){panel=panel.child(div().id("ordinary.work.editor.host").flex_1().min_h_0().child(ordinary_editor::Placement{inner:entity.into_any_element(),owner:cx.entity().downgrade()}));}
        return layout.child(panel).into_any_element();
    }
    let mut toolbar=div().id("ordinary.tools.toolbar").flex().flex_wrap().gap_2()
        .child(Button::new("ordinary.sidebar.toggle").label(if self.sidebar_hidden {"Show sidebar"} else {"Hide sidebar"})
            .on_click(cx.listener(|this,_,_,cx| {this.sidebar_hidden = !this.sidebar_hidden; cx.notify();})));
    for &(group,id,label) in TOOL_GROUPS {
        let text=format!("{} {}",if self.tools_group==Some(group){"Hide"}else{"Show"},label);
        toolbar=toolbar.child(Button::new(id).label(text).on_activate(self.office_import.busy()||self.work_rename_owner.is_some()||self.work_rename_ticket.is_some()||self.work_create_ticket.is_some()||self.work_create_unknown,cx.listener(move|this,_,_,cx|{if this.tools_group==Some(ToolGroup::Work){this.asset_open=false;this.reset_asset_scope();}this.tools_group=if this.tools_group==Some(group){None}else{Some(group)};cx.notify();})));
    }
    if (self.work_page.is_some()||self.work_touched||self.tools_group==Some(ToolGroup::Work))&&!self.actor_stopped{let text=if self.tools_group==Some(ToolGroup::Work){"Hide Work library"}else{"Show Work library"};toolbar=toolbar.child(Button::new("ordinary.tools.work").label(text).disabled(self.office_import.busy()||self.work_rename_owner.is_some()||self.work_rename_ticket.is_some()||self.work_create_ticket.is_some()||self.work_create_unknown).on_click(cx.listener(|this,_,_,cx|{if this.tools_group==Some(ToolGroup::Work){this.asset_open=false;this.reset_asset_scope();}this.tools_group=if this.tools_group==Some(ToolGroup::Work){None}else{Some(ToolGroup::Work)};cx.notify();})));}
    if self.personal.available()&&!self.actor_stopped {
        toolbar=toolbar.child(Button::new("ordinary.tools.personal").label("Open Personal / Meta (offline)").disabled(busy||self.media_render.active()||self.work_rename_owner.is_some()).on_click(cx.listener(|this,_,window,cx|{this.personal.open(&this.actor,window,cx);cx.notify();})));
    }
    // Wrapped tools and an expanded attachment picker must leave room for history
    // and input when the user resizes the window or changes Windows display scaling.
    let viewport_height = f32::from(window.viewport_size().height);
    let toolbar = div().id("ordinary.tools.toolbar-scroll").role(Role::Group)
        .aria_label("Workspace tools").max_h(px(viewport_height * 0.23))
        .flex_shrink_0().overflow_y_scroll().child(toolbar);
    let mut content=div().id("ordinary.content").flex_1().min_w_0().min_h_0().flex().flex_col().gap_2().p_3()
      .child(div().id("ordinary.code.status").role(Role::Status).aria_label(self.status.clone()).child(self.status.clone()))
      .child(toolbar);
    if !self.personal.message.is_empty(){content=content.child(div().id("ordinary.personal.status").role(Role::Status).child(self.personal.message.clone()));}
    if self.actor_stopped {
        let mut notice=div().id("ordinary.stopped.close").role(Role::Group).flex().flex_col().gap_2()
            .child("The source is unavailable. Unsaved edits and earlier unconfirmed writes are retained. Exiting does not confirm that those writes were saved.")
            .child(Button::new("ordinary.stopped.copy").label("Copy Code text").on_click(cx.listener(|this,_,_,cx|{this.copy_stopped_code_text(cx);cx.notify();})));
        if self.stopped_close.reviewing {
            notice=notice.child("Exit without saving ALL remaining local edits? Review Work, Finance, Sites and Spaces edits too. Existing saved files will not be changed by this choice.")
                .child(Button::new("ordinary.stopped.discard_exit").label("Discard unsaved changes and exit")
                    .disabled(!self.stopped_close.can_exit(self.stopped_exit_blocked()))
                    .on_click(cx.listener(|this,_,window,cx|{this.discard_stopped_and_exit(window,cx);})))
                .child(Button::new("ordinary.stopped.keep").label("Keep window open").on_click(cx.listener(|this,_,_,cx|{this.stopped_close.cancel_review();cx.notify();})));
            if !self.stopped_close.can_exit(self.stopped_exit_blocked()) {
                if self.spaces.parked_draft_counts() != (0, 0) {
                    notice=notice.child(Button::new("ordinary.stopped.spaces.review")
                        .label("Review parked Spaces drafts")
                        .on_activate(false, cx.listener(|this, _, _, cx| { this.review_parked_spaces_release(cx); })));
                } else {
                    notice=notice.child("Exit is unavailable while process cleanup or another owned operation is unconfirmed.");
                }
            }
        } else {
            notice=notice.child(Button::new("ordinary.stopped.review_exit").label("Review exit without saving").on_click(cx.listener(|this,_,window,cx|{this.begin_close(window,cx);cx.notify();})));
        }
        content=content.child(notice);
    }

    if self.work_rename_owner.as_ref().is_some_and(|owner|!self.work_rename_current(owner)) {
        content=content.child(div().id("ordinary.work.rename.retained").role(Role::Group).aria_label("Retained Work edit").child("A later Work title edit is still open. Copy or discard it to continue.")
            .child(Input::new(&self.work_rename_input).aria_label("Retained Work edit").disabled(self.work_rename_ticket.is_some()))
            .child(Button::new("ordinary.work.rename.retained.discard").label("Discard Work edit").disabled(self.work_rename_ticket.is_some()).on_click(cx.listener(|this,_,window,cx|{this.discard_work_rename(window,cx);cx.notify();}))));
    }
    if self.tools_group!=Some(ToolGroup::Speech) && !self.speech.message.is_empty(){content=content.child(div().id("ordinary.speech.status.summary").role(Role::Status).aria_label(self.speech.message.clone()).child(self.speech.message.clone()));}
    if self.retained_draft.is_some() && self.tools_group!=Some(ToolGroup::Prompts){content=content.child(div().id("ordinary.retained.summary").role(Role::Status).aria_label("A retained draft is available under saved prompts and retained draft.").child("A retained draft is available under saved prompts and retained draft."));}
    if self.media_render.active() || self.tools_group == Some(ToolGroup::Work) {
        content = self.render_job_controls(content, cx);
    }
    if let Some(group)=self.tools_group {
    let expanded = match group {
        ToolGroup::Work => self.work_expanded,
        ToolGroup::Sites => self.sites.expanded,
        _ => false,
    };
    let reading_import = group == ToolGroup::Search && self.imported_history.shown();
    let scroll_id = if reading_import { "ordinary.tools.imported-scroll" } else if group == ToolGroup::Sites { "ordinary.sites.scroll" } else { "ordinary.tools.scroll" };
    let panel = div().id(scroll_id).flex().flex_col().gap_2().p_2().overflow_y_scroll();
    let panel = if group == ToolGroup::Work { panel.track_scroll(&self.work_scroll) } else { panel };
    let pane_height = if reading_import { (f32::from(window.viewport_size().height) * 0.4).min(440.) } else { 220. };
    let mut tools = if expanded { panel.flex_1().min_h_0() } else { panel.max_h(px(pane_height)).flex_shrink_0() };
    if group==ToolGroup::Work {
        tools=self.office_import_controls(tools,cx);
        let heading = div().id("ordinary.work.heading").role(Role::Heading).aria_label("Work library").child("Work library");
        let resize = Button::new("ordinary.work.expand")
            .label(if expanded { "Show chat alongside Work" } else { "Expand Work library" })
            .on_click(cx.listener(|this, _, _, cx| { this.work_expanded = !this.work_expanded; cx.notify(); }));
        tools = tools.child(div().flex().items_center().justify_between().child(heading).child(resize));
        tools=tools.child(div().flex().gap_1().child(Button::new("ordinary.work.saved.tab").label(if !self.template_mode&&!self.brand_mode&&!self.job_mode{"Saved Work (selected)"}else{"Saved Work"}).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{if this.template_mode||this.brand_mode||this.job_mode{this.template_mode=false;this.brand_mode=false;this.job_mode=false;this.reset_work_scope();}cx.notify();}))).child(Button::new("ordinary.work.templates.tab").label(if self.template_mode{"Templates (selected)"}else{"Templates"}).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{if !this.template_mode||this.job_mode{this.template_mode=true;this.brand_mode=false;this.job_mode=false;this.reset_work_scope();}cx.notify();}))).child(Button::new("ordinary.work.brands.tab").label(if self.brand_mode{"Brand Kits (selected)"}else{"Brand Kits"}).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{if !this.brand_mode||this.job_mode{this.brand_mode=true;this.template_mode=false;this.job_mode=false;this.reset_work_scope();}cx.notify();}))).child(Button::new("ordinary.work.jobs.tab").label(if self.job_mode{"Saved jobs (selected)"}else{"Saved jobs"}).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{if !this.job_mode{this.job_mode=true;this.brand_mode=false;this.template_mode=false;this.reset_work_scope();}cx.notify();}))));
        if !self.brand_mode&&!self.job_mode {tools=tools.child(Input::new(&self.work_input).aria_label("Search saved Work or templates").disabled(work_navigation_blocked||self.actor_stopped));}
        if self.job_mode {
            tools=tools.child(div().id("ordinary.jobs.notice").role(Role::Status).aria_label("Saved job records only. Current activity and outputs have not been verified.").child("Saved job records only. Current activity and outputs have not been verified."));
            tools=tools.child(Button::new("ordinary.jobs.refresh").label("Refresh saved jobs").disabled(work_navigation_blocked).on_click(cx.listener(|this,_,_,cx|{this.reset_work_scope();cx.notify();})));
            if let Some(page)=&self.job_page {
                if page.items.is_empty(){tools=tools.child(div().child("No saved jobs in this profile."));}
                for (index,job) in page.items.iter().enumerate(){let label=format!("{} · {} · last saved {}{}{}{}{}",job.title,job.format,job.state,job.revision.map(|v|format!(" · revision {v}")).unwrap_or_default(),job.updated_at.as_ref().or(job.created_at.as_ref()).map(|v|format!(" · {v}")).unwrap_or_default(),if job.remote{" · remote"}else{""},if job.uncertain{" · completion unconfirmed"}else{""});let mut row=div().id(SharedString::from(format!("ordinary.jobs.item.{index}"))).role(Role::Group).aria_label(label.clone()).child(label);if job.uncertain||["cancelled","failed","interrupted"].contains(&job.state.as_str()){let details=job.diagnostics.summary();row=row.child(div().id(SharedString::from(format!("ordinary.jobs.details.{index}"))).role(Role::Status).aria_label(details.clone()).child(details));if job.stage_inspection_available{let id=job.id.clone();let revision=page.revision.clone();row=row.child(Button::new(SharedString::from(format!("ordinary.jobs.inspect.{index}"))).label("Inspect private output").disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{match this.actor.jobs(serde_json::json!({"operation":"jobs","inspectJobId":id,"revision":revision})){Ok(ticket)=>this.job_ticket=Some((this.work_scope,ticket)),Err(_)=>this.status="Private output inspection was not admitted.".into()}cx.notify();})));}}tools=tools.child(row);}
                if let Some(cursor)=page.next_cursor.clone(){let revision=page.revision.clone();tools=tools.child(Button::new("ordinary.jobs.more").label("Next saved jobs").disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{let params=serde_json::json!({"operation":"jobs","cursor":cursor,"revision":revision});match this.actor.jobs(params){Ok(ticket)=>this.job_ticket=Some((this.work_scope,ticket)),Err(_)=>this.status="Saved jobs page was not admitted.".into()}cx.notify();})));}
            }
        } else if self.brand_mode {
            tools=tools.child(Button::new("ordinary.brands.refresh").label("Refresh Brand Kits").disabled(work_navigation_blocked).on_click(cx.listener(|this,_,_,cx|{this.reset_work_scope();cx.notify();})));
            if let Some(page)=&self.brand_page {
                if page.items.is_empty(){tools=tools.child(div().id("ordinary.brands.empty").role(Role::Label).aria_value("No saved Brand Kits in this native profile.").child("No saved Brand Kits in this native profile."));}
                if let Some(kit)=&self.brand_detail {
                    let colors=format!("Colors: {}",if kit.colors.is_empty(){"None".into()}else{kit.colors.join(", ")});
                    let fonts=format!("Fonts: {}",if kit.fonts.is_empty(){"None".into()}else{kit.fonts.join(", ")});
                    tools=tools.child(div().id("ordinary.brands.detail.name").role(Role::Heading).aria_label(format!("Brand Kit: {}",kit.name)).child(kit.name.clone()))
                        .child(div().id("ordinary.brands.detail.colors").role(Role::Group).aria_label(colors.clone()).child(colors))
                        .child(div().id("ordinary.brands.detail.fonts").role(Role::Group).aria_label(fonts.clone()).child(fonts));
                    for (index,(name,style)) in kit.text_styles.iter().enumerate() {
                        let text=format!("{}: {}{}{}{}",name,style.font_family.as_deref().unwrap_or("Default font"),style.color.as_ref().map(|x|format!(" · {x}")).unwrap_or_default(),style.font_size.map(|x|format!(" · {x} pt")).unwrap_or_default(),style.font_weight.map(|x|format!(" · weight {x}")).unwrap_or_default());
                        tools=tools.child(div().id(SharedString::from(format!("ordinary.brands.detail.style.{index}"))).role(Role::Group).aria_label(text.clone()).child(text));
                    }
                    tools=tools.child(Button::new("ordinary.brands.back").label("Back to Brand Kits").on_click(cx.listener(|this,_,_,cx|{this.brand_detail=None;cx.notify();})));
                } else {for item in &page.items {let id=item.id.clone();let revision=page.revision.clone();tools=tools.child(Button::new(SharedString::from(format!("ordinary.brands.item.{id}"))).label(item.name.clone()).disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{let params=serde_json::json!({"operation":"brands","id":id,"revision":revision});match this.actor.brands(params){Ok(ticket)=>this.brand_ticket=Some((this.work_scope,true,ticket)),Err(_)=>this.status="Brand details were not admitted.".into()}cx.notify();})));}}
                if let Some(cursor)=page.next_cursor.clone(){let revision=page.revision.clone();tools=tools.child(Button::new("ordinary.brands.more").label("More Brand Kits").disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{let params=serde_json::json!({"operation":"brands","cursor":cursor,"revision":revision});match this.actor.brands(params){Ok(ticket)=>this.brand_ticket=Some((this.work_scope,false,ticket)),Err(_)=>this.status="More Brand Kits were not admitted.".into()}cx.notify();})));}
            }
        } else if self.template_mode {
            tools=tools.child(Button::new("ordinary.templates.favorites").label(if self.template_favorites{"Favorites only (selected)"}else{"Show favorites only"}).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{this.template_favorites=!this.template_favorites;this.reset_work_scope();cx.notify();}))).child(Button::new("ordinary.templates.refresh").label("Refresh templates").disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{this.reset_work_scope();cx.notify();})));
            if let Some(page)=&self.template_page {
                if page.items.is_empty(){tools=tools.child(div().child("No templates match this search."));}
                if let Some(item)=&self.template_detail {
                    let layout=item.layout.as_deref().unwrap_or("Layout details unavailable");
                    tools=tools.child(div().id("ordinary.templates.detail").role(Role::Group).aria_label(format!("Template details: {}",item.title))
                        .child(format!("{} · {} · {} · {}{}\n{}",item.title,item.kind,item.category,if item.builtin{"Built-in"}else{"Personal"},if item.favorite{" · Favorite"}else{""},item.description))
                        .child(div().id("ordinary.templates.layout").role(Role::Label).aria_value(layout.to_owned()).child(layout.to_owned())));
                    let (id,kind,title,revision)=(item.id.clone(),item.kind.clone(),item.title.clone(),page.revision.clone());
                    tools=tools.child(Button::new("ordinary.templates.use").label("Use this template").disabled(work_navigation_blocked||self.work_create_unknown).on_click(cx.listener(move|this,_,_,cx|{this.create_work(kind.clone(),title.clone(),Some((id.clone(),revision.clone())),cx);})))
                }
                for item in &page.items {let id=item.id.clone();let rev=page.revision.clone();let label=format!("{} · {}{}",item.title,item.kind,if item.favorite{" · Favorite"}else{""});tools=tools.child(Button::new(SharedString::from(format!("ordinary.templates.item.{id}"))).label(label).disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{this.template_detail=None;let params=serde_json::json!({"operation":"templates","id":id,"revision":rev});match this.actor.templates(params){Ok(ticket)=>this.template_ticket=Some((this.work_scope,true,ticket)),Err(_)=>this.status="Template details were not admitted.".into()}cx.notify();})));}
                if let Some(cursor)=page.next_cursor.clone(){let revision=page.revision.clone();tools=tools.child(Button::new("ordinary.templates.more").label("More templates").disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{let params=serde_json::json!({"operation":"templates","query":this.work_query.query,"favorites":this.template_favorites,"cursor":cursor,"revision":revision});match this.actor.templates(params){Ok(ticket)=>this.template_ticket=Some((this.work_scope,false,ticket)),Err(_)=>this.status="More templates were not admitted.".into()}cx.notify();})));}
            }
        } else {
        let mut filters=div().flex().flex_wrap().gap_1();
        for (id,label,kind) in [("ordinary.work.kind.all","All",None),("ordinary.work.kind.design","Design",Some("design")),("ordinary.work.kind.image","Image",Some("image")),("ordinary.work.kind.slides","Slides",Some("slides")),("ordinary.work.kind.document","Documents",Some("document")),("ordinary.work.kind.video","Video",Some("video")),("ordinary.work.kind.motion","Motion",Some("motion")),("ordinary.work.kind.dashboard","Dashboards",Some("dashboard"))] {
            let selected=self.work_query.kind.as_deref()==kind;let text=if selected{format!("{label} (selected)")}else{label.to_string()};
            filters=filters.child(Button::new(id).label(text).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(move|this,_,_,cx|{let next=kind.map(str::to_owned);if this.work_query.kind!=next{this.work_query.kind=next;this.reset_work_scope();}cx.notify();})));
        }
        let mut create=div().flex().flex_wrap().gap_1();
        for (id,label,kind) in [("ordinary.work.new.document","New Document","document"),("ordinary.work.new.slides","New Slides","slides"),("ordinary.work.new.motion","New Motion","motion"),("ordinary.work.new.video","New Video","video"),("ordinary.work.new.design","New Design","design"),("ordinary.work.new.image","New Image","image")] {
            let kind=kind.to_owned();let title=format!("Untitled {label}");create=create.child(Button::new(id).label(label).disabled(work_navigation_blocked||self.work_create_unknown||self.actor_stopped).on_click(cx.listener(move|this,_,_,cx|{this.create_work(kind.clone(),title.clone(),None,cx);})));}
        tools=tools.child(create).child(filters).child(Button::new("ordinary.work.refresh").label("Refresh Work library").disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{this.reset_work_scope();cx.notify();})));
        if let Some(page)=&self.work_page {
            if page.items.is_empty(){tools=tools.child(div().id("ordinary.work.empty").role(Role::Label).aria_value("No saved Work items match these filters.").child("No saved Work items match these filters."));}
            if let Some(item)=self.work_selected.as_ref().and_then(|id|page.items.iter().find(|item|&item.id==id)) {
                let summary=format!("{} · {} · {} · library updated {}{}",item.title,item.kind,item.team,item.updated_at,item.document_revision.map(|revision|format!(" · recorded document revision {revision}")).unwrap_or_default());
                tools=tools.child(div().id("ordinary.work.selected").role(Role::Group).aria_label(format!("Selected Work item: {summary}")).child(summary));
                let studio=item.document_version==Some(2)&&item.document_revision.is_some();
                let legacy=item.document_version.is_none()&&item.document_revision.is_none()&&matches!(item.kind.as_str(),"dashboard"|"document"|"slides"|"motion");
                if studio&&item.kind=="document" {
                    for (editable, button_id, label) in [(false,"ordinary.work.editor.open","Open saved document (read only)"),(true,"ordinary.work.editor.edit","Edit saved document")] {
                        let id=item.id.clone();let revision=page.revision;let document_revision=item.document_revision.expect("studio revision");
                        tools=tools.child(Button::new(button_id).label(label).disabled(work_navigation_blocked||self.actor_stopped||self.work_rename_unknown).on_click(cx.listener(move|this,_,_,cx|{
                            this.asset_open=false;this.reset_asset_scope();this.work_preview=None;
                            match this.actor.work_open(id.clone(),revision,Some(document_revision),None,None){Ok(ticket)=>{this.editor_open_intent=Some((id.clone(),revision,document_revision,editable,"document"));this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);},Err(_)=>this.status="The saved document could not open.".into()}cx.notify();
                        })));
                    }
                }
                if studio && matches!(item.kind.as_str(),"document"|"slides") {
                    let format=if item.kind=="document"{"docx"}else{"pptx"};let label=if format=="docx"{"Export saved document as Word (.docx)"}else{"Export saved deck as PowerPoint (.pptx)"};
                    let id=item.id.clone();let revision=page.revision;let document_revision=item.document_revision.expect("studio revision");
                    tools=tools.child(div().child("Exports create a new file in this native profile; the saved path is shown when complete."));
                    tools=tools.child(Button::new("ordinary.work.office.export").label(label).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(move|this,_,_,cx|{
                        match this.actor.work_open(id.clone(),revision,Some(document_revision),None,None){Ok(ticket)=>{this.saved_export_intent=Some((id.clone(),revision,document_revision,format));this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);this.status="Checking the saved item for export…".into();},Err(_)=>this.status="The export was not admitted.".into()}cx.notify();
                    })));
                }
                if studio {
                    let actions: &[(&str, &str, &str)] = match item.kind.as_str() {
                        "video" => &[("ordinary.media.render.start", "mp4", "Export saved video as MP4")],
                        "motion" => &[("ordinary.media.render.start", "gif", "Export saved motion as GIF"),
                                      ("ordinary.motion.mp4.export", "mp4", "Export saved motion as MP4")],
                        "slides" => &[("ordinary.work.pdf.export", "scene-pdf", "Export saved slides as PDF")],
                        "image" | "design" => &[("ordinary.work.pdf.export", "scene-pdf", "Export saved artboards as PDF")],
                        "document" => &[("ordinary.work.pdf.export", "pdf", "Export saved document as PDF")],
                        _ => &[],
                    };
                    if item.kind == "document" {
                        tools = tools.child(div().child("PDF pagination is estimated. Review clipping and table continuation."));
                    }
                    for &(button_id, format, label) in actions {
                        let id = item.id.clone();
                        let library = page.revision;
                        let revision = item.document_revision.expect("studio revision");
                        tools = tools.child(Button::new(button_id).label(label)
                            .disabled(work_navigation_blocked || self.actor_stopped)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match this.actor.work_open(id.clone(), library, Some(revision), None, None) {
                                    Ok(ticket) => {
                                        this.saved_export_intent = Some((id.clone(), library, revision, format));
                                        this.work_open_scope = this.work_scope;
                                        this.work_open_ticket = Some(ticket);
                                        this.status = "Checking the saved item for export…".into();
                                    }
                                    Err(_) => this.status = "The saved item could not be opened for export.".into(),
                                }
                                cx.notify();
                            })));
                    }
                }
                if studio && item.kind=="video" {
                    tools=tools.child(div().child("Exports create new files in this native profile."));
                    for (format,button_id,label) in [("srt","ordinary.work.subtitle.srt","Export captions as SRT"),("vtt","ordinary.work.subtitle.vtt","Export captions as WebVTT")] {
                        let id=item.id.clone();let revision=page.revision;let document_revision=item.document_revision.expect("studio revision");
                        tools=tools.child(Button::new(button_id).label(label).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(move|this,_,_,cx|{
                            match this.actor.work_open(id.clone(),revision,Some(document_revision),None,None){Ok(ticket)=>{this.saved_export_intent=Some((id.clone(),revision,document_revision,format));this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);this.status="Checking saved captions for export…".into();},Err(_)=>this.status="The subtitle export was not admitted.".into()}cx.notify();
                        })));
                    }
                }
                if studio && matches!(item.kind.as_str(),"image"|"design") {
                    tools=tools.child(div().child("Image export supports PNG, JPEG and static WebP originals, simple shapes, line and bar charts, and installed-font Latin text. JPEG uses a white background. WebP preserves transparency. Use scene export for tables or bar labels that wrap."));
                    for (format,button_id,label) in [("png","ordinary.work.png.export","Export active artboard as PNG"),("jpeg","ordinary.work.jpeg.export","Export active artboard as JPEG"),("webp","ordinary.work.webp.export","Export active artboard as WebP")] {
                        let id=item.id.clone();let revision=page.revision;let document_revision=item.document_revision.expect("studio revision");
                        tools=tools.child(Button::new(button_id).label(label).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(move|this,_,_,cx|{
                            match this.actor.work_open(id.clone(),revision,Some(document_revision),None,None){Ok(ticket)=>{this.saved_export_intent=Some((id.clone(),revision,document_revision,format));this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);this.status="Checking the saved item for image export…".into();},Err(_)=>this.status="The image export was not admitted.".into()}cx.notify();
                        })));
                    }
                }
                if studio && matches!(item.kind.as_str(),"image"|"design") {
                    tools=tools.child(div().child("Original renderer: supports charts, tables and text layouts. Uses saved active artboard and requires the optional retained renderer. JPEG uses a white background."));
                    for (format,button_id,label) in [("scene-png","ordinary.work.scene.png.export","Export PNG via original renderer"),("scene-jpeg","ordinary.work.scene.jpeg.export","Export JPEG via original renderer"),("scene-webp","ordinary.work.scene.webp.export","Export WebP via original renderer")] {
                        let id=item.id.clone();let revision=page.revision;let document_revision=item.document_revision.expect("studio revision");
                        tools=tools.child(Button::new(button_id).label(label).disabled(work_navigation_blocked||self.actor_stopped).on_click(cx.listener(move|this,_,_,cx|{
                            match this.actor.work_open(id.clone(),revision,Some(document_revision),None,None){Ok(ticket)=>{this.saved_export_intent=Some((id.clone(),revision,document_revision,format));this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);this.status="Checking the saved item for original renderer export…".into();},Err(_)=>this.status="The original renderer export was not admitted.".into()}cx.notify();
                        })));
                    }
                }
                if studio && matches!(item.kind.as_str(),"slides"|"design"|"image"|"motion"|"video") {
                    let (kind,label)=match item.kind.as_str(){"slides"=>("slides","Edit saved slide deck"),"design"=>("design","Edit saved design"),"image"=>("image","Edit saved image project"),"motion"=>("motion","Edit saved motion project"),_ => ("video","Edit saved video timeline")};
                    let id=item.id.clone();let revision=page.revision;let document_revision=item.document_revision.expect("studio revision");
                    tools=tools.child(Button::new("ordinary.work.editor.edit.creative").label(label).disabled(work_navigation_blocked||self.actor_stopped||self.work_rename_unknown).on_click(cx.listener(move|this,_,_,cx|{
                        this.asset_open=false;this.reset_asset_scope();this.work_preview=None;
                        match this.actor.work_open(id.clone(),revision,Some(document_revision),None,None){Ok(ticket)=>{this.editor_open_intent=Some((id.clone(),revision,document_revision,true,kind));this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);},Err(_)=>this.status="The saved Work item could not open.".into()}cx.notify();
                    })));
                }
                if studio||legacy {
                    let document_revision=item.document_revision;
                    let id=item.id.clone();let revision=page.revision;
                    tools=tools.child(Button::new("ordinary.work.open").label(if item.kind=="slides" && studio {"Browse saved slides and notes"} else {"Open saved text preview"}).disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{this.work_preview=None;this.asset_open=false;this.reset_asset_scope();match this.actor.work_open(id.clone(),revision,document_revision,None,None){Ok(ticket)=>{this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket)},Err(_)=>this.status="Work preview request was not admitted.".into()}cx.notify();})));
                } else {tools=tools.child(div().child("This item has no supported saved document revision to preview."));}
                if studio {
                    tools=tools.child(Button::new("ordinary.work.assets.open").label("Browse saved assets").disabled(work_navigation_blocked).on_click(cx.listener(|this,_,_,cx|{this.work_preview=None;this.asset_open=true;this.reset_asset_scope();cx.notify();})));
                    if self.asset_open {
                        tools=tools.child(div().id("ordinary.work.assets.heading").role(Role::Heading).aria_label("Saved assets").child("Saved assets"))
                            .child(Input::new(&self.asset_input).aria_label("Search saved assets").disabled(work_navigation_blocked||self.actor_stopped))
                            .child(Button::new("ordinary.work.assets.back").label("Back to saved item").on_click(cx.listener(|this,_,_,cx|{this.asset_open=false;this.reset_asset_scope();cx.notify();})));
                        if let Some(assets)=&self.asset_page {
                            if assets.items.is_empty(){let message=if self.asset_query.is_empty(){"No saved assets in this item."}else{"No saved assets match this search."};tools=tools.child(div().id("ordinary.work.assets.empty").role(Role::Label).aria_value(message).child(message));}
                            for (index,asset) in assets.items.iter().enumerate(){let label=format!("{} · {} · {} bytes · {}",asset.name,asset.media_type,asset.bytes,asset.provenance);let mut row=div().id(SharedString::from(format!("ordinary.work.asset.{index}"))).role(Role::Group).aria_label(label.clone()).child(label);if let Some(preview_id)=asset.preview_id.clone(){let item_id=assets.item_id.clone();let revision=assets.library_revision;let document_revision=assets.document_revision;let label=format!("View saved image {}",asset.name);row=row.child(Button::new(SharedString::from(format!("ordinary.work.asset.view.{index}"))).label(label).disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{this.asset_image=None;match this.actor.asset_preview(item_id.clone(),revision,document_revision,preview_id.clone()){Ok(ticket)=>this.asset_image_ticket=Some((this.asset_scope,preview_id.clone(),ticket)),Err(_)=>this.status="Saved image preview was not admitted.".into()}cx.notify();})));}tools=tools.child(row);}
                            if let Some((preview_id,image))=self.asset_image.clone(){if let Some(asset)=assets.items.iter().find(|asset|asset.preview_id.as_ref()==Some(&preview_id)){let label=format!("Saved image preview: {}",asset.name);let mut container=div().id("ordinary.work.asset.preview").role(Role::Group).aria_label(label.clone()).child(label);if let Some(rendered)=image.use_render_image(window,cx){container=container.child(img(rendered).w(px(320.)).h(px(200.)));}else{container=container.child("Loading image…");}tools=tools.child(container);}}
                            if let Some(cursor)=assets.next_cursor.clone(){let item_id=assets.item_id.clone();let revision=assets.library_revision;let document_revision=assets.document_revision;let query=assets.query.clone();tools=tools.child(Button::new("ordinary.work.assets.more").label("More saved assets").disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{match this.actor.assets(item_id.clone(),revision,document_revision,query.clone(),Some(cursor.clone())){Ok(ticket)=>this.asset_ticket=Some((this.asset_scope,true,ticket)),Err(_)=>this.status="More saved assets were not admitted.".into()}cx.notify();})));}
                        }
                    }
                }
                if let (Some(document_revision),Some(preview))=(item.document_revision,self.work_preview.as_ref()) {
                    let owner=(item.id.clone(),page.revision,document_revision);
                    if item.document_version==Some(2) && preview.item_id==owner.0 && preview.library_revision==owner.1 && preview.document_revision==Some(owner.2) {
                        if self.work_rename_owner.is_none() {
                            if !preview.editable_paragraphs.is_empty(){tools=tools.child(div().child("Editable paragraphs"));}
                            for paragraph in preview.editable_paragraphs.iter().cloned(){let edit_owner=owner.clone();let excerpt:String=paragraph.text.chars().take(70).collect();let label=if excerpt.is_empty(){format!("Block {} - empty paragraph",paragraph.position)}else{format!("Block {} - {}",paragraph.position,excerpt)};let button_id=SharedString::from(format!("ordinary.work.paragraph.{}",paragraph.position));tools=tools.child(Button::new(button_id).label(label).disabled(blocked||self.actor_stopped||self.work_rename_unknown).on_click(cx.listener(move|this,_,window,cx|{
                                if this.work_rename_owner.is_none() && this.work_rename_text.is_empty() && this.work_rename_input.read(cx).value().is_empty() && this.work_rename_current(&edit_owner){this.work_rename_owner=Some(edit_owner.clone());this.work_edit_paragraph=Some((paragraph.block_id.clone(),paragraph.text.clone()));this.work_rename_input.update(cx,|input,cx|input.set_value(paragraph.text.clone(),window,cx));this.work_rename_text=paragraph.text.clone();}cx.notify();
                            })));}
                            for (key,label,cursor) in [("previous","Previous paragraphs",preview.previous_paragraph_cursor.clone()),("next","More paragraphs",preview.next_paragraph_cursor.clone())]{if let Some(cursor)=cursor{let (id,library,document)=(owner.0.clone(),owner.1,Some(owner.2));tools=tools.child(Button::new(SharedString::from(format!("ordinary.work.paragraph.{key}"))).label(label).disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{match this.actor.work_open(id.clone(),library,document,None,Some(cursor.clone())){Ok(ticket)=>{this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);},Err(_)=>this.status="Paragraph list was not admitted.".into()}cx.notify();})));}}
                            tools=tools.child(Button::new("ordinary.work.rename.begin").label("Rename saved item").disabled(blocked||self.actor_stopped||self.work_rename_unknown).on_click(cx.listener(move|this,_,_,cx|{
                                if this.work_rename_owner.is_none() && this.work_rename_text.is_empty() && this.work_rename_input.read(cx).value().is_empty() && this.work_rename_current(&owner){this.work_rename_owner=Some(owner.clone());}cx.notify();
                            })));
                        } else if self.work_rename_owner.as_ref()==Some(&owner) {
                            tools=tools.child(Input::new(&self.work_rename_input).aria_label(if self.work_edit_paragraph.is_some(){"Edit saved paragraph"}else{"New selected Work title"}).disabled(busy))
                                .child(Button::new("ordinary.work.rename.save").label(if self.work_edit_paragraph.is_some(){"Save paragraph"}else{"Save Work title"}).disabled(busy||self.stale||self.dirty()||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.work_rename_unknown||(self.work_edit_paragraph.is_none()&&self.work_rename_text.trim().is_empty())).on_click(cx.listener(|this,_,window,cx|{
                                    let composing=this.work_rename_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
                                    let actual=this.work_rename_input.read(cx).value().to_string();
                                    if composing || actual!=this.work_rename_text || (this.work_edit_paragraph.is_none()&&actual.trim().is_empty()) || this.work_rename_ticket.is_some() || this.pending.is_some() || this.work_ticket.is_some() || this.work_open_ticket.is_some() || this.asset_ticket.is_some() || this.template_ticket.is_some() || this.brand_ticket.is_some() || this.job_ticket.is_some() || this.recovery_request.is_some() || this.speech.busy() || this.stale || this.dirty() || this.instructions_dirty() || this.instructions_uncertain || this.memories.dirty() || this.memories.uncertain || this.closing || this.actor_stopped || this.work_rename_unknown {this.status="Finish editing and resolve pending changes before saving.".into();cx.notify();return;}
                                    if let Some(owner)=this.work_rename_owner.clone().filter(|owner|this.work_rename_current(owner)) {
                                        let request=if let Some((block,original))=this.work_edit_paragraph.clone(){this.actor.work_edit_paragraph(owner.0,owner.1,owner.2,block,original,actual.clone())}else{this.actor.work_rename(owner.0,owner.1,owner.2,actual.clone())};match request{Ok(ticket)=>this.work_rename_ticket=Some((actual,ticket)),Err(HostError::Rejected | HostError::Conflict | HostError::Stale)=>this.status="Work change was not admitted. Your text is retained.".into(),Err(_)=>{this.work_rename_unknown=true;this.status="Work change was not confirmed. Your text is retained; review the library before retrying in a new window.".into();}}
                                    } else {this.status="The opened Work item changed. Discard the edit and refresh.".into();}cx.notify();
                                })))
                                .child(Button::new("ordinary.work.rename.discard").label(if self.work_edit_paragraph.is_some(){"Discard paragraph edit"}else{"Discard Work title"}).disabled(busy).on_click(cx.listener(|this,_,window,cx|{this.discard_work_rename(window,cx);cx.notify();})));
                        }
                    }
                }
                if let Some(preview)=&self.work_preview {
                    tools=tools.child(div().id("ordinary.work.preview.notice").anchor_scroll(Some(self.work_page_start.clone()))
                        .role(Role::Status).aria_label(preview.notice.clone()).child(preview.notice.clone()));
                    if let (Some(index),Some(total))=(preview.slide_index,preview.slide_total) {
                        let label=format!("Slide {index} of {total}");
                        tools=tools.child(div().id("ordinary.work.slide.position").role(Role::Status).aria_label(label.clone()).child(label));
                        for (key,label,cursor) in [("previous","Previous slide",preview.previous_slide_cursor.clone()),("next","Next slide",preview.next_slide_cursor.clone()),("mode",if preview.slide_mode.as_deref()==Some("notes"){"Show slide content"}else{"Show speaker notes"},preview.toggle_slide_mode_cursor.clone())] {
                            let id=preview.item_id.clone();let library=preview.library_revision;let revision=preview.document_revision;
                            let enabled=cursor.is_some();tools=tools.child(Button::new(SharedString::from(format!("ordinary.work.slide.{key}"))).label(label).disabled(work_navigation_blocked||self.actor_stopped||!enabled).on_click(cx.listener(move|this,_,_,cx|{if let Some(cursor)=cursor.clone(){match this.actor.work_open(id.clone(),library,revision,Some(cursor),None){Ok(ticket)=>{this.work_open_scope=this.work_scope;this.work_open_ticket=Some(ticket);},Err(_)=>this.status="Slide navigation was not admitted.".into()}}cx.notify();})));
                        }
                    }
                    if let Some(index) = preview.page_index {
                        tools = tools.child(self.work_page_controls(preview, index, "top", work_navigation_blocked, cx));
                    }
                    if let Some(text) = &preview.text {
                        let visible = if text.is_empty() { "This saved document is empty." } else { text.as_str() };
                        for (index, part) in accessible_message_chunks(visible).into_iter().enumerate() {
                            let id = SharedString::from(format!("ordinary.work.preview.text.{index}"));
                            tools = tools.child(div().id(id).role(Role::Group).aria_label(part.clone()).child(part));
                        }
                    }
                    if let Some(index) = preview.page_index {
                        tools = tools.child(self.work_page_controls(preview, index, "bottom", work_navigation_blocked, cx));
                    }
                    tools=tools.child(Button::new("ordinary.work.back").label("Return to Work library").disabled(work_navigation_blocked).on_click(cx.listener(|this,_,_,cx|{this.work_preview=None;cx.notify();})));
                }
            }
            for item in &page.items {let id=item.id.clone();let label=format!("{} · {}",item.title,item.kind);tools=tools.child(Button::new(SharedString::from(format!("ordinary.work.item.{id}"))).label(label).disabled(work_navigation_blocked).on_click(cx.listener(move|this,_,_,cx|{this.work_selected=Some(id.clone());this.work_preview=None;this.asset_open=false;this.reset_asset_scope();cx.notify();})));}
            if page.items.len()>=500&&page.next_cursor.is_some(){tools=tools.child(div().child("Refine the search to see more results."));}
            if let Some(cursor)=page.next_cursor.clone(){let revision=page.revision;tools=tools.child(Button::new("ordinary.work.more").label("More Work items").disabled(work_navigation_blocked||page.items.len()>=500).on_click(cx.listener(move|this,_,_,cx|{if this.work_ticket.is_none(){match this.actor.work_page(this.work_query.clone(),Some((cursor.clone(),revision))){Ok(ticket)=>{this.work_ticket_scope=this.work_scope;this.work_ticket=Some(ticket)},Err(_)=>this.status="Work library request was not admitted.".into()}}cx.notify();})));}
        }
    }
    }
    if group==ToolGroup::Review {tools=self.preview_controls(tools,busy,cx);tools=self.captured_output_controls(tools,busy,cx);tools=self.detail_controls(tools,busy,cx);tools=self.saved_run_controls(tools,busy,cx);tools=self.validation_controls(tools,busy,cx);}
    if group==ToolGroup::Context {tools=self.saved_context_controls(tools,cx);tools=self.project_declaration_controls(tools,busy,cx);tools=self.draft_context_controls(tools,busy,cx);tools=self.recent_context_controls(tools,busy,cx);tools=self.handoff_controls(tools,busy,cx);tools=self.draft_transfer_controls(tools,busy,cx);tools=self.lesson_controls(tools,busy,cx);tools=self.lifecycle_controls(tools,busy,cx);tools=self.schedule_controls(tools,cx);}
    if group==ToolGroup::Appearance {tools=self.appearance_controls(tools,cx);}
    if group==ToolGroup::Workflows {tools=self.workflow_controls(tools,busy,cx);}
    if group==ToolGroup::Finance {tools=self.finance_controls(tools,cx);}
    if group==ToolGroup::Sites {tools=self.sites_controls(tools,cx);}
    if group==ToolGroup::Spaces {
        tools=self.parked_spaces_controls(tools,cx);
        tools=self.spaces_controls(tools,cx);
    }
    if group==ToolGroup::Project {tools=self.existing_project_controls(tools,busy,cx);
        tools=tools.child(div().id("ordinary.actions.heading").role(Role::Heading).aria_label("Project action definitions").child("Project action definitions"))
            .child(div().child("Read and save named command definitions for the selected project. Saving never runs a command."))
            .child(Button::new("ordinary.actions.read").label("Read project action definitions").disabled(blocked||!self.available(OrdinaryCodeMethod::CodeActionsRead)).on_click(cx.listener(|this,_,_,cx|{this.read_actions();cx.notify();})));
        if let Some((owner,selection,actions))=&self.actions_review {
            if !self.stale&&self.snapshot.as_ref().is_some_and(|s|s.selection==*selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id)) {
                tools=tools.child(div().child(format!("Reviewed definitions · revision {} · {}",actions.revision,actions.platform)));
                match &actions.actions {
                    OrdinaryCodeData::Inline(items) if items.is_empty()=>tools=tools.child(div().child("No named project actions are saved.")),
                    OrdinaryCodeData::Inline(items)=>for (index,action) in items.iter().enumerate(){
                        let label=format!("{} · {} · {}",action.name,action.cwd,if action.supported{"command available for this platform"}else{"no command for this platform"});
                        if let Some(OrdinaryCodeData::Inline(command))=&action.command {let action_id=action.id.clone();let revision=actions.revision.clone();let confirmed=self.validation.action_confirm.as_ref()==Some(&(action_id.clone(),revision.clone()));tools=tools.child(div().child(format!("Saved command in {} ({} seconds): {}",action.cwd,action.timeout_seconds,command))).child(Button::new(SharedString::from(format!("ordinary.actions.run.{index}"))).label(if confirmed{format!("Confirm direct Node execution · {}",action.name)}else{format!("Review direct Node execution · {}",action.name)}).disabled(blocked||self.actions_uncertain||!action.supported||!self.available(OrdinaryCodeMethod::CodeActionsRun)).on_click(cx.listener(move|this,_,_,cx|{this.request_named_action(action_id.clone(),revision.clone());cx.notify();})));}
                        let id=action.id.clone();let definition=serde_json::json!({"id":action.id,"name":action.name,"cwd":action.cwd,"commands":{"win32":action.commands.win32,"darwin":action.commands.darwin,"linux":action.commands.linux},"timeoutSeconds":action.timeout_seconds});let text=serde_json::to_string_pretty(&definition).unwrap_or_default();
                        tools=tools.child(Button::new(SharedString::from(format!("ordinary.actions.edit.{index}"))).label(format!("Edit definition · {label}")).disabled(blocked||self.actions_uncertain).on_click(cx.listener(move|this,_,window,cx|{if this.actions_review.as_ref().is_some_and(|(owner,selection,review)|matches!(&review.actions,OrdinaryCodeData::Inline(rows) if rows.iter().any(|row|row.id==id))&&this.snapshot.as_ref().is_some_and(|s|s.selection==*selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id))){this.syncing=true;this.action_input.update(cx,|input,cx|input.set_value(text.clone(),window,cx));this.syncing=false;this.action_text=text.clone();}cx.notify();})));
                    },
                    OrdinaryCodeData::Reference(_)=>tools=tools.child(div().id("ordinary.actions.definitions-limit").role(Role::Status).child("Definitions exceed the native editor limit and remain read-only.")),
                }
            }
        }
        tools=tools.child(Textarea::new(&self.action_input).aria_label("Named project action definition JSON").disabled(blocked||self.actions_review.is_none()||self.actions_uncertain))
            .child(Button::new("ordinary.actions.save").label("Save action definition only").disabled(blocked||self.actions_review.is_none()||self.actions_uncertain||self.action_text.trim().is_empty()||!self.available(OrdinaryCodeMethod::CodeActionsSave)).on_click(cx.listener(|this,_,window,cx|{this.save_action(window,cx);cx.notify();})));
        if self.actions_uncertain{tools=tools.child(div().id("ordinary.actions.definition-status").role(Role::Status).child("The last action-definition write was not confirmed. Keep this JSON and reload before trying again."));}
        tools=tools.child(div().id("ordinary.memories.heading").role(Role::Heading).aria_label("Workspace memories").child("Workspace memories"))
            .child(Textarea::new(&self.memories.input).aria_label("Workspace memories").disabled(busy||self.stale||self.memories.uncertain||self.memories.owner.is_none()))
            .child(Button::new("ordinary.memories.save").label("Save workspace memories").disabled(busy||self.stale||self.dirty()||self.instructions_dirty()||self.instructions_uncertain||self.memories.uncertain||!self.memories.dirty()||self.memories.owner.is_none()||!self.available(OrdinaryCodeMethod::CodeMemoriesSet)).on_click(cx.listener(|this,_,window,cx|{this.save_memories(window,cx);cx.notify();})));
        if self.memories.owner.is_none(){tools=tools.child(div().id("ordinary.memories.unavailable").role(Role::Status).aria_label("Workspace memories are unavailable for editing. The stored value is retained.").child("Workspace memories are unavailable for editing. The stored value is retained."));}
        if self.memories.dirty()||self.memories.uncertain{tools=tools.child(Button::new("ordinary.memories.copy").label("Copy workspace memories").on_click(cx.listener(|this,_,_,cx|{cx.write_to_clipboard(ClipboardItem::new_string(this.memories.text.clone()));this.status="Workspace memories copied.".into();cx.notify();}))).child(Button::new("ordinary.memories.discard").label("Discard memories edit and reload").disabled(busy||self.dirty()||self.actor_stopped).on_click(cx.listener(|this,_,window,cx|{this.discard_memories_and_reload(window,cx);cx.notify();})));}

    tools=tools.child(Button::new("ordinary.tutorial.review").label("Review a copied Tea Store tutorial").on_activate(create_blocked||!self.available(OrdinaryCodeMethod::CodeProjectCreate),cx.listener(|this,_,_,cx|{if let Some(snapshot)=this.snapshot.as_ref(){this.tutorial_review=Some((serde_json::to_value(&snapshot.active).unwrap_or(serde_json::Value::Null),snapshot.selection.clone(),this.event_epoch));}cx.notify();})));
    tools=tools      .child(Input::new(&self.project_input).aria_label("Project name").disabled(busy||self.stale))
      .child(Button::new("ordinary.project.create").label("Create project").on_activate(create_blocked||!self.available(OrdinaryCodeMethod::CodeProjectCreate)||self.project_name.trim().is_empty(),cx.listener(|this,_,window,cx|{this.create_project(window,cx);cx.notify();})))
      .child(Input::new(&self.chat_input).aria_label("New chat request").disabled(busy||self.stale||self.active().is_none()))
      .child(Button::new("ordinary.task.create").label("Create chat").on_activate(create_blocked||!self.available(OrdinaryCodeMethod::CodeTaskCreate)||self.active().is_none()||self.chat_request.trim().is_empty(),cx.listener(|this,_,window,cx|{this.create_chat(false,window,cx);cx.notify();})))
      .child(Button::new("ordinary.task.create.offline-muse").label("Create disconnected Muse chat").on_activate(create_blocked||!self.available(OrdinaryCodeMethod::CodeTaskCreate)||self.active().is_none()||self.chat_request.trim().is_empty(),cx.listener(|this,_,window,cx|{this.create_chat(true,window,cx);cx.notify();})))
      .child(Button::new("ordinary.forms.clear").label("Clear project and chat text").disabled(busy||(self.project_name.is_empty()&&self.chat_request.is_empty()&&self.rename_title.is_empty())).on_click(cx.listener(|this,_,window,cx|{this.clear_forms(window,cx);cx.notify();})));
    if self.creation_uncertain {
        tools=tools.child(div().child("Creation may have completed. Check the project and chat lists before deciding whether to try again."))
          .child(Button::new("ordinary.creation.reload").label("Reload project and chat lists").disabled(busy||self.actor_stopped||self.close_started||self.dirty()).on_click(cx.listener(|this,_,_,cx|{this.creation_reviewed=false;this.refresh();cx.notify();})))
          .child(Button::new("ordinary.creation.allow_retry").label("I checked the lists; allow another try").disabled(busy||self.actor_stopped||self.close_started||!self.creation_reviewed||self.stale).on_click(cx.listener(|this,_,_,cx|{this.creation_uncertain=false;this.creation_reviewed=false;this.status="Another attempt may create a duplicate if the earlier one completed.".into();cx.notify();})))
          .child(Button::new("ordinary.creation.copy_forms").label("Copy project and chat text").on_click(cx.listener(|this,_,_,cx|{cx.write_to_clipboard(ClipboardItem::new_string(format!("Project: {}\nChat: {}",this.project_name,this.chat_request)));this.status="Project and chat text copied.".into();cx.notify();})));
        if self.actor_stopped||self.close_started {tools=tools.child(div().child("The source is unavailable. Your text remains here and can be copied; the earlier outcome is unknown."));}
    }
    if let Some(owner)=self.active(){
        if let Some(project)=self.projects.iter().find(|p|p.id==owner.project_id){let title=format!("Selected project: {}",project.name);tools=tools.child(div().id("ordinary.project.current").role(Role::Label).aria_value(title.clone()).child(title));}
        tools=tools.child(Button::new("ordinary.worktrees.read").label("Review managed worktrees").disabled(blocked||!self.available(OrdinaryCodeMethod::CodeWorktreesRead)).on_click(cx.listener(|this,_,_,cx|{if let (Some(owner),Some(snapshot))=(this.active(),this.snapshot.as_ref()){let selection=snapshot.selection.clone();this.worktrees=None;this.send(Pending::Worktrees(owner.clone(),selection),OrdinaryCodeOperation::CodeWorktreesRead(OrdinaryCodeWorktreesReadParams{project_id:owner.project_id}));}cx.notify();})));
        if let Some((review_owner,selection,items))=&self.worktrees {
            if !self.stale&&review_owner.project_id==owner.project_id&&review_owner.task_id==owner.task_id&&self.snapshot.as_ref().is_some_and(|s|s.selection==*selection){
                for row in items {let id=row.id.clone();let name=format!("Open worktree {} · {}",row.branch,row.status);let allowed=row.available==Some(true)&&row.status=="ready";
                    if row.status=="archived"&&row.available==Some(true)&&row.locked!=Some(true) {if let Some(commit)=row.archive_commit.as_ref(){let candidate=worktree_restore::RestoreReview{project_id:owner.project_id.clone(),task_id:owner.task_id.clone(),selection:selection.clone(),worktree_id:id.clone(),archive_commit:commit.clone()};let reviewed=self.worktree_restore.is_reviewed(&candidate);let chosen=candidate.clone();
                        tools=tools.child(Button::new(SharedString::from(format!("ordinary.worktree.restore.review.{id}"))).label(format!("Review restore {}",row.branch)).disabled(blocked||self.worktree_restore.unknown()||!self.available(OrdinaryCodeMethod::CodeWorktreeRestore)).on_click(cx.listener(move|this,_,_,cx|{this.worktree_restore.review(chosen.clone());cx.notify();})));
                        if reviewed {let chosen=candidate.clone();tools=tools.child(Button::new(SharedString::from(format!("ordinary.worktree.restore.confirm.{id}"))).label(format!("Confirm restore {}",row.branch)).disabled(blocked||self.worktree_restore.unknown()).on_click(cx.listener(move|this,_,_,cx|{if this.stale||this.dirty()||this.instructions_dirty()||this.memories.dirty()||this.memories.uncertain||this.instructions_uncertain||this.pending.is_some(){return;}if !this.snapshot.as_ref().is_some_and(|s|s.selection==chosen.selection&&s.active.as_ref().is_some_and(|a|a.project_id==chosen.project_id&&a.task_id==chosen.task_id)){this.worktree_restore.invalidate();return;}if this.worktree_restore.begin(&chosen){this.send(Pending::WorktreeRestore,OrdinaryCodeOperation::CodeWorktreeRestore(OrdinaryCodeWorktreeRestoreParams{target:OrdinaryCodeWorktreeRestoreParamsTarget{project_id:chosen.project_id.clone(),task_id:chosen.task_id.clone()},expected:OrdinaryCodeWorktreeRestoreParamsExpected{selection:chosen.selection.clone()},project_id:chosen.project_id.clone(),id:chosen.worktree_id.clone()}));}cx.notify();})));}
                    }}

                    tools=tools.child(Button::new(SharedString::from(format!("ordinary.worktree.open.{id}"))).label(name).disabled(blocked||self.worktree_unknown||!allowed||!self.available(OrdinaryCodeMethod::CodeWorktreeOpen)).on_click(cx.listener(move|this,_,window,cx|{let composing=this.instructions_input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());let actual=this.instructions_input.read(cx).value().to_string();if composing||actual!=this.instructions_saved||this.instructions_dirty()||this.instructions_uncertain||this.memories.dirty()||this.memories.uncertain||this.dirty()||this.stale||this.worktree_unknown{return;}if let (Some(owner),Some(snapshot))=(this.active(),this.snapshot.as_ref()){let target=OrdinaryCodeWorktreeOpenParamsTarget{project_id:owner.project_id.clone(),task_id:owner.task_id};let expected=OrdinaryCodeWorktreeOpenParamsExpected{selection:snapshot.selection.clone()};this.send(Pending::WorktreeOpen,OrdinaryCodeOperation::CodeWorktreeOpen(OrdinaryCodeWorktreeOpenParams{target,expected,project_id:owner.project_id,id:id.clone()}));}cx.notify();})));
                }
            }
        }
        tools=self.managed_git_controls(tools,blocked,cx);
        tools=tools.child(Textarea::new(&self.instructions_input).aria_label("Project instructions").disabled(busy||self.stale||self.instructions_uncertain||self.instructions_owner.is_none()))
            .child(Button::new("ordinary.project.instructions.save").label("Save project instructions").disabled(busy||self.stale||self.dirty()||!self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.instructions_owner.is_none()||!self.available(OrdinaryCodeMethod::CodeInstructionsSet)).on_click(cx.listener(|this,_,window,cx|{this.save_instructions(window,cx);cx.notify();})));
        if self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain {tools=tools.child(Button::new("ordinary.project.instructions.copy").label("Copy project instructions").on_click(cx.listener(|this,_,_,cx|{cx.write_to_clipboard(ClipboardItem::new_string(this.instructions_text.clone()));this.status="Project instructions copied.".into();cx.notify();}))).child(Button::new("ordinary.project.instructions.discard").label("Discard instructions edit and reload").disabled(busy||self.dirty()||self.actor_stopped).on_click(cx.listener(|this,_,window,cx|{this.discard_instructions_and_reload(window,cx);cx.notify();})));}
    }
    if let Some(task)=self.selected_task(){
        let label=format!("Selected chat: {}",task.title);let pinned=task.pinned;let archived=task.archived;
        tools=tools.child(div().id("ordinary.task.current").role(Role::Label).aria_value(label.clone()).child(label));
        if archived==Some(false){
            tools=tools.child(Input::new(&self.rename_input).aria_label("New chat title").disabled(busy||self.stale||self.metadata_uncertain))
              .child(Button::new("ordinary.task.rename").label("Rename selected chat").disabled(blocked||self.metadata_uncertain||self.rename_title.is_empty()||!self.available(OrdinaryCodeMethod::CodeTaskRename)).on_click(cx.listener(|this,_,window,cx|{this.chat_metadata(true,window,cx);cx.notify();})))
              .child(Button::new("ordinary.task.pin").label(if pinned==Some(true){"Unpin selected chat"}else{"Pin selected chat"}).disabled(blocked||self.metadata_uncertain||pinned.is_none()||!self.available(OrdinaryCodeMethod::CodeTaskFlags)).on_click(cx.listener(|this,_,window,cx|{this.chat_metadata(false,window,cx);cx.notify();})))
              .child(Button::new("ordinary.task.archive").label("Archive selected chat…").disabled(blocked||self.metadata_uncertain||!self.available(OrdinaryCodeMethod::CodeTaskFlags)).on_click(cx.listener(|this,_,_,cx|{if let Some(snapshot)=this.snapshot.as_ref(){if let Some(owner)=snapshot.active.clone(){this.archive_confirm=Some((owner,snapshot.selection.clone()));}}cx.notify();})));
            if self.archive_confirm.as_ref().is_some_and(|(owner,selection)|self.snapshot.as_ref().is_some_and(|s|s.selection==*selection&&s.active.as_ref().is_some_and(|a|a.project_id==owner.project_id&&a.task_id==owner.task_id))){
                tools=tools.child(div().child("Archived chats are permanently deleted after 30 days. Restore before then."))
                  .child(Button::new("ordinary.task.archive.confirm").label("Confirm archive").disabled(blocked||self.metadata_uncertain).on_click(cx.listener(|this,_,window,cx|{this.chat_archive(true,window,cx);cx.notify();})))
                  .child(Button::new("ordinary.task.archive.cancel").label("Cancel archive").on_click(cx.listener(|this,_,_,cx|{this.archive_confirm=None;cx.notify();})));
            }
        }else if archived==Some(true){
            tools=tools.child(div().child("Restore this chat before the 30-day archive period ends."))
              .child(Button::new("ordinary.task.restore").label("Restore selected chat").disabled(blocked||self.metadata_uncertain||!self.available(OrdinaryCodeMethod::CodeTaskFlags)).on_click(cx.listener(|this,_,window,cx|{this.chat_archive(false,window,cx);cx.notify();})));
        }
    }
    if self.metadata_uncertain {tools=tools.child(Button::new("ordinary.task.review").label("Reload chat details").disabled(busy||self.dirty()||self.actor_stopped).on_click(cx.listener(|this,_,window,cx|{let composing=this.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());if !composing&&this.input.read(cx).value().as_ref()==this.saved.as_str(){this.metadata_reviewing=true;this.refresh();}cx.notify();})));}
    }
    if group==ToolGroup::Speech {
    tools=self.speech_controls(tools,cx);
    tools=tools.child(Button::new("ordinary.recovery.review").label("Review recovered speech").disabled(busy||self.stale||self.actor_stopped||self.active().is_none()).on_click(cx.listener(|this,_,_,cx|{this.review_recovery();cx.notify();})));
    if let Some(message)=&self.recovery_message {tools=tools.child(div().id("ordinary.recovery.status").role(Role::Status).aria_label(message.clone()).child(message.clone()));}
    if self.retirement_candidate.is_some(){tools=tools.child(Button::new("ordinary.recovery.retire").label("Remove confirmed words from recovery").disabled(busy||self.stale||self.speech.busy()||self.retirement_ticket.is_some()||self.retirement_unknown).on_click(cx.listener(|this,_,window,cx|{this.retire_recovery(window,cx);cx.notify();})));}
    if let Some(text)=&self.recovery_text {
        tools=tools.child(div().child(text.clone())).child(Button::new("ordinary.recovery.insert").label("Insert recovered speech into draft").disabled(busy||self.stale||self.actor_stopped||!self.editable||self.draft_revision.is_none()||self.recovery_read.is_none()||self.recovery_insertion.is_some()||self.retained_draft.is_some()).on_click(cx.listener(|this,_,window,cx|{this.insert_recovery(window,cx);cx.notify();}))).child(Button::new("ordinary.recovery.copy").label("Copy recovered speech").disabled(busy||self.stale||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{if let Some(text)=&this.recovery_text{cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));this.recovery_message=Some("Recovered speech copied; it remains available for review.".into());}cx.notify();})));
    }
    }
    if reading_import {
        tools=tools.child(self.imported_panel(cx));
    } else if group==ToolGroup::Search {
    tools=self.conversation_import_controls(tools,cx);
    if self.find_query.encode_utf16().count()>200 {
        tools=tools.child(div().id("ordinary.search.length").role(Role::Label).aria_value("Shorten the query to search across chats.").child("Shorten the query to search across chats."));
    }
    tools=tools.child(Button::new("ordinary.chats.archived").label(if self.search_archived{"Exclude archived chats"}else{"Include archived chats"}).on_activate(busy||self.stale||!self.available(OrdinaryCodeMethod::CodeChatsSearch), cx.listener(|this,_,_,cx|{
        this.search_archived=!this.search_archived;
        this.search_all_chats=true;
        this.search_rows.clear();this.imported_history.invalidate();
        this.search_cursor=None;
        this.find_serial=this.find_serial.saturating_add(1);
        this.search_chats(false);
        cx.notify();
    })));
    tools=tools.child(Input::new(&self.find_input).aria_label(if self.search_all_chats {"Search chats"} else {"Find in this chat"}))
        .child(Button::new("ordinary.find.next").label("Find next").on_activate(busy||self.stale||self.find_query.is_empty()||!self.available(OrdinaryCodeMethod::CodeHistoryFind), cx.listener(|this,_,_,cx|{this.find_history(false);cx.notify();})))
        .child(Button::new("ordinary.chats.search").label(if self.find_query.is_empty(){"Browse chats"}else{"Search chats"}).on_activate(busy||self.stale||self.find_query.encode_utf16().count()>200||!self.available(OrdinaryCodeMethod::CodeChatsSearch), cx.listener(|this,_,_,cx|{this.search_chats(false);cx.notify();})))
        .child(Button::new("ordinary.find.previous").label("Find previous").on_activate(busy||self.stale||self.find_query.is_empty()||!self.available(OrdinaryCodeMethod::CodeHistoryFind), cx.listener(|this,_,_,cx|{this.find_history(true);cx.notify();})));
    if let Some(found)=&self.find_result {
        let detail=if let Some(hit)=&found.hit {match &hit.excerpt {OrdinaryCodeData::Inline(text)=>format!("{}: {}",hit.role,text),_=>"Match excerpt unavailable.".into()}} else {"No matching message.".into()};
        let coverage=format!("{}{}",found.coverage,if found.wrapped{" · wrapped"}else{""});
        tools=tools.child(div().id("ordinary.find.coverage").role(Role::Group).aria_label(coverage.clone()).child(coverage)).child(div().id("ordinary.find.result").role(Role::Group).aria_label(detail.clone()).child(detail));
        if found.hit.is_some() {
            tools=tools.child(Button::new("ordinary.find.context").label("Open match and nearby messages").accessibility_label("Open the saved match and nearby messages").on_activate(busy||self.stale||self.actor_stopped, cx.listener(|this,_,_,cx|{this.open_history_context();cx.notify();})));
            tools=tools.child(Button::new("ordinary.find.reveal").label("Show match in chat history").accessibility_label("Show this saved match with its surrounding chat messages").on_activate(busy||self.stale||self.actor_stopped||self.history_reveal.is_some(), cx.listener(|this,_,_,cx|{this.reveal_history_match();cx.notify();})));
        }
    }
    if let Some((matched,rows))=&self.history_context {
        tools=tools.child(div().id("ordinary.find.context.heading").role(Role::Heading).aria_label("Saved match and nearby messages").child("Saved match and nearby messages"));
        for (position, row) in rows.iter().enumerate() {
            let body=row.body_ref.clone();let loaded=self.bodies.get(&body);
            let state=if self.body_truncated.contains(&body)||row.capture_truncated {"captured text truncated"} else if self.body_complete.contains(&body) {"complete message"} else if loaded.is_some() {"partial loaded text"} else {"message preview"};
            let label=format!("{}{} · {}: {}",if &row.id==matched {"Search match · "} else {""},row.role,state,loaded.map_or(row.text_preview.as_str(),String::as_str));
            for (index,part) in accessible_message_chunks(&label).into_iter().enumerate() {
                tools=tools.child(div().id(SharedString::from(format!("ordinary.find.context.message.{}.{index}",row.id))).role(Role::Group).aria_label(part.clone()).child(part));
            }
            if !row.attachments.is_empty() {
                tools = tools.children(attachment_rows(row, "context", &format!("context message {}", position + 1)));
            }
            if self.text_ref.as_ref()==Some(&body) {if let Some(cursor)=self.text_cursor.clone(){let next_body=body.clone();tools=tools.child(Button::new("ordinary.find.context.more").label("More context message text").on_activate(busy||self.stale||self.actor_stopped, cx.listener(move|this,_,_,cx|{this.text(next_body.clone(),Some(cursor.clone()));cx.notify();})));}}
            let read_label = format!("Read full context message {} of {}, {}{}", position + 1, rows.len(), row.role, if &row.id == matched { ", search match" } else { "" });
            tools=tools.child(Button::new(SharedString::from(format!("ordinary.find.context.read.{}",row.id))).label("Read full context message").accessibility_label(read_label).on_activate(busy||self.stale||self.actor_stopped, cx.listener(move|this,_,_,cx|{this.bodies.remove(&body);this.body_revisions.remove(&body);this.body_complete.remove(&body);this.body_truncated.remove(&body);this.text_ref=None;this.text_cursor=None;this.text(body.clone(),None);cx.notify();})));
        }
        tools=tools.child(Button::new("ordinary.find.context.close").label("Close saved match context").on_activate(false, cx.listener(|this,_,_,cx|{this.history_context=None;cx.notify();})));
    }
    for row in &self.search_rows {
        let snippet=match &row.snippet{Some(OrdinaryCodeData::Inline(text))=>text.chars().take(300).collect::<String>(),_=>String::new()};
        let title=format!("{}{}",row.title,if row.imported.is_some(){" · imported (read only)"}else if row.archived==Some(true){" · archived"}else{""});
        let selectable=row.imported.is_none()&&(row.archived!=Some(true)||self.search_archived)&&row.project_id.is_some();
        let id=row.id.clone();let project_id=row.project_id.clone().unwrap_or_default();
        let mut result=div().id(SharedString::from(format!("ordinary.search.result.{id}"))).role(Role::Group).aria_label(title.clone()).flex().flex_col().gap_1()
            .child(div().id(SharedString::from(format!("ordinary.search.label.{id}"))).role(Role::Label).aria_value(title.clone()).child(title));
        let snippet_id=SharedString::from(format!("ordinary.search.snippet.{id}"));
        if row.imported.is_some(){
            result=result.child(Button::new(SharedString::from(format!("ordinary.search.read.{id}"))).label("Read saved conversation").on_activate(busy||self.stale||self.actor_stopped||self.imported_history.ticket.is_some()||!self.imported_history.grants.contains_key(&id), cx.listener(move|this,_,_,cx|{this.read_imported(id.clone(),None);cx.notify();})));
        }else{
            result=result.child(Button::new(SharedString::from(format!("ordinary.search.open.{id}"))).label("Open chat").on_activate(busy||self.stale||self.dirty()||self.instructions_dirty()||self.instructions_uncertain||self.memories.dirty()||self.memories.uncertain||self.retained_draft.is_some()||self.recovery_insertion.is_some()||!self.available(OrdinaryCodeMethod::CodeTaskSelect)||!selectable, cx.listener(move|this,_,window,cx|{this.open_search_chat(id.clone(),project_id.clone(),window,cx);cx.notify();})));
        }
        if !snippet.is_empty(){result=result.child(div().id(snippet_id).role(Role::Label).aria_value(snippet.clone()).child(snippet));}
        tools=tools.child(result);
    }
    if self.search_cursor.is_some(){tools=tools.child(Button::new("ordinary.chats.more").label("More search results").on_activate(busy||self.stale, cx.listener(|this,_,_,cx|{this.search_chats(true);cx.notify();})));}
    }
    if group==ToolGroup::Prompts {
    if let Some((_,_,shelf))=self.attachment_shelf() {
        tools=tools.child(Button::new("ordinary.prompts.park").label("Save draft for later").disabled(busy||self.stale||self.dirty()||!self.editable||!shelf.draft.as_ref().is_some_and(prompt_editable)||!self.available(OrdinaryCodeMethod::CodePromptsPark)).on_click(cx.listener(|this,_,window,cx|{this.prompt_action("park",None,window,cx);cx.notify();})));
        if let OrdinaryCodeData::Inline(rows)=&shelf.entries {
        let count=format!("{} of 20 saved prompts",rows.len());
        tools=tools.child(div().id("ordinary.prompt.count").role(Role::Status).aria_label(count.clone()).child(count));
        for (index,entry) in rows.iter().enumerate() {
            let id=entry.id.clone();let remove_id=id.clone();
            let draft=&entry.draft;
            let text=match &draft.text {
                OrdinaryCodeData::Inline(text) if text.is_empty()=>"Attachment prompt",
                OrdinaryCodeData::Inline(text)=>text.as_str(),
                OrdinaryCodeData::Reference(_)=>"Saved text exceeds the inline preview limit.",
            };
            let mode=match draft.mode.as_str(){"plan"=>"Plan","chat"=>"Chat",_=>"Unrecognized mode"};
            let annotations=draft.annotations.as_ref().map(draft_attachment_count).unwrap_or_else(||"0".into());
            let detail=format!("Saved prompt {} · {mode} · {} files · {} images · {annotations} browser annotations",index+1,draft_attachment_count(&draft.files),draft_attachment_count(&draft.images));
            tools=tools.child(div().id(SharedString::from(format!("ordinary.prompt.detail.{id}"))).role(Role::Label).aria_value(detail.clone()).child(detail))
                .child(div().id(SharedString::from(format!("ordinary.prompt.preview.{id}"))).max_h(px(160.)).overflow_y_scroll()
                    .child(div().id(SharedString::from(format!("ordinary.prompt.label.{id}"))).role(Role::Label).aria_value(text.to_owned()).child(text.to_owned())))
                .child(Button::new(SharedString::from(format!("ordinary.prompt.restore.{id}"))).label("Restore saved prompt").disabled(busy||self.stale||self.dirty()||!self.editable||shelf.draft.as_ref().is_some_and(|draft|!prompt_editable(draft))||!prompt_editable(&entry.draft)||!self.available(OrdinaryCodeMethod::CodePromptsRestore)).on_click(cx.listener(move|this,_,window,cx|{this.prompt_action("restore",Some(id.clone()),window,cx);cx.notify();})))
                .child(Button::new(SharedString::from(format!("ordinary.prompt.remove.{remove_id}"))).label("Remove saved prompt").disabled(busy||self.stale||self.dirty()||!self.editable||!self.available(OrdinaryCodeMethod::CodePromptsRemove)).on_click(cx.listener(move|this,_,window,cx|{this.prompt_action("remove",Some(remove_id.clone()),window,cx);cx.notify();})));
        }}
    }
    if let Some((_,text))=self.retained_draft.as_ref(){
        tools=tools.child(div().child("Retained unsaved draft:")).child(div().child(text.clone()))
          .child(Button::new("ordinary.draft.copy_retained").label("Copy retained draft").on_click(cx.listener(|this,_,_,cx|{if let Some((_,text))=&this.retained_draft{cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));this.status="Retained draft copied.".into();}cx.notify();})))
          .child(Button::new("ordinary.draft.restore").label("Restore retained draft").disabled(busy||self.stale||self.actor_stopped||self.close_started||!self.editable||self.draft_revision.is_none()||self.dirty()).on_click(cx.listener(|this,_,window,cx|{this.restore_retained(window,cx);cx.notify();})))
          .child(Button::new("ordinary.draft.discard_retained").label("Discard retained draft").disabled(busy).on_click(cx.listener(|this,_,_,cx|{this.retained_draft=None;this.status="Retained draft discarded.".into();cx.notify();})));
    }
    }
      content=content.child(tools);
      if expanded {
          return layout.child(content).into_any_element();
      }
    }
    if let Some(task)=self.selected_task(){let label=format!("Selected chat: {}",task.title);content=content.child(div().id("ordinary.chat.heading").role(Role::Label).aria_value(label.clone()).child(label));}
    let mut history_header = div().child(div().id("ordinary.history.heading")
        .role(Role::Heading).aria_label("Chat history").child("Chat history"));
    if let Some(cursor) = self.history_cursor.clone() {
        history_header = history_header.child(Button::new("ordinary.history.more").label("Load earlier messages")
            .on_activate(busy, cx.listener(move |this, _, _, cx| {
                this.history(Some(cursor.clone()));
                cx.notify();
            })));
    }
    let mut history = div().id("ordinary.content.scroll").flex_1().min_h_0().flex().flex_col().gap_2()
        .overflow_y_scroll().track_scroll(&self.history_scroll).role(Role::List)
        .aria_label("Chat history, loaded messages").child(history_header);
    for (index,message) in self.history.iter().enumerate(){
        let id=message.body_ref.clone();let role=accessible_message_role(&message.role);let number=self.history_total.saturating_sub(self.history.len() as u64) + index as u64 + 1;
        let loaded=self.bodies.get(&id);let complete=self.body_complete.contains(&id);let text=loaded.map_or(message.text_preview.as_str(),String::as_str);
        let state=if complete{"complete message"}else if self.body_truncated.contains(&id)||message.capture_truncated{"captured text truncated"}else if loaded.is_some(){"partial loaded text"}else if message.preview_incomplete{"preview"}else{"message preview"};
        let is_match=self.find_result.as_ref().and_then(|result|result.hit.as_ref()).is_some_and(|hit|hit.message_id==message.id);
        let mut item=div().id(SharedString::from(format!("ordinary.history.item.{}",message.id))).role(Role::ListItem).aria_label(format!("{}Loaded message {number}, {role}, {state}",if is_match{"Search match. "}else{""}));
        if is_match { item=item.child(div().id("ordinary.history.search-match").role(Role::Label).aria_value("Search match").child("Search match")); }
        if let Some(button) = self.format_button(message,number,cx) { item=item.child(button); }
        if let Some(formatted) = self.formatted_content(message,text,number) { item=item.child(formatted); }
        else {
            let chunks=accessible_message_chunks(text);let total=chunks.len();
            for (part, chunk) in chunks.into_iter().enumerate() {
                let accessible = format!("Loaded message {number}, {role}, {state}, part {} of {total}: {chunk}", part + 1);
                let visual = if part == 0 { format!("{}: {chunk}", message.role) } else { chunk };
                let element_id = SharedString::from(format!("ordinary.message.text.{}.{part}", message.id));
                item = item.child(div().id(element_id).role(Role::Group).aria_label(accessible).child(visual));
            }
        }
        if !message.attachments.is_empty() {
            item = item.children(attachment_rows(message, "history", &format!("message {number}")));
        }
        let read_id=id.clone();item=item.child(Button::new(SharedString::from(format!("ordinary.message.{}",message.id))).label("Read full message").accessibility_label(format!("Read full message for loaded message {number}, {role}")).on_activate(busy, cx.listener(move|this,_,_,cx|{this.bodies.remove(&read_id);this.body_revisions.remove(&read_id);this.body_complete.remove(&read_id);this.body_truncated.remove(&read_id);this.text_ref=None;this.text_cursor=None;this.text(read_id.clone(),None);cx.notify();})));
        if self.text_ref.as_ref()==Some(&id){if let Some(cursor)=self.text_cursor.clone(){let more_id=id.clone();item=item.child(Button::new("ordinary.text.more").label("More message text").accessibility_label(format!("Load more text for loaded message {number}, {role}")).on_activate(busy, cx.listener(move|this,_,_,cx|{this.text(more_id.clone(),Some(cursor.clone()));cx.notify();})));}}
        if complete{let copy_id=id.clone();item=item.child(Button::new(SharedString::from(format!("ordinary.message.copy.{}",message.id))).label("Copy message").accessibility_label(format!("Copy complete loaded message {number}, {role}")).on_activate(busy||self.stale||self.actor_stopped, cx.listener(move|this,_,_,cx|{if !this.stale&&!this.actor_stopped&&this.body_complete.contains(&copy_id){if let Some(text)=this.bodies.get(&copy_id){cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));this.status="Complete message copied.".into();}}cx.notify();})));}
        history=history.child(item);
    }

    if self.snapshot.is_some() && self.active().is_none() && self.draft.is_empty()
        && !self.dirty() && !self.stale && !self.actor_stopped && self.retained_draft.is_none()
    {
        let hint = "Select a chat to write a draft.";
        let empty = div().id("ordinary.composer.empty").role(Role::Label)
            .aria_value(hint).child(hint);
        return layout.child(content.child(self.conversation_column(history, empty))).into_any_element();
    }
    let summary=draft_attachment_summary(self.reviewed_shelf.as_ref(),self.snapshot.as_ref().and_then(|snapshot|snapshot.active.as_ref()),self.snapshot.as_ref().map(|snapshot|snapshot.selection.as_str()),self.draft_revision,self.stale||self.actor_stopped);
    let mut composer=div().id("ordinary.composer").flex_shrink_0().flex().flex_col().gap_2()
        .child(div().id("ordinary.draft.attachments").role(Role::Status).aria_label(summary.clone()).child(summary));
    composer=composer.child(self.draft_file_picker(busy_elsewhere,cx))
        .child(self.draft_image_picker_controls(busy,cx));
    let loaded=self.attachment_shelf();
    let attachment_review_open=loaded.zip(self.attachment_review.as_ref()).is_some_and(|(loaded,review)|draft_attachments::matches(review,loaded));
    composer=composer.child(Button::new("ordinary.draft.attachments.review").label(if attachment_review_open{"Hide draft attachments"}else{"Review saved draft attachments"}).disabled(busy||loaded.is_none()).on_click(cx.listener(|this,_,_,cx|{this.toggle_attachment_review();cx.notify();})));
    if let Some((owner, selection, shelf)) = loaded.filter(|_| attachment_review_open) {
        let mut review=div().id("ordinary.draft.attachments.list").role(Role::Group).aria_label("Saved draft attachments").max_h(px(if self.draft_image.is_some(){(f32::from(window.viewport_size().height)*0.5).min(480.)}else{192.})).overflow_y_scroll().flex().flex_col().gap_1();
        let draft=shelf.draft.as_ref();
        let detail=self.attachment_detail.as_ref().filter(|detail|loaded.is_some_and(|loaded|draft_attachments::matches(&detail.binding,loaded)));
        if let Some(detail) = detail {
            for (index, label) in draft_attachments::detail_rows(draft, detail.detail).into_iter().enumerate() {
                review=review.child(div().id(SharedString::from(format!("ordinary.draft.attachment.{index}"))).role(Role::Label).aria_value(label.clone()).child(label));
            }
        } else {
            for (index, row) in draft_attachments::rows(draft).into_iter().enumerate() {
                let summary = div().id(SharedString::from(format!("ordinary.draft.attachment.{index}")))
                    .role(Role::Label).aria_value(row.label.clone()).child(row.label.clone());
                let mut item = div().flex().items_center().justify_between().gap_2().child(summary);
                if let Some((kind, item_index)) = row.removal {
                    let owner = owner.clone();
                    let selection = selection.clone();
                    let revision = shelf.draft_revision;
                    item = item.child(Button::new(SharedString::from(format!("ordinary.draft.attachment.remove.{}.{item_index}", kind.as_str())))
                        .label("Remove")
                        .accessibility_label(format!("Remove {} from this draft", row.label))
                        .disabled(busy || self.dirty() || self.retained_draft.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.remove_draft_attachment(DraftAttachmentRemoval {
                                owner: owner.clone(), selection: selection.clone(), revision, kind, index: item_index,
                            }, window, cx);
                            cx.notify();
                        })));
                }
                review = review.child(item);
            }
        }
        if detail.is_some(){review=review.child(Button::new("ordinary.draft.attachments.back").label("Back to attachment summary").on_click(cx.listener(|this,_,_,cx|{this.attachment_detail=None;cx.notify();})));}
        else{for (index,(detail,label)) in draft_attachments::choices(draft).into_iter().enumerate(){review=review.child(Button::new(SharedString::from(format!("ordinary.draft.attachments.detail.{index}"))).label(label).disabled(busy||self.closing).on_click(cx.listener(move|this,_,_,cx|{this.review_attachment_detail(detail);cx.notify();})));}}
        if detail.is_none(){review=self.draft_image_controls(review,cx);}
        composer=composer.child(review);
    }else if self.attachment_review.is_some(){
        let notice="The selected draft changed. Review its saved attachments again after it reloads.";
        composer=composer.child(div().id("ordinary.draft.attachments.changed").role(Role::Status).aria_label(notice).child(notice));
    }
    if self.dirty()||self.prompt_refresh_blocked {
        composer=composer.child(Button::new("ordinary.draft.copy").label("Copy current draft").on_click(cx.listener(|this,_,_,cx|{cx.write_to_clipboard(ClipboardItem::new_string(this.draft.clone()));this.status="Current draft copied.".into();cx.notify();})));
        if (self.stale||self.close_result==Some(false))&&!self.actor_stopped&&!self.close_started&&self.pending.is_none()&&self.retained_draft.is_none(){
            composer=composer.child(Button::new("ordinary.draft.keep_reload").label("Keep draft and reload").on_click(cx.listener(|this,_,window,cx|{this.keep_draft_and_reload(window,cx);cx.notify();})));
        }
    }
    composer=self.queue_add_controls(composer,busy,cx);
    composer=self.side_chat_controls(composer,busy,cx);
    composer=self.source_navigation_controls(composer,busy,cx);
    composer=composer.child(Textarea::new(&self.input).aria_label("Draft").disabled(!self.editable||busy||self.stale)).child(Button::new("ordinary.draft.save").label("Save draft").disabled(!self.dirty()||!self.editable||busy||self.stale||self.draft.encode_utf16().count()>16000).on_click(cx.listener(|this,_,window,cx|{this.save(window,cx);cx.notify();})));
    composer=self.plan_controls(composer,busy,cx);
    if self.local_journal_selected() {
        composer = composer.child(Button::new("ordinary.journal.send").label("Add saved draft to journal")
            .on_activate(busy || !self.journal_draft_ready(), cx.listener(|this, _, window, cx| {
                this.send_journal_draft(window, cx); cx.notify();
            })));
    }
    let composer = div().id("ordinary.composer.scroll").role(Role::Group)
        .aria_label("Draft editor and attachments").max_h(px(viewport_height * 0.52))
        .flex_shrink_0().overflow_y_scroll().child(composer);
    content=content.child(self.conversation_column(history,composer));
    layout.child(content).into_any_element()
 }
}

// Saved manifests are limited to 64 KiB; allow substantial JSON escaping and
// formatting while bounding parser work and allocations from the text editor.
const ACTION_JSON_INPUT_LIMIT: usize = 1024 * 1024;

fn parse_action_definition(input: &str) -> Result<OrdinaryCodeActionsSaveParamsDefinition, &'static str> {
    if input.len() > ACTION_JSON_INPUT_LIMIT {
        return Err("The action definition is too large. Keep a copy and shorten the JSON before saving.");
    }
    serde_json::from_str(input).map_err(|_| "Enter one complete action definition as JSON. No command is run by saving.")
}

#[cfg(test)]
#[test]
fn action_json_input_limit_rejects_before_parsing() {
    let at_limit = " ".repeat(ACTION_JSON_INPUT_LIMIT);
    assert_eq!(parse_action_definition(&at_limit).err(), Some("Enter one complete action definition as JSON. No command is run by saving."));
    assert_eq!(parse_action_definition(&(at_limit + " ")).err(), Some("The action definition is too large. Keep a copy and shorten the JSON before saving."));
}

#[cfg(test)]
mod recovered_insert_tests {
    use super::{accessible_message_chunks,accessible_message_role,append_recovery,preserve_prompt_input,reveal_current,reveal_step,HistoryReveal,RevealStep};
    use musebench_core::{ordinary_code_protocol::Target,protocol::MessagePreview};
    #[test]
    fn draft_summary_counts_loaded_and_opaque_records_without_exposing_contents() {
        let owner=Target {project_id:"project".into(),task_id:Some("chat".into())};
        let mut shelf:musebench_core::ordinary_code_protocol::OrdinaryCodeShelf=serde_json::from_value(serde_json::json!({
            "draftRevision":"7","entries":[],"draft":{"text":"editable","mode":"plan","files":[{"path":"PRIVATE FILE","hash":"a".repeat(64)}],"images":[],"annotations":[{"id":"note","page":"https://example.invalid","target":{"selector":"body","tag":"body","title":"PRIVATE TITLE","text":"PRIVATE TEXT","rect":{"x":0,"y":0,"width":1,"height":1}},"note":"PRIVATE NOTE"}]}
        })).unwrap();
        let mut reviewed=(owner.clone(),"selection".into(),shelf.clone());
        assert!(super::prompt_editable(shelf.draft.as_ref().unwrap()));
        let summary=super::draft_attachment_summary(Some(&reviewed),Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(7)),false);
        assert!(summary.contains("Files: 1 · Images: 0 · Browser annotations: 1"));
        assert!(summary.contains("Saved mode: plan"));
        assert!(summary.contains("Text edits keep these attachments and their metadata"));
        assert!(!summary.contains("PRIVATE"));
        shelf.draft.as_mut().unwrap().files=serde_json::from_value(serde_json::json!({"kind":"contentRef","bodyRef":"PRIVATE REF","encoding":"json","bytes":100,"characters":100,"hash":"a".repeat(64),"records":3})).unwrap();
        shelf.draft.as_mut().unwrap().images=serde_json::from_value(serde_json::json!({"kind":"contentRef","bodyRef":"PRIVATE REF","encoding":"json","bytes":100,"characters":100,"hash":"a".repeat(64)})).unwrap();
        reviewed.2=shelf.clone();
        let summary=super::draft_attachment_summary(Some(&reviewed),Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(7)),false);
        assert!(summary.contains("Files: 3 reported (details not loaded)"));
        assert!(summary.contains("Images: count unavailable (details not loaded)"));
        assert!(!summary.contains("PRIVATE"));
        assert!(!super::prompt_editable(shelf.draft.as_ref().unwrap()));
        if let musebench_core::ordinary_code_protocol::OrdinaryCodeData::Reference(reference)=&mut shelf.draft.as_mut().unwrap().files { reference.records=Some(u64::MAX); }
        reviewed.2=shelf;
        assert!(super::draft_attachment_summary(Some(&reviewed),Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(7)),false).contains("Files: count unavailable"));
    }
    #[test]
    fn draft_summary_requires_current_owner_selection_and_revision() {
        let owner=Target {project_id:"project".into(),task_id:Some("chat".into())};
        let other=Target {project_id:"project".into(),task_id:Some("other".into())};
        let shelf=serde_json::from_value(serde_json::json!({"draftRevision":"7","entries":[],"draft":null})).unwrap();
        let reviewed=(owner.clone(),"selection".into(),shelf);
        let current=super::draft_attachment_summary(Some(&reviewed),Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(7)),false);
        assert!(current.contains("Files: 0 · Images: 0 · Browser annotations: 0"));
        for (cached,target,selection,revision,stale) in [
            (None,Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(7)),false),
            (Some(&reviewed),Some(&other),Some("selection"),Some(musebench_core::protocol::Revision(7)),false),
            (Some(&reviewed),Some(&owner),Some("changed"),Some(musebench_core::protocol::Revision(7)),false),
            (Some(&reviewed),Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(8)),false),
            (Some(&reviewed),Some(&owner),Some("selection"),Some(musebench_core::protocol::Revision(7)),true),
        ] {
            let summary=super::draft_attachment_summary(cached,target,selection,revision,stale);
            assert!(summary.contains("summary unavailable"));assert!(!summary.contains("Files: 0"));
        }
    }
    #[test]
    fn saved_review_formats_only_structured_evidence_and_honest_empty_states(){
        let review:musebench_core::ordinary_code_protocol::OrdinaryCodeReviewSection=serde_json::from_value(serde_json::json!({
            "revision":"source-rev","planApproved":true,"acceptedRevision":null,"previewRevision":null,
            "changes":[{"path":"src/main.rs","status":"modified","additions":2,"deletions":1,"reviewed":false}],
            "check":null,"checks":[{"id":"check-1","script":"test","status":"passed","revision":"source-rev","exitCode":0,"log":"PRIVATE LOG"}],"checkpoints":[]
        })).unwrap();
        let rows=super::review_rows(&review);assert!(rows.iter().any(|v|v.contains("src/main.rs")&&v.contains("modified")));assert!(rows.iter().any(|v|v.contains("passed")&&v.contains("source-rev")&&v.contains("exit 0")));assert!(rows.iter().any(|v|v=="No saved checkpoints."));assert!(!rows.iter().any(|v|v.contains("PRIVATE LOG")));
        let empty:musebench_core::ordinary_code_protocol::OrdinaryCodeReviewSection=serde_json::from_value(serde_json::json!({"revision":"r","planApproved":false,"changes":[],"check":null,"checks":[],"checkpoints":[]})).unwrap();
        let rows=super::review_rows(&empty);assert!(rows.iter().any(|v|v=="No saved changed files."));assert!(rows.iter().any(|v|v=="No saved check results."));
        let large:musebench_core::ordinary_code_protocol::OrdinaryCodeReviewSection=serde_json::from_value(serde_json::json!({"revision":"r","planApproved":false,"changes":{"kind":"contentRef","bodyRef":"opaque","encoding":"json","bytes":100,"characters":100,"hash":"a".repeat(64)},"check":null,"checks":[],"checkpoints":[]})).unwrap();
        let rows=super::review_rows(&large);assert!(rows.iter().any(|v|v=="Saved file list is too large to display here."));assert!(!rows.iter().any(|v|v=="No saved changed files."));
    }
    #[test]
    fn search_selection_blocks_changed_or_composing_draft(){
        assert!(!super::OrdinaryCodeView::search_draft_blocked("saved","saved","saved",false));
        assert!(super::OrdinaryCodeView::search_draft_blocked("saved","saved","saved",true));
        assert!(super::OrdinaryCodeView::search_draft_blocked("saved","changed","saved",false));
        assert!(super::OrdinaryCodeView::search_draft_blocked("saved","saved","changed",false));
    }
    #[test]
    fn history_reveal_drops_changed_owner_selection_query_or_epoch() {
        let owner=Target {project_id:"project".into(),task_id:Some("chat".into())};
        let other=Target {project_id:"project".into(),task_id:Some("other".into())};
        let reveal=HistoryReveal {message_id:"hit".into(),target:owner.clone(),selection:"selection".into(),query_serial:7,epoch:9};
        assert!(reveal_current(&reveal,Some(&owner),"selection",7,9));
        assert!(!reveal_current(&reveal,Some(&other),"selection",7,9));
        assert!(!reveal_current(&reveal,Some(&owner),"changed",7,9));
        assert!(!reveal_current(&reveal,Some(&owner),"selection",8,9));
        assert!(!reveal_current(&reveal,Some(&owner),"selection",7,10));
    }
    fn message(id: &str) -> MessagePreview {
        MessagePreview { id:id.into(), role:"user".into(), at:String::new(), turn_id:None,
            text_preview:String::new(), preview_incomplete:false, capture_truncated:false,
            body_ref:id.into(), attachments:vec![] }
    }
    #[test]
    fn history_reveal_selects_loaded_match_and_bounds_paging() {
        let mut rows=vec![message("newer"),message("match"),message("latest")];
        assert_eq!(reveal_step(&rows,"match",true),RevealStep::Show(1));
        assert_eq!(reveal_step(&rows,"older",true),RevealStep::LoadOlder);
        assert_eq!(reveal_step(&rows,"older",false),RevealStep::Unavailable);
        rows.extend((0..497).map(|index|message(&format!("row-{index}"))));
        assert_eq!(reveal_step(&rows,"older",true),RevealStep::Unavailable);
        assert_eq!(reveal_step(&rows,"match",true),RevealStep::Show(1));
    }
    #[test]
    fn accessible_history_chunks_preserve_unicode_and_bound_each_label() {
        let text=format!("{}中😀\n{}", "a".repeat(1023), "b".repeat(2100));
        let parts=accessible_message_chunks(&text);
        assert_eq!(parts.concat(),text);
        assert!(parts.iter().all(|part|part.chars().count()<=1024));
        assert_eq!(accessible_message_chunks(""),vec![String::new()]);
        assert_eq!(accessible_message_role("assistant"),"assistant");
        assert_eq!(accessible_message_role("unknown"),"message");
    }
    use gpui_kit::{AppContext,EntityInputHandler,TestAppContext,WindowOptions};
    use gpui_kit::component::input::TextareaState;

    #[gpui_kit::test]
    fn prompt_refresh_joins_actual_editor_changes_and_marked_composition(cx:&mut TestAppContext){
        cx.update(gpui_kit::init);
        let (handle,input)=cx.update(|cx|gpui_kit::open_window(WindowOptions::default(),cx,|window,cx|cx.new(|cx|TextareaState::new(window,cx))).unwrap());
        cx.update_window(handle,|_,window,cx|{
            input.update(cx,|input,cx|{input.set_value("baseline",window,cx);});
            let actual=input.read(cx).value().to_string();
            assert!(!preserve_prompt_input("baseline",&actual,false));
            input.update(cx,|input,cx|{input.replace_and_mark_text_in_range(Some(0..1),"b",Some(1..1),window,cx);});
            let composing=input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some());
            let actual=input.read(cx).value().to_string();
            assert!(preserve_prompt_input("baseline",&actual,composing));
            input.update(cx,|input,cx|{input.replace_text_in_range(None,"日本",window,cx);});
            let actual=input.read(cx).value().to_string();
            assert!(preserve_prompt_input("baseline",&actual,false));
        }).unwrap();
    }
    #[test]
    fn multiline_append_respects_js_separator_and_utf16_limit() {
        assert_eq!(append_recovery("draft","words").as_deref(),Some("draft words"));
        assert_eq!(append_recovery("draft\u{feff}","words").as_deref(),Some("draft\u{feff}words"));
        assert_eq!(append_recovery("", "🧭").as_deref(),Some("🧭"));
        assert!(append_recovery(&"x".repeat(15999),"🧭").is_none());
        assert_eq!(append_recovery("draft","first\nsecond").as_deref(),Some("draft first\nsecond"));
        assert_eq!(append_recovery("draft","first\r\nsecond").as_deref(),Some("draft first\r\nsecond"));
    }
}
