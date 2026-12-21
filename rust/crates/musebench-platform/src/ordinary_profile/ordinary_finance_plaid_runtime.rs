use super::{provider_reader::Basis, FinancePublicationError, OrdinaryFinanceOwner};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

#[derive(Debug)]
pub struct PlaidError {
    pub(super) code: String,
    description: &'static str,
}
impl PlaidError {
    pub(super) fn local(description: &'static str) -> Self {
        Self {
            code: "LOCAL".into(),
            description,
        }
    }
    pub(super) fn invalid() -> Self {
        Self {
            code: "INTEGRITY".into(),
            description: "This Finance record or provider response could not be processed safely.",
        }
    }
    pub(super) fn stale() -> Self {
        Self {
            code: "STALE".into(),
            description: "The saved Finance record changed. Refresh and review it again.",
        }
    }
    pub(super) fn response_limit() -> Self {
        Self { code: "RESPONSE_LIMIT".into(), description: "Plaid returned more than the supported 8 MiB response limit. This bank update was not applied." }
    }
    pub(super) fn uncertain() -> Self {
        Self{code:"UNKNOWN".into(),description:"The request outcome could not be confirmed. Check your Plaid dashboard before continuing."}
    }
    pub(super) fn provider(code: &str) -> Self {
        let description = match code {
            "ITEM_LOGIN_REQUIRED" => "Your bank needs you to sign in again.",
            "INVALID_CREDENTIALS" => {
                "Plaid credentials were rejected. Check your local connection setup."
            }
            "INVALID_LINK_TOKEN" => "This link session expired. Start linking again.",
            "PRODUCT_NOT_READY" => {
                "Your bank is still preparing transactions. Try Sync again shortly."
            }
            "RATE_LIMIT_EXCEEDED" => "Plaid requested a pause. Try again later.",
            "INSTITUTION_DOWN" => "Your institution is temporarily unavailable.",
            "ITEM_NOT_FOUND" => "This bank connection is no longer available. Reconnect it.",
            _ => "Plaid could not complete the request. Try again or check your Plaid dashboard.",
        };
        Self {
            code: code.into(),
            description,
        }
    }
    pub fn message(&self) -> &'static str {
        self.description
    }
    pub fn unknown(&self) -> bool {
        self.code == "UNKNOWN" || self.needs_reopen()
    }
    pub fn needs_reopen(&self) -> bool {
        self.code == "PUBLICATION_UNKNOWN"
    }
    fn after_remote_change(self) -> Self {
        if self.needs_reopen() {
            self
        } else {
            Self{code:"PUBLICATION_UNKNOWN".into(),description:"Plaid may have completed the request. Reopen MuseBench and check the saved Finance record and your Plaid dashboard."}
        }
    }
    pub(super) fn integrity(&self) -> bool {
        matches!(
            self.code.as_str(),
            "INTEGRITY" | "STALE" | "UNKNOWN" | "PUBLICATION_UNKNOWN"
        )
    }
}
impl From<FinancePublicationError> for PlaidError {
    fn from(e: FinancePublicationError) -> Self {
        match e {
            FinancePublicationError::Unknown => Self{code:"PUBLICATION_UNKNOWN".into(),description:"The saved Finance change could not be confirmed. Reopen MuseBench to inspect the record."},
            FinancePublicationError::Stale => Self::stale(),
            FinancePublicationError::Rejected => Self::invalid(),
        }
    }
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) enum PlaidEndpoint {
    LinkCreate,
    LinkGet,
    Exchange,
    AccountsGet,
    TransactionsSync,
    Remove,
}
impl PlaidEndpoint {
    pub(super) fn path(self) -> &'static str {
        match self {
            Self::LinkCreate => "/link/token/create",
            Self::LinkGet => "/link/token/get",
            Self::Exchange => "/item/public_token/exchange",
            Self::AccountsGet => "/accounts/get",
            Self::TransactionsSync => "/transactions/sync",
            Self::Remove => "/item/remove",
        }
    }
}
pub(super) enum Transport {
    FixedHttps(fn() -> String),
    #[cfg(test)]
    Loopback(u16),
}
pub(super) struct ProviderSession<'a> {
    owner: &'a mut OrdinaryFinanceOwner,
    basis: &'a mut Basis,
    transport: Transport,
    environment: String,
    client: Zeroizing<String>,
    secret: Zeroizing<String>,
    at: &'a str,
    deadline: Instant,
}
impl<'a> ProviderSession<'a> {
    pub(super) fn open(
        owner: &'a mut OrdinaryFinanceOwner,
        basis: &'a mut Basis,
        transport: Transport,
        at: &'a str,
    ) -> Result<Self, PlaidError> {
        let (raw, _) = owner.read_admitted(basis)?;
        let value = super::plaid_ledger::snapshot(&raw)?;
        let config = &value["config"];
        let read = |key: &str| {
            config[key]
                .as_str()
                .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
                .map(|s| Zeroizing::new(s.to_owned()))
                .ok_or_else(PlaidError::invalid)
        };
        Ok(Self {
            client: read("clientId")?,
            secret: read("secret")?,
            environment: config["environment"]
                .as_str()
                .ok_or_else(PlaidError::invalid)?
                .into(),
            owner,
            basis,
            transport,
            at,
            deadline: Instant::now() + Duration::from_secs(300),
        })
    }
    pub(super) fn now(&self) -> String {
        match self.transport {
            Transport::FixedHttps(clock) => clock(),
            #[cfg(test)]
            Transport::Loopback(_) => self.at.to_owned(),
        }
    }
    pub(super) fn snapshot(&mut self) -> Result<Value, PlaidError> {
        let (plain, _) = self.owner.read_admitted(self.basis)?;
        super::plaid_ledger::snapshot(&plain)
    }
    pub(super) fn call(&self, endpoint: PlaidEndpoint, p: Value) -> Result<Value, PlaidError> {
        let cipher = self
            .owner
            .current_ciphertext()?
            .ok_or_else(PlaidError::stale)?;
        if <[u8; 32]>::from(Sha256::digest(&*cipher)) != self.basis.cipher {
            return Err(PlaidError::stale());
        }
        let end = self.deadline.min(Instant::now() + Duration::from_secs(30));
        if end <= Instant::now() {
            return Err(normalize_call_error(endpoint, PlaidError::uncertain()));
        }
        match self.transport {
            Transport::FixedHttps(_) => super::plaid_http::call(
                &self.environment,
                &self.client,
                &self.secret,
                endpoint,
                p,
                end,
            ),
            #[cfg(test)]
            Transport::Loopback(port) => {
                super::plaid_http::call_loopback(port, &self.client, &self.secret, endpoint, p, end)
            }
        }
        .map_err(|error| normalize_call_error(endpoint, error))
    }
    pub(super) fn save(&mut self, next: Value) -> Result<(), PlaidError> {
        for (field, limit) in [("items", 16), ("accounts", 100), ("transactions", 25_000)] {
            let rows = next[field].as_array().ok_or_else(PlaidError::invalid)?;
            if rows.len() > limit {
                return Err(PlaidError::local(
                    "Finance storage limit reached (16 institutions, 100 accounts, or 25,000 transactions).",
                ));
            }
        }
        let (plain, expected) = self.owner.read_admitted(self.basis)?;
        let (bytes, revision) = super::plaid_ledger::postimage(&plain, next)?;
        self.owner
            .publish_provider_edit(self.basis, expected, bytes, revision)?;
        Ok(())
    }
}

