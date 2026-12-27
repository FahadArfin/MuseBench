use super::*;
use gpui_kit::component::{
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{ColdComposerError, OrdinarySavedNavigation, SavedWorktreeChoice, SavedGitArchive, SavedGitRestore, SavedGitCreation};

fn rebind_control_current<T: PartialEq, P>(
    owner: &T, generation: &str, profile: &Arc<P>, selected: Option<&T>,
    active: Option<&T>, current_generation: &str, current_profile: &Arc<P>,
) -> bool {
    selected == Some(owner) && active == Some(owner) && generation == current_generation
        && Arc::ptr_eq(profile, current_profile)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn rebind_control_rejects_stale_selection_and_profile() {
    let profile = Arc::new(());
    let other = Arc::new(());
    assert!(rebind_control_current(&"a", "g", &profile, Some(&"a"), Some(&"a"), "g", &profile));
    assert!(!rebind_control_current(&"a", "g", &profile, Some(&"b"), Some(&"b"), "g", &profile));
    assert!(!rebind_control_current(&"a", "g", &profile, Some(&"a"), Some(&"b"), "g", &profile));
    assert!(!rebind_control_current(&"a", "g", &profile, Some(&"a"), Some(&"a"), "h", &profile));
    assert!(!rebind_control_current(&"a", "g", &profile, Some(&"a"), Some(&"a"), "g", &other));
}

#[derive(Clone)]
pub(super) enum Action {
    Listed(musebench_platform::ordinary_profile::SidebarChat),
    Mobile(String,String,String,musebench_platform::ordinary_profile::MobileCommandReceipt),
    Organize(Arc<SavedSidebarMove>),
    IntegrateReviewer(Arc<musebench_platform::ordinary_profile::SavedReviewerIntegration>),
    Related(Arc<musebench_platform::ordinary_profile::OrdinarySavedRelations>,musebench_platform::ordinary_profile::SavedRelationAction),
    Project(String),
    // Only these two explicit, foreground submit actions can send a first
    // message. Creating, reopening or restoring a draft must never send it.
    WelcomePrompt(Option<String>, String),
    ProjectPrompt(String, String),
    ProjectDraft(String, String),
    Managed(Arc<SavedWorktreeChoice>),
    ImportFolder(Arc<SavedProjectImport>),
    WorkingCopy(Arc<SavedWorkingCopy>),
    CreateDemo,
    ApplyDemo(String,String),
    CheckDemo(String,String),
    CreateManaged(Arc<SavedGitCreation>),
    ArchiveManaged(Arc<SavedGitArchive>),
    RestoreManaged(Arc<SavedGitRestore>),
    Task(String, String),
    RetryBrowse(Selection),
    SearchOpen(chat_library::Row),
    MainRequest(musebench_platform::ordinary_profile::SidebarChat,String),
    CreateProject(String, String, String),
    EditChat(chat_library::Row,musebench_platform::ordinary_profile::SavedChatChange),
    CreateChat(String, String, bool),
}
#[derive(Copy, Clone, PartialEq, Eq)]
enum Form {
    Closed,
    Project,
    Chat,
}
include!("ordinary_startup_refresh.rs");
include!("ordinary_startup_sidebar_edit.rs");
include!("ordinary_startup_sidebar_keys.rs");
#[path="ordinary_startup_project_picker.rs"]
mod project_picker;
include!("ordinary_startup_lessons.rs");
include!("ordinary_startup_working_copy.rs");
// Window-local identities only. Titles, messages and previews are not cached.
struct RecentChats<T> {
    owner: std::sync::Weak<T>, generation:String, entries:Vec<Selection>, open:bool, epoch:u64,
}
impl<T> Default for RecentChats<T> {
    fn default()->Self {Self {owner:std::sync::Weak::new(),generation:String::new(),entries:Vec::new(),open:false,epoch:0}}
}
impl<T> RecentChats<T> {
    fn belongs(&self,owner:&Arc<T>,generation:&str)->bool {
        self.owner.ptr_eq(&Arc::downgrade(owner)) && self.generation==generation
    }
    fn remember(&mut self,owner:&Arc<T>,generation:&str,selection:Option<&Selection>) {
        if !self.belongs(owner,generation) { *self=Self::default();self.owner=Arc::downgrade(owner);self.generation=generation.into(); }
        let Some(selection)=selection.filter(|s|s.task_id.is_some()) else{return;};
        self.entries.retain(|old|old!=selection);self.entries.insert(0,selection.clone());self.entries.truncate(8);self.epoch=self.epoch.wrapping_add(1);
    }
}
fn retry_browse_current<T>(profile: &std::sync::Weak<T>, current: &Arc<T>, generation: &str,
    current_generation: &str, displayed: &Selection, selected: Option<&Selection>,
    prior: Option<&Selection>, active: Option<&Selection>) -> bool {
    profile.ptr_eq(&Arc::downgrade(current)) && generation == current_generation
        && selected == Some(displayed) && active == prior && selected != active
}

fn retry_browse_confirmed(target: &Selection, returned: Option<&Selection>) -> bool {
    returned == Some(target)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn browse_retry_requires_same_owner_and_exact_returned_selection() {
    let owner = Arc::new(()); let other = Arc::new(()); let weak = Arc::downgrade(&owner);
    let shown = Selection { project_id: "p".into(), task_id: Some("shown".into()) };
    let active = Selection { project_id: "p".into(), task_id: Some("active".into()) };
    assert!(retry_browse_current(&weak, &owner, "g", "g", &shown, Some(&shown), Some(&active), Some(&active)));
    assert!(!retry_browse_current(&weak, &other, "g", "g", &shown, Some(&shown), Some(&active), Some(&active)));
    assert!(!retry_browse_current(&weak, &owner, "g", "new", &shown, Some(&shown), Some(&active), Some(&active)));
    assert!(!retry_browse_current(&weak, &owner, "g", "g", &shown, Some(&active), Some(&active), Some(&active)));
    assert!(!retry_browse_current(&weak, &owner, "g", "g", &shown, Some(&shown), Some(&active), None));
    assert!(retry_browse_confirmed(&shown, Some(&shown)));
    assert!(!retry_browse_confirmed(&shown, Some(&active)));
    assert!(!retry_browse_confirmed(&shown, None));
}

fn recent_control_id(selection:&Selection)->String {
    use sha2::{Digest,Sha256};
    let mut hash=Sha256::new();
    for part in [selection.project_id.as_str(),selection.task_id.as_deref().unwrap_or("")] {
        hash.update((part.len() as u64).to_le_bytes());hash.update(part.as_bytes());
    }
    format!("ordinary.recent-chats.entry.{:x}",hash.finalize())
}
fn recent_input_composing(view:&OrdinaryStartupView,w:&mut Window,cx:&mut Context<OrdinaryStartupView>)->bool {
    super::shortcuts::native_composition() || view.composer.composing(w,cx)
        || view.prompt_queue.composing(w,cx) || view.local_cli.composing(w,cx)
}
// Titles are derived from the current sidebar projection only and never stored
// in the recent history. Ambiguous or unavailable rows do not yield a label.
fn recent_verified_title<'a>(target:&Selection, rows:impl Iterator<Item=(&'a str,&'a str,&'a str)>) -> Option<&'a str> {
    let task=target.task_id.as_deref()?;
    let mut found=None;
    for (project,id,title) in rows {
        if project==target.project_id && id==task {
            if found.is_some() || title.trim().is_empty() || title.encode_utf16().count()>200 || title.chars().any(char::is_control) {return None;}
            found=Some(title);
        }
    }
    found
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn recent_titles_require_one_current_matching_sidebar_row() {
    let target=Selection {project_id:"p".into(),task_id:Some("t".into())};
    assert_eq!(recent_verified_title(&target,[("p","t","Visible")].into_iter()),Some("Visible"));
    assert_eq!(recent_verified_title(&target,[("other","t","Private")].into_iter()),None);
    assert_eq!(recent_verified_title(&target,[("p","t","One"),("p","t","Two")].into_iter()),None);
    assert_eq!(recent_verified_title(&target,[("p","t","Bad\nname")].into_iter()),None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn recent_chats_are_window_owner_scoped_bounded_and_deduplicated() {
    let owner=Arc::new(());let other=Arc::new(());let mut recent=RecentChats::default();
    for n in 0..10 {recent.remember(&owner,"one",Some(&Selection {project_id:"project".into(),task_id:Some(n.to_string())}));}
    assert_eq!(recent.entries.len(),8);
    let repeated=recent.entries[4].clone();recent.remember(&owner,"one",Some(&repeated));
    assert!(recent.entries[0]==repeated);assert_eq!(recent.entries.len(),8);
    let stable=recent_control_id(&repeated);
    recent.remember(&owner,"one",Some(&Selection {project_id:"other".into(),task_id:Some("new".into())}));
    assert_eq!(recent_control_id(&repeated),stable);
    assert_ne!(recent_control_id(&repeated),recent_control_id(&Selection {project_id:"other".into(),task_id:repeated.task_id.clone()}));
    assert!(!recent.belongs(&other,"one"));assert!(!recent.belongs(&owner,"two"));
    recent.remember(&other,"one",Some(&repeated));assert_eq!(recent.entries.len(),1);
}

struct RecentReturn {
    focus: WeakFocusHandle,
    profile: std::sync::Weak<OrdinaryProfile>,
    generation: String,
    selected: Option<Selection>,
}

pub(super) struct Navigation {
    recent_chats:RecentChats<OrdinaryProfile>,
    rebind_ready: Option<(Selection,String,Arc<OrdinaryProfile>)>,
    recent_focus: FocusHandle,
    recent_toggle: FocusHandle,
    recent_return: Option<RecentReturn>,
    organizer: Option<Organizer>,
    copy_review: Option<Arc<SavedWorkingCopy>>,
    pub(super) folder_review: Option<Arc<SavedProjectImport>>,
    name: Entity<InputState>,
    project_details: bool,
    goals: Entity<InputState>,
    context: Entity<InputState>,
    pub(super) request: Entity<TextareaState>,
    pub(super) side_text: Entity<InputState>,
    form: Form,
    _watch: Vec<Subscription>,
    pub(super) linked: chat_relations::LinkedChat,
    pub writing: bool,
    pub(super) switching_chat: bool,
    pub(super) sidebar_switch: Option<sidebar_collections::SidebarSwitch>,
    pub(super) creating_chat: bool,
    unknown: bool,
    failed_commits: Vec<FailedCommit>,
    worktrees:Vec<Arc<SavedWorktreeChoice>>,
    checkout_notices:Vec<String>,
    worktree_picker: Option<WorktreePicker>,
    task_roots:TaskRoots,
    git_open:bool,
    git_branch:Entity<InputState>,
    git_base:Entity<InputState>,
    output_query: Entity<InputState>,
    git_review:Option<Arc<SavedGitCreation>>,
    archive_review:Option<Arc<SavedGitArchive>>,
    restore_review:Option<Arc<SavedGitRestore>>,
    setup:SetupView,
    lesson: LessonsView,
    controller_error: Option<ControllerErrorPanel>,
    guide_drafts: reports::GuideDrafts,
    pub(super) refreshed_files: Option<FilesView>,
    lesson_search: Entity<InputState>,
    lesson_title: Entity<InputState>,
    lesson_text: Entity<InputState>,
    lesson_scope: Entity<InputState>,
}
impl Navigation {
    pub(super) fn outcome_unknown(&self) -> bool { self.unknown }
    pub(super) fn recent_open(&self) -> bool { self.recent_chats.open }
    pub(super) fn leave_creation(&mut self, w: &mut Window, cx: &mut App) -> bool {
        if self.writing || self.folder_review.is_some() || self.unknown || self.creation_composing(w,cx) {
            return false;
        }
        self.form = Form::Closed;
        true
    }
    fn creation_composing(&self, w: &mut Window, cx: &mut App) -> bool {
        shortcuts::native_composition() || match self.form {
            Form::Project => [&self.name,&self.goals,&self.context].iter().any(|field|
                field.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())),
            Form::Chat => self.request.update(cx,|input,cx|input.marked_text_range(w,cx).is_some()),
            Form::Closed => false,
        }
    }
    pub(super) fn creation_open(&self) -> bool {
        self.form != Form::Closed && !self.unknown && self.copy_review.is_none()
            && self.organizer.is_none() && !self.linked.is_open()
    }
    pub(super) fn reviewing_navigation(&self) -> bool {
        self.writing || self.folder_review.is_some() || self.copy_review.is_some() || self.organizer.is_some() || self.form != Form::Closed || self.unknown || self.git_open || self.linked.is_open()
            || self.git_review.is_some() || self.archive_review.is_some() || self.restore_review.is_some()
    }
    pub(super) fn show_new_chat(&mut self, window: &mut Window, cx: &mut App) {
        self.form = Form::Chat;
        self.request.read(cx).focus_handle(cx).focus(window, cx);
    }
    pub(super) fn show_new_project(&mut self, window: &mut Window, cx: &mut App) {
        self.form = Form::Project;
        self.name.read(cx).focus_handle(cx).focus(window, cx);
    }
    #[cfg(all(test,feature="standalone"))]
    pub(super) fn new_chat_focused(&self,window:&Window,cx:&App)->bool {
        self.form == Form::Chat && self.request.read(cx).focus_handle(cx).is_focused(window)
    }
    pub(super) fn close_focused_form(&mut self, window:&Window, cx:&App) -> bool {
        if self.organizer.take().is_some() {return true;}
        if self.folder_review.take().is_some() || self.copy_review.take().is_some() {return true;}
        let open = self.form != Form::Closed && (self.request.read(cx).focus_handle(cx).is_focused(window)
            || [&self.name,&self.goals,&self.context].iter().any(|field|field.read(cx).focus_handle(cx).is_focused(window)));
        if !open { return false; }
        self.form = Form::Closed;
        open
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let mut fields = Vec::new();
        let mut watch = Vec::new();
        for (label, limit) in [
            ("Project name", 80),
            ("Project goals (optional)", 1500),
            ("Project context (optional)", 2000),

            ("Optional starting draft for the side chat", 16000),
            ("New Git branch", 100),
            ("Base branch or commit (default HEAD)",200),
            ("Find text in saved output",200),
            ("Search lessons", 200), ("Lesson title", 100), ("Lesson text", 1500), ("When this lesson applies", 200),
        ] {
            let field = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(label)
                    .validate(move |s, _| s.encode_utf16().count() <= limit)
            });
            watch.push(cx.subscribe_in(&field, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
            fields.push(field);
        }
        let [name, goals, context, side_text, git_branch, git_base, output_query, lesson_search, lesson_title, lesson_text, lesson_scope] = fields.try_into().ok().unwrap();
        let request = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8)
            .placeholder("Describe the work you want to do"));
        watch.push(cx.subscribe_in(&request, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) { cx.notify(); }
        }));
        Self {
            name,
            project_details: false,
            recent_chats:RecentChats::default(),
            rebind_ready:None,
            recent_focus:cx.focus_handle(),
            recent_toggle:cx.focus_handle(),
            recent_return:None,
            organizer: None,
            output_query,
            controller_error: None,
            guide_drafts: Default::default(), refreshed_files:None, lesson: Default::default(), lesson_search, lesson_title, lesson_text, lesson_scope,
            goals,
            context,
            request,
            side_text,
            form: Form::Closed,
            folder_review: None,
            copy_review: None,
            _watch: watch,
            linked: Default::default(),
            writing: false,
            switching_chat: false,
            sidebar_switch: None,
            creating_chat: false,
            unknown: false,
            failed_commits: Vec::new(),
            worktrees:Vec::new(),checkout_notices:Vec::new(),worktree_picker:None,task_roots:TaskRoots::default(),git_open:false,git_branch,git_base,git_review:None,archive_review:None,restore_review:None,setup:SetupView::default(),
        }
    }
}
impl OrdinaryStartupView {
    pub(super) fn recent_shortcut(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Code || self.has_full_view() || self.closing || self.opening
            || self.busy() || self.chat_selection_busy() || self.chat_focus_active()
            || self.private_workspace_visible(cx) || self.navigation.reviewing_navigation()
            || self.chat_library.is_open() || self.chat_find_open() || self.organizing()
            || self.workspace_tools_open() || self.gallery.open() || self.plan.open()
            || self.project_preview.active() || self.session_browser_open()
            || self.composer.reviewing_close() || self.composer_review_open()
            || !super::shortcuts::foreground_workspace_focus(w) || recent_input_composing(self,w,cx) { return false; }
        // A separate popup or unrelated input owns its own shortcuts.
        let in_workspace = self.keyboard.sidebar.contains_focused(w,cx)
            || self.keyboard.tools.contains_focused(w,cx) || self.keyboard.history.contains_focused(w,cx)
            || self.composer.focus_input(cx).is_some_and(|input| input.contains_focused(w,cx));
        if !in_workspace { return false; }
        if self.navigation.recent_chats.open && self.navigation.recent_chats.belongs(&self.saved.profile,&self.saved.generation) {
            return self.close_recent_shortcut(w,cx,false);
        }
        if !self.navigation.recent_chats.belongs(&self.saved.profile,&self.saved.generation) {
            self.navigation.recent_chats.remember(&self.saved.profile,&self.saved.generation,None);
        }
        self.navigation.recent_return = w.focused(cx).map(|focus| RecentReturn {
            focus: focus.downgrade(), profile: Arc::downgrade(&self.saved.profile),
            generation: self.saved.generation.clone(), selected: self.selected.clone(),
        });
        self.navigation.recent_chats.open = true;
        self.navigation.recent_chats.epoch = self.navigation.recent_chats.epoch.wrapping_add(1);
        self.navigation.recent_toggle.focus(w,cx);
        cx.notify();
        true
    }
    pub(super) fn close_recent_shortcut(&mut self, w: &mut Window, cx: &mut Context<Self>, require_focus: bool) -> bool {
        if self.section != Section::Code || !self.navigation.recent_chats.open
            || !self.navigation.recent_chats.belongs(&self.saved.profile,&self.saved.generation)
            || !super::shortcuts::foreground_workspace_focus(w) || recent_input_composing(self,w,cx) { return false; }
        let within = self.navigation.recent_focus.contains_focused(w,cx);
        if require_focus && !within { return false; }
        self.navigation.recent_chats.open = false;
        self.navigation.recent_chats.epoch = self.navigation.recent_chats.epoch.wrapping_add(1);
        let mut restored = false;
        if let Some(previous)=self.navigation.recent_return.take() {
            if within && previous.profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
                && previous.generation == self.saved.generation && previous.selected == self.selected {
                if let Some(focus)=previous.focus.upgrade() {
                    let mounted = self.keyboard.sidebar.contains(&focus,w) || self.keyboard.tools.contains(&focus,w)
                        || self.keyboard.history.contains(&focus,w)
                        || self.composer.focus_input(cx).is_some_and(|input| input.contains(&focus,w));
                    if mounted { focus.focus(w,cx); restored = true; }
                }
            }
        }
        if within && !restored { self.navigation.recent_toggle.focus(w,cx); }
        cx.notify(); true
    }
    fn install_project_selection(&mut self,sidebar:Sidebar,window:&mut Window,cx:&mut Context<Self>) {
        self.navigation.recent_chats.remember(&self.saved.profile,&self.saved.generation,self.selected.as_ref());
        self.navigation.recent_chats.remember(&self.saved.profile,&self.saved.generation,sidebar.active.as_ref());
        self.navigation.recent_chats.open=false;
        self.navigation.recent_return=None;
        self.navigation.organizer=None;
        if self.navigation.task_roots.owner != sidebar.active {self.navigation.task_roots=Default::default();}
        self.navigation.controller_error=None;
        self.navigation.park_file_review(cx);
        self.reports=Default::default();
        if self.selected!=sidebar.active {
            // Never display the outgoing chat under the destination name.
            // The viewport separately retains the IDs needed for restoration.
            self.messages.clear();
            self.before = None;
            self.after = None;
            self.at_search_hit = false;
            self.saved_context = None;
            self.prompt_rail.reset();
            self.focus_new_chat = None;
            self.collapse_inline_activity();
        }
        self.remember_toolbar(cx);
        self.select_chat_cli(sidebar.active.as_ref());
        self.navigation.worktrees.clear();
        self.navigation.checkout_notices.clear();
        self.navigation.worktree_picker=None;
        self.navigation.git_open=false;
        self.navigation.git_review=None;
        self.navigation.copy_review=None;
        self.navigation.folder_review=None;
        self.navigation.archive_review=None;
        self.navigation.restore_review=None;
        self.navigation.setup=SetupView::default();
        self.navigation.side_text.update(cx,|field,cx|field.set_value("",window,cx));
        self.navigation.linked=Default::default();
        self.saved.sidebar=sidebar;
        self.selected=self.saved.sidebar.active.clone();
        self.section=Section::Code;
        self.composer.detach();
    }
    pub(super) fn navigate_saved(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub_side=self.navigation.linked.from_hub() && matches!(&action,
            Action::Related(_,musebench_platform::ordinary_profile::SavedRelationAction::Side{..}));
        let switching=hub_side || matches!(action,Action::Project(_)|Action::WelcomePrompt(..)|Action::ProjectPrompt(..)|Action::ProjectDraft(..)|Action::MainRequest(..)|Action::CreateChat(..)|Action::Task(..)|Action::RetryBrowse(_)|Action::Listed(_)|Action::Mobile(..));
        let reject_mobile=||{
            if let Action::Mobile(_,_,_,receipt)=&action{
                receipt.failed("Finish the current desktop operation before switching chats.");
            }
        };
        let busy=if switching {self.chat_selection_busy()} else {self.busy()};
        if busy || self.navigation.unknown || !self.allow_native_navigation(window, cx) {
            reject_mobile();
            return;
        }
        if self.local_cli.composing(window,cx){reject_mobile();self.status="Finish entering the text in the Muse session before switching chats.".into();cx.notify();return;}
        let owners=self.navigation_owners();
        let retained=!owners.is_empty();
        if retained && !switching {
            self.status="Finish the active chats before changing the project or chat library.".into();cx.notify();return;
        }
        self.navigation.organizer=None;
        if let Action::RetryBrowse(target) = &action {
            if self.selected.as_ref() != Some(target) || self.selected == self.saved.sidebar.active { return; }
        }
        let displayed_selection = self.selected.clone();
        let creating_chat = matches!(action, Action::WelcomePrompt(..) | Action::ProjectPrompt(..)
            | Action::ProjectDraft(..) | Action::CreateChat(..));
        let for_worker = action.clone();
        let reordering = matches!(&action, Action::Organize(r) if r.reorder_endpoints().is_some());
        let rebinding = matches!(&action, Action::ImportFolder(r) if r.is_rebind());
        let pages = reordering.then(|| ReorderPages::capture(&self.saved.sidebar));
        let profile = self.saved.profile.clone();
        let expected_profile=profile.clone();
        let expected_generation=self.saved.generation.clone();
        let previous = self.saved.sidebar.active.clone();
        // Selecting a project touches its newest chat. An expanded sidebar may
        // still hold the pre-selection timestamp. Only refresh a visible row.
        let listed_page = match &action {
            Action::Listed(row) => self.saved.sidebar.collections.pages().into_iter().find(|(section, _)|
                self.section_rows(section).iter().any(|r| r.id == row.id && r.project_id == row.project_id
                    && r.updated_at == row.updated_at)),
            _ => None,
        };
        let expected_selection=previous.clone();
        let defaults = self.appearance.review.as_ref().map(|r| r.value.chat_defaults.clone()).unwrap_or_default();
        self.loading = true;
        self.navigation.writing = true;
        self.navigation.switching_chat = switching || matches!(&action, Action::SearchOpen(_));
        self.navigation.creating_chat = creating_chat;
        self.navigation.sidebar_switch = match &action {
            Action::Listed(row) if self.section == Section::Code =>
                Some(sidebar_collections::SidebarSwitch::new(row)),
            _ => None,
        };
        if self.navigation.switching_chat {
            self.summary = None;
            self.chat_tools_expanded = false;
        }
        // The outgoing empty chat still owns the viewport until selection commits.
        if !self.navigation.switching_chat {
            self.status = "Updating the saved workspace…".into();
        }
        let read = cx.background_executor().spawn(async move {
            let p = previous.as_ref().map(|o| o.project_id.as_str());
            let t = previous.as_ref().and_then(|o| o.task_id.as_deref());
            // Creating a chat includes a checked source snapshot. Navigation
            // does not. Keep routine switching on its short read budget.
            let d = Instant::now() + Duration::from_secs(if creating_chat { 45 } else { 8 });
            let mut tutorial_result=None;
            let mut created=None;
            match for_worker {
                Action::Listed(row) => {
                    let select = |target: &musebench_platform::ordinary_profile::SidebarChat|
                        OrdinarySavedNavigation::select_listed_chat(profile.clone(), p, t, target, &owners, d);
                    match select(&row) {
                        Err(ColdComposerError::Stale) if listed_page.is_some() => {
                            let (section, start) = listed_page.ok_or(ColdComposerError::Stale)?;
                            let page = musebench_platform::ordinary_profile::SidebarCollection::containing(
                                profile.clone(), section, start, d).map_err(|_| ColdComposerError::Stale)?;
                            let fresh = page.rows.iter().find(|r| r.id == row.id && r.project_id == row.project_id
                                && r.title == row.title && r.project_name == row.project_name && r.pinned == row.pinned
                                && r.updated_at > row.updated_at).ok_or(ColdComposerError::Stale)?;
                            select(fresh)?;
                        }
                        result => result?,
                    }
                }
                Action::Mobile(project,task,updated,receipt)=>{
                    OrdinarySavedNavigation::select_from_companion(profile.clone(),p,t,&project,&task,&updated,&owners,&receipt,d)?;
                }
                Action::Organize(review)=>review.apply(p,t,Instant::now()+Duration::from_secs(60))?,
                Action::IntegrateReviewer(review)=>review.apply(p,t,Instant::now()+Duration::from_secs(20))?,
                Action::Project(to) => {
                    if retained {OrdinarySavedNavigation::select_retained(profile.clone(),p,t,&to,None,&owners,d)?;}
                    else {OrdinarySavedNavigation::select(profile.clone(), p, t, &to, None, d)?;}
                }
                Action::RetryBrowse(target) => {
                    if retained { OrdinarySavedNavigation::select_retained(profile.clone(),p,t,&target.project_id,target.task_id.as_deref(),&owners,d)?; }
                    else { OrdinarySavedNavigation::select(profile.clone(),p,t,&target.project_id,target.task_id.as_deref(),d)?; }
                }
                Action::Task(project, to) => {
                    if retained {OrdinarySavedNavigation::select_retained(profile.clone(),p,t,&project,Some(&to),&owners,d)?;}
                    else {OrdinarySavedNavigation::select(profile.clone(), p, t, &project, Some(&to), d)?;}
                }
                Action::RestoreManaged(review)=>{review.restore(Instant::now()+Duration::from_secs(60))?;}
                Action::ArchiveManaged(review)=>{review.archive(Instant::now()+Duration::from_secs(180))?;}
                Action::Managed(choice)=>{choice.open(d)?;}
                Action::ImportFolder(review)=>review.create(p,t,Instant::now()+Duration::from_secs(60))?,
                Action::WorkingCopy(review)=>{review.create(p,t,&defaults,Instant::now()+Duration::from_secs(90))?;}
                Action::CreateDemo=>{OrdinarySavedNavigation::create_demo(profile.clone(),p,t,d)?;}
                Action::CheckDemo(project,task)=>{
                    if p!=Some(project.as_str())||t!=Some(task.as_str()){return Err(ColdComposerError::Stale);}
                    let result=OrdinarySavedNavigation::tutorial_check(profile.clone(),&project,&task,d)?;
                    tutorial_result=Some(result.status);
                }
                Action::ApplyDemo(project,task)=>{
                    if p!=Some(project.as_str())||t!=Some(task.as_str()){return Err(ColdComposerError::Stale);}
                    OrdinarySavedNavigation::apply_demo(profile.clone(),&project,&task,d)?;
                }
                Action::CreateManaged(review)=>{review.create(Instant::now()+Duration::from_secs(90))?;}
                Action::Related(review,change)=>{
                    if !review.matches_active(p,t){return Err(ColdComposerError::Stale);}
                    if hub_side {
                        let musebench_platform::ordinary_profile::SavedRelationAction::Side{text}=change
                            else {return Err(ColdComposerError::Unsupported);};
                        let id=review.create_workspace_side(&text,&owners,d)?;
                        created=Some((review.project_id().to_owned(),id));
                    } else {review.create(&change,d)?;}
                }
                Action::CreateChat(project, text, disconnected_muse) => {
                    if p != Some(project.as_str()) {
                        return Err(ColdComposerError::Unsupported);
                    }
                    let id=OrdinarySavedNavigation::create_workspace_chat(
                        profile.clone(), p, t, &project, &text, disconnected_muse, &defaults, &owners, d,
                    )?;
                    created=Some((project,id));
                }
                Action::WelcomePrompt(None, _) => {
                    OrdinarySavedNavigation::create_project(profile.clone(), p, t, "Quick chats", "", "", d)?;
                }
                Action::WelcomePrompt(Some(project),text) | Action::ProjectPrompt(project,text)
                | Action::ProjectDraft(project,text) => {
                    // Create and switch in one transaction without staging the request on Home.
                    let id=OrdinarySavedNavigation::create_workspace_chat(
                        profile.clone(),p,t,&project,&text,true,&defaults,&owners,d,
                    )?;
                    created=Some((project,id));
                }
                Action::MainRequest(row,_)=>{
                    OrdinarySavedNavigation::select_listed_chat(profile.clone(),p,t,&row,&owners,d)?;
                }
                Action::SearchOpen(row)=>{
                    OrdinarySavedNavigation::select_reviewed_chat(profile.clone(),p,t,&row.project_id,&row.id,&row.updated_at,d)?;
                }
                Action::EditChat(row,change)=>{
                    OrdinarySavedNavigation::edit_chat(profile.clone(),p,t,&row.project_id,&row.id,&row.updated_at,change,d)?;
                }
                Action::CreateProject(name, goals, context) => {
                    OrdinarySavedNavigation::create_project(
                        profile.clone(),
                        p,
                        t,
                        &name,
                        &goals,
                        &context,
                        d,
                    )?;
                }
            }
            let rows =
                OrdinaryWorker::read_bootstrap_sidebar(profile.clone(), Instant::now() + READ_BUDGET)
                    .ok()
                    .flatten()
                    .ok_or(ColdComposerError::Unknown)?;
            let mut sidebar = serde_json::from_value::<Sidebar>(rows).map_err(|_| ColdComposerError::Unknown)?;
            if let Some((project,id))=created {
                if !sidebar.active.as_ref().is_some_and(|a|a.project_id==project && a.task_id.as_ref()==Some(&id)) {
                    return Err(ColdComposerError::Unknown);
                }
            }
            if rebinding && sidebar.active != previous { return Err(ColdComposerError::Unknown); }
            if let Some(pages) = pages {
                if sidebar.active != previous { return Err(ColdComposerError::Unknown); }
                pages.refresh(profile, &mut sidebar).ok_or(ColdComposerError::Unknown)?;
            }
            Ok((sidebar, tutorial_result))
        });
        cx.spawn_in(window,async move|this,cx|{
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            while crate::ordinary_startup_view::local_cli::private_window::chat_enter::holding_capture() {
                cx.background_executor().timer(std::time::Duration::from_millis(15)).await;
            }
            let (result,tutorial_result)=match read.await {
                Ok((rows,checked))=>(Ok(rows),checked),
                Err(error)=>(Err(error),None),
            };
            let _=this.update_in(cx,|this,window,cx|{
                if !Arc::ptr_eq(&expected_profile,&this.saved.profile) || this.saved.generation!=expected_generation
                    || this.selected != displayed_selection || this.saved.sidebar.active!=expected_selection {
                    cx.notify();return;
                }
                this.loading=false;this.navigation.writing=false;
                this.navigation.switching_chat=false;
                if result.is_err() { this.navigation.sidebar_switch = None; }
                this.navigation.creating_chat=false;
                let result = match (&action, result) {
                    (Action::RetryBrowse(target), Ok(sidebar)) if !retry_browse_confirmed(target, sidebar.active.as_ref()) => Err(ColdComposerError::Unknown),
                    (Action::Organize(_), Ok(sidebar)) if reordering
                        && (sidebar.active != this.selected || sidebar.active != this.saved.sidebar.active
                            || sidebar.active_project_root != this.saved.sidebar.active_project_root) =>
                        Err(ColdComposerError::Unknown),
                    (Action::IntegrateReviewer(review), Ok(sidebar)) if sidebar.active.as_ref()
                        .is_none_or(|s| !review.matches_parent(Some(&s.project_id), s.task_id.as_deref())) =>
                        Err(ColdComposerError::Unknown),
                    (_, result) => result,
                };
                if let Action::Mobile(project,task,_,receipt)=&action {
                    match &result {
                        Ok(sidebar) if sidebar.active.as_ref().is_some_and(|a|a.project_id==*project && a.task_id.as_ref()==Some(task))=>receipt.completed(),
                        Ok(_)|Err(ColdComposerError::Unknown)=>receipt.unknown(),
                        Err(_)=>receipt.failed("The saved chat or device changed. Select it again."),
                    }
                }
                match result{
                    Ok(sidebar) if reordering => {
                        this.saved.sidebar = sidebar;
                        this.status = "Sidebar order saved.".into();
                    }
                    Ok(sidebar)=>{
                        let mut sidebar = sidebar;
                        // Opening a verified search hit changes selection just like clicking
                        // its sidebar row. Keep settled, visible groups and their pages.
                        if matches!(&action,Action::Project(_)|Action::Task(..)|Action::Listed(_)|Action::SearchOpen(_)) {
                            let collection = &mut this.saved.sidebar.collections;
                            if collection.settled() && collection.pages().into_iter().all(|(section,_)| {
                                match section {
                                    musebench_platform::ordinary_profile::SidebarSection::Chats(id) =>
                                        sidebar.projects.iter().any(|p|p.id==id),
                                    _ => true,
                                }
                            }) {
                                sidebar.collections = std::mem::take(collection);
                            }
                        }
                        if switching || matches!(&action,Action::SearchOpen(_)|Action::CreateDemo) {
                            this.navigation.form=Form::Closed;
                            this.welcome_open=false;
                        }
                        let pinned_in_hub = match &action {
                            Action::EditChat(row,musebench_platform::ordinary_profile::SavedChatChange::Pin(_))
                                if this.section==Section::Overview && this.overview.project==row.project_id
                                => Some(row.project_id.clone()),
                            _=>None,
                        };
                        let keep_files = this.section==Section::Overview && this.overview.tab==overview::HubTab::Files
                            && matches!(&action,Action::Project(id) if id==&this.overview.project);
                        if this.navigation.linked.from_hub() {
                            if let Action::Related(source,musebench_platform::ordinary_profile::SavedRelationAction::Side{text})=&action {
                                this.clear_hub_request(source.project_id(),text,window,cx);
                            }
                        }
                        this.install_project_selection(sidebar,window,cx);
                        this.overview.handoff = match &action {
                            Action::MainRequest(row,request)=>Some((row.project_id.clone(),row.id.clone(),request.clone())),
                            _=>None,
                        };
                        let reveal_search = matches!(action, Action::SearchOpen(_)) && !this.projects_collapsed;
                        if (reveal_search || creating_chat || matches!(action,Action::CreateDemo))
                            && this.saved.inputs.worker().is_none() {
                            this.reveal_selected_chat(window,cx);
                        }
                        if !matches!(action,Action::EditChat(..)){this.messages.clear();this.before=None;}
                        this.status="Saved workspace updated.".into();
                        match &action{
                            Action::IntegrateReviewer(_) => this.status="Findings copied to the parent draft. Review them before sending.".into(),
                            Action::Organize(review)=>this.status=if review.destination().is_some(){
                                "Chat moved. Review changes now starts from the destination folder.".into()
                            }else{"Sidebar order saved.".into()},
                            Action::ProjectDraft(project,text) if !text.is_empty()=>{
                                this.clear_hub_request(project,text,window,cx);
                            }
                            Action::WelcomePrompt(None, text) => {
                                this.remember_quick_project();
                                this.welcome_open = true;
                                if let Some(owner) = this.selected.as_ref().filter(|_|
                                    !text.is_empty() && this.navigation.request.read(cx).value().trim() == text) {
                                    this.navigate_saved(Action::WelcomePrompt(Some(owner.project_id.clone()), text.clone()), window, cx);
                                    cx.notify();
                                    return;
                                }
                            }
                            Action::ProjectPrompt(project, text) | Action::WelcomePrompt(Some(project), text) => {
                                let unchanged = if matches!(action, Action::ProjectPrompt(..)) {
                                    let matches = this.hub_request_matches(project, text, cx);
                                    if matches { this.clear_hub_request(project, text, window, cx); }
                                    matches
                                } else {
                                    let matches = this.navigation.request.read(cx).value().trim() == text;
                                    if matches {
                                        this.navigation.request.update(cx, |field,cx| field.set_value("",window,cx));
                                    }
                                    this.destinations.welcome.reset_choice();
                                    matches
                                };
                                this.focus_new_chat = this.selected.clone();
                                if unchanged && !text.is_empty() {
                                    if let Some(owner) = this.selected.as_ref().filter(|s|
                                        s.project_id == *project && s.task_id.is_some()) {
                                        this.composer.arm_first_send(owner, text, &this.saved.profile);
                                    }
                                }
                            }
                            Action::CreateDemo=>this.navigation.form=Form::Closed,
                            Action::ImportFolder(review)=>{
                                this.navigation.form=Form::Closed;
                                if !review.is_rebind() {
                                    this.welcome_open=true;
                                }
                                this.status=if review.is_rebind(){
                                    "Rebound the detached project to its reviewed private copy. Existing chats are retained."
                                }else{
                                    "Imported a private project copy. New chats use the copy. The original folder is unchanged."
                                }.into();
                            }
                            Action::CheckDemo(..)=>this.status=if tutorial_result.as_deref()==Some("passed"){
                                "Tutorial check passed. Open the project preview to inspect and save this revision.".into()
                            } else {
                                "The tutorial check failed. Review the filter controls and apply the tutorial change.".into()
                            },
                            Action::CreateProject(..)=>{
                                for input in [&this.navigation.name,&this.navigation.goals,&this.navigation.context]{input.update(cx,|v,cx|v.set_value("",window,cx));}
                                this.navigation.form=Form::Closed;
                                this.welcome_open=true;
                            }
                            Action::CreateChat(_,text,_)=>{
                                this.focus_new_chat = this.selected.clone();
                                if !text.is_empty() && this.navigation.request.read(cx).value().trim()==text {
                                    this.navigation.request.update(cx,|v,cx|v.set_value("",window,cx));
                                }
                                this.navigation.form=Form::Closed;
                                this.destinations.welcome.reset_choice();
                            }
                            _=>{}
                        }
                        if matches!(action,Action::EditChat(..)) {
                            this.prompt_queue.dismiss();
                            if let Some(project)=pinned_in_hub {
                                this.show_selected_hub(project,window,cx);
                            } else {this.search_project_chats(window,cx);}
                        } else {
                            this.prompt_queue.dismiss();
                            this.chat_library.dismiss();
                            let hub = matches!(action,Action::Project(_)) ||
                                (matches!(action,Action::CreateProject(..)) && !this.navigation.creation_open()) ||
                                matches!(&action,Action::ImportFolder(review) if !review.is_rebind());
                            if hub && this.saved.inputs.worker().is_none() {
                                if let Some(owner) = this.selected.clone() {
                                    this.welcome_open = false;
                                    this.show_selected_hub(owner.project_id, window, cx);
                                    if keep_files {this.overview.tab=overview::HubTab::Files;}
                                }
                            } else {
                                let anchor=match &action{Action::SearchOpen(row)=>row.message_id.clone(),_=>None};
                                this.read_history_at(false,anchor,window,cx);
                            }
                        }
                    }
                    Err(ColdComposerError::Unsupported) if retained=>{this.status="The active chats or destination could not be verified. Review the current chats before switching.".into();},
                    Err(ColdComposerError::Unsupported)=>match action{
                        Action::ImportFolder(review)=>this.status=if review.is_rebind(){
                            "The detached project could not be rebound safely. Review the project and source files again."
                        }else{"The selected files could not be copied safely. Check file sizes, names and permissions."}.into(),
                        Action::WorkingCopy(_)=>this.status="Could not copy this project. Review the folder and finish any active sessions first.".into(),
                        Action::CheckDemo(..)=>this.status="The saved tutorial or its files could not be verified. Refresh and inspect the project.".into(),
                        Action::ApplyDemo(..)=>this.status="Approve the tutorial plan first and verify the original sample is unchanged.".into(),
                        Action::Project(id)=>this.browse_project_read_only(id,None,window,cx),
                        Action::SearchOpen(row)=>this.browse_project_read_only(row.project_id,Some((row.id,row.message_id)),window,cx),
                        Action::Task(_,id)=>this.browse_task_read_only(id,window,cx),
                        Action::RetryBrowse(_)=>this.status="The saved selection still cannot be verified. The displayed chat remains read-only.".into(),
                        Action::Listed(row)=>this.browse_project_read_only(row.project_id,Some((row.id,None)),window,cx),
                        Action::Managed(_)|Action::CreateManaged(_)|Action::ArchiveManaged(_)|Action::RestoreManaged(_)=>this.status="This managed checkout is unavailable. Inspect the project’s worktrees again.".into(),
                        Action::EditChat(..)=>this.status="This version cannot edit this saved chat.".into(),
                        Action::Mobile(..)=>this.status="The companion could not select this chat. Check the project and any active chats.".into(),
                        Action::IntegrateReviewer(_)=>this.status="Check that the reviewer finished, the files are unchanged, and the parent draft is empty.".into(),
                        Action::Organize(_)=>this.status="The move could not be verified. Check the folders and finish active work before trying again.".into(),
                        _ if creating_chat=>this.status="Couldn’t verify the project files. Your draft is safe. Check the folder and try again.".into(),
                        _=>this.status="Couldn’t create this project. Check the folder and try again.".into(),
                    },
                    Err(ColdComposerError::Stale)=>{
                        this.status="The saved project or chat changed. Reopen the workspace to review the current selection.".into();
                    }
                    Err(ColdComposerError::Unknown)=>{
                        this.navigation.unknown=true;
                        if !matches!(action, Action::RetryBrowse(_)) { this.selected=this.saved.sidebar.active.clone(); }
                        this.status="The result is uncertain. Reopen the workspace to check the project and chat list.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn render_saved_navigation(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let disabled = busy || self.navigation.unknown;
        if let Some(review)=&self.navigation.folder_review {
            return self.import_folder_controls(review,disabled,cx);
        }
        let mut bar = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("ordinary.native.new-project")
                        .label("New project")
                        .on_activate(
                            disabled,
                            cx.listener(|this, _, _, cx| {
                                this.navigation.form = Form::Project;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.native.new-chat")
                        .label("New chat")
                        .on_activate(
                            disabled || self.selected.is_none(),
                            cx.listener(|this, _, w, cx| {
                                this.navigation.show_new_chat(w, cx);
                                cx.notify();
                            }),
                        ),
                ),
        );
        if self.section==Section::Code {
            let belongs=self.navigation.recent_chats.belongs(&self.saved.profile,&self.saved.generation);
            let expanded=belongs && self.navigation.recent_chats.open;
            let epoch=self.navigation.recent_chats.epoch;
            let toggle_profile=Arc::downgrade(&self.saved.profile);let toggle_generation=self.saved.generation.clone();
            let mut recent=div().id("ordinary.recent-chats.region").role(Role::Group)
                .aria_label("Recent chats in this window").track_focus(&self.navigation.recent_focus)
                .flex().flex_col().gap_1();
            recent=recent.child(Button::new("ordinary.recent-chats.toggle").track_focus(&self.navigation.recent_toggle)
                .label(if expanded {"Hide recent chats"} else {"Recent chats in this window"})
                .on_activate(disabled,cx.listener(move|view,_,w,cx| {
                    if recent_input_composing(view,w,cx) || !toggle_profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) || view.saved.generation!=toggle_generation
                        || view.navigation.recent_chats.epoch!=epoch || (view.navigation.recent_chats.belongs(&view.saved.profile,&view.saved.generation) && view.navigation.recent_chats.open)!=expanded {return;}
                    if !view.navigation.recent_chats.belongs(&view.saved.profile,&view.saved.generation) {
                        view.navigation.recent_chats.remember(&view.saved.profile,&view.saved.generation,None);
                    }
                    if expanded { view.close_recent_shortcut(w,cx,false); return; }
                    view.navigation.recent_return = None;
                    view.navigation.recent_chats.open=true;
                    view.navigation.recent_chats.epoch=view.navigation.recent_chats.epoch.wrapping_add(1);cx.notify();
                })));
            if expanded {
                recent=recent.child("Recent chats are kept only in this window. Titles appear only while the current sidebar verifies them. Tab to a chat and activate it. Escape closes this list and returns focus when possible.");
                if self.navigation.recent_chats.entries.is_empty() {
                    recent=recent.child("No recent chats in this window. Open a saved chat to add it here.");
                }
                let mut unavailable=false;
                for target in &self.navigation.recent_chats.entries {
                    let title=recent_verified_title(target,self.saved.sidebar.known_tasks().map(|row|(row.project_id.as_str(),row.id.as_str(),row.title.as_str()))).map(str::to_owned);
                    let Some(title)=title else {unavailable=true;continue};
                    let target=target.clone();let profile=Arc::downgrade(&self.saved.profile);
                    let generation=self.saved.generation.clone();let selected=self.selected.clone();
                    let current=self.selected.as_ref()==Some(&target);
                    let Some(task)=target.task_id.clone() else {continue};
                    let expected_title=title.clone();
                    recent=recent.child(Button::new(SharedString::from(recent_control_id(&target)))
                        .label(format!("{}{}",title,if current {" · current"} else {""}))
                        .on_activate(disabled || current,cx.listener(move|view,_,w,cx| {
                            if recent_input_composing(view,w,cx) || !profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) || view.saved.generation!=generation
                                || view.navigation.recent_chats.epoch!=epoch || view.selected!=selected || !view.navigation.recent_chats.open
                                || !view.navigation.recent_chats.belongs(&view.saved.profile,&generation)
                                || !view.navigation.recent_chats.entries.contains(&target)
                                || recent_verified_title(&target,view.saved.sidebar.known_tasks().map(|row|(row.project_id.as_str(),row.id.as_str(),row.title.as_str())))!=Some(expected_title.as_str()) {return;}
                            view.navigate_saved(Action::Task(target.project_id.clone(),task.clone()),w,cx);
                        })));
                }
                if unavailable {
                    let find_profile=Arc::downgrade(&self.saved.profile);let find_generation=self.saved.generation.clone();
                    recent=recent.child("Some recent chats are not in the current sidebar. Find them in the saved chat library.")
                        .child(Button::new("ordinary.recent-chats.find").label("Open saved chat library")
                            .on_activate(disabled,cx.listener(move|view,_,w,cx| {
                                if !recent_input_composing(view,w,cx) && find_profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) && view.saved.generation==find_generation
                                    && view.navigation.recent_chats.epoch==epoch && view.navigation.recent_chats.open {view.search_project_chats(w,cx);}
                            })));
                }
                if !self.navigation.recent_chats.entries.is_empty() {
                    let clear_profile=Arc::downgrade(&self.saved.profile);let clear_generation=self.saved.generation.clone();
                    recent=recent.child(Button::new("ordinary.recent-chats.clear").label("Clear recent chats")
                        .on_activate(disabled,cx.listener(move|view,_,w,cx| {
                            if recent_input_composing(view,w,cx) || view.navigation.recent_chats.epoch!=epoch || !clear_profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) || view.saved.generation!=clear_generation
                                || !view.navigation.recent_chats.open || !view.navigation.recent_chats.belongs(&view.saved.profile,&clear_generation) {return;}
                            view.navigation.recent_chats.entries.clear();view.navigation.recent_chats.epoch=view.navigation.recent_chats.epoch.wrapping_add(1);cx.notify();
                        })));
                }
            }
            bar=bar.child(recent);
        }
        if self.section == Section::Code && self.selected != self.saved.sidebar.active {
            if let Some(target) = self.selected.as_ref() {
                let displayed = target.clone(); let prior = self.saved.sidebar.active.clone();
                let generation = self.saved.generation.clone(); let profile = Arc::downgrade(&self.saved.profile);
                let task = target.task_id.as_deref().unwrap_or("no chat");
                let active = self.saved.sidebar.active.as_ref().map(|s| format!("project {} · chat {}", s.project_id,
                    s.task_id.as_deref().unwrap_or("none"))).unwrap_or_else(|| "none".into());
                bar = bar.child(div().id("ordinary.browse.readonly-status").role(Role::Status).child(format!(
                    "Read-only view: project {} · chat {}. Retained active owner: {}. Sending is unavailable for this read-only view until selection is verified.",
                    target.project_id, task, active)))
                    .child(Button::new("ordinary.browse.retry-selection").label("Retry selecting displayed chat")
                        .on_activate(disabled, cx.listener(move |view, _, w, cx| {
                            if !w.is_visible() || !w.is_window_active() || recent_input_composing(view,w,cx)
                                || !retry_browse_current(&profile, &view.saved.profile, &generation, &view.saved.generation,
                                    &displayed, view.selected.as_ref(), prior.as_ref(), view.saved.sidebar.active.as_ref()) { return; }
                            view.navigate_saved(Action::RetryBrowse(displayed.clone()), w, cx);
                        })));
            }
        }
        bar = bar
            .child(self.task_root_controls(disabled,cx))
            .child(self.working_copy_controls(disabled,cx))
            .child(self.project_check_controls(disabled,cx)).child(self.managed_worktree_controls(disabled,cx)).child(self.saved_relation_controls(disabled,cx));
        #[cfg(feature="standalone")]
        if self.section==Section::Code && self.navigation.form==Form::Closed
            && self.selected.is_some() && self.selected==self.saved.sidebar.active
            && self.navigation.copy_review.is_none() {
            let owner = self.selected.clone().unwrap();
            let generation = self.saved.generation.clone();
            let profile = self.saved.profile.clone();
            let ready = self.navigation.rebind_ready.as_ref().is_some_and(|(owner,generation,profile)|
                self.selected.as_ref()==Some(owner) && self.saved.generation==*generation
                    && Arc::ptr_eq(profile,&self.saved.profile));
            if ready {
                bar=bar.child("Review a source folder for a private copy while keeping this project's chats and drafts.")
                    .child(Button::new("ordinary.project.rebind-detached")
                    .label("Reauthorize source for this migrated project…")
                    .on_activate(disabled || !self.navigation_owners().is_empty() || self.temporary_chat.busy(),
                        cx.listener(move |v,_,w,cx| {
                            if rebind_control_current(&owner,&generation,&profile,v.selected.as_ref(),
                                v.saved.sidebar.active.as_ref(),&v.saved.generation,&v.saved.profile)
                                && v.navigation.rebind_ready.as_ref().is_some_and(|(o,g,p)|
                                    o == &owner && g == &generation && Arc::ptr_eq(p,&profile)) {
                                v.begin_rebind_project(true,w,cx);
                            }
                        })));
            } else {
                bar=bar.child(Button::new("ordinary.project.rebind-check")
                    .label("Check migrated project source options")
                    .on_activate(disabled || !self.navigation_owners().is_empty() || self.temporary_chat.busy(),
                        cx.listener(move |v,_,w,cx| {
                            if rebind_control_current(&owner,&generation,&profile,v.selected.as_ref(),
                                v.saved.sidebar.active.as_ref(),&v.saved.generation,&v.saved.profile) {
                                v.begin_rebind_project(false,w,cx);
                            }
                        })));
            }
        }
        bar=bar.child(self.demo_controls(disabled, self.navigation.form == Form::Project, cx));
        self.creation_fields(bar,busy,cx)
    }

    pub(super) fn render_creation_page(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let project = self.navigation.form == Form::Project;
        let name = self.selected.as_ref().and_then(|s|
            self.saved.sidebar.projects.iter().find(|p|p.id==s.project_id))
            .map(|p|p.name.clone()).unwrap_or_else(||"Selected project".into());
        let review = self.navigation.folder_review.as_ref();
        let panel = if let Some(review) = review {
            div().flex().flex_col().w_full().max_w(px(620.)).gap_3().py_6()
                .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).child("Review folder"))
                .child(self.import_folder_controls(review, busy, cx))
        } else if project {
            let card = div().w_full().max_w(px(510.)).mt_8().mb_5().p_5()
                .flex().flex_col().gap_3().rounded(px(16.)).shadow_lg()
                .border_1().border_color(cx.theme().border).bg(cx.theme().popover)
                .child(div().flex().items_center().justify_between().gap_2()
                    .child(div().id("ordinary.project.heading").role(Role::Heading)
                        .text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("Create project"))
                    .child(Button::new("ordinary.project.close").ghost().icon(ShellIcon::X)
                        .accessibility_label("Close project form").tooltip("Close project form")
                        .on_activate(busy, cx.listener(|v, _, w, cx| v.dismiss_project_form(w, cx)))));
            let mut card = self.creation_fields(card, busy, cx);
            if self.navigation.project_details {
                card = card.child(div().border_t_1().border_color(cx.theme().border).pt_3()
                    .text_sm().text_color(cx.theme().muted_foreground)
                    .child(self.demo_controls(busy, true, cx)));
            }
            card
        } else {
            let panel = div().flex().flex_col().w_full().max_w(px(550.)).gap_3().mt_8().p_5()
                .rounded(px(16.)).shadow_lg().border_1().border_color(cx.theme().border).bg(cx.theme().popover)
                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("New chat"))
                .child(div().text_color(cx.theme().muted_foreground)
                    .child(format!("{name}  ·  Review your draft before sending. Muse starts offline.")));
            self.creation_fields(panel, busy, cx)
        };
        div().id("ordinary.creation.page").flex_1().min_h_0().w_full()
            .track_focus(&self.keyboard.tools).overflow_y_scroll()
            .child(div().flex().justify_center().px_5().w_full().child(panel))
    }

