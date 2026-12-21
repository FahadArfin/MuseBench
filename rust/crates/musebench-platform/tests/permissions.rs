use musebench_platform::permissions::*;
use musebench_platform::services::BrowserActionContext;

fn context() -> BrowserActionContext {
    BrowserActionContext {
        generation: 4,
        view_id: "personal-1".into(),
        navigation_epoch: 7,
        origin: "https://muse.ai".into(),
        user_gesture: true,
    }
}

#[test]
fn exact_source_hosts_and_parsed_origins() {
    for host in [
        "muse.ai",
        "auth.muse.ai",
        "www.meta.ai",
        "meta.ai",
        "www.facebook.com",
        "www.instagram.com",
        "auth.meta.com",
        "auth.meta.ai",
    ] {
        let url = format!("https://{host}/login?state=secret");
        assert_eq!(
            PersonalPolicy::navigation(&url, RemoteRole::Personal, None),
            NavigationDecision::Allow(Origin::parse(&format!("https://{host}")).unwrap())
        );
    }
    // WHATWG URL removes the HTTPS default port; the Electron oracle admits it.
    assert_eq!(
        Origin::parse("https://MUSE.AI:443/path?secret=token")
            .unwrap()
            .as_str(),
        "https://muse.ai"
    );
}

#[test]
fn unsafe_and_deceptive_navigation_is_denied() {
    for url in [
        "file:///C:/Windows",
        "javascript:alert(1)",
        "http://muse.ai/",
        "https://muse.ai.evil.com/",
        "https://muse.ai@evil.com/",
        "https://user:password@muse.ai/",
        "https://muse.ai:9999/",
        "https://evil.example/",
        "https://sub.muse.ai/",
        "https://facebook.com/",
        "https://instagram.com/",
        "https://accounts.google.com/",
        "https://muse.ai./",
        "about:blank",
        "about:srcdoc",
        "https://[::1]/",
    ] {
        assert_eq!(
            PersonalPolicy::navigation(url, RemoteRole::Personal, None),
            NavigationDecision::Deny,
            "{url}"
        );
    }
    assert_eq!(
        PersonalPolicy::navigation(
            &format!("https://muse.ai/{}", "a".repeat(16384)),
            RemoteRole::Personal,
            None
        ),
        NavigationDecision::Deny
    );
}

#[test]
fn accounts_center_and_blank_require_validated_popup_ancestry() {
    let opener = Origin::parse("https://www.meta.ai/").unwrap();
    let account = "https://accountscenter.meta.com/subscriptions";
    assert_eq!(
        PersonalPolicy::navigation(account, RemoteRole::Personal, None),
        NavigationDecision::Deny
    );
    assert_eq!(
        PersonalPolicy::navigation(account, RemoteRole::AccountPopup, None),
        NavigationDecision::Deny
    );
    assert!(matches!(
        PersonalPolicy::navigation(account, RemoteRole::AccountPopup, Some(opener.clone())),
        NavigationDecision::Allow(_)
    ));
    assert_eq!(
        PersonalPolicy::navigation("about:blank", RemoteRole::AccountPopup, Some(opener)),
        NavigationDecision::InheritSandbox
    );
    assert_eq!(
        PersonalPolicy::navigation("about:blank", RemoteRole::AccountPopup, None),
        NavigationDecision::Deny
    );
    for url in [
        "https://evil.example",
        "file:///app",
        "about:blank",
        "https://user@muse.ai",
    ] {
        assert!(Origin::parse(url).is_none());
    }
    let account_opener = Origin::parse(account).unwrap();
    assert!(matches!(
        PersonalPolicy::navigation(
            "https://auth.meta.com",
            RemoteRole::AccountPopup,
            Some(account_opener.clone())
        ),
        NavigationDecision::Allow(_)
    ));
    for url in [
        "about:blank#unexpected",
        "https://accounts.google.com",
        "https://accountscenter.meta.com:8888",
    ] {
        assert_eq!(
            PersonalPolicy::navigation(url, RemoteRole::AccountPopup, Some(account_opener.clone())),
            NavigationDecision::Deny
        );
    }
}

#[test]
fn external_handoff_never_authorizes_an_embedded_view() {
    assert_eq!(
        PersonalPolicy::navigation("https://muse.ai/", RemoteRole::ExternalHandoff, None),
        NavigationDecision::External(Origin::parse("https://muse.ai").unwrap())
    );
    assert_eq!(
        PersonalPolicy::navigation("https://evil.example", RemoteRole::ExternalHandoff, None),
        NavigationDecision::Deny
    );
}

