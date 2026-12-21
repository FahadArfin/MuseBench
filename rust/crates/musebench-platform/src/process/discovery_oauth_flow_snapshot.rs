//! Private, versioned projection of a completed public-client review.
//! Store only the selected issuer. Unselected discovery candidates are not
//! trusted destinations. Tokens and profile ownership live outside this value.
use super::{check_resource, destination, scopes, Checked, Resource, Review, INVALID, SCOPE};
use serde_json::{json, Value};

impl Review {
    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "version":1,
            "endpoint":self.endpoint(),
            "resource":self.resource(),
            "issuer":self.issuer(),
            "authorizationEndpoint":self.authorization_endpoint(),
            "tokenEndpoint":self.token_endpoint(),
            "registrationEndpoint":self.registration_endpoint(),
            "scopes":self.scopes(),
            "requiresIssuer":self.requires_issuer(),
            "supportsRefresh":self.supports_refresh(),
            "codeChallengeMethod":"S256",
            "tokenEndpointAuthMethod":"none",
            "grantType":"authorization_code",
            "tokenType":"Bearer"
        })
    }

    /// Accept only the canonical projection of a supported review. The owner
    /// must also verify the protected store and its current source binding.
    pub(crate) fn restore(snapshot: &Value) -> Checked<Self> {
        let fields = snapshot
            .as_object()
            .filter(|obj| obj.len() == 14)
            .ok_or(INVALID)?;
        if fields.get("version").and_then(Value::as_u64) != Some(1) {
            return Err(INVALID);
        }
        let url = |key: &str| -> Checked<String> {
            let value = fields.get(key).and_then(Value::as_str).ok_or(INVALID)?;
            destination(value)?;
            Ok(value.to_owned())
        };
        let endpoint = fields
            .get("endpoint")
            .and_then(Value::as_str)
            .ok_or(INVALID)?;
        let resource = fields
            .get("resource")
            .and_then(Value::as_str)
            .ok_or(INVALID)?;
        check_resource(endpoint, resource)?;
        let issuer = url("issuer")?;
        let scopes_raw = fields
            .get("scopes")
            .and_then(Value::as_array)
            .filter(|v| v.len() <= 256)
            .ok_or(SCOPE)?;
        let scope_list = scopes_raw
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|s| s.len() <= 200)
                    .map(str::to_owned)
                    .ok_or(SCOPE)
            })
            .collect::<Checked<Vec<_>>>()?;
        let source = Resource {
            endpoint: endpoint.to_owned(),
            resource: resource.to_owned(),
            issuers: vec![issuer.clone()],
            scopes: scopes(scope_list)?,
        };
        let registration_endpoint = match fields.get("registrationEndpoint") {
            Some(Value::Null) => None,
            _ => Some(url("registrationEndpoint")?),
        };
        let review = Self {
            source,
            issuer,
            authorization_endpoint: url("authorizationEndpoint")?,
            token_endpoint: url("tokenEndpoint")?,
            registration_endpoint,
            requires_issuer: snapshot["requiresIssuer"].as_bool().ok_or(INVALID)?,
            refresh_supported: snapshot["supportsRefresh"].as_bool().ok_or(INVALID)?,
        };
        // Canonical equality rejects alternate flows, silently changed defaults,
        // missing or unknown fields and differently ordered or duplicate scopes.
        if review.snapshot() != *snapshot {
            return Err(INVALID);
        }
        Ok(review)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::discovery_oauth_flow::{valid_stored_tokens, ResourceRequest};

    #[test]
    fn private_review_round_trip_rejects_invalid_grant_shapes() {
        let request = ResourceRequest::new("https://service.example/api/tools", None).unwrap();
        let resource=request.parse(&request.destinations()[0],
            br#"{"resource":"https://service.example/api","authorization_servers":["https://issuer.example","https://other.example"],"scopes_supported":["tools","read"]}"#).unwrap();
        let issuer = &resource.issuers()[0];
        let review=resource.parse_issuer(issuer,&resource.issuer_destinations(issuer).unwrap()[0],
            br#"{"issuer":"https://issuer.example","authorization_endpoint":"https://issuer.example/login","token_endpoint":"https://issuer.example/token","registration_endpoint":"https://issuer.example/register","code_challenge_methods_supported":["S256"],"authorization_response_iss_parameter_supported":true,"grant_types_supported":["authorization_code","refresh_token"]}"#).unwrap();
        let snapshot = review.snapshot();
        let restored = Review::restore(&snapshot).unwrap();
        assert_eq!(snapshot, restored.snapshot());
        assert!(restored.supports_refresh() && restored.requires_issuer());
        assert_eq!(restored.scopes(), ["read", "tools"]);
        assert!(!snapshot.to_string().contains("other.example"));
        for (key, value) in [
            ("version", json!(2)),
            ("endpoint", json!("https://service.example/api-alt/tools")),
            ("resource", json!("https://unrelated.example/api")),
            ("issuer", json!("https://issuer.example/#fragment")),
            (
                "authorizationEndpoint",
                json!("http://issuer.example/login"),
            ),
            ("tokenEndpoint", json!("https://user@issuer.example/token")),
            ("registrationEndpoint", json!("https://localhost/register")),
            ("tokenEndpointAuthMethod", json!("client_secret_basic")),
            ("codeChallengeMethod", json!("plain")),
            ("supportsRefresh", json!("true")),
            ("requiresIssuer", Value::Null),
            ("scopes", json!(["read", "read"])),
            ("scopes", json!(["tools", "read"])),
            ("scopes", json!(["read write"])),
            ("unexpected", json!(true)),
        ] {
            let mut changed = snapshot.clone();
            changed[key] = value;
            assert!(Review::restore(&changed).is_err(), "{key}");
        }
        let mut missing = snapshot;
        missing
            .as_object_mut()
            .unwrap()
            .remove("registrationEndpoint");
        assert!(Review::restore(&missing).is_err());
        assert!(valid_stored_tokens("synthetic.example", None));
        assert!(!valid_stored_tokens("invalid bearer", None));
        assert!(!valid_stored_tokens("synthetic.example", Some("")));
        assert!(!valid_stored_tokens("synthetic.example", Some("invalid\n")));
    }
}
