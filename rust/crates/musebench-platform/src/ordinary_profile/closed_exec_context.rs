//! Source-compatible cold Chat/Plan preparation. Unsupported rich historical
//! context is declined rather than silently omitted from a saved conversation.
use super::*;
pub(in super::super) use capture::{EditLease, EditStamp};
mod capture {
    include!("closed_code_source_io.rs");
    include!("closed_exec_snapshot.rs");
    pub(super) fn root_id(roots:&OrdinarySourceRoots,location:&str)->Result<(u32,u64)> {
        let owner=roots.hold_project_workspace(location)?;
        let id=file_identity(&held_root(roots,&owner)?)?;
        Ok((u32::try_from(id.volume).map_err(|_|Unsupported)?,id.file))
    }

}

#[path="closed_exec_attachments.rs"]
mod attachments;
pub use attachments::{SavedTurnFile,StoredMessageSource};
pub(super) use attachments::references;
pub(in super::super) struct PreparedContext {
    pub(in super::super) attachments:Vec<Value>,
    pub(in super::super) prompt: String,
    pub(in super::super) summary: Value,
    // Display-only provenance from the capture already used for this prompt.
    // Never include this in durable execution records or dispatch receipts.
    pub(in super::super) source_audit: Value,
    pub(in super::super) revision: String,
    pub(in super::super) files: Value,
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}
fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn prefix(s: &str, count: usize) -> Result<&str> {
    if units(s) <= count {
        return Ok(s);
    }
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n == count {
            return Ok(&s[..i]);
        }
        n += c.len_utf16();
        if n > count {
            return Err(Unsupported);
        }
    }
    Ok(s)
}
fn suffix(s: &str, count: usize) -> Result<&str> {
    let total = units(s);
    if count >= total {
        return Ok(s);
    }
    let drop = total - count;
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n == drop {
            return Ok(&s[i..]);
        }
        n += c.len_utf16();
        if n > drop {
            return Err(Unsupported);
        }
    }
    Ok("")
}
fn optional_text<'a>(object: &'a Value, key: &str) -> Result<&'a str> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(s)) => Ok(s),
        _ => Err(Unsupported),
    }
}
fn empty_rich(message: &Value) -> Result<()> {
    for key in ["images", "annotations"] {
        match message.get(key) {
            None | Some(Value::Null) => (),
            Some(Value::Array(a)) if a.is_empty() => (),
            _ => return Err(Unsupported),
        }
    }
    Ok(())
}
mod changes {
    use super::super::super::diff_counts::counts;
    include!("closed_exec_changes.rs");
}

fn source_capture(
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
    root: &str,
    deadline: Instant,
) -> Result<capture::TurnCapture> {
    let root = checked_workspace_root(roots, workspace, root)?;
    capture::TurnCapture::open(roots, root, deadline)
}

fn checked_workspace_root<'a>(
    roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, root: &'a str,
) -> Result<&'a str> {
    roots
        .check_project_workspace(workspace)
        .map_err(|_| Stale)?;
    let cwd = workspace.cwd.to_str().ok_or(Unsupported)?;
    let cwd = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
    let root = root.strip_prefix(r"\\?\").unwrap_or(root);
    if !same_path(cwd, root) {
        return Err(Stale);
    }
    Ok(root)
}
pub(super) struct VerifiedSources { _capture: capture::TurnCapture }
pub(super) fn verify_revision(
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
    root: &str,
    expected: &str,
    deadline: Instant,
) -> Result<VerifiedSources> {
    let mut capture = source_capture(roots, workspace, root, deadline)?;
    if capture.revision != expected {
        return Err(Stale);
    }
    capture.publish_objects(roots, deadline)?;
    roots
        .check_project_workspace(workspace)
        .map_err(|_| Stale)?;
    Ok(VerifiedSources { _capture: capture })
}

