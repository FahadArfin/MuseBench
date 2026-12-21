//! Pure state for a single, trusted on-demand discovery connection.
//!
//! The host verifies the current reviewed selection before each operation,
//! supplies fresh bounded tools/list replies from those exact connections, and
//! rechecks authority and cancellation immediately before submitting a call.
//! No source commands, tokens or headers are retained here.
use crate::tool_discovery::{
    bound_discovery_result, discovery_identity, discovery_result_wire_bytes, discovery_selection,
    same_discovery, supported_schema, validate_discovery_arguments,
};
use crate::work::json::{js_json_utf8_len, js_stringify, utf16_len};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const REVIEW: &str = "A trusted reviewed selection is required.";
const CLOSED: &str = "Source closed. Reconnect and review again.";
const CATALOG: &str = "Catalog exceeds 200 tools or 512 KiB, or uses unsupported pagination.";
const IDENTITY: &str = "Invalid source tool identity.";
const CALL: &str = "Invalid discovery call.";
const SEARCH: &str = "Invalid discovery search.";
const LIMIT: usize = 65_536;

pub struct DiscoveryGateway {
    sources: Vec<Source>,
    identity: Value,
    closed: bool,
}

struct Source {
    id: String,
    name: String,
    revision: String,
    enabled: Option<HashSet<String>>,
    disabled: HashSet<String>,
    searched: Option<String>,
    closed: bool,
}

fn filters(v: &Value) -> Result<HashSet<String>, &'static str> {
    v.as_array()
        .filter(|a| a.len() <= 200)
        .ok_or(REVIEW)?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| utf16_len(s) <= 16384 && !s.bytes().any(|b| b.is_ascii_control()))
                .map(str::to_owned)
                .ok_or(REVIEW)
        })
        .collect()
}

impl Source {
    fn reviewed(row: &Value) -> Result<Self, &'static str> {
        let name = row["name"].as_str().ok_or(REVIEW)?;
        let id = row["id"].as_str().ok_or(REVIEW)?;
        if id.strip_prefix("global:") != Some(name) {
            return Err(REVIEW);
        }
        let revision = row["revision"].as_str().ok_or(REVIEW)?;
        Ok(Self {
            id: id.to_owned(),
            name: name.to_owned(),
            revision: revision.to_owned(),
            enabled: match row.get("enabledTools") {
                None | Some(Value::Null) => None,
                Some(v) => Some(filters(v)?),
            },
            disabled: filters(&row["disabledTools"])?,
            searched: None,
            closed: false,
        })
    }

    fn read(&mut self, raw: &Value) -> Result<Value, &'static str> {
        if self.closed {
            return Err(CLOSED);
        }
        let catalog = self.catalog(raw);
        if catalog.is_err() {
            self.closed = true;
            self.searched = None;
        }
        catalog
    }

    fn catalog(&self, raw: &Value) -> Result<Value, &'static str> {
        let tools = raw["tools"]
            .as_array()
            .filter(|a| a.len() <= 200)
            .ok_or(CATALOG)?;
        if raw
            .get("nextCursor")
            .is_some_and(|v| v.as_str() != Some(""))
            || js_json_utf8_len(raw).map_err(|_| CATALOG)? > 524288
        {
            return Err(CATALOG);
        }
        let mut names = HashSet::new();
        let mut visible = Vec::new();
        let mut unsupported = 0;
        for tool in tools {
            let name = tool["name"]
                .as_str()
                .filter(|s| !s.is_empty() && utf16_len(s) <= 200)
                .ok_or(IDENTITY)?;
            if !names.insert(name) {
                return Err(IDENTITY);
            }
            if self
                .enabled
                .as_ref()
                .is_some_and(|enabled| !enabled.contains(name))
                || self.disabled.contains(name)
            {
                continue;
            }
            if let Some(projected) = project(tool) {
                visible.push(projected);
            } else {
                unsupported += 1;
            }
        }
        // Include raw filtered/unsupported records and insertion order in the
        // revision, matching the original JavaScript digest exactly.
        let body =
            js_stringify(&json!({"source":self.revision,"tools":tools})).map_err(|_| CATALOG)?;
        let revision = format!("{:x}", Sha256::digest(body.as_bytes()));
        Ok(
            json!({"sourceId":self.id,"sourceName":self.name,"catalogRevision":revision,"tools":visible,"unsupported":unsupported}),
        )
    }
}

