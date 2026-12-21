//! Explicit, pre-window ordinary profile selection. A selected path is only a
//! request: the existing ordinary profile owner authenticates it before launch.
use musebench_platform::storage::{DraftConflict, DraftResolution};
use std::path::PathBuf;
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{
                FileOpenDialog, IFileOpenDialog, IFileDialogCustomize, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM,
                FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
                SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{
                MessageBoxW, IDCANCEL, IDNO, IDOK, IDYES, MB_YESNOCANCEL, MB_DEFBUTTON2, MB_DEFBUTTON3, MB_ICONINFORMATION,
                MB_ICONWARNING, MB_OK, MB_OKCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE,
            },
        },
    },
};

const FLAG: &str = "--ordinary-profile-chooser";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Create,
    Open,
    Review,
    Rehearse,
    ReconcileDrafts,
    ResolveDrafts,
    Migrate,
    MigrateSeveral,
    Rollback,
}

pub fn selected(args: &[String]) -> Result<bool, Box<dyn std::error::Error>> {
    if args.is_empty() {
        return Ok(true);
    }
    if !args.iter().any(|arg| arg == FLAG) {
        return Ok(false);
    }
    if args.len() != 1 {
        return Err("Profile chooser must be the only argument".into());
    }
    Ok(true)
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
fn synthetic_args(
    choice: Choice,
    directory: PathBuf,
    random: [u8; 16],
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let directory = match choice {
        Choice::Create => directory.join(format!(
            "MuseBench-Native-{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        )),
        Choice::Open => directory,
        Choice::Review | Choice::Rehearse | Choice::ReconcileDrafts | Choice::ResolveDrafts | Choice::Migrate | Choice::MigrateSeveral | Choice::Rollback => return Err("A migration operation cannot open an ordinary profile".into()),
    };
    let selected = directory
        .to_str()
        .ok_or("The selected folder name is unavailable")?
        .to_owned();
    Ok(vec![
        "--ordinary-code".into(),
        match choice {
            Choice::Create => "--new-native-data-dir",
            Choice::Open => "--existing-native-data-dir",
            Choice::Review | Choice::Rehearse | Choice::ReconcileDrafts | Choice::ResolveDrafts | Choice::Migrate | Choice::MigrateSeveral | Choice::Rollback => {
                return Err("A migration operation cannot open an ordinary profile".into())
            }
        }
        .into(),
        selected,
    ])
}
/// A completed migration can optionally return the destination for normal startup.
/// Cancellation and review-only operations return no launch arguments.
pub fn choose(runtime:Option<&musebench_platform::process::WorkRehomeRuntime>) -> Result<Option<Vec<String>>, Box<dyn std::error::Error>> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    struct ComScope;
    impl Drop for ComScope {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    let _scope = ComScope;
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
    // FileOpenDialog owns the controls and selection. No path or action is
    // submitted until the user confirms the same native dialog.
    const ACTION_GROUP: u32 = 100;
    const ACTIONS: u32 = 101;
    const OPEN: u32 = 1;
    const CREATE: u32 = 2;
    const REVIEW: u32 = 3;
    const REHEARSE: u32 = 4;
    const RECONCILE_DRAFTS: u32 = 5;
    const RESOLVE_DRAFTS: u32 = 6;
    const MIGRATE: u32 = 7;
    const ROLLBACK: u32 = 8;
    const MIGRATE_SEVERAL:u32 = 9;
    let controls: IFileDialogCustomize = dialog.cast()?;
    unsafe {
        dialog.SetTitle(windows::core::w!("Choose a folder and action"))?;
        dialog.SetOkButtonLabel(windows::core::w!("Continue"))?;
        controls.StartVisualGroup(ACTION_GROUP, windows::core::w!("Use the selected folder to"))?;
        controls.AddRadioButtonList(ACTIONS)?;
        controls.AddControlItem(ACTIONS, OPEN, windows::core::w!("Open this existing native profile folder"))?;
        controls.AddControlItem(ACTIONS, CREATE, windows::core::w!("Create a new native profile inside this parent folder"))?;
        controls.AddControlItem(ACTIONS, REVIEW, windows::core::w!("Review a disposable migration snapshot"))?;
        controls.AddControlItem(ACTIONS, REHEARSE, windows::core::w!("Rehearse a disposable snapshot into a new staging folder"))?;
        controls.AddControlItem(ACTIONS, RECONCILE_DRAFTS, windows::core::w!("Rehearse text-only draft reconciliation into a detached result"))?;
        controls.AddControlItem(ACTIONS, RESOLVE_DRAFTS, windows::core::w!("Review conflicting draft text and choose a detached rehearsal result"))?;
        controls.AddControlItem(ACTIONS, MIGRATE, windows::core::w!("Choose this export for migration to a separate profile"))?;
        controls.AddControlItem(ACTIONS, ROLLBACK, windows::core::w!("Review rollback for this destination profile folder"))?;
        controls.AddControlItem(ACTIONS, MIGRATE_SEVERAL, windows::core::w!("Choose the first of up to six exports to combine"))?;
        controls.SetSelectedControlItem(ACTIONS, OPEN)?;
        controls.EndVisualGroup()?;
        controls.MakeProminent(ACTION_GROUP)?;
        dialog.SetOptions(
            FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_NODEREFERENCELINKS
                | FOS_DONTADDTORECENT,
        )?;
        if let Err(error) = dialog.Show(None) {
            if error.code().0 as u32 == 0x800704c7 {
                return Ok(None);
            }
            return Err(error.into());
        }
        let choice = match controls.GetSelectedControlItem(ACTIONS)? {
            OPEN => Choice::Open,
            CREATE => Choice::Create,
            REVIEW => Choice::Review,
            REHEARSE => Choice::Rehearse,
            RECONCILE_DRAFTS => Choice::ReconcileDrafts,
            RESOLVE_DRAFTS => Choice::ResolveDrafts,
            MIGRATE => Choice::Migrate,
            MIGRATE_SEVERAL => Choice::MigrateSeveral,
            ROLLBACK => Choice::Rollback,
            _ => return Err("The selected profile action was unavailable".into()),
        };
        let selected = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value = selected.to_string();
        CoTaskMemFree(Some(selected.0.cast()));
        let directory = PathBuf::from(value?);
        if choice == Choice::Review {
            show_migration_review(&directory);
            return Ok(None);
        }
        if choice == Choice::Rehearse {
            show_migration_rehearsal(&directory);
            return Ok(None);
        }
        if choice == Choice::ReconcileDrafts {
            show_draft_reconciliation(&directory);
            return Ok(None);
        }
        if choice == Choice::ResolveDrafts {
            show_explicit_draft_resolution(&directory);
            return Ok(None);
        }
        if matches!(choice, Choice::Migrate | Choice::MigrateSeveral) {
            let mut snapshots=vec![directory];
            if choice==Choice::MigrateSeveral {
                loop {
                    let picked = match pick_additional_snapshot() {
                        Ok(value) => value,
                        Err(_) => {
                            conflict_dialog("Export folder chooser unavailable",
                                "MuseBench could not open or read the additional export selection. No transfer started. Restart the chooser and select the exports again; keep the original exports intact.",
                                MB_OK | MB_ICONWARNING);
                            return Ok(None);
                        }
                    };
                    let Some(next)=picked else {
                        match additional_cancel_action(snapshots.len(), conflict_dialog(
                            "No additional export selected",
                            "Choose another folder?\n\nYes retries. No reviews the exports already selected when at least two are available. Cancel or Escape ends this migration without copying.",
                            MB_YESNOCANCEL|MB_DEFBUTTON2|MB_ICONINFORMATION)) {
                            AdditionalCancel::Retry => continue,
                            AdditionalCancel::Review => break,
                            AdditionalCancel::Stop => return Ok(None),
                        }
                    };
                    snapshots.push(next);
                    if snapshots.len()==6 {break;}
                    match conflict_dialog("Combine reviewed exports","Choose another export?\n\nSelect at most one export per category: Code, Work, Sites, Finance, preferences or Personal pins. Up to six exports can be combined. In Work, Review Work library export creates a chooser export of saved supported items and revisions. If the library cannot be exported, save individual items with Save portable Work project or Save project with version history, then use Import Work project in the destination. Individual project files are not chooser snapshots.\n\nYes: choose another folder. No: review these exports. Cancel or Escape stops without copying.",MB_YESNOCANCEL|MB_DEFBUTTON2|MB_ICONINFORMATION) {
                        IDYES=>continue,IDNO=>break,_=>return Ok(None),
                    }
                }
            }
            return migrate_to_native(&snapshots,runtime);
        }
        if choice == Choice::Rollback {
            rollback_native_migration(&directory);
            return Ok(None);
        }
        let mut random = [0u8; 16];
        if choice == Choice::Create {
            getrandom::fill(&mut random).map_err(|_| "Secure profile name generation failed")?;
        }
        Ok(Some(synthetic_args(choice, directory, random)?))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum AdditionalCancel { Retry, Review, Stop }
fn additional_cancel_action(count: usize, result: MESSAGEBOX_RESULT) -> AdditionalCancel {
    if result == IDYES { AdditionalCancel::Retry }
    else if result == IDNO && count >= 2 { AdditionalCancel::Review }
    else { AdditionalCancel::Stop }
}

#[cfg(test)]
mod additional_cancel_tests {
    use super::*;
    #[test]
    fn cancellation_can_retry_or_review_only_a_batch() {
        assert_eq!(additional_cancel_action(1, IDYES), AdditionalCancel::Retry);
        assert_eq!(additional_cancel_action(1, IDNO), AdditionalCancel::Stop);
        assert_eq!(additional_cancel_action(2, IDNO), AdditionalCancel::Review);
        assert_eq!(additional_cancel_action(2, IDCANCEL), AdditionalCancel::Stop);
    }
}

fn pick_additional_snapshot()->Result<Option<PathBuf>,Box<dyn std::error::Error>> {
    unsafe {
        let dialog:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(windows::core::w!("Choose another saved MuseBench export"))?;
        dialog.SetOkButtonLabel(windows::core::w!("Continue"))?;
        dialog.SetOptions(FOS_PICKFOLDERS|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_NOCHANGEDIR|FOS_NODEREFERENCELINKS|FOS_DONTADDTORECENT)?;
        if let Err(e)=dialog.Show(None) {if e.code().0 as u32==0x800704c7{return Ok(None);}return Err(e.into());}
        let selected=dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value=selected.to_string();
        CoTaskMemFree(Some(selected.0.cast()));
        Ok(Some(PathBuf::from(value?)))
    }
}

fn choose_migration_destination(snapshots: &[&std::path::Path]) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)? };
    let controls: IFileDialogCustomize = dialog.cast()?;
    const OPTIONS: u32 = 101;
    const CREATE: u32 = 1;
    const EXISTING: u32 = 2;
    let (directory, mode) = unsafe {
        dialog.SetTitle(windows::core::w!("Choose the migration destination"))?;
        dialog.SetOkButtonLabel(windows::core::w!("Continue"))?;
        controls.AddRadioButtonList(OPTIONS)?;
        controls.AddControlItem(OPTIONS, CREATE, windows::core::w!("Create a new native profile inside this folder"))?;
        controls.AddControlItem(OPTIONS, EXISTING, windows::core::w!("Use this existing empty native profile"))?;
        controls.SetSelectedControlItem(OPTIONS, CREATE)?;
        dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS | FOS_DONTADDTORECENT)?;
        if let Err(error)=dialog.Show(None) {
            if error.code().0 as u32==0x800704c7 {return Ok(None);}
            return Err(error.into());
        }
        let selected=dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value=selected.to_string();CoTaskMemFree(Some(selected.0.cast()));
        (PathBuf::from(value?), controls.GetSelectedControlItem(OPTIONS)?)
    };
    if mode == EXISTING { return Ok(Some(directory)); }
    if mode != CREATE { return Err("Unknown migration destination selection".into()); }
    let fixtures=snapshots.iter().map(|p|p.parent().and_then(std::path::Path::parent).ok_or("Missing snapshot fixture")).collect::<Result<Vec<_>,_>>()?;
    let mut random = [0u8; 16];
    getrandom::fill(&mut random)?;
    let args = synthetic_args(Choice::Create, directory, random)?;
    let intent = super::ordinary_launch_intent(&args)?;
    let path = intent.profile_request().path().to_owned();
    let message = format!("Create an empty native profile at {}?\n\nIf you cancel the migration later, the new profile will remain here.", migration_display(&path.display().to_string()));
    if conflict_dialog("Create migration destination", &message, MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION) != IDOK {
        return Ok(None);
    }
    if let Err(error) = musebench_platform::ordinary_profile::create_empty_migration_destination_for_sources(intent.profile_request(), intent.scope(), &fixtures) {
        let message = destination_creation_advice(&error);
        let _ = conflict_dialog("Could not create the migration destination", message, MB_OK | MB_ICONWARNING);
        return Ok(None);
    }
    Ok(Some(path))
}

fn destination_creation_advice(error: &musebench_platform::ordinary_profile::ProfileError) -> &'static str {
    use musebench_platform::ordinary_profile::ProfileError;
    match error {
        ProfileError::ProtectedProfile => "Choose a different local parent folder outside protected application-data locations. The export folder is the source, not the destination. No transfer started; a partially created destination may remain. Keep existing files intact.",
        ProfileError::Collision => "The proposed destination already exists or is not empty. Choose a different parent or an existing empty native profile. No transfer started; keep existing files intact.",
        ProfileError::MissingEntry => "A required folder is missing or no longer accessible. Check the selected parent and export, then restart the chooser. No transfer started; a partially created destination may remain.",
        ProfileError::UnsupportedDriveMapping | ProfileError::AmbiguousDriveMapping | ProfileError::MappingChanged | ProfileError::RootIdentityUnavailable | ProfileError::IdentityChanged => "The parent, export or drive identity could not be verified. Check the selected locations and use a stable local drive. No transfer started; a partially created destination may remain. Keep its contents intact.",
        _ => "MuseBench could not create the destination safely. Select a separate local parent folder and try again. No transfer started; a partially created destination may remain. Keep its contents intact.",
    }
}

