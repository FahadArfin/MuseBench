//! Workspace-scoped JSONL gateway. The caller owns framing, cancellation
//! of worker tasks, and the authority to read a particular source snapshot.
//! Only a validated query crosses into the broker. JSON-RPC metadata and
//! client identifiers are deliberately absent from that representation.
use serde_json::{Value, json};

#[path = "workspace_mcp_catalog.rs"]
mod catalog;

/// The built-in gateway's static public tool descriptors. This is local
/// introspection only; it does not describe a connected model or grant access.
pub fn reviewed_tool_catalog(toolset: Toolset) -> Value {
    catalog::tools(toolset)
}
pub const MAX_FRAME_BYTES: usize = 65_536;
pub const MAX_RESULT_BYTES: usize = 131_072;
pub const MAX_PENDING: usize = 8;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toolset {
    Navigation,
    Analysis,
}

impl Toolset {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "navigation-v1" => Some(Self::Navigation),
            "analysis-v1" => Some(Self::Analysis),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Navigation => "navigation-v1",
            Self::Analysis => "analysis-v1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Definition,
    References,
    Implementation,
    Hover,
    WorkspaceSymbols,
    DocumentSymbols,
    SyntaxDiagnostics,
}

impl Operation {
    pub fn name(self) -> &'static str {
        use Operation::*;
        match self {
            Definition => "definition",
            References => "references",
            Implementation => "implementation",
            Hover => "hover",
            WorkspaceSymbols => "workspace_symbols",
            DocumentSymbols => "document_symbols",
            SyntaxDiagnostics => "syntax_diagnostics",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Position {
        operation: Operation,
        path: String,
        line: u32,
        column: u32,
    },
    WorkspaceSymbols {
        query: String,
    },
    DocumentSymbols {
        path: String,
    },
    SyntaxDiagnostics {
        path: String,
    },
}

fn allowed(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str())))
}

fn params(value: &Value, keys: &[&str]) -> bool {
    allowed(value, keys) && value.get("_meta").is_none_or(Value::is_object)
}

fn healthy_text(text: &str, max: usize) -> bool {
    text.encode_utf16().count() <= max && !text.bytes().any(|b| b < 32 || b == 127)
}

fn path_ok(path: &str) -> bool {
    if !healthy_text(path, 1000) || path.contains([':', '\\']) {
        return false;
    }
    let mut parts = path.rsplit('/');
    let Some(file) = parts.next() else {
        return false;
    };
    if !file.rsplit_once('.').is_some_and(|(_, suffix)| {
        matches!(
            suffix.to_ascii_lowercase().as_str(),
            "ts" | "js" | "tsx" | "jsx" | "mts" | "mjs" | "cts" | "cjs"
        )
    }) {
        return false;
    }
    parts.all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && !matches!(
                part.to_ascii_lowercase().as_str(),
                "node_modules" | "vendor" | "dist" | "build" | "out" | "coverage" | "release"
            )
    })
}

// JSON numbers such as 1.0, 1e0 and 1 identify the same numeric request.
fn integer(value: &Value) -> Option<i64> {
    let n = value.as_f64()?;
    (n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER as f64).then_some(n as i64)
}

fn identifier(value: &Value) -> Option<Value> {
    if let Some(s) = value.as_str() {
        return (s.encode_utf16().count() <= 128).then(|| value.clone());
    }
    integer(value).map(Value::from)
}

impl Query {
    pub fn operation(&self) -> Operation {
        match self {
            Self::Position { operation, .. } => *operation,
            Self::WorkspaceSymbols { .. } => Operation::WorkspaceSymbols,
            Self::DocumentSymbols { .. } => Operation::DocumentSymbols,
            Self::SyntaxDiagnostics { .. } => Operation::SyntaxDiagnostics,
        }
    }

