#[test]
fn saved_shelf_swaps_mixed_prompts_and_releases_only_last_image_reference() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedShelf, ShelfChange as Change,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let f = Fixture::new();
    let profile = Arc::new(f.create("saved-shelf").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let node = |op, p, t, i| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-shelf.mjs",
                op,
                &data,
                &projects,
                p,
                t,
                i,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&node("seed", "", "", "")).unwrap();
    let (p, t, img) = (
        ids["projectId"].as_str().unwrap(),
        ids["taskId"].as_str().unwrap(),
        ids["imageId"].as_str().unwrap(),
    );
    let deadline = || Instant::now() + Duration::from_secs(5);
    let open =
        |owner| OrdinarySavedShelf::open(profile.clone(), p, Some(t), owner, deadline()).unwrap();
    let shelf = open(Some(t));
    let stale = open(Some(t));
    assert_eq!(shelf.entries.len(), 2);
    let second = shelf.entries[0].id.clone();
    let first = shelf.entries[1].id.clone();
    let d = &shelf.entries[1].draft;
    assert_eq!(d.files, ["read.md"]);
    assert_eq!(d.images, ["Shared.png"]);
    assert_eq!(d.annotations, 1);
    shelf
        .change(Change::Restore(first.clone()), deadline())
        .unwrap();
    assert_eq!(
        stale.change(Change::Remove(first.clone()), deadline()),
        Err(ColdComposerError::Stale)
    );
    let shelf = open(Some(t));
    assert_eq!(shelf.draft.as_ref().unwrap().text, "First mixed 月");
    assert_eq!(shelf.entries[1].draft.text, "Occupied draft");
    let stale = open(Some(t));
    shelf.change(Change::AppendText(first.clone()), deadline()).unwrap();
    assert_eq!(
        stale.change(Change::AppendText(first), deadline()),
        Err(ColdComposerError::Stale)
    );
    let shelf = open(Some(t));
    let current = shelf.draft.as_ref().unwrap();
    assert_eq!(current.text, "First mixed 月\n\nOccupied draft");
    assert_eq!(current.mode, "plan");
    assert_eq!(current.files, ["read.md"]);
    assert_eq!(current.images, ["Shared.png"]);
    assert_eq!(current.annotations, 1);
    assert_eq!(shelf.entries[1].draft.text, "Occupied draft");
    assert_eq!(shelf.entries[1].draft.mode, "chat");
    let mut edge = current.clone();
    edge.text = "x".repeat(15996);
    let mut saved = shelf.entries[1].draft.clone();
    saved.text = "🌙".into();
    assert!(edge.with_appended_text(&saved).is_some());
    edge.text.push('x');
    assert!(edge.with_appended_text(&saved).is_none());
    shelf.change(Change::Remove(second), deadline()).unwrap();
    node("retained", p, t, img);
    open(Some(t)).change(Change::Park, deadline()).unwrap();
    let last = open(Some(t));
    let id = last.entries[0].id.clone();
    last.change(Change::Remove(id), deadline()).unwrap();
    open(None)
        .change(
            Change::SaveProjectDraft("Project-new native Plan".into(), "plan".into()),
            deadline(),
        )
        .unwrap();
    open(None).change(Change::Park, deadline()).unwrap();
    node("verify", p, t, img);
    assert_eq!(
        open(None).draft.as_ref().unwrap().text,
        "Project-new native Plan"
    );
    node("dangling",p,t,img);
    let s=open(Some(t));
    let dangling=s.entries.iter().find(|e|e.draft.text=="Dangling image").unwrap().id.clone();
    s.change(Change::Remove(dangling),deadline()).unwrap();
    assert!(open(Some(t)).entries.iter().all(|e|e.draft.text!="Dangling image"));
}
