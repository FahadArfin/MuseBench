//! Same native masked entity and actual JS billing owner over a private fixture
//! pipe. No installed profile, provider, app-control or security UI automation.
use super::*;
use crate::shared_budget::SharedBudget;
use ::core::prelude::v1::test;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

struct Fixture {
    child: Child,
    input: ChildStdin,
    output: mpsc::Receiver<Vec<u8>>,
    logs: mpsc::Receiver<Vec<u8>>,
    root: PathBuf,
    wire: Vec<Value>,
}
impl Fixture {
    fn start() -> Self {
        let root = std::env::temp_dir().join(format!(
            "musebench-secure-native-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("profile")).unwrap();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut command = Command::new("node");
        command
            .arg(repo.join("scripts/settings-secure-fixture-driver.mjs"))
            .arg(&root)
            .arg(root.join("profile"))
            .arg("settings-secure-diagnostic")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let mut errors = child.stderr.take().unwrap();
        let (log_tx, logs) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = errors.read_to_end(&mut bytes);
            let _ = log_tx.send(bytes);
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || loop {
            let mut length = [0; 4];
            if output.read_exact(&mut length).is_err() {
                break;
            }
            let length = u32::from_le_bytes(length) as usize;
            if length == 0 || length > 1_048_576 {
                break;
            }
            let mut frame = vec![0; length];
            if output.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
                break;
            }
        });
        Self {
            child,
            input,
            output: rx,
            logs,
            root,
            wire: vec![],
        }
    }
    fn send(&mut self, value: Value) {
        let frame = serde_json::to_vec(&value).unwrap();
        assert!(frame.len() <= 1_048_576);
        self.input
            .write_all(&(frame.len() as u32).to_le_bytes())
            .unwrap();
        self.input.write_all(&frame).unwrap();
        self.input.flush().unwrap();
        self.wire.push(value);
    }
    fn read(&mut self) -> Value {
        let frame = self
            .output
            .recv_timeout(Duration::from_secs(15))
            .expect("bounded synthetic worker reply");
        let value = serde_json::from_slice(&frame).unwrap();
        self.wire.push(value);
        self.wire.last().unwrap().clone()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        assert!(self.root.starts_with(std::env::temp_dir()));
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"protocol":2,"generation":"settings-secure-diagnostic","kind":"settings.native.request","domain":"settings","requestId":format!("settings-1-{id}"),"method":method,"params":params})
}

#[gpui_kit::test]
fn actual_masked_entity_receipt_reaches_closed_source_billing_without_plaintext_wire(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let mut fixture = Fixture::start();
    let budget = SharedBudget::new();
    fixture.send(request(1, "snapshot", json!({"section":"integrations"})));
    let snapshot = fixture.read()["result"].clone();
    assert_eq!(snapshot["integrations"]["coding"]["hasApiKey"], false);
    let context = SettingsContext {
        scope_id: "synthetic-project".into(),
        generation: "settings-secure-diagnostic".into(),
        account_generation: 0,
        expected_revision: snapshot["revision"].as_u64().unwrap(),
    };
    let receipts = Arc::new(Mutex::new(NativeSecureReceipts::default()));
    let owner = receipts.clone();
    let entity_context = context.clone();
    let (root, cx) = cx.add_window_view(|window, cx| {
        let entry = cx.new(|cx| NativeSecureInput::synthetic(entity_context, owner, window, cx));
        gpui_kit::component::Root::new(entry, window, cx)
    });
    let entity = root.read_with(cx, |root, _| {
        root.view().clone().downcast::<NativeSecureInput>().unwrap()
    });
    let id = cx.update(|window, cx| {
        entity.update(cx, |entry, cx| {
            let input = entry.input.as_ref().unwrap();
            assert!(input.read(cx).presentation().is_masked());
            input.update(cx, |input, cx| input.set_value(SYNTHETIC, window, cx));
            entry.submit(cx);
            assert!(entry.input.is_none());
            entry.take_result().unwrap().unwrap()
        })
    });
    let parent = request(
        2,
        "secure",
        json!({"context":context,"input":{"kind":"apiKey","receiptId":id}}),
    );
    let permit = budget
        .try_reserve(serde_json::to_vec(&parent).unwrap().len() + 4)
        .unwrap();
    fixture.send(parent.clone());
    let reverse = fixture.read();
    let reverse_permit = budget
        .try_reserve(serde_json::to_vec(&reverse).unwrap().len() + 4)
        .unwrap();
    assert_eq!(reverse["kind"], "settings.secure.request");
    assert_eq!(reverse["parentRequestId"], parent["requestId"]);
    assert_eq!(reverse["generation"], parent["generation"]);
    assert_eq!(reverse["method"], "redeemSynthetic");
    let mut expected = serde_json::to_value(&context).unwrap();
    expected["kind"] = json!("apiKey");
    expected["receiptId"] = json!(id);
    assert_eq!(reverse["params"], expected);
    let case = receipts
        .lock()
        .unwrap()
        .consume(&id, &context, &context)
        .unwrap();
    fixture.send(json!({"protocol":2,"generation":context.generation,"kind":"settings.secure.response","parentRequestId":reverse["parentRequestId"],"requestId":reverse["requestId"],"method":"redeemSynthetic","result":{"status":"completed","fixtureCase":case}}));
    drop(reverse_permit);
    assert_eq!(fixture.read()["result"]["status"], "completed");
    drop(permit);
    assert_eq!(budget.snapshot(), (0, 0));
    assert_eq!(
        receipts.lock().unwrap().consume(&id, &context, &context),
        Err(SettingsStatus::Denied)
    );
    fixture.send(request(3, "snapshot", json!({"section":"integrations"})));
    let snapshot = fixture.read();
    assert_eq!(
        snapshot["result"]["integrations"]["coding"]["hasApiKey"],
        true
    );
    assert_eq!(snapshot["result"]["integrations"]["coding"]["mode"], "api");
    let bytes = std::fs::read(fixture.root.join("profile/code-billing.bin")).unwrap();
    assert!(!bytes
        .windows(SYNTHETIC.len())
        .any(|part| part == SYNTHETIC.as_bytes()));
    assert!(!serde_json::to_string(&fixture.wire)
        .unwrap()
        .contains(SYNTHETIC));
    fixture.send(request(4, "close", json!({"requestId":"diagnostic-close"})));
    assert_eq!(fixture.read()["result"]["confirmed"], true);
    for _ in 0..100 {
        if fixture.child.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fixture
        .child
        .try_wait()
        .unwrap()
        .is_some_and(|status| status.success()));
    let logs = fixture.logs.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(!logs
        .windows(SYNTHETIC.len())
        .any(|part| part == SYNTHETIC.as_bytes()));
}
