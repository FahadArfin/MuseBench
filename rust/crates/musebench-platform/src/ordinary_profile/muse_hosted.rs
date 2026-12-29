use super::super::{voice_budget::VoiceBudgetStatus, work_transcription_http as http};
use super::*;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request, header};
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const SERVICE: &str = "Voice sign-in is unavailable. Try again.";
const EXPIRED: &str = "Voice session expired. Sign in again.";
const MAX_LIFETIME: u64 = 30 * 24 * 3600;
static SESSION_WRITE: Mutex<()> = Mutex::new(());

fn service_host(origin: &str) -> Option<&str> {
    let host = origin.strip_prefix("https://")?;
    let host = host.strip_suffix('/').unwrap_or(host);
    if host.len() > 253
        || !host.contains('.')
        || host == "api.meta.ai"
        || !host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        || !matches!(url::Host::parse(host),Ok(url::Host::Domain(ref value)) if value == host)
    {
        return None;
    }
    Some(host)
}

fn host() -> Result<&'static str> {
    option_env!("MUSEBENCH_VOICE_ORIGIN")
        .and_then(service_host)
        .ok_or(SERVICE)
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| SERVICE)?
        .as_secs())
}
fn lowercase_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn token_valid(token: &str) -> bool {
    token.strip_prefix("mbv_").is_some_and(lowercase_hex)
}

impl VoiceSecret {
    pub(in super::super) fn voice_host(&self) -> Result<&'static str> {
        if self.hosted {
            host()
        } else {
            Ok("api.meta.ai")
        }
    }
}

pub(super) fn socket_request(
    domain: &str,
    endpoint: &str,
    secret: &VoiceSecret,
) -> Result<Request<()>> {
    let path = match endpoint {
        ENDPOINT => "/v1/asr/realtime",
        CALL_ENDPOINT => "/v1/voice/realtime",
        _ => return Err(NETWORK),
    };
    let mut request = format!("wss://{domain}{path}")
        .into_client_request()
        .map_err(|_| NETWORK)?;
    if secret.hosted {
        if !token_valid(&secret.key) || domain == "api.meta.ai" {
            return Err(SERVICE);
        }
        request
            .headers_mut()
            .insert(header::AUTHORIZATION, http::bearer(&secret.key)?);
    } else if domain != "api.meta.ai" {
        return Err(SERVICE);
    }
    Ok(request)
}

#[derive(Clone)]
pub struct HostedVoiceLogin {
    pub url: String,
    pub user_code: String,
    device: Zeroizing<String>,
    profile: [u8; 16],
    started: Instant,
    canceled: Arc<AtomicBool>,
    saved: Arc<Mutex<Option<Zeroizing<String>>>>,
}

#[derive(Deserialize)]
struct Pairing<'a> {
    device_code: &'a str,
    user_code: &'a str,
}
#[derive(Deserialize)]
struct Session<'a> {
    access_token: &'a str,
    expires_in: u64,
}

fn pairing(bytes: &[u8]) -> Result<Pairing<'_>> {
    let pair: Pairing = serde_json::from_slice(bytes).map_err(|_| SERVICE)?;
    if !lowercase_hex(pair.device_code)
        || pair.user_code.len() != 8
        || !pair
            .user_code
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    {
        return Err(SERVICE);
    }
    Ok(pair)
}

fn decode_token(status: u16, bytes: &[u8]) -> Result<Option<(Zeroizing<String>, u64)>> {
    if status == 202 {
        return Ok(None);
    }
    if status != 200 {
        return Err(SERVICE);
    }
    let reply: Session = serde_json::from_slice(bytes).map_err(|_| SERVICE)?;
    if !token_valid(reply.access_token) || !(1..=MAX_LIFETIME).contains(&reply.expires_in) {
        return Err(SERVICE);
    }
    Ok(Some((
        Zeroizing::new(reply.access_token.to_owned()),
        reply.expires_in,
    )))
}

// All device flow calls bypass system cookies and redirects. The application
// supplies neither a Muse CLI credential nor a personal Model API key here.
fn auth_post<T>(
    path: &'static str,
    body: Zeroizing<Vec<u8>>,
    token: Option<&str>,
    decode: impl FnOnce(u16, &[u8]) -> Result<T>,
) -> Result<T> {
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err(SERVICE);
    }
    let domain = host()?;
    let mut request = Request::post(path)
        .header(header::HOST, domain)
        .header(header::ACCEPT, "application/json")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONNECTION, "close");
    if let Some(bearer) = token {
        if !token_valid(bearer) {
            return Err(SERVICE);
        }
        request = request.header(header::AUTHORIZATION, http::bearer(bearer)?);
    }
    let request = request
        .body(Full::new(Bytes::from_owner(body)))
        .map_err(|_| SERVICE)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| SERVICE)?;
    let result = runtime.block_on(async {
        let sent = std::cell::Cell::new(false);
        tokio::time::timeout(
            Duration::from_secs(12),
            http::post_once(
                domain,
                request,
                &|| Ok(()),
                &sent,
                8192,
                |status, _, bytes| decode(status, bytes),
            ),
        )
        .await
    });
    runtime.shutdown_timeout(Duration::ZERO);
    result.map_err(|_| SERVICE)?.map_err(|_| SERVICE)
}

