//! Explicit ignored, private-desktop-only native lifecycle proof. No DOM access.
use super::*;
use std::sync::Mutex;
use windows::core::BOOL;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(id: u32) -> isize;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
    fn GetUserObjectInformationW(
        handle: isize,
        index: u32,
        buffer: *mut u16,
        len: u32,
        used: *mut u32,
    ) -> i32;
    fn CloseDesktop(handle: isize) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}
fn desktop_name(handle: isize) -> String {
    let mut name = [0u16; 256];
    let mut used = 0;
    assert_ne!(handle, 0);
    assert_ne!(
        unsafe { GetUserObjectInformationW(handle, 2, name.as_mut_ptr(), 512, &mut used) },
        0
    );
    String::from_utf16(&name[..name.iter().position(|c| *c == 0).unwrap()]).unwrap()
}
fn private_desktop() {
    let tag = std::env::var("MUSEBENCH_PROBE_DESKTOP").unwrap();
    let id = tag.strip_prefix("MuseBenchProbe").unwrap();
    assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) }),
        tag
    );
    let input = unsafe { OpenInputDesktop(0, 0, 1) };
    let name = desktop_name(input);
    unsafe { CloseDesktop(input) };
    assert_ne!(name, tag);
}
fn loaded(owner: &BillingWindows, destination: Destination, cx: &App) -> bool {
    owner.windows.get(&destination).is_some_and(|(_, entity)| {
        let view = entity.read(cx);
        let page = view.page.borrow();
        view.view.is_some()
            && page.host == "127.0.0.1"
            && page.notice == "Meta owns this checkout. Closing it does not confirm a purchase."
    })
}
fn settings(owner: &BillingWindows, cx: &App) -> Result<(), BrowserError> {
    let mut controllers = std::collections::BTreeSet::new();
    for (_, entity) in owner.windows.values() {
        let view = entity.read(cx);
        let raw = view
            .view
            .as_ref()
            .ok_or("No native billing controller")?
            .read(cx)
            .raw();
        assert!(controllers.insert(raw.controller().as_raw() as usize));
        unsafe {
            let settings = raw.webview().Settings()?;
            for get in [
                ICoreWebView2Settings::IsWebMessageEnabled,
                ICoreWebView2Settings::AreHostObjectsAllowed,
                ICoreWebView2Settings::AreDevToolsEnabled,
            ] {
                let mut enabled = BOOL::default();
                get(&settings, &mut enabled)?;
                assert!(!enabled.as_bool());
            }
            let settings = settings.cast::<ICoreWebView2Settings4>()?;
            let mut enabled = BOOL::default();
            settings.IsGeneralAutofillEnabled(&mut enabled)?;
            assert!(!enabled.as_bool());
            settings.IsPasswordAutosaveEnabled(&mut enabled)?;
            assert!(!enabled.as_bool());
        }
    }
    Ok(())
}

