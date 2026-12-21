//! Public native OAuth registration. Refresh requires a separate user choice
//! and explicit issuer support. No provider registration tokens are saved.
use super::{
    check_callback, parse, present, scope_text, valid, Checked, Registration, Review, Secret,
    INVALID, MAX_BYTES, SCOPE,
};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::json;
use zeroize::Zeroizing;

impl Review {
    pub(crate) fn registration(&self, callback_uri: &str) -> Checked<Registration> {
        self.prepare_registration(callback_uri, false)
    }

    pub(crate) fn registration_with_refresh(&self, callback_uri: &str) -> Checked<Registration> {
        if !self.supports_refresh() {
            return Err(INVALID);
        }
        self.prepare_registration(callback_uri, true)
    }

    fn prepare_registration(&self, callback_uri: &str, refresh: bool) -> Checked<Registration> {
        let url = self
            .registration_endpoint()
            .ok_or("registration-required")?;
        check_callback(callback_uri)?;
        if self.issuer().len() > 8192 {
            return Err(INVALID);
        }
        let mut metadata = json!({
            "client_name":"MuseBench",
            "application_type":"native",
            "redirect_uris":[callback_uri],
            "token_endpoint_auth_method":"none",
            "grant_types":["authorization_code"],
            "response_types":["code"]
        });
        if refresh {
            metadata["grant_types"] = json!(["authorization_code", "refresh_token"]);
        }
        if !self.scopes().is_empty() {
            metadata["scope"] = json!(self.scopes().join(" "));
        }
        let body = Zeroizing::new(serde_json::to_vec(&metadata).map_err(|_| INVALID)?);
        if body.len() > MAX_BYTES {
            return Err(INVALID);
        }
        Ok(Registration {
            url: url.to_owned(),
            body,
            callback: callback_uri.to_owned(),
            scopes: self.scopes().to_vec(),
            refresh,
        })
    }
}

// Deserialize only the fields that determine whether this is the exact
// requested public registration. Never retain arbitrary response extensions.
#[derive(Deserialize)]
struct Registered {
    client_id: Secret,
    redirect_uris: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    scope: Option<String>,
    #[serde(default, deserialize_with = "present")]
    token_endpoint_auth_method: Option<String>,
    #[serde(default, deserialize_with = "present")]
    application_type: Option<String>,
    #[serde(default, deserialize_with = "present")]
    grant_types: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    response_types: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    client_secret: Option<IgnoredAny>,
    #[serde(default, deserialize_with = "present")]
    error: Option<IgnoredAny>,
}

impl Registration {
    pub(crate) fn url(&self) -> &str {
        &self.url
    }
    pub(crate) fn body(&self) -> &[u8] {
        &self.body
    }

    /// Supply only a successful response from the exact reviewed endpoint.
    /// The transport must zeroize its original response bytes.
    pub(crate) fn parse(self, body: &[u8]) -> Checked<Zeroizing<String>> {
        let doc: Registered = parse(body)?;
        let id = doc.client_id.0;
        if !valid(&id, 16384)
            || id.trim() != id.as_str()
            || doc.error.is_some()
            || doc.client_secret.is_some()
            || doc.redirect_uris.as_slice() != [self.callback]
            || doc.token_endpoint_auth_method.is_some_and(|s| s != "none")
            || doc.application_type.is_some_and(|s| s != "native")
            || doc.grant_types.is_some_and(|v| {
                if self.refresh {
                    !(v.as_slice() == ["authorization_code", "refresh_token"]
                        || v.as_slice() == ["refresh_token", "authorization_code"])
                } else {
                    v.as_slice() != ["authorization_code"]
                }
            })
            || doc.response_types.is_some_and(|v| v.as_slice() != ["code"])
        {
            return Err(INVALID);
        }
        if let Some(scope) = doc.scope {
            if scope_text(&scope)? != self.scopes {
                return Err(SCOPE);
            }
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::discovery_oauth_flow::ResourceRequest;
    use serde_json::Value;
    #[test]
    fn registration_binds_public_client_to_reviewed_endpoint_callback_and_scopes() {
        let source = ResourceRequest::new("https://tools.example/mcp", None).unwrap();
        let resource=source.parse(&source.destinations()[0],br#"{"resource":"https://tools.example/mcp","authorization_servers":["https://issuer.example"],"scopes_supported":["read"]}"#).unwrap();
        let issuer = &resource.issuers()[0];
        let review=resource.parse_issuer(issuer,&resource.issuer_destinations(issuer).unwrap()[0],
            br#"{"issuer":"https://issuer.example","authorization_endpoint":"https://issuer.example/login","token_endpoint":"https://issuer.example/token","registration_endpoint":"https://signup.example/register","code_challenge_methods_supported":["S256"],"grant_types_supported":["authorization_code","refresh_token"],"token_endpoint_auth_methods_supported":["none"]}"#).unwrap();
        let callback = "http://127.0.0.1:49593/oauth/mcp/callback";
        assert!(review
            .registration("http://localhost:49593/oauth/mcp/callback")
            .is_err());
        assert!(review.supports_refresh());
        let opted = review.registration_with_refresh(callback).unwrap();
        let mut granted: Value = serde_json::from_slice(opted.body()).unwrap();
        assert_eq!(
            granted["grant_types"],
            json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(granted["scope"], "read");
        granted["client_id"] = json!("synthetic-public-client");
        assert!(opted.parse(&serde_json::to_vec(&granted).unwrap()).is_ok());
        let register = || review.registration(callback).unwrap();
        let request = register();
        assert_eq!(request.url(), "https://signup.example/register");
        let mut reply: Value = serde_json::from_slice(request.body()).unwrap();
        assert_eq!(
            reply,
            json!({"client_name":"MuseBench","application_type":"native","redirect_uris":[callback],"token_endpoint_auth_method":"none","grant_types":["authorization_code"],"response_types":["code"],"scope":"read"})
        );
        reply["client_id"] = json!("synthetic-public-client");
        assert!(request.parse(&serde_json::to_vec(&reply).unwrap()).is_ok());
        for (key, value) in [
            ("scope", json!("read write")),
            ("client_secret", Value::Null),
            ("token_endpoint_auth_method", json!("client_secret_basic")),
            (
                "grant_types",
                json!(["authorization_code", "refresh_token"]),
            ),
            (
                "redirect_uris",
                json!([callback, "https://other.example/callback"]),
            ),
        ] {
            let mut changed = reply.clone();
            changed[key] = value;
            assert!(register()
                .parse(&serde_json::to_vec(&changed).unwrap())
                .is_err());
        }
        assert!(register().parse(&vec![b' '; MAX_BYTES + 1]).is_err());
    }
}
