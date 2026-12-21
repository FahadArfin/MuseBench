//! Native trusted-editor callback ownership. Install before navigation; activation is
//! allowed only after successful exact-document NavigationCompleted for this epoch.
//! Remote browser construction must never call this installer.
#[cfg(target_os = "windows")]
mod windows_runtime {
    use musebench_core::editor::{
        EditorCapability, EditorPolicy, EditorRequest, EditorSource, EDITOR_DOCUMENT_URL,
        EDITOR_FRAME_BYTES,
    };
    use std::{cell::RefCell, rc::Rc};
    use webview2_com::{
        take_pwstr, Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
        NavigationStartingEventHandler, ProcessFailedEventHandler, SourceChangedEventHandler,
        WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
    };
    use windows::core::{BOOL, HSTRING, PWSTR};

    pub enum EditorEvent {
        Ready {
            navigation_epoch: u64,
        },
        Revoked {
            navigation_epoch: u64,
        },
        Request {
            source: EditorSource,
            request: Box<EditorRequest>,
        },
        Denied,
    }
    struct State {
        generation: String,
        view_id: String,
        epoch: u64,
        navigation_id: Option<u64>,
        started: bool,
        ready: bool,
        policy: Option<EditorPolicy>,
        emit: Box<dyn Fn(EditorEvent)>,
    }
    impl State {
        fn revoke(&mut self) {
            if let Some(mut policy) = self.policy.take() {
                policy.revoke();
            }
            self.ready = false;
            self.navigation_id = None;
            (self.emit)(EditorEvent::Revoked {
                navigation_epoch: self.epoch,
            });
        }
    }
    // Fail closed before calling native code: a synchronous callback from the
    // disable operation must not observe the old policy or a live epoch.
    fn revoke_before_disable(state: &Rc<RefCell<State>>, disable: impl FnOnce()) {
        state.borrow_mut().revoke();
        disable();
    }

    // The native view and its callbacks belong to the GPUI UI apartment.
    // COM retains registered handlers, whose closures own their Rc and HSTRING
    // captures. The bridge owns an AddRef'd view and registration tokens until
    // Drop. Failed removal can retain a handler, but revoked state denies it.
    // Native apartment and teardown ordering still require Windows integration proof.
    fn activate_before_enable(
        state: &Rc<RefCell<State>>, capability: EditorCapability,
        enable: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        {
            let mut state = state.borrow_mut();
            if !state.ready || state.policy.is_some() || capability.generation != state.generation
                || capability.view_id != state.view_id || capability.navigation_epoch != state.epoch {
                return Err("editor activation requires the completed native epoch".into());
            }
            state.policy = Some(EditorPolicy::new(capability).map_err(str::to_owned)?);
        }
        // Native calls may dispatch callbacks. No RefCell borrow crosses this call.
        if let Err(error) = enable() {
            state.borrow_mut().revoke();
            return Err(error);
        }
        let state = state.borrow();
        if !state.ready || state.policy.is_none() {
            return Err("editor was revoked during activation".into());
        }
        Ok(())
    }

    #[cfg(test)]
    #[::core::prelude::v1::test]
    fn editor_activation_releases_state_before_native_callback() {
        let state = Rc::new(RefCell::new(State {
            generation: "fixture".into(), view_id: "view".into(), epoch: 3,
            navigation_id: Some(7), started: true, ready: true, policy: None,
            emit: Box::new(|_| {}),
        }));
        let capability = || EditorCapability {
            generation: "fixture".into(), view_id: "view".into(), navigation_epoch: 3,
            item_id: "item-1".into(), methods: vec![], commands: vec![], token: "a".repeat(43),
        };
        let result = activate_before_enable(&state, capability(), || {
            assert!(state.borrow().policy.is_some());
            state.borrow_mut().revoke();
            Ok(())
        });
        assert!(result.is_err());
        assert!(!state.borrow().ready && state.borrow().policy.is_none());
        state.borrow_mut().ready = true;
        assert!(activate_before_enable(&state, capability(), || Err("fixture failure".into())).is_err());
        assert!(!state.borrow().ready && state.borrow().policy.is_none());
    }

