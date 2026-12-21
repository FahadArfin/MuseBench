// Actual private HostOwner and same retained worker. No trusted source identity,
// measurement readiness, host-drain substitution, or runtime activation.
use crate::host_service::{HostConfig, HostOwner};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

struct FixtureHost(Option<HostOwner>);
impl Drop for FixtureHost {
    fn drop(&mut self) {
        if let Some(mut host) = self.0.take() {
            let _ = host.shutdown();
        }
    }
}
fn owned_host(
    profile: Arc<musebench_platform::profile::PilotProfile>,
    generation: &str,
) -> (HostOwner, crate::app_control::UiRequests) {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let (control, requests) = crate::app_control::channel(generation.into());
    let host = HostOwner::launch(
        profile,
        HostConfig {
            node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
            directory: repo,
            generation: generation.into(),
        },
        control,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !host.handle.is_ready() {
        assert!(
            Instant::now() < deadline,
            "actual fixture host startup timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    (host, requests)
}

#[test]
fn actual_host_final_cleanup_requires_joining_the_original_actor_handle() {
    let (folder, profile) = standalone_profile_fixture();
    std::fs::create_dir_all(folder.join("project")).unwrap();
    let (host, _requests) = owned_host(profile, "post-gpui-join-fixture");
    let mut guard = FixtureHost(Some(host));
    let host = guard.0.as_mut().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match host.handle.begin_editor_preflight() {
            Ok(()) => break,
            Err(musebench_bridge::HostError::Rejected) => {}
            Err(error) => panic!("actual host preflight admission failed: {error:?}"),
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    loop {
        match host.handle.poll_editor_preflight() {
            Some(Ok(())) => break,
            Some(Err(error)) => panic!("actual host preflight failed: {error:?}"),
            None => {}
        }
        assert!(Instant::now() < deadline, "actual host preflight timed out");
        std::thread::yield_now();
    }
    loop {
        match host.handle.begin_final_shutdown() {
            Ok(()) => break,
            Err(musebench_bridge::HostError::Rejected) => {}
            Err(error) => panic!("actual host shutdown admission failed: {error:?}"),
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    loop {
        if let Some(cleanup) = host.handle.final_cleanup() {
            assert!(
                cleanup.fully_confirmed(),
                "actual host cleanup must be confirmed"
            );
            break;
        }
        assert!(Instant::now() < deadline, "actual host cleanup timed out");
        std::thread::yield_now();
    }
    let cleanup = loop {
        match host
            .try_join_final_fixture()
            .expect("join status must be available")
        {
            Some(cleanup) => break cleanup,
            None => {}
        }
        assert!(
            Instant::now() < deadline,
            "original host actor join timed out"
        );
        std::thread::yield_now();
    };
    assert!(
        cleanup.fully_confirmed(),
        "actual joined actor must return confirmed cleanup"
    );
}

#[test]
#[ignore = "root-supervised actual no-window GPUI application loop"]
fn actual_gpui_return_keeps_original_root_worker_and_host_until_real_joins() {
    let (folder, profile) = standalone_profile_fixture();
    std::fs::create_dir_all(folder.join("project")).unwrap();
    let (host, _requests) = owned_host(profile.clone(), "post-gpui-return-fixture");
    let owner = owner_for_profile(&profile);
    let guard = OwnerGuard(owner.clone());
    let root = Rc::new(RefCell::new(crate::MeasurementRootFixture::default()));
    root.borrow_mut().retain(owner.clone()).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release = ReleaseOnDrop(Some(release_tx));
    let now = Instant::now();
    owner.borrow_mut().gate_next_fixture(entered_tx, release_rx);
    owner
        .borrow_mut()
        .begin_armed_fixture(now, now + Duration::from_secs(20))
        .unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("actual fixed worker enters gate");
    // This controlled fixture did not start a v3 source; stop preserves its gated worker.
    owner.borrow_mut().stop_owner_fixture();
    let host_handle = host.handle.clone();
    let mut bundle = crate::MeasurementPostGuiFixture::new(root.clone(), host);
    let entered_app = Arc::new(AtomicBool::new(false));
    let app_flag = entered_app.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            app_flag.store(true, Ordering::Release);
            cx.quit();
        });
    assert!(
        entered_app.load(Ordering::Acquire),
        "the actual application callback ran before return"
    );
    assert!(Rc::ptr_eq(&root.borrow().retained().unwrap(), &owner));
    assert!(owner.borrow().worker_snapshot_fixture().operation_pending);
    assert!(owner.borrow().worker_snapshot_fixture().retains_worker);
    assert!(
        musebench_platform::profile::PilotProfile::open(&folder, &folder.join("profiles/run"))
            .is_err(),
        "original shared profile remains held by the actual host and worker"
    );
    assert_eq!(
        bundle.poll(Instant::now()),
        Err("shell close gates unconfirmed")
    );
    assert!(
        bundle.poll(Instant::now()).is_err(),
        "missing gates cannot be revived"
    );
    assert!(
        host_handle.poll_editor_preflight().is_none(),
        "premature return did not start host preflight"
    );
    assert!(
        host_handle.final_cleanup().is_none(),
        "premature return did not complete host shutdown"
    );
    assert!(
        host_handle.is_ready(),
        "original host remains active and retained"
    );
    assert!(!root.borrow().joined);
    assert!(owner.borrow().worker_snapshot_fixture().retains_worker);
    drop(bundle);
    drop(release);
    drop(root);
    drop(guard);
    drop(owner);
    drop(profile);
    assert!(
        musebench_platform::profile::PilotProfile::open(&folder, &folder.join("profiles/run"))
            .is_err(),
        "unconfirmed shell gates retain the original profile lease"
    );
}
#[gpui_kit::test]
fn actual_shell_close_receipt_permits_post_gui_original_actor_join(cx: &mut TestAppContext) {
    use crate::host_service::{HostConfig, HostOwner};
    use musebench_platform::profile::PilotProfile;
    use std::{path::Path, sync::Arc, time::Instant};
    cx.update(gpui_kit::init);
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let folder = std::env::temp_dir().join(format!(
        "muse-shell-measurement-{}-{}-{}",
        std::process::id(),
        now_ms(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
    std::fs::create_dir(folder.join("project")).unwrap();
    std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let (control, requests) = crate::app_control::channel("work-route-fixture".into());
    let mut owner = HostOwner::launch(
        profile.clone(),
        HostConfig {
            node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
            directory: repo,
            generation: "work-route-fixture".into(),
        },
        control.clone(),
    )
    .unwrap();
    let measurement_owner = owner_for_profile(&profile);
    let guard = OwnerGuard(measurement_owner.clone());
    let measurement_root = Rc::new(RefCell::new(crate::MeasurementRootFixture::default()));
    measurement_root
        .borrow_mut()
        .retain(measurement_owner.clone())
        .unwrap();
    measurement_owner.borrow_mut().stop_owner_fixture();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        struct InertFinance;
        impl Render for InertFinance {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().child("Supplied inert Finance fixture")
            }
        }
        let fail = Rc::new(std::cell::Cell::new(false));
        let constructions = Rc::new(std::cell::Cell::new(0usize));
        let count = constructions.clone();
        let lifecycle = LifecycleBindings::default();
        let code_lifecycle = lifecycle.clone();
        let bindings = NativeBindings {
            lifecycle,
            code: Some(Rc::new(move |host, window, cx| {
                crate::code_workspace::native_surface_with_hooks(
                    host,
                    "work-route-fixture",
                    &code_lifecycle,
                    window,
                    cx,
                )
            })),
            finance: Some(Rc::new(move |_, _, cx| {
                count.set(count.get() + 1);
                Ok(NativeSurface {
                    owner_id: "finance-fixture".into(),
                    view: cx.new(|_| InertFinance).into(),
                    close: Rc::new(|_, _, _| None),
                })
            })),
            ..Default::default()
        };
        let should_fail = fail.clone();
        bindings.lifecycle.borrow_mut().insert(
            "finance-fixture".into(),
            SurfaceHooks {
                visibility: Some(Rc::new(move |visible, _, _| {
                    if visible && should_fail.get() {
                        Err("fixture-show-failed")
                    } else {
                        Ok(())
                    }
                })),
                ..Default::default()
            },
        );
        let mut prepared = prepare(
            owner.handle.clone(),
            control,
            requests,
            WindowIdentity {
                generation: "work-route-fixture".into(),
                native_generation: 1,
                window_id: "work-route-fixture".into(),
            },
            bindings,
        )
        .unwrap();
        // Supply the bounded mailbox before the one retained WorkPanel is constructed.
        let (service, endpoint) = crate::work_service::channel("g".into());
        prepared.work_service = service;
        let (root, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| prepared.build(window, cx));
            gpui_kit::component::Root::new(shell, window, cx)
        });
        let shell = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ContinuationShell>().unwrap()
        });
        // Drive the test platform's actual activation callback and initial render.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.refresh().unwrap();
        cx.run_until_parked();
        cx.update(|window, _| {
            assert!(window.is_visible(), "fixture window must be visible");
            assert!(
                window.is_window_active(),
                "fixture window activation callback must be processed"
            );
        });
        // Initial Work render owns an ordinary LibraryRead. Settle its actual ticket
        // before installing the supplied measurement fixture; never discard it or
        // misidentify it as the later selection mutation.
        let initial = endpoint
            .try_recv()
            .expect("Work initialization must submit its ordinary read");
        assert!(
            matches!(
                &initial.request,
                musebench_core::work_protocol::WorkRequest::LibraryRead(_)
            ),
            "initial mailbox command must be the Work read"
        );
        endpoint
            .complete(
                initial.ticket,
                Ok(serde_json::json!({"revision":"2","items":[],"nextCursor":null})),
            )
            .unwrap();
        cx.update(|_, cx| {
            shell.update(cx, |shell, cx| {
                shell.work.update(cx, |panel, _| panel.poll());
                assert_eq!(
                    shell.work.read(cx).close_state().pending,
                    0,
                    "initial read must settle before fixture installation"
                );
            })
        });
        assert!(
            endpoint.try_recv().is_none(),
            "no initial Work request may remain queued"
        );
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .route("code", window, cx)
                    .expect("actual Code workspace must be constructed and visible");
                shell.bindings.measurement_root = Some(measurement_root.clone());
                shell
                    .measurement_attach_owner_fixture(measurement_owner.clone())
                    .unwrap();
                shell.begin_close(window, cx);
                assert!(shell.closing.is_some(), "real shell close must begin");
            })
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            cx.refresh().expect("real close must paint");
            cx.run_until_parked();
            if measurement_root.borrow().shell_close_confirmed {
                break;
            }
            cx.update(|window, cx| shell.update(cx, |shell, cx| shell.poll_close(window, cx)));
            if measurement_root.borrow().shell_close_confirmed {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "actual shell close gates must settle"
            );
            std::thread::yield_now();
        }
    }));
    if let Err(panic) = outcome {
        let _ = owner.shutdown();
        std::panic::resume_unwind(panic);
    }
    assert!(
        measurement_root.borrow().joined,
        "actual close retained the worker join"
    );
    assert!(
        !measurement_owner
            .borrow()
            .worker_snapshot_fixture()
            .retains_worker
    );
    assert!(!measurement_owner.borrow().worker_join_failed_fixture());
    let mut bundle = crate::MeasurementPostGuiFixture::new(measurement_root.clone(), owner);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !bundle
        .poll(Instant::now())
        .expect("actual shell receipt permits joining")
    {
        assert!(Instant::now() < deadline, "original host join must settle");
        std::thread::yield_now();
    }
    assert!(bundle
        .host_cleanup
        .as_ref()
        .is_some_and(|cleanup| cleanup.fully_confirmed()));
    let weak_root = Rc::downgrade(&measurement_root);
    let weak_owner = Rc::downgrade(&measurement_owner);
    let weak_profile = Arc::downgrade(&profile);
    drop(bundle);
    drop(measurement_root);
    drop(guard);
    drop(measurement_owner);
    drop(profile);
    // The removed test window and its last Entity handles were dropped in
    // the closure. Flush GPUI effects so it releases the shell and its owners.
    cx.update(|_| {});
    cx.run_until_parked();
    cx.update(|_| {});
    assert!(
        weak_root.upgrade().is_none(),
        "removed shell must release its joined root"
    );
    assert!(
        weak_owner.upgrade().is_none(),
        "removed shell must release its joined worker owner"
    );
    assert!(
        weak_profile.upgrade().is_none(),
        "all same-profile owners must be released"
    );
    assert!(
        PilotProfile::open(&folder, &folder.join("profiles/run")).is_ok(),
        "actual joined bundle releases its original profile"
    );
}
