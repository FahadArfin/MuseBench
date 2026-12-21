//! Native Settings destination over the retained owned host.
#[path="ordinary_theme.rs"] mod ordinary_theme;
pub(crate) use ordinary_theme::{apply_appearance_preferences,SystemContrast,system_client_area_animations};
use crate::{
    continuation_shell::{
        LifecycleBindings, NativeConstructor, NativeSurface, SurfaceClose, SurfaceHooks,
    },
    host_service::HostHandle,
    settings::{AppearanceApplication, SettingsPanel},
    settings_service::SettingsServiceHandle,
};
use gpui_kit::{
    component::{MotionTokens, Theme, ThemeMode},
    *,
};
use musebench_core::{
    code_protocol::{CodeData, CodeOperation, CodeResult, CodeSnapshotParams},
    settings::SettingsContext,
};
use musebench_platform::background::OwnerReceipt;
use serde_json::json;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

const UNOBSERVED_SCOPE: &str = "settings-scope-unobserved";

struct SettingsDestination {
    host: HostHandle,
    // The exact channel lives as long as this owner, including original close.
    _service: SettingsServiceHandle,
    scope: Rc<RefCell<SettingsContext>>,
    panel: Option<Entity<SettingsPanel>>,
    scope_request: Option<String>,
    scope_revision: u64,
    minimum_revision: u64,
    scope_dirty: bool,
    next_scope_read: Instant,
    visible: bool,
    closing: Option<String>,
    applied: Option<AppearanceApplication>,
}

impl SettingsDestination {
    fn new(
        host: HostHandle,
        service: SettingsServiceHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scope = Rc::new(RefCell::new(SettingsContext {
            scope_id: UNOBSERVED_SCOPE.into(),
            generation: service.generation().into(),
            account_generation: 0,
            expected_revision: 0,
        }));
        let selected = scope.clone();
        let binding = service.binding(Rc::new(move || selected.borrow().clone()));
        let panel = cx.new(|cx| SettingsPanel::new(Some(binding), window, cx));
        let result = Self {
            host,
            _service: service,
            scope,
            panel: Some(panel),
            scope_request: None,
            scope_revision: 0,
            minimum_revision: 0,
            scope_dirty: true,
            next_scope_read: Instant::now(),
            visible: true,
            closing: None,
            applied: None,
        };
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            if this
                .update_in(cx, |this, window, cx| {
                    this.poll(window, cx);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        result
    }
    fn invalidate_scope(&mut self, cx: &mut Context<Self>) {
        let mut next = self.scope.borrow().clone();
        next.scope_id = UNOBSERVED_SCOPE.into();
        if crate::settings::SettingsTransport::observe_scope(&self._service, &next).is_err() {
            return;
        }
        *self.scope.borrow_mut() = next;
        if let Some(panel) = &self.panel {
            panel.update(cx, |panel, _| panel.observe_scope());
        }
        self.scope_dirty = true;
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(event) = self.host.take_invalidation() {
            self.minimum_revision = self.minimum_revision.max(event.revision.0);
            self.invalidate_scope(cx);
        }
        if let Some(id) = &self.scope_request {
            if let Some(result) = self.host.take_response(id) {
                self.scope_request = None;
                if let Ok(response) = result {
                    if let Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) =
                        response.result
                    {
                        if snapshot.revision.0 >= self.minimum_revision
                            && snapshot.revision.0 >= self.scope_revision
                        {
                            // Account generation zero is the actual closed fixture's
                            // source contract; no real account is discovered here.
                            let mut next = self.scope.borrow().clone();
                            next.scope_id = snapshot
                                .active
                                .map(|target| target.project_id)
                                .unwrap_or_else(|| "fixture-project-unselected".into());
                            if crate::settings::SettingsTransport::observe_scope(
                                &self._service,
                                &next,
                            )
                            .is_err()
                            {
                                return;
                            }
                            *self.scope.borrow_mut() = next;
                            self.scope_revision = snapshot.revision.0;
                            self.scope_dirty = false;
                            if let Some(panel) = &self.panel {
                                panel.update(cx, |panel, _| panel.observe_scope());
                            }
                        }
                    }
                }
            }
        }
        if self.closing.is_none()
            && self.visible
            && self.scope_request.is_none()
            && (self.scope_dirty || Instant::now() >= self.next_scope_read)
        {
            self.next_scope_read = Instant::now() + Duration::from_millis(500);
            if let Ok(id) = self
                .host
                .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
            {
                self.scope_request = Some(id);
            }
        }
        if let Some(panel) = &self.panel {
            let application = panel.update(cx, |panel, _| {
                panel.poll();
                panel.take_appearance_application()
            });
            if self.closing.is_none() {
                if let Some(application) = application {
                    if application.context.scope_id == self.scope.borrow().scope_id
                        && application.context.generation == self.scope.borrow().generation
                        && application.context.account_generation
                            == self.scope.borrow().account_generation
                    {
                        apply_appearance(&application, window, cx);
                        self.applied = Some(application);
                    }
                }
            }
        }
    }
    fn close(&mut self, action: SurfaceClose, cx: &mut Context<Self>) -> Option<OwnerReceipt> {
        let id = match &action {
            SurfaceClose::Begin { request_id } | SurfaceClose::Poll { request_id } => request_id,
        };
        if self.closing.as_ref().is_some_and(|current| current != id) {
            return Some(OwnerReceipt::unknown("settings"));
        }
        self.closing = Some(id.clone());
        let receipt = self
            .panel
            .as_ref()?
            .update(cx, |panel, _| panel.close(action));
        // Consume the original scope read before releasing this owner. No new
        // read or mutation is admitted after the close fence.
        if receipt.as_ref().is_some_and(|receipt| receipt.unknown) || self.scope_request.is_none() {
            receipt
        } else {
            None
        }
    }
    fn observation(&self, cx: &App) -> serde_json::Value {
        json!({"scopeId":self.scope.borrow().scope_id,"scopeRevision":self.scope_revision,"scopeReady":self.scope.borrow().scope_id != UNOBSERVED_SCOPE,"pendingScope":self.scope_request.is_some(),"visible":self.visible,"closing":self.closing,"settings":self.panel.as_ref().map(|p|p.read(cx).observation()),"appliedAppearance":self.applied.as_ref().map(|a|json!({"scopeId":a.context.scope_id,"generation":a.context.generation,"accountGeneration":a.context.account_generation,"acknowledgedRevision":a.acknowledged_revision,"refreshedRevision":a.refreshed_revision,"preferences":a.preferences}))})
    }
}

fn apply_appearance(application: &AppearanceApplication, window: &mut Window, cx: &mut App) {
    apply_appearance_preferences(&application.preferences, window, cx);
}
impl Render for SettingsDestination {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("native-settings-destination")
            .size_full()
            .flex()
            .flex_col()
            .children(self.panel.clone())
    }
}

