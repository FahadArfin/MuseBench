// One in-memory grant for one reviewed project/chat and one HTTPS endpoint.
// Renewal is opt-in, memory-only and limited to the original session.
use crate::process::discovery_oauth_callback::Callback;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;
fn clock_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn identity(owner: &SavedCustomize, row: &ServerRow, endpoint: &str) -> Result<String> {
    let path = settings_path(owner)?;
    let home = path
        .strip_suffix(r"\.config\muse\settings.json")
        .ok_or(Stale)?;
    let Some(ServerDraft::Https { url, .. }) = row.details.as_ref() else {
        return Err(Stale);
    };
    crate::process::discovery_auth_identity::source_identity(
        &format!("global:{}", row.name),
        &path,
        home,
        url,
        endpoint,
        &serde_json::json!({}),
        &serde_json::json!({"version":1,"mode":"public-native-bearer"}),
    )
    .map_err(|_| Unsupported)
}

pub struct DiscoveryLogin {
    registration: String,
    renew_client: Option<Zeroizing<String>>,
    callback: Callback,
    authorization: oauth_flow::Authorization,
    review: DiscoverySignIn,
    profile: std::sync::Weak<OrdinaryProfile>,
    project: String,
    task: String,
    until: Instant,
}
#[derive(Clone)]
pub struct DiscoveryGrant(Arc<SessionCredential>);
struct SessionCredential {
    binding: Value,
    row: DiscoveryRow,
    endpoint: String,
    issuer: String,
    scopes: Vec<String>,
    profile: std::sync::Weak<OrdinaryProfile>,
    until: Instant,
    expires_at: Option<u64>,
    active: AtomicBool,
    renew: std::sync::Mutex<Option<Renewal>>,
    session_end: Instant,
    session_end_ms: u64,
    refresh_url: Option<String>,
    bearer: std::sync::Mutex<Option<Zeroizing<String>>>,
}
include!("closed_discovery_resume.rs");