// Read requests cannot mutate the provider. Apply the same classification
// whether their deadline expires before transport or transport itself fails.
pub(super) fn normalize_call_error(endpoint: PlaidEndpoint, error: PlaidError) -> PlaidError {
    let read_only = matches!(endpoint, PlaidEndpoint::AccountsGet | PlaidEndpoint::TransactionsSync | PlaidEndpoint::LinkGet);
    if error.code == "RESPONSE_LIMIT" && !read_only {
        return PlaidError::uncertain();
    }
    if error.code == "UNKNOWN" && matches!(endpoint,
        PlaidEndpoint::AccountsGet | PlaidEndpoint::TransactionsSync | PlaidEndpoint::LinkGet) {
        PlaidError::local("Could not reach Plaid. Check your connection.")
    } else {
        error
    }
}

#[cfg(test)]
mod deadline_classification_tests {
    use super::*;
    #[test]
    fn preflight_timeout_respects_endpoint_side_effects() {
        for endpoint in [PlaidEndpoint::AccountsGet, PlaidEndpoint::TransactionsSync, PlaidEndpoint::LinkGet] {
            assert!(!normalize_call_error(endpoint, PlaidError::uncertain()).unknown());
        }
        for endpoint in [PlaidEndpoint::LinkCreate, PlaidEndpoint::Exchange, PlaidEndpoint::Remove] {
            assert!(normalize_call_error(endpoint, PlaidError::uncertain()).unknown());
        }
        assert_eq!(normalize_call_error(PlaidEndpoint::AccountsGet, PlaidError::stale()).code, "STALE");
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum FinanceBankAction {
    Connect,
    Reconnect(String),
    Finish,
    Dismiss,
    SyncAll,
    SyncItem(String),
    Disconnect(String),
}
#[derive(Clone, PartialEq, Eq)]
pub struct FinanceBankReview {
    id: String,
    revision: i64,
    action: FinanceBankAction,
    environment: String,
    description: String,
    cipher: [u8; 32],
}
impl FinanceBankReview {
    pub fn description(&self) -> &str {
        &self.description
    }
    pub fn environment(&self) -> &str {
        &self.environment
    }
}
pub struct FinanceBankResult {
    pub revision: i64,
    hosted: Option<Zeroizing<String>>,
}
impl FinanceBankResult {
    pub fn hosted_url(&self) -> Option<&str> {
        self.hosted.as_ref().map(|v| v.as_str())
    }
}
fn bank<'a>(v: &'a Value, id: &str) -> Result<&'a Value, PlaidError> {
    v["items"]
        .as_array()
        .ok_or_else(PlaidError::invalid)?
        .iter()
        .find(|i| i["source"] == "plaid" && i["id"] == id)
        .ok_or_else(|| PlaidError::local("Choose a saved bank connection."))
}
fn banks(v: &Value) -> Result<Vec<String>, PlaidError> {
    v["items"]
        .as_array()
        .ok_or_else(PlaidError::invalid)?
        .iter()
        .filter(|i| i["source"] == "plaid")
        .map(|i| {
            i["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(PlaidError::invalid)
        })
        .collect()
}
pub(super) fn review(
    owner: &mut OrdinaryFinanceOwner,
    basis: &Basis,
    revision: i64,
    action: FinanceBankAction,
) -> Result<FinanceBankReview, PlaidError> {
    let (plain, cipher) = owner.read_admitted(basis)?;
    let projected = super::saved_provider::project(&plain).map_err(|_|PlaidError::invalid())?;
    let data = projected.calculation_ledger();
    if projected.revision() != revision {
        return Err(PlaidError::stale());
    }
    let link_pending = projected.link_pending();
    let desc = match &action {
        FinanceBankAction::Connect | FinanceBankAction::Reconnect(_) => {
            if link_pending {
                return Err(PlaidError::local(
                    "Finish or dismiss the existing link session first.",
                ));
            }
            if let FinanceBankAction::Reconnect(id) = &action {
                format!(
                    "Open Plaid to reconnect {}.",
                    bank(&data, id)?["institution"]
                        .as_str()
                        .unwrap_or("this bank")
                )
            } else {
                if data["items"]
                    .as_array()
                    .ok_or_else(PlaidError::invalid)?
                    .len()
                    >= 16
                {
                    return Err(PlaidError::local("At most 16 institutions can be saved."));
                }
                "Open Plaid in your browser to connect a bank and request its transactions.".into()
            }
        }
        FinanceBankAction::Finish => {
            if !link_pending || projected.link_uncertain() {
                return Err(PlaidError::local(
                    "Review the saved bank link before continuing.",
                ));
            }
            "Check the current Plaid link and import completed accounts and transactions.".into()
        }
        FinanceBankAction::Dismiss => {
            if !link_pending {
                return Err(PlaidError::stale());
            }
            "Close the Plaid browser tab and revoke any completed or uncertain connection in your Plaid dashboard. Dismissing this local link does not revoke bank access.".into()
        }
        FinanceBankAction::SyncAll => {
            if banks(&data)?.is_empty() {
                return Err(PlaidError::local("Choose a linked bank."));
            }
            "Refresh balances and transactions from your linked banks.".into()
        }
        FinanceBankAction::SyncItem(id) => format!(
            "Refresh balances and transactions from {}.",
            bank(&data, id)?["institution"]
                .as_str()
                .unwrap_or("this bank")
        ),
        FinanceBankAction::Disconnect(id) => {
            if link_pending {
                return Err(PlaidError::local(
                    "Finish or dismiss the active bank link first.",
                ));
            }
            format!(
                "Revoke access to {} with Plaid, then remove its saved accounts and transactions.",
                bank(&data, id)?["institution"]
                    .as_str()
                    .unwrap_or("this bank")
            )
        }
    };
    Ok(FinanceBankReview {
        id: super::budget::uuid()?,
        cipher,
        revision,
        action,
        environment: projected.environment().into(),
        description: desc,
    })
}
fn secure_url(v: &Value) -> Result<Zeroizing<String>, PlaidError> {
    let text = v
        .as_str()
        .filter(|s| s.len() <= 8192)
        .ok_or_else(PlaidError::invalid)?;
    let url = url::Url::parse(text).map_err(|_| PlaidError::invalid())?;
    if url.scheme() != "https"
        || url.host_str() != Some("secure.plaid.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(PlaidError::invalid());
    }
    Ok(Zeroizing::new(url.to_string()))
}
pub(super) fn usable_expiration(v: &Value) -> bool {
    let Some(s) = v.as_str() else {
        return false;
    };
    // Hosted Link emits RFC 3339 timestamps. Use the original date validator
    // for the day; decline a noncanonical provider response before opening it.
    let b = s.as_bytes();
    if !s.is_ascii()
        || !(20..=40).contains(&s.len())
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || !b[11..13]
            .iter()
            .chain(&b[14..16])
            .chain(&b[17..19])
            .all(u8::is_ascii_digit)
        || &s[11..13] > "23"
        || &s[14..16] > "59"
        || &s[17..19] > "59"
        || musebench_core::finance::date::finance_date(&json!(&s[..10])).is_err()
    {
        return false;
    }
    let tail = &s[19..];
    let zone = if let Some(millis) = tail.strip_prefix('.') {
        let n = millis.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return false;
        }
        &millis[n..]
    } else {
        tail
    };
    zone == "Z"
        || (zone.len() == 6
            && matches!(zone.as_bytes()[0], b'+' | b'-')
            && &zone[3..4] == ":"
            && zone[1..3]
                .bytes()
                .chain(zone[4..6].bytes())
                .all(|n| n.is_ascii_digit())
            && &zone[1..3] <= "23"
            && &zone[4..6] <= "59")
}
fn linked_sessions(data: &Value) -> Result<&[Value], PlaidError> {
    if data["link_sessions"].is_null() {
        Ok(&[])
    } else {
        data["link_sessions"]
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(PlaidError::invalid)
    }
}
fn initial_link(
    s: &mut ProviderSession<'_>,
    mut d: Value,
    id: Option<&str>,
) -> Result<Zeroizing<String>, PlaidError> {
    let user = d["clientUserId"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(PlaidError::invalid)?;
    let mut params = json!({"user":{"client_user_id":user},"client_name":"MuseBench","language":"en","country_codes":["US"],"hosted_link":{"url_lifetime_seconds":1800}});
    if let Some(id) = id {
        params["access_token"] = json!(bank(&d, id)?["accessToken"]
            .as_str()
            .ok_or_else(PlaidError::invalid)?);
    } else {
        params["products"] = json!(["transactions"]);
        params["transactions"] = json!({"days_requested":730});
    }
    let response = s.call(PlaidEndpoint::LinkCreate, params)?;
    let url = secure_url(&response["hosted_link_url"])?;
    let token = response["link_token"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(PlaidError::invalid)?;
    if !usable_expiration(&response["expiration"]) {
        return Err(PlaidError::invalid());
    }
    d["link"] = json!({"token":token,"url":url.as_str(),"expiresAt":response["expiration"],"itemId":id,"done":[],"exchanging":false});
    s.save(d).map_err(PlaidError::after_remote_change)?;
    Ok(url)
}
fn finish(s: &mut ProviderSession<'_>, mut d: Value) -> Result<(), PlaidError> {
    let link = &d["link"];
    if link.is_null() || link["exchanging"] == true {
        return Err(PlaidError::stale());
    }
    let result = s.call(
        PlaidEndpoint::LinkGet,
        json!({"link_token":link["token"].as_str().ok_or_else(PlaidError::invalid)?}),
    )?;
    let sessions = linked_sessions(&result)?;
    if let Some(id) = link["itemId"].as_str() {
        let id = id.to_owned();
        if !sessions.iter().any(|v| {
            v["finished_at"].as_str().is_some_and(|x| !x.is_empty())
                && (v["results"]["item_add_results"]
                    .as_array()
                    .is_some_and(|r| !r.is_empty())
                    || (!v["on_success"].is_null() && v["on_success"] != false)
                    || v["events"]
                        .as_array()
                        .is_some_and(|r| r.iter().any(|e| e["event_name"] == "HANDOFF")))
        }) {
            return Err(PlaidError::local(
                "Finish signing in in your browser, then check again.",
            ));
        }
        d["link"] = Value::Null;
        s.save(d)?;
        return super::plaid_sync::sync(s, &[id]);
    }
    let mut found = false;
    for v in sessions {
        let Some(rows) = v["results"]["item_add_results"].as_array() else {
            continue;
        };
        for r in rows {
            let Some(public) = r["public_token"]
                .as_str()
                .filter(|x| x.encode_utf16().count() < 1000)
            else {
                continue;
            };
            found = true;
            let key = format!("{:x}", Sha256::digest(public.as_bytes()));
            if d["link"]["done"]
                .as_array()
                .ok_or_else(PlaidError::invalid)?
                .iter()
                .any(|x| x == &key)
            {
                continue;
            }
            let mut name = String::new();
            let mut units = 0;
            for c in r["institution"]["name"]
                .as_str()
                .unwrap_or("Linked bank")
                .chars()
            {
                units += c.len_utf16();
                if units > 180 {
                    if units == 181 && c.len_utf16() == 2 {
                        return Err(PlaidError::invalid());
                    }
                    break;
                }
                name.push(if c < ' ' || c == '\u{7f}' { ' ' } else { c });
            }
            d["link"]["exchanging"] = json!(true);
            s.save(d)?;
            let response = s
                .call(PlaidEndpoint::Exchange, json!({"public_token":public}))
                .map_err(|_| PlaidError::uncertain())?;
            let id = response["item_id"]
                .as_str()
                .filter(|x| {
                    !x.is_empty() && x.encode_utf16().count() <= 250 && !x.chars().any(|c| c < ' ')
                })
                .ok_or_else(PlaidError::uncertain)?;
            let token = response["access_token"]
                .as_str()
                .filter(|x| !x.is_empty() && x.encode_utf16().count() <= 1000)
                .ok_or_else(PlaidError::uncertain)?;
            d = s.snapshot().map_err(PlaidError::after_remote_change)?;
            let items = d["items"]
                .as_array_mut()
                .ok_or_else(PlaidError::uncertain)?;
            if !items.iter().any(|v| v["id"] == id) {
                items.push(json!({"id":id,"source":"plaid","institution":name.trim(),"accessToken":token,"cursor":"","status":"syncing","lastSync":null,"error":null}));
            }
            d["link"]["exchanging"] = json!(false);
            d["link"]["done"]
                .as_array_mut()
                .ok_or_else(PlaidError::uncertain)?
                .push(json!(key));
            s.save(d).map_err(PlaidError::after_remote_change)?;
            d = s.snapshot()?;
        }
    }
    if !found {
        return Err(PlaidError::local(
            "No completed bank connection yet. Finish in your browser, then check again.",
        ));
    }
    d["link"] = Value::Null;
    let syncing = d["items"]
        .as_array()
        .ok_or_else(PlaidError::invalid)?
        .iter()
        .filter(|i| i["source"] == "plaid" && i["status"] == "syncing")
        .map(|i| {
            i["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(PlaidError::invalid)
        })
        .collect::<Result<Vec<_>, _>>()?;
    s.save(d)?;
    super::plaid_sync::sync(s, &syncing)
}
pub(super) fn run(
    owner: &mut OrdinaryFinanceOwner,
    basis: &mut Basis,
    review: &FinanceBankReview,
    at: &str,
    transport: Transport,
) -> Result<FinanceBankResult, PlaidError> {
    if basis.cipher != review.cipher {
        return Err(PlaidError::stale());
    }
    if review.action == FinanceBankAction::Dismiss {
        let (plain,cipher)=owner.read_admitted(basis)?;
        let (next,revision)=super::plaid_ledger::dismiss_link(&plain,review.revision)?;
        owner.publish_provider_edit(basis,cipher,next,revision)?;
        return Ok(FinanceBankResult{revision,hosted:None});
    }
    let mut s = ProviderSession::open(owner, basis, transport, at)?;
    let mut d = s.snapshot()?;
    if d["revision"] != review.revision || s.environment != review.environment {
        return Err(PlaidError::stale());
    }
    let mut hosted = None;
    match &review.action {
        FinanceBankAction::Connect => hosted = Some(initial_link(&mut s, d, None)?),
        FinanceBankAction::Reconnect(id) => hosted = Some(initial_link(&mut s, d, Some(id))?),
        FinanceBankAction::Finish => finish(&mut s, d)?,
        FinanceBankAction::Dismiss => unreachable!("local dismissal completed before opening the provider"),
        FinanceBankAction::SyncAll => super::plaid_sync::sync(&mut s, &banks(&d)?)?,
        FinanceBankAction::SyncItem(id) => {
            super::plaid_sync::sync(&mut s, std::slice::from_ref(id))?
        }
        FinanceBankAction::Disconnect(id) => {
            if !d["link"].is_null() {
                return Err(PlaidError::stale());
            }
            match s.call(PlaidEndpoint::Remove,json!({"access_token":bank(&d,id)?["accessToken"].as_str().ok_or_else(PlaidError::invalid)?})){
                Ok(_)=>(),Err(e) if e.code=="ITEM_NOT_FOUND"=>(),Err(e)=>return Err(e),
            }
            for (key, field) in [
                ("items", "id"),
                ("accounts", "itemId"),
                ("transactions", "itemId"),
            ] {
                d[key]
                    .as_array_mut()
                    .ok_or_else(PlaidError::uncertain)?
                    .retain(|r| r[field] != id.as_str());
            }
            s.save(d).map_err(PlaidError::after_remote_change)?;
        }
    }
    let revision = s.snapshot()?["revision"]
        .as_i64()
        .ok_or_else(PlaidError::invalid)?;
    Ok(FinanceBankResult { revision, hosted })
}
