use super::*;
use crate::process::{InteractiveMspSession, ProcessError};
use musebench_core::{
    ordinary_code_protocol::{validate_request_value, ORDINARY_CODE_METHODS},
    protocol::valid_identifier,
};

pub(crate) type Exchange<T> = std::result::Result<T, ProcessError>;
pub(super) fn rejected<T>(_: T) -> ProcessError {
    ProcessError::Rejected
}
pub(crate) fn new_id() -> Exchange<String> {
    command_uuid_v7().map_err(rejected)
}
pub(crate) fn envelope(generation: &str, id: &str, method: &str, params: Value) -> Value {
    json!({"protocol":2,"generation":generation,"kind":"request","requestId":id,"method":method,"params":params})
}
pub(crate) fn reply(request: &Value, result: Value) -> Value {
    json!({"protocol":2,"generation":request["generation"],"kind":"response","requestId":request["requestId"],"method":request["method"],"result":result})
}
pub(crate) fn error(request: &Value, code: &str, message: &str) -> Value {
    json!({"protocol":2,"generation":request["generation"],"kind":"response","requestId":request["requestId"],"method":request["method"],"error":{"code":code,"message":message}})
}
pub(super) fn current(
    saved: &OrdinaryMspSession,
    peer: &InteractiveMspSession,
    deadline: Instant,
) -> Exchange<()> {
    let opened = peer.opened();
    if !peer.admits_code_reads()
        || !opened.verified_binding()
        || opened.command_id != saved.opening_command
        || opened.project != saved.project_id()
        || opened.task != saved.task_id()
        || opened.session_id != saved.session_id()
    {
        return Err(ProcessError::Rejected);
    }
    saved.assert_current(deadline).map_err(rejected)
}
pub(crate) fn hello(generation: &str, grant: &str, methods: &[&str], models: bool) -> Value {
    let availability = ORDINARY_CODE_METHODS
        .iter()
        .map(|&name| {
            let entry = if methods.contains(&name) {
                json!({"available":true})
            } else {
                json!({"available":false,"reason":"Outside the negotiated retained session grant."})
            };
            (name.to_owned(), entry)
        })
        .collect::<serde_json::Map<_, _>>();
    json!({"protocol":2,"generation":generation,"methods":methods,"capabilities":{"scope":"ordinary-code-v1","grant":grant,
        "credentialMode":"cli-owned","transport":"msp","msp":true,"models":models,"appTools":false,"publicWebMcp":false,
        "externalRuntimeAdapter":{"available":false,"reason":"Only the current Muse session is admitted."},"methods":methods,"availability":availability}})
}
pub(crate) fn begin<'a>(
    generation: &str,
    seen: &mut BTreeSet<String>,
    wire: &'a Value,
) -> Exchange<&'a str> {
    let id = wire["requestId"].as_str().ok_or(ProcessError::Rejected)?;
    let method = wire["method"].as_str().ok_or(ProcessError::Rejected)?;
    if wire["generation"] != generation
        || !ORDINARY_CODE_METHODS.contains(&method)
        || seen.len() >= 100_000
    {
        return Err(ProcessError::Rejected);
    }
    if method == "hello" {
        if wire.as_object().is_none_or(|o| o.len() != 6)
            || wire["protocol"] != 2
            || wire["kind"] != "request"
            || !valid_identifier(id)
            || wire.get("params").is_none()
        {
            return Err(ProcessError::Rejected);
        }
    } else {
        validate_request_value(wire).map_err(rejected)?;
    }
    if !seen.insert(id.to_owned()) {
        return Err(ProcessError::Rejected);
    }
    Ok(method)
}

/// Exercise the exported JavaScript client over its ordinary JSON transport.
#[cfg(test)]
pub(crate) fn fixture_client(script:&str,args:&[&str],mut handle:impl FnMut(Value)->Value){
    use std::{io::{BufRead,BufReader,Write},process::{Command,Stdio}};
    let mut caller=Command::new("node").arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures").join(script))
        .args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin=caller.stdin.take().unwrap();
    let mut count=0;
    for line in BufReader::new(caller.stdout.take().unwrap()).lines(){
        let line=line.unwrap();assert!(count<8 && line.len()<32768);
        let wire:Value=serde_json::from_str(&line).unwrap();
        serde_json::to_writer(&mut stdin,&handle(wire)).unwrap();writeln!(stdin).unwrap();stdin.flush().unwrap();count+=1;
    }
    assert!(caller.wait().unwrap().success());assert_eq!(count,4);
}