fn revoke(token: &str) -> Result<()> {
    auth_post(
        "/auth/logout",
        Zeroizing::new(Vec::new()),
        Some(token),
        |status, _| {
            if status == 204 { Ok(()) } else { Err(SERVICE) }
        },
    )
    .map_err(|_| "Signed out locally. Server revocation couldn’t be confirmed.")
}

fn parse_credential(bytes: &[u8], now: u64) -> Result<VoiceSecret> {
    let (until, token) = std::str::from_utf8(bytes)
        .map_err(|_| STORE)?
        .split_once('\n')
        .ok_or(STORE)?;
    let remaining = until.parse::<u64>().map_err(|_| STORE)?.saturating_sub(now);
    if !(1..=MAX_LIFETIME).contains(&remaining) || !token_valid(token) {
        return Err(EXPIRED);
    }
    Ok(VoiceSecret {
        key: Zeroizing::new(token.to_owned()),
        keywords: Vec::new(),
        hosted: true,
    })
}

impl OrdinaryProfile {
    pub fn hosted_voice_available(&self) -> bool {
        host().is_ok()
    }
    pub fn hosted_voice_active(&self) -> bool {
        self.hosted_voice_secret().is_ok()
    }
    pub fn voice_ready(&self) -> bool {
        self.active_voice_secret().is_ok()
    }
    pub(in super::super) fn active_voice_secret(&self) -> Result<VoiceSecret> {
        // Never send a personal key to the relay. Only the voice transports
        // consult the alternate slot. Autocomplete uses voice_secret directly.
        match Self::read_credential(&self.voice_slot()?) {
            Err(KEY) if self.hosted_voice_available() => self.hosted_voice_secret(),
            Ok(bytes) => Self::parse_voice_key(&bytes),
            Err(error) => Err(error),
        }
    }
    pub fn effective_voice_budget_status(&self) -> Result<VoiceBudgetStatus> {
        if self.active_voice_secret().is_ok_and(|s| s.hosted) {
            // Used only to preflight the legacy local cap. The server enforces
            // the actual allowance and the personal ledger stays untouched.
            Ok(VoiceBudgetStatus {
                cap_dollars: u32::MAX,
                committed_dollars: 0.,
                call_seconds: 0,
                dictation_seconds: 0,
                warning: false,
            })
        } else {
            self.voice_budget_status()
        }
    }

