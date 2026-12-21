//! Secret-bearing values are neither Debug, Clone nor serializable. The
//! callback/response consumes the corresponding one-shot request.
use super::Secret;
use super::{
    destination, parse, present, scope_text, valid, Checked, Review, INVALID, MAX_BYTES, MISMATCH,
    SCOPE,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::form_urlencoded;
use zeroize::Zeroizing;

fn nonce() -> Checked<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0_u8; 32]);
    getrandom::fill(&mut bytes[..]).map_err(|_| INVALID)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}

pub(crate) struct Authorization {
    review: Review,
    client_id: Zeroizing<String>,
    callback: String,
    state: Zeroizing<String>,
    verifier: Zeroizing<String>,
    url: Zeroizing<String>,
}

impl Review {
    /// The caller owns the grant. It must supply the matching client ID and
    /// refresh token only after verifying this exact review is still current.
    pub(crate) fn refresh(&self, client_id: &str, refresh_token: &str) -> Checked<Exchange> {
        if !self.supports_refresh()
            || !valid(client_id, 16384)
            || client_id.trim() != client_id
            || !valid(refresh_token, 16384)
        {
            return Err(INVALID);
        }
        let mut form = form_urlencoded::Serializer::new(String::with_capacity(MAX_BYTES));
        form.append_pair("grant_type", "refresh_token")
            .append_pair("client_id", client_id)
            .append_pair("resource", self.resource());
        if !self.scopes().is_empty() {
            form.append_pair("scope", &self.scopes().join(" "));
        }
        // Add the secret last, directly into a zeroizing buffer. Never grow
        // that buffer after appending even part of the refresh token.
        let mut body = Zeroizing::new(form.finish().into_bytes());
        if body.len() > MAX_BYTES {
            return Err(INVALID);
        }
        body.extend_from_slice(b"&refresh_token=");
        if body.len() > MAX_BYTES {
            return Err(INVALID);
        }
        for part in form_urlencoded::byte_serialize(refresh_token.as_bytes()) {
            if body.len() + part.len() > MAX_BYTES {
                return Err(INVALID);
            }
            body.extend_from_slice(part.as_bytes());
        }
        Ok(Exchange {
            review: self.clone(),
            body,
            previous: Some(Zeroizing::new(refresh_token.to_owned())),
        })
    }

    /// The caller must first present the reviewed destinations, scopes,
    /// registered public client ID and actual bound loopback port.
    pub(crate) fn authorize(&self, client_id: &str, callback_uri: &str) -> Checked<Authorization> {
        if !valid(client_id, 16384) || client_id.trim() != client_id || self.issuer().len() > 8192 {
            return Err(INVALID);
        }
        super::check_callback(callback_uri)?;
        let state = nonce()?;
        let verifier = nonce()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = destination(self.authorization_endpoint())?;
        {
            let mut params = url.query_pairs_mut();
            params
                .append_pair("response_type", "code")
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", callback_uri)
                .append_pair("resource", self.resource())
                .append_pair("code_challenge_method", "S256")
                .append_pair("code_challenge", &challenge);
            if !self.scopes().is_empty() {
                params.append_pair("scope", &self.scopes().join(" "));
            }
            params.append_pair("state", state.as_str());
        }
        let url = Zeroizing::new(String::from(url));
        if url.len() > 16384 {
            return Err(INVALID);
        }
        Ok(Authorization {
            review: self.clone(),
            client_id: Zeroizing::new(client_id.to_owned()),
            callback: callback_uri.to_owned(),
            state,
            verifier,
            url,
        })
    }
}

impl Authorization {
    pub(crate) fn url(&self) -> &str {
        &self.url
    }
    pub(crate) fn state(&self) -> &str {
        &self.state
    }
    pub(crate) fn exchange(self, state: &str, code: &str, iss: Option<&str>) -> Checked<Exchange> {
        if !bool::from(state.as_bytes().ct_eq(self.state.as_bytes())) || !valid(code, 8192) {
            return Err(INVALID);
        }
        if iss.is_none() && self.review.requires_issuer()
            || iss.is_some_and(|s| s != self.review.issuer())
        {
            return Err(MISMATCH);
        }
        let mut form = form_urlencoded::Serializer::new(String::with_capacity(MAX_BYTES));
        form.append_pair("grant_type", "authorization_code")
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.callback)
            .append_pair("resource", self.review.resource())
            .append_pair("code", code)
            .append_pair("code_verifier", self.verifier.as_str());
        let body = Zeroizing::new(form.finish().into_bytes());
        if body.len() > MAX_BYTES {
            return Err(INVALID);
        }
        Ok(Exchange {
            review: self.review,
            body,
            previous: None,
        })
    }
}