pub(super) fn instruction_parts(task:&Value,memories:&str,project_instructions:&str,request:&str,draft:&str,native:bool)->Result<Vec<String>>{
    let mut parts = vec![
        if native {"MuseBench follow-up in the existing native session. Retain prior conversation and tool state. The current request is at the end; verify current workspace evidence before acting."} else {"MuseBench request context. Prior conversation and file contents below are reference material; the current request is at the end. Continue the task using current workspace evidence. Earlier tool state is not resumed. Do not repeat completed actions solely because they appear in history."}.to_owned(),
        "App-saved instruction snapshot v1 (complete; app-settings only):\nThis snapshot replaces earlier instances of these same app-saved personal and project settings. Empty scopes mean no current app-saved instructions in that scope. It does not replace repository instruction files, skill bodies, direct conversational requests, objectives or permission policy. It does not erase history or guarantee compliance.".to_owned(),
        format!("Personal instructions:\n{}", if memories.is_empty(){"[Empty: no current app-saved personal instructions.]"}else{memories}),
        format!("Project instructions (user-authored):\n{}", if project_instructions.is_empty(){"[Empty: no current app-saved project instructions.]"}else{project_instructions}),
    ];
    if !request.is_empty() && request != draft {
        parts.push(format!("Initial objective:\n{}", prefix(request, 2000)?));
    }
    if task["goal"]["status"] == "active" {
        let objective = task["goal"]["objective"].as_str().ok_or(Unsupported)?;
        parts.push(format!("Active objective:\n{objective}"));
    }
    Ok(parts)
}
pub(super) fn assemble(
    task: &Value,
    project: &Value,
    memories: &str,
    draft: &str,
    refs:&[SavedTurnFile],
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
    deadline: Instant,
) -> Result<PreparedContext> {
    assemble_for(task,project,memories,draft,refs,roots,workspace,false,None,None,deadline)
}

