//! Pure public-client registration and authorization. The host must bind the reviewed
//! profile, client and callback to one live attempt, approve each destination,
//! bound the whole exchange and enforce its own DNS and transport policy.
//! No network access, browser launches, listeners, or credentials on disk.
use serde::{Deserialize, Deserializer};
use std::collections::HashSet;
use url::Url;
use zeroize::Zeroizing;

#[path = "discovery_oauth_flow_snapshot.rs"]
mod snapshot;

#[path = "discovery_oauth_flow_registration.rs"]
mod registration;

#[path = "discovery_oauth_flow_pkce.rs"]
mod pkce;
pub(crate) use pkce::{valid_stored_tokens, Authorization, Exchange, Tokens};

type Checked<T> = Result<T, &'static str>;
const MAX_BYTES: usize = 131_072;
const INVALID: &str = "unsupported-public-client";
const MISMATCH: &str = "issuer-mismatch";
const SCOPE: &str = "scope-changed";

struct Secret(Zeroizing<String>);
impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(|v| Self(Zeroizing::new(v)))
    }
}

fn check_callback(callback_uri: &str) -> Checked<()> {
    let callback = Url::parse(callback_uri).map_err(|_| INVALID)?;
    let port = callback
        .port()
        .filter(|port| *port >= 1024)
        .ok_or(INVALID)?;
    if callback_uri != format!("http://127.0.0.1:{port}/oauth/mcp/callback") {
        return Err(INVALID);
    }
    Ok(())
}

fn valid(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

fn destination(s: &str) -> Checked<Url> {
    if !valid(s, 16384)
        || !s.starts_with("https://")
        || !s.is_ascii()
        || s.bytes().any(|c| matches!(c, b' ' | b'\\' | b'?' | b'#'))
        || s[8..]
            .split('/')
            .next()
            .is_none_or(|name| name.contains('@'))
    {
        return Err(INVALID);
    }
    let url = Url::parse(s).map_err(|_| INVALID)?;
    let domain = url.domain().ok_or(INVALID)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || domain.ends_with('.')
        || !domain.contains('.')
        || domain.split('.').any(|s| s.is_empty())
        || [".localhost", ".local", ".internal", ".home.arpa"]
            .iter()
            .any(|s| domain.ends_with(*s))
        || (url.as_str() != s && !(url.path() == "/" && url.as_str().strip_suffix('/') == Some(s)))
    {
        return Err(INVALID);
    }
    Ok(url)
}

// The audience must cover this path on the reviewed origin. Do not
// confuse an endpoint such as /tools-alt with a child of /tools.
fn check_resource(endpoint: &str, resource: &str) -> Checked<()> {
    let endpoint = destination(endpoint)?;
    let resource = destination(resource)?;
    if resource.origin() != endpoint.origin()
        || !(endpoint.path() == resource.path()
            || endpoint
                .path()
                .strip_prefix(resource.path().trim_end_matches('/'))
                .is_some_and(|rest| rest.starts_with('/')))
    {
        return Err(INVALID);
    }
    Ok(())
}

fn scopes(values: impl IntoIterator<Item = String>) -> Checked<Vec<String>> {
    let mut result = Vec::new();
    for s in values {
        if result.len() == 256
            || !valid(&s, 200)
            || !s.bytes().all(|c| matches!(c,0x21|0x23..=0x5b|0x5d..=0x7e))
        {
            return Err(SCOPE);
        }
        result.push(s);
    }
    result.sort_unstable();
    if result.windows(2).any(|w| w[0] == w[1]) {
        return Err(SCOPE);
    }
    Ok(result)
}
fn scope_text(s: &str) -> Checked<Vec<String>> {
    scopes(s.split(' ').filter(|s| !s.is_empty()).map(str::to_owned))
}

// Optional metadata fields may be omitted, but explicit null must not turn
// a restrictive declaration into the absence of a restriction.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Checked<T> {
    if body.len() > MAX_BYTES || body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(INVALID);
    }
    serde_json::from_slice(body).map_err(|_| INVALID)
}

#[derive(Deserialize)]
struct ResourceDocument {
    resource: String,
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    bearer_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    dpop_required: bool,
}

