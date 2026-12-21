use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct PinAuthority {
    epoch: u64,
    // The native controller executes account.read on a generation-bound document.
    account_reads: BTreeMap<String, String>,
    document_owners: BTreeMap<String, String>,
    shown_owner: Option<String>,
    shown_rows: BTreeSet<String>,
    actions: BTreeMap<String, (String, String, String, bool)>,
    namespace: Option<String>,
    last_serial: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_personal_pin_requires_native_account_observation_and_a_visible_user_action() {
        let mut state = PinAuthority::default();
        let account = format!("meta:{:x}", Sha256::digest("fixture_alpha"));
        let read = json!({"kind":"personal.view.request","requestId":"reader","method":"catalog","params":{
            "operation":"account.read","binding":{"viewId":"view-a","origin":"https://www.meta.ai","accountGeneration":0}
        }});
        let reply = json!({"kind":"personal.view.response","requestId":"reader","result":{"status":"ready","handle":"Fixture_Alpha"}});
        state.from_window(&reply);
        assert!(state.document_owners.is_empty());
        state.from_source(&read);
        state.from_window(&reply);
        assert_eq!(state.document_owners.get("view-a"), Some(&account));
        let command = json!({"kind":"personal.native.request","requestId":"personal-1-3","method":"command","params":{
            "context":{"actionId":"click"},"input":{"type":"metaChats","action":"pin","id":"row","pinned":true}
        }});
        state.from_window(&command);
        assert!(state.actions.is_empty());
        state.from_source(&json!({"kind":"personal.native.response","method":"snapshot","result":{"accountGeneration":0,
            "profile":{"accountId":account},"metaChats":{"items":[{"id":"row"}]}}}));
        state.from_window(&command);
        assert_eq!(state.actions["click"].1, account);
        state.from_window(
            &json!({"kind":"personal.view.event","viewId":"view-a","event":"sourceChanged"}),
        );
        assert!(state.document_owners.is_empty());
        state.from_source(&json!({"kind":"personal.native.response","requestId":"personal-1-3","method":"command"}));
        assert!(state.actions.is_empty());
        state.from_source(&read);
        state.from_source(&json!({"kind":"personal.view.request","method":"accountGeneration","params":{"accountGeneration":1}}));
        state.from_window(&reply);
        assert!(state.document_owners.is_empty());
    }
}
fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or("")
}
impl PinAuthority {
    fn forget_view(&mut self, view: &str) {
        self.document_owners.remove(view);
        self.account_reads.retain(|_, v| v != view);
    }
    fn clear_account(&mut self) {
        self.document_owners.clear();
        self.account_reads.clear();
        self.actions.clear();
        self.shown_owner = None;
        self.shown_rows.clear();
    }
    pub(super) fn from_source(&mut self, value: &Value) {
        let method = text(value, "method");
        let id = text(value, "requestId");
        let params = &value["params"];
        if value["kind"] == "personal.view.request" {
            match method {
                "accountGeneration" => {
                    if let Some(epoch) = params["accountGeneration"].as_u64() {
                        if epoch != self.epoch {
                            self.clear_account();
                            self.epoch = epoch;
                        }
                    }
                }
                "catalog"
                    if params["operation"] == "account.read" && self.account_reads.len() < 32 =>
                {
                    let b = &params["binding"];
                    if b["accountGeneration"] == self.epoch
                        && matches!(
                            b["origin"].as_str(),
                            Some("https://www.meta.ai" | "https://meta.ai")
                        )
                    {
                        self.account_reads
                            .insert(id.to_owned(), text(b, "viewId").to_owned());
                    }
                }
                "close" => self.forget_view(text(params, "viewId")),
                _ => {}
            }
        } else if value["kind"] == "personal.native.response" {
            self.actions.retain(|_, (request, _, _, _)| request != id);
            let s = &value["result"];
            if s.get("metaChats").is_some() && s["accountGeneration"] == self.epoch {
                self.shown_owner = s["profile"]["accountId"].as_str().map(String::from);
                self.shown_rows = s["metaChats"]["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(500)
                    .filter_map(|r| r["id"].as_str().map(String::from))
                    .collect();
            }
        }
    }
    pub(super) fn from_window(&mut self, value: &Value) {
        let kind = text(value, "kind");
        if kind == "personal.view.event"
            && matches!(
                value["event"].as_str(),
                Some("navigationStarting" | "sourceChanged" | "closed")
            )
        {
            self.forget_view(text(value, "viewId"));
        }
        let id = text(value, "requestId");
        if kind == "personal.view.response" {
            if let Some(view) = self.account_reads.remove(id) {
                self.document_owners.remove(&view);
                let account = &value["result"];
                let handle = text(account, "handle");
                if account["status"] == "ready"
                    && !handle.is_empty()
                    && handle.len() <= 100
                    && handle
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                {
                    let owner = format!("meta:{:x}", Sha256::digest(handle.to_ascii_lowercase()));
                    if self.document_owners.values().any(|seen| seen != &owner)
                        || self.shown_owner.as_ref().is_some_and(|seen| seen != &owner)
                    {
                        self.clear_account();
                    }
                    self.document_owners.insert(view, owner);
                } else {
                    self.clear_account();
                }
            }
        }
        if kind != "personal.native.request" {
            return;
        }
        let params = &value["params"];
        if value["method"] == "fixture" && self.namespace.is_none() {
            self.namespace = id.split('-').nth(1).map(str::to_owned);
            return;
        }
        if value["method"] == "close" {
            self.clear_account();
            return;
        }
        let input = &params["input"];
        if value["method"] == "command"
            && input["type"] == "metaChats"
            && input["action"] == "pin"
            && self.actions.len() < 32
        {
            let row = text(input, "id");
            if let (Some(owner), Some(pinned)) = (&self.shown_owner, input["pinned"].as_bool()) {
                if self.shown_rows.contains(row) {
                    self.actions.insert(
                        text(&params["context"], "actionId").to_owned(),
                        (id.to_owned(), owner.clone(), row.to_owned(), pinned),
                    );
                }
            }
        }
    }
    pub(super) fn apply(
        &mut self,
        v: &Value,
        generation: &str,
        resources: &OrdinaryPersonalResources,
    ) -> Result<Value, HostError> {
        let id = text(v, "requestId");
        let prefix = format!(
            "personal-pins-{}-",
            self.namespace.as_deref().ok_or(HostError::UnknownOutcome)?
        );
        let serial = id
            .strip_prefix(&prefix)
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(HostError::UnknownOutcome)?;
        if v.as_object().map(|o| o.len()) != Some(5)
            || v["protocol"] != 1
            || v["generation"] != generation
            || serial != self.last_serial + 1
            || serial > 100_000
        {
            return Err(HostError::UnknownOutcome);
        }
        self.last_serial = serial;
        let params = &v["params"];
        let owner = text(params, "owner");
        if !self.document_owners.values().any(|s| s == owner) {
            return Ok(Value::Null);
        }
        match text(params, "operation") {
            "read" if params.as_object().map(|o| o.len()) == Some(2) => {
                Ok(resources.read_pin_rows(owner).unwrap_or(Value::Null))
            }
            "set" if params.as_object().map(|o| o.len()) == Some(7) => {
                let Some((_, grant_owner, grant_id, pinned)) =
                    self.actions.remove(text(params, "actionId"))
                else {
                    return Ok(Value::Null);
                };
                if grant_owner != owner
                    || params["id"] != grant_id
                    || params["pinned"] != pinned
                    || self.shown_owner.as_deref() != Some(owner)
                {
                    return Ok(Value::Null);
                }
                match resources.set_chat_pin(
                    owner,
                    text(params, "basis"),
                    &params["row"],
                    &grant_id,
                    pinned,
                ) {
                    Ok(()) => Ok(json!({"applied":true})),
                    Err(musebench_platform::process::ProcessError::Rejected) => Ok(Value::Null),
                    Err(_) => Err(HostError::UnknownOutcome),
                }
            }
            _ => Err(HostError::UnknownOutcome),
        }
    }
}
