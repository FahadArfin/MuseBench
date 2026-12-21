use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::windows_services::VerifiedMuseExecutable;
use std::sync::Arc;

pub(super) struct CatalogView {
    pub target: Target,
    pub selection: String,
    pub source: String,
    pub rows: Vec<OrdinaryCodeModel>,
    pub page: usize,
}

enum Job {
    Select,
    Version(
        &'static str,
        std::sync::mpsc::Receiver<Result<bool, musebench_bridge::HostError>>,
    ),
    Interactive(
        Target,
        std::sync::mpsc::Receiver<
            Result<musebench_platform::process::MspCapabilityReceipt, musebench_bridge::HostError>,
        >,
    ),
}

#[derive(Default)]
pub(super) struct Picker {
    file: Option<MuseImagePicker>,
    selection: String,
    job: Option<Job>,
    verified: Option<Arc<VerifiedMuseExecutable>>,
    pub(super) status: String,
    pub(super) interactive_review: Option<(Target, String)>,
}
impl Picker {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn verified(&self, selection: &str) -> Option<Arc<VerifiedMuseExecutable>> {
        self.verified
            .as_ref()
            .filter(|proof| proof.is_current_for(selection))
            .cloned()
    }
}
impl OrdinaryCodeView {
    pub(super) fn review_interactive_host(&mut self, confirm: bool) {
        if self.closing
            || self.actor_stopped
            || self.stale
            || self.pending.is_some()
            || self.muse_cli.busy()
        {
            return;
        }
        let Some(owner) = self.active() else {
            return;
        };
        let Some(selection) = self.snapshot.as_ref().map(|s| s.selection.clone()) else {
            return;
        };
        let Some(image) = self.muse_cli.verified(&selection) else {
            return;
        };
        if owner.task_id.is_none() || !self.is_detail_owner(&owner, &selection) {
            return;
        }
        if !confirm {
            self.muse_cli.interactive_review = Some((owner, selection));
            return;
        }
        let Some((reviewed, epoch)) = self.muse_cli.interactive_review.take() else {
            return;
        };
        if reviewed.project_id != owner.project_id
            || reviewed.task_id != owner.task_id
            || epoch != selection
        {
            return;
        }
        match self
            .actor
            .check_reviewed_interactive_host(image, owner.clone(), selection)
        {
            Ok(ticket) => {
                self.muse_cli.job = Some(Job::Interactive(owner, ticket));
                self.muse_cli.status = "Reading host capabilities and permission profiles…".into();
            }
            Err(_) => {
                self.muse_cli.status = "Select the CLI again to check its capabilities.".into()
            }
        }
    }
    pub(super) fn change_exec_connection(&mut self, connect: bool) {
        let method = if connect {
            OrdinaryCodeMethod::CodeRuntimeConnect
        } else {
            OrdinaryCodeMethod::CodeRuntimeDisconnect
        };
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.muse_cli.busy()
            || !self.available(method)
        {
            return;
        }
        let (Some(owner), Some(selection)) = (
            self.active(),
            self.snapshot.as_ref().map(|s| s.selection.clone()),
        ) else {
            return;
        };
        let ticket = if connect {
            let Some(proof) = self.muse_cli.verified(&selection) else {
                return;
            };
            self.actor
                .connect_selected_exec(proof, owner.clone(), selection.clone())
        } else {
            self.actor
                .disconnect_selected_exec(owner.clone(), selection.clone())
        };
        match ticket {
            Ok(ticket) => {
                self.pending = Some((
                    Pending::ExecChange {
                        owner,
                        selection,
                        connect,
                    },
                    ticket,
                    self.event_epoch,
                ));
                self.status = if connect {
                    "Checking restricted Muse permissions and startup…"
                } else {
                    "Disconnecting this chat’s Muse session…"
                }
                .into();
            }
            Err(_) => self.status = "The selected chat’s connection could not be changed.".into(),
        }
    }

    pub(super) fn poll_runtime_reread(&mut self) -> bool {
        if self.pending.is_some() || self.stale || self.closing || self.actor_stopped {
            return false;
        }
        let Some((owner, selection)) = self.runtime_reread.take() else {
            return false;
        };
        if self.is_detail_owner(&owner, &selection) {
            self.load_details(task_details::Section::Runtime);
        }
        true
    }

