#[test]
fn file_comment_dictation_preserves_original_utf16_overflow_and_source_identity() {
    use crate::ordinary_profile::{
        DocumentCommentSource, FileCommentSpeech, OrdinaryProjectDocuments,
    };
    use sha2::{Digest, Sha256};
    use std::{
        path::Path,
        process::Command,
        sync::Mutex,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("comment-dictation").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let result = Command::new("node")
        .current_dir(&checkout)
        .arg("test/fixtures/native-cold-navigation.mjs")
        .args(["seed", &data, &projects])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let ids: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let project = ids["projects"][1].as_str().unwrap();
    let task = ids["chats"][3].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(5);
    let folder = Arc::new(Mutex::new(
        OrdinaryProjectDocuments::open(profile, project, task, until()).unwrap(),
    ));
    let leaf = Path::new(&projects).join("deuxième").join("note.md");
    let file = std::fs::File::open(&leaf).unwrap();
    let source = DocumentCommentSource::capture(&file).unwrap();
    let revision = format!("{:x}", Sha256::digest(std::fs::read(&leaf).unwrap()));
    let open =
        |i| FileCommentSpeech::open(folder.clone(), &source, &revision, i, 1, until()).unwrap();
    let mut capture = open(0);
    capture.admit(until()).unwrap();
    capture.retain("🌙 tail", until()).unwrap();
    drop(capture);
    let other = open(1);
    assert!(!other.has_text());
    drop(other);
    let mut recovery = open(0);
    assert!(recovery.has_text());
    assert!(recovery.admit(until()).is_err());
    assert!(recovery.insertion(&"a".repeat(3998)).is_none());
    let previous = "a".repeat(3997);
    let plan = recovery.insertion(&previous).unwrap();
    // The original editor clips the budget in UTF-16, preserving a pair at its boundary.
    let js = r#"import {appendDictation} from './src/shared/dictation-budget.mjs';const [old,words]=process.argv.slice(1);const next=appendDictation(old,words);let end=4000;if(/[\uD800-\uDBFF]/.test(next.text[end-1])&&/[\uDC00-\uDFFF]/.test(next.text[end]))end--;console.log(JSON.stringify([next.text.slice(0,end),next.text.slice(end)+next.remainder]));"#;
    let oracle = Command::new("node")
        .current_dir(&checkout)
        .args(["--input-type=module", "-e", js, &previous, "🌙 tail"])
        .output()
        .unwrap();
    assert!(oracle.status.success());
    let original: Vec<String> = serde_json::from_slice(&oracle.stdout).unwrap();
    assert_eq!(plan.text(), original[0]);
    assert!(recovery
        .acknowledge(plan, "unexpected edit", until())
        .is_err());
    let plan = recovery.insertion(&previous).unwrap();
    let shown = plan.text().to_owned();
    recovery.acknowledge(plan, &shown, until()).unwrap();
    drop(recovery);
    let mut reopened = open(0);
    let tail = reopened.insertion("").unwrap();
    assert_eq!(tail.text(), original[1]);
    assert!(std::fs::OpenOptions::new().write(true).open(&leaf).is_err());
    let shown = tail.text().to_owned();
    reopened.acknowledge(tail, &shown, until()).unwrap();
    assert!(!reopened.has_text());
    drop(reopened);
    drop(file);
    std::fs::write(&leaf, "Changed after file review").unwrap();
    assert!(FileCommentSpeech::open(folder, &source, &revision, 0, 1, until()).is_err());
}
