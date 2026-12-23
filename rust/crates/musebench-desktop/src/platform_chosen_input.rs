use crate::platform_runtime::{NativeModalUi, Pending, PlatformRuntime, RuntimeReply};
use gpui_kit::{App, Window};
use musebench_platform::services::{FileFilter, PlatformError, PlatformOutcome, PlatformRequest};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicU64, Ordering};

const EPOCH: u64 = 1;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
use crate::platform_runtime::FileGrantCapability;
use musebench_platform::{services::FilePurpose, windows_services::SiteDirectory};
use std::fs::File;
pub(crate) trait OpenChoice {
    type Target: Send + 'static;
    const PURPOSE: FilePurpose;
    const OWNER: &'static str;
    fn filters() -> Vec<FileFilter>;
    fn consume(
        runtime: &PlatformRuntime,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError>;
}
pub(crate) enum PreviewFile {}
impl OpenChoice for PreviewFile {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::DocumentPreview;
    const OWNER: &'static str = "ordinary-document-preview";
    fn filters() -> Vec<FileFilter> { musebench_platform::services::document_preview_filters() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_document_preview(grant)
    }
}
pub(crate) enum ProjectTextCopy {}
impl OpenChoice for ProjectTextCopy {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::ProjectTextCopy;
    const OWNER: &'static str = "project-text-copy";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter { name:"Plain text (UTF-8)".into(), extensions:vec!["txt".into()] }]
    }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_project_text_copy(grant)
    }
}
impl Chooser<ProjectTextCopy> {
    pub fn save_text(window: &mut Window, cx: &mut App) -> Result<Self, PlatformError> {
        Self::begin(PlatformRequest::PickSave {
            purpose: FilePurpose::ProjectTextCopy,
            suggested_name: "MuseBench-project-text.txt".into(),
            filters: ProjectTextCopy::filters(),
        }, window, cx)
    }
}
pub(crate) enum WorkBackupCopy {}
pub(crate) enum ProjectRecoveryCopy {}
impl OpenChoice for ProjectRecoveryCopy {
    type Target = musebench_platform::windows_services::ProjectRecoveryDestination;
    const PURPOSE: FilePurpose = FilePurpose::ProjectRecoveryCopy;
    const OWNER: &'static str = "ordinary-project-recovery-copy";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter { name:"Recovered project text".into(), extensions:vec!["txt".into()] }]
    }
    fn consume(runtime:&PlatformRuntime,grant:FileGrantCapability)->Result<Pending<Result<Self::Target,PlatformError>>,PlatformError> {
        runtime.consume_project_recovery(grant)
    }
}
impl Chooser<ProjectRecoveryCopy> {
    pub fn save_recovery(window:&mut Window,cx:&mut App)->Result<Self,PlatformError> {
        Self::begin(PlatformRequest::PickSave {purpose:FilePurpose::ProjectRecoveryCopy,
            suggested_name:"MuseBench-project-recovery.txt".into(),filters:ProjectRecoveryCopy::filters()},window,cx)
    }
}
impl OpenChoice for WorkBackupCopy {
    type Target = musebench_platform::windows_services::WorkBackupDestination;
    const PURPOSE: FilePurpose = FilePurpose::WorkBackupCopy;
    const OWNER: &'static str = "ordinary-work-backup-copy";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter { name:"Recovered export bytes".into(), extensions:vec!["bin".into()] }]
    }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_work_backup(grant)
    }
}
impl Chooser<WorkBackupCopy> {
    pub fn save_backup(window: &mut Window, cx: &mut App) -> Result<Self, PlatformError> {
        Self::begin(PlatformRequest::PickSave {
            purpose: FilePurpose::WorkBackupCopy,
            suggested_name: "MuseBench-recovered-export.bin".into(),
            filters: WorkBackupCopy::filters(),
        }, window, cx)
    }
}
pub(crate) enum DocumentCopy {}
impl OpenChoice for DocumentCopy {
    type Target=musebench_platform::windows_services::DocumentDestination;
    const PURPOSE:FilePurpose=FilePurpose::DocumentCopy;
    const OWNER:&'static str="ordinary-document-copy";
    fn filters()->Vec<FileFilter>{Vec::new()}
    fn consume(runtime:&PlatformRuntime,grant:FileGrantCapability)->Result<Pending<Result<Self::Target,PlatformError>>,PlatformError>{
        runtime.consume_document_copy(grant)
    }
}
impl Chooser<DocumentCopy>{
    pub fn save_original(name:&str,window:&mut Window,cx:&mut App)->Result<Self,PlatformError>{
        let ext=name.rsplit_once('.').ok_or(PlatformError::Denied)?.1.to_ascii_lowercase();
        let request=PlatformRequest::PickSave{purpose:FilePurpose::DocumentCopy,suggested_name:name.into(),
            filters:vec![FileFilter{name:"Original document".into(),extensions:vec![ext]}]};
        Self::begin(request,window,cx)
    }
}
pub(crate) enum SiteImage {}
impl OpenChoice for SiteImage {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::SiteImageImport;
    const OWNER: &'static str = "ordinary-sites-image";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter { name: "Images".into(), extensions: vec!["png".into(), "jpg".into(), "jpeg".into(), "webp".into(), "gif".into()] }]
    }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_site_image(grant)
    }
}
pub(crate) enum SiteFont {}
impl OpenChoice for SiteFont {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::SiteFontImport;
    const OWNER: &'static str = "ordinary-sites-font";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter { name: "Fonts".into(), extensions: vec!["woff".into(), "woff2".into(), "ttf".into(), "otf".into()] }]
    }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_site_font(grant)
    }
}
pub(crate) enum FinanceCsv {}
pub(crate) enum SiteFolder {}
pub(crate) enum PreferencesFolder {}
pub(crate) enum PersonalPinsExportFolder {}
pub(crate) enum PersonalPinsImport {}
impl OpenChoice for PersonalPinsImport {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::PersonalPinsImport;
    const OWNER: &'static str = "ordinary-personal-pins-import";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter { name: "Personal pins JSON".into(), extensions: vec!["json".into()] }]
    }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_personal_pins_import(grant)
    }
}
pub(crate) enum WorkExportFolder {}
pub(crate) enum FinanceExportFolder {}
pub(crate) enum SitesExportFolder {}
impl OpenChoice for SitesExportFolder {
    type Target = musebench_platform::windows_services::SitesExportFolder;
    const PURPOSE: FilePurpose = FilePurpose::SitesExportFolder;
    const OWNER: &'static str = "ordinary-sites-export";
    fn filters() -> Vec<FileFilter> { Vec::new() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_sites_export_folder(grant)
    }
}
pub(crate) enum CodeExportFolder {}
impl OpenChoice for CodeExportFolder {
    type Target = musebench_platform::windows_services::CodeExportFolder;
    const PURPOSE: FilePurpose = FilePurpose::CodeExportFolder;
    const OWNER: &'static str = "ordinary-code-library-export";
    fn filters() -> Vec<FileFilter> { Vec::new() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_code_export_folder(grant)
    }
}
impl OpenChoice for FinanceExportFolder {
    type Target = musebench_platform::windows_services::FinanceExportFolder;
    const PURPOSE: FilePurpose = FilePurpose::FinanceExportFolder;
    const OWNER: &'static str = "ordinary-finance-export";
    fn filters() -> Vec<FileFilter> { Vec::new() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_finance_export_folder(grant)
    }
}
impl OpenChoice for PersonalPinsExportFolder {
    type Target = musebench_platform::windows_services::PersonalPinsExportFolder;
    const PURPOSE: FilePurpose = FilePurpose::PersonalPinsExportFolder;
    const OWNER: &'static str = "ordinary-personal-pins-export";
    fn filters() -> Vec<FileFilter> { Vec::new() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_personal_pins_export_folder(grant)
    }
}
impl OpenChoice for WorkExportFolder {
    type Target = musebench_platform::windows_services::WorkExportFolder;
    const PURPOSE: FilePurpose = FilePurpose::WorkExportFolder;
    const OWNER: &'static str = "ordinary-work-export";
    fn filters() -> Vec<FileFilter> { Vec::new() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_work_export_folder(grant)
    }
}
impl OpenChoice for PreferencesFolder {
    type Target = musebench_platform::windows_services::PreferencesExportFolder;
    const PURPOSE: FilePurpose = FilePurpose::PreferencesExportFolder;
    const OWNER: &'static str = "ordinary-preferences-export";
    fn filters() -> Vec<FileFilter> { Vec::new() }
    fn consume(runtime: &PlatformRuntime, grant: FileGrantCapability) -> Result<Pending<Result<Self::Target, PlatformError>>, PlatformError> {
        runtime.consume_preferences_folder(grant)
    }
}
impl OpenChoice for FinanceCsv {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::FinanceCsv;
    const OWNER: &'static str = "ordinary-finance-csv";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter {
            name: "CSV files".into(),
            extensions: vec!["csv".into()],
        }]
    }
    fn consume(
        runtime: &PlatformRuntime,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_finance_csv(grant)
    }
}
impl OpenChoice for SiteFolder {
    type Target = SiteDirectory;
    const PURPOSE: FilePurpose = FilePurpose::SiteFolder;
    const OWNER: &'static str = "ordinary-sites-folder";
    fn filters() -> Vec<FileFilter> {
        Vec::new()
    }
    fn consume(
        runtime: &PlatformRuntime,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<SiteDirectory, PlatformError>>, PlatformError> {
        runtime.consume_site_folder(grant)
    }
}
enum Stage<T: Send + 'static> {
    Dialog(NativeModalUi),
    Consume(FileGrantCapability, Pending<Result<T, PlatformError>>),
    Transfer,
    Failed,
    Closing,
}
pub(crate) enum Choice<T> {
    Pending,
    Selected(T, FileGrantCapability),
    Cancelled,
    Closed,
}
pub(crate) struct Chooser<P: OpenChoice> {
    runtime: PlatformRuntime,
    stage: Option<Stage<P::Target>>,
    failed: bool,
}
impl<P: OpenChoice> Chooser<P> {
    pub fn open(window: &mut Window, cx: &mut App) -> Result<Self, PlatformError> {
        Self::begin(PlatformRequest::PickOpen{purpose:P::PURPOSE,filters:P::filters()},window,cx)
    }
    pub(crate) fn begin(request:PlatformRequest,window: &mut Window, cx: &mut App) -> Result<Self, PlatformError> {
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => return Err(PlatformError::Unavailable),
        };
        let generation = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        let mut runtime =
            PlatformRuntime::new(hwnd, generation, format!("{}-{generation}", P::OWNER))?;
        let stage = match NativeModalUi::begin(&mut runtime, request, EPOCH, window, cx, None) {
            Ok(modal) => Stage::Dialog(modal),
            Err(_) => {
                runtime.revoke();
                Stage::Failed
            }
        };
        Ok(Self {
            runtime,
            stage: Some(stage),
            failed: false,
        })
    }
    pub fn failed(&self) -> bool { self.failed }
    pub fn finish(&mut self) {
        self.runtime.revoke();
        self.stage = Some(Stage::Closing);
    }
    pub fn poll(&mut self, current: bool, window: &mut Window, cx: &mut App) -> Choice<P::Target> {
        if !current {
            let _ = self.runtime.set_document_epoch(EPOCH + 1);
        }
        match self.stage.take() {
            Some(Stage::Dialog(modal)) => match modal.request.reply.poll() {
                Ok(None) => self.stage = Some(Stage::Dialog(modal)),
                outcome => {
                    let restored = modal
                        .finish(
                            &mut self.runtime,
                            if current { EPOCH } else { EPOCH + 1 },
                            window,
                            cx,
                        )
                        .is_ok_and(|v| v.current);
                    let user_cancelled = matches!(&outcome, Ok(Some(PlatformOutcome::Cancelled)));
                    let reply = match outcome {
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))
                            if restored
                                && current
                                && grant.document_epoch() == EPOCH
                                && grant.purpose() == P::PURPOSE
                                && grant.is_current() =>
                        {
                            P::consume(&self.runtime, grant.clone())
                                .ok()
                                .map(|reply| (grant, reply))
                        }
                        _ => None,
                    };
                    if let Some((grant, reply)) = reply {
                        self.stage = Some(Stage::Consume(grant, reply));
                    } else {
                        self.failed = !user_cancelled && current;
                        self.finish();
                        return Choice::Cancelled;
                    }
                }
            },
            Some(Stage::Consume(grant, reply)) => match reply.poll() {
                Ok(None) => self.stage = Some(Stage::Consume(grant, reply)),
                Ok(Some(Ok(file))) if current && grant.is_current() => {
                    self.stage = Some(Stage::Transfer);
                    return Choice::Selected(file, grant);
                }
                _ => {
                    self.failed = current;
                    self.finish();
                    return Choice::Cancelled;
                }
            },
            Some(Stage::Transfer) => self.stage = Some(Stage::Transfer),
            Some(Stage::Failed) => {
                self.failed = true;
                self.finish();
                return Choice::Cancelled;
            }
            Some(Stage::Closing) => {
                if !matches!(self.runtime.poll_closed(), Ok(false)) {
                    return Choice::Closed;
                }
                self.stage = Some(Stage::Closing);
            }
            None => return Choice::Closed,
        }
        Choice::Pending
    }
}
