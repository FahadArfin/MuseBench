//! Local package management. The picker owns every source path. The CLI
//! selections used for validation and for the final change are independent.
use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::{
    ordinary_profile::{PluginChange, PreparedPlugin},
    windows_services::VerifiedMuseExecutable,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{HANDLE, HWND},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetFileInformationByHandle,
    },
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    },
    UI::{
        Shell::{
            FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS,
            FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
        },
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible},
    },
};

fn hwnd(w: &Window) -> Option<isize> {
    let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(w).ok()?.as_raw() else { return None };
    Some(h.hwnd.get())
}

fn foreground(owner: isize) -> bool {
    let handle = HWND(owner as _);
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(handle, Some(&mut pid)) != 0 && pid == std::process::id()
            && IsWindow(Some(handle)).as_bool() && IsWindowVisible(handle).as_bool()
            && GetForegroundWindow() == handle
    }
}

fn interactive(w: &Window, owner: isize) -> bool {
    w.is_window_active() && w.is_visible() && hwnd(w) == Some(owner)
        && foreground(owner) && !shortcuts::native_composition()
}

// Keep every directory from the local volume root through the chosen folder
// open without delete sharing. Reject junctions, symlinks and remapped paths.
struct Folder {
    path: PathBuf,
    pins: Vec<File>,
}

#[derive(Clone, Copy)]
enum FolderError { Picker, Focus, InvalidFolder }
impl FolderError {
    fn notice(self) -> &'static str {
        match self {
            Self::Picker => "Windows could not open or read the folder picker. Try again.",
            Self::Focus => "The window lost focus before folder selection. Return to MuseBench and try again.",
            Self::InvalidFolder => "Could not verify this local folder. Choose a folder without links on a fixed drive.",
        }
    }
}
impl Folder {
    fn open(path: &Path) -> Option<File> {
        OpenOptions::new().read(true).access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path).ok()
    }

    fn identity(file: &File) -> Option<(u32, u32, u32)> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).ok()?; }
        if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)
            != FILE_ATTRIBUTE_DIRECTORY.0 || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
        {
            return None;
        }
        Some((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
    }

    fn current(&self) -> bool {
        self.path.ancestors().zip(self.pins.iter().rev()).all(|(path, held)| {
            let Some(identity) = Self::identity(held) else { return false };
            Self::open(path).as_ref().and_then(Self::identity) == Some(identity)
        })
    }

    // Only the STA worker constructs this grant. Never accept a path through
    // an input field, a saved setting, or a desktop automation request.
    fn choose(owner: isize) -> Result<Option<Self>, FolderError> {
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) { unsafe { CoUninitialize() } }
        }
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|_| FolderError::Picker)?; }
        let _com = Com;
        let dialog: IFileOpenDialog = unsafe {
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|_| FolderError::Picker)?
        };
        let source = unsafe {
            dialog.SetTitle(windows::core::w!("Choose a local plugin folder to validate")).map_err(|_| FolderError::Picker)?;
            dialog.SetOkButtonLabel(windows::core::w!("Choose plugin folder")).map_err(|_| FolderError::Picker)?;
            dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS | FOS_DONTADDTORECENT).map_err(|_| FolderError::Picker)?;
            if !foreground(owner) { return Err(FolderError::Focus); }
            if let Err(e) = dialog.Show(Some(HWND(owner as _))) {
                return if e.code().0 as u32 == 0x800704c7 { Ok(None) } else { Err(FolderError::Picker) };
            }
            let selected = dialog.GetResult().and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH))
                .map_err(|_| FolderError::Picker)?;
            let text = selected.to_string();
            CoTaskMemFree(Some(selected.0.cast()));
            text.map_err(|_| FolderError::Picker)?
        };
        if source.len() <= 3 || !source.as_bytes()[0].is_ascii_alphabetic()
            || source.as_bytes().get(1..3) != Some(b":\\")
            || source[3..].split('\\').any(|part| part.is_empty() || part.contains(['/', ':'])
                || part.ends_with(['.', ' ']))
            || source.chars().any(|c| c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        {
            return Err(FolderError::InvalidFolder);
        }
        let drive = [u16::from(source.as_bytes()[0]), 58, 92, 0];
        if unsafe { GetDriveTypeW(windows::core::PCWSTR(drive.as_ptr())) } != 3 { return Err(FolderError::InvalidFolder); }
        let path = PathBuf::from(source);
        let parents: Vec<_> = path.ancestors().collect();
        let mut pins = Vec::with_capacity(parents.len());
        for parent in parents.into_iter().rev() {
            let pin = Self::open(parent).ok_or(FolderError::InvalidFolder)?;
            Self::identity(&pin).ok_or(FolderError::InvalidFolder)?;
            pins.push(pin);
        }
        let folder = Self { path, pins };
        if !folder.current() { return Err(FolderError::InvalidFolder); }
        Ok(Some(folder))
    }
}

