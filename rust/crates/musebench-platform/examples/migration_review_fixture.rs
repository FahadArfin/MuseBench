//! Read-only Windows dialog for a single disposable fixture review. It receives
//! only a bounded structured observation on inherited stdin; it has no profile,
//! file, migration, or key capability. Viewing cannot authorize a cutover.
#[cfg(windows)]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use serde::Deserialize;
    use std::{
        collections::BTreeSet,
        io::{self, Read},
    };
    use windows::{
        core::PCWSTR,
        Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK},
    };
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        report: Report,
        finance_readback: bool,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Report {
        status: String,
        promotable: bool,
        items: Vec<Item>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Item {
        store_id: String,
        decision: String,
        verified: bool,
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args != ["--synthetic-migration-review"] {
        return Err("invalid invocation".into());
    }
    let mut bytes = Vec::new();
    io::stdin().take(8193).read_to_end(&mut bytes)?;
    if bytes.len() > 8192 || bytes.last() != Some(&b'\n') {
        return Err("invalid review".into());
    }
    let input: Input = serde_json::from_slice(&bytes)?;
    if input.report.status != "blocked" || input.report.promotable || input.report.items.len() > 7 {
        return Err("invalid review".into());
    }
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    for item in input.report.items {
        if !seen.insert(item.store_id.clone()) {
            return Err("duplicate store".into());
        }
        let name = match item.store_id.as_str() {
            "finance" => "Finance",
            "browser-login" => "Browser sign-in",
            "code-billing" => "Code billing",
            "discovery-oauth" => "Discovery sign-in",
            "spaces-connections" => "Spaces connections",
            "sites-hosting" => "Sites hosting",
            "mobile-pairing" => "Mobile pairing",
            _ => return Err("unknown store".into()),
        };
        let state = match (
            item.decision.as_str(),
            item.verified,
            item.store_id.as_str(),
        ) {
            ("review-required", false, _) => "Review pending",
            ("review-unavailable", false, _) => "Review unavailable",
            ("reauth-required", true, id) if id != "finance" => "Sign in again required",
            ("reprotected", true, "finance") if input.finance_readback => {
                "Staged protection and readback verified"
            }
            ("reprotected", true, "finance") => "Staged protection verified; readback pending",
            _ => return Err("invalid decision".into()),
        };
        lines.push(format!("{name}: {state}"));
    }
    let mut text = String::from("Synthetic rehearsal results\n\n");
    if lines.is_empty() {
        text.push_str("No protected stores were present.");
    } else {
        text.push_str(&lines.join("\n"));
    }
    text.push_str("\n\nThe original fixture data was preserved during review. No account was signed in and no migration or cutover is available.");
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let title = wide("Disposable migration review");
    let body = wide(&text);
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
    Ok(())
}
#[cfg(not(windows))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    Err("Windows review required".into())
}
fn main() {
    if run().is_err() {
        eprintln!("Fixture review unavailable");
        std::process::exit(1);
    }
}