    fn dismiss_project_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.form != Form::Project || self.busy() || self.closing
            || !self.navigation.leave_creation(w, cx) { return; }
        if self.welcome_open || self.selected.is_none() {
            self.navigation.request.read(cx).focus_handle(cx).focus(w, cx);
        } else {
            self.keyboard.sidebar.focus(w, cx);
        }
        cx.notify();
    }

    fn creation_fields(&self, mut bar: Div, busy: bool, cx: &mut Context<Self>) -> Div {
        let disabled = busy || self.navigation.unknown;
        match self.navigation.form {
            Form::Closed => return bar,
            Form::Project => {
                let n = self.navigation.name.read(cx).value().trim().to_string();
                let g = self.navigation.goals.read(cx).value().trim().to_string();
                let c = self.navigation.context.read(cx).value().trim().to_string();
                let expanded = self.navigation.project_details;
                let mut source = div().flex().flex_col().items_center().justify_center().gap_2()
                    .px_3().py_4().rounded_lg().border_1().border_color(cx.theme().border)
                    .bg(cx.theme().muted).text_size(px(13.));
                #[cfg(feature = "standalone")]
                {
                    source = source
                        .child(Button::new("ordinary.project.copy-folder").icon(ShellIcon::FolderPlus)
                            .label("Choose folder…").tooltip("Review a private copy up to 16 MiB. Originals stay in place.")
                            .on_activate(disabled, cx.listener(|v, _, w, cx| {
                                if v.navigation.form == Form::Project && !v.navigation.creation_composing(w, cx) {
                                    v.pick_project_source(false, true, w, cx);
                                }
                            })));
                }
                #[cfg(not(feature = "standalone"))]
                {
                    source = source.child("Open an existing project in this profile")
                        .child(Button::new("ordinary.project.open-folder").icon(ShellIcon::FolderOpen)
                            .label("Choose folder…")
                            .on_activate(disabled, cx.listener(|v, _, w, cx| v.pick_project_input(false, w, cx))));
                }
                let details_label = if expanded { "Hide options" }
                    else if !g.is_empty() || !c.is_empty() { "More options · Details added" }
                    else { "More options" };
                bar = bar.child(Input::new(&self.navigation.name)
                        .prefix(gpui_kit::component::Icon::new(ShellIcon::Folder).size(px(16.)))
                        .aria_label("New project name").disabled(disabled))
                    .child(div().flex().flex_col().gap_2().mt_1()
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("Source folder (optional)"))
                        .child(source))
                    .child(div().flex().child(Button::new("ordinary.project.details").ghost()
                        .icon(if expanded { ShellIcon::ChevronDown } else { ShellIcon::ChevronRight })
                        .label(details_label)
                        .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                            if v.navigation.form != Form::Project || v.navigation.project_details != expanded
                                || v.navigation.folder_review.is_some() || v.busy() || v.closing
                                || v.navigation.creation_composing(w, cx) { return; }
                            v.navigation.project_details = !expanded;
                            cx.notify();
                        }))));
                if expanded {
                    bar = bar.child(Input::new(&self.navigation.goals).aria_label("Project goals").disabled(disabled))
                        .child(Input::new(&self.navigation.context).aria_label("Project context").disabled(disabled))
                        .child(Button::new("ordinary.project.attach-context").ghost().icon(ShellIcon::Plus)
                            .label("Attach a text or Markdown file…")
                            .on_activate(disabled, cx.listener(|v, _, w, cx| v.pick_project_input(true, w, cx))));
                    #[cfg(feature = "standalone")]
                    {
                        bar = bar.child(Button::new("ordinary.project.open-folder").ghost().icon(ShellIcon::FolderOpen)
                            .label("Open an existing folder in this profile…")
                            .on_activate(disabled, cx.listener(|v, _, w, cx| {
                                if v.navigation.form == Form::Project && !v.navigation.creation_composing(w, cx) {
                                    v.pick_project_input(false, w, cx);
                                }
                            })));
                    }
                }
                let create = Button::new("ordinary.project.create").primary().label("Create project")
                    .on_activate(disabled || n.is_empty(), cx.listener(move |this, _, w, cx| {
                        if this.navigation.form != Form::Project
                            || this.navigation.folder_review.is_some() || this.closing
                            || this.navigation.creation_composing(w, cx)
                            || this.navigation.name.read(cx).value().trim() != n
                            || this.navigation.goals.read(cx).value().trim() != g
                            || this.navigation.context.read(cx).value().trim() != c { return; }
                        this.navigation.project_details = false;
                        this.navigate_saved(Action::CreateProject(n.clone(), g.clone(), c.clone()), w, cx);
                    }));
                return bar.child(div().flex().items_center().justify_end().flex_wrap().gap_2().pt_2()
                    .child(Button::new("ordinary.native.dismiss-create").ghost().label("Cancel")
                        .on_activate(busy, cx.listener(|v, _, w, cx| v.dismiss_project_form(w, cx))))
                    .child(create));
            }
            Form::Chat => {
                let draft = self.navigation.request.read(cx).value();
                let too_long = draft.encode_utf16().count() > 12_000;
                let text = draft.trim().to_string();
                if too_long {
                    bar = bar.child("Shorten the request to 12,000 UTF-16 units before creating a chat.");
                }
                let project = self.selected.as_ref().map(|o| o.project_id.clone());
                bar = bar.child(
                    Textarea::new(&self.navigation.request)
                        .aria_label("New chat request")
                        .disabled(disabled),
                );
                let mut choices = div().flex().items_center().flex_wrap().justify_end().gap_2();
                for (id, label, muse) in [
                    ("ordinary.task.create", "Create manual chat", false),
                    (
                        "ordinary.task.create.offline-muse",
                        "Create Muse chat",
                        true,
                    ),
                ] {
                    let project = project.clone();
                    let text = text.clone();
                    let button = Button::new(id).label(label);
                    let button = if muse {button.primary()} else {button};
                    choices = choices.child(button.on_activate(
                        disabled || too_long || text.is_empty() || project.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            if let Some(id) = &project {
                                if this.navigation.form != Form::Chat
                                    || this.navigation.creation_composing(w,cx)
                                    || this.navigation.request.read(cx).value().trim() != text
                                    || this.selected.as_ref().map(|s| &s.project_id) != Some(id)
                                    || this.selected != this.saved.sidebar.active { return; }
                                this.navigate_saved(
                                    Action::CreateChat(id.clone(), text.clone(), muse),
                                    w,
                                    cx,
                                );
                            }
                        }),
                    ));
                }
                let cancel = Button::new("ordinary.native.dismiss-create").ghost()
                .label("Cancel")
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| {
                        if this.navigation.leave_creation(w,cx) {
                            if this.welcome_open || this.selected.is_none() {
                                this.navigation.request.read(cx).focus_handle(cx).focus(w,cx);
                            }
                            cx.notify();
                        }
                    }),
                );
                return bar.child(div().flex().flex_wrap().items_center().justify_between().gap_2().child(cancel).child(choices));
            }
        }
    }
}

include!("ordinary_startup_task_roots.rs");
include!("ordinary_startup_managed_worktrees.rs");
include!("ordinary_startup_managed_setup.rs");

include!("ordinary_startup_project_checks.rs");