    pub fn from_value(value: &Value, toolset: Toolset) -> Option<Self> {
        let name = value.get("operation")?.as_str()?;
        let operation = catalog::operations(toolset)
            .iter()
            .copied()
            .find(|op| op.name() == name)?;
        if operation == Operation::WorkspaceSymbols {
            let query = value.get("query")?.as_str()?;
            return (allowed(value, &["operation", "query"]) && healthy_text(query, 100)).then(
                || Self::WorkspaceSymbols {
                    query: query.to_owned(),
                },
            );
        }
        let path = value.get("path")?.as_str()?;
        if !path_ok(path) {
            return None;
        }
        let path = path.to_owned();
        match operation {
            Operation::DocumentSymbols | Operation::SyntaxDiagnostics => {
                if !allowed(value, &["operation", "path"]) {
                    return None;
                }
                Some(if operation == Operation::DocumentSymbols {
                    Self::DocumentSymbols { path }
                } else {
                    Self::SyntaxDiagnostics { path }
                })
            }
            _ => {
                if !allowed(value, &["operation", "path", "line", "column"]) {
                    return None;
                }
                let position = |key: &str| {
                    let v = integer(value.get(key)?)?;
                    (1..=1_000_000).contains(&v).then_some(v as u32)
                };
                Some(Self::Position {
                    operation,
                    path,
                    line: position("line")?,
                    column: position("column")?,
                })
            }
        }
    }