#[cfg(test)]
mod destination_creation_advice_tests {
    use super::*;
    use musebench_platform::ordinary_profile::ProfileError;
    #[test]
    fn wrong_folder_guidance_preserves_partial_destination() {
        assert!(destination_creation_advice(&ProfileError::ProtectedProfile).contains("source, not the destination"));
        assert!(destination_creation_advice(&ProfileError::Collision).contains("not empty"));
        assert!(destination_creation_advice(&ProfileError::IdentityChanged).contains("partially created"));
        assert!(destination_creation_advice(&ProfileError::MissingEntry).contains("No transfer started"));
    }
}

fn migration_display(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\0' => result.push_str("\\0"),
            '\n' | '\t' => result.push(c),
            c if c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') => result.extend(c.escape_default()),
            c => result.push(c),
        }
    }
    result
}
// The comparison stays held while every piece is displayed. Wrapping never
// drops a character, including a long unbroken line.
fn migration_pages(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    let (mut columns, mut lines) = (0, 1);
    for c in migration_display(text).chars() {
        if columns == 90 && c != '\n' {
            page.push('\n');
            lines += 1;
            columns = 0;
        }
        if lines > 14 {
            pages.push(std::mem::take(&mut page));
            lines = 1;
        }
        page.push(c);
        if c == '\n' {
            lines += 1;
            columns = 0;
        } else {
            columns += 1;
        }
    }
    if !page.is_empty() || pages.is_empty() { pages.push(page); }
    pages
}
fn show_migration_pages(title:&str,text:&str)->bool {
    let pages=migration_pages(text);for (index,page) in pages.iter().enumerate(){let heading=format!("{title} — {} of {}",index+1,pages.len());let body=format!("{page}\n\nOK: continue. Cancel or Escape: stop without committing.");if conflict_dialog(&heading,&body,MB_OKCANCEL|MB_DEFBUTTON2|MB_ICONINFORMATION)!=IDOK{return false;}}true
}
fn migration_reason(error: &musebench_platform::storage::StorageError) -> &'static str {
    match error.0 {
        "BUSY" => "A selected folder is in use. Close any other window using it before trying again.",
        "PATH_UNSAFE" | "STALE_OWNER" => "A folder changed or its ownership could not be verified.",
        "UNSUPPORTED" => "A selected export or store is unsupported or exceeds the transfer limits.",
        "CORRUPT" | "CONFLICT" => "The required files or receipts are incomplete, changed or inconsistent.",
        "CLEANUP_UNKNOWN" => "Staging cleanup could not be confirmed. Keep the destination and all receipts intact. Review rollback for this destination before taking further action.",
        "INTERRUPTED" => "The transfer stopped before the final receipt was published.",
        "PARTIAL_OUTPUT" => "A destination file is shorter than its recorded intended output.",
        _ => "MuseBench could not safely access the selected folders or receipts.",
    }
}

