// Explicit transfer of a single session between memory and the native slot.
// Plaintext never enters a view, settings document or diagnostic message.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct SavedSession {
    version: u8,
    context: [u8; 32],
    binding: Value,
    scopes: Vec<String>,
    session_end: u64,
    expires: u64,
    bearer: StoredSecret,
    renewal: Option<SavedRenewal>,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct SavedRenewal {
    review: Value,
    client: StoredSecret,
    token: StoredSecret,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(transparent)]
struct StoredSecret(String);
impl Drop for StoredSecret {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}
const SAVED_SESSION_LIMIT: usize = 131_072;

// Keep serialization inside the vault's input limit without reallocating a
// secret-bearing buffer. A failed write leaves the session grant untouched.
struct SessionWriter<'a>(&'a mut Vec<u8>);
impl std::io::Write for SessionWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > SAVED_SESSION_LIMIT.saturating_sub(self.0.len()) {
            return Err(std::io::Error::other("saved session exceeds limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
fn encode_session(session: &SavedSession) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(SAVED_SESSION_LIMIT));
    serde_json::to_writer(SessionWriter(&mut bytes), session).map_err(|_| Unsupported)?;
    Ok(bytes)
}

// A busy credential belongs to another operation. Fail closed rather than
// delaying the background save or shutdown on its mutex.
fn session_lock<T>(lock: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
    lock.try_lock().map_err(|_| Stale)
}

fn session_context(row: &DiscoveryRow) -> Result<[u8; 32]> {
    let remote = row
        .on_demand
        .as_ref()
        .and_then(|r| r.remote.as_ref())
        .ok_or(Stale)?;
    let s = &remote.scope;
    let stamp =
        |item: Option<(Identity, [u8; 32])>| item.map(|(id, hash)| (id.volume, id.file, hash));
    let dirs = s
        .source
        .dirs
        .iter()
        .map(|id| (id.volume, id.file))
        .collect::<Vec<_>>();
    let overlays = s
        .source
        .overlays
        .iter()
        .map(|(id, a, b)| (id.map(|v| (v.volume, v.file)), stamp(*a), stamp(*b)))
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&(
        &remote.revision,
        remote.index,
        s.context,
        &s.plugins,
        s.workspace.volume,
        s.workspace.file,
        dirs,
        stamp(s.source.settings),
        stamp(s.source.backup),
        stamp(s.source.reviews),
        overlays,
    ))
    .map_err(|_| Stale)?;
    Ok(Sha256::digest(bytes).into())
}
impl DiscoveryGrant {
    pub fn can_save(&self) -> bool {
        self.active()
    }
}
impl SavedCustomize {
    pub fn save_discovery_login(
        &self,
        shown: &DiscoveryRow,
        grant: &DiscoveryGrant,
        until: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<()> {
        if !active() || !grant.can_save() {
            return Err(Stale);
        }
        self.with_remote_review(shown, until, |endpoint, row, _, current| {
            let live = || active() && Instant::now() < until && current();
            let old = &grant.0;
            if !live()
                || !grant.matches(&self.roots.profile, shown, endpoint)
                || session_context(shown)? != session_context(&old.row)?
                || vault::read(self, until)?.is_some()
            {
                return Err(Stale);
            }
            // Verify the same binding as token(), then acquire the secret
            // locks without waiting for another worker during shutdown.
            if !grant.active() || old.binding["authSourceIdentity"] != identity(self, row, endpoint)? {
                return Err(Stale);
            }
            let mut renewal = session_lock(&old.renew)?;
            let mut bearer = session_lock(&old.bearer)?;
            let access = bearer.as_ref().ok_or(Stale)?;
            let now = clock_ms().ok_or(Stale)?;
            let end = old.session_end_ms.min(
                now.saturating_add(
                    old.session_end
                        .saturating_duration_since(Instant::now())
                        .as_millis() as u64,
                ),
            );
            let expires = old.expires_at.unwrap_or(end).min(end);
            if expires <= now {
                return Err(Stale);
            }
            let session = SavedSession {
                version: 1,
                context: session_context(shown)?,
                binding: old.binding.clone(),
                scopes: old.scopes.clone(),
                session_end: end,
                expires,
                bearer: StoredSecret(access.to_string()),
                renewal: renewal.as_ref().map(|r| SavedRenewal {
                    review: r.review.snapshot(),
                    client: StoredSecret(r.client.to_string()),
                    token: StoredSecret(r.token.to_string()),
                }),
            };
            let bytes = encode_session(&session)?;
            if !live()
                || !grant.active()
                || !old.active.swap(false, Ordering::AcqRel)
            {
                return Err(Stale);
            }
            // active has already been cleared. Remove both secrets while
            // holding their locks, without a second blocking revoke().
            renewal.take();
            bearer.take();
            drop(bearer);
            drop(renewal);
            if !live() {
                return Err(Stale);
            }
            vault::replace(self, None, Some(&bytes), until)
        })
    }
    pub fn erase_discovery_login(&self, until: Instant, active: &dyn Fn() -> bool) -> Result<()> {
        if !active() || Instant::now() >= until {
            return Err(Stale);
        }
        let Some((hash, bytes)) = vault::read(self, until)? else {
            return Ok(());
        };
        drop(bytes);
        if !active() || Instant::now() >= until {
            return Err(Stale);
        }
        vault::replace(self, Some(hash), None, until)
    }

    pub fn restore_discovery_login(
        &self,
        shown: &DiscoveryRow,
        until: Instant,
        active: &dyn Fn() -> bool,
    ) -> Result<DiscoveryGrant> {
        if !active() {
            return Err(Stale);
        }
        self.with_remote_review(shown, until, |endpoint, row, _, current| {
            let live = || active() && Instant::now() < until && current();
            if !live() {
                return Err(Stale);
            }
            let (hash, bytes) = vault::read(self, until)?.ok_or(Stale)?;
            let saved: SavedSession = serde_json::from_slice(&bytes).map_err(|_| Unsupported)?;
            drop(bytes);
            let binding =
                crate::process::discovery_auth_identity::normalize_binding(&saved.binding)
                    .map_err(|_| Unsupported)?;
            let mut scopes = saved.scopes.clone();
            scopes.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            if saved.version != 1
                || saved.context != session_context(shown)?
                || binding != saved.binding
                || binding["authSourceIdentity"] != identity(self, row, endpoint)?
                || binding["sourceId"] != format!("global:{}", row.name)
                || binding["endpoint"] != endpoint
                || binding["scopes"] != serde_json::json!(scopes)
                || !oauth_flow::valid_stored_tokens(
                    &saved.bearer.0,
                    saved.renewal.as_ref().map(|r| r.token.0.as_str()),
                )
            {
                return Err(Stale);
            }
            let issuer = binding["issuer"].as_str().ok_or(Stale)?.to_owned();
            let renew = if let Some(r) = saved.renewal {
                let review = oauth_flow::Review::restore(&r.review).map_err(|_| Unsupported)?;
                if !review.supports_refresh()
                    || review.endpoint() != endpoint
                    || review.issuer() != issuer
                    || review.scopes() != saved.scopes
                    || binding["resource"] != review.resource()
                    || r.client.0.is_empty()
                    || r.client.0.len() > 16384
                    || r.client.0.chars().any(char::is_control)
                {
                    return Err(Stale);
                }
                Some(Renewal {
                    review,
                    client: Zeroizing::new(r.client.0.clone()),
                    token: Zeroizing::new(r.token.0.clone()),
                })
            } else {
                None
            };
            let clock = Instant::now();
            let now = clock_ms().ok_or(Stale)?;
            if saved.session_end <= now
                || saved.session_end - now > 3_600_000
                || saved.expires > saved.session_end
                || (saved.expires <= now && renew.is_none())
                || !live()
            {
                return Err(Stale);
            }
            let grant = DiscoveryGrant(Arc::new(SessionCredential {
                binding,
                row: shown.clone(),
                endpoint: endpoint.to_owned(),
                issuer,
                scopes: saved.scopes,
                profile: Arc::downgrade(&self.roots.profile),
                until: clock + Duration::from_millis(saved.expires.saturating_sub(now)),
                expires_at: Some(saved.expires),
                session_end: clock + Duration::from_millis(saved.session_end - now),
                session_end_ms: saved.session_end,
                active: AtomicBool::new(true),
                refresh_url: renew.as_ref().map(|r| r.review.token_endpoint().to_owned()),
                renew: std::sync::Mutex::new(renew),
                bearer: std::sync::Mutex::new(Some(Zeroizing::new(saved.bearer.0.clone()))),
            }));
            // Make the slot unavailable before exposing an in-memory grant.
            vault::replace(self, Some(hash), None, until)?;
            if !live() {
                grant.revoke();
                return Err(Stale);
            }
            Ok(grant)
        })
    }
}

#[cfg(test)]
impl SavedCustomize {
    pub(crate) fn synthetic_session_for_vault_test(
        &self,
        row: &DiscoveryRow,
        until: Instant,
    ) -> Result<DiscoveryGrant> {
        self.with_remote_review(row,until,|url,server,_,_|{
            if url!="https://catalog.example.invalid/mcp"{return Err(Stale)}
            let binding=crate::process::discovery_auth_identity::normalize_binding(&serde_json::json!({
                "grantId":"fixture-session","registrationId":"fixture-client",
                "sourceId":format!("global:{}",server.name),
                "authSourceIdentity":identity(self,server,url)?,
                "endpoint":url,"resource":url,"issuer":"https://issuer.example.invalid","scopes":["read"]
            })).map_err(|_|Unsupported)?;
            let end=Instant::now()+Duration::from_secs(120);
            let expires=clock_ms().ok_or(Stale)?+120000;
            Ok(DiscoveryGrant(Arc::new(SessionCredential{
                binding,row:row.clone(),endpoint:url.to_owned(),issuer:"https://issuer.example.invalid".into(),
                scopes:vec!["read".into()],profile:Arc::downgrade(&self.roots.profile),
                until:end,expires_at:Some(expires),active:AtomicBool::new(true),
                renew:std::sync::Mutex::new(None),session_end:end,session_end_ms:expires,refresh_url:None,
                bearer:std::sync::Mutex::new(Some(Zeroizing::new("fixture-synthetic-access-token".to_owned()))),
            })))
        })
    }
}

#[cfg(test)]
mod session_serialization_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn busy_session_lock_rejects_without_waiting() {
        let lock = std::sync::Mutex::new(Some(1));
        let guard = lock.lock().unwrap();
        assert!(session_lock(&lock).is_err());
        drop(guard);
        assert_eq!(*session_lock(&lock).unwrap(), Some(1));
    }

    #[::core::prelude::v1::test]
    fn saved_session_encoding_round_trips_and_rejects_oversize() {
        let mut session = SavedSession {
            version: 1, context: [7; 32], binding: serde_json::json!({"sourceId":"fixture"}),
            scopes: vec!["read".into()], session_end: 10, expires: 9,
            bearer: StoredSecret("synthetic token".into()), renewal: None,
        };
        let bytes = encode_session(&session).unwrap();
        let decoded: SavedSession = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded.context, session.context);
        assert_eq!(decoded.bearer.0, "synthetic token");
        session.bearer = StoredSecret("x".repeat(SAVED_SESSION_LIMIT));
        assert!(encode_session(&session).is_err());
    }
}
