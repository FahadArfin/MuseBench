use crate::{
    app_control,
    code_platform::{CodeActionBinding, CodeAssetGrant, CodeAssetKind, CodeUploadTask},
    host_service::{HostConfig, HostOwner},
    platform_runtime::code_test_support::retained_grant,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_core::code_protocol::{CodeOperation, Target};
use musebench_platform::profile::PilotProfile;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
static NEXT_NATIVE_FIXTURE: AtomicU64 = AtomicU64::new(1);
fn binding() -> CodeActionBinding {
    CodeActionBinding {
        generation: "owned-generation".into(),
        window_id: "owned-window".into(),
        view_id: "code-context".into(),
        document_epoch: 7,
        target: Target {
            project_id: "project".into(),
            task_id: Some("chat".into()),
        },
        selection: "source-selection:4".into(),
        draft_revision: u64::MAX,
        payload_fingerprint: "a".repeat(64),
        action_id: "explicit-native-action".into(),
    }
}
#[test]
fn native_code_binding_covers_view_epoch_target_selection_exact_revision_and_action() {
    let original = binding();
    assert!(original.matches(&original));
    for change in 0..10 {
        let mut next = original.clone();
        match change {
            0 => next.generation.push('x'),
            1 => next.window_id.push('x'),
            2 => next.view_id.push('x'),
            3 => next.document_epoch += 1,
            4 => next.target.project_id.push('x'),
            5 => next.target.task_id = None,
            6 => next.selection.push('x'),
            7 => next.draft_revision -= 1,
            8 => next.payload_fingerprint = "b".repeat(64),
            _ => next.action_id.push('x'),
        }
        assert!(!original.matches(&next));
    }
    let registration = original.registration().unwrap();
    assert_eq!(registration["draftRevision"], json!("18446744073709551615"));
    assert_eq!(registration["domain"], json!("code"));
    assert_eq!(registration.as_object().unwrap().len(), 8);
    assert!(registration.get("path").is_none());
    assert!(registration.get("ownerId").is_none()); // derived by authenticated file mailbox
}
#[test]
fn native_code_finite_types_use_source_limits_and_explicit_conversation_format() {
    assert_eq!(CodeAssetKind::Image.source_purpose(), "codeImage");
    assert_eq!(CodeAssetKind::Image.max_bytes(), 8 * 1024 * 1024);
    {
        let kind = CodeAssetKind::Conversation;
        assert_eq!(kind.source_purpose(), "codeConversation");
        assert_eq!(kind.max_bytes(), 128 * 1024 * 1024);
        assert_eq!(kind.filters().len(), 1);
    }
    let mut invalid = binding();
    invalid.window_id = "../foreign".into();
    assert!(invalid.registration().is_err());
}

struct OwnedFixture {
    root: PathBuf,
    profile: Option<Arc<PilotProfile>>,
    host: Option<HostOwner>,
    target: Target,
    selection: String,
}
impl OwnedFixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "muse-code-files-{}-{}-{}",
            std::process::id(),
            app_control::now_ms(),
            NEXT_NATIVE_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, _) = app_control::channel("native-code-files".into());
        let host = HostOwner::launch(
            profile.clone(),
            HostConfig {
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "native-code-files".into(),
            },
            control,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !host.handle.is_ready() {
            assert!(Instant::now() < deadline, "owned host did not become ready");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut fixture = Self {
            root,
            profile: Some(profile),
            host: Some(host),
            target: Target {
                project_id: "unselected".into(),
                task_id: None,
            },
            selection: String::new(),
        };
        let initial = fixture.request("code.snapshot", json!({}));
        let created = fixture.request("code.project.create", json!({"target":initial["active"],"expected":{"selection":initial["selection"]},"name":"Owned file fixture","goals":"Local Code file binding","context":""}));
        assert_eq!(created["outcome"], "applied");
        let selected = fixture.request("code.snapshot", json!({}));
        let task = fixture.request("code.task.create", json!({"target":selected["active"],"expected":{"selection":selected["selection"]},"request":"Owned file task","mode":"manual"}));
        assert_eq!(task["outcome"], "applied");
        let selected = fixture.request("code.snapshot", json!({}));
        fixture.target = serde_json::from_value(selected["active"].clone()).unwrap();
        fixture.selection = selected["selection"].as_str().unwrap().into();
        fixture
    }
    fn request(&self, method: &str, params: Value) -> Value {
        let host = &self.host.as_ref().unwrap().handle;
        let operation: CodeOperation =
            serde_json::from_value(json!({"method":method,"params":params})).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let id = loop {
            match host.submit(operation.clone()) {
                Ok(id) => break id,
                Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("fixture {method} admission failed: {error:?}"),
            }
        };
        loop {
            if let Some(response) = host.take_response(&id) {
                let response = serde_json::to_value(response.unwrap()).unwrap();
                assert!(response.get("error").is_none(), "{method}: {response}");
                return response["result"].clone();
            }
            assert!(Instant::now() < deadline, "{method} did not complete");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn stage(&self, name: &str, bytes: &[u8], kind: CodeAssetKind) -> (CodeAssetGrant, impl Fn()) {
        let shelf = self.request("code.prompts.read", json!(self.target));
        let mut captured = binding();
        captured.generation = "native-code-files".into();
        captured.target = self.target.clone();
        captured.selection = self.selection.clone();
        captured.draft_revision = shelf["draftRevision"].as_str().unwrap().parse().unwrap();
        captured.action_id = format!(
            "held-code-action-{}",
            NEXT_NATIVE_FIXTURE.fetch_add(1, Ordering::Relaxed)
        );
        let path = self.root.join(name);
        fs::write(&path, bytes).unwrap();
        let file = fs::File::open(&path).unwrap();
        let (grant, invalidate) = retained_grant(captured.document_epoch, kind.platform_purpose());
        let deadline = Instant::now() + Duration::from_secs(15);
        let host = loop {
            match self.host.as_ref().unwrap().handle.new_file_channel() {
                Ok(host) => break host,
                Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("fixture file-channel admission failed: {error:?}"),
            }
        };
        let mut upload = CodeUploadTask::start(
            file,
            host,
            captured,
            kind,
            Arc::new(AtomicBool::new(true)),
            grant,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let result = loop {
            if let Some(result) = upload.poll() {
                break result.unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "native retained upload did not complete"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(upload.joined());
        (result, invalidate)
    }
    fn stage_count(&self) -> usize {
        fs::read_dir(self.root.join("profiles/run/native-file-staging"))
            .unwrap()
            .count()
    }
    fn finish(&mut self) {
        let cleanup = self.host.as_mut().unwrap().shutdown();
        assert!(cleanup.fully_confirmed(), "owned host close: {cleanup:?}");
        assert_eq!(self.host.as_ref().unwrap().handle.accounting(), (0, 0));
        self.host.take();
        self.profile.take();
        fs::remove_dir_all(&self.root).unwrap();
    }
}
impl Drop for OwnedFixture {
    fn drop(&mut self) {
        if let Some(host) = self.host.as_mut() {
            if host.shutdown().fully_confirmed() {
                self.host.take();
                self.profile.take();
                let _ = fs::remove_dir_all(&self.root);
            }
        }
    }
}

#[test]
fn native_code_held_image_reaches_actual_host_source_and_normal_close_drains() {
    let mut fixture = OwnedFixture::new();
    let png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l9sAAAAASUVORK5CYII=").unwrap();
    let (grant, invalidate) = fixture.stage("owned.png", &png, CodeAssetKind::Image);
    assert_eq!(fixture.stage_count(), 1);
    assert!(grant.native_current());
    let imported = fixture.request(
        "code.image.import",
        json!({"owner":fixture.target,"assetCapability":grant.capability,"name":grant.name}),
    );
    assert_eq!(imported["outcome"], "applied");
    assert_eq!(imported["value"]["bytes"], png.len());
    assert!(!imported
        .to_string()
        .contains(&fixture.root.to_string_lossy().to_string()));
    let image = imported["value"].clone();
    let read = fixture.request(
        "code.image.read",
        json!({"projectId":fixture.target.project_id,"image":image}),
    );
    assert_eq!(read["base64"], STANDARD.encode(&png));
    assert_eq!(fixture.stage_count(), 0);
    let replay = fixture.request(
        "code.image.import",
        json!({"owner":fixture.target,"assetCapability":grant.capability,"name":grant.name}),
    );
    assert_eq!(replay["outcome"], "rejected");
    invalidate();
    assert!(!grant.native_current());
    fixture.finish();
}

#[test]
fn native_code_conversation_actual_preview_confirmation_and_unconfirmed_close_keep_original_draft()
{
    let mut fixture = OwnedFixture::new();
    let saved = fixture.request("code.draft.save", json!({"owner":fixture.target,"expectedDraftRevision":"0","text":"Original unsent native draft","mode":"plan","files":[],"images":[],"annotations":[]}));
    assert_eq!(saved["outcome"], "applied");
    let bytes = br#"[{"name":"Held import","chat_messages":[{"sender":"human","text":"Owned native conversation"},{"sender":"assistant","text":"Actual source reply"}]}]"#;
    let (grant, _keep_epoch) =
        fixture.stage("conversation.json", bytes, CodeAssetKind::Conversation);
    let prepared = fixture.request("code.import.prepare", json!({"target":fixture.target,"expected":{"selection":fixture.selection},"sourceCapability":grant.capability}));
    assert_eq!(prepared["outcome"], "applied");
    assert_eq!(fixture.stage_count(), 1);
    let preview = &prepared["value"];
    let conversation = &preview["conversations"][0]["id"];
    let read = fixture.request(
        "code.import.read",
        json!({"token":preview["token"],"id":conversation,"limit":20}),
    );
    assert_eq!(read["messages"].as_array().unwrap().len(), 2);
    let confirmed = fixture.request("code.import.confirm", json!({"target":fixture.target,"expected":{"selection":fixture.selection},"token":preview["token"],"ids":[conversation]}));
    assert_eq!(confirmed["outcome"], "applied");
    assert_eq!(confirmed["value"]["imported"], 1);
    assert_eq!(fixture.stage_count(), 0);
    let shelf = fixture.request("code.prompts.read", json!(fixture.target));
    assert_eq!(shelf["draft"]["text"], "Original unsent native draft");
    assert_eq!(shelf["draft"]["mode"], "plan");
    let (unconfirmed, _keep_epoch) = fixture.stage(
        "unconfirmed.txt",
        b"Still pending preview",
        CodeAssetKind::Conversation,
    );
    let staged = fixture.request("code.import.prepare", json!({"target":fixture.target,"expected":{"selection":fixture.selection},"sourceCapability":unconfirmed.capability}));
    assert_eq!(staged["outcome"], "applied");
    assert_eq!(fixture.stage_count(), 1);
    // Normal owned close must release a retained preview even without confirm.
    let cleanup = fixture.host.as_mut().unwrap().shutdown();
    assert!(cleanup.fully_confirmed(), "{cleanup:?}");
    assert_eq!(fixture.stage_count(), 0);
    fixture.finish();
}

#[test]
fn native_code_unknown_upload_does_not_revoke_or_replay_retained_authority() {
    use crate::{native_file_io::FileIoError, native_file_service, shared_budget::SharedBudget};
    let root = std::env::temp_dir().join(format!(
        "muse-code-unknown-{}-{}",
        std::process::id(),
        NEXT_NATIVE_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("owned.txt");
    fs::write(&path, b"Unknown native upload fixture").unwrap();
    let captured = binding();
    let (grant, _keep_epoch) = retained_grant(
        captured.document_epoch,
        CodeAssetKind::Conversation.platform_purpose(),
    );
    let budget = SharedBudget::new();
    let (handle, endpoint) =
        native_file_service::channel_with_budget("owned-generation".into(), budget.clone());
    let mut upload = CodeUploadTask::start(
        fs::File::open(&path).unwrap(),
        handle.clone(),
        captured,
        CodeAssetKind::Conversation,
        Arc::new(AtomicBool::new(true)),
        grant,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut methods = vec![];
    let result = loop {
        if let Some(command) = endpoint.try_recv() {
            methods.push(command.method.clone());
            let reply = match command.method.as_str() {
                "register" => Ok(json!({"registered":true})),
                "begin" => Ok(json!({"transferId":"owned-transfer"})),
                "chunk" => Ok(json!({"offset":29})),
                "finish" => Err(FileIoError::Unknown),
                _ => panic!(
                    "unexpected cleanup or replay after unknown: {}",
                    command.method
                ),
            };
            endpoint.complete(&command.ticket, reply, 512).unwrap();
        }
        if let Some(result) = upload.poll() {
            break result;
        }
        assert!(
            Instant::now() < deadline,
            "unknown file upload did not settle"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(matches!(result, Err(FileIoError::Unknown)));
    assert_eq!(methods, ["register", "begin", "chunk", "finish"]);
    assert!(handle.unknown());
    assert!(endpoint.try_recv().is_none());
    assert!(upload.joined());
    assert_eq!(budget.snapshot(), (0, 0));
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn image_prefix_accepts_short_reads_and_rejects_truncation() {
    use std::io::{self, Read};
    struct ShortReader<'a>(&'a [u8]);
    impl Read for ShortReader<'_> {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            let count = output.len().min(self.0.len()).min(1);
            output[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }
    let bytes = [137, 80, 78, 71, 13, 10, 26, 10];
    let mut header = [0; 12];
    assert_eq!(super::read_image_prefix(&mut ShortReader(&bytes), 8, &mut header).unwrap(), 8);
    assert_eq!(&header[..8], &bytes);
    assert!(super::read_image_prefix(&mut ShortReader(&bytes[..3]), 8, &mut header).is_err());
}

#[test]
fn native_code_file_failure_keeps_unavailable_distinct_and_requires_unknown_fence() {
    use crate::{code_platform_ui::upload_failure_message, native_file_io::FileIoError};
    assert!(upload_failure_message(FileIoError::Unavailable).unwrap().contains("could not be read"));
    assert!(upload_failure_message(FileIoError::Rejected).unwrap().contains("could not be accepted"));
    assert!(upload_failure_message(FileIoError::Cancelled).unwrap().contains("cancelled"));
    assert_eq!(upload_failure_message(FileIoError::Unknown), None);
}
