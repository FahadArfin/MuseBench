pub(crate) fn combine(original: &str, file: &str) -> Result<String, &'static str> {
    if file.trim().is_empty() {
        return Err("Choose a file with some text.");
    }
    if file
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err("Choose plain text without control characters.");
    }
    let separator = if original.is_empty() { "" } else { "\n" };
    if original.encode_utf16().take(501).count()
        + separator.len()
        + file.encode_utf16().take(501).count()
        > 500
    {
        return Err(
            "The combined answer, including any added line break, exceeds 500 UTF-16 units. Some symbols count twice. Shorten the answer or choose a smaller file.",
        );
    }
    Ok(format!("{original}{separator}{file}"))
}

#[cfg(test)]
mod tests {
    use super::combine;

    #[test]
    fn import_keeps_original_and_literal_contents() {
        assert_eq!(combine("", "  **raw**\n").unwrap(), "  **raw**\n");
        assert_eq!(combine("start", "@file $1").unwrap(), "start\n@file $1");
        assert!(combine("", " \r\n").is_err());
        assert!(combine("", "a\0b").is_err());
    }

    #[test]
    fn import_counts_utf16_and_separator_without_truncation() {
        assert!(combine(&"a".repeat(497), "🦀").is_ok());
        assert!(combine(&"a".repeat(498), "🦀").is_err());
        assert!(combine("", &"🦀".repeat(250)).is_ok());
        assert!(combine("", &"a".repeat(501)).is_err());
    }
}
