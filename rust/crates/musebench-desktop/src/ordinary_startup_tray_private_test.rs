use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{IsWindowVisible, PostMessageW, WM_CLOSE},
};

fn original_status(root: &std::path::Path, open: bool) -> Result<(), String> {
    let code = r#"
        import assert from 'node:assert/strict';
        import {callNativeApp} from './electron/native-mcp-server.mjs';
        const [data, shown] = process.argv.slice(1);
        const call = name => callNativeApp(data, name, {});
        const response = await call('app_status');
        const engine = JSON.parse(response.content[0].text).engine;
        assert.equal(engine.running, true);
        assert.equal(engine.enabled, true);
        assert.equal(engine.trayAvailable, true);
        assert.equal(engine.windowOpen, shown === 'open');
        if (shown === 'hidden') {
            const diagnostics = await call('diagnostics');
            assert.equal(JSON.parse(diagnostics.content[0].text).visible, false);
            const refused = await call('inspect_ui').then(result => result.isError === true, () => true);
            assert.equal(refused, true);
        }
    "#;
    let result = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", code])
        .arg(root)
        .arg(if open { "open" } else { "hidden" })
        .output()
        .map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    Ok(())
}
#[::core::prelude::v1::test]
#[ignore = "runs only via the isolated private Windows tray fixture operator"]
fn private_tray_keeps_original_control_status_and_exits_after_shell_cleanup() {
    let shell = OrdinaryTray::start_private_fixture().expect("dedicated non-input desktop");
    let base = std::env::current_dir().unwrap();
    assert_eq!(base.file_name().unwrap(), "run");
    let dir = base.parent().unwrap().join("disposable-profile");
    assert!(!dir.exists());
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        dir.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    let payload = crate::ordinary_payload::OrdinaryPayload::WindowFixture;
    drop(
        WorkspaceStart::prepare(
            OrdinaryProfileMode::New,
            profile.clone(),
            payload.clone(),
            intent.owner_generation().to_owned(),
        )
        .unwrap(),
    );
    let seeded = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-run-notices.mjs", "seed"])
        .arg(dir.join("source-data"))
        .arg(dir.join("projects"))
        .output()
        .unwrap();
    assert!(
        seeded.status.success(),
        "{}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
        OrdinaryProfileMode::Existing,
        profile.clone(),
        payload,
        intent.owner_generation().to_owned(),
    )
    .unwrap();
    SavedBackgroundPreference::read(profile)
        .unwrap()
        .save(true)
        .unwrap();
    let data = dir.join("source-data");
    let phase = Arc::new(AtomicUsize::new(0));
    let observed = phase.clone();
    let problem: Arc<Mutex<Option<String>>> = Default::default();
    let err = problem.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1000.), px(750.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    cx.new(|cx| {
                        let mut v = OrdinaryStartupView::new(saved, w, cx);
                        v.tray.shell = Some(shell);
                        let clock = Instant::now();
                        let mut control = false;
                        cx.spawn_in(w, async move |view, cx| loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(75))
                                .await;
                            let stage = observed.load(Ordering::Acquire);
                            let target = view.update_in(cx, |v, w, cx| {
                                let Ok(RawWindowHandle::Win32(handle)) =
                                    HasWindowHandle::window_handle(w).map(|h| h.as_raw())
                                else {
                                    return Err("missing window".to_string());
                                };
                                let hwnd = HWND(handle.hwnd.get() as *mut _);
                                let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
                                if clock.elapsed() > Duration::from_secs(30) {
                                    return Err(format!("private tray stage {stage} timed out (window={visible}, initialized={}, shellReady={}, enabled={}, loading={}, busy={}, selected={}, control={control})",v.tray.initialized,v.tray.ready,v.tray.enabled(),v.loading,v.busy(),v.selected.as_ref().and_then(|s|s.task_id.as_deref()).is_some()));
                                }
                                match stage {
                                    0 if v.tray.enabled() && !v.loading => {
                                        if !control {
                                            control = v.enable_private_fixture_control(w, cx);
                                        }
                                        if control
                                            && data.join("native-control/connection.json").is_file()
                                        {
                                            return Ok(Some(true));
                                        }
                                    }
                                    1 => {
                                        unsafe { PostMessageW(Some(hwnd), WM_CLOSE, Default::default(), Default::default()) }
                                            .map_err(|e| e.to_string())?;
                                        observed.store(2, Ordering::Release);
                                    }
                                    2 if !visible && !v.ordinary_window_open() => {
                                        return Ok(Some(false))
                                    }
                                    3 => {
                                        v.handle_tray_action(NativeAction::OpenWindow, 0, w, cx);
                                        observed.store(4, Ordering::Release);
                                    }
                                    4 if visible && v.ordinary_window_open() => {
                                        return Ok(Some(true))
                                    }
                                    5 => {
                                        observed.store(6, Ordering::Release);
                                        v.handle_tray_action(NativeAction::Quit, 0, w, cx);
                                    }
                                    _ => {}
                                }
                                Ok(None)
                            });
                            let failure = match target {
                                Ok(Ok(Some(open))) => {
                                    let p = data.clone();
                                    let checked = cx
                                        .background_executor()
                                        .spawn(async move { original_status(&p, open) })
                                        .await;
                                    match checked {
                                        Ok(()) => {
                                            observed.store(stage + 1, Ordering::Release);
                                            None
                                        }
                                        Err(reason) => Some(reason),
                                    }
                                }
                                Ok(Ok(None)) => None,
                                Ok(Err(reason)) => Some(reason),
                                Err(_) => break,
                            };
                            if let Some(reason) = failure {
                                *err.lock().unwrap() = Some(reason);
                                let _ = view.update_in(cx, |_, w, _| w.remove_window());
                                break;
                            }
                        })
                        .detach();
                        v
                    })
                },
            )
            .unwrap();
        });
    assert_eq!(problem.lock().unwrap().take(), None);
    assert_eq!(phase.load(Ordering::Acquire), 6);
}