// Storage errors intentionally group several causes. Do not claim a specific
// modified file or missing intent unless the storage owner reports that fact.
fn rollback_advice(code: &str, committing: bool) -> &'static str {
    if committing {
        return "Rollback may have removed some verified items before it stopped. Keep all remaining files and receipts intact. Select this same destination and review rollback again; the review checks what remains.";
    }
    match code {
        "CLEANUP_UNKNOWN" => "Staging cleanup could not be confirmed. Keep the destination and all receipts intact. Review this destination again when its location is stable. Do not remove uncertain items.",
        "PARTIAL_OUTPUT" => "This rollback review could not proceed. A previous attempt may already have removed some verified items. A nonempty destination file is shorter than the intended output and may be incomplete or changed. Its ownership and contents cannot be safely resolved automatically. Keep it and all receipts intact; do not delete, overwrite or resume the file. Use a separate empty profile for a new migration, or retain this destination for further review.",
        "CONFLICT" => "This rollback review could not proceed. A previous attempt may already have removed some verified items. A destination item, its identity or its ownership evidence could not be reconciled. It may have changed, be incomplete, or lack an intent. Keep all files and receipts intact; do not remove or overwrite uncertain items. Reopen the same destination to review again, or use a new empty profile for a separate migration.",
        "CORRUPT" => "This rollback review could not proceed. A previous attempt may already have removed some verified items. A migration receipt or required record is missing, unreadable or inconsistent. Keep the destination and all receipts intact. Check that the selected folder is the migration destination; do not guess which files are owned.",
        "PATH_UNSAFE" | "STALE_OWNER" => "This rollback review could not proceed because the destination path or identity could not be verified. Keep its contents intact, check the selected destination and drive, then review again when the location is stable.",
        "BUSY" => "This rollback review could not proceed because a required folder is in use. A previous attempt may already have removed some verified items. Keep the destination intact and review again once it is no longer in use.",
        _ => "This rollback review could not be completed. A previous attempt may already have removed some verified items. Keep the destination and receipts intact, check the selected profile folder and access, then review again. Do not delete uncertain items.",
    }
}
#[cfg(test)]
mod rollback_advice_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn recovery_guidance_preserves_uncertainty_and_retry() {
        assert!(rollback_advice("PARTIAL_OUTPUT",false).contains("may be incomplete or changed"));
        assert!(rollback_advice("PARTIAL_OUTPUT",false).contains("do not delete"));
        assert!(rollback_advice("CONFLICT",false).contains("may have changed"));
        assert!(rollback_advice("CORRUPT",false).contains("missing"));
        assert!(rollback_advice("PATH_UNSAFE",false).contains("identity"));
        assert!(rollback_advice("IO",true).contains("may have removed"));
        assert!(rollback_advice("CONFLICT",false).contains("do not remove"));
        for code in ["PARTIAL_OUTPUT", "CONFLICT", "CORRUPT", "PATH_UNSAFE", "STALE_OWNER", "BUSY", "IO"] {
            let advice = rollback_advice(code, false);
            assert!(!advice.contains("Rollback did not start"), "{code}");
            assert!(advice.contains("review"), "{code}");
        }
        assert!(rollback_advice("CONFLICT", false).contains("previous attempt may already have removed"));
        assert!(rollback_advice("IO", true).contains("may have removed"));
    }
}

fn migration_error(title: &str, error: &musebench_platform::storage::StorageError, advice: &str) {
    let body = format!("{}\n\n{advice}", migration_reason(error));
    conflict_dialog(title, &body, MB_OK | MB_ICONWARNING);
}

fn offer_recovery(title: &str, reason: &str, destination: &std::path::Path) {
    let path = format!("Destination profile\n{}", destination.display());
    let mut pages = migration_pages(&path);
    let location = if pages.len() == 1 {
        pages.pop().unwrap_or_default()
    } else {
        if !show_migration_pages(title, &format!("{reason}\n\n{path}")) { return; }
        "Destination profile shown on the previous pages.".to_owned()
    };
    let message = format!(
        "{reason}\n\n{location}\n\nKeep the destination and its receipts intact. Review rollback for this profile now?\n\nYes checks the receipts and files. Removing any files requires a separate confirmation.\n\nTo review later, select this destination in MuseBench and choose “Review and roll back a previous native migration”."
    );
    if conflict_dialog(title, &message, MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONWARNING) == IDYES {
        rollback_native_migration(destination);
    }
}
#[path = "ordinary_migration_selection.rs"]
mod selection;