#[derive(Deserialize)]
struct IssuerDocument {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    code_challenge_methods_supported: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    response_types_supported: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    grant_types_supported: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    registration_endpoint: Option<String>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
    #[serde(default)]
    dpop_required: bool,
    #[serde(default)]
    require_pushed_authorization_requests: bool,
    #[serde(default, deserialize_with = "present")]
    token_type: Option<String>,
}

// Only one Bearer challenge is supported. Do not select a destination from
// ambiguous duplicate parameters or a second scheme.
fn challenge(input: &str) -> Checked<(Option<String>, Option<Vec<String>>)> {
    if !valid(input, 16384) || !input.is_ascii() {
        return Err(INVALID);
    }
    let (scheme, mut rest) = input.trim().split_once(' ').unwrap_or((input.trim(), ""));
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return Err(INVALID);
    }
    let mut seen = HashSet::new();
    let (mut url, mut requested) = (None, None);
    while !rest.is_empty() {
        let (key, raw) = rest.split_once('=').ok_or(INVALID)?;
        let key = key.trim().to_ascii_lowercase();
        if key.is_empty()
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            || !seen.insert(key.clone())
        {
            return Err(INVALID);
        }
        let raw = raw.trim_start();
        let (value, tail) = if let Some(q) = raw.strip_prefix('"') {
            let (value, tail) = q.split_once('"').ok_or(INVALID)?;
            if value.contains('\\') {
                return Err(INVALID);
            }
            (value, tail.trim_start())
        } else {
            let end = raw.find(',').unwrap_or(raw.len());
            let value = raw[..end].trim_end();
            if value.is_empty() || value.contains([' ', '"', '\\']) {
                return Err(INVALID);
            }
            (value, &raw[end..])
        };
        match key.as_str() {
            "resource_metadata" => {
                destination(value)?;
                url = Some(value.to_owned());
            }
            "scope" => requested = Some(scope_text(value)?),
            _ => {}
        }
        if tail.is_empty() {
            break;
        }
        rest = tail.strip_prefix(',').ok_or(INVALID)?.trim_start();
        if rest.is_empty() {
            return Err(INVALID);
        }
    }
    Ok((url, requested))
}

fn well_known(base: &Url, kind: &str, with_path: bool) -> Checked<String> {
    let path = if with_path {
        base.path().strip_suffix('/').unwrap_or(base.path())
    } else {
        ""
    };
    let candidate = format!(
        "{}/.well-known/{kind}{path}",
        base.origin().ascii_serialization()
    );
    destination(&candidate)?;
    Ok(candidate)
}

#[derive(Clone)]
pub(crate) struct ResourceRequest {
    endpoint: String,
    destinations: Vec<String>,
    requested: Option<Vec<String>>,
}

impl ResourceRequest {
    pub(crate) fn new(endpoint: &str, www_authenticate: Option<&str>) -> Checked<Self> {
        let base = destination(endpoint)?;
        let (metadata, requested) = www_authenticate
            .map(challenge)
            .transpose()?
            .unwrap_or_default();
        let destinations = if let Some(url) = metadata {
            vec![url]
        } else {
            let mut urls = vec![
                well_known(&base, "oauth-protected-resource", true)?,
                well_known(&base, "oauth-protected-resource", false)?,
            ];
            urls.dedup();
            urls
        };
        Ok(Self {
            endpoint: endpoint.to_owned(),
            destinations,
            requested,
        })
    }
    pub(crate) fn destinations(&self) -> &[String] {
        &self.destinations
    }

    pub(crate) fn parse(&self, metadata_url: &str, body: &[u8]) -> Checked<Resource> {
        if !self.destinations.iter().any(|v| v == metadata_url) {
            return Err(INVALID);
        }
        let doc: ResourceDocument = parse(body)?;
        check_resource(&self.endpoint, &doc.resource)?;
        if doc.dpop_required
            || doc
                .bearer_methods_supported
                .is_some_and(|m| !m.iter().any(|s| s == "header"))
            || !(1..=12).contains(&doc.authorization_servers.len())
        {
            return Err(INVALID);
        }
        let mut seen = HashSet::new();
        for issuer in &doc.authorization_servers {
            if !seen.insert(destination(issuer)?) {
                return Err(MISMATCH);
            }
        }
        let supported = scopes(doc.scopes_supported)?;
        Ok(Resource {
            endpoint: self.endpoint.clone(),
            resource: doc.resource,
            scopes: self.requested.clone().unwrap_or(supported),
            issuers: doc.authorization_servers,
        })
    }
}

