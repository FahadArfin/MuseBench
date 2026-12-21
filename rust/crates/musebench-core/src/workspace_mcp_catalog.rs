//! Discovery for the fixed, read-only workspace gateway.
use super::{Operation, Toolset};
use serde_json::{Value, json};

pub(super) fn operations(set: Toolset) -> &'static [Operation] {
    use Operation::*;
    const ALL: [Operation; 7] = [
        Definition,
        References,
        Implementation,
        Hover,
        WorkspaceSymbols,
        DocumentSymbols,
        SyntaxDiagnostics,
    ];
    if set == Toolset::Analysis {
        &ALL
    } else {
        &ALL[..4]
    }
}

fn descriptor(op: Operation) -> &'static str {
    use Operation::*;
    match op {
        Definition => "Find the declaration of the symbol at a source position.",
        References => "Find references to the same symbol, excluding unrelated names.",
        Implementation => "Find workspace implementations of an interface or symbol.",
        Hover => "Read the type signature and documentation at a source position.",
        WorkspaceSymbols => "Search named symbols across the bounded workspace source snapshot.",
        DocumentSymbols => "Read a file outline of named symbols and their source positions.",
        SyntaxDiagnostics => {
            "Find syntax errors in a source file. Fixed compiler settings; not project type checking or a build."
        }
    }
}

fn schema(properties: Value) -> Value {
    let required = properties
        .as_object()
        .expect("static object schema")
        .keys()
        .collect::<Vec<_>>();
    json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false})
}

fn fields(op: Operation) -> Value {
    let path = json!({"type":"string","minLength":1,"maxLength":1000,
        "description":"Workspace-relative TypeScript or JavaScript source path."});
    match op {
        Operation::WorkspaceSymbols => json!({"query":{"type":"string","maxLength":100,
            "description":"Symbol name or part of a name; empty lists bounded results."}}),
        Operation::DocumentSymbols | Operation::SyntaxDiagnostics => json!({"path":path}),
        _ => json!({"path":path,
            "line":{"type":"integer","minimum":1,"maximum":1000000,"description":"One-based line."},
            "column":{"type":"integer","minimum":1,"maximum":1000000,"description":"One-based UTF-16 column."}}),
    }
}

pub(super) fn search(set: Toolset, query: &str) -> Value {
    let folded = crate::history_find::js_lowercase(query);
    let terms = folded
        .split(crate::work::document::js_whitespace)
        .filter(|term| !term.is_empty())
        .collect::<Vec<_>>();
    let entries = operations(set).iter().copied().filter(|op| {
        let text = format!("{} {}", op.name(), descriptor(*op)).to_ascii_lowercase();
        terms.iter().all(|term| text.contains(*term))
    }).map(|op| json!({"name":op.name(),"description":descriptor(op),"inputSchema":schema(fields(op))}))
        .collect::<Vec<_>>();
    json!({"gateway":"workspace_tool_call","operations":entries})
}

fn analysis_choices(batch: bool) -> Value {
    let choices = operations(Toolset::Analysis)
        .iter()
        .map(|&op| {
            let mut properties = json!({});
            if batch {
                properties["id"] = json!({"type":"string","pattern":"^[A-Za-z0-9_-]{1,40}$"});
            }
            properties["operation"] = json!({"const":op.name()});
            for (name, field) in fields(op).as_object().expect("operation fields") {
                properties[name.as_str()] = field.clone();
            }
            schema(properties)
        })
        .collect::<Vec<_>>();
    json!({"type":"object","oneOf":choices})
}

pub(super) fn tools(set: Toolset) -> Value {
    let tool = |name: &str, description: &str, input: Value| {
        json!({
            "name":name,"description":description,"inputSchema":input,
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}
        })
    };
    let analysis = set == Toolset::Analysis;
    let search = tool(
        "workspace_tool_search",
        if analysis {
            "Search seven reviewed read-only workspace operations. Returns schemas for the fixed call/batch gateway; does not register deferred native model tools."
        } else {
            "Search the four bounded TypeScript/JavaScript semantic navigation operations. Returns descriptions and argument schemas for workspace_tool_call; this does not register native deferred model tools."
        },
        schema(json!({"query":{"type":"string","maxLength":200}})),
    );
    let input = if analysis {
        analysis_choices(false)
    } else {
        let names = operations(set)
            .iter()
            .map(|op| op.name())
            .collect::<Vec<_>>();
        let mut properties = json!({"operation":{"type":"string","enum":names}});
        for (name, field) in fields(Operation::Definition)
            .as_object()
            .expect("position fields")
        {
            properties[name.as_str()] = field.clone();
        }
        schema(properties)
    };
    let call = tool(
        "workspace_tool_call",
        if analysis {
            "Read navigation, symbols or syntax diagnostics in this fixed workspace. Bounded source snapshot; no project configuration, shell, network or writes."
        } else {
            "Call a reviewed semantic navigation operation in this server’s fixed workspace. No command execution, network, arbitrary file access, or root changes."
        },
        input,
    );
    let mut result = vec![search, call];
    if analysis {
        result.push(tool("workspace_tool_batch",
            "Run one to eight independent reviewed workspace reads against one shared source snapshot. Unique call IDs; ordered per-call results. No writes, shell, network or arbitrary execution.",
            schema(json!({"calls":{"type":"array","minItems":1,"maxItems":8,"items":analysis_choices(true)}}))));
    }
    json!({"tools":result})
}
