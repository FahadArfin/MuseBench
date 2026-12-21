//! Pure local issue formatting. Only the explicit fields and allowlisted runtime facts enter here.
pub(super) const LIMIT: usize = 4_000;
pub(super) const SECTIONS: [&str; 3] = [
    "Observed behavior",
    "Expected behavior",
    "Steps to reproduce",
];

pub(super) fn valid(fields: &[String; 3]) -> bool {
    fields.iter().all(|s| !s.contains('\0'))
        && fields
            .iter()
            .flat_map(|s| s.encode_utf16())
            .take(LIMIT + 1)
            .count()
            <= LIMIT
}

pub(super) fn cli_version(raw: Option<&str>) -> &str {
    raw.filter(|s| {
        s.len() <= 32
            && s.split('.').count() == 3
            && s.split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
    .unwrap_or("unknown")
}

#[derive(PartialEq, Eq, Debug)]
pub(super) struct Preview {
    pub(super) text: String,
    pub(super) hidden: usize,
}

// Omit whole suspect lines. Trying to retain the tail of a path or credential
// can disclose a second value, especially in pasted multi-line diagnostics.
pub(super) fn sensitive(line: &str) -> bool {
    musebench_core::chat_transcript::share::sensitive_line(line)
}

pub(super) fn preview(fields: &[String; 3], details: &str) -> Option<Preview> {
    if !valid(fields) || fields[0].trim().is_empty() {
        return None;
    }
    let mut text = String::from("# MuseBench issue");
    let mut hidden = 0;
    for (heading, field) in SECTIONS.iter().zip(fields) {
        if field.trim().is_empty() {
            continue;
        }
        text.push_str(&format!("\n\n## {heading}\n"));
        let mut block = false;
        let mut continuation = false;
        for line in field.lines() {
            let lower = line.to_ascii_lowercase();
            block |= lower.contains("-----begin ");
            text.push_str("\n    "); // literal Markdown, including user-provided links and headings
            let flagged = sensitive(line);
            if block || continuation || flagged {
                hidden += 1;
                text.push_str("[redacted]");
            } else {
                text.push_str(line);
            }
            continuation = flagged && line.trim_end().ends_with([':', '=']);
            if lower.contains("-----end ") {
                block = false;
            }
        }
    }
    text.push_str("\n\n## Environment\n\n");
    for line in details.lines() {
        text.push_str("- ");
        text.push_str(line);
        text.push('\n');
    }
    Some(Preview { text, hidden })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn issue_preview_omits_sensitive_lines_and_preserves_surrounding_text() {
        let fields = [
            "Window froze\nC:\\Users\\Example\\project\n/tmp/private\nperson@example.test\nhttps://example.test/abc\nAPI_KEY = example\nAuthorization:\nexample".to_owned(),
            "Should reopen".to_owned(),
            "-----BEGIN PRIVATE KEY-----\nexample\n-----END PRIVATE KEY-----\nClick Retry".to_owned(),
        ];
        let draft = preview(&fields, "Desktop: 1.2.3\nMuse CLI: unknown").unwrap();
        assert_eq!(draft.hidden, 10);
        assert!(!draft.text.to_ascii_lowercase().contains("example"));
        for keep in [
            "Window froze",
            "Should reopen",
            "Click Retry",
            "Desktop: 1.2.3",
            "Muse CLI: unknown",
        ] {
            assert!(draft.text.contains(keep));
        }
    }

    #[::core::prelude::v1::test]
    fn issue_preview_bounds_all_fields_and_rejects_unknown_version_shapes() {
        let mut fields = ["😀".repeat(1999), "ab".to_owned(), String::new()];
        assert!(preview(&fields, "").is_some());
        fields[2].push('c');
        assert!(preview(&fields, "").is_none());
        fields[0] = "\0".into();
        assert!(preview(&fields, "").is_none());
        fields[0] = " ".into();
        assert!(preview(&fields, "").is_none());
        assert_eq!(cli_version(Some("1.4.23")), "1.4.23");
        assert_eq!(cli_version(Some("1.4.23\nother")), "unknown");
        assert_eq!(cli_version(None), "unknown");
    }
}
