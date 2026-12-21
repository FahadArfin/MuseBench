fn main() {
    #[cfg(windows)]
    if native_pdf_text::dispatch() {return;}
    if public_web_helper() {return;}
    #[cfg(windows)]
    { let args: Vec<String> = std::env::args().skip(1).collect(); if args.first().is_some_and(|arg| arg == "--native-work-pdf-helper") { if let Err(error) = work_pdf_helper::run(&args) { eprintln!("Native PDF helper: {error}"); std::process::exit(2); } return; } }
    // Official GPUI Kit WebView workaround, scoped to this process before GPUI starts.
    std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "true");
    if let Err(error) = run() {
        eprintln!("MuseBench Pilot: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    fixture_startup_trace::begin(&args);
    #[cfg(windows)]
    if ordinary_payload::inspect_native(&args)? { return Ok(()); }
    #[cfg(windows)]
    if ordinary_profile_chooser::selected(&args)? { return run_ordinary_chooser(&args); }
    #[cfg(windows)]
    if args.iter().any(|arg| arg == "--ordinary-code") { return run_ordinary_code(&args); }
    let preparation_v3_nonce = native_finance_preparation_v3_mode(&args)?;
    let measurement_pin = measurement_v3_opt_in(&args)?;
    let golden = native_work_golden_args::selected(&args)?;
    let code_readback = native_code_readback::selected(&args)?;
    // Validate before any GPUI surface, browser or owned child exists. Retain
    // the package's immutable read guards until every owned host has exited.
    let executable = std::env::current_exe()?;
    fixture_startup_trace::mark("package-validation-started");
    let validation = validate_launch(&executable, &args)?;
    fixture_startup_trace::mark("package-admitted");
    let (profile, mut _package_guard, directory, node) = match validation {
        LaunchValidation::ValidationOnly(package) => {
            println!("{}", serde_json::to_string(&package)?);
            return Ok(());
        }
        LaunchValidation::Packaged(package) => {
            let directory = package.directory().to_path_buf();
            let profile =
                PilotProfile::open(&required_fixture_root(&args)?, &required_data_dir(&args)?)?;
            let node = directory.join("runtime/node.exe");
            (profile, Some(package), directory, node)
        }
        LaunchValidation::Development(profile) => {
            let directory =
                std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))?;
            let node = directory.join("artifacts/rust-migration/runtime-download/node.exe");
            (profile, None, directory, node)
        }
    };
    let profile = Arc::new(profile);
    fixture_startup_trace::mark("profile-opened");
    if code_readback {
        return native_code_readback::run(profile, directory, node);
    }
    let plan_paths: Vec<_> = args
        .windows(2)
        .filter(|p| p[0] == "--benchmark-plan")
        .collect();
    if plan_paths.len() > 1 || args.last().is_some_and(|arg| arg == "--benchmark-plan") {
        return Err("one explicit benchmark plan path required".into());
    }
    let plan = plan_paths
        .first()
        .map(|pair| benchmark::BenchmarkPlan::read(&profile, &PathBuf::from(&pair[1])))
        .transpose()?;
    let generation = if let Some(plan) = &plan {
        plan.generation.clone()
    } else {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)?;
        bytes[6] = (bytes[6] & 15) | 64;
        bytes[8] = (bytes[8] & 63) | 128;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        )
    };
    #[cfg(windows)]
    if let Some(nonce) = preparation_v3_nonce {
        if plan.is_some() { return Err("V3 Finance preparation cannot take a benchmark plan".into()); }
        return native_finance_preparation::run_v3(profile, directory, node, generation, nonce);
    }
    #[cfg(not(windows))]
    if preparation_v3_nonce.is_some() { return Err("V3 Finance preparation requires Windows".into()); }
    if native_finance_preparation_mode(&args)? {
        if plan.is_some() {
            return Err("Finance preparation cannot take a benchmark plan".into());
        }
        return native_finance_preparation::run(profile, directory, node, generation);
    }
    let browser = webview::BrowserConfig::from_args(&args)?;
    if plan.is_some() && browser.as_ref().is_some_and(|b| b.start) {
        return Err("benchmark starts in Code; browser probe sequence is separate".into());
    }
    let continuation_count = args
        .iter()
        .filter(|arg| *arg == "--continuation-fixture")
        .count();
    let runtime_fixture = continuation_fixture_mode(&args, "--continuation-runtime-fixture")?;
    let personal_fixture = continuation_fixture_mode(&args, "--continuation-personal-fixture")?;
    let platform_probe = continuation_fixture_mode(&args, "--continuation-platform-probe")?;
    let background_tray =
        continuation_fixture_mode(&args, "--continuation-background-tray-fixture")?;
    let background_shortcut =
        continuation_fixture_mode(&args, "--continuation-background-shortcut-fixture")?;
    let continuation_plan_positions = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| arg.as_str() == "--continuation-plan")
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if continuation_plan_positions.len() > 1
        || (!continuation_plan_positions.is_empty() && continuation_count != 1)
    {
        return Err("one continuation plan requires its explicit continuation fixture".into());
    }
    let continuation_plan = continuation_plan_positions
        .first()
        .map(|i| {
            args.get(i + 1)
                .map(PathBuf::from)
                .ok_or("continuation plan path missing")
        })
        .transpose()?;
    if continuation_count == 1 {
        if plan.is_some() || browser.is_some() {
            return Err("continuation fixture has its own window and cannot take a P1 benchmark or browser plan".into());
        }
        if let Some((golden_plan, manifest)) = golden {
            native_work_golden::install(profile.clone(), &golden_plan, &manifest, &generation)?;
        }
        let measurement_admission = measurement_pin.as_deref().map(|pin| {
            let package = _package_guard.take().ok_or("measurement requires a validated portable package")?;
            measurement_runner_admission::admit_fixed_runner(profile.clone(), package, pin)
        }).transpose()?;
        return run_continuation(
            profile,
            directory,
            node,
            generation,
            runtime_fixture,
            personal_fixture,
            platform_probe,
            background_tray,
            background_shortcut,
            continuation_plan,
            measurement_admission,
        );
    }
    let mut service = chat_service::ServiceOwner::new(
        profile.clone(),
        chat_service::HostConfig {
            directory,
            node,
            generation: generation.clone(),
            benchmark_plan: plan.as_ref().map(|p| p.path.clone()),
        },
    );
    let service_handle = service.handle.clone();
    let mut observations = semantics::ObservationOwner::new(profile.clone());
    let observer = observations.observer.clone();
    let benchmark = plan.is_some();
    let startup_error = std::sync::Arc::new(std::sync::Mutex::new(None));
    let outcome = startup_error.clone();
    eprintln!(
        "{PILOT_ID}; gpui-kit=0.9.0; gpui-pre-windows=0.3.11; renderer=DirectX11; direct-composition=disabled; child-window-fix=absent"
    );
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            gpui_kit::component::Theme::update(cx, |theme| {
                theme.font_family = "Segoe UI".into();
                theme.font_size = px(13.);
                theme.mono_font_family = "Consolas".into();
                theme.mono_font_size = px(14.);
            });
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("MuseBench Pilot — disposable fixture".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(
                        px(if benchmark { 1280. } else { 1100. }),
                        px(if benchmark { 900. } else { 760. }),
                    ),
                    cx,
                ))),
                app_id: Some(PILOT_ID.into()),
                ..Default::default()
            };
            if let Err(error) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| {
                    shell::Shell::new(
                        shell::ShellStart {
                            profile,
                            browser,
                            service: service_handle,
                            generation,
                            plan,
                            observer,
                        },
                        window,
                        cx,
                    )
                })
            }) {
                if let Ok(mut outcome) = outcome.lock() {
                    *outcome = Some(error.to_string());
                }
                cx.quit();
            }
        });
    let cleanup = service.shutdown();
    observations.finish(cleanup);
    if let Some(error) = startup_error.lock().map_err(|_| "startup outcome unavailable")?.take() {
        return Err(format!("native window failed: {error}").into());
    }
    Ok(())
}