fn migrate_to_native(snapshots:&[PathBuf],runtime:Option<&musebench_platform::process::WorkRehomeRuntime>)->Result<Option<Vec<String>>,Box<dyn std::error::Error>> {
    use musebench_platform::storage::{LocalMigrationBatch,LocalMigrationPreparation};
    enum Preparation { Single(LocalMigrationPreparation), Multiple(LocalMigrationBatch) }
    let mut sources=Vec::new();
    for snapshot in snapshots {
        let mut source = match musebench_platform::storage::review_local_migration_source(snapshot) {
            Ok(source) => source,
            Err(error) => {
                migration_error("Migration source unavailable", &error, "No transfer started. Choose a complete export folder and keep the original profile intact.");
                return Ok(None);
            }
        };
        if source.choices().is_empty() {
            show_migration_pages("Migration source review", source.summary());
            return Ok(None);
        }
        source.offer_schedule_templates();
        sources.push(source);
    }
    let paths=sources.iter().map(|s|s.source_snapshot()).collect::<Vec<_>>();
    let reviewed_paths = paths.iter().map(|p| format!("Reviewed snapshot: {}", p.display())).collect::<Vec<_>>().join("\n");
    let destination = match choose_migration_destination(&paths) {
        Ok(Some(destination)) => destination,
        Ok(None) => return Ok(None),
        Err(_) => {
            conflict_dialog("Destination chooser unavailable",
                "MuseBench could not complete the destination selection. No transfer started. Restart the chooser and select the exports and destination again. If an empty profile was created, it may remain in the chosen folder.",
                MB_OK | MB_ICONWARNING);
            return Ok(None);
        }
    };
    let result=if sources.len()==1 {
        musebench_platform::storage::prepare_local_migration_from_review(sources.pop().ok_or("Missing source")?,&destination).map(Preparation::Single)
    } else {
        musebench_platform::storage::prepare_local_migration_batch(sources,&destination).map(Preparation::Multiple)
    };
    let preparation = match result {
        Ok(value) => value,
        Err(error) => {
            migration_error("Migration preparation unavailable", &error,
                "No transfer started. Choose at most one export per category: Code, Work, Sites, Finance, preferences or Personal pins, and a separate empty native profile. A profile created in this step remains available; restart the chooser to try again.");
            return Ok(None);
        }
    };
    let (summary,choices)=match &preparation{Preparation::Single(p)=>(p.summary(),p.choices()),Preparation::Multiple(p)=>(p.summary(),p.choices())};
    let overview = format!("Source snapshot review\n\n{summary}");
    if !show_migration_pages("Review native migration", &overview) || choices.is_empty() { return Ok(None); }
    let selected = loop {
        let Some(selected) = selection::choose(choices) else { return Ok(None); };
        if selected.is_empty() {
            if conflict_dialog("No stores selected", "Choose again?\n\nNo, Cancel or Escape ends the review without copying any stores.",
                MB_YESNOCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION) == IDYES { continue; }
            return Ok(None);
        }
        let selection = selection::summary(choices, &selected);
        let plan = format!("{reviewed_paths}\nDestination: {}\n\n{selection}", destination.display());
        if !show_migration_pages("Final migration review", &plan) { return Ok(None); }
        match conflict_dialog("Confirm native migration",
            "Commit the reviewed migration to this selected destination?\n\nYes copies the reviewed items once. No resets the choices for another review of these exports. Cancel or Escape exits without copying.",
            MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONWARNING) {
            IDYES => break selected,
            IDNO => continue,
            _ => return Ok(None),
        }
    };
    // Preserve only aggregate reviewed-choice counts for the completion receipt.
    let completion_detail = migration_completion_detail(&selected, choices.len());
    let commit = match preparation {
        Preparation::Multiple(batch)=>batch.commit(&selected),
        Preparation::Single(preparation)=>match runtime {
            #[cfg(not(feature = "standalone"))]
            Some(runtime) => preparation.commit_with_work(&selected, runtime),
            _ => preparation.commit(&selected),
        },
    };
    let result = match commit {
        Ok(value) => value,
        Err(error) => {
            offer_recovery("Migration outcome not confirmed", migration_reason(&error), &destination);
            return Ok(None);
        }
    };
    let summary=format!("Migration completed.\n\nNative profile: {}\nReceipt: {}\n\n{}\n\nOpen this destination now?\nYes: open it using the existing native profile owner. No or Cancel: finish without opening.",migration_display(&result.profile_path.display().to_string()),migration_display(&result.receipt_path.display().to_string()),completion_detail);
    if conflict_dialog("Migration complete",&summary,MB_YESNOCANCEL|MB_DEFBUTTON2|MB_ICONINFORMATION)==IDYES{return synthetic_args(Choice::Open,result.profile_path,[0;16]).map(Some);}Ok(None)
}
fn migration_completion_detail(selected:&[String], offered:usize)->String {
    let mut text=format!("Reviewed choices: {} selected; {} not selected. Items not selected remain at their source. Keep the original export and this receipt.",
        selected.len(),offered.saturating_sub(selected.len()));
    if selected.iter().any(|id|id=="code-detached") {
        text.push_str("\n\nCode chats and drafts open in detached folders. Reconnect repositories, review recovered files, and grant access again.");
    }
    text.push_str("\n\nTo undo this migration, select this destination and review migration rollback; removal requires a separate confirmation.");
    text
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn migration_completion_distinguishes_skipped_choices_and_detached_code() {
    let code=migration_completion_detail(&["code-detached".into()],3);
    assert!(code.contains("1 selected; 2 not selected"));
    assert!(code.contains("detached folders"));
    assert!(code.contains("separate confirmation"));
    assert!(!migration_completion_detail(&["personal-pins".into()],1).contains("detached folders"));
}

fn rollback_native_migration(destination:&std::path::Path) {
    let review = match musebench_platform::storage::prepare_local_rollback(destination) {
        Ok(value) => value,
        Err(error) => {
            migration_error("Rollback preparation unavailable", &error, rollback_advice(error.0, false));
            return;
        }
    };
    let mut plan = format!("Review rollback for this destination\n{}\n\n{}", destination.display(), review.summary());
    if review.is_complete() {
        let pages = migration_pages(&plan);
        for (index, page) in pages.iter().enumerate() {
            let last = index + 1 == pages.len();
            let buttons = if last { MB_OK } else { MB_OKCANCEL };
            if conflict_dialog("Migration rollback complete", page, buttons | MB_ICONINFORMATION) != IDOK { break; }
        }
        return;
    }
    let files = review.remaining_files();
    let dirs = review.remaining_directories();
    let action = if files == 0 && dirs == 0 {
        "Yes records completion without removing any files or folders.".to_owned()
    } else {
        plan.push_str("\n\nThe original export stays intact. Cancel if you need to keep changes made in this destination.");
        format!("Yes removes the verified items from this destination.\nFiles • {files}\nFolders • {dirs}")
    };
    if !show_migration_pages("Review migration rollback", &plan) { return; }
    let question = format!("Apply the reviewed rollback for this destination?\n\n{action}\n\nNo, Cancel or Escape leaves the destination unchanged.");
    if conflict_dialog("Confirm migration rollback", &question, MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONWARNING) != IDYES { return; }
    match review.commit() {
        Ok(()) => {
            conflict_dialog("Migration rollback complete", "The reviewed rollback completed. Keep the receipts with the destination folder. Use a new profile for another migration.", MB_OK | MB_ICONINFORMATION);
        }
        Err(error) => migration_error("Rollback outcome not confirmed", &error, rollback_advice(error.0, true)),
    }
}

#[cfg(feature = "standalone")]
fn bootstrap_failure_advice(failure: super::ordinary_startup_view::BootstrapFailure) -> &'static str {
    use super::ordinary_startup_view::BootstrapFailure::*;
    match failure {
        NoSavedSidebar => "The saved workspace sidebar was not available. Check that this is the intended native profile and that its files are accessible.",
        InvalidSidebar => "The saved workspace sidebar could not be decoded. The data may require a different supported workspace version or may be incomplete.",
        ReadUnavailable => "MuseBench could not confirm the saved workspace read. The profile may be busy, changed, unsupported or inaccessible; the cause was not determined.",
        NewWorkspaceUnavailable => "The new workspace could not be initialized or verified. Its folder may remain at the selected location.",
    }
}
#[cfg(feature = "standalone")]
pub(super) fn show_bootstrap_failure(failure: super::ordinary_startup_view::BootstrapFailure) {
    let message=format!("{}\n\nKeep the profile and its files intact. Reopen the chooser after checking the location. If a migration was interrupted, select its destination and review migration rollback.",bootstrap_failure_advice(failure));
    conflict_dialog("Native workspace unavailable",&message,MB_OK|MB_ICONWARNING);
}
#[cfg(all(test, feature = "standalone"))]
mod bootstrap_failure_tests {
    use super::*;
    use super::super::ordinary_startup_view::BootstrapFailure::*;
    #[test]
    fn guidance_does_not_claim_an_unverified_cause() {
        assert!(bootstrap_failure_advice(NoSavedSidebar).contains("not available"));
        assert!(bootstrap_failure_advice(InvalidSidebar).contains("may"));
        assert!(bootstrap_failure_advice(ReadUnavailable).contains("not determined"));
        assert!(bootstrap_failure_advice(NewWorkspaceUnavailable).contains("may remain"));
    }
}