    pub fn to_value(&self) -> Value {
        let op = self.operation().name();
        match self {
            Self::Position {
                path, line, column, ..
            } => json!({"operation":op,"path":path,"line":line,"column":column}),
            Self::WorkspaceSymbols { query } => json!({"operation":op,"query":query}),
            Self::DocumentSymbols { path } | Self::SyntaxDiagnostics { path } => {
                json!({"operation":op,"path":path})
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub id: Option<String>,
    pub query: Query,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub token: u64,
    pub batch: bool,
    pub calls: Vec<Call>,
}

impl Job {
    fn validate(token: u64, batch: bool, calls: &[Value], toolset: Toolset) -> Option<Self> {
        if !(1..=MAX_SAFE_INTEGER).contains(&token)
            || !(1..=8).contains(&calls.len())
            || (!batch && calls.len() != 1)
            || (batch && toolset != Toolset::Analysis)
        {
            return None;
        }
        let mut out: Vec<Call> = Vec::with_capacity(calls.len());
        for data in calls {
            let mut args = data.clone();
            let id = if batch {
                let id = args.as_object_mut()?.remove("id")?;
                let id = id.as_str()?;
                if !(1..=40).contains(&id.len())
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    || out.iter().any(|row| row.id.as_deref() == Some(id))
                {
                    return None;
                }
                Some(id.to_owned())
            } else {
                None
            };
            out.push(Call {
                id,
                query: Query::from_value(&args, toolset)?,
            });
        }
        Some(Self {
            token,
            batch,
            calls: out,
        })
    }

    pub fn to_request(&self) -> Vec<u8> {
        let calls = self
            .calls
            .iter()
            .map(|call| {
                let mut args = call.query.to_value();
                if let Some(id) = &call.id {
                    args["id"] = Value::String(id.clone());
                }
                args
            })
            .collect::<Vec<_>>();
        serde_json::to_vec(&json!({"token":self.token,"batch":self.batch,"calls":calls}))
            .unwrap_or_default()
    }

    /// Only accept the canonical internal encoding, including at nested
    /// levels. Duplicate keys or extra fields cannot cross the broker boundary.
    pub fn from_request(bytes: &[u8], toolset: Toolset) -> Option<Self> {
        if bytes.len() > MAX_FRAME_BYTES {
            return None;
        }
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let job = Self::validate(
            value.get("token")?.as_u64()?,
            value.get("batch")?.as_bool()?,
            value.get("calls")?.as_array()?,
            toolset,
        )?;
        (job.to_request().as_slice() == bytes).then_some(job)
    }
}

#[derive(Debug)]
pub enum Event {
    Reply(Vec<u8>),
    Run(Job),
    Cancelled(u64),
    Ignore,
    Close,
}

struct Pending {
    id: Value,
    job: Job,
}

pub struct Session {
    toolset: Toolset,
    initialized: bool,
    closed: bool,
    sequence: u64,
    pending: Vec<Pending>,
}

fn frame(value: Value) -> Option<Vec<u8>> {
    let mut bytes = serde_json::to_vec(&value).ok()?;
    bytes.push(b'\n');
    (bytes.len() <= MAX_RESULT_BYTES + 4096).then_some(bytes)
}

fn error(id: &Value, code: i32, message: &str) -> Event {
    Event::Reply(
        frame(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
            .expect("bounded request id and static error"),
    )
}

fn reply(id: &Value, result: Value) -> Event {
    // Request IDs have already passed the bounded input validation. Preserve
    // the ID and return a protocol error if a future catalog exceeds the
    // response budget.
    match frame(json!({"jsonrpc":"2.0","id":id,"result":result})) {
        Some(bytes) => Event::Reply(bytes),
        None => error(id, -32603, "Response exceeds the workspace gateway limit."),
    }
}

fn text_content(text: &str) -> Value {
    json!({"content":[{"type":"text","text":text}]})
}

fn tool_error(id: &Value, message: &str) -> Event {
    let mut content = text_content(message);
    content["isError"] = Value::Bool(true);
    reply(id, content)
}

impl Session {
    pub fn new(toolset: Toolset) -> Self {
        Self {
            toolset,
            initialized: false,
            closed: false,
            sequence: 0,
            pending: Vec::new(),
        }
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn close(&mut self) {
        self.pending.clear();
        self.closed = true;
    }

    fn stop(&mut self) -> Event {
        self.close();
        Event::Close
    }

    /// Consume a single delimited frame. Cancellation bypasses the capacity
    /// check so even a saturated worker can be interrupted.
    pub fn receive(&mut self, bytes: &[u8]) -> Event {
        if self.closed || bytes.len() > MAX_FRAME_BYTES {
            return self.stop();
        }
        if bytes.is_empty() {
            return Event::Ignore;
        }
        let message: Value = match serde_json::from_slice(
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes),
        ) {
            Ok(v) => v,
            Err(_) if self.pending.len() >= MAX_PENDING => return self.stop(),
            Err(_) => return error(&Value::Null, -32700, "Parse error."),
        };
        let id = message.get("id").and_then(identifier);
        let envelope = allowed(&message, &["jsonrpc", "method", "params", "id"])
            && message["jsonrpc"] == "2.0"
            && message["method"].is_string()
            && (message.get("id").is_none() || id.is_some());
        let p = &message["params"];
        let method = message["method"].as_str().unwrap_or_default();
        if envelope && id.is_none() && method == "notifications/cancelled" {
            if self.initialized
                && params(p, &["requestId", "reason", "_meta"])
                && p.get("reason").is_none_or(Value::is_string)
            {
                if let Some(request) = identifier(&p["requestId"]) {
                    if let Some(i) = self.pending.iter().position(|v| v.id == request) {
                        return Event::Cancelled(self.pending.remove(i).job.token);
                    }
                }
            }
            return Event::Ignore;
        }
        if self.pending.len() >= MAX_PENDING {
            return self.stop();
        }
        if !envelope {
            return error(&Value::Null, -32600, "Invalid request.");
        }
        let Some(id) = id else { return Event::Ignore };
        if self.pending.iter().any(|v| v.id == id) {
            return self.stop();
        }
        if method == "initialize" {
            if self.initialized || !p["protocolVersion"].is_string() {
                return error(&id, -32602, "Invalid initialization.");
            }
            self.initialized = true;
            let version = match p["protocolVersion"].as_str() {
                Some(v @ ("2024-11-05" | "2025-03-26" | "2025-06-18")) => v,
                _ => "2025-11-25",
            };
            let server_version = if self.toolset == Toolset::Analysis {
                "2.0.0"
            } else {
                "1.0.0"
            };
            return reply(
                &id,
                json!({
                    "protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},
                    "serverInfo":{"name":"musebench-workspace","version":server_version},
                    "instructions":"Read-only analysis in the server-owned workspace. Search returns operation schemas for the fixed gateway; it does not register new native model tools."
                }),
            );
        }
        if method == "ping" {
            return reply(&id, json!({}));
        }
        if !self.initialized {
            return error(&id, -32002, "Initialize the server first.");
        }
        if method == "tools/list" {
            if message.get("params").is_some() && !params(p, &["_meta"]) {
                return error(
                    &id,
                    -32602,
                    "This tool list accepts only request metadata, not pagination.",
                );
            }
            return reply(&id, catalog::tools(self.toolset));
        }
        if method != "tools/call" {
            return error(&id, -32601, "Method not found.");
        }
        if !params(p, &["name", "arguments", "_meta"]) || !p["name"].is_string() {
            return error(&id, -32602, "Invalid tool request.");
        }
        let args = &p["arguments"];
        if p["name"] == "workspace_tool_search" {
            let Some(query) = args["query"]
                .as_str()
                .filter(|q| allowed(args, &["query"]) && q.encode_utf16().count() <= 200)
            else {
                return error(&id, -32602, "Invalid search arguments.");
            };
            return reply(
                &id,
                text_content(&catalog::search(self.toolset, query).to_string()),
            );
        }
        let token = self.sequence + 1;
        if token > MAX_SAFE_INTEGER {
            return self.stop();
        }
        let job = match p["name"].as_str() {
            Some("workspace_tool_batch") if allowed(args, &["calls"]) => args["calls"]
                .as_array()
                .and_then(|rows| Job::validate(token, true, rows, self.toolset)),
            Some("workspace_tool_call") => {
                Job::validate(token, false, std::slice::from_ref(args), self.toolset)
            }
            _ => None,
        };
        let Some(job) = job else {
            return error(&id, -32602, "Invalid workspace operation arguments.");
        };
        self.sequence = token;
        self.pending.push(Pending {
            id,
            job: job.clone(),
        });
        Event::Run(job)
    }

    /// A late result after cancellation cannot be delivered to a reused
    /// JSON-RPC id. Internal tokens are monotonic for this transport.
    pub fn complete(&mut self, token: u64, result: Result<Value, &str>) -> Event {
        if self.closed {
            return Event::Close;
        }
        let Some(i) = self.pending.iter().position(|v| v.job.token == token) else {
            return Event::Ignore;
        };
        let Pending { id, job } = self.pending.remove(i);
        match result {
            Err(code) => failure(&id, code),
            Ok(answer) => encode_answer(&id, &job, answer)
                .unwrap_or_else(|| failure(&id, "SEMANTIC_UNAVAILABLE")),
        }
    }
}

fn safe_code(code: &str) -> &'static str {
    const CODES: &[&str] = &[
        "SEMANTIC_INPUT",
        "SEMANTIC_PATH",
        "SEMANTIC_POSITION",
        "SEMANTIC_BUSY",
        "SEMANTIC_LIMIT",
        "SEMANTIC_STALE",
        "SEMANTIC_TIMEOUT",
        "SEMANTIC_DISPOSED",
        "SEMANTIC_WORKER",
        "SEMANTIC_UNAVAILABLE",
        "SEMANTIC_CANCELLED",
    ];
    CODES
        .iter()
        .copied()
        .find(|v| *v == code)
        .unwrap_or("SEMANTIC_UNAVAILABLE")
}

fn failure(id: &Value, code: &str) -> Event {
    tool_error(
        id,
        &format!(
            "Navigation could not complete ({}). Review the source position and workspace limits.",
            safe_code(code)
        ),
    )
}

fn scoped(query: &Query, answer: &Value) -> bool {
    if !answer.is_object() || answer.get("error").is_some() {
        return false;
    }
    let requested = query.to_value();
    for key in ["operation", "path", "line", "column", "query"] {
        if answer
            .get(key)
            .is_some_and(|value| Some(value) != requested.get(key))
        {
            return false;
        }
    }
    let location = |point: &Value| {
        point.is_object()
            && point
                .get("path")
                .is_none_or(|p| p.as_str().is_some_and(path_ok))
    };
    answer.get("items").is_none_or(|items| {
        items
            .as_array()
            .is_some_and(|rows| rows.iter().all(location))
    }) && answer
        .get("hover")
        .is_none_or(|h| h.is_null() || location(h))
}

fn fit(id: &Value, answer: &Value) -> Option<Event> {
    let text = serde_json::to_string(answer).ok()?;
    if text.len() > MAX_RESULT_BYTES {
        return None;
    }
    frame(json!({"jsonrpc":"2.0","id":id,"result":text_content(&text)})).map(Event::Reply)
}

fn limited(call: &Call) -> Value {
    json!({"id":call.id,"operation":call.query.operation().name(),"status":"failed","error":"SEMANTIC_OUTPUT_LIMIT"})
}

fn encode_answer(id: &Value, job: &Job, mut answer: Value) -> Option<Event> {
    let too_big = || {
        tool_error(
            id,
            "Navigation result exceeded the output limit. Narrow the query.",
        )
    };
    if !job.batch {
        if !scoped(&job.calls.first()?.query, &answer) {
            return None;
        }
        return Some(fit(id, &answer).unwrap_or_else(too_big));
    }
    if answer["kind"] != "workspace-batch"
        || answer["version"] != 1
        || answer.get("error").is_some()
    {
        return None;
    }
    let rows = answer.get_mut("calls")?.as_array_mut()?;
    if rows.len() != job.calls.len() || rows.is_empty() {
        return None;
    }
    let budget = (MAX_RESULT_BYTES - 4096) / rows.len();
    let mut largest = Vec::new();
    for (index, (row, call)) in rows.iter_mut().zip(&job.calls).enumerate() {
        if row["id"].as_str() != call.id.as_deref()
            || row["operation"] != call.query.operation().name()
        {
            return None;
        }
        match row["status"].as_str()? {
            "completed" if scoped(&call.query, &row["result"]) => {}
            "failed" => {
                let code = match row["error"].as_str()? {
                    "SEMANTIC_OUTPUT_LIMIT" => "SEMANTIC_OUTPUT_LIMIT",
                    value => safe_code(value),
                };
                *row = json!({"id":call.id,"operation":call.query.operation().name(),"status":"failed","error":code});
            }
            _ => return None,
        }
        let serialized = serde_json::to_string(row).ok()?;
        if serialized.len() > budget {
            *row = limited(call);
        } else {
            largest.push((index, serde_json::to_vec(&serialized).ok()?.len()));
        }
    }
    if let Some(response) = fit(id, &answer) {
        return Some(response);
    }
    // A payload that fits alone can exceed the wire limit when quoted as
    // MCP text. Replace the largest encoded rows first, preserving order.
    largest.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    for (index, _) in largest {
        answer["calls"][index] = limited(&job.calls[index]);
        if let Some(response) = fit(id, &answer) {
            return Some(response);
        }
    }
    Some(too_big())
}

#[cfg(test)]
mod reviewed_catalog_tests {
    use super::*;
    #[test]
    fn static_catalog_reflects_toolset_without_claiming_model_access() {
        let names = |set| reviewed_tool_catalog(set)["tools"].as_array().unwrap().iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(names(Toolset::Navigation), ["workspace_tool_search", "workspace_tool_call"]);
        assert_eq!(names(Toolset::Analysis), ["workspace_tool_search", "workspace_tool_call", "workspace_tool_batch"]);
        assert!(reviewed_tool_catalog(Toolset::Analysis)["tools"].as_array().unwrap().iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true && tool["inputSchema"].is_object()));
    }
}
#[cfg(test)]
mod reply_budget_tests {
    use super::*;

    #[test]
    fn static_catalogs_fit_with_maximum_escaped_request_id() {
        let id = Value::String("\"".repeat(128));
        for set in [Toolset::Navigation, Toolset::Analysis] {
            assert!(frame(json!({"jsonrpc":"2.0", "id":id, "result":catalog::tools(set)})).is_some());
            let search = catalog::search(set, "");
            assert!(frame(json!({"jsonrpc":"2.0", "id":id, "result":text_content(&search.to_string())})).is_some());
        }
    }
}
#[cfg(test)]
mod oversized_reply_tests {
    use super::*;

    #[test]
    fn oversized_reply_returns_bounded_protocol_error() {
        let id = json!("request-1");
        let Event::Reply(bytes) = reply(&id, json!("x".repeat(MAX_RESULT_BYTES + 4096))) else {
            panic!("expected reply");
        };
        let response: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(response["id"], id);
        assert_eq!(response["error"]["code"], -32603);
        assert!(bytes.len() <= MAX_RESULT_BYTES + 4096);
    }
}
