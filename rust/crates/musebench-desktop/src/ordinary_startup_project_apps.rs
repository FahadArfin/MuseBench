use super::*;
use musebench_platform::ordinary_profile::{ProjectApp, SavedProjectLauncher};
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};

#[derive(Clone)]
struct Target {
    profile: Arc<OrdinaryProfile>,
    generation: String,
    project: String,
    folder: String,
}

// A read-only browse of a different project must never open the active folder
// by mistake. The saved project itself can have no current chat.
fn active_folder<'a>(
    sidebar: &'a Sidebar,
    selected: Option<&Selection>,
) -> Option<(&'a str, &'a str)> {
    let project = &sidebar.active.as_ref()?.project_id;
    let folder = sidebar.active_project_root.as_deref()?;
    if project.is_empty() || folder.is_empty() || selected?.project_id != *project {
        return None;
    }
    Some((project, folder))
}

impl Target {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        (view.section == Section::Code
            || (view.section == Section::Overview && view.overview.project == self.project))
            && !view.closing
            && !view.opening
            && !view.has_full_view()
            && !view.busy()
            && !view.navigation.writing
            && view.navigation.folder_review.is_none()
            && view.project_actions.editor.is_none()
            && !view.plan.open()
            && !view.gallery.open()
            && !view.session_browser_open()
            && !view.workspace_tools_open()
            && !view.context_review_open()
            && !view.organizing()
            && !view.temporary_chat.open()
            && Arc::ptr_eq(&self.profile, &view.saved.profile)
            && self.generation == view.saved.generation
            && active_folder(&view.saved.sidebar, view.selected.as_ref())
                == Some((self.project.as_str(), self.folder.as_str()))
    }

    fn inspect(self) -> Option<(SavedProjectLauncher, Vec<ProjectApp>)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let source = SavedProjectLauncher::inspect(self.profile, &self.project, deadline).ok()?;
        if source.project() != self.project || source.folder() != self.folder {
            return None;
        }
        let items = source.installed_project_apps(deadline);
        (Instant::now() < deadline && items.iter().all(|app| app.folder() == self.folder))
            .then_some((source, items))
    }
}

pub(super) struct Picker {
    target: Target,
    hwnd: isize,
    stamp: u64,
    phase: Phase,
}

enum Phase {
    Checking,
    Review {
        source: Box<SavedProjectLauncher>,
        items: Vec<ProjectApp>,
        selected: Option<usize>,
    },
    Opening,
}

fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn foreground(w: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let owner = handle.hwnd.get();
    (w.is_window_active()
        && w.is_visible()
        && read_control::owned_visible(owner)
        && unsafe { GetForegroundWindow() == HWND(owner as _) })
    .then_some(owner)
}

impl OrdinaryStartupView {
    pub(in super::super) fn project_apps_private(&self) -> bool {
        self.project_actions.apps.is_some()
    }

