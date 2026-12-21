use super::*;
use crate::{
    ordinary_code_actor::ProjectOpen,
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use gpui_kit::component::button::Button;
use musebench_platform::{
    services::{FilePurpose, PlatformError, PlatformOutcome, PlatformRequest},
    windows_services::ProjectDirectory,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(1);
const EPOCH: u64 = 1;
enum Job {
    Modal(NativeModalUi),
    Consume(
        FileGrantCapability,
        Pending<Result<ProjectDirectory, PlatformError>>,
    ),
    Open(OrdinaryTicket),
}
#[derive(Default)]
pub(super) struct ProjectPicker {
    sidebar_ticket: Option<OrdinaryTicket>,
    runtime: Option<PlatformRuntime>,
    job: Option<Job>,
    target: Option<Target>,
    selection: Option<String>,
    status: String,
    unknown: bool,
}
impl ProjectPicker {
    pub(super) fn busy(&self) -> bool {
        self.runtime.is_some() || self.sidebar_ticket.is_some()
    }
    fn finish(&mut self) {
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.revoke();
        }
    }
}
impl OrdinaryCodeView {
    fn choose_existing_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.actor_stopped
            || self.stale
            || self.pending.is_some()
            || self.dirty()
            || self.instructions_dirty()
            || self.memories.dirty()
            || self.project_picker.busy()
            || self.project_picker.unknown
        {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let selection = snapshot.selection.clone();
        let target = snapshot.active.clone();
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => {
                self.project_picker.status =
                    "Folder chooser requires the native Windows window.".into();
                return;
            }
        };
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) =
            PlatformRuntime::new(hwnd, generation, format!("ordinary-project-{generation}"))
        else {
            self.project_picker.status = "Folder chooser unavailable.".into();
            return;
        };
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::ProjectOpen,
            filters: vec![],
        };
        match NativeModalUi::begin(&mut runtime, request, EPOCH, window, cx, None) {
            Ok(modal) => {
                self.project_picker.target = target;
                self.project_picker.selection = Some(selection);
                self.project_picker.job = Some(Job::Modal(modal));
                self.project_picker.runtime = Some(runtime);
                self.project_picker.status="Choose an existing folder inside this profile's retained project roots. External folders are unavailable in this offline profile; no copy will be made.".into();
            }
            Err(_) => {
                runtime.revoke();
                self.project_picker.runtime = Some(runtime);
                self.project_picker.status = "Folder chooser unavailable.".into();
            }
        }
    }
    pub(super) fn poll_project_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(ticket) = self.project_picker.sidebar_ticket.take() {
            if let Some(result) = ticket.poll() {
                match result {
                    Ok(response) => match response.result {
                        Some(OrdinaryCodeResult::CodeSidebarMove(receipt)) => match receipt.outcome
                        {
                            OrdinaryCodeOutcome::Applied => {
                                self.project_picker.status =
                                    "Saved sidebar order confirmed.".into();
                                self.refresh();
                            }
                            OrdinaryCodeOutcome::Rejected => {
                                self.project_picker.status =
                                    "Sidebar order changed; reload before moving it.".into();
                                self.refresh();
                            }
                            OrdinaryCodeOutcome::Unknown => {
                                self.project_picker.unknown = true;
                                self.project_picker.status="Sidebar ordering outcome is unknown. Reopen the source before retrying.".into();
                            }
                        },
                        _ => {
                            self.project_picker.unknown = true;
                            self.project_picker.status =
                                "Sidebar ordering could not be confirmed.".into();
                        }
                    },
                    Err(_) => {
                        self.project_picker.unknown = true;
                        self.project_picker.status="Sidebar ordering could not be confirmed. Reopen the source before retrying.".into();
                    }
                }
                return true;
            } else {
                self.project_picker.sidebar_ticket = Some(ticket);
                return false;
            }
        }
        let Some(job) = self.project_picker.job.take() else {
            if let Some(runtime) = self.project_picker.runtime.as_mut() {
                if runtime.poll_closed().unwrap_or(false) {
                    self.project_picker.runtime = None;
                    return true;
                }
            }
            return false;
        };
        let current = !self.closing
            && !self.actor_stopped
            && !self.dirty()
            && self.snapshot.as_ref().is_some_and(|s| {
                Some(&s.selection) == self.project_picker.selection.as_ref()
                    && s.active.as_ref().map(|a| (&a.project_id, &a.task_id))
                        == self
                            .project_picker
                            .target
                            .as_ref()
                            .map(|a| (&a.project_id, &a.task_id))
            });
        match job {
            Job::Modal(modal) => match modal.request.reply.poll() {
                Ok(None) => {
                    self.project_picker.job = Some(Job::Modal(modal));
                    return false;
                }
                response => {
                    let runtime = self
                        .project_picker
                        .runtime
                        .as_mut()
                        .expect("chooser runtime");
                    let restored = modal
                        .finish(runtime, if current { EPOCH } else { EPOCH + 1 }, window, cx)
                        .is_ok_and(|v| v.current);
                    if current && restored {
                        if let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(
                            grant,
                        )))) = response
                        {
                            if grant.purpose() == FilePurpose::ProjectOpen && grant.is_current() {
                                if let Ok(pending) =
                                    runtime.consume_code_project_directory(grant.clone())
                                {
                                    self.project_picker.job = Some(Job::Consume(grant, pending));
                                    return true;
                                }
                            }
                        }
                    }
                    self.project_picker.status =
                        "No folder opened; the selection was canceled or changed.".into();
                    self.project_picker.finish();
                }
            },
            Job::Consume(grant, pending) => match pending.poll() {
                Ok(None) => {
                    self.project_picker.job = Some(Job::Consume(grant, pending));
                    return false;
                }
                Ok(Some(Ok(directory))) if current && grant.is_current() => {
                    let value = ProjectOpen {
                        target: self.project_picker.target.clone(),
                        selection: self.project_picker.selection.clone().unwrap_or_default(),
                        directory,
                        grant,
                    };
                    match self.actor.open_project_directory(value) {
                        Ok(ticket) => {
                            self.project_picker.job = Some(Job::Open(ticket));
                            self.project_picker.status="Opening the user-selected folder with its original project identity…".into();
                        }
                        Err(_) => {
                            self.project_picker.status = "Folder opening was not admitted.".into();
                            self.project_picker.finish();
                        }
                    }
                }
                _ => {
                    self.project_picker.status =
                        "The selected directory grant is unavailable or changed.".into();
                    self.project_picker.finish();
                }
            },
            Job::Open(ticket) => match ticket.poll() {
                None => {
                    self.project_picker.job = Some(Job::Open(ticket));
                    return false;
                }
                Some(result) => {
                    match result{Ok(response)=>match response.result{Some(OrdinaryCodeResult::CodeProjectOpen(receipt))=>match receipt.outcome{OrdinaryCodeOutcome::Applied=>{self.project_picker.status="Existing folder opened through the original project controller.".into();self.refresh();},OrdinaryCodeOutcome::Rejected=>self.project_picker.status="Folder opening rejected. Choose a retained managed folder and reload the current selection.".into(),OrdinaryCodeOutcome::Unknown=>{self.project_picker.unknown=true;self.project_picker.status="Project opening outcome is unknown. Reopen the source before retrying.".into();}},_=>{self.project_picker.unknown=true;self.project_picker.status="Project opening could not be confirmed.".into();}},Err(HostError::Rejected)=>self.project_picker.status="Folder is outside this profile's retained roots, or the directory/selection changed. No copy was made.".into(),Err(_)=>{self.project_picker.unknown=true;self.project_picker.status="Project opening outcome is unknown. Reopen the source before retrying.".into();}}
                    self.project_picker.finish();
                }
            },
        }
        true
    }
    fn move_selected_sidebar(&mut self, chat: bool, first: bool) {
        if self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.project_picker.busy()
            || self.project_picker.unknown
            || self.dirty()
        {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(owner) = self.active() else { return };
        let id = if chat {
            let Some(id) = owner.task_id.clone() else {
                return;
            };
            id
        } else {
            owner.project_id.clone()
        };
        let rows = if chat {
            if self.tasks_cursor.is_some() {
                return;
            }
            self.tasks
                .iter()
                .filter(|t| t.project_id == owner.project_id && t.archived != Some(true))
                .map(|t| t.id.clone())
                .collect::<Vec<_>>()
        } else {
            if self.projects_cursor.is_some() {
                return;
            }
            self.projects
                .iter()
                .map(|p| p.id.clone())
                .collect::<Vec<_>>()
        };
        if !rows.contains(&id) {
            return;
        }
        let before_id = if first {
            rows.into_iter().find(|other| other != &id)
        } else {
            None
        };
        let p = OrdinaryCodeSidebarMoveParams {
            target: OrdinaryCodeSidebarMoveParamsTarget {
                project_id: owner.project_id.clone(),
                task_id: owner.task_id.clone(),
            },
            expected: OrdinaryCodeSidebarMoveParamsExpected {
                selection: snapshot.selection.clone(),
            },
            kind: if chat {
                OrdinaryCodeSidebarMoveParamsKind::V1
            } else {
                OrdinaryCodeSidebarMoveParamsKind::V0
            },
            id,
            section: if chat {
                OrdinaryCodeSidebarMoveParamsSection::V1
            } else {
                OrdinaryCodeSidebarMoveParamsSection::V0
            },
            project_id: chat.then_some(owner.project_id),
            before_id,
        };
        match self.actor.submit(OrdinaryCodeOperation::CodeSidebarMove(p)) {
            Ok(ticket) => self.project_picker.sidebar_ticket = Some(ticket),
            Err(_) => self.project_picker.status = "Sidebar ordering was not admitted.".into(),
        }
    }
    pub(super) fn existing_project_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        for (chat, first, id, label) in [
            (
                false,
                true,
                "ordinary.order.project.first",
                "Move selected project first",
            ),
            (
                false,
                false,
                "ordinary.order.project.last",
                "Move selected project last",
            ),
            (
                true,
                true,
                "ordinary.order.chat.first",
                "Move selected chat first in project",
            ),
            (
                true,
                false,
                "ordinary.order.chat.last",
                "Move selected chat last in project",
            ),
        ] {
            panel = panel.child(
                Button::new(id)
                    .label(label)
                    .disabled(
                        busy || self.project_picker.busy()
                            || self.project_picker.unknown
                            || self.stale
                            || self.actor_stopped
                            || self.dirty()
                            || self.active().is_none()
                            || chat
                                && (self.active().and_then(|v| v.task_id).is_none()
                                    || self.tasks_cursor.is_some())
                            || !chat && self.projects_cursor.is_some()
                            || !self.available(OrdinaryCodeMethod::CodeSidebarMove),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.move_selected_sidebar(chat, first);
                        cx.notify();
                    })),
            );
        }
        panel.child(Button::new("ordinary.project.open").label("Open existing project folder").disabled(busy||self.project_picker.busy()||self.project_picker.unknown||self.stale||self.actor_stopped||self.dirty()||!self.available(OrdinaryCodeMethod::CodeProjectOpen)).on_click(cx.listener(|this,_,window,cx|{this.choose_existing_project(window,cx);cx.notify();})))
   .child(div().child("This offline profile can open existing folders only inside its retained project roots. External folders are unavailable; they are never copied."))
   .child(div().id("ordinary.project.open.status").role(Role::Status).aria_value(self.project_picker.status.clone()).child(self.project_picker.status.clone()))
    }
}
