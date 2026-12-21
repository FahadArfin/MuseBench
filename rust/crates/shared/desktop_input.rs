//! Transport policy shared by the isolated Desktop Assist helper and the
//! authenticated relay. A valid payload still requires a fresh target and
//! the user's approval in the window owner.
pub(crate) const TEXT_LIMIT: usize = 4000;
pub(crate) const DELTA_LIMIT: i32 = 1200;
pub(crate) const KEYS: &[&str] = &[
    "Enter", "Escape", "Tab", "Space", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
    "Backspace", "Delete", "Home", "End", "PageUp", "PageDown", "A", "C", "V", "X", "Z",
    "Y", "S", "F", "O", "F5",
];
pub(crate) const MODIFIERS: &[&str] = &["Ctrl", "Shift"];

pub(crate) fn valid_key<T: AsRef<str>>(key: &str, modifiers: &[T]) -> bool {
    if !KEYS.contains(&key) || modifiers.len() > 2
        || modifiers.iter().any(|m| !MODIFIERS.contains(&m.as_ref()))
        || (modifiers.len() == 2 && modifiers[0].as_ref() == modifiers[1].as_ref())
    {
        return false;
    }
    let ctrl = modifiers.iter().any(|m| m.as_ref() == "Ctrl");
    let shift = modifiers.iter().any(|m| m.as_ref() == "Shift");
    // Shift+Delete can cut to the clipboard. Ctrl+Shift+Delete can open
    // destructive browser settings. Neither can be reviewed as a plain key.
    if shift && key == "Delete" { return false; }
    !ctrl || matches!(key, "A" | "Z" | "Y" | "S" | "F" | "O" | "Tab"
        | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Backspace" | "Delete"
        | "Home" | "End" | "PageUp" | "PageDown")
}

pub(crate) fn coordinate(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

// App-only requests can only name the registered image's canonical digest.
pub(crate) fn launch_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

pub(crate) fn reference(id: &str) -> bool {
    matches!(id.as_bytes(),
        [b'e', b'0'..=b'9']
        | [b'e', b'1'..=b'9', b'0'..=b'9']
        | [b'e', b'1', b'0'..=b'5', b'0'..=b'9'])
}

pub(crate) fn valid_text(text: &str) -> bool {
    if text.is_empty() || text.encode_utf16().count() > TEXT_LIMIT
        || text.chars().any(|c| c.is_control() || matches!(c, '\u{ad}' | '\u{061c}' | '\u{180e}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}'))
    {
        return false;
    }
    // Reject recognizable credentials before any text can reach a preview.
    // This is additional to the owner's protected-control and app checks.
    let lower = text.to_ascii_lowercase();
    if ["password", "passwd", "passphrase", "passcode", "credential", "authorization",
        "bearer ", "secret", "token", "api-key", "api_key", "apikey", "api.key", "api key",
        "private key", "private_key", "private-key", "access key", "access_key", "access-key",
        "one-time code", "verification code", "recovery code", "recovery phrase", "seed phrase",
        "otp=", "pin=", "pwd=", "cookie:", "-----begin", "ghp_", "gho_", "ghs_", "github_pat_",
        "xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-", "sk_live_", "sk_test_", "aiza", "akia",
        "musebench_desktop_", "musebench_chat_"]
        .iter().any(|marker| lower.contains(*marker))
    {
        return false;
    }
    if lower.split_whitespace().any(|word| word.split_once("://")
        .is_some_and(|(_, rest)| rest.split(['/', '?', '#']).next().is_some_and(|host| host.contains('@'))))
    {
        return false;
    }
    let digits = text.bytes().filter(u8::is_ascii_digit).count();
    if matches!(digits, 4..=8 | 12..=19)
        && text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-'))
    {
        return false;
    }
    !text.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '+' | '/'))
        .any(|word| {
            let folded = word.to_ascii_lowercase();
            folded.starts_with("sk-") || folded.starts_with("eyj") && word.len() >= 12
                || word.len() >= 24 && word.bytes().any(|b| b.is_ascii_alphabetic())
                    && (word.bytes().any(|b| b.is_ascii_digit())
                        || word.bytes().any(|b| b.is_ascii_uppercase()) && word.bytes().any(|b| b.is_ascii_lowercase()))
        })
}
