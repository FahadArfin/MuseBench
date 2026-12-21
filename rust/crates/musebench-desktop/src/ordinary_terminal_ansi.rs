use std::borrow::Cow;

/// Remove SGR formatting while rejecting unsupported terminal controls.
/// CR-scoped erases remain for strict per-frame validation downstream.
/// Newlines are retained so redaction never joins lines.
pub(super) fn plain(text: &str) -> Option<Cow<'_, str>> {
    let bytes = text.as_bytes();
    let mut output: Option<String> = None;
    let mut copied = 0;
    let mut i = 0;
    let mut line_has_cr = false;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            let start = i;
            i += 1;
            if bytes.get(i) != Some(&b'[') {
                return None;
            }
            i += 1;
            let params = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b';' || bytes[i] == b':') {
                i += 1;
                if i - params > 128 {
                    return None;
                }
            }
            if bytes.get(i) == Some(&b'K') && line_has_cr
                && matches!(&bytes[params..i], b"" | b"0" | b"2") {
                // Preserve only these bytes for the stricter frame validator.
                // It checks position, every frame and the combined redaction.
                i += 1;
                continue;
            }
            if bytes.get(i) != Some(&b'm') {
                return None;
            }
            i += 1;
            let result = output.get_or_insert_with(|| String::with_capacity(text.len()));
            result.push_str(&text[copied..start]);
            copied = i;
        } else {
            let ch = text[i..].chars().next()?;
            if ch.is_control() && !matches!(ch, '\t' | '\r' | '\n') {
                return None;
            }
            if ch == '\n' { line_has_cr = false; }
            else if ch == '\r' { line_has_cr = true; }
            i += ch.len_utf8();
        }
    }
    match output {
        Some(mut result) => {
            result.push_str(&text[copied..]);
            Some(Cow::Owned(result))
        }
        None => Some(Cow::Borrowed(text)),
    }
}

#[cfg(test)]
mod tests {
    use super::plain;
    use std::borrow::Cow;

    #[test]
    fn preserves_plain_text_without_allocation() {
        assert!(matches!(plain("hello\t世界\r\n"), Some(Cow::Borrowed(_))));
    }

    #[test]
    fn strips_sgr_and_preserves_line_boundaries() {
        assert_eq!(plain("se\x1b[31mcret\x1b[0m\nnext"), Some(Cow::Borrowed("secret\nnext")));
        assert_eq!(plain("\x1b[38:2::255:0:4mred\x1b[m"), Some(Cow::Borrowed("red")));
    }

    #[test]
    fn preserves_only_cr_scoped_erase_for_frame_review() {
        assert_eq!(plain("Downloading 100%\r\x1b[2KDone\n"), Some(Cow::Borrowed("Downloading 100%\r\x1b[2KDone\n")));
        assert_eq!(plain("x\r\x1b[31mnew\x1b[K\n"), Some(Cow::Borrowed("x\rnew\x1b[K\n")));
        assert_eq!(plain("x\x1b[2K\n"), None);
        assert_eq!(plain("x\rnew\n\x1b[K"), None);
        assert_eq!(plain("x\r\x1b[1Knew\n"), None);
    }

    #[test]
    fn rejects_other_controls_and_incomplete_sequences() {
        for text in ["\x1b]0;title\x07", "\x1bPdata\x1b\\", "\x1b[2K", "\x1b[31", "\x1b", "\0", "\u{0085}"] {
            assert_eq!(plain(text), None, "{text:?}");
        }
        assert_eq!(plain(&format!("\x1b[{}m", "1".repeat(129))), None);
    }
}
