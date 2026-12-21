//! Read-only presentation of current source facts and this window's admitted routes.
//! These labels never authorize a connection, process, permission or model request.

#[derive(Clone, Copy, Default)]
pub(super) struct AccessStatus<'a> {
    pub status: Option<&'a str>,
    pub permission_verified: Option<bool>,
    pub live_verified: bool,
    pub cleanup: Option<&'a str>,
    pub requested_full_access: Option<bool>,
    pub effective_full_access: Option<bool>,
    pub requested_shell: Option<bool>,
    pub effective_shell: Option<bool>,
}

pub(super) fn access_rows(value: AccessStatus<'_>) -> Vec<String> {
    let verified = value.permission_verified == Some(true)
        && value.live_verified
        && (value.cleanup == Some("confirmed")
            || value.cleanup == Some("pending")
                && matches!(value.status, Some("running" | "submitting")))
        && matches!(value.status, Some("idle" | "running" | "submitting"));
    let access = |value| match value {
        Some(true) => "full access",
        Some(false) => "restricted",
        None => "not reported",
    };
    let shell = |value| match value {
        Some(true) => "enabled",
        Some(false) => "disabled",
        None => "not reported",
    };
    vec![
        format!(
            "Requested file access: {}",
            access(value.requested_full_access)
        ),
        format!(
            "Effective file access: {}",
            if verified {
                access(value.effective_full_access)
            } else {
                "not verified"
            }
        ),
        format!("Requested shell: {}", shell(value.requested_shell)),
        format!(
            "Effective shell: {}",
            if verified {
                shell(value.effective_shell)
            } else {
                "not verified"
            }
        ),
    ]
}

pub(super) fn capability_row(label: &str, value: Option<bool>) -> String {
    format!(
        "{label}: {}",
        match value {
            Some(true) => "supported by source",
            Some(false) => "not supported by source",
            None => "not reported",
        }
    )
}

#[derive(Clone, Copy, Default)]
pub(super) struct WindowActions {
    pub connect: bool,
    pub disconnect: bool,
    pub access: bool,
    pub models: bool,
    pub send: bool,
}

pub(super) fn action_rows(actions: WindowActions) -> Vec<String> {
    let availability = |enabled| {
        if enabled {
            "available after current-chat checks"
        } else {
            "unavailable in this window"
        }
    };
    vec![
        format!("Connect: {}", availability(actions.connect)),
        format!("Disconnect: {}", availability(actions.disconnect)),
        format!("Change execution access: {}", availability(actions.access)),
        format!("Model catalog: {}", availability(actions.models)),
        format!("Send a Muse turn: {}", availability(actions.send)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requested_or_historical_full_access_never_becomes_effective_offline() {
        let facts = AccessStatus {
            requested_full_access: Some(true),
            effective_full_access: Some(true),
            requested_shell: Some(true),
            effective_shell: Some(true),
            permission_verified: Some(true),
            live_verified: true,
            cleanup: Some("confirmed"),
            status: Some("unavailable"),
        };
        let rows = access_rows(facts);
        assert!(rows.contains(&"Requested file access: full access".into()));
        assert!(rows.contains(&"Effective file access: not verified".into()));
        assert!(rows.contains(&"Effective shell: not verified".into()));
    }

    #[test]
    fn effective_access_requires_current_live_permission_and_owned_lifecycle() {
        let facts = AccessStatus {
            status: Some("idle"),
            permission_verified: Some(true),
            live_verified: true,
            cleanup: Some("confirmed"),
            effective_full_access: Some(false),
            effective_shell: Some(false),
            ..AccessStatus::default()
        };
        assert!(access_rows(facts).contains(&"Effective file access: restricted".into()));
        for changed in [
            AccessStatus {
                permission_verified: None,
                ..facts
            },
            AccessStatus {
                live_verified: false,
                ..facts
            },
            AccessStatus {
                cleanup: Some("unconfirmed"),
                ..facts
            },
            AccessStatus {
                status: Some("connecting"),
                ..facts
            },
        ] {
            assert!(access_rows(changed).contains(&"Effective file access: not verified".into()));
        }
        assert!(access_rows(AccessStatus {
            effective_full_access: None,
            ..facts
        })
        .contains(&"Effective file access: not reported".into()));
        assert!(access_rows(AccessStatus {
            status: Some("running"),
            cleanup: Some("pending"),
            ..facts
        })
        .contains(&"Effective file access: restricted".into()));
    }

    #[test]
    fn unreported_backend_support_is_distinct_from_supported_or_unsupported() {
        assert_eq!(
            capability_row("Image input", None),
            "Image input: not reported"
        );
        assert_eq!(
            capability_row("Image input", Some(false)),
            "Image input: not supported by source"
        );
        assert_eq!(
            capability_row("Image input", Some(true)),
            "Image input: supported by source"
        );
    }

    #[test]
    fn window_actions_do_not_inherit_backend_support_or_saved_access() {
        assert!(action_rows(WindowActions::default())
            .iter()
            .all(|row| row.ends_with("unavailable in this window")));
        let rows = action_rows(WindowActions {
            connect: true,
            ..WindowActions::default()
        });
        assert_eq!(rows[0], "Connect: available after current-chat checks");
        assert_eq!(rows[4], "Send a Muse turn: unavailable in this window");
    }
}