fn profile_failure_advice(error: &musebench_platform::ordinary_profile::ProfileError) -> &'static str {
    use musebench_platform::ordinary_profile::ProfileError;
    match error {
        ProfileError::MissingEntry => "A required profile entry is missing. Check that you selected the native profile folder, then reopen the chooser.",
        ProfileError::Collision => "The proposed new profile folder already exists. Reopen the chooser and select a parent folder for a new profile.",
        ProfileError::ProtectedProfile => "This location cannot be used for a new native profile. Reopen the chooser and select a different parent folder.",
        ProfileError::UnsupportedDriveMapping | ProfileError::AmbiguousDriveMapping | ProfileError::MappingChanged | ProfileError::RootIdentityUnavailable => "The folder's drive mapping or identity could not be verified. Check that the drive is available and unchanged, then reopen the chooser.",
        ProfileError::IdentityChanged => "The folder or its identity changed during opening. Keep its contents intact and reopen the chooser after the location is stable.",
        _ => "The profile could not be opened safely. Check the selected folder and access, then reopen the chooser.",
    }
}
pub(super) fn show_profile_open_failure(error: &musebench_platform::ordinary_profile::ProfileError) {
    let message = format!("{}\n\nKeep the existing profile and its files intact. If this is an incomplete migration, select its destination and choose ‘Review and roll back a previous native migration’.", profile_failure_advice(error));
    conflict_dialog("Native profile unavailable", &message, MB_OK | MB_ICONWARNING);
}
pub(super) fn show_unknown_cleanup() {
    conflict_dialog("Native profile needs attention", "The previous process cleanup could not be confirmed. Keep the profile intact and do not start another operation until cleanup is confirmed.", MB_OK | MB_ICONWARNING);
}
pub(super) fn show_profile_start_failure() {
    conflict_dialog("Native profile unavailable", "MuseBench could not finish opening the selected profile. Keep the profile and its files intact. Reopen the chooser and check the selected folder. If a migration was interrupted, select its destination and review migration rollback.", MB_OK | MB_ICONWARNING);
}

#[cfg(test)]
mod profile_failure_tests {
    use super::*;
    use musebench_platform::ordinary_profile::ProfileError;
    #[test]
    fn opening_failures_offer_specific_safe_next_steps() {
        assert!(profile_failure_advice(&ProfileError::MissingEntry).contains("native profile folder"));
        assert!(profile_failure_advice(&ProfileError::Collision).contains("already exists"));
        assert!(profile_failure_advice(&ProfileError::IdentityChanged).contains("intact"));
        assert!(profile_failure_advice(&ProfileError::UnsupportedDriveMapping).contains("drive"));
    }
}

pub(super) fn show_pending_project_check() {
    let message=musebench_platform::process::ProcessError::ProjectCheckRecoveryRequired.to_string();
    let _=conflict_dialog("Project check recovery",&message,MB_OK|MB_ICONWARNING);
}

fn recovery_target(selected: &[String]) -> Option<&std::path::Path> {
    // Only the already admitted existing-profile request can supply a
    // recovery target. The rollback owner reopens and verifies it independently.
    let [mode, flag, path] = selected else { return None; };
    let path = std::path::Path::new(path);
    (mode == "--ordinary-code" && flag == "--existing-native-data-dir" && path.is_absolute()).then_some(path)
}

pub(super) fn show_incomplete_migration(selected: &[String]) {
    let title = "Profile migration needs attention";
    if let Some(path) = recovery_target(selected) {
        offer_recovery(title, "The migration records for this profile are incomplete or inconsistent.", path);
        return;
    }
    conflict_dialog(title, "Keep the profile and its receipts intact. Select the destination profile in MuseBench and choose “Review and roll back a previous native migration”.", MB_OK | MB_ICONWARNING);
}

fn review_pages(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut lines = Vec::new();
    let mut size = 0;
    for line in text.lines() {
        if !lines.is_empty() && (lines.len() >= 10 || size + line.len() > 1500) {
            pages.push(lines.join("\n"));
            lines.clear();
            size = 0;
        }
        size += line.len() + 1;
        lines.push(line);
    }
    if !lines.is_empty() {
        pages.push(lines.join("\n"));
    }
    pages
}