fn project(tool: &Value) -> Option<Value> {
    let is_schema = |v: &Value| v["type"] == "object" && supported_schema(v);
    if !is_schema(&tool["inputSchema"])
        || tool.get("outputSchema").is_some_and(|v| !is_schema(v))
        || tool.get("title").is_some_and(|v| !v.is_string())
        || tool.get("_meta").is_some_and(|v| !v.is_object())
        || tool.get("icons").is_some_and(|icons| {
            icons.as_array().is_none_or(|items| {
                items.iter().any(|icon| {
                    !icon["src"].is_string()
                        || icon.get("mimeType").is_some_and(|m| !m.is_string())
                        || icon.get("sizes").is_some_and(|sizes| {
                            sizes
                                .as_array()
                                .is_none_or(|sizes| sizes.iter().any(|s| !s.is_string()))
                        })
                        || icon
                            .get("theme")
                            .is_some_and(|t| !matches!(t.as_str(), Some("light" | "dark")))
                })
            })
        })
        || tool.get("execution").is_some_and(|e| {
            !e.is_object()
                || e.get("taskSupport")
                    .is_some_and(|s| !matches!(s.as_str(), Some("optional" | "forbidden")))
        })
        || tool.get("annotations").is_some_and(|a| {
            !a.is_object()
                || a.get("title").is_some_and(|v| !v.is_string())
                || [
                    "readOnlyHint",
                    "destructiveHint",
                    "idempotentHint",
                    "openWorldHint",
                ]
                .iter()
                .any(|&k| a.get(k).is_some_and(|v| !v.is_boolean()))
        })
    {
        return None;
    }
    let mut result = json!({"name":tool["name"]});
    if let Some(d) = tool.get("description") {
        let d = d.as_str().filter(|s| utf16_len(s) <= 8192)?;
        if !d.is_empty() {
            result["description"] = json!(d);
        }
    }
    result["inputSchema"] = tool["inputSchema"].clone();
    if let Some(schema) = tool.get("outputSchema") {
        result["outputSchema"] = schema.clone();
    }
    Some(result)
}

impl DiscoveryGateway {
    /// Only the host may supply reviewed source projections, never the model.
    pub fn new(reviewed_sources: &[Value]) -> Result<Self, &'static str> {
        if !(1..=4).contains(&reviewed_sources.len()) {
            return Err(REVIEW);
        }
        // Project only identifiers before admitting the reviewed definitions.
        // In particular, retain any authentication binding without its secret.
        let identities = reviewed_sources
            .iter()
            .map(|row| {
                let mut item = json!({"id":row["id"],"revision":row["revision"]});
                if let Some(auth) = row.get("authBindingRevision") {
                    item["authBindingRevision"] = auth.clone();
                }
                item
            })
            .collect::<Vec<_>>();
        let identity = discovery_identity(&json!({"sources":identities})).ok_or(REVIEW)?;
        let sources = reviewed_sources
            .iter()
            .map(Source::reviewed)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            sources,
            identity,
            closed: false,
        })
    }

    /// Compare with the host's fresh, explicitly approved selection. This
    /// does not itself prove that the current profile grants access.
    pub fn matches_review(&self, selection: &Value) -> bool {
        !self.closed
            && discovery_selection(selection).is_some_and(|v| same_discovery(&self.identity, &v))
    }

    pub fn close_source(&mut self, id: &str) {
        if let Some(s) = self.sources.iter_mut().find(|s| s.id == id) {
            s.closed = true;
            s.searched = None;
        }
    }

    pub fn close(&mut self) {
        self.closed = true;
        for s in &mut self.sources {
            s.closed = true;
            s.searched = None;
        }
    }

    pub fn validate_search(args: &Value) -> Result<&str, &'static str> {
        if args.as_object().is_none_or(|o| o.len() != 1) {
            return Err(SEARCH);
        }
        args["query"]
            .as_str()
            .filter(|s| utf16_len(s) <= 200)
            .ok_or(SEARCH)
    }

    /// One authenticated tools/list result for each reviewed source, in any order.
    pub fn search(
        &mut self,
        args: &Value,
        catalogs: &[(&str, &Value)],
    ) -> Result<Value, &'static str> {
        if self.closed {
            return Err(CLOSED);
        }
        let query = Self::validate_search(args)?.to_lowercase();
        for s in &mut self.sources {
            s.searched = None;
        }
        if catalogs.len() != self.sources.len() {
            return Err(REVIEW);
        }
        let mut rows = Vec::new();
        let mut candidates = Vec::new();
        for s in &mut self.sources {
            let (_, raw) = catalogs.iter().find(|(id, _)| *id == s.id).ok_or(REVIEW)?;
            let mut row = s.read(raw)?;
            let tools = row["tools"].take();
            row["tools"] = json!([]);
            rows.push(row);
            candidates.push(tools);
        }
        // Reserve space for every source header, including later empty rows.
        let mut result = json!({"sources":rows,"omitted":0});
        let mut matched = 0;
        let mut omitted = 0;
        for (index, tools) in candidates.into_iter().enumerate() {
            for tool in tools.as_array().ok_or(CATALOG)? {
                let text = format!(
                    "{} {} {}",
                    self.sources[index].name,
                    tool["name"].as_str().ok_or(IDENTITY)?,
                    tool["description"].as_str().unwrap_or_default()
                );
                if !query.is_empty() && !text.to_lowercase().contains(&query) {
                    continue;
                }
                if matched < 8 {
                    result["sources"][index]["tools"]
                        .as_array_mut()
                        .ok_or(CATALOG)?
                        .push(tool.clone());
                    // At most 800 tools. Allow the omitted count to grow to three digits.
                    if discovery_result_wire_bytes(&result) + 2 <= LIMIT {
                        matched += 1;
                        continue;
                    }
                    result["sources"][index]["tools"]
                        .as_array_mut()
                        .ok_or(CATALOG)?
                        .pop();
                }
                omitted += 1;
            }
        }
        result["omitted"] = json!(omitted);
        for (i, s) in self.sources.iter_mut().enumerate() {
            s.searched = result["sources"][i]["catalogRevision"]
                .as_str()
                .map(str::to_owned);
        }
        Ok(result)
    }
    fn call_index(&self, args: &Value) -> Result<usize, &'static str> {
        if self.closed {
            return Err(CLOSED);
        }
        if args.as_object().is_none_or(|o| o.len() != 4)
            || !args["arguments"].is_object()
            || !args["tool"].is_string()
            || !args["catalogRevision"].is_string()
        {
            return Err(CALL);
        }
        let id = args["sourceId"].as_str().ok_or(CALL)?;
        if js_json_utf8_len(&args["arguments"]).map_err(|_| CALL)? > LIMIT {
            return Err("Tool arguments exceed the encoded 64 KiB limit.");
        }
        let index = self
            .sources
            .iter()
            .position(|s| s.id == id)
            .ok_or("Source was not reviewed for this connection.")?;
        let source = &self.sources[index];
        if source.closed {
            return Err(CLOSED);
        }
        if source.searched.as_deref() != args["catalogRevision"].as_str() {
            return Err("Search this source before calling its tools.");
        }
        Ok(index)
    }

    /// Check model input and prior search before fetching a fresh catalog.
    pub fn call_source(&self, args: &Value) -> Result<&str, &'static str> {
        Ok(&self.sources[self.call_index(args)?].id)
    }

    /// Exclusively borrow this gateway until the call is cancelled or resolved.
    pub fn preflight(
        &mut self,
        args: &Value,
        fresh_catalog: &Value,
    ) -> Result<PendingCall<'_>, &'static str> {
        let index = self.call_index(args)?;
        let source = &mut self.sources[index];
        let fresh = source.read(fresh_catalog)?;
        if fresh["catalogRevision"] != args["catalogRevision"] {
            source.searched = None;
            return Err("Source catalog changed. Search again before calling.");
        }
        let tool = fresh["tools"]
            .as_array()
            .ok_or(CATALOG)?
            .iter()
            .find(|t| t["name"] == args["tool"])
            .ok_or("Tool is filtered, unsupported or absent.")?;
        if !validate_discovery_arguments(&tool["inputSchema"], &args["arguments"]) {
            return Err("Tool arguments do not match the reviewed schema.");
        }
        let receipt = json!({"sourceId":source.id,"sourceName":source.name,"catalogRevision":fresh["catalogRevision"],"tool":tool["name"]});
        let params = json!({"name":tool["name"],"arguments":args["arguments"]});
        Ok(PendingCall {
            source,
            receipt,
            params,
            output: tool.get("outputSchema").cloned(),
        })
    }
}