#[derive(Clone)]
enum Action {
    Install,
    Enable(String),
    Disable(String),
    Remove(String, bool),
}

impl Action {
    fn verb(&self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Enable(_) => "Enable",
            Self::Disable(_) => "Disable",
            Self::Remove(..) => "Remove",
        }
    }

    fn package(&self) -> Option<(&str, bool)> {
        match self {
            Self::Install => None,
            Self::Enable(id) => Some((id, false)),
            Self::Disable(id) => Some((id, true)),
            Self::Remove(id, enabled) => Some((id, *enabled)),
        }
    }

    fn change(&self, folder: Option<&Folder>) -> Option<PluginChange> {
        Some(match self {
            Self::Install => PluginChange::Install(folder?.path.clone()),
            Self::Enable(id) => PluginChange::Enable(id.clone()),
            Self::Disable(id) => PluginChange::Disable(id.clone()),
            Self::Remove(id, _) => PluginChange::Remove(id.clone()),
        })
    }

    fn effect(&self) -> &'static str {
        match self {
            Self::Install => "Copy this new package into the profile. Muse CLI determines whether it starts enabled. Existing packages cannot be replaced.",
            Self::Enable(_) => "Enable this installed package for future sessions across the profile.",
            Self::Disable(_) => "Disable this package for future sessions. Its installed files remain.",
            Self::Remove(..) => "Remove this package from the profile. To use it again you will need to install it again.",
        }
    }
}

#[derive(Clone)]
struct Scope {
    selected: Option<Selection>,
    root: Option<String>,
    generation: String,
    attempt: u64,
    revision: String,
}

impl Scope {
    fn inventory_problem(v: &OrdinaryStartupView) -> Option<&'static str> {
        let Some(review) = v.customize.plugins.management_review() else {
            return Some("Inspect the inventory and saved permission records before changing packages.");
        };
        if review.revision != "absent" && !review.inventory_approved() {
            return Some("Compare and review the installed inventory before changing packages.");
        }
        if review.withheld != 0 || review.rows.iter().any(|r| {
            r.enabled != r.grant_matches || r.grant_present != r.grant_matches
        }) {
            return Some("Resolve unreadable permissions, unmatched grants or enabled CLI decisions without a matching grant first.");
        }
        None
    }

    fn capture(view: &OrdinaryStartupView) -> Option<Self> {
        let state = &view.customize;
        let review = state.plugins.management_review()?;
        let scope = Self {
            selected: view.selected.clone(),
            root: view.saved.sidebar.active_project_root.clone(),
            generation: view.saved.generation.clone(),
            attempt: state.attempt,
            revision: review.revision.clone(),
        };
        scope.current(view).then_some(scope)
    }

    fn current(&self, v: &OrdinaryStartupView) -> bool {
        cfg!(feature = "standalone") && !v.closing && !v.opening && v.section == Section::Appearance
            && v.customize.shown_tab() == Some("plugins") && self.attempt == v.customize.attempt
            && self.generation == v.saved.generation && self.root == v.saved.sidebar.active_project_root
            && self.selected == v.selected && v.selected == v.saved.sidebar.active
    }

    fn admits(&self, v: &OrdinaryStartupView, action: &Action, prepared_id: Option<&str>) -> bool {
        if !self.current(v) || Self::inventory_problem(v).is_some() { return false; }
        let Some((target, owner)) = &v.customize.owner else { return false };
        let Some(packages) = &owner.plugins else { return false };
        let Some(review) = v.customize.plugins.management_review() else { return false };
        if *target != self.selected || review.revision != self.revision { return false; }
        let id = match action.package() {
            Some((id, enabled)) => {
                if prepared_id.is_some_and(|p| p != id)
                    || !packages.iter().any(|p| p.id == id && p.enabled == enabled)
                { return false; }
                id
            }
            None => {
                if packages.len() >= 250 { return false; }
                let Some(id) = prepared_id else { return true };
                if packages.iter().any(|p| p.id.eq_ignore_ascii_case(id)) { return false; }
                id
            }
        };
        !review.rows.iter().any(|r| r.plugin_id.eq_ignore_ascii_case(id) && (r.enabled || r.grant_present))
    }
}