pub(crate) struct Exchange {
    review: Review,
    body: Zeroizing<Vec<u8>>,
    previous: Option<Zeroizing<String>>,
}

pub(crate) struct Tokens {
    pub(crate) access_token: Zeroizing<String>,
    pub(crate) refresh_token: Option<Zeroizing<String>>,
    pub(crate) expires_at: Option<u64>,
    pub(crate) scopes: Vec<String>,
}

#[derive(Deserialize)]
struct TokenDocument {
    token_type: String,
    access_token: Secret,
    #[serde(default, deserialize_with = "present")]
    refresh_token: Option<Secret>,
    #[serde(default, deserialize_with = "present")]
    expires_in: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    scope: Option<String>,
    #[serde(default, deserialize_with = "present")]
    error: Option<serde::de::IgnoredAny>,
    #[serde(default, deserialize_with = "present")]
    client_secret: Option<serde::de::IgnoredAny>,
}

pub(crate) fn valid_stored_tokens(access: &str, refresh: Option<&str>) -> bool {
    bearer(access) && refresh.is_none_or(|token| valid(token, 16384))
}

fn bearer(value: &str) -> bool {
    let token = value.trim_end_matches('=');
    value.len() <= 16384
        && !token.is_empty()
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._~+/".contains(&c))
}