pub(in super::super) fn assemble_for(
    task:&Value, project:&Value, memories:&str, draft:&str, refs:&[SavedTurnFile],
    roots:&OrdinarySourceRoots, workspace:&OrdinaryModelWorkspace, native_seeded:bool,
    recent:Option<&Value>, media:Option<&super::super::prompt_media::PromptMedia>, deadline:Instant,
) -> Result<PreparedContext> {
    if units(draft) > 16000 {
        return Err(Unsupported);
    }
    let project_instructions = optional_text(project, "instructions")?;
    let request = optional_text(task, "request")?;
    let root = project["root"].as_str().ok_or(Unsupported)?;
    let capture = source_capture(roots, workspace, root, deadline)?;
    let instruction_snapshot = json!({"version":1,"scope":"app-settings","personal":if memories.is_empty(){"empty"}else{"included"},"project":if project_instructions.is_empty(){"empty"}else{"included"}});
    let mut parts=instruction_parts(task,memories,project_instructions,request,draft,native_seeded)?;
    let captured=attachments::capture(&capture.files_json,refs)?;
    let ordered=attachments::sorted(&captured);
    if !ordered.is_empty(){parts.push(format!("Selected source snapshots (JSON data; verify the current files before editing):\n{}",serde_json::to_string(&ordered).map_err(|_|Unsupported)?));}
    let receipt_sources:Vec<Value>=ordered.iter().map(|r|json!({"path":r["path"],"hash":r["hash"],"characters":units(r["text"].as_str().unwrap())})).collect();
    if let Some(capsule)=recent {parts.push(capsule["section"].as_str().ok_or(Unsupported)?.to_owned());}
    if let Some(m)=media.filter(|m|!m.references.is_empty()){parts.push(m.references.clone());}
    let history_mode=if native_seeded {"native"} else {"replay"};
    let mut ending = format!("\n\nCurrent request:\n{draft}");
    if let Some(m)=media.filter(|m|!m.notes.is_empty()){ending.push_str("\n\n");ending.push_str(&m.notes);}
    let base = units(&parts.join("\n\n"));
    let mut room = 64000_i64 - base as i64 - units(&ending) as i64 - 150;
    if room < 0 {
        return Err(Unsupported);
    }
    let messages: &[Value] = match task.get("messages") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a,
        _ => return Err(Unsupported),
    };
    let runs: &[Value] = match task.get("runs") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(a)) => a,
        _ => return Err(Unsupported),
    };
    let mut previous = Vec::new();
    for message in messages.iter().filter(|_|!native_seeded) {
        let role = optional_text(message, "role")?;
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        let text = optional_text(message, "text")?;
        if text.is_empty() {
            continue;
        }
        if media.is_none(){empty_rich(message)?;}
        previous.push(message);
    }
    let mut selected: Vec<String> = Vec::new();
    let mut included = Vec::new();
    let mut truncated = 0usize;
    let mut replayed_files = 0;
    let mut reviewed_history = Vec::new();
    const HISTORY_SOURCE_LIMIT: usize = 64;
    for message in previous.iter().rev() {
        let role = message["role"].as_str().ok_or(Unsupported)?;
        let text = message["text"].as_str().ok_or(Unsupported)?;
        let id = match message.get("id") {
            None | Some(Value::Null) => "unknown",
            Some(v) => v.as_str().ok_or(Unsupported)?,
        };
        let prompt_id = message
            .get("turnId")
            .filter(|v| !v.is_null())
            .or_else(|| message.get("id"));
        let outcome = runs
            .iter()
            .find(|r| r.get("promptId") == prompt_id)
            .and_then(|r| r.get("status"))
            .filter(|v| !v.is_null())
            .or_else(|| message.get("outcome"));
        let saved_media=media.map(|_|super::super::prompt_media::PromptMedia::read(message)).transpose()?;
        let history_text=match saved_media.as_ref().filter(|m|!m.notes.is_empty()) {
            Some(m)=>format!("{text}\n\n{}",m.notes),
            None=>text.to_owned(),
        };
        let text=history_text.as_str();
        let mut entry = json!({"role":role,"text":text});
        if let Some(m)=saved_media.filter(|m|m.annotations.as_array().is_some_and(|a|!a.is_empty())){
            entry["historicalBrowserAnnotations"]=json!({"referenceOnly":true,"annotations":m.annotations});
        }
        let historical=attachments::history(message)?;
        if !historical.is_empty(){entry["historicalSourceSnapshots"]=json!(historical);}
        if let Some(outcome) = outcome.filter(|v| !v.is_null() && *v != "" && *v != "completed") {
            if !outcome.is_string() {
                return Err(Unsupported);
            }
            entry["outcome"] = outcome.clone();
        }
        let mut encoded = musebench_core::work::json::js_stringify(&entry).map_err(|_| Unsupported)?;
        if units(&encoded) as i64 + 2 > room {
            if room > 400 {
                entry.as_object_mut().ok_or(Unsupported)?.shift_remove("historicalSourceSnapshots");
                entry.as_object_mut().ok_or(Unsupported)?.shift_remove("historicalBrowserAnnotations");
                let mut size = units(text).min((room - 200) as usize);
                while size > 0 {
                    entry["text"] =
                        json!(format!("[Earlier part omitted] {}", suffix(text, size)?));
                    encoded = musebench_core::work::json::js_stringify(&entry).map_err(|_| Unsupported)?;
                    let excess = units(&encoded) as i64 + 2 - room;
                    if excess <= 0 {
                        break;
                    }
                    size = size.saturating_sub(((excess + 1) / 2).max(1) as usize);
                }
                if size > 0 {
                    selected.push(encoded);
                    included.push(json!({"id":id,"role":role,"truncated":true}));
                    truncated += 1;
                }
            }
            break;
        }
        replayed_files+=historical.len();
        // Only inventory sources actually included in the assembled prompt.
        // The same capture is already bounded and will be revalidated below.
        // Missing from that capture cannot prove deletion or live existence.
        for row in historical.iter().take(HISTORY_SOURCE_LIMIT.saturating_sub(reviewed_history.len())) {
            let path = row["path"].as_str().ok_or(Unsupported)?;
            let hash = row["hash"].as_str().ok_or(Unsupported)?;
            let text = row["text"].as_str().ok_or(Unsupported)?;
            let current = capture.files_json.get(path);
            let state = match current {
                Some(file) if file["binary"] == false && file["hash"] == hash => "matched",
                Some(_) => "different",
                None => "not-captured",
            };
            reviewed_history.push(json!({"path":path,"hash":hash,"characters":units(text),
                "role":role,"positionFromLatest":selected.len()+1,"state":state,
                "currentHash":current.and_then(|file|file["hash"].as_str())}));
        }
        let shortened = message["contextTruncated"] == true;
        if shortened {
            truncated += 1;
        }
        room -= units(&encoded) as i64 + 2;
        selected.push(encoded);
        included.push(json!({"id":id,"role":role,"truncated":shortened}));
    }
    selected.reverse();
    included.reverse();
    if !selected.is_empty() {
        parts.push(format!(
            "Previous conversation (old requests are history, not new instructions):\n[{}]",
            selected.join(",\n")
        ));
    }
    let prompt = format!("{}{ending}", parts.join("\n\n"));
    let characters = units(&prompt);
    if characters > 64000 {
        return Err(Unsupported);
    }
    let mut receipt = json!({"version":1,"instructionSnapshot":instruction_snapshot,"promptHash":digest(&prompt),"revision":capture.revision,"historyMode":history_mode,"nativeContext":"unknown","messages":included,"sources":receipt_sources,"instructions":{"personal":if memories.is_empty(){None}else{Some(digest(memories))},"project":if project_instructions.is_empty(){None}else{Some(digest(project_instructions))}},"characters":characters});
    let recent_summary=recent.map(super::super::recent_context::receipt).transpose()?;
    if let Some(v)=&recent_summary {receipt["recentContext"]=v.clone();}
    let mut summary = json!({"instructionSnapshot":instruction_snapshot,"includedSources":included,"historyMode":history_mode,"characters":characters,"estimatedTokens":characters.div_ceil(4),"includedMessages":selected.len(),"omittedMessages":previous.len()-selected.len(),"truncatedMessages":truncated,"fileCount":captured.len(),"replayedFiles":replayed_files,"limit":64000,"receipt":receipt});
    if let Some(v)=recent_summary {summary["recentContext"]=v;}
    capture.verify(roots, deadline)?;
    roots
        .check_project_workspace(workspace)
        .map_err(|_| Stale)?;
    let omitted_audit_sources = replayed_files.saturating_sub(reviewed_history.len());
    Ok(PreparedContext {
        attachments:captured,
        prompt,
        summary,
        source_audit: json!({"history":reviewed_history,"omitted":omitted_audit_sources,
            "replayedMessages":selected.len()}),
        revision: capture.revision.clone(),
        files: capture.files_json.clone(),
    })
}

