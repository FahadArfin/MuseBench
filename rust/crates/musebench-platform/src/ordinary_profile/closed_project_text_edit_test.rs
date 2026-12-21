#[cfg(feature = "standalone-image")]
#[test]
fn imported_private_project_text_edit_undo_and_pending_recovery_preserve_external() {
    use crate::ordinary_profile::{ColdComposerError, OrdinaryProjectDocuments, OrdinarySavedNavigation, SavedProjectImport};
    use crate::windows_services::ProjectDirectory;
    use rusqlite::Connection;
    use serde_json::Value;
    use sha2::{Digest,Sha256};
    use std::time::{Duration,Instant};

    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("private-project-text-edit").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    // Use the ordinary outside-folder review. Like the detached rebind fixture,
    // this checkout-bound source must run outside protected import ancestors.
    let external=fixture.root.join("text-edit-source");
    fs::create_dir(&external).unwrap();
    let original=b"\xef\xbb\xbfhello\r\nworld\r\n";
    let changed=b"\xef\xbb\xbfchanged\r\n";
    fs::write(external.join("sample.txt"),original).unwrap();
    let mixed=b"\xef\xbb\xbfalpha\r\nbeta\ngamma\rdelta";
    let normalized=b"\xef\xbb\xbfalpha\nbeta\ngamma\ndelta";
    fs::write(external.join("mixed.txt"),mixed).unwrap();
    fs::write(external.join("config.json"),b"{}").unwrap();
    let deadline=||Instant::now()+Duration::from_secs(15);
    let hash=|bytes:&[u8]|format!("{:x}",Sha256::digest(bytes));
    SavedProjectImport::review(profile.clone(),None,None,
        ProjectDirectory::for_checkpoint_fixture(&external).unwrap(),||true,deadline())
        .unwrap().create(None,None,deadline()).unwrap();
    let (data,_)=roots.work_rehome_paths().unwrap();
    let app:Value={
        let db=Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
        serde_json::from_str(&db.query_row::<String,_,_>("SELECT json FROM app WHERE id=1",[],|row|row.get(0)).unwrap()).unwrap()
    };
    let project=app["activeProject"]["id"].as_str().unwrap().to_owned();
    let local=PathBuf::from(app["activeProject"]["root"].as_str().unwrap()).join("sample.txt");
    assert_ne!(local,external.join("sample.txt"));
    let task=OrdinarySavedNavigation::create_manual(profile.clone(),&project,None,"Edit this local source",deadline()).unwrap();
    let open=||OrdinaryProjectDocuments::open(profile.clone(),&project,&task,deadline()).unwrap();
    let mut documents=open();
    let page=documents.page();
    let index=page.rows.iter().position(|row|row.name=="sample.txt").unwrap();
    let config=page.rows.iter().position(|row|row.name=="config.json").unwrap();
    assert!(page.private_text_scope && page.may_edit_text(index));
    assert!(!page.may_edit_text(config));
    assert!(documents.begin_text_edit(page.generation,config,&hash(b"{}"),deadline()).is_err());
    assert!(documents.begin_text_edit(page.generation,index,&hash(b"different"),deadline()).is_err());
    let mut edit=documents.begin_text_edit(page.generation,index,&hash(original),deadline()).unwrap();
    assert_eq!(edit.text(),"hello\nworld\n");
    let stale=edit.review("stale choice\n").unwrap();
    let review=edit.review("changed\n").unwrap();
    assert_eq!(review.digest(),hash(changed));
    documents.save_text_edit(&mut edit,review,deadline()).unwrap();
    assert_eq!(fs::read(&local).unwrap(),changed);
    assert_eq!(fs::read(external.join("sample.txt")).unwrap(),original);
    assert!(matches!(documents.save_text_edit(&mut edit,stale,deadline()),Err(ColdComposerError::Stale)));

    // An older protected record can be linked only through the exact current
    // file; cancellation must leave that record and both files untouched.
    documents.fixture_make_text_legacy(page.generation,index,deadline()).unwrap();
    let before=crate::ordinary_profile::ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap();
    assert_eq!(before.legacy(),1);
    assert!(before.entries().iter().all(|entry|entry.path()!="sample.txt"));
    let ticket=documents.review_legacy_text_link(page.generation,index,deadline()).unwrap();
    assert_eq!(ticket.path(),"sample.txt");
    assert_eq!(ticket.branch(),None);
    assert_eq!(ticket.original(),original);
    assert_eq!(ticket.replacement(),changed);
    assert!(documents.link_legacy_text(&ticket,deadline(),||false).is_err());
    assert_eq!(crate::ordinary_profile::ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap().legacy(),1);
    assert_eq!(fs::read(&local).unwrap(),changed);
    assert_eq!(fs::read(external.join("sample.txt")).unwrap(),original);
    documents.link_legacy_text(&ticket,deadline(),||true).unwrap();
    assert!(documents.link_legacy_text(&ticket,deadline(),||true).is_err());
    let linked=crate::ordinary_profile::ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap();
    assert_eq!(linked.legacy(),0);
    let linked_index=linked.entries().iter().position(|entry|entry.path()=="sample.txt").unwrap();
    let linked_review=linked.review(linked_index,deadline()).unwrap();
    assert_eq!(linked_review.original(),original);
    assert_eq!(linked_review.replacement(),changed);
    assert_eq!(fs::read(&local).unwrap(),changed);
    drop(linked_review);drop(linked);drop(before);drop(ticket);
    drop(edit);drop(documents);

    let mut documents=open();
    let page=documents.page();
    let index=page.rows.iter().position(|row|row.name=="sample.txt").unwrap();
    let mut edit=documents.begin_text_edit(page.generation,index,&hash(changed),deadline()).unwrap();
    assert_eq!(edit.undo_text(),Some("hello\nworld\n"));
    documents.discard_text_recovery(&mut edit,deadline()).unwrap();
    assert!(edit.undo_text().is_none());
    drop(edit);
    let mut edit=documents.begin_text_edit(page.generation,index,&hash(changed),deadline()).unwrap();
    assert!(edit.undo_text().is_none());
    let undo=edit.review("hello\nworld\n").unwrap();
    documents.save_text_edit(&mut edit,undo,deadline()).unwrap();
    assert_eq!(fs::read(&local).unwrap(),original);

    // A competing reader prevents exclusive admission before the saved undo
    // slot changes. The prior committed backup and current bytes survive.
    let held=documents.open_text_edit_preview(&edit,deadline()).unwrap();
    let attempt=edit.review("uncertain copy\n").unwrap();
    assert!(matches!(documents.save_text_edit(&mut edit,attempt,deadline()),Err(ColdComposerError::Stale)));
    assert_eq!(edit.undo_text(),Some("changed\n"));
    assert!(edit.recovery_text().is_none());
    let previous=documents.review_protected_text("sample.txt",deadline()).unwrap();
    assert!(previous.committed());
    assert_eq!(previous.original(),"changed\n");
    assert_eq!(previous.replacement(),"hello\nworld\n");
    assert_eq!(fs::read(&local).unwrap(),original);
    drop(previous);drop(held);

    // A simulated failure after pending admission remains uncertain and keeps
    // the protected current-operation recovery record; no retry is allowed.
    documents.fixture_interrupt_text_after_admission();
    let attempt=edit.review("uncertain copy\n").unwrap();
    assert!(matches!(documents.save_text_edit(&mut edit,attempt,deadline()),Err(ColdComposerError::Unknown)));
    assert!(edit.recovery_text().unwrap().contains("uncertain copy"));
    assert!(edit.review("blind retry").is_err());
    drop(edit);drop(documents);
    assert_eq!(fs::read(&local).unwrap(),original);
    let other_task=OrdinarySavedNavigation::create_manual(profile.clone(),&project,Some(&task),"Another chat",deadline()).unwrap();
    let documents=OrdinaryProjectDocuments::open(profile.clone(),&project,&other_task,deadline()).unwrap();
    let page=documents.page();
    let index=page.rows.iter().position(|row|row.name=="sample.txt").unwrap();
    let recovered=documents.begin_text_edit(page.generation,index,&hash(original),deadline()).unwrap();
    assert!(recovered.recovery_text().unwrap().contains("uncertain copy"));
    assert!(recovered.review("blind retry").is_err());
    drop(recovered);
    fs::remove_file(&local).unwrap();
    let review=documents.review_protected_text("sample.txt",deadline()).unwrap();
    assert_eq!(review.path(),"sample.txt");
    assert!(!review.committed());
    assert_eq!(review.original(),"hello\nworld\n");
    assert_eq!(review.replacement(),"uncertain copy\n");
    assert!(review.report().contains("uncertain copy"));
    assert!(!review.digest().is_empty());
    let stale_review=documents.review_protected_text("sample.txt",deadline()).unwrap();
    assert_eq!(review.digest(),stale_review.digest());
    documents.discard_protected_text(&review,deadline()).unwrap();
    assert!(matches!(documents.discard_protected_text(&stale_review,deadline()),Err(ColdComposerError::Stale)));
    assert!(!local.exists());
    assert_eq!(fs::read(external.join("sample.txt")).unwrap(),original);
    drop(documents);

    // Review and save line-ending normalization without changing text, then
    // reopen and review byte-exact undo of the mixed preimage.
    let mixed_local=local.with_file_name("mixed.txt");
    let mut documents=OrdinaryProjectDocuments::open(profile.clone(),&project,&other_task,deadline()).unwrap();
    let page=documents.page();
    let index=page.rows.iter().position(|row|row.name=="mixed.txt").unwrap();
    let mut edit=documents.begin_text_edit(page.generation,index,&hash(mixed),deadline()).unwrap();
    assert!(edit.normalizes_line_endings());
    assert_eq!(edit.text(),"alpha\nbeta\ngamma\ndelta");
    let review=edit.review(edit.text()).unwrap();
    assert_eq!(review.digest(),hash(normalized));
    assert_eq!(fs::read(&mixed_local).unwrap(),mixed);
    documents.save_text_edit(&mut edit,review,deadline()).unwrap();
    assert_eq!(fs::read(&mixed_local).unwrap(),normalized);
    assert!(!edit.normalizes_line_endings());
    drop(edit);drop(documents);
    let mut documents=OrdinaryProjectDocuments::open(profile.clone(),&project,&other_task,deadline()).unwrap();
    let page=documents.page();
    let index=page.rows.iter().position(|row|row.name=="mixed.txt").unwrap();
    let mut edit=documents.begin_text_edit(page.generation,index,&hash(normalized),deadline()).unwrap();
    let undo=edit.review_undo().unwrap();
    assert!(undo.restores_original_bytes());
    assert_eq!(undo.digest(),hash(mixed));
    documents.save_text_edit(&mut edit,undo,deadline()).unwrap();
    assert_eq!(fs::read(&mixed_local).unwrap(),mixed);
    assert_eq!(fs::read(external.join("mixed.txt")).unwrap(),mixed);
}
#[cfg(feature = "standalone-image")]
#[test]
fn tracked_checkout_text_edit_preserves_index_and_rejects_stale_branch() {
    use crate::ordinary_profile::{OrdinaryProjectDocuments, ProjectTextBackups};
    use sha2::{Digest,Sha256};
    use std::{process::Command,time::{Duration,Instant}};

    // Existing disposable controller fixture creates a normal, non-private
    // project and selected manual chat. Git is initialized only in that root.
    let fixture=short_git_fixture();
    let profile=Arc::new(fixture.create("checkout-text").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,new_projects)=roots.work_rehome_paths().unwrap();
    let profile_path=normalized_path(&roots.handles.directories[1].file,0).unwrap();
    let projects=profile_path.strip_prefix(r"\\?\").unwrap();
    let seeded=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-project-checks.mjs","seed",&data,projects,&new_projects]).output().unwrap();
    assert!(seeded.status.success(),"{}",String::from_utf8_lossy(&seeded.stderr));
    let seed:serde_json::Value=serde_json::from_slice(&seeded.stdout).unwrap();
    let project=seed["project"].as_str().unwrap();
    let task=seed["task"].as_str().unwrap();
    let root=Path::new(seed["root"].as_str().unwrap());
    let git=|args:&[&str]| {
        let output=Command::new("git").env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
            .args(["-c","core.hooksPath=NUL","-c","commit.gpgsign=false"])
            .arg("-C").arg(root).args(args).output().unwrap();
        assert!(output.status.success(),"git {args:?}: {}",String::from_utf8_lossy(&output.stderr));
        output.stdout
    };
    git(&["init","-q","-b","main"]);
    let original=b"first\r\nsecond\r\n";
    let changed=b"first\r\nedited\r\n";
    fs::write(root.join("tracked.txt"),original).unwrap();
    fs::write(root.join("untracked.txt"),b"untracked\n").unwrap();
    fs::write(root.join("credentials.txt"),b"synthetic placeholder\n").unwrap();
    git(&["-c","core.autocrlf=false","add","--","tracked.txt","credentials.txt"]);
    git(&["-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-q","-m","synthetic fixture"]);
    git(&["branch","other"]);
    let index_before=fs::read(root.join(".git/index")).unwrap();
    let hash=|bytes:&[u8]|format!("{:x}",Sha256::digest(bytes));
    let deadline=||Instant::now()+Duration::from_secs(30);
    let mut documents=OrdinaryProjectDocuments::open(profile.clone(),project,task,deadline()).unwrap();
    let page=documents.page();
    let tracked=page.rows.iter().position(|row|row.name=="tracked.txt").unwrap();
    let untracked=page.rows.iter().position(|row|row.name=="untracked.txt").unwrap();
    let protected=page.rows.iter().position(|row|row.name=="credentials.txt").unwrap();
    assert!(page.checkout_text_scope && page.may_edit_text(tracked));
    assert!(!page.may_edit_text(untracked));
    assert!(!page.may_edit_text(protected));
    assert!(documents.begin_text_edit(page.generation,protected,&hash(b"synthetic placeholder\n"),deadline()).is_err());
    assert!(documents.begin_text_edit(page.generation,untracked,&hash(b"untracked\n"),deadline()).is_err());
    let mut edit=documents.begin_text_edit(page.generation,tracked,&hash(original),deadline()).unwrap();
    assert_eq!(edit.checkout_branch(),Some("main"));
    let review=edit.review("first\nedited\n").unwrap();
    assert_eq!(fs::read(root.join("tracked.txt")).unwrap(),original);
    documents.save_text_edit(&mut edit,review,deadline()).unwrap();
    assert_eq!(fs::read(root.join("tracked.txt")).unwrap(),changed);
    assert_eq!(fs::read(root.join(".git/index")).unwrap(),index_before);
    let listed=ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap();
    let saved_index=listed.entries().iter().position(|entry|
        entry.path()=="tracked.txt" && entry.branch()==Some("main")).expect("saved branch backup");
    use crate::windows_services::ProjectRecoveryDestination;
    let pending_copy = listed.review(saved_index, deadline()).unwrap();
    let undo=edit.review_undo().unwrap();
    documents.save_text_edit(&mut edit,undo,deadline()).unwrap();
    let stale_path = fixture.root.join("superseded.txt");
    let target = ProjectRecoveryDestination::for_fixture(&stale_path).unwrap();
    assert!(pending_copy.export(false, target, deadline(), || true).is_err());
    assert!(!stale_path.exists());
    assert_eq!(fs::read(root.join("tracked.txt")).unwrap(),original);
    assert_eq!(fs::read(root.join(".git/index")).unwrap(),index_before);
    assert!(listed.review(saved_index,deadline()).is_err(),"undo replaced the reviewed backup slot");
    let stale=edit.review("stale branch\n").unwrap();
    // Change branch identity without changing the commit, index, or file bytes.
    git(&["symbolic-ref","HEAD","refs/heads/other"]);
    assert_eq!(fs::read(root.join("tracked.txt")).unwrap(),original);
    assert!(documents.save_text_edit(&mut edit,stale,deadline()).is_err());
    assert_eq!(fs::read(root.join("tracked.txt")).unwrap(),original);
    assert_eq!(fs::read(root.join(".git/index")).unwrap(),index_before);
    let backups=ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap();
    let prior=backups.entries().iter().position(|entry|
        entry.path()=="tracked.txt" && entry.branch()==Some("main")).expect("old branch backup remains reviewable");
    let review=backups.review(prior,deadline()).unwrap();
    // The undo was the last saved operation: its preimage is the edited file.
    assert_eq!(review.original(),changed.as_slice());
    assert_eq!(review.replacement(),original.as_slice());
    drop(review);drop(backups);drop(edit);drop(documents);

    // Backup review does not need, recreate, or alter the original path.
    let source=root.join("tracked.txt");
    let moved=root.join("tracked-moved.txt");
    fs::rename(&source,&moved).unwrap();
    let missing=ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap();
    let prior=missing.entries().iter().position(|entry|
        entry.path()=="tracked.txt" && entry.branch()==Some("main")).unwrap();
    let review=missing.review(prior,deadline()).unwrap();
    assert_eq!(review.original(),changed.as_slice());
    assert_eq!(review.replacement(),original.as_slice());
    assert!(!source.exists());
    assert_eq!(fs::read(&moved).unwrap(),original);
    drop(review);drop(missing);
    let sentinel=b"different synthetic replacement\n";
    fs::write(&source,sentinel).unwrap();
    let replaced=ProjectTextBackups::inspect(profile.clone(),deadline()).unwrap();
    let prior=replaced.entries().iter().position(|entry|
        entry.path()=="tracked.txt" && entry.branch()==Some("main")).unwrap();
    let review=replaced.review(prior,deadline()).unwrap();
    assert_eq!(review.original(),changed.as_slice());
    assert_eq!(review.replacement(),original.as_slice());
    let cancelled = fixture.root.join("cancelled.txt");
    let target = ProjectRecoveryDestination::for_fixture(&cancelled).unwrap();
    let polls = std::cell::Cell::new(0);
    assert!(review.export(false, target, deadline(), || {
        polls.set(polls.get()+1);
        polls.get() < 3
    }).is_err());
    assert!(!cancelled.exists());
    for (replacement, name, expected) in [
        (false, "before.txt", changed.as_slice()),
        (true, "after.txt", original.as_slice()),
    ] {
        let path = fixture.root.join(name);
        let target = ProjectRecoveryDestination::for_fixture(&path).unwrap();
        assert_eq!(review.export(replacement, target, deadline(), || true).unwrap(), expected.len());
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert!(ProjectRecoveryDestination::for_fixture(&path).is_err());
    }
    assert_eq!(fs::read(&source).unwrap(),sentinel);
    assert_eq!(fs::read(&moved).unwrap(),original);
    assert_eq!(fs::read(root.join("untracked.txt")).unwrap(),b"untracked\n");
    assert_eq!(fs::read(root.join("credentials.txt")).unwrap(),b"synthetic placeholder\n");
}

#[cfg(feature = "standalone-image")]
#[test]
fn managed_checkout_text_edit_preserves_external_stage_and_rejects_replayed_reviews() {
    use crate::ordinary_profile::{OrdinaryProjectDocuments, OrdinarySavedNavigation};
    use sha2::{Digest, Sha256};
    use std::{process::Command, time::{Duration, Instant}};

    let fixture = short_git_fixture();
    let profile = Arc::new(fixture.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, new_projects) = roots.work_rehome_paths().unwrap();
    let path = normalized_path(&roots.handles.directories[1].file, 0).unwrap();
    let projects = path.strip_prefix(r"\\?\").unwrap();
    let seed = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-git-create.mjs", "setup-seed", &data, projects, &new_projects])
        .output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let row: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
    let root = Path::new(row["path"].as_str().unwrap());
    let project = row["project"].as_str().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(45);
    let task = OrdinarySavedNavigation::create_manual(
        profile.clone(), project, None, "Edit tracked checkout", deadline(),
    ).unwrap();
    let mut docs = OrdinaryProjectDocuments::open(profile.clone(), project, &task, deadline()).unwrap();
    let page = docs.page();
    assert!(page.checkout_text_scope);
    let notes = page.rows.iter().position(|row| row.name == "notes").unwrap();
    docs.enter(page.generation, notes, deadline()).unwrap();
    let page = docs.page();
    let index = page.rows.iter().position(|row| row.name == "input.txt").unwrap();
    assert!(page.may_edit_text(index));
    let path = root.join("notes/input.txt");
    let original = fs::read(&path).unwrap();
    let digest = format!("{:x}", Sha256::digest(&original));
    let mut edit = docs.begin_text_edit(page.generation, index, &digest, deadline()).unwrap();
    assert_eq!(edit.checkout_branch(), Some("native/setup"));
    let other = docs.begin_text_edit(page.generation, index, &digest, deadline()).unwrap();
    let replay = other.review("different review\n").unwrap();
    assert!(docs.save_text_edit(&mut edit, replay, deadline()).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    let review = edit.review("local edit\n").unwrap();
    docs.save_text_edit(&mut edit, review, deadline()).unwrap();
    let stale = edit.review("must not save\n").unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git").arg("-C").arg(root)
            .env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "NUL")
            .args(["-c","core.hooksPath=NUL"]).args(args).output().unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        result.stdout
    };
    assert_eq!(git(&["show", ":notes/input.txt"]), original);
    git(&["add", "--", "notes/input.txt"]);
    assert!(docs.save_text_edit(&mut edit, stale, deadline()).is_err());
    assert_eq!(git(&["show", ":notes/input.txt"]), b"local edit\n");
    assert_eq!(fs::read(&path).unwrap(), b"local edit\n");
}