struct Removal {
    text: Entity<InputState>,
    _watch: Subscription,
}

struct Admission {
    selection: String,
    image: VerifiedMuseExecutable,
    picker: MuseImagePicker,
}

struct Draft {
    scope: Scope,
    window: isize,
    action: Action,
    folder: Option<Folder>,
    prepared: Option<PreparedPlugin>,
    details_offset: usize,
    removal: Option<Removal>,
    admission: Option<Admission>,
}

impl Draft {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        self.scope.admits(v, &self.action, self.prepared.as_ref().map(|p| p.id()))
            && self.prepared.as_ref().is_none_or(|p| p.revision() == self.scope.revision)
    }

    fn removal_confirmed(&self, cx: &App) -> bool {
        if !matches!(self.action, Action::Remove(..)) { return true; }
        let (Some(id), Some(field)) = (self.prepared.as_ref(), self.removal.as_ref()) else {
            return false;
        };
        field.text.read(cx).value().as_ref() == id.id()
    }
}

struct Outcome {
    scope: Scope,
    id: String,
    action: Action,
    result: Option<Result<(), ColdComposerError>>,
}

#[derive(Default)]
pub(super) struct Pane {
    draft: Option<Box<Draft>>,
    outcome: Option<Outcome>,
}

impl Pane {
    pub(super) fn active(&self) -> bool { self.draft.is_some() }
}