struct Renewal {
    review: oauth_flow::Review,
    client: Zeroizing<String>,
    token: Zeroizing<String>,
}
impl DiscoveryGrant {
    pub fn matches_row(&self, row: &DiscoveryRow) -> bool {
        self.0.row.same_discovery_source(row) && (self.active() || self.can_refresh())
    }
    pub fn can_refresh(&self) -> bool {
        self.0.active.load(Ordering::Acquire)
            && Instant::now() < self.0.session_end
            && clock_ms().is_some_and(|now|now < self.0.session_end_ms)
            && self.0.profile.strong_count() > 0
            && self.0.renew.lock().is_ok_and(|v| v.is_some())
    }
    pub fn refresh_endpoint(&self) -> Option<&str> {
        self.can_refresh()
            .then_some(self.0.refresh_url.as_deref())
            .flatten()
    }
    pub fn name(&self) -> &str {
        &self.0.row.name
    }
    pub fn revoke(&self) {
        self.0.active.store(false, Ordering::Release);
        if let Ok(mut renewal) = self.0.renew.lock() {
            renewal.take();
        }
        if let Ok(mut bearer) = self.0.bearer.lock() {
            bearer.take();
        }
    }
    pub fn active(&self) -> bool {
        self.0.active.load(Ordering::Acquire)
            && Instant::now() < self.0.until
            && clock_ms().is_some_and(|now|now < self.0.session_end_ms)
            && self.0.profile.strong_count() > 0
            && self
                .0
                .expires_at
                .is_none_or(|expiry| clock_ms().is_some_and(|now| now < expiry))
    }
    pub(crate) fn matches(
        &self,
        profile: &Arc<OrdinaryProfile>,
        row: &DiscoveryRow,
        endpoint: &str,
    ) -> bool {
        self.active()
            && self.0.endpoint == endpoint
            && std::sync::Weak::ptr_eq(&self.0.profile, &Arc::downgrade(profile))
            && self.0.row.same_discovery_source(row)
    }
    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            && self.0.binding["bindingRevision"] == other.0.binding["bindingRevision"]
    }
    pub(super) fn revision(&self) -> Result<&str> {
        self.0.binding["bindingRevision"].as_str().ok_or(Stale)
    }
    pub(crate) fn issuer(&self) -> &str {
        &self.0.issuer
    }
    pub(crate) fn scopes(&self) -> &[String] {
        &self.0.scopes
    }
    pub(super) fn token(
        &self,
        owner: &SavedCustomize,
        row: &ServerRow,
        endpoint: &str,
    ) -> Result<Zeroizing<String>> {
        if !self.active() || self.0.binding["authSourceIdentity"] != identity(owner, row, endpoint)?
        {
            return Err(Stale);
        }
        self.0
            .bearer
            .lock()
            .map_err(|_| Stale)?
            .clone()
            .ok_or(Stale)
    }
}
impl SavedCustomize {
    pub fn refresh_discovery_login(
        &self,
        shown: &DiscoveryRow,
        grant: &DiscoveryGrant,
        until: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<DiscoveryGrant> {
        let old = &grant.0;
        let until = until
            .min(old.session_end)
            .min(Instant::now() + Duration::from_secs(30));
        if !active()
            || !grant.can_refresh()
            || !grant.matches_row(shown)
            || !std::sync::Weak::ptr_eq(&old.profile, &Arc::downgrade(&self.roots.profile))
        {
            return Err(Stale);
        }
        self.with_remote_review(shown, until, |endpoint, server, _, current| {
            let live = || active() && Instant::now() < until && current();
            if endpoint != old.endpoint || !live()
                || old.binding["authSourceIdentity"] != identity(self,server,endpoint)? {
                return Err(Stale);
            }
            // Claim once before dispatch. A lost response can mean the token
            // was already rotated. Never retry or revive the old grant.
            let renewal = old.renew.lock().map_err(|_|Stale)?.take().ok_or(Stale)?;
            if !old.active.swap(false,Ordering::AcqRel) || !live() {
                return Err(Stale);
            }
            old.bearer.lock().map_err(|_|Stale)?.take();
            let exchange = renewal.review.refresh(&renewal.client, &renewal.token)
                .map_err(|_|Unsupported)?;
            if Some(exchange.url()) != old.refresh_url.as_deref() { return Err(Stale); }
            let tokens = crate::process::discovery_https::exchange_code(exchange,until,&live)
                .map_err(|_|Unsupported)?;
            if tokens.scopes != old.scopes || !live() { return Err(Stale); }
            let lifetime = tokens.expires_at.unwrap_or(u64::MAX)
                .saturating_sub(clock_ms().ok_or(Stale)?).min(3_600_000);
            if lifetime == 0 { return Err(Stale); }
            let mut nonce = [0u8;32];
            getrandom::fill(&mut nonce).map_err(|_|Unsupported)?;
            let binding = crate::process::discovery_auth_identity::normalize_binding(&serde_json::json!({
                "grantId":format!("{:x}",Sha256::digest(nonce)),
                "registrationId":old.binding["registrationId"],
                "sourceId":format!("global:{}",server.name),
                "authSourceIdentity":old.binding["authSourceIdentity"],
                "endpoint":endpoint,"resource":renewal.review.resource(),"issuer":old.issuer,"scopes":old.scopes
            })).map_err(|_|Unsupported)?;
            let renew = tokens.refresh_token.map(|token| Renewal { token, ..renewal });
            Ok(DiscoveryGrant(Arc::new(SessionCredential {
                binding, row:shown.clone(), endpoint:endpoint.to_owned(), issuer:old.issuer.clone(),
                scopes:tokens.scopes, profile:old.profile.clone(), session_end:old.session_end, session_end_ms:old.session_end_ms,
                refresh_url:old.refresh_url.clone(), renew:std::sync::Mutex::new(renew),
                until:old.session_end.min(Instant::now()+Duration::from_millis(lifetime)),
                expires_at:tokens.expires_at, active:AtomicBool::new(true),
                bearer:std::sync::Mutex::new(Some(tokens.access_token)),
            })))
        })
    }
    pub fn prepare_discovery_login(
        &self,
        shown: &DiscoveryRow,
        prior: &DiscoverySignIn,
        client_id: &str,
        port: u16,
        refresh: bool,
        until: Instant,
    ) -> Result<DiscoveryLogin> {
        let callback = self.claim_callback(shown, prior, port, until)?;
        self.login_with_callback(prior, client_id, port, callback, refresh)
    }
    pub fn prepare_registered_login(
        &self,
        shown: &DiscoveryRow,
        prior: &DiscoverySignIn,
        port: u16,
        refresh: bool,
        until: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<(DiscoveryLogin, String)> {
        let reviewed = prior.reviewed().ok_or(Stale)?;
        let until = until
            .min(prior.0.expires)
            .min(Instant::now() + Duration::from_secs(30));
        if !active() || reviewed.registration_endpoint().is_none() {
            return Err(Stale);
        }
        // Bind before creating any remote state. Keep that same listener
        // through browser review and the single authorization callback.
        let callback = self.claim_callback(shown, prior, port, until)?;
        let request = if refresh {
            reviewed.registration_with_refresh(&callback.uri())
        } else {
            reviewed.registration(&callback.uri())
        }
        .map_err(|_| Unsupported)?;
        self.with_remote_review(shown, until, |endpoint, _, _, current| {
            let live = || active() && Instant::now() < until && current();
            if endpoint != prior.endpoint()
                || Some(request.url()) != prior.registration_endpoint()
                || !live()
            {
                return Err(Stale);
            }
            let client = crate::process::discovery_https::registration(request, until, &live)
                .map_err(|_| Unsupported)?;
            if !live() {
                return Err(Stale);
            }
            let login = self.login_with_callback(prior, &client, port, callback, refresh)?;
            Ok((login, client.to_string()))
        })
    }
    fn claim_callback(
        &self,
        shown: &DiscoveryRow,
        prior: &DiscoverySignIn,
        port: u16,
        until: Instant,
    ) -> Result<Callback> {
        prior.reviewed().ok_or(Stale)?;
        let g = self.guidance.as_ref().ok_or(Stale)?;
        if g.project.is_none() || g.task.is_none() || Instant::now() >= until {
            return Err(Stale);
        }
        if port < 1024
            || shown != &prior.0.row
            || self.verify_discovery_endpoint(shown, until)? != prior.endpoint()
            || Instant::now() >= prior.0.expires
            || prior.0.consumed.swap(true, Ordering::AcqRel)
        {
            return Err(Stale);
        }
        Callback::bind(port).map_err(|_| Unsupported)
    }
    fn login_with_callback(
        &self,
        prior: &DiscoverySignIn,
        client_id: &str,
        port: u16,
        callback: Callback,
        refresh: bool,
    ) -> Result<DiscoveryLogin> {
        let reviewed = prior.reviewed().ok_or(Stale)?;
        let g = self.guidance.as_ref().ok_or(Stale)?;
        let authorization = reviewed
            .authorize(client_id, &callback.uri())
            .map_err(|_| Unsupported)?;
        if refresh && !reviewed.supports_refresh() {
            return Err(Unsupported);
        }
        Ok(DiscoveryLogin {
            renew_client: refresh.then(|| Zeroizing::new(client_id.to_owned())),
            registration: format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(client_id, port)).map_err(|_| Unsupported)?)
            ),
            callback,
            authorization,
            review: prior.clone(),
            profile: Arc::downgrade(&self.roots.profile),
            project: g.project.clone().ok_or(Stale)?,
            task: g.task.clone().ok_or(Stale)?,
            until: Instant::now() + Duration::from_secs(300),
        })
    }
}
impl DiscoveryLogin {
    pub fn url(&self) -> &str {
        self.authorization.url()
    }
    pub fn finish(self, active: &dyn Fn() -> bool) -> Result<DiscoveryGrant> {
        let reviewed = self.review.reviewed().ok_or(Stale)?;
        let issuer = reviewed.issuer();
        let state = Zeroizing::new(self.authorization.state().to_owned());
        let code = self
            .callback
            .wait(
                &state,
                issuer,
                reviewed.requires_issuer(),
                self.until,
                active,
            )
            .map_err(|_| Stale)?;
        if !active() {
            return Err(Stale);
        }
        let until = self.until.min(Instant::now() + Duration::from_secs(30));
        let owner = SavedCustomize::open(
            self.profile.upgrade().ok_or(Stale)?,
            &self.project,
            Some(&self.task),
            until,
        )?;
        let exchange = self
            .authorization
            .exchange(&state, &code, Some(issuer))
            .map_err(|_| Unsupported)?;
        drop(code);
        drop(state);
        let row = &self.review.0.row;
        owner.with_remote_review(row, until, |endpoint, server, _, current| {
            let live = || active() && current() && Instant::now() < until;
            if !live()
                || endpoint != reviewed.endpoint()
                || exchange.url() != reviewed.token_endpoint()
            {
                return Err(Stale);
            }
            let mut nonce=[0u8;32];
            getrandom::fill(&mut nonce).map_err(|_|Unsupported)?;
            let binding=crate::process::discovery_auth_identity::normalize_binding(&serde_json::json!({
                "grantId":format!("{:x}",Sha256::digest(nonce)),
                "registrationId":self.registration,
                "sourceId":format!("global:{}",server.name),
                "authSourceIdentity":identity(&owner,server,endpoint)?,
                "endpoint":endpoint,"resource":reviewed.resource(),"issuer":issuer,"scopes":reviewed.scopes()
            })).map_err(|_|Unsupported)?;
            let tokens = crate::process::discovery_https::exchange_code(exchange, until, &live)
                .map_err(|_| Unsupported)?;
            if tokens.scopes != reviewed.scopes() || !live() {
                return Err(Stale);
            }
            let now = clock_ms().ok_or(Stale)?;
            let lifetime = tokens
                .expires_at
                .unwrap_or(u64::MAX)
                .saturating_sub(now)
                .min(3_600_000);
            if lifetime == 0 {
                return Err(Stale);
            }
            let renew = self.renew_client.zip(tokens.refresh_token).map(|(client,token)| Renewal {
                review: reviewed.clone(), client, token,
            });
            Ok(DiscoveryGrant(Arc::new(SessionCredential {
                refresh_url: renew.as_ref().map(|r| r.review.token_endpoint().to_owned()),
                renew: std::sync::Mutex::new(renew),
                session_end: Instant::now() + Duration::from_secs(3600),
                session_end_ms: now.checked_add(3_600_000).ok_or(Stale)?,
                binding,
                row: row.clone(),
                endpoint: endpoint.to_owned(),
                issuer: issuer.to_owned(),
                scopes: tokens.scopes,
                profile: self.profile.clone(),
                until: Instant::now() + Duration::from_millis(lifetime),
                expires_at: tokens.expires_at,
                active: AtomicBool::new(true),
                bearer: std::sync::Mutex::new(Some(tokens.access_token)),
            })))
        })
    }
}