/// Separate opt-in entry: P1 remains available with its original protocol and shell.
fn continuation_fixture_mode(args: &[String], fixture_flag: &str) -> Result<bool, &'static str> {
    let count = |flag| args.iter().filter(|arg| arg.as_str() == flag).count();
    let continuation = count("--continuation-fixture");
    let fixture = count(fixture_flag);
    if continuation > 1 || fixture > 1 || (fixture == 1 && continuation != 1) {
        return Err(
            "each optional fixture requires one continuation fixture flag and may occur only once",
        );
    }
    Ok(fixture == 1)
}

fn native_finance_preparation_v3_mode(args: &[String]) -> Result<Option<String>, &'static str> {
    if !args.iter().any(|arg| arg == "--continuation-prepare-finance-v3") { return Ok(None); }
    let mut nonce=None; let mut seen=std::collections::BTreeSet::new(); let mut i=0;
    while i<args.len() {
        let name=args[i].as_str();
        if !seen.insert(name) {return Err("duplicate V3 preparation option");}
        match name {
            "--continuation-prepare-finance-v3" => { i+=1; },
            "--fixture-root" | "--data-dir" | "--expected-manifest-sha256" | "--v3-phase-nonce" => {
                let value=args.get(i+1).filter(|v| !v.is_empty()&&!v.starts_with("--")).ok_or("V3 preparation option value missing")?;
                if name=="--v3-phase-nonce" {nonce=Some(value.clone());} i+=2;
            },
            _ => return Err("V3 preparation cannot mix another launch mode"),
        }
    }
    for name in ["--continuation-prepare-finance-v3","--fixture-root","--data-dir","--expected-manifest-sha256","--v3-phase-nonce"] {
        if !seen.contains(name) {return Err("V3 preparation option missing");}
    }
    let nonce=nonce.ok_or("V3 preparation nonce missing")?;
    if nonce.len()!=36 || !nonce.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_digit()||(b'a'..=b'f').contains(&b)}) {return Err("invalid V3 preparation nonce");}
    Ok(Some(nonce))
}

