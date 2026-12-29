#[cfg(windows)]
fn run_ordinary_code(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let result = run_ordinary_admitted(args, None);
    if let Err(error) = &result { show_ordinary_start_failure(error.as_ref(),args); }
    result
}
#[cfg(windows)]
fn direct_migration_recovery(error:&(dyn std::error::Error + 'static)) -> bool {
    matches!(error.downcast_ref::<musebench_platform::process::ProcessError>(),
        Some(musebench_platform::process::ProcessError::MigrationRecoveryRequired))
}
#[cfg(all(test, windows))]
mod direct_migration_recovery_tests {
    use super::*;
    use musebench_platform::process::ProcessError;
    #[::core::prelude::v1::test]
    fn only_migration_recovery_errors_offer_rollback() {
        assert!(direct_migration_recovery(&ProcessError::MigrationRecoveryRequired));
        assert!(!direct_migration_recovery(&ProcessError::ProjectCheckRecoveryRequired));
        assert!(!direct_migration_recovery(&ProcessError::CleanupUnknown));
        assert!(!direct_migration_recovery(&ProcessError::Rejected));
    }
}
#[cfg(windows)]
fn run_ordinary_chooser(args:&[String])->Result<(),Box<dyn std::error::Error>> {
    let exe=std::env::current_exe()?;
    let inputs=ordinary_payload::OrdinaryPayload::for_window(&exe,args)?;
    #[cfg(not(feature = "standalone"))]
    let runtime=inputs.worker().cloned().map(musebench_platform::process::WorkRehomeRuntime::new);
    #[cfg(feature = "standalone")]
    let runtime:Option<musebench_platform::process::WorkRehomeRuntime>=None;
    // A packaged update replaces the application directory. Keep only the last
    // profile location in per-user package state, never its contents or tokens.
    let bookmark = managed_profile_bookmark();
    let remembered = bookmark.as_ref().and_then(|file| {
        let meta = std::fs::symlink_metadata(file).ok()?;
        if !meta.is_file() || meta.len() > 32768 { return None; }
        let path = std::fs::read_to_string(file).ok()?;
        let dir = std::path::Path::new(&path);
        if !dir.is_absolute() || path.starts_with(['/', '\\']) || !dir.is_dir() { return None; }
        Some(vec!["--ordinary-code".to_owned(), "--existing-native-data-dir".to_owned(), path])
    });
    let selected = match remembered {
        Some(args) => args,
        None => {
            let Some(choice) = ordinary_profile_chooser::choose(runtime.as_ref())? else { return Ok(()); };
            choice
        }
    };
    let result = run_ordinary_admitted(&selected, Some(inputs));
    if let Err(error) = &result { show_ordinary_start_failure(error.as_ref(),&selected); }
    result
}
// Commit the pointer only after successful admission and window creation.
// A forced shutdown must not truncate the previous profile location.
#[cfg(windows)]
fn remember_managed_profile(args: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    let [mode, flag, path] = args else { return Ok(()); };
    if mode != "--ordinary-code" || !matches!(flag.as_str(), "--new-native-data-dir" | "--existing-native-data-dir") {
        return Ok(());
    }
    let Some(file) = managed_profile_bookmark() else { return Ok(()); };
    if std::fs::read_to_string(&file).as_ref().ok() == Some(path) { return Ok(()); }
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut out = std::fs::File::create_new(&temp)?;
    out.write_all(path.as_bytes())?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(temp, file)
}
#[cfg(windows)]
fn managed_profile_bookmark() -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    let package = windows::ApplicationModel::Package::Current().ok()?;
    if package.Id().ok()?.Name().ok()?.to_string_lossy() != "FahadArfin.MuseBench.Native"
        || unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0 {
        return None;
    }
    let folder = windows::Storage::ApplicationData::Current().ok()?.LocalFolder().ok()?;
    Some(std::path::PathBuf::from(folder.Path().ok()?.to_os_string()).join("native-profile-path.txt"))
}
#[cfg(windows)]
fn show_ordinary_start_failure(error:&(dyn std::error::Error + 'static), selected:&[String]) {
    use musebench_platform::process::ProcessError;
    if direct_migration_recovery(error) {
        ordinary_profile_chooser::show_incomplete_migration(selected);
        return;
    }
    match error.downcast_ref::<ProcessError>() {
        Some(ProcessError::ProjectCheckRecoveryRequired) => ordinary_profile_chooser::show_pending_project_check(),
        Some(ProcessError::CleanupUnknown) => ordinary_profile_chooser::show_unknown_cleanup(),
        _ => {
            #[cfg(feature = "standalone")]
            if let Some(failure) = error.downcast_ref::<ordinary_startup_view::BootstrapFailure>() {
                ordinary_profile_chooser::show_bootstrap_failure(*failure);
                return;
            }
            if let Some(profile_error) = error.downcast_ref::<musebench_platform::ordinary_profile::ProfileError>() {
                ordinary_profile_chooser::show_profile_open_failure(profile_error);
            } else {
                ordinary_profile_chooser::show_profile_start_failure();
            }
        }
    }
}
include!("ordinary_launch_intent.rs");
#[cfg(windows)]
fn prepare_workspace(args: &[String], inputs: ordinary_payload::OrdinaryPayload)
    -> Result<ordinary_startup_view::WorkspaceStart, Box<dyn std::error::Error>>
{
    use musebench_platform::{ordinary_admission::OrdinaryProfileMode, ordinary_profile::OrdinaryProfile};
    use ordinary_startup_view::WorkspaceStart;
    use std::sync::Arc;
    let intent = ordinary_launch_intent(args)?;
    let profile=Arc::new(match intent.profile_request().mode(){
        OrdinaryProfileMode::New=>OrdinaryProfile::create(intent.profile_request(),intent.scope())?,
        OrdinaryProfileMode::Existing=>OrdinaryProfile::open_existing(intent.profile_request(),intent.scope())?,
    });
    WorkspaceStart::prepare(intent.profile_request().mode(),profile,inputs,intent.owner_generation().to_owned())
}

#[cfg(windows)]
fn run_ordinary_admitted(args: &[String], selected: Option<ordinary_payload::OrdinaryPayload>)
    -> Result<(), Box<dyn std::error::Error>>
{
    #[cfg(not(feature = "standalone"))]
    use ordinary_code_view::OrdinaryCodeView;
    use ordinary_startup_view::{OrdinaryStartupView, WorkspaceStart};
    // Overlap read-only validation with DirectWrite and DirectX initialization.
    // The chooser already owns a validated package. Never open a profile or
    // publish a window until the full inventory and every read guard are ready.
    let args = args.to_vec();
    let remember = selected.is_some() && managed_profile_bookmark().is_some();
    let pending = match selected {
        Some(package) => Ok(package),
        None => {
            let exe = std::env::current_exe()?;
            let flags = args.clone();
            Err(std::thread::Builder::new().name("Package verification".into()).spawn(move || {
                ordinary_payload::OrdinaryPayload::for_window(&exe, &flags)
                    .map_err(|error| error.to_string())
            })?)
        }
    };
    let failure = std::rc::Rc::new(std::cell::RefCell::new(None));
    let report = failure.clone();
    // The actor retains the original validated package, profile and worker.
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark,None,cx);
        if let Some(palette) = settings_destination::SystemContrast::read() {
            gpui_kit::component::Theme::update(cx, |theme| palette.apply(theme));
        }
        cx.on_window_closed(|cx,_|if cx.windows().is_empty(){cx.quit();}).detach();
        // Creating the DirectX swap chain can take several frames. Do that in
        // parallel with inventory hashing. Never show an unverified window,
        // initialize a profile early or let a failed admission render content.
        let options = WindowOptions {
            show: false,
            titlebar: Some(TitlebarOptions {
                title: Some("MuseBench".into()),
                appears_transparent: cfg!(all(windows, feature="standalone")),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None, size(px(1200.), px(850.)), cx,
            ))),
            app_id: Some(PILOT_ID.into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let ready = (|| -> Result<WorkspaceStart, Box<dyn std::error::Error>> {
                let inputs = match pending {
                    Ok(package) => package,
                    Err(worker) => worker.join().map_err(|_| "Package verification failed")??,
                };
                prepare_workspace(&args, inputs)
            })();
            let content: AnyView = match ready {
                #[cfg(not(feature = "standalone"))]
                Ok(WorkspaceStart::Full(actor)) =>
                    cx.new(|cx| OrdinaryCodeView::new(actor, window, cx)).into(),
                Ok(WorkspaceStart::Saved(saved)) =>
                    cx.new(|cx| OrdinaryStartupView::new(saved, window, cx)).into(),
                Err(error) => {
                    *report.borrow_mut() = Some(error);
                    let empty = cx.new(|_| gpui_kit::Empty);
                    return cx.new(|cx| gpui_kit::base::Root::new(empty, window, cx));
                }
            };
            let root = cx.new(|cx| gpui_kit::base::Root::new(content, window, cx));
            window.activate_window();
            root
        });
        if report.borrow().is_some() {
            cx.quit();
            return;
        }
        if let Err(error) = opened {
            *report.borrow_mut() = Some(format!("Ordinary Code window unavailable: {error}").into());
            cx.quit();
        } else if remember {
            let _ = remember_managed_profile(&args);
        }
    });
    let result = failure.borrow_mut().take().map_or(Ok(()), Err);
    result
}
