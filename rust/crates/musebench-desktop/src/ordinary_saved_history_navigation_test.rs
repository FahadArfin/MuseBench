use super::*;
use history_tools::{Found, ReviewedHit};
use musebench_platform::ordinary_profile::OrdinarySavedTranscript;
use std::{fs, path::{Path, PathBuf}, process::Command};

fn open_profile(path: &Path, existing: bool) -> Arc<OrdinaryProfile> {
    let flag = if existing { "--existing-native-data-dir" } else { "--new-native-data-dir" };
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(), flag.into(), path.to_str().unwrap().into(),
    ]).unwrap();
    let profile = if existing {
        OrdinaryProfile::open_existing(intent.profile_request(), intent.scope())
    } else {
        OrdinaryProfile::create(intent.profile_request(), intent.scope())
    }.unwrap();
    Arc::new(profile)
}

#[::core::prelude::v1::test]
fn saved_history_navigation_reopens_exact_utf16_parts_and_rejects_changed_rows() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let root = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from)
        .unwrap_or_else(|| repo.join("artifacts"));
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    let dos = root.to_str().unwrap();
    let path = Path::new(dos.strip_prefix(r"\\?\").unwrap_or(dos)).join(format!(
        "saved-history-navigation-{}-{}", std::process::id(), chrono::Utc::now().timestamp_micros()
    ));
    let profile = open_profile(&path, false);
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let seed = Command::new("node")
        .current_dir(&repo)
        .arg("test/fixtures/native-history-navigation.mjs")
        .arg(path.join("source-data"))
        .arg(path.join("new-projects"))
        .output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let original: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
    let task = original["taskId"].as_str().unwrap();
    let project = original["projectId"].as_str().unwrap();
    let owner = Selection { project_id: project.into(), task_id: Some(task.into()) };
    let until = || Instant::now() + Duration::from_secs(10);
    let find = |profile: &Arc<OrdinaryProfile>, query: &str, direction: &str| -> ReviewedHit {
        let params = serde_json::from_value(serde_json::json!({
            "taskId": task, "projectId":project, "query":query, "direction":direction
        })).unwrap();
        let raw = OrdinarySavedTranscript::find(profile.clone(), &params, until()).unwrap();
        let found: Found = serde_json::from_value(raw).unwrap();
        let reviewed = found.reviewed(owner.clone(), None, query.into()).unwrap();
        assert!(reviewed != found.reviewed(owner.clone(), Some("new-session".into()), query.into()).unwrap());
        reviewed
    };
    let hit = find(&profile, "AFTER before", "next");
    assert_eq!(hit.position.body_offset, BODY_UNITS);
    assert_eq!(hit.position.matched, Some((12_001, "after before".into())));
    let page = load_page(&profile, task, Page::Match(hit.clone()), until()).unwrap();
    let message = page.messages.last().unwrap();
    assert_eq!(message.id, "long-text");
    assert_eq!(message.offset, BODY_UNITS);
    assert!(message.display_text.as_deref().unwrap().starts_with("🌙after before"));
    let bookmark = Bookmark {
        id: page.messages[page.messages.len() - 2].id.clone(),
        offset: px(17.),
        top_layout: page.messages[page.messages.len() - 2].row_layout_identity(),
        position: message.reading_position(),
    };
    let moon = find(&profile, "🌙after", "previous");
    assert_eq!(moon.position.body_offset, BODY_UNITS);
    assert_eq!(moon.position.matched, Some((11_999, "🌙after".into())));
    let across = find(&profile, "AA🌙after", "next");
    assert_eq!(across.position.body_offset, 0);
    let page = load_page(&profile, task, Page::Match(across), until()).unwrap();
    let row = page.messages.last().unwrap();
    assert_eq!(row.matched, Some((11_997, "AA🌙after".into())));
    assert!(!row.display_text.as_ref().unwrap().contains('�'));
    let mut stale = hit.clone();
    stale.position.revision = "0".repeat(64);
    assert!(load_page(&profile, task, Page::Match(stale), until()).is_none());
    drop(profile);

    let reopened = open_profile(&path, true);
    let latest = load_page(&reopened, task, Page::Latest, until()).unwrap();
    assert!(latest.messages.iter().all(|m| m.reading_position().is_none()));
    assert_eq!(latest.messages.last().unwrap().id, original["latest"].as_array().unwrap().last().unwrap().as_str().unwrap());
    let resumed = load_page(&reopened, task, Page::Resume(bookmark.clone()), until()).unwrap();
    assert!(resumed.messages.iter().any(|m| m.id == bookmark.id));
    let row = resumed.messages.iter().find(|m| m.id == hit.id).unwrap();
    assert_eq!(row.reading_position(), bookmark.position);
    assert!(row.display_text.as_deref().unwrap().starts_with("🌙after before"));
    let mut changed = bookmark;
    changed.position.as_mut().unwrap().revision = "f".repeat(64);
    let reset = load_page(&reopened, task, Page::Resume(changed), until()).unwrap();
    assert!(reset.messages.iter().all(|m| m.reading_position().is_none()));
    assert_eq!(find(&reopened, "AFTER before", "next").position, hit.position);
}
