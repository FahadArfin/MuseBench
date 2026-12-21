//! Conservative projection of carriage-return progress output.
//!
//! This is deliberately not a terminal emulator: every visible result is an
//! intact frame from the input, and all frames must pass the caller's policy.

const MAX_LINE_BYTES: usize = 64 * 1024;
const MAX_FRAMES: usize = 1024;

// Erase is admitted only at a frame boundary: CR put the cursor at column 0,
// or the trailing erase clears the suffix after the displayed printable text.
fn frame_with_erase(frame: &str) -> (&str, bool) {
    for prefix in ["\x1b[2K", "\x1b[0K", "\x1b[K"] {
        if let Some(text) = frame.strip_prefix(prefix) { return (text, true); }
    }
    for suffix in ["\x1b[0K", "\x1b[K"] {
        if let Some(text) = frame.strip_suffix(suffix) { return (text, true); }
    }
    (frame, false)
}

fn printable_ascii_frame(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

pub(super) fn latest<'a>(line: &'a str, safe: impl Fn(&str) -> bool) -> Option<&'a str> {
    if line.len() > MAX_LINE_BYTES || !line.contains('\r') {
        return None;
    }

    let mut combined = String::with_capacity(line.len());
    let mut latest: Option<&str> = None;
    let mut count = 0;
    for (position, raw) in line.split('\r').enumerate() {
        let (frame, erased) = frame_with_erase(raw);
        // An erase is only understood after a CR, with an intact ASCII frame.
        if erased && (position == 0 || !printable_ascii_frame(frame)) { return None; }
        count += 1;
        if count > MAX_FRAMES || frame.chars().any(char::is_control) || !safe(frame) {
            return None;
        }
        combined.push_str(frame);
        if !frame.is_empty() {
            // CR moves the cursor without erasing the old suffix. Only assume
            // single-cell widths for printable ASCII. For non-ASCII, a byte-for-byte
            // repeat is the only replacement we can prove without terminal state.
            if let Some(previous) = latest {
                if frame != previous && (!frame.is_ascii() || !previous.is_ascii()
                    || (frame.len() < previous.len()
                        && !erased)) {
                    return None;
                }
            }
            latest = Some(frame);
        }
    }
    if !safe(&combined) {
        return None;
    }
    latest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn returns_an_intact_latest_nonempty_frame() {
        assert_eq!(latest("0%\r50%\r100%\r", |_| true), Some("100%"));
        assert_eq!(latest("\r\r", |_| true), None);
        assert_eq!(latest("ordinary", |_| true), None);
        assert_eq!(latest("é\r完成", |_| true), None);
        assert_eq!(latest("完成\r完成", |_| true), Some("完成"));
        assert_eq!(latest("100%\r1%", |_| true), None);
        assert_eq!(latest("step 01\rstep 2\rcomplete", |_| true), None);
    }

    #[test]
    fn rejects_unsafe_overwritten_and_combined_frames() {
        let safe = |s: &str| !s.contains("secret");
        assert_eq!(latest("secret\rok", safe), None);
        assert_eq!(latest("sec\rret", safe), None);
        assert_eq!(latest("ok\rsecret", safe), None);
    }

    #[test]
    fn rejects_controls_and_excessive_input() {
        assert_eq!(latest("Downloading 100%\r\x1b[2KDone", |_| true), Some("Done"));
        assert_eq!(latest("step 100\rstep 2\x1b[K", |_| true), Some("step 2"));
        assert_eq!(latest("secret\r\x1b[2Kdone", |s| !s.contains("secret")), None);
        assert_eq!(latest("sec\r\x1b[2Kret", |s| !s.contains("secret")), None);
        assert_eq!(latest("wide\r\x1b[2K完成", |_| true), None);
        assert_eq!(latest("ok\r\x1b[2Kdone", |_| true), Some("done"));
        assert_eq!(latest("100%\r\x1b[2K1%", |_| true), Some("1%"));
        assert_eq!(latest("100%\r1%\x1b[K", |_| true), Some("1%"));
        assert_eq!(latest("100%\r\x1b[0K1%", |_| true), Some("1%"));
        assert_eq!(latest("100%\r1%\x1b[0K", |_| true), Some("1%"));
        assert_eq!(latest("100%\r1%\x1b[2K", |_| true), None);
        assert_eq!(latest("100%\r\x1b[1K1%", |_| true), None);
        assert_eq!(latest("100%\r\x1b[2K1%\x1b[K", |_| true), None);
        assert_eq!(latest("100%\r\x1b[2K1%", |s| !s.contains("100")), None);
        assert_eq!(latest("12\r\x1b[2K34", |s| !s.contains("1234")), None);
        assert_eq!(latest("ok\rfoo\tbar", |_| true), None);
        assert_eq!(latest("ok\r\u{85}", |_| true), None);
        assert_eq!(latest(&format!("{}\rx", "a".repeat(MAX_LINE_BYTES)), |_| true), None);
        assert_eq!(latest(&"\r".repeat(MAX_FRAMES), |_| true), None);
    }
}