fn show_migration_review(directory: &std::path::Path) {
    // Package validation precedes this chooser. Selection grants no migration
    // authority; the real fixture owner validates the selected path and marker.
    let review = musebench_platform::storage::review_migration_snapshot(directory);
    let (text, icon) = match &review {
        Ok(review) => (review.text().to_owned(), MB_ICONINFORMATION),
        Err(error) => {
            let reason=match error.0 {
                "BUSY"=>"The disposable fixture is already owned by another operation. Close that operation before reviewing.",
                "PATH_UNSAFE"=>"The selected folder is not a safe disposable snapshot. Installed profiles, links and aliased files cannot be reviewed here.",
                "UNSUPPORTED"=>"This snapshot exceeds the review bounds or uses an unsupported store registry or format.",
                "CORRUPT"|"CONFLICT"=>"Snapshot contents or records are incomplete, changed, or inconsistent.",
                "STALE_OWNER"=>"The selected snapshot identity changed during review.",
                "IO"=>"Snapshot files or the existing ownership lock could not be read. Nothing was created or repaired.",
                _=>"Choose a snapshot ID folder directly under stages in a marked disposable migration fixture.",
            };
            (format!("Migration review unavailable.\n\n{reason}\n\nNo restore, rollback, profile launch, or promotion was performed."),MB_ICONWARNING)
        }
    };
    let pages = review_pages(&text);
    for (index, page) in pages.iter().enumerate() {
        let title = wide(&format!(
            "Disposable snapshot review — {} of {}",
            index + 1,
            pages.len()
        ));
        let body = wide(&format!(
            "{page}\n\nRead-only observations. No restore or promotion."
        ));
        let buttons = if index + 1 == pages.len() {
            MB_OK
        } else {
            MB_OKCANCEL
        };
        let answer = unsafe {
            MessageBoxW(
                None,
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                buttons | icon,
            )
        };
        if answer == IDCANCEL {
            break;
        }
    }
    // Keep the original read lease and file guards through the complete dialog.
    drop(review);
}

fn show_migration_rehearsal(directory: &std::path::Path) {
    // The storage owner validates this marked fixture and creates a new
    // sibling only after the selected snapshot passes its closed checks.
    let rehearsal = musebench_platform::storage::rehearse_migration_snapshot(directory);
    let (message, icon) = match &rehearsal {
        Ok(result) => (result.text().to_owned(), MB_ICONINFORMATION),
        Err(error) => {
            let reason=match error.0 {
                "BUSY"=>"The disposable fixture is already owned by another operation.",
                "PATH_UNSAFE"|"STALE_OWNER"=>"The selected fixture or source changed, or is not a safe disposable fixture.",
                "UNSUPPORTED"=>"This snapshot has protected, opaque, unresolved or unsupported content, or exceeds the rehearsal limits.",
                "CORRUPT"|"CONFLICT"=>"Snapshot contents or the copied bytes are incomplete or inconsistent.",
                _=>"The snapshot or its new staging workspace could not be safely accessed.",
            };
            (format!("Restore rehearsal did not complete.\n\n{reason}\n\nThe original profile was not changed or promoted. Any incomplete staging folder remains for inspection."),MB_ICONWARNING)
        }
    };
    let title = wide("Disposable restore rehearsal");
    let body = wide(&message);
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | icon,
        );
    }
    // The original lease, source, destination, and output guards remain held
    // until the user dismisses the resulting status.
    drop(rehearsal);
}
fn show_draft_reconciliation(directory: &std::path::Path) {
    show_draft_result(musebench_platform::storage::reconcile_migration_drafts(directory));
}
fn show_draft_result(result: Result<musebench_platform::storage::DraftReconciliation, musebench_platform::storage::StorageError>) {
    let (message, icon) = match &result {
        Ok(result) => (result.text().to_owned(), MB_ICONINFORMATION),
        Err(error) => {
            let reason = match error.0 {
                "BUSY" => "The disposable fixture is owned by another operation.",
                "PATH_UNSAFE" | "STALE_OWNER" => "A fixture path or retained input identity is unsafe or changed.",
                "UNSUPPORTED" => "One authenticated candidate and all three bounded authoritative draft tables are required. Protected, opaque, malformed, ambiguous or unsupported inputs cannot be reconciled.",
                "CORRUPT" | "CONFLICT" => "Input records or output readback were inconsistent.",
                _ => "The retained inputs or new offline output could not be safely accessed.",
            };
            (format!("Draft reconciliation did not complete.\n\n{reason}\n\nOriginal, sealed snapshot, candidate and active pointer were not changed. Any incomplete new stage remains for inspection; it is not a completed result."), MB_ICONWARNING)
        }
    };
    let pages = review_pages(&message);
    for (index, page) in pages.iter().enumerate() {
        let title = wide(&format!("Detached draft rehearsal — {} of {}", index + 1, pages.len()));
        let body = wide(page);
        let answer = unsafe { MessageBoxW(None, PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), icon | if index + 1 == pages.len() { MB_OK } else { MB_OKCANCEL }) };
        if answer == IDCANCEL { break; }
    }
    // All three input and output guards remain held through the status pages.
    drop(result);
}
const DRAFT_PAGE_COLUMNS: usize = 80;
const DRAFT_PAGE_LINES: usize = 14;
const DRAFT_INLINE_BYTES: usize = 960;

fn escaped_unit_width(remaining: &str) -> usize {
    // The storage display uses char::escape_default. Keep each escape together when wrapping.
    if let Some(hex) = remaining.strip_prefix("\\u{") {
        if let Some(close) = hex.find('}') {
            return 3 + close + 1;
        }
    }
    let count = if remaining.starts_with('\\') { 2 } else { 1 };
    remaining.chars().take(count).map(char::len_utf8).sum()
}

fn draft_review_lines(display: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    for line in display.split('\n') {
        let (mut start, mut end) = (0, 0);
        while end < line.len() {
            let width = escaped_unit_width(&line[end..]);
            if end - start + width > DRAFT_PAGE_COLUMNS {
                lines.push(&line[start..end]);
                start = end;
            }
            end += width;
        }
        lines.push(&line[start..]);
    }
    lines
}

fn conflict_dialog(title: &str, body: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let title = wide(title);
    let body = wide(body);
    unsafe { MessageBoxW(None, PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), style) }
}