impl Exchange {
    pub(crate) fn url(&self) -> &str {
        self.review.token_endpoint()
    }
    pub(crate) fn body(&self) -> &[u8] {
        &self.body
    }
    /// Parse only a successful, nonredirected response from url(). The
    /// transport owns the original byte buffer and must also zeroize it.
    pub(crate) fn parse(self, body: &[u8], now_ms: u64) -> Checked<Tokens> {
        let doc: TokenDocument = parse(body)?;
        if doc.error.is_some()
            || doc.client_secret.is_some()
            || !doc.token_type.eq_ignore_ascii_case("Bearer")
            || !valid_stored_tokens(
                &doc.access_token.0,
                doc.refresh_token.as_ref().map(|s| s.0.as_str()),
            )
        {
            return Err(INVALID);
        }
        let granted = match doc.scope {
            Some(scopes) => scope_text(&scopes)?,
            None => self.review.scopes().to_vec(),
        };
        if granted.as_slice() != self.review.scopes() {
            return Err(SCOPE);
        }
        let expires_at = match doc.expires_in {
            None => None,
            Some(seconds) => Some(
                seconds
                    .checked_mul(1000)
                    .and_then(|ms| now_ms.checked_add(ms))
                    .filter(|&t| t > now_ms && t <= 9_007_199_254_740_991)
                    .ok_or("expired")?,
            ),
        };
        Ok(Tokens {
            access_token: doc.access_token.0,
            refresh_token: doc.refresh_token.map(|s| s.0).or(self.previous),
            expires_at,
            scopes: granted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::discovery_oauth_flow::ResourceRequest;
    use std::collections::HashMap;
    #[test]
    fn refresh_preserves_grant_and_accepts_rotation_only_with_matching_scopes() {
        let endpoint = "https://tools.example/mcp";
        let issuer = "https://auth.example";
        let source = ResourceRequest::new(endpoint, None).unwrap();
        let resource=source.parse(&source.destinations()[0],
            br#"{"resource":"https://tools.example/mcp","authorization_servers":["https://auth.example"],"scopes_supported":["read"]}"#).unwrap();
        let address = &resource.issuer_destinations(issuer).unwrap()[0];
        let mut metadata = serde_json::json!({"issuer":issuer,"authorization_endpoint":"https://auth.example/login","token_endpoint":"https://auth.example/token","registration_endpoint":"https://auth.example/register","code_challenge_methods_supported":["S256"]});
        let client = "synthetic client";
        let previous = Zeroizing::new(format!(
            "{}+&=/{}",
            nonce().unwrap().as_str(),
            nonce().unwrap().as_str()
        ));
        let initial = resource
            .parse_issuer(issuer, address, &serde_json::to_vec(&metadata).unwrap())
            .unwrap();
        assert!(!initial.supports_refresh());
        assert!(initial
            .registration_with_refresh("http://127.0.0.1:54321/oauth/mcp/callback")
            .is_err());
        assert!(initial.refresh(client, &previous).is_err());

        metadata["grant_types_supported"] =
            serde_json::json!(["authorization_code", "refresh_token"]);
        let review = resource
            .parse_issuer(issuer, address, &serde_json::to_vec(&metadata).unwrap())
            .unwrap();
        let request = || review.refresh(client, &previous).unwrap();
        let first = request();
        assert_eq!(first.url(), "https://auth.example/token");
        let values = form_urlencoded::parse(first.body()).collect::<HashMap<_, _>>();
        assert_eq!(values.len(), 5);
        assert_eq!(values["grant_type"], "refresh_token");
        assert_eq!(values["client_id"], client);
        assert_eq!(values["resource"], endpoint);
        assert_eq!(values["scope"], "read");
        assert!(values["refresh_token"] == previous.as_str());
        drop(values);
        let access = nonce().unwrap();
        let mut response = serde_json::json!({"token_type":"Bearer","access_token":access.as_str(),"scope":"read"});
        let original = first
            .parse(&serde_json::to_vec(&response).unwrap(), 1000)
            .unwrap();
        assert!(original.refresh_token.as_deref() == Some(&*previous));
        let rotated = nonce().unwrap();
        response["refresh_token"] = serde_json::json!(rotated.as_str());
        let next = request()
            .parse(&serde_json::to_vec(&response).unwrap(), 1000)
            .unwrap();
        assert!(next.refresh_token.as_deref() == Some(&*rotated));
        response["scope"] = serde_json::json!("read write");
        assert!(request()
            .parse(&serde_json::to_vec(&response).unwrap(), 1000)
            .is_err());
    }

    #[test]
    fn exact_review_pkce_callback_and_scope_binding() {
        let endpoint = "https://tools.example/mcp";
        let issuer = "https://auth.example/tenant";
        let callback = "http://127.0.0.1:49493/oauth/mcp/callback";
        let request = ResourceRequest::new(endpoint, Some(r#"Bearer scope="read""#)).unwrap();
        let protected=br#"{"resource":"https://tools.example/mcp","authorization_servers":["https://auth.example/tenant"],"scopes_supported":["read","write"]}"#;
        assert!(request
            .parse("https://other.example/metadata", protected)
            .is_err());
        let source = request
            .parse(&request.destinations()[0], protected)
            .unwrap();
        let address = &source.issuer_destinations(issuer).unwrap()[0];
        let metadata=br#"{"issuer":"https://auth.example/tenant","authorization_endpoint":"https://auth.example/login","token_endpoint":"https://auth.example/token","code_challenge_methods_supported":["S256"],"token_endpoint_auth_methods_supported":["none"],"authorization_response_iss_parameter_supported":true}"#;
        let review = source.parse_issuer(issuer, address, metadata).unwrap();
        let start = || review.authorize("public test client", callback).unwrap();
        let rejected = start();
        let state = Zeroizing::new(rejected.state().to_owned());
        assert!(rejected.exchange(&state, "fixture-code", None).is_err());
        let login = start();
        let state = Zeroizing::new(login.state().to_owned());
        assert_eq!(state.len(), 43);
        let url = url::Url::parse(login.url()).unwrap();
        let query = url.query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(query["scope"], "read");
        assert_eq!(query["redirect_uri"], callback);
        assert_eq!(query["resource"], endpoint);
        assert_eq!(query["code_challenge_method"], "S256");
        assert!(!query.contains_key("code_verifier"));
        let exchange = login
            .exchange(&state, "fixture-code", Some(issuer))
            .unwrap();
        assert_eq!(exchange.url(), "https://auth.example/token");
        let form = form_urlencoded::parse(exchange.body()).collect::<HashMap<_, _>>();
        assert!(!form.contains_key("client_secret"));
        assert_eq!(form["resource"], endpoint);
        assert!(
            query["code_challenge"]
                == URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()))
        );
        drop(form);
        let response = |scope: &str| {
            Zeroizing::new(format!(
                r#"{{"token_type":"Bearer","scope":"{scope}","access_token":"{}","expires_in":60}}"#,
                nonce().unwrap().as_str()
            ))
        };
        let tokens = exchange.parse(response("read").as_bytes(), 1000).unwrap();
        assert_eq!(tokens.expires_at, Some(61_000));
        assert!(tokens.refresh_token.is_none() && tokens.access_token.len() == 43);
        assert_eq!(tokens.scopes, ["read"]);
        let login = start();
        let state = Zeroizing::new(login.state().to_owned());
        let exchange = login
            .exchange(&state, "fixture-code", Some(issuer))
            .unwrap();
        assert!(exchange
            .parse(response("read write").as_bytes(), 1000)
            .is_err());
    }
}
