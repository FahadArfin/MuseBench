//! A deterministic, local transcript projection. The same screening is
//! used when showing the review and writing its selected Markdown bytes.
use super::EXPORT_LIMIT;

// Omit complete suspect lines. Trying to retain part of a credential or
// path can disclose a second value. The screening remains heuristic.
pub fn sensitive_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let compact: String = lower
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '_' | '-'))
        .collect();
    ["password", "passwd", "secret", "authorization", "bearer", "token", "apikey",
     "cookie", "privatekey", "accesskey", "credential", "sessionid", "passphrase"]
        .iter().any(|key| compact.contains(*key))
        || ["@", "://", "www.", "\\", "/home/", "/users/", "/tmp/", "/var/", "~/",
            "sk-", "ghp_", "github_pat_", "xoxb-", "akia", "eyj"]
            .iter().any(|part| lower.contains(*part))
        || lower.split_whitespace().any(|s| s.starts_with('/') || s.contains(":/"))
        || line.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
            .any(|s| s.len() >= 32)
        || line.chars().any(|c| (c.is_control() && c != '\t')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

/// Append a masked transcript to an empty caller-owned buffer, retaining
/// exact line endings. The caller discards the output on failure. A zero
/// hidden count means the entire original transcript passed the screening.
pub fn filtered_markdown(markdown:&str, output:&mut String)->Option<usize> {
    if !output.is_empty() || markdown.len()>EXPORT_LIMIT {return None;}
    let mut hidden=0;
    let mut block=false;
    let mut continuation=false;
    let mut previous_hidden=false;
    for raw in markdown.split_inclusive('\n') {
        let line=raw.strip_suffix("\r\n").or_else(||raw.strip_suffix('\n')).unwrap_or(raw);
        let lower=line.to_ascii_lowercase();
        block |= lower.contains("-----begin ");
        let flagged=sensitive_line(line);
        let mask=block || continuation || flagged;
        if mask {
            hidden+=1;
            // One marker for each consecutive group, even a long key block.
            let label=if previous_hidden{""}else{"[redacted]"};
            let ending=&raw[line.len()..];
            if label.len().checked_add(ending.len())?>EXPORT_LIMIT.checked_sub(output.len())?{return None;}
            output.push_str(label);
            output.push_str(ending);
        } else {
            if raw.len()>EXPORT_LIMIT.checked_sub(output.len())?{return None;}
            output.push_str(raw);
        }
        previous_hidden=mask;
        continuation=(continuation && line.trim().is_empty())
            || (flagged && line.trim_end().ends_with([':', '=']));
        if lower.contains("-----end ") {block=false;}
    }
    Some(hidden)
}