#[derive(Clone)]
pub(crate) struct Resource {
    endpoint: String,
    resource: String,
    scopes: Vec<String>,
    issuers: Vec<String>,
}

impl Resource {
    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }
    pub(crate) fn resource(&self) -> &str {
        &self.resource
    }
    pub(crate) fn scopes(&self) -> &[String] {
        &self.scopes
    }
    pub(crate) fn issuers(&self) -> &[String] {
        &self.issuers
    }
    pub(crate) fn issuer_destinations(&self, issuer: &str) -> Checked<Vec<String>> {
        if !self.issuers.iter().any(|s| s == issuer) {
            return Err(MISMATCH);
        }
        let base = destination(issuer)?;
        let mut urls = vec![
            well_known(&base, "oauth-authorization-server", true)?,
            well_known(&base, "openid-configuration", true)?,
        ];
        let oidc = format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        );
        destination(&oidc)?;
        if !urls.contains(&oidc) {
            urls.push(oidc);
        }
        Ok(urls)
    }
    pub(crate) fn parse_issuer(
        &self,
        issuer: &str,
        metadata_url: &str,
        body: &[u8],
    ) -> Checked<Review> {
        if !self
            .issuer_destinations(issuer)?
            .iter()
            .any(|s| s == metadata_url)
        {
            return Err(MISMATCH);
        }
        let doc: IssuerDocument = parse(body)?;
        if doc.issuer != issuer {
            return Err(MISMATCH);
        }
        let contains = |options: &Option<Vec<String>>, key: &str| {
            options.as_ref().is_none_or(|v| v.iter().any(|s| s == key))
        };
        if !doc
            .code_challenge_methods_supported
            .iter()
            .any(|s| s == "S256")
            || !contains(&doc.token_endpoint_auth_methods_supported, "none")
            || !contains(&doc.response_types_supported, "code")
            || !contains(&doc.grant_types_supported, "authorization_code")
            || doc.dpop_required
            || doc.require_pushed_authorization_requests
            || doc
                .token_type
                .as_ref()
                .is_some_and(|s| !s.eq_ignore_ascii_case("bearer"))
        {
            return Err(INVALID);
        }
        destination(&doc.authorization_endpoint)?;
        destination(&doc.token_endpoint)?;
        if let Some(url) = &doc.registration_endpoint {
            destination(url)?;
        }
        Ok(Review {
            source: self.clone(),
            issuer: doc.issuer,
            authorization_endpoint: doc.authorization_endpoint,
            token_endpoint: doc.token_endpoint,
            registration_endpoint: doc.registration_endpoint,
            refresh_supported: doc
                .grant_types_supported
                .as_ref()
                .is_some_and(|grants| grants.iter().any(|g| g == "refresh_token")),
            requires_issuer: doc.authorization_response_iss_parameter_supported,
        })
    }
}

#[derive(Clone)]
pub(crate) struct Review {
    source: Resource,
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    registration_endpoint: Option<String>,
    requires_issuer: bool,
    refresh_supported: bool,
}

impl Review {
    pub(crate) fn endpoint(&self) -> &str {
        self.source.endpoint()
    }
    pub(crate) fn resource(&self) -> &str {
        self.source.resource()
    }
    pub(crate) fn scopes(&self) -> &[String] {
        self.source.scopes()
    }
    pub(crate) fn issuer(&self) -> &str {
        &self.issuer
    }
    pub(crate) fn authorization_endpoint(&self) -> &str {
        &self.authorization_endpoint
    }
    pub(crate) fn token_endpoint(&self) -> &str {
        &self.token_endpoint
    }
    pub(crate) fn registration_endpoint(&self) -> Option<&str> {
        self.registration_endpoint.as_deref()
    }
    pub(crate) fn supports_refresh(&self) -> bool {
        self.refresh_supported
    }
    pub(crate) fn requires_issuer(&self) -> bool {
        self.requires_issuer
    }
}

/// Prepared one-time POST, bound to the endpoint and loopback client reviewed
/// by the user. The host controls dispatch and must not retry a lost response.
pub(crate) struct Registration {
    url: String,
    body: Zeroizing<Vec<u8>>,
    callback: String,
    scopes: Vec<String>,
    refresh: bool,
}