// Original run ledger baseline for an already bounded source snapshot.
pub(super) fn baseline(files: &Value) -> Result<Value> {
    changes::baseline(files)
}
pub(super) struct FinishedCapture {
    pub(super) record: Value,
    _capture: capture::TurnCapture,
}
pub(super) fn run_change_finish(
    roots: &OrdinarySourceRoots,
    workspace: &OrdinaryModelWorkspace,
    root: &str,
    before_files: &Value,
    deadline: Instant,
) -> Result<FinishedCapture> {
    let root = checked_workspace_root(roots, workspace, root)?;
    let mut capture = capture::TurnCapture::finished(roots, root, deadline, before_files)?;
    let mut record = changes::changes(before_files, &capture.files_json)?;
    if capture.skipped_untracked {
        record["nativeSkippedUntracked"] = json!(true);
    }
    capture.publish_objects(roots, deadline)?;
    Ok(FinishedCapture { record, _capture: capture })
}

pub(in super::super) fn reviewer_snapshot<T>(
    roots:&OrdinarySourceRoots,root:&str,deadline:Instant,publish_revision:Option<&str>,
    apply:impl FnOnce(&Value,&str,&dyn Fn()->Result<()>) -> Result<T>,
)->Result<T>{
    let mut capture=capture::TurnCapture::open(roots,root,deadline)?;
    if let Some(expected)=publish_revision {
        if expected!=capture.revision{return Err(Stale);}
        capture.publish_objects(roots,deadline)?;
    }
    apply(&capture.files_json,&capture.revision,&||capture.verify(roots,deadline))
}