fn review_draft_choice(
    row: &DraftConflict,
    heading: &str,
    mut show: impl FnMut(&str, &str, MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT,
) -> Option<DraftResolution> {
    let choose = MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONINFORMATION;
    match show(
        heading,
        "Yes: review the sealed base, original and candidate.\nNo: skip this conflict and leave it unresolved.\nCancel or Escape: exit without creating a result.",
        choose,
    ) {
        IDYES => {}
        IDNO => return Some(DraftResolution::Unresolved),
        _ => return None,
    }

    let mut sides = vec![
        ("SEALED BASE", row.base.as_str()),
        ("ORIGINAL", row.original.as_str()),
        ("CANDIDATE", row.candidate.as_str()),
    ];
    if let Some(combined) = &row.combined {
        sides.push(("COMBINED PREVIEW", combined.as_str()));
    }
    let mut comparison = String::new();
    if sides.iter().map(|(_, text)| text.len()).sum::<usize>() <= DRAFT_INLINE_BYTES {
        for (side, display) in sides {
            comparison.push_str(&format!("{side}\n{}\n\n", draft_review_lines(display).join("\n")));
        }
    } else {
        let mut pages = Vec::new();
        for (side, display) in sides {
            let lines = draft_review_lines(display);
            let page_count = lines.len().div_ceil(DRAFT_PAGE_LINES);
            for (index, page) in lines.chunks(DRAFT_PAGE_LINES).enumerate() {
                pages.push((format!("{side} - page {} of {page_count}", index + 1), page.join("\n")));
            }
        }
        let mut index = 0;
        while let Some((label, text)) = pages.get(index) {
            let title = format!("{heading} - {label}");
            let next = if index + 1 == pages.len() { "choose a side" } else { "next page" };
            if index == 0 {
                let body = format!("{text}\n\nLine wraps are for display. Escapes are literal.\nOK: {next}. Cancel or Escape: exit without creating a result.");
                if show(&title, &body, MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION) != IDOK {
                    return None;
                }
                index += 1;
            } else {
                let body = format!("{text}\n\nLine wraps are for display. Escapes are literal.\nYes: {next}. No: previous page. Cancel or Escape: exit.");
                match show(&title, &body, choose) {
                    IDYES => index += 1,
                    IDNO => index -= 1,
                    _ => return None,
                }
            }
        }
        comparison.push_str("All pages of the sealed base, original and candidate were displayed.\n\n");
    }
    if row.combined.is_some() {
        comparison.push_str("The two edits affect separate lines. The combined draft keeps both edits and has no saved timestamp.\n\nYes: choose the COMBINED PREVIEW. No: choose one of the two sources instead. Cancel or Escape: exit without creating a result.");
        match show(heading, &comparison, choose) {
            IDYES => return Some(DraftResolution::Combined),
            IDNO => comparison.clear(),
            _ => return None,
        }
    }
    comparison.push_str("Yes: choose ORIGINAL. No: choose CANDIDATE.\nCancel or Escape: exit without creating a result.");
    let decision = match show(heading, &comparison, choose) {
        IDYES if row.original_deleted => DraftResolution::DeleteOriginal,
        IDNO if row.candidate_deleted => DraftResolution::DeleteCandidate,
        IDYES => DraftResolution::Original,
        IDNO => DraftResolution::Candidate,
        _ => return None,
    };
    if matches!(decision, DraftResolution::DeleteOriginal | DraftResolution::DeleteCandidate) {
        return match show(
            heading,
            "The selected side has no draft row. Record that deletion in the new detached rehearsal?\n\nNo: leave the conflict unresolved. Cancel or Escape: exit without creating a result.",
            MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONWARNING,
        ) {
            IDYES => Some(decision),
            IDNO => Some(DraftResolution::Unresolved),
            _ => None,
        };
    }
    Some(decision)
}

fn show_explicit_draft_resolution(directory: &std::path::Path) {
    use musebench_platform::storage::prepare_draft_conflicts;
    let title = "Local draft conflict review — detached result only";
    let consent = format!(
        "Review complete saved text locally, with explicit escapes for line breaks, control characters and non-ASCII characters. Up to 32 conflicts can be reviewed, with up to {} Unicode code points per side. You can preview and choose a combined draft when edits affect separate lines. Drafts with attachments and unsupported rows are withheld.\n\nA completed rehearsal creates a new detached result. Your original, sealed snapshot, candidate, previous stages and active pointer stay unchanged. Continue?",
        DraftConflict::MAX_CODE_POINTS_PER_SIDE,
    );
    if conflict_dialog(title, &consent, MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION) != IDOK {
        return;
    }
    let review = match prepare_draft_conflicts(directory) {
        Ok(review) => review,
        Err(error) => {
            show_draft_result(Err(error));
            return;
        }
    };
    let Some(choices) = draft_decisions(
        review.conflicts(), review.withheld_conflicts(), || review.remaining_seconds(), conflict_dialog,
    ) else { return };
    show_draft_result(review.resolve(&choices));
}

fn draft_decisions(
    rows: &[DraftConflict], (withheld, extra): (usize, usize),
    seconds: impl Fn() -> u64,
    mut show: impl FnMut(&str, &str, MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT,
) -> Option<Vec<DraftResolution>> {
    let title = "Review detached draft decisions";
    let choose = MB_YESNOCANCEL | MB_DEFBUTTON3 | MB_ICONINFORMATION;
    let mut choices = Vec::new();
    let label = |action: DraftResolution| match action {
        DraftResolution::Original => "Use original",
        DraftResolution::Combined => "Combine both edits",
        DraftResolution::Candidate => "Use candidate",
        DraftResolution::DeleteOriginal => "Keep original deletion",
        DraftResolution::DeleteCandidate => "Keep candidate deletion",
        DraftResolution::Unresolved => "Leave unresolved",
    };
    let remaining = || {
        let time = seconds();
        (time > 0).then(|| format!("{} min {} s remaining", time / 60, time % 60))
    };
    loop {
        for (index, row) in rows.iter().enumerate() {
            let Some(time) = remaining() else {
                show(title, "The review expired. Reopen it to check the latest saved drafts. No result was created.", MB_OK | MB_ICONWARNING);
                return None;
            };
            let heading = format!("Draft conflict {} of {} · {time}", index + 1, rows.len());
            if let Some(&action) = choices.get(index) {
                let prompt = format!("Current decision · {}\n\nChoose Yes to review this draft again or No to keep your decision. Cancel exits without creating a result.", label(action));
                match show(&heading, &prompt, choose) {
                    IDYES => {}
                    IDNO => continue,
                    _ => return None,
                }
            }
            let decision = review_draft_choice(row, &heading, &mut show)?;
            if index == choices.len() { choices.push(decision); }
            else { choices[index] = decision; }
        }
        let Some(time) = remaining() else {
            show(title, "The review expired. Reopen it to check the latest saved drafts. No result was created.", MB_OK | MB_ICONWARNING);
            return None;
        };
        let mut summary = format!("{time}\n\n");
        for action in [DraftResolution::Original, DraftResolution::Candidate, DraftResolution::Combined,
            DraftResolution::DeleteOriginal, DraftResolution::DeleteCandidate, DraftResolution::Unresolved] {
            let numbers = choices.iter().enumerate()
                .filter(|(_, choice)| **choice == action)
                .map(|(i, _)| (i+1).to_string()).collect::<Vec<_>>();
            if !numbers.is_empty() {
                summary.push_str(&format!("{} · drafts {}\n", label(action), numbers.join(", ")));
            }
        }
        let skipped = choices.iter().filter(|c| matches!(c, DraftResolution::Unresolved)).count();
        summary.push_str(&format!("\n{} conflicts will remain unresolved, including {withheld} with unsupported or overlong content and {extra} beyond the review limit.\n\nCreate a new detached result with these decisions and the unambiguous drafts? Original files stay unchanged.", skipped + withheld + extra));
        if choices.is_empty() {
            summary.push_str("\n\nThere are no individual choices to review. Cancel exits without writing.");
            return (show(title, &summary, MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONINFORMATION) == IDOK).then_some(choices);
        }
        summary.push_str("\n\nChoose No to revisit decisions. Cancel exits without writing.");
        match show(title, &summary, choose) {
            IDYES => return Some(choices),
            IDNO => continue,
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_only_reuses_an_existing_profile_request() {
        let directory = PathBuf::from(r"C:\fixtures\profile");
        let mut request = synthetic_args(Choice::Open, directory.clone(), [0; 16]).unwrap();
        assert_eq!(recovery_target(&request), Some(directory.as_path()));
        assert!(recovery_target(&request[..2]).is_none());
        assert!(recovery_target(&synthetic_args(Choice::Create, directory, [0; 16]).unwrap()).is_none());
        request[2] = r"..\another".into();
        assert!(recovery_target(&request).is_none());
    }

    #[test]
    fn migration_review_keeps_paths_and_direction_controls_visible() {
        let path = "C:\\folder\\\u{202e}item\u{2066}\u{200b}\\end";
        assert_eq!(migration_display(path), r"C:\folder\\u{202e}item\u{2066}\u{200b}\end");
    }

    #[test]
    fn draft_review_lines_preserve_each_display_escape_and_the_last_character() {
        let raw = format!("{}{}", "x".repeat(DRAFT_PAGE_COLUMNS - 1), "原😀\r\n\t\0\\u{26}end".repeat(200));
        let mut boundaries = std::collections::BTreeSet::new();
        let mut display = String::new();
        for character in raw.chars() {
            display.extend(character.escape_default());
            boundaries.insert(display.len());
        }
        let lines = draft_review_lines(&display);
        assert_eq!(lines[0], "x".repeat(DRAFT_PAGE_COLUMNS - 1));
        assert!(lines.len() > DRAFT_PAGE_LINES);
        let mut end = 0;
        for line in &lines {
            assert!(line.len() <= DRAFT_PAGE_COLUMNS);
            end += line.len();
            assert!(boundaries.contains(&end));
        }
        assert_eq!(lines.concat(), display);
        assert!(lines.last().unwrap().ends_with("end"));
    }

    #[test]
    fn draft_choice_is_reachable_only_after_all_three_long_sides_are_paged() {
        let row = DraftConflict {
            base: format!("{}\nend-base", "\\u{539f}".repeat(4000)),
            original: format!("{}\nend-original", "\\u{1f600}".repeat(4000)),
            candidate: format!("{}\nend-candidate", "\\u{754c}".repeat(4000)),
            combined: None,
            original_deleted: false,
            candidate_deleted: false,
        };
        let mut answers = vec![];
        let decision = review_draft_choice(&row, "Draft conflict", |heading, body, _| {
            if body.contains("choose ORIGINAL") {
                assert!(answers.ends_with(&["end-base", "end-original", "end-candidate"]));
                return IDNO;
            }
            for marker in ["end-base", "end-original", "end-candidate"] {
                if body.contains(marker) {
                    answers.push(marker);
                }
            }
            if heading.starts_with("Draft conflict - SEALED BASE - page 1 of ") {
                IDOK
            } else {
                IDYES
            }
        });
        assert!(matches!(decision, Some(DraftResolution::Candidate)));
        let mut steps = 0;
        let cancelled = review_draft_choice(&row, "Draft conflict", |_, body, _| {
            steps += 1;
            assert!(!body.contains("choose ORIGINAL"));
            match steps {
                1 => IDYES,
                2 => IDOK,
                3 => IDCANCEL,
                _ => panic!("Cancel must stop review immediately"),
            }
        });
        assert!(cancelled.is_none());
        assert_eq!(steps, 3);
    }

    #[test]
    fn small_draft_review_requires_a_distinct_confirmation_for_deletion() {
        let row = DraftConflict {
            base: "base text".into(),
            original: "has text".into(),
            candidate: "ABSENT".into(),
            combined: None,
            original_deleted: false,
            candidate_deleted: true,
        };
        let mut prompts = Vec::new();
        let result = review_draft_choice(&row, "Draft conflict", |_, body, _| {
            prompts.push(body.to_owned());
            match prompts.len() {
                1 => IDYES,
                2 => IDNO,
                3 => IDCANCEL,
                _ => panic!("Cancel must exit without a decision"),
            }
        });
        assert!(result.is_none());
        assert!(prompts[1].contains("base text"));
        assert!(prompts[1].contains("has text"));
        assert!(prompts[1].contains("ABSENT"));
        assert!(prompts[2].contains("Record that deletion"));
        assert!(matches!(
            review_draft_choice(&row, "Draft conflict", |_, _, _| IDNO),
            Some(DraftResolution::Unresolved)
        ));
    }

    #[test]
    fn long_review_is_paged_without_dropping_store_or_pointer_lines() {
        let original = (0..45)
            .map(|i| format!("Store observation {i}: hash verified; restore not authorized."))
            .collect::<Vec<_>>()
            .join("\n");
        let pages = review_pages(&original);
        assert_eq!(pages.len(), 5);
        assert_eq!(pages.join("\n"), original);
        assert!(pages
            .iter()
            .all(|page| page.lines().count() <= 10 && page.len() <= 1500));
    }
    #[test]
    fn migration_review_wraps_long_unicode_without_dropping_content() {
        let input=format!("{}end\0", "日本語🧭".repeat(2000));
        let pages=migration_pages(&input);
        assert!(pages.len()>1);
        assert_eq!(pages.join("").replace('\n',""), migration_display(&input));
        assert!(pages.iter().all(|page|page.lines().all(|line|line.chars().count()<=90)));
        assert!(pages.last().unwrap().contains("end\\0"));
    }

    #[test]
    fn chooser_is_explicit_and_builds_only_fixed_ordinary_requests() {
        assert!(selected(&[]).unwrap());
        assert!(!selected(&["--validate-package".into()]).unwrap());
        assert!(!selected(&["--ordinary-code".into()]).unwrap());
        assert!(selected(&[FLAG.into()]).unwrap());
        assert!(selected(&[FLAG.into(), "--validate-package".into()]).is_err());
        assert!(selected(&[FLAG.into(), FLAG.into()]).is_err());
        let created =
            synthetic_args(Choice::Create, PathBuf::from(r"C:\fixtures"), [0xab; 16]).unwrap();
        assert_eq!(
            created,
            [
                "--ordinary-code",
                "--new-native-data-dir",
                r"C:\fixtures\MuseBench-Native-abababababababababababababababab"
            ]
        );
        assert!(synthetic_args(Choice::Migrate,PathBuf::from(r"C:\fixtures"),[0;16]).is_err());
        assert!(synthetic_args(Choice::Rollback,PathBuf::from(r"C:\fixtures"),[0;16]).is_err());
        assert!(synthetic_args(
            Choice::Review,
            PathBuf::from(r"C:\fixtures\stages\snapshot"),
            [0; 16]
        )
        .is_err());
        assert!(synthetic_args(
            Choice::Rehearse,
            PathBuf::from(r"C:\fixtures\stages\snapshot"),
            [0; 16]
        ).is_err());
        assert!(synthetic_args(
            Choice::ReconcileDrafts,
            PathBuf::from(r"C:\fixtures\stages\snapshot"),
            [0; 16]
        ).is_err());
        let existing =
            synthetic_args(Choice::Open, PathBuf::from(r"C:\fixtures\profile"), [0; 16]).unwrap();
        assert_eq!(
            existing,
            [
                "--ordinary-code",
                "--existing-native-data-dir",
                r"C:\fixtures\profile"
            ]
        );
    }
}