    pub(super) fn refresh_selected_models(&mut self) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.muse_cli.busy()
            || !self.available(OrdinaryCodeMethod::CodeRuntimeModels)
        {
            return;
        }
        let Some(target) = self.active() else { return };
        let Some(selection) = self.snapshot.as_ref().map(|s| s.selection.clone()) else {
            return;
        };
        let Some(proof) = self.muse_cli.verified(&selection) else {
            return;
        };
        self.catalog_view = None;
        match self
            .actor
            .refresh_selected_models(proof, target.clone(), selection.clone())
        {
            Ok(ticket) => {
                self.pending = Some((
                    Pending::ModelCatalog(target, selection),
                    ticket,
                    self.event_epoch,
                ));
                self.status = "Reading models from the selected Muse CLI…".into();
            }
            Err(_) => self.status = "Select the Muse CLI again before refreshing models.".into(),
        }
    }

    pub(super) fn apply_model_catalog(
        &mut self,
        target: Target,
        selection: String,
        receipt: MutationReceipt<OrdinaryCodeRuntimeModelsEvidence>,
    ) {
        self.catalog_view = None;
        if matches!(receipt.outcome, OrdinaryCodeOutcome::Applied)
            && self.is_detail_owner(&target, &selection)
        {
            if let Some(OrdinaryCodeData::Inline(value)) = receipt.value {
                if let (Some(source), OrdinaryCodeData::Inline(rows)) =
                    (value.catalog.source, value.catalog.models)
                {
                    self.status = format!("The selected CLI returned {} models.", rows.len());
                    self.catalog_view = Some(CatalogView {
                        target,
                        selection,
                        source,
                        rows,
                        page: 0,
                    });
                    return;
                }
            }
        }
        self.status =
            "The model catalog is unavailable for this CLI, chat, or billing selection.".into();
    }

    pub(super) fn check_selected_muse_version(&mut self) {
        if self.closing || self.actor_stopped || self.stale || self.muse_cli.busy() {
            return;
        }
        let Some(selection) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.active.as_ref().map(|_| s.selection.clone()))
        else {
            return;
        };
        let Some(proof) = self.muse_cli.verified(&selection) else {
            return;
        };
        let cli_version = proof.cli_version();
        match self.actor.check_muse_version(proof, selection) {
            Ok(ticket) => {
                self.muse_cli.job = Some(Job::Version(cli_version, ticket));
                self.muse_cli.status = "Checking the CLI version…".into();
            }
            Err(_) => self.muse_cli.status = "The local CLI check is unavailable.".into(),
        }
    }
    pub(super) fn choose_muse_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.actor_stopped
            || self.stale
            || self.pending.is_some()
            || self.muse_cli.busy()
        {
            return;
        }
        let Some(selection) = self
            .snapshot
            .as_ref()
            .filter(|s| s.active.is_some())
            .map(|s| s.selection.clone())
        else {
            return;
        };
        self.muse_cli = Picker::default();
        match MuseImagePicker::begin(&selection, window, cx) {
            Ok(file) => {
                self.muse_cli.file = Some(file);
                self.muse_cli.selection = selection;
                self.muse_cli.job = Some(Job::Select);
            }
            Err(_) => self.muse_cli.status = "File picker unavailable.".into(),
        }
    }
    pub(super) fn poll_muse_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = !self.closing
            && !self.actor_stopped
            && !self.stale
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.selection == self.muse_cli.selection);
        let ui = &mut self.muse_cli;
        let Some(file) = ui.file.as_mut() else {
            return false;
        };
        let Some(job) = ui.job.take() else {
            if current
                && ui
                    .verified
                    .as_ref()
                    .is_some_and(|image| image.is_current_for(&ui.selection))
            {
                return false;
            }
            *ui = Picker::default();
            ui.status = "Select the Muse CLI again to verify it.".into();
            return true;
        };
        if !current {
            file.revoke();
        }
        match job {
            Job::Interactive(owner, ticket) => {
                if !current {
                    *ui = Picker::default();
                    return true;
                }
                use std::sync::mpsc::TryRecvError;
                let notice=match ticket.try_recv() {
                    Ok(Ok(receipt))=>{
                        let available=|flag| if flag {"available"}else{"unavailable"};
                        format!("Muse CLI {} completed the host check and exited. Session MCP {}, sandbox {}, Ask Me permission profile {}.",
                            receipt.host_version,available(receipt.session_mcp),available(receipt.sandbox_available),available(receipt.ask_me_available))
                    }
                    Ok(Err(musebench_bridge::HostError::UnknownOutcome))=>"Could not confirm that the host check closed cleanly.".into(),
                    Ok(Err(_))|Err(TryRecvError::Disconnected)=>"The selected host, project or profile could not complete this capability check.".into(),
                    Err(TryRecvError::Empty)=>{ui.job=Some(Job::Interactive(owner,ticket));return false;}
                };
                self.runtime_notice = Some((owner, ui.selection.clone(), notice));
                ui.status.clear();
                true
            }
            Job::Version(cli_version, ticket) => {
                if !current {
                    *ui = Picker::default();
                    return true;
                }
                ui.status = match ticket.try_recv() {
                    Ok(Ok(true)) => {
                        format!("Muse CLI reported version {cli_version} and exited normally.")
                    }
                    Ok(Ok(false)) => "The selected CLI reported an incompatible version.".into(),
                    Ok(Err(musebench_bridge::HostError::UnknownOutcome)) => {
                        "CLI shutdown could not be confirmed.".into()
                    }
                    Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        "The local CLI version check failed.".into()
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        ui.job = Some(Job::Version(cli_version, ticket));
                        return false;
                    }
                };
                true
            }
            Job::Select => match file.poll(current, window, cx) {
                FilePoll::Waiting => {
                    ui.job = Some(Job::Select);
                    false
                }
                FilePoll::Verifying => {
                    ui.job = Some(Job::Select);
                    ui.status = "Verifying the selected CLI…".into();
                    true
                }
                FilePoll::Ready(proof) => {
                    ui.status=format!("Muse CLI {} matches the pinned binary. The selection expires 30 seconds after it was chosen; verification used part of that time. If it expires, choose it again.", proof.cli_version());
                    ui.verified = Some(Arc::new(proof));
                    true
                }
                FilePoll::Cancelled => {
                    *ui = Picker::default();
                    ui.status = "Selection cancelled.".into();
                    true
                }
                FilePoll::Failed => {
                    let notice = file.failure_notice();
                    *ui = Picker::default();
                    ui.status = notice.into();
                    true
                }
            },
        }
    }
}
