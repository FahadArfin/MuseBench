//! Cumulative time on the native root's monotonic clock for a diagnostic startup pair.
use std::sync::OnceLock;
use std::time::Instant;

static ORIGIN: OnceLock<Instant> = OnceLock::new();

pub(super) fn begin(args: &[String]) {
    if args.iter().any(|arg| arg == "--continuation-fixture")
        && args.iter().any(|arg| arg == "--continuation-plan")
        && (std::env::var("MUSEBENCH_RUST_FIXTURE_STARTUP_TIMINGS").as_deref() == Ok("1")
            || std::env::var("MUSEBENCH_RUST_FIXTURE_FOCUS_DIAGNOSTIC").as_deref() == Ok("1"))
        && std::env::var("MUSEBENCH_RUST_FIXTURE_ALLOW").as_deref() == Ok("synthetic-only")
    {
        let _ = ORIGIN.set(Instant::now());
    }
}

pub(super) fn mark(stage: &'static str) {
    if let Some(origin) = ORIGIN.get() {
        eprintln!("MB_FIXTURE_STARTUP_V1 stage={stage} elapsed_us={}", origin.elapsed().as_micros());
    }
}
