// Narrow original-format local configuration edit. Credentials stay in
// zeroized buffers and are never included in the returned public state.
use super::budget::{field, local_rows, span, Members};
use super::FinancePublicationError;
use serde::Serialize;
use serde_json::Value;
use zeroize::Zeroizing;
use FinancePublicationError::{Rejected, Stale};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config<'a> {
    client_id: &'a str,
    secret: &'a str,
    environment: &'a str,
}
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{0085}' && c.is_whitespace())
}
/// Preserves all raw fields except config and revision. The caller must bind
/// the exact source ciphertext and verify the complete postimage after writing.
pub(super) fn configure_postimage(
    plain: &[u8],
    revision: i64,
    client_id: &str,
    secret: &str,
    environment: &str,
) -> Result<Zeroizing<Vec<u8>>, FinancePublicationError> {
    if !matches!(environment, "sandbox" | "production")
        || client_id.encode_utf16().count() > 200
        || secret.encode_utf16().count() > 200
        || client_id.trim_matches(js_space).is_empty()
        || secret.trim_matches(js_space).is_empty()
        || !(0..9_007_199_254_740_991).contains(&revision)
    {
        return Err(Rejected);
    }
    let ledger: Members = serde_json::from_slice(plain).map_err(|_| Rejected)?;
    let raw_version = field(&ledger, "version")?;
    let raw_revision = field(&ledger, "revision")?;
    if serde_json::from_str::<f64>(raw_version.get()).map_err(|_| Rejected)? != 1.0 {
        return Err(Rejected);
    }
    if serde_json::from_str::<f64>(raw_revision.get()).map_err(|_| Rejected)? != revision as f64 {
        return Err(Stale);
    }
    if field(&ledger, "link")?.get() != "null" {
        return Err(Rejected);
    }
    local_rows(field(&ledger, "items")?, "source", "csv", 16)?;
    local_rows(field(&ledger, "accounts")?, "type", "imported", 100)?;
    super::saved_provider::bounded_rows(field(&ledger, "transactions")?.get(), 25000)
        .ok_or(Rejected)?;
    // Existing provider records need full membership admission. The original
    // configure operation replaces this object, not its unknown config keys.
    let config = field(&ledger, "config")?;
    if config.get() != "null" {
        super::saved_provider::project(plain).map_err(|_| Rejected)?;
    } else {
        let budgets: Value =
            serde_json::from_str(field(&ledger, "budgets")?.get()).map_err(|_| Rejected)?;
        if !budgets.is_object() {
            return Err(Rejected);
        }
    }
    let config = Zeroizing::new(
        serde_json::to_vec(&Config {
            client_id: client_id.trim_matches(js_space),
            secret: secret.trim_matches(js_space),
            environment,
        })
        .map_err(|_| Rejected)?,
    );
    let next_revision = (revision + 1).to_string();
    let mut edits = [
        (span(plain, raw_revision), next_revision.as_bytes()),
        (span(plain, field(&ledger, "config")?), config.as_slice()),
    ];
    edits.sort_by_key(|edit| edit.0.start);
    let mut output = Zeroizing::new(Vec::with_capacity(plain.len() + config.len()));
    let mut offset = 0;
    for (range, replacement) in edits {
        output.extend_from_slice(&plain[offset..range.start]);
        output.extend_from_slice(replacement);
        offset = range.end;
    }
    output.extend_from_slice(&plain[offset..]);
    super::saved_provider::project(&output).map_err(|_| Rejected)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configure_rejects_oversized_transaction_array() {
        let rows = vec!["{}"; 25001].join(",");
        let raw = format!(r#"{{"version":1,"revision":2,"config":null,"link":null,"items":[],"accounts":[],"transactions":[{rows}],"budgets":{{}}}}"#);
        assert!(configure_postimage(raw.as_bytes(), 2, "id", "secret", "sandbox").is_err());
    }
    #[test]
    fn configure_replaces_only_config_and_revision_and_preserves_opaque_fields() {
        let raw = br#"{"version":1,"revision":2,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{},"other":{"x":"\ud800"}}"#;
        let result =
            configure_postimage(raw, 2, "  synthetic-id  ", " synthetic-secret ", "sandbox")
                .unwrap();
        let expected = std::str::from_utf8(raw).unwrap().replace("\"revision\":2", "\"revision\":3").replace("\"config\":null", "\"config\":{\"clientId\":\"synthetic-id\",\"secret\":\"synthetic-secret\",\"environment\":\"sandbox\"}");
        assert_eq!(&*result, expected.as_bytes());
        assert!(configure_postimage(raw, 1, "a", "b", "sandbox").is_err());
        assert!(configure_postimage(raw, 2, " ", "b", "sandbox").is_err());
        let linked = std::str::from_utf8(raw)
            .unwrap()
            .replace("\"link\":null", "\"link\":{}");
        assert!(configure_postimage(linked.as_bytes(), 2, "a", "b", "sandbox").is_err());
        let configured = std::str::from_utf8(raw).unwrap().replace("\"config\":null", "\"config\":{\"clientId\":\"old-id\",\"secret\":\"old-secret\",\"environment\":\"sandbox\"}");
        let changed = configure_postimage(
            configured.as_bytes(),
            2,
            "new-id",
            "new-secret",
            "production",
        )
        .unwrap();
        let changed = std::str::from_utf8(&changed).unwrap();
        assert!(changed.contains("\"environment\":\"production\""));
        assert!(!changed.contains("old-secret"));
    }
}

impl super::OrdinaryFinanceOwner {
    pub(super) fn configure_provider(
        &mut self,
        basis: &mut super::provider_reader::Basis,
        revision: i64,
        client_id: &str,
        secret: &str,
        environment: &str,
    ) -> Result<Value, FinancePublicationError> {
        let (plain, cipher) = self.read_admitted(basis)?;
        let next = configure_postimage(&plain, revision, client_id, secret, environment)?;
        let next_revision = revision.checked_add(1).ok_or(Rejected)?;
        self.publish_provider_edit(basis, cipher, next, next_revision)?;
        Ok(
            serde_json::json!({"revision":next_revision,"configured":true,"environment":environment}),
        )
    }

    pub(super) fn configure_from_local(
        &mut self,
        revision: i64,
        client_id: &str,
        secret: &str,
        environment: &str,
    ) -> Result<(super::provider_reader::Basis, Value), FinancePublicationError> {
        use sha2::{Digest, Sha256};
        let current = self.cold_state(None)?;
        if current["revision"].as_i64() != Some(revision) {
            return Err(Stale);
        }
        let expected = self.cold_state.as_ref().ok_or(Stale)?.cipher;
        let (digest, cipher_hash) = self.publish_edit(expected, |plain| {
            let next = configure_postimage(plain, revision, client_id, secret, environment)?;
            let digest: [u8; 32] = Sha256::digest(&*next).into();
            Ok((next, digest))
        })?;
        let next_revision = revision.checked_add(1).ok_or(Rejected)?;
        let basis = self.confirm_provider_postimage(&cipher_hash, digest, next_revision)?;
        self.cold_state = None;
        Ok((
            basis,
            serde_json::json!({"revision":next_revision,"configured":true,"environment":environment}),
        ))
    }
}

/// Review only exact known local CSV records without active provider sessions.
/// A configured provider record with unknown fields fails closed before clear.
pub(super) fn clear_inventory(
    plain: &[u8],
    revision: i64,
) -> Result<Value, FinancePublicationError> {
    let saved = super::saved_provider::project(plain).map_err(|_| Rejected)?;
    if saved.revision() != revision {
        return Err(Stale);
    }
    let top: Members = serde_json::from_slice(plain).map_err(|_| Rejected)?;
    if field(&top, "link")?.get() != "null" {
        return Err(Rejected);
    }
    let config: Members =
        serde_json::from_str(field(&top, "config")?.get()).map_err(|_| Rejected)?;
    if !super::remove::exact_record(&config, &["clientId", "secret", "environment"]) {
        return Err(Rejected);
    }
    super::source_inventory::project(Some(plain), true).ok_or(Rejected)
}

impl super::OrdinaryFinanceOwner {
    /// Caller must consume and validate its one-use clear review before calling.
    pub(super) fn clear_provider(
        &mut self,
        basis: &super::provider_reader::Basis,
        params: &Value,
    ) -> Result<Value, FinancePublicationError> {
        use sha2::{Digest, Sha256};
        let revision = params["revision"].as_i64().ok_or(Rejected)?;
        let (plain, expected_cipher) = self.read_admitted(basis)?;
        let inventory = clear_inventory(&plain, revision)?;
        for key in [
            "sourceCount",
            "accountCount",
            "transactionCount",
            "budgetCount",
        ] {
            if params[key] != inventory["counts"][key] {
                return Err(Stale);
            }
        }
        let top: Members = serde_json::from_slice(&plain).map_err(|_| Rejected)?;
        let range = span(&plain, field(&top, "config")?);
        let mut local = Zeroizing::new(Vec::with_capacity(plain.len()));
        local.extend_from_slice(&plain[..range.start]);
        local.extend_from_slice(b"null");
        local.extend_from_slice(&plain[range.end..]);
        let (next, mut receipt) = super::remove::postimage(&local, params, None)?;
        let next_digest: [u8; 32] = Sha256::digest(&*next).into();
        let (_, hash) = self.publish_edit(Some(expected_cipher), |_| Ok((next, ())))?;
        receipt["sha256"] = serde_json::json!(hash);
        self.confirm_direct_publication(&receipt, |reopened, current| {
            if <[u8; 32]>::from(Sha256::digest(reopened)) != next_digest
                || current["revision"] != receipt["revision"] { return None; }
            let after = super::source_inventory::project(Some(reopened), true)?;
            if after["client"] == inventory["client"] || ["sourceCount", "accountCount", "transactionCount", "budgetCount"].iter().any(|key| after["counts"][*key] != 0) { return None; }
            Some(serde_json::json!({"revision":receipt["revision"],"selection":"all-local-csv-finance","reviewId":params["reviewId"],"cleared":inventory["counts"],"sourceCount":0,"accountCount":0,"transactionCount":0,"budgetCount":0}))
        })
    }
}

#[cfg(test)]
mod clear_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn clear_review_rejects_linked_unknown_or_extra_records() {
        let base = json!({"version":1,"revision":4,"clientUserId":"synthetic-client","config":{"clientId":"synthetic-id","secret":"synthetic-secret","environment":"sandbox"},"items":[],"accounts":[],"transactions":[],"budgets":{},"link":null});
        let encode = |v: &Value| serde_json::to_vec(v).unwrap();
        assert_eq!(
            clear_inventory(&encode(&base), 4).unwrap()["counts"]["budgetCount"],
            0
        );
        let mut unknown = base.clone();
        unknown["config"]["opaque"] = json!(true);
        assert!(clear_inventory(&encode(&unknown), 4).is_err());
        let mut pending = base.clone();
        pending["link"] = json!({"token":"synthetic","url":"synthetic","expiresAt":"synthetic","itemId":null,"done":[],"exchanging":false});
        assert!(clear_inventory(&encode(&pending), 4).is_err());
        let mut linked = base.clone();
        linked["items"] = json!([{"id":"bank","source":"plaid","institution":"Bank","status":"connected","lastSync":null,"error":null}]);
        assert!(clear_inventory(&encode(&linked), 4).is_err());
        assert!(clear_inventory(&encode(&base), 5).is_err());
    }
}
