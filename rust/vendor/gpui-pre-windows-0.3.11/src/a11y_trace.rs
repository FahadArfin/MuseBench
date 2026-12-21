//! Explicit fixture diagnostic only. No labels, values, paths, handles or tree dumps.
use std::{
    fmt,
    io::Write,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    time::Instant,
};

const LIMIT: u32 = 256;
static ENABLED: OnceLock<bool> = OnceLock::new();
static SEQUENCE: AtomicU32 = AtomicU32::new(0);
static ROOT_QUERIES: AtomicU32 = AtomicU32::new(0);
static ORIGIN: OnceLock<Instant> = OnceLock::new();

fn requested(value: Option<&str>, private_entry: bool) -> bool {
    value == Some("1") && private_entry
}

pub(crate) fn enabled() -> bool {
    *ENABLED.get_or_init(|| {
        requested(
            std::env::var("MUSEBENCH_FIXTURE_A11Y_TRACE")
                .ok()
                .as_deref(),
            std::env::args_os()
                .any(|arg| arg == "--ordinary-code" || arg == "--continuation-fixture"),
        )
    })
}

// An automation client can query the root repeatedly just to enumerate a
// window. Keep room in the trace for the subsequent focus action and frames.
pub(crate) fn record_root_query() -> bool {
    enabled() && ROOT_QUERIES.fetch_update(Ordering::Relaxed, Ordering::Relaxed,
        |seen| (seen < 12).then_some(seen + 1)).is_ok()
}

pub(crate) fn emit(message: fmt::Arguments<'_>) {
    if !enabled() {
        return;
    }
    let Ok(index) = SEQUENCE.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
        (n < LIMIT).then_some(n + 1)
    }) else {
        return;
    };
    // stderr is the existing owned runner channel, never a caller-chosen file.
    // Diagnostics can perturb timing and are not performance evidence.
    let elapsed = ORIGIN.get_or_init(Instant::now).elapsed().as_micros();
    let _ = writeln!(
        std::io::stderr().lock(),
        "MB_FIXTURE_A11Y_V1 seq={} elapsed_us={} {}",
        index + 1,
        elapsed,
        message
    );
}

#[derive(Default)]
pub(crate) struct TreeTrace {
    last: Option<(
        accesskit::NodeId,
        Option<accesskit::Role>,
        Option<accesskit::NodeId>,
        bool,
        bool,
    )>,
    repeated: u8,
}
impl TreeTrace {
    pub(crate) fn observe(
        &mut self,
        focus: accesskit::NodeId,
        role: Option<accesskit::Role>,
        root: Option<accesskit::NodeId>,
        host: bool,
        consumed: bool,
        node_count: usize,
    ) {
        let signature = (focus, role, root, host, consumed);
        if self.last == Some(signature) {
            if self.repeated >= 2 {
                return;
            }
            self.repeated += 1;
        } else {
            self.last = Some(signature);
            self.repeated = 1;
        }
        emit(format_args!(
            "tree focus={} focus_role={:?} root={:?} host_focused={} adapter_consumed={} nodes={} repeated={}",
            focus.0,
            role,
            root.map(|id| id.0),
            host,
            consumed,
            node_count,
            self.repeated
        ));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stable_tree_signature_is_bounded_and_focus_transition_is_retained() {
        let mut trace = super::TreeTrace::default();
        for _ in 0..10 {
            trace.observe(
                accesskit::NodeId(1),
                Some(accesskit::Role::Window),
                Some(accesskit::NodeId(1)),
                true,
                true,
                5,
            );
        }
        assert_eq!(trace.repeated, 2);
        trace.observe(
            accesskit::NodeId(2),
            None,
            Some(accesskit::NodeId(1)),
            true,
            true,
            5,
        );
        assert_eq!(trace.repeated, 1);
        assert_eq!(trace.last.unwrap().0, accesskit::NodeId(2));
    }

    #[test]
    fn explicit_diagnostic_and_private_entry_are_both_required() {
        assert!(super::requested(Some("1"), true));
        for value in [None, Some("0"), Some("true"), Some("1 ")] {
            assert!(!super::requested(value, true));
        }
        assert!(!super::requested(Some("1"), false));
    }
}
