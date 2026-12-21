//! Format one completed check. Separate picker grants must never accumulate
//! into a single readiness claim, even if the CLI versions are identical.
pub(super) enum Evidence<'a> {
    Startup,
    Host,
    Inventory,
    Catalog { source: &'a str, count: usize },
    Incomplete { operation: &'a str },
}

pub(super) fn summary(version: &str, result: Evidence<'_>) -> String {
    let (protocol, catalog, next) = match result {
        Evidence::Startup => (
            "not checked", "not checked".to_owned(),
            "To check the protocol and model list, choose Read models without opening a chat.",
        ),
        Evidence::Host => (
            "verified", "not checked".to_owned(),
            "Review the host capabilities above. Check sign-in and billing separately before starting a chat.",
        ),
        Evidence::Inventory => (
            "verified", "not checked".to_owned(),
            "Server entries describe configuration only. Check the connected session to refresh server sign-in status.",
        ),
        Evidence::Catalog { count: 0, .. } => (
            "verified", "no usable choices".to_owned(),
            "Use Check sign-in and billing, then read models again. An empty list alone cannot diagnose a sign-in failure.",
        ),
        Evidence::Catalog { source, count } => {
            let (label, guidance) = match source {
                "Bundled" => ("Bundled", "This list ships with Muse. Use Check sign-in and billing to check your account separately."),
                "Configured" => ("Configured", "These choices come from configuration. Check the configured model ID and billing method if a model is unavailable."),
                "Provider" => ("Provider", "Compare the model ID and reasoning choices with this chat’s saved settings. Check sign-in and billing separately."),
                _ => ("Muse", "Use Check sign-in and billing for a separate account snapshot."),
            };
            ("verified", format!("{label} · {count} listed. Model access unverified"), guidance)
        }
        Evidence::Incomplete { operation } => {
            // The caller appends any specific process recovery instructions.
            // A generic rejection cannot diagnose a bad version or network.
            let step = match operation {
                "Model discovery" | "Interactive host inspection" | "Saved session inspection"
                | "Restricted startup" | "Sign-in and billing check" => operation,
                _ => "The requested check",
            };
            return format!(
                "Muse CLI {version} verified at selection. {step} did not complete.\nProtocol and catalog unconfirmed. Sign-in unverified. Billing source unchecked.\nReview any recovery notice and inspect the current state before trying again."
            );
        }
    };
    format!(
        "Muse CLI {version} verified at selection · MSP protocol {protocol}\nCatalog · {catalog}\nSign-in unverified. Billing source unchecked.\n{next}"
    )
}

/// Report only values observed in this host check. Missing sandbox metadata is
/// indistinguishable from a non-available value in the retained receipt.
pub(super) fn host_capabilities(session_mcp: bool, sandbox: bool, ask_me: bool) -> String {
    format!("Session MCP · {}\nSandbox · {}\nAsk me permission profile · {}\nThese are host reports, not proof of session access or sandbox enforcement.",
        if session_mcp { "granted for this check" } else { "not granted for this check" },
        if sandbox { "reported available" } else { "not reported available" },
        if ask_me { "listed" } else { "not listed" })
}

#[derive(Clone, Copy)]
pub(super) enum Billing {
    Cli,
    Account,
    Api,
}

#[derive(Clone, Copy)]
pub(super) enum Auth {
    Account,
    Key,
    EnvironmentKey,
    SignedOut,
    Unknown,
    Unavailable,
}

pub(super) fn account_summary(version: &str, billing: Billing, auth: Auth) -> String {
    let source = match billing {
        Billing::Cli => "Muse CLI sign-in",
        Billing::Account => "Muse Code account",
        Billing::Api => "API billing",
    };
    let (protocol, authentication, next) = match (billing, auth) {
        (Billing::Api, _) => (
            "not checked",
            "CLI sign-in skipped. API key validity unverified",
            "Confirm API billing in Settings → Billing. Read models without opening a chat to check the protocol separately.",
        ),
        (_, Auth::Unavailable) => (
            "unconfirmed",
            "Sign-in check unavailable",
            "Review Settings → Billing and repeat the check with the same CLI. This result does not establish a sign-out.",
        ),
        (_, Auth::Account) => (
            "verified",
            "CLI reported an account login",
            "Choose Read models without opening a chat to see which choices Muse reports.",
        ),
        (_, Auth::Key) => (
            "verified",
            "CLI reported API key authentication. Account sign-in unverified",
            "Review the intended payer in Settings → Billing before sending. The key report alone cannot identify which account will pay.",
        ),
        (_, Auth::EnvironmentKey) => (
            "verified",
            "CLI reported an environment API key. Account sign-in unverified",
            "The CLI reported an environment key. Check its launch environment and confirm the intended payer in Settings → Billing before sending.",
        ),
        (_, Auth::SignedOut) => (
            "verified",
            "CLI reported signed out",
            "Open Settings → Billing, choose the same CLI and select Sign in to Muse Code. Then repeat this check.",
        ),
        (_, Auth::Unknown) => (
            "verified",
            "CLI sign-in state unknown",
            "The CLI responded without a recognized sign-in state. Check the account in Settings → Billing.",
        ),
    };
    format!(
        "Muse CLI {version} verified at selection · MSP protocol {protocol}\nAuthentication · {authentication}\nConfigured billing · {source}\nCatalog unchecked. No model access or charge verified.\n{next}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn cli_diagnostics_catalog_guidance_uses_only_known_source_labels() {
        for (source, clue) in [
            ("Bundled", "ships with Muse"),
            ("Configured", "configured model ID"),
            ("Provider", "reasoning choices"),
            ("private-value", "separate account snapshot"),
        ] {
            let report = summary("1.5.1", Evidence::Catalog { source, count: 2 });
            assert!(report.contains(clue));
            assert!(!report.contains("private-value"));
        }
        let report = summary("1.5.1", Evidence::Incomplete { operation: "private-value" });
        assert!(!report.contains("private-value"));
    }

    #[::core::prelude::v1::test]
    fn cli_diagnostics_suggests_sign_in_only_after_positive_sign_out_evidence() {
        for state in [Auth::Account, Auth::Unknown, Auth::Unavailable, Auth::Key, Auth::EnvironmentKey] {
            let report = account_summary("1.5.1", Billing::Account, state);
            assert!(!report.contains("select Sign in to Muse Code"));
        }
        assert!(account_summary("1.5.1", Billing::Account, Auth::SignedOut)
            .contains("select Sign in to Muse Code"));
        assert!(account_summary("1.5.1", Billing::Cli, Auth::EnvironmentKey)
            .contains("launch environment"));
    }

    #[::core::prelude::v1::test]
    fn cli_diagnostics_api_configuration_never_attests_login_or_protocol() {
        let report = account_summary("1.5.1", Billing::Api, Auth::Account);
        assert!(report.contains("API billing"));
        assert!(report.contains("API key validity unverified"));
        assert!(report.contains("MSP protocol not checked"));
        assert!(!report.contains("reported an account login"));
    }

    #[::core::prelude::v1::test]
    fn cli_diagnostics_keeps_configured_payer_separate_from_observed_auth() {
        for (state, text) in [
            (Auth::Account, "reported an account login"),
            (Auth::Key, "reported API key"),
            (Auth::EnvironmentKey, "environment API key"),
            (Auth::SignedOut, "reported signed out"),
            (Auth::Unknown, "state unknown"),
        ] {
            let report = account_summary("1.5.1", Billing::Cli, state);
            assert!(report.contains(text));
            assert!(report.contains("Configured billing · Muse CLI sign-in"));
            assert!(report.contains("Catalog unchecked"));
        }
        let failed = account_summary("1.5.1", Billing::Account, Auth::Unavailable);
        assert!(failed.contains("MSP protocol unconfirmed"));
        assert!(failed.contains("Configured billing · Muse Code account"));
        assert!(!failed.contains("signed out"));
    }

    #[::core::prelude::v1::test]
    fn host_capabilities_distinguish_grants_from_unreported_support() {
        let absent=host_capabilities(false,false,false);
        assert!(absent.contains("not granted for this check"));
        assert!(absent.contains("not reported available"));
        assert!(absent.contains("not listed"));
        assert!(!absent.contains("unsupported"));
        let present=host_capabilities(true,true,true);
        assert!(present.contains("granted for this check"));
        assert!(present.contains("reported available"));
        assert!(present.contains("not proof of session access or sandbox enforcement"));
    }

    #[::core::prelude::v1::test]
    fn cli_diagnostics_separate_startup_from_protocol_and_login() {
        let startup = summary("1.5.1", Evidence::Startup);
        assert!(startup.contains("MSP protocol not checked"));
        for result in [Evidence::Host, Evidence::Inventory] {
            let message = summary("1.4.14", result);
            assert!(message.contains("MSP protocol verified"));
            assert!(message.contains("Catalog · not checked"));
            assert!(message.contains("Sign-in unverified"));
        }
    }

    #[::core::prelude::v1::test]
    fn cli_diagnostics_catalog_never_proves_access() {
        let catalog = |count| {
            summary(
                "1.5.1",
                Evidence::Catalog {
                    source: "Bundled",
                    count,
                },
            )
        };
        let listed = catalog(4);
        assert!(listed.contains("Bundled · 4 listed"));
        assert!(listed.contains("Model access unverified"));
        assert!(listed.contains("Sign-in unverified"));
        assert!(catalog(0).contains("no usable choices"));
    }

    #[::core::prelude::v1::test]
    fn cli_diagnostics_incomplete_check_retains_only_picker_evidence() {
        let message = summary(
            "1.5.1",
            Evidence::Incomplete {
                operation: "Model discovery",
            },
        );
        assert!(message.contains("verified at selection"));
        assert!(message.contains("Model discovery did not complete"));
        assert!(message.contains("Protocol and catalog unconfirmed"));
        assert!(message.contains("Sign-in unverified"));
        assert!(message.contains("inspect the current state before trying again"));
    }
}