impl OrdinaryStartupView {
    fn begin_plugin_management(
        &mut self, mut scope: Scope, action: Action, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(window) = hwnd(w) else { return };
        if self.busy() || self.customize.plugin_edits(cx) || !interactive(w, window)
            || !scope.admits(self, &action, None) { return; }
        let Some(attempt) = scope.attempt.checked_add(1) else { return };
        scope.attempt = attempt;
        let install = matches!(action, Action::Install);
        let state = &mut self.customize;
        state.attempt = attempt;
        state.inspection = None;
        state.manage.outcome = None;
        state.manage.draft = Some(Box::new(Draft {
            scope, window, action, folder: None, prepared: None, details_offset: 0,
            removal: None, admission: None,
        }));
        if !install {
            self.pick_management_cli(attempt, false, w, cx);
            return;
        }
        // A separate STA owns the native modal. Only its result crosses back
        // to the original GPUI window, and only for this exact request.
        let (sender, reply) = async_channel::bounded(1);
        let focus = w.focused(cx);
        if std::thread::Builder::new().name("plugin-folder".into()).spawn(move || {
            let _ = sender.try_send(Folder::choose(window));
        }).is_err() {
            state.manage.draft = None;
            state.notice = "Windows could not open the plugin folder picker.".into();
            cx.notify();
            return;
        }
        state.pending = true;
        state.notice = "Choose a local plugin folder to validate.".into();
        cx.spawn_in(w, async move |view, cx| {
            let result = reply.recv().await.unwrap_or(Err(FolderError::Picker));
            let _ = view.update_in(cx, |v, w, cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                let current = hwnd(w) == Some(window)
                    && v.customize.manage.draft.as_ref().is_some_and(|d| d.current(v));
                let state = &mut v.customize;
                state.pending = false;
                cx.notify();
                if !current {
                    state.manage.draft = None;
                    state.notice.clear();
                    return;
                }
                if let Some(focus) = focus { focus.focus(w, cx); }
                state.notice = match result {
                    Ok(Some(folder)) => {
                        if let Some(draft) = &mut state.manage.draft { draft.folder = Some(folder); }
                        "Review the selected source, then choose Muse CLI to validate it."
                    }
                    Ok(None) => {
                        state.manage.draft = None;
                        "Folder selection cancelled."
                    }
                    Err(error) => {
                        state.manage.draft = None;
                        error.notice()
                    }
                }.into();
            });
        }).detach();
        cx.notify();
    }

    fn pick_management_cli(
        &mut self, previous: u64, commit: bool, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(draft) = &self.customize.manage.draft else { return };
        if self.busy() || !interactive(w, draft.window) || previous != draft.scope.attempt
            || !draft.current(self) || draft.prepared.is_some() != commit || draft.admission.is_some()
            || matches!(draft.action, Action::Install) && draft.folder.is_none()
        { return; }
        let Some(attempt) = previous.checked_add(1) else { return };
        let selection = format!("{}-plugin-package-{attempt}", draft.scope.generation);
        let Ok(mut picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.customize.notice = "Windows could not open the Muse CLI picker.".into();
            cx.notify();
            return;
        };
        let Some(draft) = &mut self.customize.manage.draft else { return };
        draft.scope.attempt = attempt;
        self.customize.attempt = attempt;
        self.customize.pending = true;
        self.customize.notice = if commit {
            "Choose Muse CLI for the reviewed change. Final confirmation follows."
        } else {
            "Choose Muse CLI to verify the package and inspect the inventory."
        }.into();
        cx.spawn_in(w, async move |view, cx| {
            let image = loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(result) = view.update_in(cx, |v, w, cx| {
                    let current = v.customize.attempt == attempt && v.customize.pending
                        && v.customize.manage.draft.as_ref().is_some_and(|d| {
                            hwnd(w) == Some(d.window) && d.current(v)
                        });
                    let result = picker.poll(current, w, cx);
                    if !current || matches!(result, FilePoll::Failed | FilePoll::Cancelled) {
                        if v.customize.attempt == attempt {
                            v.customize.pending = false;
                            if !current { v.customize.manage.draft = None; }
                            v.customize.notice = if current && matches!(result, FilePoll::Failed) { picker.failure_notice() } else { "CLI selection closed. No package change was submitted." }.into();
                            cx.notify();
                        }
                        return FilePoll::Cancelled;
                    }
                    result
                }) else { return };
                match result {
                    FilePoll::Ready(image) => break image,
                    FilePoll::Waiting | FilePoll::Verifying => continue,
                    _ => return,
                }
            };
            let _ = view.update_in(cx, |v, w, cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                cx.notify();
                if !image.is_current_for(&selection)
                    || !v.customize.manage.draft.as_ref().is_some_and(|d| {
                        d.current(v) && hwnd(w) == Some(d.window) && d.prepared.is_some() == commit
                    })
                {
                    v.customize.manage.draft = None;
                    v.customize.notice = "The CLI selection or inventory changed. Inspect the packages again.".into();
                    return;
                }
                let grant = Admission { selection, image, picker };
                if commit {
                    if let Some(draft) = &mut v.customize.manage.draft {
                        draft.admission = Some(grant);
                    }
                    v.customize.notice = "CLI verified. Confirm the exact package change below.".into();
                } else {
                    v.prepare_managed_plugin(grant, w, cx);
                }
            });
        }).detach();
        cx.notify();
    }

    fn prepare_managed_plugin(&mut self, grant: Admission, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.customize;
        let Some(draft) = &mut state.manage.draft else { return };
        let Some(change) = draft.action.change(draft.folder.as_ref()) else { return };
        let Some((target, owner)) = state.owner.take() else { return };
        let scope = draft.scope.clone();
        let folder = draft.folder.take();
        state.pending = true;
        state.notice = "Comparing the package with the current inventory…".into();
        let Admission { image, selection, picker } = grant;
        let until = Instant::now() + Duration::from_secs(35);
        let job = cx.background_executor().spawn(async move {
            let result = if folder.as_ref().is_none_or(Folder::current) && image.is_current_for(&selection) {
                owner.prepare_plugin(&image, &selection, change, until).ok()
            } else { None };
            (owner, folder, result)
        });
        cx.spawn_in(w, async move |view, cx| {
            let _lease = picker;
            let (owner, folder, prepared) = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if v.customize.attempt != scope.attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                cx.notify();
                if !scope.current(v) {
                    v.customize.manage.draft = None;
                    v.customize.notice.clear();
                    return;
                }
                v.customize.owner = Some((target, owner));
                let valid = prepared.as_ref().is_some_and(|p| {
                    !p.digest().is_empty() && !p.id().is_empty() && p.revision() == scope.revision
                        && v.customize.manage.draft.as_ref().is_some_and(|d| {
                            hwnd(w) == Some(d.window) && scope.admits(v, &d.action, Some(p.id()))
                        })
                });
                if !valid {
                    v.customize.manage.draft = None;
                    v.customize.notice = "Validation failed. Check the package, inventory and saved permissions before trying again. No change was submitted.".into();
                    return;
                }
                let Some(draft) = &mut v.customize.manage.draft else { return };
                draft.folder = folder;
                draft.prepared = prepared;
                if matches!(draft.action, Action::Remove(..)) {
                    let text = cx.new(|cx| InputState::new(w, cx)
                        .placeholder("Exact package ID").validate(|s, _| s.len() <= 512));
                    let watch = cx.subscribe_in(&text, w, |_, _, event, _, cx| {
                        if matches!(event, InputEvent::Change) { cx.notify(); }
                    });
                    draft.removal = Some(Removal { text, _watch: watch });
                }
                v.customize.notice = "Validation completed. Review the package details before making a change.".into();
            });
        }).detach();
        cx.notify();
    }

    fn apply_managed_plugin(&mut self, attempt: u64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.customize.manage.draft else { return };
        let (Some(admission), Some(_)) = (&draft.admission, &draft.prepared) else { return };
        if self.busy() || draft.scope.attempt != attempt || !interactive(w, draft.window)
            || !draft.current(self) || !draft.removal_confirmed(cx)
            || draft.removal.as_ref().is_some_and(|field| {
                field.text.update(cx, |text, cx| text.marked_text_range(w, cx).is_some())
            })
        {
            return;
        }
        if !admission.image.is_current_for(&admission.selection) {
            self.customize.notice = "This CLI selection expired. Cancel and validate the package again.".into();
            cx.notify();
            return;
        }
        let state = &mut self.customize;
        let Some(draft) = state.manage.draft.take() else { return };
        let Draft {
            scope, action, folder, prepared: Some(prepared),
            admission: Some(Admission { selection, image, picker }), ..
        } = *draft else { return };
        let id = prepared.id().to_owned();
        let Some((_, mut owner)) = state.owner.take() else { return };
        // Release inventory and executable handles that could otherwise pin a
        // package being disabled or removed. The prepared operation is spent.
        state.inspection = None;
        state.plugins.release_management_handles();
        state.pending = true;
        state.notice = "Applying the confirmed package change and checking the inventory…".into();
        let until = Instant::now() + Duration::from_secs(75);
        let job = cx.background_executor().spawn(async move {
            let result = if folder.as_ref().is_none_or(Folder::current) && image.is_current_for(&selection) {
                Some(owner.apply_plugin(&image, &selection, prepared, until))
            } else { None };
            drop(folder);
            result
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            drop(picker);
            let _ = view.update(cx, |v, cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                v.customize.notice.clear();
                cx.notify();
                if !scope.current(v) { return; }
                v.customize.manage.outcome = Some(Outcome { scope, id, action, result });
                // Always reload the saved records, even after an uncertain
                // outcome. This is a read and cannot repeat the CLI mutation.
                v.inspect_plugin_settings(cx);
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn plugin_package_actions(
        &self, id: &str, enabled: bool, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_1().min_w_0();
        let Some(scope) = Scope::capture(self) else { return panel };
        let toggle = if enabled { Action::Disable(id.to_owned()) } else { Action::Enable(id.to_owned()) };
        let allowed = scope.admits(self, &toggle, Some(id));
        let mut buttons = div().flex().flex_wrap().gap_2();
        for action in [toggle, Action::Remove(id.to_owned(), enabled)] {
            let scope = scope.clone();
            let verb = action.verb();
            let key = SharedString::from(format!("ordinary.plugin.package.{verb}.{id}"));
            buttons = buttons.child(Button::new(key)
                .label(format!("{verb}…"))
                .accessibility_label(format!("{verb} plugin {id} after review"))
                .on_activate(busy || !allowed || self.customize.plugin_edits(cx),
                    cx.listener(move |view, _, w, cx| {
                        view.begin_plugin_management(scope.clone(), action.clone(), w, cx);
                    })));
        }
        if !allowed && Scope::inventory_problem(self).is_none() {
            panel = panel.child("Disable this package’s enabled capabilities and revoke its app grants before changing it.");
        }
        panel.child(buttons)
    }

    pub(super) fn plugin_manage_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize;
        let mut panel = div().flex().flex_col().min_w_0().gap_2();
        let Some(draft) = &state.manage.draft else {
            if let Some(outcome) = state.manage.outcome.as_ref().filter(|o| o.scope.current(self)) {
                panel = panel.child(div().id("ordinary.plugin.package.status")
                    .role(Role::Status).child(outcome.describe(state)));
            }
            let Some(scope) = Scope::capture(self) else {
                return panel.child("Package changes require a verified inventory and saved permission records.");
            };
            if let Some(problem) = Scope::inventory_problem(self) {
                panel = panel.child(problem);
            } else if state.owner.as_ref().and_then(|(_, owner)| owner.plugins.as_ref())
                .is_some_and(|rows| rows.len() >= 250)
            {
                panel = panel.child("The installed inventory has reached its limit of 250 packages.");
            }
            return panel.child(div().flex().child(Button::new("ordinary.plugin.package.install")
                .primary().rounded_full().icon(ShellIcon::Plus).label("Add plugin folder")
                .on_activate(busy || state.plugin_edits(cx) || !scope.admits(self, &Action::Install, None),
                    cx.listener(move |view, _, w, cx| {
                        view.begin_plugin_management(scope.clone(), Action::Install, w, cx);
                    }))));
        };
        let attempt = draft.scope.attempt;
        let key = |suffix: &str| SharedString::from(format!("ordinary.plugin.package.{attempt}.{suffix}"));
        let cancel = Button::new(key("cancel")).label("Cancel").on_activate(
            busy, cx.listener(move |view, _, _, cx| {
                if view.busy() || !view.customize.manage.draft.as_ref()
                    .is_some_and(|d| d.scope.attempt == attempt) { return; }
                view.customize.manage.draft = None;
                view.customize.notice = "Package review cancelled. No change was submitted.".into();
                cx.notify();
            }),
        );
        if !draft.current(self) {
            return panel.child("The selected workspace or inventory changed. Cancel and inspect it again.")
                .child(cancel);
        }
        let verb = draft.action.verb();
        let id = draft.prepared.as_ref().map(|p| p.id())
            .or_else(|| draft.action.package().map(|p| p.0)).unwrap_or("new plugin");
        panel = panel.child(div().id(key("heading")).role(Role::Heading)
            .child(format!("{verb} · {id}")))
            .child(draft.action.effect())
            .child("This changes the installed package across this profile. It grants no new tool or hook permissions and does not stop existing sessions.");
        let mut evidence = vec![format!("Inventory · {}", draft.scope.revision)];
        if let Some(folder) = &draft.folder {
            evidence.push(format!("Selected source · {}", folder.path.display()));
        }
        if let Some(prepared) = &draft.prepared {
            evidence.push(format!("Package digest · {}", prepared.digest()));
            const PAGE: usize = 20;
            let records = prepared.descriptions();
            let start = draft.details_offset.min(records.len().saturating_sub(1) / PAGE * PAGE);
            let end = (start + PAGE).min(records.len());
            evidence.extend(records[start..end].iter().cloned());
            if records.len() > PAGE {
                let page = |name: &'static str, offset: usize, disabled: bool, cx: &mut Context<Self>| {
                    Button::new(key(name)).label(name).on_activate(busy || disabled,
                        cx.listener(move |v, _, _, cx| {
                            if v.busy() { return; }
                            if let Some(d) = &mut v.customize.manage.draft {
                                if d.scope.attempt == attempt && d.details_offset == start {
                                    d.details_offset = offset;
                                    cx.notify();
                                }
                            }
                        }))
                };
                panel = panel.child(div().flex().flex_wrap().gap_2()
                    .child(page("Previous details", start.saturating_sub(PAGE), start == 0, cx))
                    .child(format!("{}–{end} of {}", start + 1, records.len()))
                    .child(page("Next details", end, end == records.len(), cx)));
            }
        }
        let evidence = evidence.join("\n");
        panel = panel.child(div().id(key(&format!("evidence.{}", draft.details_offset))).role(Role::Group)
            .aria_label("Selected package, source and inventory fingerprints")
            .p_2().border_1().border_color(cx.theme().border).max_h(px(340.)).overflow_scroll()
            .child(div().id(key("text")).role(Role::Label).whitespace_nowrap()
                .aria_value(evidence.clone()).child(evidence)));
        if state.plugins.management_review().is_some_and(|r| r.inventory_approved()) {
            panel = panel.child("The saved inventory review will update only after Muse CLI confirms the new list and all other packages match.");
        } else {
            panel = panel.child("MuseBench will record the first inventory review after Muse CLI confirms the installed package.");
        }
        if let Some(removal) = &draft.removal {
            panel = panel.child(format!("Type {id} exactly to confirm removal."))
                .child(Input::new(&removal.text).aria_label("Package ID to remove").disabled(busy));
        }
        let mut actions = div().flex().flex_wrap().gap_2().child(cancel);
        if let Some(grant) = &draft.admission {
            if !grant.image.is_current_for(&grant.selection) {
                return panel.child("The selected CLI expired. Cancel and validate again.").child(actions);
            }
            actions = actions.child(Button::new(key("confirm")).label(format!("{verb} {id}"))
                .on_activate(busy || !draft.removal_confirmed(cx), cx.listener(move |view, _, w, cx| {
                    view.apply_managed_plugin(attempt, w, cx);
                })));
        } else {
            let commit = draft.prepared.is_some();
            let label = if commit { "Choose Muse CLI for final confirmation" } else { "Choose Muse CLI to validate" };
            actions = actions.child(Button::new(key("select-cli")).label(label)
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    view.pick_management_cli(attempt, commit, w, cx);
                })));
        }
        panel.child(actions)
    }
}

impl Outcome {
    fn describe(&self, state: &Customize) -> String {
        let packages = state.owner.as_ref().and_then(|(_, owner)| owner.plugins.as_ref());
        let enabled = packages.and_then(|rows| rows.iter().find(|p| p.id == self.id)).map(|p| p.enabled);
        let observed = match self.action {
            Action::Install => enabled.is_some(),
            Action::Enable(_) => enabled == Some(true),
            Action::Disable(_) => enabled == Some(false),
            Action::Remove(..) => packages.is_some() && enabled.is_none(),
        };
        let status = match (&self.result, observed) {
            (Some(Ok(())), true) => "Confirmed in the refreshed inventory.",
            (None, _) => "The selected folder or CLI changed. No operation was submitted.",
            (Some(Err(ColdComposerError::Unknown) | Ok(())), _) =>
                "The change may already be saved. Check the installed records before another change.",
            (Some(Err(_)), _) => "The change could not be confirmed. Inspect the current inventory before trying again.",
        };
        let current = match enabled {
            Some(true) => "Enabled",
            Some(false) => "Disabled",
            None if packages.is_some() => "Absent",
            None => "Inventory unavailable",
        };
        format!("{} {} · {current} · {status}", self.action.verb(), self.id)
    }
}
