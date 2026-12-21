#[test]
fn saved_guidance_preserves_the_original_selected_project_and_workspace() {
    use super::super::closed_code_composer::{
        ColdComposerError as E, OrdinarySavedGuidance as Guidance, SavedGuidanceField as F,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-guidance").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |action: &str| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-guidance.mjs",
                action,
                &data,
                &projects,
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
    run("seed-empty");
    let until = || Instant::now() + Duration::from_secs(5);
    let mut fresh = Guidance::open_empty_workspace(profile.clone(), until()).unwrap();
    assert_eq!(fresh.text(), "Original empty workspace memory");
    fresh.save("  Native empty workspace memory  ", until()).unwrap();
    drop(fresh);
    run("read-empty");
    let ids: serde_json::Value = serde_json::from_slice(&run("seed")).unwrap();
    assert!(matches!(Guidance::open_empty_workspace(profile.clone(), until()), Err(E::Stale)));
    std::fs::write(
        Path::new(&data).join("synthetic-guidance-before.json"),
        run("snapshot"),
    )
    .unwrap();
    let project = ids["project"].as_str().unwrap();
    let task = ids["task"].as_str().unwrap();
    let open = |field| Guidance::open(profile.clone(), project, Some(task), field, until());
    assert!(matches!(
        Guidance::open(
            profile.clone(),
            project,
            Some("different-chat"),
            F::Project,
            until()
        ),
        Err(E::Stale)
    ));
    let mut project_owner = open(F::Project).unwrap();
    let mut prior_memories = open(F::Workspace).unwrap();
    assert_eq!(project_owner.text(), "Original project");
    assert_eq!(prior_memories.text(), "Original memories");
    assert_eq!(
        project_owner.save(&"😀".repeat(2001), until()),
        Err(E::Unsupported)
    );
    project_owner
        .save(" \u{feff}Native instructions · 月\n", until())
        .unwrap();
    assert_eq!(project_owner.text(), "Native instructions · 月");
    assert_eq!(
        prior_memories.save("must not overwrite", until()),
        Err(E::Stale)
    );
    let mut current = open(F::Workspace).unwrap();
    assert_eq!(
        current.save(&"😀".repeat(751), until()),
        Err(E::Unsupported)
    );
    current
        .save(" \tUse local fixtures Ω.\u{feff}", until())
        .unwrap();
    drop((project_owner, prior_memories, current));
    run("verify");
    run("unsupported");
    assert!(matches!(open(F::Workspace), Err(E::Unsupported)));
    assert_eq!(open(F::Project).unwrap().text(), "Native instructions · 月");
    let empty: serde_json::Value = serde_json::from_slice(&run("untouched-project")).unwrap();
    let empty_id = empty["project"].as_str().unwrap();
    let mut first = Guidance::open(profile.clone(), empty_id, None, F::Workspace, until()).unwrap();
    assert_eq!(first.text(), "");
    first.save("First memory before a chat", until()).unwrap();
    assert_eq!(first.text(), "First memory before a chat");
}

#[test]
fn empty_workspace_ambiguous_memory_is_preserved_and_not_admitted() {
    use super::super::closed_code_composer::{ColdComposerError as E, OrdinarySavedGuidance as Guidance};
    use std::{process::Command, time::{Duration,Instant}};
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("cold-guidance-ambiguous").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,projects)=roots.work_rehome_paths().unwrap();
    let result=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-guidance.mjs","seed-empty",&data,&projects]).output().unwrap();
    assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));
    let path=Path::new(&data).join("musebench.sqlite");
    let db=rusqlite::Connection::open(&path).unwrap();
    let original:String=db.query_row("SELECT json FROM app WHERE id=1",[],|row|row.get(0)).unwrap();
    // Add a duplicate key without normalizing the existing JSON bytes.
    let duplicate=format!("{{\"memories\":\"hidden original\",{}", &original[1..]);
    db.execute("UPDATE app SET json=?1 WHERE id=1",[&duplicate]).unwrap();
    drop(db);
    assert!(matches!(Guidance::open_empty_workspace(profile,Instant::now()+Duration::from_secs(5)),Err(E::Unsupported)));
    let db=rusqlite::Connection::open(&path).unwrap();
    let after:String=db.query_row("SELECT json FROM app WHERE id=1",[],|row|row.get(0)).unwrap();
    assert_eq!(after,duplicate);
}