fn native_finance_preparation_mode(args: &[String]) -> Result<bool, &'static str> {
    let count = args
        .iter()
        .filter(|arg| arg.as_str() == "--continuation-prepare-finance")
        .count();
    if count == 0 {
        return Ok(false);
    }
    if count != 1 {
        return Err("one Finance preparation flag required");
    }
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--continuation-prepare-finance" | "--allow-fixture-development" => index += 1,
            "--fixture-root" | "--data-dir" | "--expected-manifest-sha256" => {
                if !args
                    .get(index + 1)
                    .is_some_and(|v| !v.is_empty() && !v.starts_with("--"))
                {
                    return Err("Finance preparation option value missing");
                }
                index += 2;
            }
            _ => return Err("Finance preparation cannot mix another launch mode"),
        }
    }
    Ok(true)
}

pub(crate) use measurement_root::{MeasurementPostGuiBundle, MeasurementRoot};
#[cfg(test)]
pub(crate) use measurement_root::{MeasurementPostGuiFixture, MeasurementRootFixture};
// Admission is read-only and complete before this single pre-spawn clock starts.
// The original package moves to the broker; fixed runner input guards stay in root.
fn launch_guarded_measurement(
    profile: Arc<PilotProfile>,
    admission: measurement_runner_admission::FixedRunnerAdmission,
    generation: String,
    control: app_control::ControlHandle,
    root: &std::rc::Rc<std::cell::RefCell<MeasurementRoot>>,
) -> Result<host_service::HostOwner, Box<dyn std::error::Error>> {
    let (source, mut admission) = admission.capture_source()?;
    let ledger = continuation_measurement_ledger::MeasurementLedger::new(
        admission.plan.clone(),
        continuation_measurement_ledger::PhaseOwner {
            id: format!("native-{generation}"), generation: generation.clone(),
            phase_id: format!("phase-{generation}"),
        }, 0,
    )?;
    let package = admission.take_package()?;
    let started = std::time::Instant::now();
    let mut prepared = measurement_source_owner::PreparedSourceOwner::prepare(source, ledger, started)?;
    let mut bootstrap = prepared.take_bootstrap()?;
    eprintln!("continuation-startup: broker-launch");
    let mut host = match musebench_platform::process::OwnedHost::launch_measurement(
        profile.clone(), LaunchValidation::Packaged(package), generation.clone(), started,
    ) {
        Ok(host) => host,
        Err(error) => {
            // The platform may retain a pending original Job on unknown cleanup.
            std::mem::forget(prepared); std::mem::forget(admission);
            return Err(error.into());
        }
    };
    eprintln!("continuation-startup: measurement-exchange");
    let ready = match host.exchange_measurement(&mut bootstrap) {
        Ok(ready) => ready,
        Err(error) => {
            std::mem::forget(host); std::mem::forget(prepared); std::mem::forget(admission);
            return Err(error.into());
        }
    };
    drop(bootstrap);
    let run = match continuation_measurement_runtime::MeasurementRunOwner::new_guarded(profile, prepared, &ready) {
        Ok(run) => run,
        Err((prepared, error)) => {
            std::mem::forget(host); std::mem::forget(prepared); std::mem::forget(admission);
            return Err(error.into());
        }
    };
    root.borrow_mut().retain(std::rc::Rc::new(std::cell::RefCell::new(run)))?;
    let bind_code_history=admission.work_finance.is_none();
    root.borrow_mut().admission = Some(admission);
    root.borrow_mut().bind_source_close_deadline(started + std::time::Duration::from_secs(195))?;
    match host_service::HostOwner::adopt_measurement_owned(host, generation, control, ready, bind_code_history) {
        Ok(owner) => Ok(owner),
        Err((error, host)) => { std::mem::forget(host); Err(error.into()) }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Launch boundary keeps independently validated explicit fixture flags; grouping them is outside this lint-only change"
)]
fn run_continuation(
    profile: Arc<PilotProfile>,
    directory: PathBuf,
    node: PathBuf,
    generation: String,
    runtime_fixture: bool,
    personal_fixture: bool,
    platform_probe: bool,
    background_tray: bool,
    background_shortcut: bool,
    continuation_plan: Option<PathBuf>,
    measurement_admission: Option<measurement_runner_admission::FixedRunnerAdmission>,
) -> Result<(), Box<dyn std::error::Error>> {
    let continuation_binding = if let Some(plan) = continuation_plan {
        if runtime_fixture || platform_probe || background_tray || background_shortcut {
            return Err("cost continuation cannot mix runtime/platform probe modes".into());
        }
        let benchmark =
            continuation_benchmark::ContinuationBenchmark::read(profile.clone(), &plan)?;
        fixture_startup_trace::mark("prepared-inputs-verified");
        if benchmark.plan()["schemaVersion"] != 2 {
            return Err("actual continuation requires fixed v2 plan".into());
        }
        let binding = benchmark.launch_binding(&plan);
        continuation_workloads::install(benchmark)?;
        Some(binding)
    } else {
        None
    };
    eprintln!("continuation-startup: acquiring-owned-host");
    let mut random_generation = [0u8; 8];
    getrandom::fill(&mut random_generation)?;
    // Native action identities cross the JSON boundary as exact JS integers.
    let native_generation = (u64::from_le_bytes(random_generation) & ((1u64 << 53) - 1)).max(1);
    let (control, requests) = app_control::channel(generation.clone());
    let editor_bundle = directory.join("dist-editor");
    let config = host_service::HostConfig {
        directory,
        node,
        generation: generation.clone(),
    };
    let measurement_root = std::rc::Rc::new(std::cell::RefCell::new(MeasurementRoot::default()));
    fixture_startup_trace::mark("host-launch-started");
    let mut owner = if let Some(admission) = measurement_admission {
        launch_guarded_measurement(profile.clone(), admission, generation.clone(), control.clone(), &measurement_root)?
    } else if let Some(binding) = continuation_binding {
        host_service::HostOwner::launch_continuation_fixture(
            profile.clone(),
            config,
            control.clone(),
            binding,
        )?
    } else {
        host_service::HostOwner::launch_native_platform_fixture(
            profile.clone(),
            config,
            control.clone(),
            runtime_fixture,
            background_tray,
            background_shortcut,
        )?
    };
    eprintln!("continuation-startup: owned-host-created");
    fixture_startup_trace::mark("host-created");
    let code_generation = generation.clone();
    let finance_generation = generation.clone();
    let lifecycle = continuation_shell::LifecycleBindings::default();
    let code_lifecycle = lifecycle.clone();
    let code_profile = profile.clone();
    let navigation = continuation_shell::NavigationInbox::default();
    let finance_navigation = navigation.clone();
    let finance_lifecycle = lifecycle.clone();
    let bindings = continuation_shell::NativeBindings {
        measurement_root: Some(measurement_root.clone()),
        work_profile: Some(profile.clone()),
        code: Some(std::rc::Rc::new(move |host, window, cx| {
            code_workspace::native_surface_with_profile(
                host,
                &code_generation,
                &code_lifecycle,
                Some(code_profile.clone()),
                window,
                cx,
            )
        })),
        code_schedules: Some(schedules::native_constructor(
            generation.clone(),
            lifecycle.clone(),
        )),
        sites: Some(retained_services::native_constructor(
            musebench_core::retained_services_protocol::RetainedService::Sites,
            generation.clone(),
            lifecycle.clone(),
            profile.clone(),
        )),
        spaces: Some(retained_services::native_constructor(
            musebench_core::retained_services_protocol::RetainedService::Spaces,
            generation.clone(),
            lifecycle.clone(),
            profile.clone(),
        )),
        mobile: Some(retained_services::native_constructor(
            musebench_core::retained_services_protocol::RetainedService::Mobile,
            generation.clone(),
            lifecycle.clone(),
            profile.clone(),
        )),
        finance: Some(std::rc::Rc::new(move |host, window, cx| {
            let navigation = finance_navigation.clone();
            finance::native_surface_with_hooks(
                host,
                &finance_generation,
                &finance_lifecycle,
                window,
                cx,
                move || {
                    let _ = navigation.request("finance", continuation_shell::NativeRoute::Work);
                },
            )
        })),
        work_navigation: Some(work_destination::constructor(
            profile.clone(),
            generation.clone(),
            editor_bundle,
            lifecycle.clone(),
        )),
        settings: Some(if platform_probe {
            platform_probe::native_constructor(
                profile.clone(),
                generation.clone(),
                native_generation,
                lifecycle.clone(),
            )
        } else {
            settings_destination::native_constructor(generation.clone(), lifecycle.clone())
        }),
        personal_library: personal_fixture.then(|| {
            personal_runtime::native_constructor(
                profile.clone(),
                generation.clone(),
                lifecycle.clone(),
                true,
            )
        }),
        lifecycle,
        navigation,
    };
    let prepared = match continuation_shell::prepare(
        owner.handle.clone(),
        control,
        requests,
        continuation_shell::WindowIdentity {
            generation,
            native_generation,
            window_id: "continuation-fixture".into(),
        },
        bindings,
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            let cleanup = owner.shutdown();
            return Err(format!(
                "continuation preparation failed: {error}; cleanup confirmed={}",
                cleanup.fully_confirmed()
            )
            .into());
        }
    };
    let startup_error = Arc::new(std::sync::Mutex::new(None));
    let outcome = startup_error.clone();
    eprintln!("continuation-startup: window-prepared");
    fixture_startup_trace::mark("window-prepared");
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            fixture_startup_trace::mark("platform-callback");
            eprintln!("continuation-startup: application-callback");
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            gpui_kit::component::Theme::update(cx, |theme| {
                theme.font_family = "Segoe UI".into();
                theme.font_size = px(13.);
                theme.mono_font_family = "Consolas".into();
                theme.mono_font_size = px(14.);
            });
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("MuseBench Native — disposable continuation fixture".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(850.)),
                    cx,
                ))),
                app_id: Some(PILOT_ID.into()),
                ..Default::default()
            };
            fixture_startup_trace::mark("window-open-started");
            if let Err(error) = gpui_kit::open_window(options, cx, |window, cx| {
                eprintln!("continuation-startup: native-window-created");
                fixture_startup_trace::mark("native-window-created");
                cx.new(|cx| prepared.build(window, cx))
            }) {
                if let Ok(mut outcome) = outcome.lock() {
                    *outcome = Some(error.to_string());
                }
                cx.quit();
            }
            eprintln!("continuation-startup: window-open-returned");
        });
    let measurement_present = { measurement_root.borrow().retained().is_some() };
    let cleanup = if measurement_present {
        let mut bundle = MeasurementPostGuiBundle::new(measurement_root.clone(), owner);
        loop {
            match bundle.poll(std::time::Instant::now()) {
                Ok(true) => {
                    break bundle
                        .host_cleanup
                        .clone()
                        .ok_or("host cleanup unavailable")?
                }
                Ok(false) => std::thread::sleep(std::time::Duration::from_millis(5)),
                Err(error) => {
                    return Err(format!("post-GPUI ownership remains unconfirmed: {error}").into())
                }
            }
        }
    } else {
        owner.shutdown()
    };
    if let Some(run) = measurement_root.borrow().retained() {
        let mut report = run.borrow().measurement_report();
        report["schemaVersion"] = serde_json::json!(3);
        report["scope"] = serde_json::json!(if run.borrow().measurement_is_idle(){"native-prepared-idle-measurement"}else if run.borrow().measurement_is_work_finance(){"native-prepared-work-finance-measurement"}else{"native-guarded-measurement"});
        report["hostCleanupConfirmed"] = serde_json::json!(cleanup.fully_confirmed());
        report["shellCloseConfirmed"] = serde_json::json!(measurement_root.borrow().shell_close_confirmed);
        report["sourceWorkerJoined"] = serde_json::json!(measurement_root.borrow().joined);
        // Resource accounting and displayed-frame proof belong to the outer runner.
        profile.write_observation(musebench_platform::profile::ObservationFile::BenchmarkReceipt, &serde_json::to_vec(&report)?)?;
    }
    continuation_workloads::finish(cleanup.fully_confirmed())?;
    native_work_golden::finish(cleanup.fully_confirmed())?;
    if !cleanup.fully_confirmed() {
        return Err(
            "continuation host cleanup is unconfirmed; fixture ownership remains fenced".into(),
        );
    }
    if let Some(error) = startup_error
        .lock()
        .map_err(|_| "startup outcome unavailable")?
        .take()
    {
        return Err(format!("continuation window failed: {error}").into());
    }
    Ok(())
}