    #[cfg(test)]
    #[::core::prelude::v1::test]
    fn editor_revokes_state_before_native_disable() {
        let state = Rc::new(RefCell::new(State {
            generation: "fixture".into(), view_id: "view".into(), epoch: 3,
            navigation_id: Some(7), started: true, ready: true, policy: None,
            emit: Box::new(|_| {}),
        }));
        revoke_before_disable(&state, || {
            let state = state.borrow();
            assert!(!state.ready);
            assert!(state.navigation_id.is_none());
            assert!(state.policy.is_none());
        });
    }

    /// UI-thread owner; Drop revokes before unregistering native callbacks.
    pub struct NativeEditorBridge {
        native: ICoreWebView2,
        state: Rc<RefCell<State>>,
        message_token: Option<i64>,
        starting_token: Option<i64>,
        completed_token: Option<i64>,
        failed_token: Option<i64>,
        source_token: Option<i64>,
        asset_token: Option<i64>,
        asset_filter: Option<String>,
    }
    impl NativeEditorBridge {
        /// The constructor of the distinct editor partition must restrict resources,
        /// deny frame navigation/popups/downloads/permissions, and provide CSP separately.
        pub fn install(
            native: &ICoreWebView2,
            generation: String,
            view_id: String,
            emit: impl Fn(EditorEvent) + 'static,
        ) -> windows::core::Result<Self> {
            let state = Rc::new(RefCell::new(State {
                generation,
                view_id,
                epoch: 0,
                navigation_id: None,
                started: false,
                ready: false,
                policy: None,
                emit: Box::new(emit),
            }));
            let mut bridge = Self {
                native: native.clone(),
                state,
                message_token: None,
                starting_token: None,
                completed_token: None,
                failed_token: None,
                source_token: None,
                asset_token: None,
                asset_filter: None,
            };
            unsafe {
                let settings = native.Settings()?;
                settings.SetIsWebMessageEnabled(false)?;
                settings.SetAreHostObjectsAllowed(false)?;
                settings.SetAreDevToolsEnabled(false)?;
                settings.SetAreDefaultContextMenusEnabled(false)?;
                settings.SetAreDefaultScriptDialogsEnabled(false)?;
                let state = bridge.state.clone();
                let mut token = 0;
                native.add_NavigationStarting(
                    &NavigationStartingEventHandler::create(Box::new(move |sender, args| {
                        let Some(args) = args else {
                            state.borrow_mut().revoke();
                            if let Some(sender) = sender {
                                sender.Settings()?.SetIsWebMessageEnabled(false)?;
                            }
                            return Ok(());
                        };
                        let mut uri = PWSTR::null();
                        if let Err(error) = args.Uri(&mut uri) {
                            state.borrow_mut().revoke();
                            let _ = args.SetCancel(true);
                            return Err(error);
                        }
                        let uri = take_pwstr(uri);
                        // Construction may finish a blank navigation after event
                        // installation. It never consumes the provisioned epoch.
                        let initial_blank = {
                            let state = state.borrow();
                            !state.started && uri == "about:blank"
                        };
                        if initial_blank {
                            args.SetCancel(true)?;
                            return Ok(());
                        }
                        // Revoke before native calls, which can dispatch callbacks.
                        state.borrow_mut().revoke();
                        if let Some(sender) = sender {
                            if let Err(error) = sender.Settings().and_then(|s| s.SetIsWebMessageEnabled(false)) {
                                let _ = args.SetCancel(true);
                                return Err(error);
                            }
                        }
                        let mut state = state.borrow_mut();
                        state.epoch = state.epoch.saturating_add(1);
                        let mut navigation_id = 0;
                        args.NavigationId(&mut navigation_id)?;
                        // Exactly one initial navigation is admitted. Reload/recovery requires a new native view/owner.
                        if state.started || uri != EDITOR_DOCUMENT_URL {
                            state.navigation_id = None;
                            drop(state);
                            args.SetCancel(true)?;
                            return Ok(());
                        }
                        state.started = true;
                        state.navigation_id = Some(navigation_id);
                        Ok(())
                    })),
                    &mut token,
                )?;
                bridge.starting_token = Some(token);
                let state = bridge.state.clone();
                let mut token = 0;
                native.add_NavigationCompleted(
                    &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                        let (Some(sender), Some(args)) = (sender, args) else {
                            return Ok(());
                        };
                        let mut success = BOOL::default();
                        args.IsSuccess(&mut success)?;
                        let mut navigation_id = 0;
                        args.NavigationId(&mut navigation_id)?;
                        let mut uri = PWSTR::null();
                        sender.Source(&mut uri)?;
                        let uri = take_pwstr(uri);
                        let mut state = state.borrow_mut();
                        // Ignore completion from an older blank/cancelled navigation;
                        // it cannot activate or revoke a different current navigation.
                        if state.navigation_id != Some(navigation_id) {
                            return Ok(());
                        }
                        if success.as_bool() && uri == EDITOR_DOCUMENT_URL {
                            state.ready = true;
                            (state.emit)(EditorEvent::Ready {
                                navigation_epoch: state.epoch,
                            });
                        } else {
                            state.revoke();
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                bridge.completed_token = Some(token);
                let state = bridge.state.clone();
                let mut token = 0;
                native.add_ProcessFailed(
                    &ProcessFailedEventHandler::create(Box::new(move |sender, _| {
                        state.borrow_mut().revoke();
                        if let Some(sender) = sender {
                            sender.Settings()?.SetIsWebMessageEnabled(false)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                bridge.failed_token = Some(token);
                let state = bridge.state.clone();
                let mut token = 0;
                native.add_SourceChanged(
                    &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                        if let Some(sender) = sender {
                            let mut uri = PWSTR::null();
                            sender.Source(&mut uri)?;
                            if take_pwstr(uri) != EDITOR_DOCUMENT_URL {
                                state.borrow_mut().revoke();
                                sender.Settings()?.SetIsWebMessageEnabled(false)?;
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                bridge.source_token = Some(token);
                let state = bridge.state.clone();
                let mut token = 0;
                // Microsoft documents the *core* event as top-level only. Never register Frame2's event.
                // https://learn.microsoft.com/microsoft-edge/webview2/reference/win32/icorewebview2#add_webmessagereceived
                native.add_WebMessageReceived(
                    &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                        let Some(args) = args else {
                            return Ok(());
                        };
                        let mut uri = PWSTR::null();
                        args.Source(&mut uri)?;
                        let uri = take_pwstr(uri);
                        let mut raw = PWSTR::null();
                        args.TryGetWebMessageAsString(&mut raw)?;
                        let raw = take_pwstr(raw);
                        let mut state = state.borrow_mut();
                        let source = EditorSource {
                            generation: state.generation.clone(),
                            view_id: state.view_id.clone(),
                            navigation_epoch: state.epoch,
                            url: uri,
                            top_frame: true,
                        };
                        let result = state
                            .policy
                            .as_mut()
                            .ok_or("editor not active")
                            .and_then(|policy| policy.authorize(&source, &raw));
                        match result {
                            Ok(request) => (state.emit)(EditorEvent::Request {
                                source,
                                request: Box::new(request),
                            }),
                            Err(_) => (state.emit)(EditorEvent::Denied),
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                bridge.message_token = Some(token);
            }
            Ok(bridge)
        }
        pub fn activate(&self, capability: EditorCapability) -> Result<(), String> {
            let result = activate_before_enable(&self.state, capability, || unsafe {
                self.native.Settings()
                    .and_then(|settings| settings.SetIsWebMessageEnabled(true))
                    .map_err(|error| error.to_string())
            });
            if result.is_err() && self.state.borrow().policy.is_none() {
                // If enabling failed or a callback revoked the epoch, keep the
                // native message channel disabled as well as the local policy.
                unsafe {
                    if let Ok(settings) = self.native.Settings() {
                        let _ = settings.SetIsWebMessageEnabled(false);
                    }
                }
            }
            result
        }
        /// The asset server supplies this secret through the host channel only. It is
        /// injected into matching requests by this trusted native view, never bootstrap JSON.
        pub fn install_asset_transport(
            &mut self,
            origin: &str,
            secret: &str,
        ) -> Result<(), String> {
            let port = origin
                .strip_prefix("http://127.0.0.1:")
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|port| *port > 0);
            if self.asset_filter.is_some()
                || port.is_none()
                || origin != format!("http://127.0.0.1:{}", port.unwrap_or(0))
                || secret.len() != 43
                || !secret
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err("invalid owned editor asset transport".into());
            }
            let prefix = format!("{origin}/asset/");
            let filter = format!("{origin}/*");
            let state = self.state.clone();
            let secret = HSTRING::from(secret);
            let mut token = 0;
            unsafe {
                self.native
                    .AddWebResourceRequestedFilter(
                        &HSTRING::from(&filter),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    )
                    .map_err(|error| error.to_string())?;
                self.asset_filter = Some(filter);
                self.native
                    .add_WebResourceRequested(
                        &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                            let Some(args) = args else {
                                return Ok(());
                            };
                            let request = args.Request()?;
                            let headers = request.Headers()?;
                            let name = HSTRING::from("x-musebench-editor-view");
                            // A page-supplied header is never proof; remove it before checking native state.
                            let mut supplied = BOOL::default();
                            headers.Contains(&name, &mut supplied)?;
                            if supplied.as_bool() {
                                headers.RemoveHeader(&name)?;
                            }
                            let mut uri = PWSTR::null();
                            request.Uri(&mut uri)?;
                            let uri = take_pwstr(uri);
                            let mut method = PWSTR::null();
                            request.Method(&mut method)?;
                            let method = take_pwstr(method);
                            let authorized = {
                                let state = state.borrow();
                                state.ready && state.policy.is_some()
                            };
                            if authorized && uri.starts_with(&prefix)
                                && uri.len() <= 2048
                                && matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS")
                            {
                                headers.SetHeader(&name, &secret)?;
                                // A reentrant revoke must not leave an authorized
                                // header attached to a request after the epoch ends.
                                let still_authorized = {
                                    let state = state.borrow();
                                    state.ready && state.policy.is_some()
                                };
                                if !still_authorized { headers.RemoveHeader(&name)?; }
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|error| error.to_string())?;
            }
            self.asset_token = Some(token);
            Ok(())
        }
        /// Recheck before dispatching a queued request or admitting a managed resource.
        /// The caller must still compare the captured source epoch to this current source.
        pub fn current_source(&self) -> Option<EditorSource> {
            // Read COM state before borrowing callback state: a native getter
            // must not hold a RefCell borrow across potential event dispatch.
            let mut uri = PWSTR::null();
            unsafe {
                self.native.Source(&mut uri).ok()?;
            }
            if take_pwstr(uri) != EDITOR_DOCUMENT_URL {
                return None;
            }
            let state = self.state.borrow();
            if !state.ready || state.policy.is_none() {
                return None;
            }
            Some(EditorSource {
                generation: state.generation.clone(),
                view_id: state.view_id.clone(),
                navigation_epoch: state.epoch,
                url: EDITOR_DOCUMENT_URL.into(),
                top_frame: true,
            })
        }
        /// Bounded JSON reply for a still-current pending request. No ExecuteScript or code interpolation.
        pub fn reply(&self, request_id: &str, reply: &serde_json::Value) -> Result<(), String> {
            let text = serde_json::to_string(reply).map_err(|error| error.to_string())?;
            if text.len() > EDITOR_FRAME_BYTES {
                return Err("editor reply exceeds budget".into());
            }
            let source = self.current_source().ok_or("editor source is not active")?;
            {
                let state = self.state.borrow();
                let policy = state.policy.as_ref().ok_or("editor revoked")?;
                if !policy.pending(request_id) {
                    return Err("editor reply has no current request".into());
                }
            }
            unsafe {
                self.native.PostWebMessageAsJson(&HSTRING::from(text))
                    .map_err(|error| error.to_string())?;
            }
            let mut state = self.state.borrow_mut();
            if !state.ready || state.epoch != source.navigation_epoch {
                return Err("editor was revoked during reply".into());
            }
            let policy = state.policy.as_mut().ok_or("editor revoked")?;
            if !policy.finish(request_id) { return Err("editor reply is no longer pending".into()); }
            Ok(())
        }
        pub fn revoke(&self) {
            revoke_before_disable(&self.state, || unsafe {
                if let Ok(settings) = self.native.Settings() {
                    let _ = settings.SetIsWebMessageEnabled(false);
                }
            });
        }
        fn post(&self, value: &serde_json::Value) -> Result<(), String> {
            if self.current_source().is_none() {
                return Err("editor source is not active".into());
            }
            let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
            if text.len() > EDITOR_FRAME_BYTES {
                return Err("editor event exceeds budget".into());
            }
            unsafe {
                self.native.PostWebMessageAsJson(&HSTRING::from(text))
                    .map_err(|error| error.to_string())?;
            }
            if self.current_source().is_none() {
                return Err("editor was revoked during event delivery".into());
            }
            Ok(())
        }
        /// Only typed host events exist; never evaluate or interpolate script.
        pub fn post_binding(&self, binding: &serde_json::Value) -> Result<(), String> {
            self.post(&serde_json::json!({"type":"editor.binding","binding":binding}))
        }
        pub fn post_flush(&self, flush_id: &str) -> Result<(), String> {
            if flush_id.is_empty()
                || flush_id.len() > 128
                || !flush_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err("invalid native flush identity".into());
            }
            self.post(&serde_json::json!({"type":"editor.flush","flushId":flush_id}))
        }
        pub fn post_assets(&self, mapping: &serde_json::Value) -> Result<(), String> {
            if mapping["type"] != "editor.assets" {
                return Err("invalid native asset event".into());
            }
            self.post(mapping)
        }
    }
    impl Drop for NativeEditorBridge {
        fn drop(&mut self) {
            // Revoke before removal. Drop cannot propagate COM failures.
            // Each removal is attempted even if a preceding removal failed.
            // A retained COM handler owns its captures and observes revoked state.
            self.revoke();
            unsafe {
                if let Ok(settings) = self.native.Settings() {
                    let _ = settings.SetIsWebMessageEnabled(false);
                }
                if let Some(token) = self.message_token {
                    let _ = self.native.remove_WebMessageReceived(token);
                }
                if let Some(token) = self.starting_token {
                    let _ = self.native.remove_NavigationStarting(token);
                }
                if let Some(token) = self.completed_token {
                    let _ = self.native.remove_NavigationCompleted(token);
                }
                if let Some(token) = self.failed_token {
                    let _ = self.native.remove_ProcessFailed(token);
                }
                if let Some(token) = self.source_token {
                    let _ = self.native.remove_SourceChanged(token);
                }
                if let Some(token) = self.asset_token {
                    let _ = self.native.remove_WebResourceRequested(token);
                }
                if let Some(filter) = &self.asset_filter {
                    let _ = self.native.RemoveWebResourceRequestedFilter(
                        &HSTRING::from(filter),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    );
                }
            }
        }
    }
}
#[cfg(target_os = "windows")]
pub use windows_runtime::{EditorEvent, NativeEditorBridge};