#[test]
fn source_permissions_are_denied_even_after_allow_and_are_one_shot() {
    for permission in [
        BrowserPermission::Microphone,
        BrowserPermission::Camera,
        BrowserPermission::Download,
        BrowserPermission::ClipboardRead,
        BrowserPermission::ClipboardWrite,
        BrowserPermission::Notifications,
        BrowserPermission::Other,
    ] {
        let mut registry = PermissionRegistry::default();
        let request = registry.begin(context(), permission).unwrap();
        assert_eq!(
            registry.resolve(request, &context(), PermissionChoice::Allow),
            PermissionOutcome::Denied
        );
        assert_eq!(
            registry.resolve(request, &context(), PermissionChoice::Allow),
            PermissionOutcome::Revoked
        );
    }
}

#[test]
fn pending_requests_are_revoked_before_navigation_close_and_lease_loss() {
    for permission in [
        BrowserPermission::Microphone,
        BrowserPermission::Download,
        BrowserPermission::ClipboardRead,
    ] {
        for event in 0..3 {
            let mut registry = PermissionRegistry::default();
            let request = registry.begin(context(), permission).unwrap();
            match event {
                0 => registry.navigation_started("personal-1"),
                1 => registry.view_closed("personal-1"),
                _ => registry.profile_lease_lost(4),
            }
            assert_eq!(
                registry.resolve(request, &context(), PermissionChoice::Allow),
                PermissionOutcome::Revoked
            );
        }
    }
}

#[test]
fn every_owner_field_is_bound_and_a_mismatch_consumes_the_request() {
    for field in 0..5 {
        let mut registry = PermissionRegistry::default();
        let request = registry
            .begin(context(), BrowserPermission::Microphone)
            .unwrap();
        let mut changed = context();
        match field {
            0 => changed.generation += 1,
            1 => changed.view_id = "other".into(),
            2 => changed.navigation_epoch += 1,
            3 => changed.origin = "https://www.meta.ai".into(),
            _ => changed.user_gesture = false,
        }
        assert_eq!(
            registry.resolve(request, &changed, PermissionChoice::Allow),
            PermissionOutcome::Revoked
        );
        assert_eq!(
            registry.resolve(request, &context(), PermissionChoice::Allow),
            PermissionOutcome::Revoked
        );
    }
}

#[test]
fn explicit_deny_consumes_the_request_without_remembering_any_grant() {
    let mut registry = PermissionRegistry::default();
    let request = registry
        .begin(context(), BrowserPermission::Microphone)
        .unwrap();
    assert_eq!(
        registry.resolve(request, &context(), PermissionChoice::Deny),
        PermissionOutcome::Denied
    );
    assert_eq!(
        registry.resolve(request, &context(), PermissionChoice::Allow),
        PermissionOutcome::Revoked
    );
}

#[test]
fn revocation_does_not_cancel_an_unrelated_owner() {
    let mut registry = PermissionRegistry::default();
    let request = registry
        .begin(context(), BrowserPermission::Download)
        .unwrap();
    registry.navigation_started("other");
    registry.view_closed("other");
    registry.profile_lease_lost(99);
    assert_eq!(
        registry.resolve(request, &context(), PermissionChoice::Deny),
        PermissionOutcome::Denied
    );
}

#[test]
fn pending_storage_and_untrusted_contexts_are_bounded() {
    let mut registry = PermissionRegistry::default();
    for _ in 0..MAX_PENDING_PERMISSIONS {
        registry.begin(context(), BrowserPermission::Other).unwrap();
    }
    assert_eq!(
        registry.begin(context(), BrowserPermission::Other),
        Err(PermissionError::Capacity)
    );
    registry.navigation_started("personal-1");
    assert!(registry.begin(context(), BrowserPermission::Other).is_ok());
    for origin in [
        "https://evil.example",
        "https://muse.ai/private?token=secret",
        "https://user@muse.ai",
        "about:blank",
    ] {
        let mut bad = context();
        bad.origin = origin.into();
        assert_eq!(
            registry.begin(bad, BrowserPermission::Other),
            Err(PermissionError::InvalidContext)
        );
    }
    let mut bad = context();
    bad.view_id = "x".repeat(129);
    assert_eq!(
        registry.begin(bad, BrowserPermission::Other),
        Err(PermissionError::InvalidContext)
    );
}

#[test]
fn remote_context_rejects_privileged_capabilities() {
    let mut wire = serde_json::to_value(context()).unwrap();
    for key in ["platform", "work", "editor", "fileGrant", "nativeAction"] {
        wire[key] = serde_json::json!({"authority":"pretend"});
        assert!(serde_json::from_value::<BrowserActionContext>(wire.clone()).is_err());
        wire.as_object_mut().unwrap().remove(key);
    }
}
