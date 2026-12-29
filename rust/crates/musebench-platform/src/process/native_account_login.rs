use super::*;

// Constructible only by this module's explicit Settings login flow. Never
// imply device authorization from saved chat discovery or account status.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct SettingsLogin(());

#[derive(Clone, Default, PartialEq, Eq)]
pub struct NativeAccountLoginProgress {
    pub login_url: Option<String>,
    pub user_code: Option<String>,
}
impl std::fmt::Debug for NativeAccountLoginProgress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeAccountLoginProgress")
            .field("has_link", &self.login_url.is_some())
            .field("has_code", &self.user_code.is_some())
            .finish()
    }
}

fn projection(bytes: &[u8], complete: bool) -> NativeAccountLoginProgress {
    let text = Zeroizing::new(String::from_utf8_lossy(bytes).into_owned());
    let mut clean = Zeroizing::new(String::new());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            clean.push(c);
        }
    }
    let mut out = NativeAccountLoginProgress::default();
    for (offset, _) in clean.match_indices("https://") {
        let candidate = clean[offset..]
            .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
            .next()
            .unwrap_or("");
        if !complete && offset + candidate.len() == clean.len() {
            continue;
        }
        if candidate.len() > 2048 || candidate.contains(['\\', '\u{fffd}']) {
            continue;
        }
        if let Ok(url) = url::Url::parse(candidate) {
            if url.scheme() == "https"
                && matches!(url.host_str(), Some("auth.meta.com" | "auth.meta.ai"))
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
            {
                out.login_url = Some(url.into());
            }
        }
    }
    let lower = Zeroizing::new(clean.to_ascii_lowercase());
    for prefix in ["user code", "enter the code", "enter code", "code:"] {
        for (at, _) in lower.match_indices(prefix) {
            let rest = clean[at + prefix.len()..].trim_start();
            if let Some(code) = rest.get(..9) {
                if code.as_bytes().iter().enumerate().all(|(i, c)| {
                    if i == 4 {
                        *c == b'-'
                    } else {
                        c.is_ascii_alphanumeric()
                    }
                }) && (rest.len() > 9 || complete)
                    && rest
                        .as_bytes()
                        .get(9)
                        .is_none_or(|c| !c.is_ascii_alphanumeric())
                {
                    out.user_code = Some(code.to_owned());
                }
            }
        }
    }
    out
}

fn exchange(
    io: &mut CatalogIo<'_>,
    mut progress: impl FnMut(NativeAccountLoginProgress),
) -> Result<(), ProcessError> {
    let mut tail = Zeroizing::new(Vec::new());
    let mut previous = NativeAccountLoginProgress::default();
    let mut received = 0usize;
    loop {
        let (eof, _) = io.pipes.poll()?;
        if !io.pipes.out.is_empty() {
            received = received
                .checked_add(io.pipes.out.len())
                .ok_or(ProcessError::Rejected)?;
            if received > 65536 {
                return Err(ProcessError::Rejected);
            }
            tail.extend_from_slice(&io.pipes.out);
            zeroize::Zeroize::zeroize(&mut *io.pipes.out);
            if tail.len() > 48000 {
                let excess = tail.len() - 48000;
                tail.copy_within(excess.., 0);
                zeroize::Zeroize::zeroize(&mut tail[48000..]);
                tail.truncate(48000);
            }
        }
        if !tail.is_empty() {
            let mut next = projection(&tail, eof);
            if next.login_url.is_none() {
                next.login_url = previous.login_url.clone();
            }
            if next.user_code.is_none() {
                next.user_code = previous.user_code.clone();
            }
            if next != previous {
                io.pipes.current()?;
                progress(next.clone());
                previous = next;
            }
        }
        if eof {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub(in crate::process) fn login(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    deadline: Instant,
    current: impl Fn() -> bool,
    progress: impl FnMut(NativeAccountLoginProgress),
) -> Result<(), ProcessError> {
    let app = image
        .checked_settings_account_path(selection)
        .map_err(|_| ProcessError::Rejected)?;
    let probe = if image.saved_chat_only() {
        Probe::SettingsLogin(SettingsLogin(()))
    } else {
        Probe::Login
    };
    // Initial admission expires, but this already-authorized bounded operation
    // retains the exact image and selection through its final account proof.
    let valid = || image.owns_selection(selection) && current();
    let deadline = deadline.min(Instant::now() + Duration::from_secs(180));
    run_probe(
        image,
        app,
        profile,
        profile.home(),
        deadline,
        valid,
        probe,
        |io| exchange(io, progress),
    )?;
    image
        .check_committed_identity()
        .map_err(|_| ProcessError::Rejected)?;
    sessionless_account::verify_account(image, app, profile, deadline, &valid)?;
    if !valid() {
        return Err(ProcessError::Rejected);
    }
    Ok(())
}

#[cfg(test)]
#[path = "native_account_login_test.rs"]
mod tests;