#[cfg(test)]
mod finance_preparation_args_tests {
    #[test]
    fn preparation_is_explicit_and_rejects_mixed_or_duplicate_modes() {
        let args = |values: &[&str]| values.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        assert_eq!(
            super::native_finance_preparation_mode(&args(&[])),
            Ok(false)
        );
        assert_eq!(
            super::native_finance_preparation_mode(&args(&[
                "--continuation-prepare-finance",
                "--fixture-root",
                "C:/fixture",
                "--data-dir",
                "C:/fixture/profiles/p"
            ])),
            Ok(true)
        );
        for bad in [
            vec![
                "--continuation-prepare-finance",
                "--continuation-prepare-finance",
            ],
            vec!["--continuation-prepare-finance", "native-headless-v1"],
            vec!["--continuation-prepare-finance", "--continuation-fixture"],
            vec!["--continuation-prepare-finance", "--browser"],
            vec!["--continuation-prepare-finance", "--fixture-root"],
        ] {
            assert!(super::native_finance_preparation_mode(&args(&bad)).is_err());
        }
    }
}


// The fixture switch and pinned admission bytes are an explicit private opt-in.
fn measurement_v3_opt_in(args: &[String]) -> Result<Option<String>, &'static str> {
    let flags: Vec<_> = args.iter().enumerate().filter(|(_, a)| a.as_str() == "--continuation-measurement-v3").map(|(i, _)| i).collect();
    let hashes: Vec<_> = args.iter().enumerate().filter(|(_, a)| a.as_str() == "--continuation-measurement-admission-sha256").map(|(i, _)| i).collect();
    if flags.is_empty() && hashes.is_empty() { return Ok(None); }
    if flags.len() != 1 || hashes.len() != 1 || args.iter().filter(|a| a.as_str() == "--continuation-fixture").count() != 1 { return Err("one measurement opt-in and pinned receipt required"); }
    if args.iter().any(|a| matches!(a.as_str(), "--allow-fixture-development" | "--continuation-plan" | "--benchmark-plan" | "--validate-package" | "--browser" | "--continuation-prepare-finance" | "--continuation-runtime-fixture" | "--continuation-platform-probe" | "--continuation-background-tray-fixture" | "--continuation-background-shortcut-fixture")) { return Err("measurement opt-in cannot mix launch modes"); }
    let hash = args.get(hashes[0] + 1).ok_or("measurement admission hash missing")?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return Err("invalid measurement admission hash"); }
    Ok(Some(hash.clone()))
}
#[cfg(test)]
mod measurement_v3_opt_in_tests {
    #[::core::prelude::v1::test]
    fn explicit_fixture_and_single_pinned_receipt_are_required() {
        let args = |items: &[&str]| items.iter().map(|v| (*v).to_string()).collect::<Vec<_>>();
        let sha = "a".repeat(64);
        let upper = "A".repeat(64);
        assert_eq!(super::measurement_v3_opt_in(&args(&[])), Ok(None));
        assert_eq!(super::measurement_v3_opt_in(&args(&["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &sha])), Ok(Some(sha.clone())));
        for bad in [
            vec!["--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &sha],
            vec!["--continuation-fixture", "--continuation-measurement-v3"],
            vec!["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &sha],
            vec!["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", "BAD"],
            vec!["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &upper],
            vec!["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &sha, "--continuation-measurement-admission-sha256", &sha],
            vec!["--continuation-fixture", "--continuation-measurement-admission-sha256", &sha],
            vec!["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &sha, "--continuation-plan", "old.json"],
            vec!["--continuation-fixture", "--continuation-measurement-v3", "--continuation-measurement-admission-sha256", &sha, "--allow-fixture-development"],
        ] { assert!(super::measurement_v3_opt_in(&args(&bad)).is_err()); }
    }
}
