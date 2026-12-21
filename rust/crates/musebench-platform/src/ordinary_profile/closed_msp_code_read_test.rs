use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(8)
}

fn exercise(
    service: &mut RetainedCodeRead,
    script: &str,
    args: &[&str],
    oracle: Option<&[u8]>,
) -> usize {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures")
        .join(script);
    let mut child = Command::new("node")
        .arg(script)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    if let Some(oracle) = oracle {
        input.write_all(oracle).unwrap();
        writeln!(input).unwrap();
        input.flush().unwrap();
    }
    let mut requests = 0;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        assert!(line.len() < 4096 && requests < 16);
        let request: Value = serde_json::from_str(&line).unwrap();
        let reply = service.request(&request, deadline()).unwrap();
        serde_json::to_writer(&mut input, &reply).unwrap();
        writeln!(input).unwrap();
        input.flush().unwrap();
        requests += 1;
    }
    assert!(child.wait().unwrap().success());
    requests
}

pub(crate) fn fixture(
    saved: &OrdinaryMspSession,
    peer: &InteractiveMspSession,
    history_oracle: &[u8],
) {
    let mut service = saved.retained_code(peer, deadline()).unwrap();
    let generation = service.generation().to_owned();
    let args = [&*generation, saved.task_id(), saved.session_id()];
    assert_eq!(
        exercise(&mut service, "native-retained-code-client.mjs", &args, None),
        6
    );
    let replay = json!({"protocol":2,"generation":service.generation(),"kind":"request","requestId":"early","method":INVENTORY,"params":{"taskId":saved.task_id(),"sessionId":saved.session_id()}});
    assert!(service.request(&replay, deadline()).is_err());
    let mut old_generation = replay;
    old_generation["generation"] = json!("retired");
    old_generation["requestId"] = json!("different");
    assert!(service.request(&old_generation, deadline()).is_err());
    let mut history = saved.retained_history(peer, deadline()).unwrap();
    let args = ["--wire", &*generation, saved.task_id(), saved.session_id()];
    assert_eq!(
        exercise(
            &mut history,
            "native-retained-history-client.mjs",
            &args,
            Some(history_oracle)
        ),
        10
    );
}
