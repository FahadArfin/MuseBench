//! Exercise the exact vendored cleanup core and its permanent tests without
//! adopting unrelated upstream dev-dependencies into the desktop workspace.
//! Native Close/Destroy functions remain injected; this is not COM runtime proof.
#[allow(dead_code)]
#[rustfmt::skip] // Preserve the vendored crate's own two-space formatting.
#[path = "../../../vendor/lb-wry-0.53.3/src/webview2/initialization.rs"]
mod initialization;