/// The shell removes a retired owner's hooks only after its original confirmed
/// clean receipt and exact refused-close resume. A latched/unknown owner cannot
/// be silently replaced by invoking the factory again.
pub fn native_constructor(generation: String, lifecycle: LifecycleBindings) -> NativeConstructor {
    Rc::new(move |host, window, cx| {
        if lifecycle
            .try_borrow()
            .map_err(|_| "settings-lifecycle-busy")?
            .contains_key("settings")
        {
            return Err("settings-destination-already-owned");
        }
        let service = host.new_settings_channel().map_err(|error| match error {
            musebench_bridge::HostError::Rejected => "settings-channel-busy",
            _ => "settings-host-unavailable",
        })?;
        if service.generation() != generation {
            return Err("settings-generation-mismatch");
        }
        let destination = cx.new(|cx| SettingsDestination::new(host.clone(), service, window, cx));
        let visibility = destination.downgrade();
        let resume = destination.downgrade();
        let snapshot = destination.downgrade();
        lifecycle
            .try_borrow_mut()
            .map_err(|_| "settings-lifecycle-busy")?
            .insert(
                "settings".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, cx| {
                        visibility
                            .update(cx, |this, cx| {
                                this.visible = visible;
                                if let Some(panel) = &this.panel {
                                    panel.update(cx, |panel, _| panel.set_visible(visible));
                                }
                                cx.notify();
                            })
                            .map_err(|_| "settings-owner-unavailable")
                    })),
                    resume_close: Some(Rc::new(move |request, _, cx| {
                        let _exact = resume
                            .read_with(cx, |this, _| this.closing.as_deref() == Some(request))
                            .unwrap_or(false);
                        false
                    })),
                    snapshot: Some(Rc::new(move |cx| {
                        snapshot
                            .read_with(cx, |this, cx| this.observation(cx))
                            .unwrap_or_else(|_| json!({"unknown":true}))
                    })),
                },
            );
        let close = destination.downgrade();
        Ok(NativeSurface {
            view: destination.into(),
            owner_id: "settings".into(),
            close: Rc::new(move |action, _, cx| {
                close
                    .update(cx, |this, cx| this.close(action, cx))
                    .ok()
                    .flatten()
            }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_control,
        host_service::{HostConfig, HostOwner},
    };
    use ::core::prelude::v1::test;
    use gpui_kit::component::{ActiveTheme, Root, ThemeMode};
    use musebench_core::{code_protocol::*, settings::*};
    use musebench_platform::profile::PilotProfile;
    use serde_json::json;
    use std::{
        cell::RefCell,
        collections::BTreeMap,
        path::{Path, PathBuf},
        rc::Rc,
        sync::Arc,
        time::{Duration, Instant},
    };

    #[track_caller]
    fn wait(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "Settings native fixture deadline"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[track_caller]
    fn wait_for_stage(stage: &str, mut ready: impl FnMut() -> (bool, serde_json::Value)) {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let (settled, observation) = ready();
            if settled {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "Settings native fixture deadline at {stage}; observation={observation}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn fixture() -> (PathBuf, Arc<PilotProfile>, HostOwner) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let root = std::env::temp_dir().join(format!(
            "musebench-settings-native-{}-{}-{}",
            std::process::id(),
            app_control::now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, _) = app_control::channel("settings-native".into());
        let owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "settings-native".into(),
            },
            control,
        )
        .unwrap();
        wait(|| owner.handle.is_ready());
        (root, profile, owner)
    }
    fn remove_fixture(fixture: PathBuf) {
        let checked = fixture.canonicalize().unwrap();
        assert!(checked.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        assert!(checked
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("musebench-settings-native-"));
        assert!(checked.join(".musebench-rust-pilot-fixture.json").is_file());
        // The actor publishes closed before its last OS handles are dropped.
        // Wait only for those disposable fixture handles during test teardown.
        wait(|| match std::fs::remove_dir_all(&checked) {
            Ok(()) => true,
            Err(error) if matches!(error.raw_os_error(), Some(32 | 145)) => false,
            Err(error) => panic!("fixture teardown: {error}"),
        });
    }
    fn call(host: &HostHandle, operation: CodeOperation) -> CodeResponse {
        let mut id = None;
        wait(|| match host.submit(operation.clone()) {
            Ok(value) => {
                id = Some(value);
                true
            }
            Err(musebench_bridge::HostError::Rejected) => false,
            Err(error) => panic!("fixture Code admission {error:?}"),
        });
        let mut response = None;
        wait(|| {
            response = host.take_response(id.as_ref().unwrap());
            response.is_some()
        });
        response.unwrap().unwrap()
    }
    fn code_snapshot(host: &HostHandle) -> CodeSnapshot {
        match call(host, CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
            .result
            .unwrap()
        {
            CodeResult::CodeSnapshot(CodeData::Inline(snapshot)) => snapshot,
            _ => panic!("bounded inline Code snapshot expected"),
        }
    }
    #[gpui_kit::test]
    fn actual_source_scope_acknowledged_theme_and_clean_channel_recreation(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture();
        let host = owner.handle.clone();
        let lifecycle = Rc::new(RefCell::new(BTreeMap::new()));
        let factory = native_constructor("settings-native".into(), lifecycle.clone());
        let destination = Rc::new(RefCell::new(None));
        let saved = destination.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let mut surface = None;
            // Constructor retries here are test-only, and only for refused
            // channel admission. Production navigation returns immediately.
            wait(|| match factory(&host, window, cx) {
                Ok(s) => {
                    surface = Some(s);
                    true
                }
                Err("settings-channel-busy") => false,
                Err(e) => panic!("constructor {e}"),
            });
            let view = surface
                .unwrap()
                .view
                .downcast::<SettingsDestination>()
                .unwrap();
            *saved.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = destination.borrow().as_ref().unwrap().clone();
        wait(|| {
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.poll(window, cx);
                    view.panel.as_ref().is_some_and(|panel| {
                        panel.read(cx).model.snapshot.revision > 0
                            && panel.read(cx).observation()["pending"] == false
                    })
                })
            })
        });
        cx.update(|_, cx| {
            view.read_with(cx, |view, cx| {
                assert_eq!(view.scope.borrow().scope_id, "fixture-project-unselected");
                assert_eq!(
                    view.panel
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .model
                        .snapshot
                        .scope_id,
                    "fixture-project-unselected"
                );
            })
        });
        // Source selection changes through the real closed Code endpoint.
        let code = code_snapshot(&host);
        call(
            &host,
            CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
                target: code.active,
                expected: CodeProjectCreateParamsExpected {
                    selection: code.selection,
                },
                name: "Native settings selected fixture".into(),
                goals: "Disposable scope proof".into(),
                context: String::new(),
            }),
        );
        let selected = code_snapshot(&host).active.unwrap().project_id;
        wait_for_stage("selected-project-scope", || {
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.poll(window, cx);
                    let ready=view.scope.borrow().scope_id == selected
                        && view.panel.as_ref().is_some_and(|panel| {
                            panel.read(cx).model.snapshot.scope_id == selected
                                && panel.read(cx).model.snapshot.revision > 0
                                && panel.read(cx).observation()["pending"] == false
                        });
                    let panel=view.panel.as_ref().map(|panel|panel.read(cx).observation());
                    (ready,json!({"hostReady":host.is_ready(),"hostClosed":host.is_closed(),"scopeMatchesSelected":view.scope.borrow().scope_id==selected,"scopeDirty":view.scope_dirty,"pendingScope":view.scope_request.is_some(),"scopeRevision":view.scope_revision,"minimumRevision":view.minimum_revision,"settingsScopeMatchesSelected":view.panel.as_ref().is_some_and(|panel|panel.read(cx).model.snapshot.scope_id==selected),"settingsUnknown":panel.as_ref().map(|panel|&panel["unknown"]),"settingsPending":panel.as_ref().map(|panel|&panel["pending"]),"settingsStatus":panel.as_ref().map(|panel|&panel["status"]),"settingsRevision":panel.as_ref().map(|panel|&panel["revision"])}))
                })
            })
        });
        for (key, value) in [
            ("theme", json!("light")),
            ("textSize", json!("large")),
            ("font", json!("mono")),
            ("reducedMotion", json!(true)),
        ] {
            let before = cx.update(|_, cx| view.read_with(cx, |view, _| view.applied.clone()));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.panel.as_ref().unwrap().update(cx, |panel, _| {
                        panel.command(SettingsCommand::Preference {
                            key: key.into(),
                            value: value.clone(),
                        })
                    });
                    assert_eq!(
                        view.applied, before,
                        "click alone cannot apply a native theme"
                    );
                })
            });
            wait(|| {
                cx.update(|window, cx| {
                    view.update(cx, |view, cx| {
                        view.poll(window, cx);
                        view.applied.as_ref().is_some_and(|a| {
                            a.preferences.get(key) == Some(&value)
                                && before
                                    .as_ref()
                                    .is_none_or(|b| a.refreshed_revision > b.refreshed_revision)
                        })
                    })
                })
            });
        }
        cx.update(|_, cx| {
            assert_eq!(cx.theme().mode, ThemeMode::Light);
            assert_eq!(cx.theme().font_size, px(16.));
            assert_eq!(cx.theme().font_family.as_ref(), "Consolas");
            assert_eq!(cx.theme().motion.duration_normal, Duration::ZERO);
        });
        // The original per-channel close drains and permanently latches.
        let mut receipt = None;
        wait(|| {
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.poll(window, cx);
                    receipt = view.close(
                        SurfaceClose::Begin {
                            request_id: "global-refused-1".into(),
                        },
                        cx,
                    );
                    receipt.is_some()
                })
            })
        });
        assert!(receipt.unwrap().confirmed);
        cx.update(|window, cx| {
            let hooks = lifecycle.borrow().get("settings").unwrap().clone();
            assert!(!hooks.resume_close.as_ref().unwrap()(
                "different-close",
                window,
                cx
            ));
            assert!(
                !hooks.resume_close.as_ref().unwrap()("global-refused-1", window, cx),
                "old latched panel must never unlatch; shell retires clean owner"
            );
        });
        // Model a different owner refusing the same global close. The shell's
        // confirmed-clean retirement drops the old view and hooks, then lazy
        // navigation constructs a new channel against this identical host.
        let other = musebench_platform::background::OwnerReceipt {
            owner_id: "other".into(),
            persisted: false,
            dirty: true,
            busy: false,
            confirmed: true,
            unknown: false,
        };
        assert!(other.dirty && other.confirmed);
        let retired = root.read_with(cx, |root, _| root.view().clone());
        assert!(retired.entity_id() == view.entity_id());
        lifecycle.borrow_mut().remove("settings");
        let mut replacement = None;
        cx.update(|window, cx| {
            wait(|| match factory(&host, window, cx) {
                Ok(surface) => {
                    replacement = Some(surface.view.downcast::<SettingsDestination>().unwrap());
                    true
                }
                Err("settings-channel-busy") => false,
                Err(e) => panic!("same-host recreation {e}"),
            })
        });
        let replacement = replacement.unwrap();
        wait(|| {
            cx.update(|window, cx| {
                replacement.update(cx, |view, cx| {
                    view.poll(window, cx);
                    view.panel.as_ref().is_some_and(|panel| {
                        panel
                            .read(cx)
                            .model
                            .snapshot
                            .appearance
                            .preferences
                            .get("theme")
                            == Some(&json!("light"))
                    })
                })
            })
        });
        cx.update(|_, cx| {
            replacement.read_with(cx, |view, cx| {
                assert_eq!(view.scope.borrow().scope_id, selected);
                assert!(
                    view.panel
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .model
                        .snapshot
                        .appearance
                        .writable
                );
            })
        });
        // Dispose only the explicitly created fixture host/profile.
        assert!(owner.shutdown().fully_confirmed());
        drop(profile);
        drop(owner);
        remove_fixture(fixture);
    }

    #[gpui_kit::test]
    fn actual_unconfirmed_source_write_fences_close_and_replacement(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture();
        let host = owner.handle.clone();
        let lifecycle = Rc::new(RefCell::new(BTreeMap::new()));
        let factory = native_constructor("settings-native".into(), lifecycle.clone());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let mut surface = None;
            wait(|| match factory(&host, window, cx) {
                Ok(value) => {
                    surface = Some(value);
                    true
                }
                Err("settings-channel-busy") => false,
                Err(error) => panic!("fixture constructor {error}"),
            });
            Root::new(surface.unwrap().view, window, cx)
        });
        let view = root.read_with(cx, |root, _| {
            root.view()
                .clone()
                .downcast::<SettingsDestination>()
                .unwrap()
        });
        wait(|| {
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.poll(window, cx);
                    view.panel.as_ref().is_some_and(|panel| {
                        panel.read(cx).model.snapshot.revision > 0
                            && panel.read(cx).observation()["pending"] == false
                    })
                })
            })
        });
        // Make the explicitly disposable source preference destination unwritable
        // as a file. The real writePreferences call must return unconfirmed.
        let destination = fixture.join("profiles/run/settings-local-storage.json");
        assert!(!destination.exists());
        std::fs::create_dir(&destination).unwrap();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.panel.as_ref().unwrap().update(cx, |panel, _| {
                    panel.command(SettingsCommand::Preference {
                        key: "theme".into(),
                        value: json!("light"),
                    })
                })
            })
        });
        wait(|| {
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.poll(window, cx);
                    view.panel.as_ref().unwrap().read(cx).model.unknown
                })
            })
        });
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let receipt = view
                    .close(
                        SurfaceClose::Begin {
                            request_id: "unknown-original".into(),
                        },
                        cx,
                    )
                    .unwrap();
                assert!(receipt.unknown && !receipt.confirmed);
                assert!(view.applied.is_none());
            });
            let hooks = lifecycle.borrow().get("settings").unwrap().clone();
            assert!(!hooks.resume_close.as_ref().unwrap()(
                "unknown-original",
                window,
                cx
            ));
            assert!(!hooks.resume_close.as_ref().unwrap()(
                "old-request",
                window,
                cx
            ));
            assert!(
                matches!(
                    factory(&host, window, cx),
                    Err("settings-destination-already-owned")
                ),
                "unknown owner may never be replaced by a fresh channel"
            );
        });
        assert!(
            !owner.shutdown().fully_confirmed(),
            "unknown source write must refuse normal host shutdown"
        );
        // This test deliberately created unknown state. Its disposable owner is
        // force-dropped only after proving refusal; this is not a clean receipt.
        drop(owner);
        wait(|| host.is_closed());
        // Unknown OwnedHost destruction intentionally retains the OS profile
        // lease until this test process exits. Preserve that disposable fixture;
        // trying to delete it here would erase the ownership evidence or fail.
        assert!(fixture
            .join("profiles/run/.rust-profile-owner.json")
            .is_file());
        drop(profile);
    }
}