    fn hosted_slot(&self) -> Result<Vec<u16>> {
        let id = self.hosting_fence_identity().map_err(|_| STORE)?;
        Ok(format!(
            "MuseBench/HostedVoice/v1/{}/{:032x}\0",
            host()?,
            u128::from_le_bytes(id)
        )
        .encode_utf16()
        .collect())
    }
    fn hosted_voice_secret(&self) -> Result<VoiceSecret> {
        parse_credential(&Self::read_credential(&self.hosted_slot()?)?, now()?)
    }
    pub fn begin_hosted_voice(&self) -> Result<HostedVoiceLogin> {
        let domain = host()?;
        let profile = self.hosting_fence_identity().map_err(|_| STORE)?;
        if self.voice_ready() {
            return Err("Disconnect the current voice account first.");
        }
        auth_post(
            "/auth/device",
            Zeroizing::new(Vec::new()),
            None,
            |status, bytes| {
                if status != 200 {
                    return Err(SERVICE);
                }
                let pair = pairing(bytes)?;
                Ok(HostedVoiceLogin {
                    url: format!("https://{domain}/auth/activate?code={}", pair.user_code),
                    user_code: pair.user_code.into(),
                    device: Zeroizing::new(pair.device_code.to_owned()),
                    started: Instant::now(),
                    profile,
                    canceled: Arc::new(AtomicBool::new(false)),
                    saved: Arc::new(Mutex::new(None)),
                })
            },
        )
    }
    pub fn poll_hosted_voice(&self, login: &HostedVoiceLogin) -> Result<bool> {
        let current = || {
            !login.canceled.load(Ordering::Acquire)
                && login.started.elapsed() < Duration::from_secs(300)
                && self.hosting_fence_identity().ok() == Some(login.profile)
        };
        if !current() {
            return Err(EXPIRED);
        }
        let body = Zeroizing::new(
            format!(r#"{{"device_code":"{}"}}"#, login.device.as_str()).into_bytes(),
        );
        let Some((token, lifetime)) = auth_post("/auth/token", body, None, decode_token)? else {
            return Ok(false);
        };
        let result = (|| {
            let _guard = SESSION_WRITE.lock().map_err(|_| STORE)?;
            let mut saved = login.saved.lock().map_err(|_| STORE)?;
            if !current() || self.voice_ready() {
                return Err(EXPIRED);
            }
            let mut bytes =
                Zeroizing::new(format!("{}\n{}", now()? + lifetime, token.as_str()).into_bytes());
            Self::write_credential(self.hosted_slot()?, &mut bytes)?;
            *saved = Some(token.clone());
            Ok(true)
        })();
        if result.is_err() {
            let _ = revoke(&token);
        }
        result
    }
    pub fn cancel_hosted_voice_login(&self, login: &HostedVoiceLogin) {
        login.canceled.store(true, Ordering::Release);
        if let Ok(mut saved) = login.saved.lock() {
            if let Some(token) = saved.take() {
                drop(saved);
                let _ = self.remove_hosted(Some(&token));
            }
        }
    }
    pub fn disconnect_hosted_voice(&self) -> Result<()> {
        self.remove_hosted(None)
    }
    fn remove_hosted(&self, expected: Option<&str>) -> Result<()> {
        let token = {
            let _guard = SESSION_WRITE.lock().map_err(|_| STORE)?;
            let slot = self.hosted_slot()?;
            let session = self.hosted_voice_secret().ok();
            if expected.is_some() && session.as_ref().map(|s| s.key.as_str()) != expected {
                return Ok(());
            }
            unsafe { CredDeleteW(PCWSTR(slot.as_ptr()), CRED_TYPE_GENERIC, None) }
                .map_err(|_| STORE)?;
            session
        };
        if let Some(session) = token {
            revoke(&session.key)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_is_a_public_tls_hostname_without_credentials_or_path() {
        assert_eq!(
            service_host("https://voice.example.org/"),
            Some("voice.example.org")
        );
        for url in [
            "http://voice.example.org",
            "https://foo@voice.example.org",
            "https://api.meta.ai",
            "https://127.0.0.1",
            "https://localhost",
            "https://voice.example.org:443",
            "https://voice.example.org/?next=abc",
            "https://voice.example.org/a",
            "https://voice.example.org#fragment",
            "https://voice..org",
        ] {
            assert!(service_host(url).is_none());
        }
    }

    #[test]
    fn pairing_codes_are_bounded_and_only_the_public_code_can_appear_in_the_url() {
        let request = |user: &str, device: &str| {
            serde_json::to_vec(&json!({"device_code":device,"user_code":user})).unwrap()
        };
        let device = "a".repeat(64);
        let good = request("FAB0C423", &device);
        assert_eq!(pairing(&good).unwrap().user_code, "FAB0C423");
        assert!(pairing(&request("BEEF&x=y", &device)).is_err());
        assert!(pairing(&request("BEEF1234", "wrong")).is_err());
    }

    #[test]
    fn hosted_expiry_and_scope_are_enforced() {
        let token = format!("mbv_{}", "a".repeat(64));
        let stored = format!("1000\n{token}");
        assert!(parse_credential(stored.as_bytes(), 999).unwrap().hosted);
        assert!(parse_credential(stored.as_bytes(), 1000).is_err());
        assert!(parse_credential(b"1000\nLLM_personal", 999).is_err());
        assert!(!valid(&token));
        let body = |expiry: u64| {
            serde_json::to_vec(&json!({"access_token":token,"expires_in":expiry})).unwrap()
        };
        assert!(decode_token(202, b"").unwrap().is_none());
        assert!(decode_token(200, &body(MAX_LIFETIME)).unwrap().is_some());
        assert!(decode_token(200, &body(MAX_LIFETIME + 1)).is_err());
        assert!(decode_token(200, &body(0)).is_err());
        assert!(decode_token(401, &body(50)).is_err());
    }

    #[test]
    fn hosted_and_personal_bearers_never_cross_routes() {
        let personal = OrdinaryProfile::parse_voice_key(b"LLM_testingonly\n").unwrap();
        let hosted =
            parse_credential(format!("111\nmbv_{}", "0".repeat(64)).as_bytes(), 100).unwrap();
        assert!(!handshake(&hosted).contains("authorization"));
        assert!(!handshake(&hosted).contains("mbv_"));
        for endpoint in [ENDPOINT, CALL_ENDPOINT] {
            let request = socket_request("voice.example.org", endpoint, &hosted).unwrap();
            assert_eq!(request.uri().host(), Some("voice.example.org"));
            assert!(request.headers()[header::AUTHORIZATION].is_sensitive());
            let direct = socket_request("api.meta.ai", endpoint, &personal).unwrap();
            assert!(!direct.headers().contains_key(header::AUTHORIZATION));
            assert!(socket_request("voice.example.org", endpoint, &personal).is_err());
            assert!(socket_request("api.meta.ai", endpoint, &hosted).is_err());
        }
        assert!(
            socket_request(
                "voice.example.org",
                "wss://api.meta.ai/v1/chat/completions",
                &hosted
            )
            .is_err()
        );
    }
}