    fn inspect_project_apps(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = foreground(w) else { return };
        if self.project_apps_private() || !target.current(self) {
            return;
        }
        let token = stamp();
        self.project_actions.pending = true;
        self.project_actions.apps = Some(Picker {
            target: target.clone(),
            hwnd,
            stamp: token,
            phase: Phase::Checking,
        });
        let job = cx
            .background_executor()
            .spawn(async move { target.inspect() });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                // A cancelled inspection cannot reopen the picker or clear a
                // newer operation's busy flag, even for the very same folder.
                let Some(picker) = v.project_actions.apps.as_ref().filter(|p| p.stamp == token) else {
                    return;
                };
                v.project_actions.pending = false;
                let current = picker.target.current(v) && foreground(w) == Some(hwnd);
                let phase = if !current {
                    None
                } else {
                    match result {
                        Some((source, items)) if !items.is_empty() => Some(Phase::Review {
                            source: Box::new(source), items, selected: None,
                        }),
                        Some(_) => {
                            v.status = "No supported applications were found on this PC.".into();
                            None
                        }
                        None => {
                            v.status = "Could not verify the active project folder. Reopen the project and try again.".into();
                            None
                        }
                    }
                };
                if let (Some(picker), Some(phase)) = (&mut v.project_actions.apps, phase) {
                    picker.phase = phase;
                    picker.stamp = stamp();
                } else {
                    v.project_actions.apps = None;
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn reviewed_picker(&self, token: u64, w: &Window) -> bool {
        self.project_actions.apps.as_ref().is_some_and(|p| {
            p.stamp == token && foreground(w) == Some(p.hwnd) && p.target.current(self)
        })
    }

    fn open_reviewed_app(
        &mut self,
        token: u64,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reviewed_picker(token, w) {
            return;
        }
        let Some(picker) = &mut self.project_actions.apps else {
            return;
        };
        let Phase::Review {
            source,
            items,
            selected,
        } = &mut picker.phase
        else {
            return;
        };
        if *selected != Some(index)
            || source.folder() != picker.target.folder
            || source.project() != picker.target.project
            || items
                .get(index)
                .is_none_or(|app| app.folder() != picker.target.folder)
        {
            return;
        }
        let app = items.swap_remove(index);
        let Phase::Review { source, .. } = std::mem::replace(&mut picker.phase, Phase::Opening)
        else {
            return;
        };
        let hwnd = picker.hwnd;
        self.project_actions.pending = true;
        let job = cx.background_executor().spawn(async move {
            source.launch_project_app(&app, Instant::now() + Duration::from_secs(5), || {
                read_control::owned_visible(hwnd)
                    && unsafe { GetForegroundWindow() == HWND(hwnd as _) }
            })
        });
        cx.spawn(async move |view, cx| {
            let sent = job.await;
            let _ = view.update(cx, |v, cx| {
                if !v
                    .project_actions
                    .apps
                    .as_ref()
                    .is_some_and(|p| p.stamp == token)
                {
                    return;
                }
                v.project_actions.apps = None;
                v.project_actions.pending = false;
                v.status = if sent {
                    "Open request sent to Windows."
                } else {
                    "Could not open the project. Refresh the selection and keep MuseBench in front."
                }
                .into();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn project_app_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut pane = div().flex().flex_col().gap_2();
        let Some(picker) = &self.project_actions.apps else {
            let Some((project, folder)) =
                active_folder(&self.saved.sidebar, self.selected.as_ref())
            else {
                return pane;
            };
            let target = Target {
                profile: self.saved.profile.clone(),
                generation: self.saved.generation.clone(),
                project: project.into(),
                folder: folder.into(),
            };
            return pane.child(
                Button::new("project.apps.open")
                    .label("Open project in…")
                    .on_activate(
                        busy || !target.current(self),
                        cx.listener(move |v, _, w, cx| {
                            v.inspect_project_apps(target.clone(), w, cx)
                        }),
                    ),
            );
        };
        if matches!(picker.phase, Phase::Opening) {
            return pane.child("Opening project…");
        }
        let token = picker.stamp;
        pane = pane.child(
            Button::new(SharedString::from(format!("apps.cancel.{token}")))
                .label("Cancel opening project")
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| {
                        let Some(p) = v.project_actions.apps.as_ref().filter(|p| p.stamp == token)
                        else {
                            return;
                        };
                        match p.phase {
                            Phase::Opening => return,
                            Phase::Checking => v.project_actions.pending = false,
                            Phase::Review { .. } => {}
                        }
                        v.project_actions.apps = None;
                        cx.notify();
                    }),
                ),
        );
        let Phase::Review {
            items, selected, ..
        } = &picker.phase
        else {
            return pane.child("Checking installed applications…");
        };
        if busy {
            return pane.child("Waiting for the project to be available…");
        }
        if !picker.target.current(self) {
            return pane.child("The active project changed. Cancel and choose the project again.");
        }
        if let Some(index) = *selected {
            let app = &items[index];
            return pane
                .child(format!("Open folder · {}", app.folder()))
                .child(format!("Application · {}", app.executable().display()))
                .children(app.distribution().map(|name|format!("WSL distribution · {name}")))
                .child("This application runs with your Windows permissions. Only open trusted folders. Editors and shells may run project or startup code.")
                .child(
                    Button::new(SharedString::from(format!("apps.launch.{token}")))
                        .label(format!("Open with {}", app.label()))
                        .on_activate(busy, cx.listener(move |v, _, w, cx| {
                            v.open_reviewed_app(token, index, w, cx)
                        })),
                );
        }
        pane = pane.child("Choose an application to review. WSL requires a registered default distribution.");
        for (index, app) in items.iter().enumerate() {
            pane = pane.child(
                Button::new(SharedString::from(format!("apps.pick.{token}.{index}")))
                    .label(app.label())
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            if !v.reviewed_picker(token, w) {
                                return;
                            }
                            let Some(p) = &mut v.project_actions.apps else {
                                return;
                            };
                            if let Phase::Review { selected, .. } = &mut p.phase {
                                *selected = Some(index);
                                p.stamp = stamp();
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        pane
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn launcher_uses_the_saved_project_even_before_its_first_chat() {
        let mut sidebar: Sidebar = serde_json::from_value(serde_json::json!({
            "active":{"projectId":"saved","taskId":null},
            "activeProjectRoot":"C:/fixture/active",
            "projects":[{"id":"saved","name":"Fixture"}],
            "tasks":[]
        }))
        .unwrap();
        let mut selection = sidebar.active.clone().unwrap();
        assert_eq!(
            active_folder(&sidebar, Some(&selection)),
            Some(("saved", "C:/fixture/active"))
        );
        selection.project_id = "browsed".into();
        assert!(active_folder(&sidebar, Some(&selection)).is_none());
        sidebar.active_project_root = None;
        assert!(active_folder(&sidebar, sidebar.active.as_ref()).is_none());
    }
}