/// Dropping before submission cancels without closing the connection.
#[must_use]
pub struct PendingCall<'a> {
    source: &'a mut Source,
    receipt: Value,
    params: Value,
    output: Option<Value>,
}

impl<'a> PendingCall<'a> {
    pub fn source_id(&self) -> &str {
        &self.source.id
    }
    pub fn params(&self) -> &Value {
        &self.params
    }

    pub fn matches_source(&self, revision: &str, catalog: &Value) -> bool {
        self.source.revision == revision
            && self
                .source
                .catalog(catalog)
                .is_ok_and(|fresh| fresh["catalogRevision"] == self.receipt["catalogRevision"])
    }

    /// The trusted host must reverify current review and cancellation first.
    /// From this point an absent or invalid receipt leaves the source closed.
    pub fn submit(self) -> SubmittedCall<'a> {
        self.source.closed = true;
        SubmittedCall(self)
    }
}

/// No retries. Only a validated final response can reopen this source.
#[must_use]
pub struct SubmittedCall<'a>(PendingCall<'a>);

impl SubmittedCall<'_> {
    pub fn source_id(&self) -> &str {
        self.0.source_id()
    }
    pub fn params(&self) -> &Value {
        self.0.params()
    }

    fn validated(&self, result: &Value) -> Option<Value> {
        if let Some(schema) = &self.0.output {
            match result.get("structuredContent") {
                Some(content) if validate_discovery_arguments(schema, content) => {}
                None if result["isError"] == true => {}
                _ => return None,
            }
        }
        bound_discovery_result(&self.0.receipt, result)
    }

    /// Supply None on transport failure, timeout or cancellation after dispatch.
    pub fn finish(self, result: Option<&Value>) -> Value {
        if let Some(value) = result.and_then(|r| self.validated(r)) {
            self.0.source.closed = false;
            return value;
        }
        self.0.source.searched = None;
        let mut receipt = self.0.receipt;
        receipt["outcome"] = json!("unknown");
        receipt["error"] = json!(
            "No final receipt was received. The submitted operation may have executed. It was not retried. Reconnect and review before further calls."
        );
        receipt
    }
}
