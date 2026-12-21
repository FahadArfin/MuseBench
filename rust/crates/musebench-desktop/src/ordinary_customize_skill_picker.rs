//! A foreground folder picker is the only UI source for a skill import.
//! Validation and reading take place in the platform's held directory.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use windows::Win32::{
    Foundation::HWND,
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

fn handle(w: &Window) -> Option<isize> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).ok()?.as_raw() else { return None };
    Some(raw.hwnd.get())
}

fn foreground(owner: isize) -> bool {
    let window = HWND(owner as _);
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid)) != 0 && pid == std::process::id()
            && IsWindow(Some(window)).as_bool() && IsWindowVisible(window).as_bool()
            && GetForegroundWindow() == window
    }
}

fn choose(owner: isize) -> std::result::Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) { unsafe { CoUninitialize() } }
    }
    // All dialog interfaces remain on this worker's STA. Release them
    // before uninitializing the apartment, including on cancellation.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(windows::core::w!("Choose a local folder containing SKILL.md"))?;
        dialog.SetOkButtonLabel(windows::core::w!("Review skill folder"))?;
        dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST
            | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS | FOS_DONTADDTORECENT)?;
        if !foreground(owner) { return Ok(None); }
        if let Err(error) = dialog.Show(Some(HWND(owner as _))) {
            return if error.code().0 as u32 == 0x800704c7 { Ok(None) } else { Err(error.into()) };
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(PathBuf::from(text?)))
    }
}

impl OrdinaryStartupView {
    pub(super) fn choose_skill_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let editor = &self.customize.skills_editor;
        if !cfg!(feature = "standalone") || self.busy() || !self.skill_owner_active()
            || editor.draft.is_some() || editor.request.is_some() || editor.unknown
            || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
        { return; }
        let Some(window) = handle(w).filter(|v| foreground(*v)) else { return };
        let Some(attempt) = self.customize.attempt.checked_add(1) else { return };
        let target = self.selected.clone();
        let generation = self.saved.generation.clone();
        let root = self.saved.sidebar.active_project_root.clone();
        let focus = w.focused(cx);
        let (sender, reply) = async_channel::bounded(1);
        if std::thread::Builder::new().name("skill-folder".into()).spawn(move || {
            let _ = sender.try_send(choose(window).map_err(|_| ()));
        }).is_err() {
            self.customize.notice = "Windows could not open the skill folder picker.".into();
            cx.notify();
            return;
        }
        self.customize.attempt = attempt;
        self.customize.pending = true;
        self.customize.notice = "Choose a local skill folder to review.".into();
        cx.spawn_in(w, async move |view, cx| {
            let result = reply.recv().await.unwrap_or(Err(()));
            let _ = view.update_in(cx, |v, w, cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                v.customize.notice.clear();
                cx.notify();
                if !v.skill_owner_active() || handle(w) != Some(window) || !w.is_visible()
                    || v.selected != target || v.saved.generation != generation
                    || v.saved.sidebar.active_project_root != root || v.busy()
                    || v.customize.skills_editor.draft.is_some() || v.customize.skills_editor.request.is_some()
                    || v.customize.skills_editor.unknown
                { return; }
                if let Some(focus) = focus { focus.focus(w, cx); }
                match result {
                    Ok(Some(folder)) => v.prepare_skill_review(SkillDraftSource::Folder(folder), cx),
                    Ok(None) => v.customize.notice = "Skill folder selection cancelled.".into(),
                    Err(()) => v.customize.notice = "Windows could not select the skill folder.".into(),
                }
            });
        }).detach();
        cx.notify();
    }
}