#[::core::prelude::v1::test]
#[ignore = "requires test-billing-checkout-window.ps1 on a non-input private Windows desktop"]
fn private_billing_checkout_window() {
    private_desktop();
    let cwd = std::env::current_dir().unwrap();
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(cwd.join("billing-fixture.json")).unwrap()).unwrap();
    assert_eq!(config["schemaVersion"], 1);
    let port: u16 = config["port"].as_u64().unwrap().try_into().unwrap();
    assert_ne!(port, 0);
    let profile_path = cwd.join("disposable-profile");
    assert!(!profile_path.exists());
    let args = vec![
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        profile_path.to_string_lossy().into_owned(),
    ];
    let intent = crate::ordinary_launch_intent(&args).unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    let origin = format!("http://127.0.0.1:{port}");
    let answer = Arc::new(Mutex::new(None::<Result<serde_json::Value, String>>));
    let result = answer.clone();
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        let _parent = gpui_kit::open_window(WindowOptions::default(), cx, |_,cx| cx.new(|_|FixtureParent)).unwrap();
        let mut owner = BillingWindows::new(profile);
        owner.session.borrow_mut().routes = Routes::Fixture(origin.clone());
        owner.open(Destination::Subscriptions, cx).unwrap();
        owner.open(Destination::ApiBilling, cx).unwrap();
        cx.spawn(async move |cx| {
            let clock = Instant::now(); let mut stage = 0; let mut failure = None;
            let mut pending_callbacks = 0; let mut reused = false; let mut blocked = 0;
            loop {
                cx.background_executor().timer(Duration::from_millis(20)).await;
                let done = cx.update(|cx| {
                    if clock.elapsed() > Duration::from_secs(30) && failure.is_none() {
                        failure = Some(format!("Private checkout stage {stage} timed out"));
                    }
                    if failure.is_none() {
                        let step: Result<(), String> = (|| {
                            match stage {
                                0 if loaded(&owner, Destination::Subscriptions, cx) && loaded(&owner, Destination::ApiBilling, cx) => {
                                    settings(&owner, cx).map_err(|_| "Native restricted settings differ")?;
                                    let id = owner.windows[&Destination::Subscriptions].1.entity_id();
                                    owner.open(Destination::Subscriptions, cx)?;
                                    reused = owner.windows.len() == 2 && owner.windows[&Destination::Subscriptions].1.entity_id() == id;
                                    if !reused { return Err("Destination window was not reused".into()); }
                                    let entity = &owner.windows[&Destination::Subscriptions].1;
                                    unsafe { entity.read(cx).view.as_ref().unwrap().read(cx).raw().webview()
                                        .Navigate(&HSTRING::from(format!("{origin}/redirect"))) }.map_err(|_| "Fixture redirect could not start")?;
                                    stage = 1;
                                }
                                1 => {
                                    blocked = owner.windows[&Destination::Subscriptions].1.read(cx).page.borrow().blocked_navigations;
                                    if blocked > 0 {
                                        owner.open(Destination::PlanDetails, cx)?;
                                        let (handle, entity) = owner.windows[&Destination::PlanDetails].clone();
                                        handle.update(cx, |_, window, cx| entity.update(cx, |view, cx| {
                                            // Poll the real production initializer once, then cancel the
                                            // same native request before its asynchronous callback returns.
                                            view.tick(window, cx);
                                            pending_callbacks = view.native_lease.as_ref().map(|l| l.snapshot().pending_callbacks).unwrap_or(0);
                                        })).map_err(|_| "Pending checkout window disappeared")?;
                                        if pending_callbacks == 0 { return Err("No actual pending native callback observed for cancellation".into()); }
                                        stage = 2;
                                    }
                                }
                                _ => (),
                            }
                            Ok(())
                        })();
                        if let Err(error) = step { failure = Some(error); }
                    }
                    if stage == 2 || failure.is_some() {
                        if owner.close_all(cx) {
                            *result.lock().unwrap() = Some(match failure.take() {
                                Some(error) => Err(error),
                                None => Ok(serde_json::json!({"schemaVersion":1,"scope":"private-native-loopback-checkout",
                                    "reusedDestination":reused,"distinctControllers":2,"blockedRemoteNavigations":blocked,
                                    "cancelledActualPendingCallbacks":pending_callbacks,"nativeCleanupSettled":true,
                                    "providerAccounts":false,"domReadOrInjection":false,"physicalInput":false})),
                            });
                            cx.quit(); return true;
                        }
                        if clock.elapsed() > Duration::from_secs(45) {
                            *result.lock().unwrap() = Some(Err("Native checkout closure remains unconfirmed".into()));
                            cx.quit(); return true;
                        }
                    }
                    false
                });
                if done { break }
            }
        }).detach();
    });
    let evidence = answer.lock().unwrap().take().unwrap().unwrap();
    std::fs::write(
        cwd.join("billing-native-receipt.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
    assert!(!profile_path
        .join("webview-partitions/personal-official-v1")
        .exists());
    assert!(profile_path
        .join("webview-partitions/billing-meta-v1")
        .is_dir());
}

struct FixtureParent;
impl Render for FixtureParent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[path="billing_reader_private_test.rs"]
mod reader_test;