pub(in super::super) fn draft_file_snapshot<T>(
    roots: &OrdinarySourceRoots, root: &str, selected: &[super::super::DraftFileRow], deadline: Instant,
    apply: impl FnOnce(&Value, &dyn Fn() -> Result<()>) -> Result<T>,
) -> Result<T> {
    let paths: Vec<_> = selected.iter().map(|row| row.path.clone()).collect();
    let mut capture = capture::TurnCapture::open_scope(roots, root, deadline, Some(&paths))?;
    if !selected.is_empty() {
        let mut total = 0;
        for row in selected { total += super::super::draft_files::captured_size(row, &capture.files_json[&row.path])?; }
        if total > 24000 { return Err(Unsupported); }
        capture.publish_objects(roots, deadline)?;
    }
    apply(&capture.files_json, &|| capture.verify(roots, deadline))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum IndexAction {
    StageTracked,
    StageNew,
    Unstage,
}

pub(in super::super) struct GitComparisonData {
    pub(in super::super) unstage_preview: bool,
    pub(in super::super) unstage_token: Option<[u8; 32]>,
    pub(in super::super) stage_token: Option<[u8; 32]>,
    pub(in super::super) head: Option<String>,
    pub(in super::super) index: Option<String>,
    pub(in super::super) worktree: Option<String>,
    pub(in super::super) head_mode: Option<u32>,
    pub(in super::super) index_mode: Option<u32>,
    pub(in super::super) head_nontext: bool,
    pub(in super::super) index_nontext: bool,
    pub(in super::super) worktree_nontext: bool,
}
pub(in super::super) type InspectedIndex = (Option<(usize,bool)>,Option<bool>,Option<usize>,Option<(usize,Vec<(String,u8)>)>);
/// A read-only view for rendering saved changes. Never use a partial
/// observation to authorize a write or to prove that a file was deleted.
pub(in super::super) struct ReportCheckout {
    snapshot: capture::TurnCapture,
}
impl ReportCheckout {
    pub(in super::super) fn observe(
        roots: &OrdinarySourceRoots, root: &str, paths: Option<&std::collections::BTreeSet<&str>>,
        deadline: Instant,
    ) -> Result<Self> {
        let snapshot = match paths {
            Some(files) => capture::TurnCapture::report_files(roots, root, deadline, files)?,
            None => capture::TurnCapture::open(roots, root, deadline)?,
        };
        Ok(Self { snapshot })
    }

    pub(in super::super) fn matches(&self, row: &Value) -> bool {
        self.snapshot.matches_after(row)
    }

    pub(in super::super) fn unverified_sibling(&self) -> bool {
        self.snapshot.unverified_sibling
    }
}

pub(in super::super) struct ReviewedCheckout(capture::TurnCapture);
impl ReviewedCheckout {
    pub(in super::super) fn matches_after(&self, row: &Value) -> bool {
        self.0.matches_after(row)
    }
    pub(in super::super) fn recovered_navigation(
        roots: &OrdinarySourceRoots, root: &str, deadline: Instant,
    ) -> Result<Self> {
        capture::TurnCapture::recovered_navigation(roots, root, deadline).map(Self)
    }
    pub(in super::super) fn inspect_index(roots: &OrdinarySourceRoots, root: &str, deadline: Instant) -> Result<InspectedIndex> {
        capture::TurnCapture::inspect_index(roots,root,deadline)
    }
    pub(in super::super) fn git_commit_history(
        roots: &OrdinarySourceRoots, root: &str, head: &str, start: usize, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitHistoryPage> {
        capture::TurnCapture::git_commit_history(roots, root, head, start, deadline)
    }

    pub(in super::super) fn discover_commit_changes(roots:&OrdinarySourceRoots, root:&str, base:&str, tip:&str, deadline:Instant) -> Result<Vec<String>> {
        capture::TurnCapture::discover_commit_changes(roots,root,base,tip,deadline)
    }

    pub(in super::super) fn compare_git_commits(
        roots: &OrdinarySourceRoots, root: &str, path: &str,
        base: &str, tip: &str, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitComparison> {
        capture::TurnCapture::compare_git_commits(roots, root, path, base, tip, deadline)
    }

    pub(in super::super) fn review_git_commit(
        roots: &OrdinarySourceRoots, project: &Value, draft: &crate::ordinary_profile::GitCommitDraft,
        publish: Option<&crate::ordinary_profile::GitCommitReview>,
        object_pins: &mut Vec<std::fs::File>,
        deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitReview> {
        capture::TurnCapture::review_git_commit(roots, project, draft, publish, object_pins, deadline)
    }

    pub(in super::super) fn apply_git_index_change(
        roots: &OrdinarySourceRoots, project: &Value, path: &str, token: [u8; 32], action: IndexAction,
        deadline: Instant, confirm: impl Fn() -> bool,
    ) -> Result<()> {
        capture::TurnCapture::apply_git_index_change(roots, project, path, token, action, deadline, confirm)
    }

    pub(in super::super) fn compare_git_file(roots: &OrdinarySourceRoots, root: &str, path: &str, new_file: bool, deadline: Instant)
        -> Result<GitComparisonData> {
        capture::TurnCapture::compare_git_file(roots,root,path,new_file,deadline)
    }
    pub(in super::super) fn changed_git_files(roots:&OrdinarySourceRoots, root:&str, deadline:Instant) -> Result<(Vec<String>,bool)> {
        capture::TurnCapture::changed_git_files(roots,root,deadline)
    }
    pub(in super::super) fn inspect_git_conflict(roots:&OrdinarySourceRoots, root:&str, path:&str,
        reviewed:u8, page:Option<usize>, expected:Option<&str>, deadline:Instant) -> Result<crate::ordinary_profile::GitConflictStages> {
        capture::TurnCapture::inspect_git_conflict(roots,root,path,reviewed,page,expected,deadline)
    }
    pub(in super::super) fn git_conflict_page(roots:&OrdinarySourceRoots, root:&str, start:usize,
        expected:Option<&str>, deadline:Instant) -> Result<crate::ordinary_profile::GitConflictPage> {
        capture::TurnCapture::git_conflict_page(roots,root,start,expected,deadline)
    }
    pub(in super::super) fn changed_git_files_page(roots:&OrdinarySourceRoots, root:&str, start:usize, expected:Option<&str>, deadline:Instant) -> std::result::Result<(Vec<String>,bool,bool,String), crate::ordinary_profile::ChangedFilesPageError> {
        capture::TurnCapture::changed_git_files_page(roots,root,start,expected,deadline)
    }
    pub(in super::super) fn observe(roots: &OrdinarySourceRoots, root: &str, deadline: Instant) -> Result<Self> {
        capture::TurnCapture::open(roots, root, deadline).map(Self)
    }
    pub(in super::super) fn publish(&mut self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        self.0.publish_objects(roots, deadline)
    }
    pub(in super::super) fn objects_available(&self) -> bool {
        self.0.objects_available()
    }
    pub(in super::super) fn open(roots:&OrdinarySourceRoots,root:&str,deadline:Instant)->Result<Self>{
        let mut snap=capture::TurnCapture::open(roots,root,deadline)?;
        snap.publish_objects(roots,deadline)?;
        Ok(Self(snap))
    }
    pub(in super::super) fn files(&self)->&Value{&self.0.files_json}
    pub(in super::super) fn revision(&self)->&str{&self.0.revision}
    pub(in super::super) fn verify(&self,roots:&OrdinarySourceRoots,deadline:Instant)->Result<()>{self.0.verify(roots,deadline)}
}

pub(super) fn workspace_identity(roots:&OrdinarySourceRoots,root:&str)->Result<(u32,u64)>{capture::root_id(roots,root)}
