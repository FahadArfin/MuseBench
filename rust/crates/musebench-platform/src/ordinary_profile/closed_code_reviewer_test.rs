#[test]
fn original_git_reviewer_uses_a_separate_read_only_job_and_cancels_its_own_child() {
    use super::super::closed_code_composer::{
        OrdinarySavedNavigation as Nav, SavedReviewerRequest,
    };
    use crate::process::{OrdinaryWorker, SavedTurnProgress};
    use crate::windows_services::VerifiedMuseExecutable;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-reviewer").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(8);
    let original = |action: &str, args: &[&str]| -> serde_json::Value {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-reviewer.mjs",
                action,
                &data,
                &projects,
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let ids = original("seed", &[]);
    let project = ids["project"].as_str().unwrap();
    let parent = ids["parent"].as_str().unwrap();
    let review = || {
        SavedReviewerRequest::inspect(
            profile.clone(),
            project,
            parent,
            "correctness",
            "Does the selected file describe this fixture?",
            until(),
        )
    };
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let stopped = AtomicBool::new(true);
        assert!(OrdinaryWorker::run_saved_reviewer(
            review().unwrap(),
            image.clone(),
            selection,
            &stopped,
            |_| ()
        )
        .is_err());
        assert_eq!(
            original("parent", &[parent])["children"],
            serde_json::json!([])
        );
        let stale=review().unwrap();
        let source=Path::new(&projects).join("review-fixture/source.txt");
        let previous=std::fs::read(&source).unwrap();
        std::fs::write(&source,b"Changed while the review was open.").unwrap();
        assert!(OrdinaryWorker::run_saved_reviewer(stale,image.clone(),selection,&AtomicBool::new(false),|_|()).is_err());
        std::fs::write(&source,&previous).unwrap();
        assert_eq!(original("parent",&[parent])["children"],serde_json::json!([]));
        for (index, cancel) in [false, true, false].into_iter().enumerate() {
            let request = review().unwrap();
            assert_eq!(request.revision(), ids["revision"]);
            let stop = AtomicBool::new(false);
            let mut events = Vec::new();
            let result=request.original_public_fixture(image.clone(),selection,&stop,|event|{
                events.push(format!("{event:?}"));
                if cancel && matches!(event,SavedTurnProgress::Accepted){stop.store(true,Ordering::Release);}
            });
            assert_eq!(events, ["Checking", "Probe", "Probe", "Probe", "Probe", "Admitted", "Started", "Accepted"]);
            assert!(result.cleanup_confirmed);
            assert_eq!(
                result.result,
                if cancel { "cancelled" } else { "completed" }
            );
            let child = original("verify", &[parent, &result.prompt_id, &result.result]);
            assert_eq!(child["slots"], index + 1);
            assert!(SavedReviewerRequest::inspect(
                profile.clone(),
                project,
                child["id"].as_str().unwrap(),
                "tests",
                "Nested?",
                until()
            )
            .is_err());
            assert_eq!(
                Nav::select(
                    profile.clone(),
                    Some(project),
                    child["id"].as_str(),
                    project,
                    Some(parent),
                    until()
                )
                .unwrap()
                .as_deref(),
                Some(parent)
            );
            assert_eq!(
                original("parent", &[parent])["children"]
                    .as_array()
                    .unwrap()
                    .len(),
                index + 1
            );
        }
        assert!(review().is_err());
        crate::ordinary_profile::ReviewedReviewerStop::review(profile.clone(),project,parent,until()).unwrap().original_public_fixture();
    });
}

#[test]
fn original_managed_checkout_selection_and_reviewer_keep_parent_and_child_projects_distinct(){
    use super::super::closed_code_composer::{OrdinarySavedNavigation as Nav,SavedReviewerRequest,SavedWorktreeChoice};
    use crate::process::OrdinaryWorker;
    use crate::windows_services::VerifiedMuseExecutable;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration,Instant};
    let f=short_git_fixture();
    let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let(data,projects)=roots.work_rehome_paths().unwrap();
    let until=||Instant::now()+Duration::from_secs(8);
    let original=|mode:&str,args:&[&str]|->serde_json::Value{
        let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-managed-review.mjs",mode,&data,&projects]).args(args).output().unwrap();
        assert!(out.status.success(),"{mode}: {}",String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed=original("seed",&[]);
    let project=seed["project"].as_str().unwrap();let parent=seed["parent"].as_str().unwrap();
    let checkout=seed["checkout"].as_str().unwrap();let folder=Path::new(seed["folder"].as_str().unwrap());
    let choices=||SavedReviewerRequest::checkout_choices(profile.clone(),project,parent,until()).unwrap();
    assert_eq!(choices().iter().map(|v|&v.0).collect::<Vec<_>>(),[project,checkout]);
    let inspect=|| SavedReviewerRequest::inspect_checkout(profile.clone(),project,parent,checkout,"correctness","What evidence does this checkout contain?",until());
    let managed=||SavedWorktreeChoice::inspect(profile.clone(),project,Some(parent),until()).unwrap();
    let all=managed();assert_eq!(all.len(),2);
    let registered=all.iter().find(|row|row.id()==seed["record"]["id"].as_str().unwrap()).unwrap();
    assert_eq!(registered.open(until()).unwrap(),checkout);
    assert_eq!(original("selected",&[project,parent,checkout])["branch"],"review/independent");
    assert_eq!(Nav::select(profile.clone(),Some(checkout),None,project,Some(parent),until()).unwrap().as_deref(),Some(parent));
    let pointer=folder.join(".git");let authentic=std::fs::read(&pointer).unwrap();
    std::fs::write(&pointer,b"gitdir: C:/unowned/other\n").unwrap();
    assert_eq!(choices().len(),1);assert!(inspect().is_err());
    std::fs::write(pointer,&authentic).unwrap();
    let file=folder.join("review.txt");let body=std::fs::read(&file).unwrap();
    let stale=inspect().unwrap();std::fs::write(&file,b"Target changed after review.").unwrap();
    assert!(inspect().is_err());
    VerifiedMuseExecutable::with_inert_saved_turn(|image,selection|{
        assert!(OrdinaryWorker::run_saved_reviewer(stale,image.clone(),selection,&AtomicBool::new(false),|_|()).is_err());
        std::fs::write(&file,&body).unwrap();
        let ready=inspect().unwrap();assert_eq!(ready.workspace_root(),seed["folder"]);
        assert_eq!(ready.revision(),seed["revision"]);
        let result=OrdinaryWorker::run_saved_reviewer(ready,image.clone(),selection,&AtomicBool::new(false),|_|()).unwrap();
        assert_eq!(result.result,"completed");
    });
    let saved=original("verify",&[project,parent,checkout]);
    assert_eq!(saved["revision"],seed["revision"]);
    assert_eq!(Nav::select(profile.clone(),Some(checkout),saved["id"].as_str(),project,Some(parent),until()).unwrap().as_deref(),Some(parent));
    let second=managed().into_iter().find(|row|row.id()==seed["unopened"].as_str().unwrap()).unwrap();
    let new_id=second.open(until()).unwrap();
    assert_ne!(new_id,second.id());
    assert_eq!(original("selected",&[project,parent,&new_id])["branch"],"review/not-yet-open");
}

include!("closed_project_lessons_test.rs");
include!("closed_project_check_interrupted_test.rs");
include!("closed_project_console_test.rs");
include!("closed_code_refresh_test.rs");

#[test]
fn staged_status_reads_two_independent_git_packs_and_rejects_changed_bytes() {
    use super::super::closed_code_composer::fixture_staged_status;
    use std::{fs,io::Write,process::{Command,Stdio},time::{Duration,Instant}};
    let fixture=short_git_fixture();
    let profile=Arc::new(fixture.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let projects=normalized_path(&roots.handles.directories[1].file,0).unwrap();
    let repo=Path::new(projects.strip_prefix(r"\\?\").unwrap()).join("packed");
    let source=fixture.root.join("pack-source");
    let empty=fixture.root.join("empty");
    for dir in [&repo,&source,&empty] { fs::create_dir(dir).unwrap(); }
    let git=|dir:&Path,args:&[&str],input:&str| {
        let mut process=Command::new(r"C:\Program Files\Git\cmd\git.exe");
        process.current_dir(dir).args(["-c","core.autocrlf=false","-c","gc.auto=0"])
            .arg("-c").arg(format!("core.hooksPath={}",empty.display())).args(args)
            .env_clear().env("SystemRoot",std::env::var_os("SystemRoot").unwrap())
            .env("HOME",&empty).env("TEMP",&empty).env("TMP",&empty)
            .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
            .env("GIT_TEMPLATE_DIR",&empty).env("GIT_TERMINAL_PROMPT","0")
            .env("GIT_AUTHOR_NAME","Fixture").env("GIT_COMMITTER_NAME","Fixture")
            .env("GIT_AUTHOR_EMAIL","fixture@example.invalid").env("GIT_COMMITTER_EMAIL","fixture@example.invalid");
        let mut child=process.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out=child.wait_with_output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    for dir in [&repo,&source] {
        git(dir,&["init","-q","-b","main"],"");
        fs::write(dir.join("sample.txt"),b"one\n").unwrap();
        git(dir,&["add","--","sample.txt"],"");
    }
    let tree=git(&source,&["write-tree"],"");
    let commit=git(&source,&["commit-tree",&tree,"-m","fixture"],"");
    let objects=repo.join(".git/objects");
    let pack=objects.join("pack/pack");
    let mut packs=Vec::new();
    for id in [&tree,&commit] {
        let suffix=git(&source,&["pack-objects",pack.to_str().unwrap()],&format!("{id}\n"));
        assert!(!objects.join(&id[..2]).join(&id[2..]).exists());
        packs.push(objects.join(format!("pack/pack-{suffix}.pack")));
    }
    assert_ne!(packs[0],packs[1]);
    fs::write(repo.join(".git/refs/heads/main"),format!("{commit}\n")).unwrap();
    let inspect=||fixture_staged_status(&roots,repo.to_str().unwrap(),Instant::now()+Duration::from_secs(5)).unwrap();
    assert_eq!(inspect(),Some(false));
    fs::write(repo.join("sample.txt"),b"two\n").unwrap();
    assert_eq!(inspect(),Some(false));
    git(&repo,&["add","--","sample.txt"],"");
    assert_eq!(inspect(),Some(true));
    // Preserve Git's read-only pack files. Use a separate fresh repository
    // for the damaged pair so no retained handle or scanner can affect setup.
    let damaged=repo.with_file_name("damaged");
    fs::create_dir(&damaged).unwrap();
    git(&damaged,&["init","-q","-b","main"],"");
    for rel in ["sample.txt",".git/index",".git/refs/heads/main"] {
        fs::copy(repo.join(rel),damaged.join(rel)).unwrap();
    }
    for (i,path) in packs.iter().enumerate() {
        let target=damaged.join(".git/objects/pack").join(path.file_name().unwrap());
        fs::copy(path.with_extension("idx"),target.with_extension("idx")).unwrap();
        let mut bytes=fs::read(path).unwrap();
        if i==0 {bytes[13]^=1;}
        fs::write(target,bytes).unwrap();
    }
    assert_eq!(fixture_staged_status(&roots,damaged.to_str().unwrap(),Instant::now()+Duration::from_secs(5)).unwrap(),None);
}

fn short_git_fixture()->Fixture{
    let seed_dir=Fixture::new();
    // Git for Windows limits the length of GIT_DIR even with core.longpaths.
    // Keep the fresh profile under this checkout's artifacts with a shorter name.
    let artifacts=seed_dir.root.parent().unwrap().parent().unwrap();
    assert_eq!(artifacts.file_name().unwrap(),"artifacts");
    let suffix=seed_dir.root.file_name().unwrap().to_str().unwrap();
    let root=artifacts.join(format!("mw-{}",&suffix[3..15]));
    std::fs::create_dir(&root).unwrap();
    Fixture{root,local:seed_dir.local,roaming:seed_dir.roaming}
}

#[test]
fn pinned_git_creates_and_recovers_original_managed_worktrees_without_changing_the_source(){
    use super::super::closed_code_composer::{SavedGitCreation,SavedWorktreeChoice};
    use std::time::{Instant,Duration};use std::process::Command;
    let f=short_git_fixture();let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,new_projects)=roots.work_rehome_paths().unwrap();
    let path=normalized_path(&roots.handles.directories[1].file,0).unwrap();
    let projects=path.strip_prefix(r"\\?\").unwrap();
    let original=|mode:&str,args:&[&str]|->serde_json::Value{
        let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-git-create.mjs",mode,&data,projects,&new_projects]).args(args).output().unwrap();
        assert!(out.status.success(),"{mode}: {}",String::from_utf8_lossy(&out.stderr));serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed=original("seed",&[]);let project=seed["project"].as_str().unwrap();let task=seed["parent"].as_str().unwrap();
    let archive=seed["archive"].as_str().unwrap();let d=||Instant::now()+Duration::from_secs(90);
    for (branch,mode,key)in [("native/created","created","commit"),("native/recovered","recovered","archiveCommit")]{
        let choices=SavedWorktreeChoice::inspect(profile.clone(),project,Some(task),d()).unwrap();
        let partial=choices.iter().find(|v|v.branch()=="retained/incomplete").unwrap();
        assert!(partial.incomplete());assert!(partial.open(d()).is_err());
        let recovery=if mode=="recovered"{Some(choices.iter().find(|v|v.id()==archive&&v.has_archive()).unwrap())}else{None};
        let review=SavedGitCreation::inspect(profile.clone(),project,Some(task),branch,"HEAD",recovery,d()).unwrap_or_else(|e|panic!("review {mode}: {e:?}"));
        assert_eq!(review.commit(),seed[key].as_str().unwrap());
        assert_eq!(review.files().map(|(path,_,_)|path).collect::<Vec<_>>(),["local.bin","notes/input.txt"]);
        let destination=review.create(d()).unwrap_or_else(|e|panic!("create {mode}: {e:?}"));
        assert!(review.create(d()).is_err());
        let proof=original(mode,&[task,project,archive]);assert_eq!(proof["project"],destination);
        assert_ne!(proof["worktree"],destination);
        assert_eq!(proof["restored"],task);
    }
}

#[test]
fn pinned_git_archives_reviewed_dirty_and_untracked_files_and_rejects_stale_inventory(){
    use super::super::closed_code_composer::{SavedGitArchive,SavedGitRestore,SavedWorktreeChoice};
    use std::time::{Instant,Duration};use std::process::Command;
    let f=short_git_fixture();let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,new_projects)=roots.work_rehome_paths().unwrap();
    let path=normalized_path(&roots.handles.directories[1].file,0).unwrap();let projects=path.strip_prefix(r"\\?\").unwrap();
    let original=|mode:&str,args:&[&str]|->serde_json::Value{
        let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-git-create.mjs",mode,&data,projects,&new_projects]).args(args).output().unwrap();
        assert!(out.status.success(),"{mode}: {}",String::from_utf8_lossy(&out.stderr));serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed=original("archive-seed",&[]);let project=seed["project"].as_str().unwrap();let id=seed["worktree"].as_str().unwrap();
    let root=Path::new(seed["path"].as_str().unwrap());let d=||Instant::now()+Duration::from_secs(120);
    let choice=SavedWorktreeChoice::inspect(profile.clone(),project,None,d()).unwrap().into_iter().find(|c|c.id()==id).unwrap();
    let review=||SavedGitArchive::inspect(profile.clone(),project,None,&choice,d()).unwrap();
    let stale=review();
    assert_eq!(stale.files().map(|(path,state,_)|(path,state)).collect::<std::collections::BTreeMap<_,_>>(),
        [("local.bin","Deleted"),("notes/input.txt","Modified"),("staged-delete.txt","Removed from index"),("untracked.bin","Untracked")].into_iter().collect());
    std::fs::write(root.join("changed.txt"),"An addition after review").unwrap();
    assert!(stale.archive(d()).is_err());
    std::fs::remove_file(root.join("changed.txt")).unwrap();drop(stale);
    let collision=review();let reference=collision.reference();
    let git=|args:&[&str]|{let o=Command::new("git").arg("-C").arg(root).args(args).output().unwrap();assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));String::from_utf8(o.stdout).unwrap().trim().to_owned()};
    git(&["update-ref",&reference,seed["head"].as_str().unwrap()]);
    assert!(collision.archive(d()).is_err());assert_eq!(git(&["rev-parse",&reference]),seed["head"]);drop(collision);
    let plan=review();let reference=plan.reference();let commit=plan.archive(d()).expect("confirm reviewed native dirty archive");
    assert!(plan.archive(d()).is_err());drop(plan);
    let proof=original("archive-check",&[id,&commit,&reference]);
    assert_eq!(proof["head"],seed["head"]);assert_eq!(proof["staged"],seed["staged"]);
    let archived=SavedWorktreeChoice::inspect(profile.clone(),project,None,d()).unwrap().into_iter().find(|c|c.id()==id).unwrap();
    let restore=SavedGitRestore::inspect(profile.clone(),project,None,&archived,d()).unwrap();assert_eq!(restore.reference(),reference);
    restore.restore(d()).unwrap();assert!(restore.restore(d()).is_err());drop(restore);
    let ready=original("restore-check",&[id,&commit,&reference]);assert_eq!(ready,proof);
}

#[test]
fn native_archive_recovery_preserves_distinct_staged_and_working_text() {
    use super::super::closed_code_composer::{SavedGitArchive, SavedGitCreation, SavedWorktreeChoice};
    use std::{process::Command, time::{Duration,Instant}};
    let fixture=short_git_fixture();
    let profile=Arc::new(fixture.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,new_projects)=roots.work_rehome_paths().unwrap();
    let path=normalized_path(&roots.handles.directories[1].file,0).unwrap();
    let projects=path.strip_prefix(r"\\?\").unwrap();
    let seeded=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-git-create.mjs","archive-seed",&data,projects,&new_projects]).output().unwrap();
    assert!(seeded.status.success(),"{}",String::from_utf8_lossy(&seeded.stderr));
    let seed:serde_json::Value=serde_json::from_slice(&seeded.stdout).unwrap();
    let project=seed["project"].as_str().unwrap(); let id=seed["worktree"].as_str().unwrap();
    let source=Path::new(seed["path"].as_str().unwrap());
    let deadline=||Instant::now()+Duration::from_secs(120);
    let git=|dir:&Path,args:&[&str]| {
        let result=Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr)); result.stdout
    };
    // archive-seed creates different staged and working versions of this tracked file.
    let staged=git(source,&["show",":notes/input.txt"]);
    let working=std::fs::read(source.join("notes/input.txt")).unwrap();
    assert_eq!(staged,"User-staged 🦊\n".as_bytes());
    assert_eq!(working,"Working edit 🦉\n".as_bytes());
    let source_index=git(source,&["ls-files","--stage"]);
    let head=seed["head"].as_str().unwrap();
    let choice=SavedWorktreeChoice::inspect(profile.clone(),project,None,deadline()).unwrap()
        .into_iter().find(|row|row.id()==id).unwrap();
    let archive=SavedGitArchive::inspect(profile.clone(),project,None,&choice,deadline()).unwrap();
    let archived_commit=archive.archive(deadline()).unwrap(); drop(archive);
    let parents=git(source,&["rev-list","--parents","-n","1",&archived_commit]);
    let parents=std::str::from_utf8(&parents).unwrap().split_whitespace().collect::<Vec<_>>();
    assert_eq!(parents.len(),3); assert_eq!(parents[1],head);
    assert_eq!(git(source,&["show",&format!("{}:notes/input.txt",parents[2])]),staged);
    let archived=SavedWorktreeChoice::inspect(profile.clone(),project,None,deadline()).unwrap()
        .into_iter().find(|row|row.id()==id && row.has_archive()).unwrap();
    let recovery=SavedGitCreation::inspect(profile.clone(),project,None,"native/recovered-staged","HEAD",Some(&archived),deadline()).unwrap();
    assert_eq!(recovery.commit(),head);
    let destination=PathBuf::from(recovery.destination());
    recovery.create(deadline()).unwrap();
    assert_eq!(git(&destination,&["rev-parse","HEAD"]),format!("{head}\n").as_bytes());
    assert_eq!(git(&destination,&["branch","--show-current"]),b"native/recovered-staged\n");
    assert_eq!(git(&destination,&["show",":notes/input.txt"]),staged);
    assert_eq!(git(&destination,&["ls-files","--stage"]),source_index);
    assert_eq!(std::fs::read(destination.join("notes/input.txt")).unwrap(),working);
    assert_eq!(git(source,&["rev-parse","HEAD"]),format!("{head}\n").as_bytes());
    assert_eq!(git(source,&["ls-files","--stage"]),source_index);
    assert_eq!(git(source,&["show",":notes/input.txt"]),staged);
    assert_eq!(std::fs::read(source.join("notes/input.txt")).unwrap(),working);
}

#[test]
fn selected_managed_checkout_unstages_exact_review_and_preserves_working_changes() {
    use super::super::closed_code_composer::SavedWorktreeChoice;
    use std::{time::{Instant,Duration},process::Command};
    let f=short_git_fixture();let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();let (data,new_projects)=roots.work_rehome_paths().unwrap();let path=normalized_path(&roots.handles.directories[1].file,0).unwrap();let projects=path.strip_prefix(r"\\?\").unwrap();
    let original=|mode:&str,args:&[&str]|->serde_json::Value{
        let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-git-create.mjs",mode,&data,projects,&new_projects]).args(args).output().unwrap();
        assert!(out.status.success(),"{mode}: {}",String::from_utf8_lossy(&out.stderr));serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed=original("setup-seed",&[]);let project=seed["project"].as_str().unwrap();let root=Path::new(seed["path"].as_str().unwrap());
    let folder = root.to_path_buf();
    let d = || Instant::now() + Duration::from_secs(30);
    let choice = || SavedWorktreeChoice::inspect_picker(profile.clone(), project, None, d())
        .unwrap().0.unwrap().into_iter().find(|row| row.selected_checkout()).unwrap();
    let git=|args:&[&str]| {
        let out=Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
            .args(["-c","core.autocrlf=false","-c","core.hooksPath=NUL"]).args(args)
            .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
            .env("GIT_TERMINAL_PROMPT","0").output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let file = folder.join("notes/input.txt");
    let baseline = std::fs::read(&file).unwrap();
    std::fs::write(&file,b"staged\n").unwrap();
    git(&["add","--","notes/input.txt"]);
    std::fs::write(&file,b"working\n").unwrap();
    let token = |path: &str| choice().compare_git_file(path,d()).unwrap().unstage_token.unwrap();
    let stale = token("notes/input.txt");
    let added = folder.join("extra.txt");
    std::fs::write(&added,b"new\n").unwrap();
    git(&["add","--","extra.txt"]);
    let prior = git(&["ls-files","--stage"]);
    assert!(choice().unstage_git_file("notes/input.txt", stale, d()).is_err());
    assert_eq!(git(&["ls-files","--stage"]), prior);
    let review = token("notes/input.txt");
    assert!(choice().unstage_git_file("extra.txt", review, d()).is_err());
    choice().unstage_git_file("notes/input.txt", review, d()).unwrap();
    assert_eq!(git(&["show",":notes/input.txt"]).as_bytes(), baseline);
    assert_eq!(std::fs::read(&file).unwrap(),b"working\n");
    assert_eq!(git(&["show",":extra.txt"]),"new\n");
    let add_review = token("extra.txt");
    choice().unstage_git_file("extra.txt", add_review, d()).unwrap();
    assert!(git(&["ls-files","--","extra.txt"]).is_empty());
    assert_eq!(std::fs::read(&added).unwrap(),b"new\n");
    std::fs::remove_file(&file).unwrap();
    git(&["add","--","notes/input.txt"]);
    let deletion = token("notes/input.txt");
    choice().unstage_git_file("notes/input.txt", deletion, d()).unwrap();
    assert_eq!(git(&["show",":notes/input.txt"]).as_bytes(), baseline);
    assert!(!file.exists());
    // Stage exactly the reviewed bytes. Refuse changed content, local
    // attributes, or a changed index even when the selected path is unchanged.
    let working = b"stage verbatim\r\nsecond line $Id$\n";
    std::fs::write(&file, working).unwrap();
    let stage_review = || choice().compare_git_file("notes/input.txt", d()).unwrap().stage_token;
    // Git is only an oracle in this disposable fixture. Disable system/user
    // configuration and attributes, and use the checkout's explicit local
    // autocrlf=false. No filters or hooks are invoked.
    let oracle = Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
        .args(["-c","core.attributesFile=NUL","hash-object","--path=notes/input.txt","notes/input.txt"])
        .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
        .env("GIT_ATTR_NOSYSTEM","1").env("GIT_TERMINAL_PROMPT","0")
        .env_remove("GIT_ATTR_SOURCE").env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT").output().unwrap();
    assert!(oracle.status.success(), "{}", String::from_utf8_lossy(&oracle.stderr));
    let expected_blob = String::from_utf8(oracle.stdout).unwrap();
    git(&["config","core.autocrlf","true"]);
    assert!(stage_review().is_none());
    git(&["config","core.autocrlf","false"]);
    git(&["config","filter.fixture.required","true"]);
    assert!(stage_review().is_none());
    git(&["config","--remove-section","filter.fixture"]);
    let stale = stage_review().unwrap();
    std::fs::write(&file,b"changed after review").unwrap();
    assert!(choice().stage_git_file("notes/input.txt", stale, d()).is_err());
    assert_eq!(git(&["show",":notes/input.txt"]).as_bytes(), baseline);
    std::fs::write(&file,working).unwrap();
    let attributes = folder.join("notes/.gitattributes");
    std::fs::write(&attributes,b"*.txt text\n").unwrap();
    assert!(stage_review().is_none());
    std::fs::remove_file(&attributes).unwrap();
    let review = stage_review().unwrap();
    choice().stage_git_file("notes/input.txt", review, d()).unwrap();
    assert_eq!(git(&["show",":notes/input.txt"]).as_bytes(), working);
    assert_eq!(git(&["rev-parse",":notes/input.txt"]).trim(), expected_blob.trim());
    assert_eq!(std::fs::read(&file).unwrap(), working);
    assert!(stage_review().is_none());
    std::fs::remove_file(&file).unwrap();
    let review = stage_review().unwrap();
    choice().stage_git_file("notes/input.txt", review, d()).unwrap();
    assert!(git(&["ls-files","--","notes/input.txt"]).is_empty());
    assert!(!file.exists());

    // Explicit new-file review is separate from tracked comparison.
    git(&["config", "core.excludesFile", "NUL"]);
    let added = folder.join("notes/new.txt");
    std::fs::write(&added, b"reviewed new file\n").unwrap();
    let review_new = || choice().review_new_git_file("notes/new.txt", d());
    assert!(choice().compare_git_file("notes/new.txt", d()).is_err());
    assert!(choice().review_new_git_file("notes/input.txt", d()).is_err());
    let ignored = folder.join("notes/.gitignore");
    std::fs::write(&ignored, b"new.txt\n").unwrap();
    assert!(review_new().is_err());
    std::fs::remove_file(&ignored).unwrap();
    let protected = folder.join(".env.local");
    std::fs::write(&protected, b"fixture").unwrap();
    assert!(choice().review_new_git_file(".env.local", d()).is_err());
    let review = review_new().unwrap();
    assert_eq!(review.worktree.as_deref(), Some("reviewed new file\n"));
    let first = review.stage_token.unwrap();
    assert!(choice().stage_git_file("notes/new.txt", first, d()).is_err());
    std::fs::write(&added, b"changed new file\n").unwrap();
    assert!(choice().stage_new_git_file("notes/new.txt", first, d()).is_err());
    assert!(git(&["ls-files","--","notes/new.txt"]).is_empty());
    let second = review_new().unwrap().stage_token.unwrap();
    std::fs::write(&ignored, b"*.txt\n").unwrap();
    assert!(choice().stage_new_git_file("notes/new.txt", second, d()).is_err());
    std::fs::remove_file(&ignored).unwrap();
    let final_token = review_new().unwrap().stage_token.unwrap();
    choice().stage_new_git_file("notes/new.txt", final_token, d()).unwrap();
    assert_eq!(git(&["show",":notes/new.txt"]), "changed new file\n");
    assert_eq!(std::fs::read(&added).unwrap(), b"changed new file\n");
    assert!(review_new().is_err());
    assert!(git(&["ls-files","--","notes/input.txt"]).is_empty());

    let draft = crate::ordinary_profile::GitCommitDraft {
        name: "Fixture Author".into(),
        email: "author@example.invalid".into(),
        message: "Résumé 🌿\n\nBody".into(),
        timestamp: 1_700_000_000,
    };
    let expected_tree = git(&["write-tree"]);
    let review = choice().review_git_commit(&draft, d()).unwrap();
    assert_eq!(review.tree, expected_tree.trim());
    assert_eq!(review.parent, git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(review.changes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["notes/input.txt", "notes/new.txt"]);
    let expected_commit = Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
        .args(["-c","core.hooksPath=NUL","commit-tree",&review.tree,"-p",&review.parent,"-m",&draft.message])
        .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
        .env("GIT_AUTHOR_NAME",&draft.name).env("GIT_COMMITTER_NAME",&draft.name)
        .env("GIT_AUTHOR_EMAIL",&draft.email).env("GIT_COMMITTER_EMAIL",&draft.email)
        .env("GIT_AUTHOR_DATE","1700000000 +0000").env("GIT_COMMITTER_DATE","1700000000 +0000")
        .output().unwrap();
    assert!(expected_commit.status.success());
    assert_eq!(review.commit, String::from_utf8(expected_commit.stdout).unwrap().trim());
    std::fs::write(&added,b"unstaged bytes").unwrap();
    assert!(review == choice().review_git_commit(&draft, d()).unwrap());
    git(&["add","--","notes/new.txt"]);
    assert!(review != choice().review_git_commit(&draft, d()).unwrap());
    let mut invalid = draft.clone();
    invalid.name.push('\n');
    assert!(choice().review_git_commit(&invalid, d()).is_err());

    let owner = choice();
    assert!(owner.publish_git_commit(&draft, &review, d()).is_err());
    assert_eq!(git(&["rev-parse","HEAD"]).trim(), review.parent);
    let mut publish = draft.clone();
    publish.message = "Local commit from reviewed index".into();
    let selected = owner.review_git_commit(&publish, d()).unwrap();
    std::fs::write(&added,b"working only\n").unwrap();
    assert!(owner.publish_git_commit(&draft, &selected, d()).is_err());
    assert_eq!(git(&["rev-parse","HEAD"]).trim(), review.parent);
    owner.publish_git_commit(&publish, &selected, d()).unwrap();
    assert_eq!(git(&["rev-parse","HEAD"]).trim(), selected.commit);
    assert_eq!(git(&["rev-parse","HEAD^"]).trim(), review.parent);
    assert_eq!(git(&["show","HEAD:notes/new.txt"]), "unstaged bytes");
    assert_eq!(std::fs::read(&added).unwrap(), b"working only\n");
    assert_eq!(git(&["log","-1","--format=%an <%ae>"]).trim(),"Fixture Author <author@example.invalid>");
    assert_eq!(git(&["reflog","-1","--format=%H"]).trim(), selected.commit);
    assert!(owner.publish_git_commit(&publish, &selected, d()).is_err());
    assert!(choice().review_git_commit(&publish, d()).is_err());

}

#[test]
fn selected_managed_setup_runs_reviewed_package_script_and_original_reopens_both_receipts(){
    use super::super::closed_code_composer::{SavedWorktreeSetup,SavedWorktreeChoice};
    use crate::windows_services::VerifiedGoalNode;
    use std::{time::{Instant,Duration},process::Command,sync::atomic::AtomicBool};
    let f=short_git_fixture();let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();let (data,new_projects)=roots.work_rehome_paths().unwrap();let path=normalized_path(&roots.handles.directories[1].file,0).unwrap();let projects=path.strip_prefix(r"\\?\").unwrap();
    let original=|mode:&str,args:&[&str]|->serde_json::Value{
        let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-git-create.mjs",mode,&data,projects,&new_projects]).args(args).output().unwrap();
        assert!(out.status.success(),"{mode}: {}",String::from_utf8_lossy(&out.stderr));serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed=original("setup-seed",&[]);let project=seed["project"].as_str().unwrap();let root=Path::new(seed["path"].as_str().unwrap());
    let d=||Instant::now()+Duration::from_secs(30);let node=Arc::new(VerifiedGoalNode::pinned_fixture(Path::new("C:/Program Files/nodejs/node.exe"),"selected-setup").unwrap());
    let review=|task:Option<&str>,script:&str|{
        let choice=SavedWorktreeChoice::inspect(profile.clone(),project,task,d()).unwrap().into_iter().find(|v|v.selected_checkout()).unwrap();
        assert_eq!(choice.setup_scripts(),["failure","setup","write"]);
        SavedWorktreeSetup::inspect(profile.clone(),project,task,&choice,script,node.clone(),"selected-setup",d())
    };
    assert!(review(None,"unsafe").is_err());
    let first=review(None,"setup").expect("first setup declaration");assert!(first.creates_chat());
    let path=root.join("setup.mjs");let original_script=std::fs::read(&path).unwrap();std::fs::write(&path,"throw Error('unreviewed');").unwrap();
    let cancel=AtomicBool::new(false);
    assert!(first.run(&cancel,Duration::from_secs(10)).is_err());
    std::fs::write(path,original_script).unwrap();
    let pass=review(None,"setup").unwrap().run(&cancel,Duration::from_secs(10)).expect("first reviewed setup");
    assert_eq!(pass.status,"passed");assert!(pass.log.contains("checked setup"));
    let second=review(Some(&pass.task_id),"failure").expect("existing setup chat");assert!(!second.creates_chat());
    let failed=second.run(&cancel,Duration::from_secs(10)).expect("reviewed failing script recorded");
    assert_eq!(failed.status,"failed");assert_eq!(failed.task_id,pass.task_id);
    let changed=review(Some(&pass.task_id),"write").unwrap().run(&cancel,Duration::from_secs(10)).unwrap();assert_eq!(changed.status,"stale");
    let observed=original("setup-check",&[&pass.task_id,project]);assert_eq!(observed["receipts"],serde_json::json!([pass.check_id,failed.check_id,changed.check_id]));
}

#[test]
fn ordinary_project_checks_validation_named_action_and_cancel_reopen_in_original_controller(){
    use super::super::closed_code_composer::{SavedProjectChecks,SavedProjectActions};
    use crate::windows_services::VerifiedGoalNode;
    use std::{time::{Instant,Duration},process::Command,sync::atomic::{AtomicBool,Ordering}};
    let f=short_git_fixture();let profile=Arc::new(f.create("db").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,new_projects)=roots.work_rehome_paths().unwrap();let path=normalized_path(&roots.handles.directories[1].file,0).unwrap();let projects=path.strip_prefix(r"\\?\").unwrap();
    let original=|mode:&str,args:&[&str]|->serde_json::Value{
        let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).args(["test/fixtures/native-cold-project-checks.mjs",mode,&data,projects,&new_projects]).args(args).output().unwrap();
        assert!(out.status.success(),"{mode}: {}",String::from_utf8_lossy(&out.stderr));serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed=original("seed",&[]);let pr=seed["project"].as_str().unwrap();let task=seed["task"].as_str().unwrap();let root=Path::new(seed["root"].as_str().unwrap());
    let d=||Instant::now()+Duration::from_secs(30);let secs=Duration::from_secs(12);let flag=AtomicBool::new(false);let caps="normal-check";
    let node=Arc::new(VerifiedGoalNode::pinned_fixture(Path::new("C:/Program Files/nodejs/node.exe"),caps).unwrap());
    let inspect=||SavedProjectChecks::inspect(profile.clone(),pr,Some(task),d()).expect("selected project checks");
    let first=inspect();assert!(first.review_script("shell",node.clone(),caps,d()).is_err());
    first.save_validation(&["one".into(),"two".into()],d()).expect("persist original validation profile");
    let validation=inspect().review_validation(node.clone(),caps,d()).unwrap().run(&flag,secs).expect("run ordered saved validation");
    assert_eq!(validation.status,"passed");assert!(validation.log.contains("second step"));
    let failed=inspect().review_script("failure",node.clone(),caps,d()).unwrap().run(&flag,secs).unwrap();assert_eq!(failed.status,"failed");
    let action=||Arc::new(SavedProjectActions::inspect(profile.clone(),pr,Some(task),d()).unwrap());
    let before=action();let revision=before.revision().to_owned();let stale=inspect().review_action(before,"local-action",node.clone(),caps,d()).unwrap();
    let path=root.join(".musebench/actions.json");let original_manifest=std::fs::read(&path).unwrap();let mut edited=original_manifest.clone();edited.push(b'\n');std::fs::write(&path,edited).unwrap();
    assert!(stale.run(&flag,secs).is_err());std::fs::write(&path,original_manifest).unwrap();
    let named=inspect().review_action(action(),"local-action",node.clone(),caps,d()).unwrap();assert_eq!(named.timeout_seconds(),11);
    let result=named.run(&flag,secs).expect("run reviewed relative action");assert_eq!(result.status,"passed");assert!(result.log.contains("saved action in tools"));
    let timed=inspect().review_action(action(),"timed-action",node.clone(),caps,d()).unwrap().run(&flag,secs).expect("confirmed named deadline");
    assert_eq!(timed.status,"failed");assert!(timed.log.contains("named timeout output"));
    let waiting=inspect().review_script("waiting",node,caps,d()).unwrap();let stop=Arc::new(AtomicBool::new(false));let cancel=stop.clone();
    let canceller=std::thread::spawn(move||{std::thread::sleep(Duration::from_millis(1000));cancel.store(true,Ordering::Release);});
    let cancelled=waiting.run(&stop,secs).expect("confirmed cancellation");canceller.join().unwrap();assert_eq!(cancelled.status,"cancelled");
    let evidence=original("verify",&[task,pr,&revision]);assert_eq!(evidence["count"],6);assert_eq!(evidence["latest"],cancelled.check_id);
    use super::super::closed_code_composer::SavedCheckOutputs;
    use sha2::{Digest,Sha256};
    let oracle=original("outputs",&[task,pr]);
    let captured=SavedCheckOutputs::inspect(profile,pr,task,d()).expect("open the original saved output rows");
    let ids:Vec<_>=captured.items().iter().map(|r|r.id.as_str()).collect();
    assert_eq!(serde_json::json!(ids),oracle["ids"]);
    let old=captured.items().iter().find(|r|r.id=="old-output").unwrap();
    assert_eq!(old.status,"expired");assert_eq!(old.length,0);assert!(captured.read(&old.id,0,"",d()).unwrap().units.is_empty());
    assert!(captured.items()[0].source_truncated);
    assert!(captured.read("foreign-output",0,"",d()).is_err());
    for ((offset,query),expected) in [(0,""),(12000,""),(11999,"🧭"),(12000,"i\u{307}z"),(24000,"repeat"),(24000,"inaccessible")].into_iter().zip(oracle["pages"].as_array().unwrap()){
        let page=captured.read("long-output",offset,query,d()).unwrap();
        let bytes:Vec<_>=page.units.iter().flat_map(|v|v.to_le_bytes()).collect();
        if query.is_empty() { assert!(!page.display_text.contains('\u{fffd}'));assert_eq!(page.display_text.contains('🧭'),offset==12000); }

        let matched=(!query.is_empty()).then(||page.found.map_or(-1,|at|at as i64));
        assert_eq!(serde_json::json!({"offset":page.offset,"match":matched,"hash":format!("{:x}",Sha256::digest(bytes))}),*expected);
    }
    assert_ne!(original("switch",&[task,pr])["task"],task);
    assert!(captured.read("long-output",0,"",d()).is_err(),"prior owner must not publish after the original selected a different chat");
}


#[test]
fn synthetic_git_comparison_keeps_three_sides_and_rejects_unsafe_or_stale_inputs() {
    use super::super::closed_code_composer::SavedWorktreeChoice;
    use std::{process::Command, time::{Duration,Instant}};
    let f=short_git_fixture();
    let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,projects)=roots.work_rehome_paths().unwrap();
    let output=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-managed-review.mjs","seed",&data,&projects]).output().unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    let seed:serde_json::Value=serde_json::from_slice(&output.stdout).unwrap();
    let project=seed["project"].as_str().unwrap();
    let task=seed["parent"].as_str().unwrap();
    let checkout=seed["record"]["id"].as_str().unwrap();
    let folder=PathBuf::from(seed["folder"].as_str().unwrap());
    assert!(folder.canonicalize().unwrap().starts_with(f.root.canonicalize().unwrap()));
    let d=||Instant::now()+Duration::from_secs(20);
    let choice=||SavedWorktreeChoice::inspect(profile.clone(),project,Some(task),d()).unwrap()
        .into_iter().find(|row|row.id()==checkout).unwrap();
    let git=|args:&[&str]| {
        let out=Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
            .args(["-c","core.autocrlf=false","-c","core.hooksPath=NUL"]).args(args)
            .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
            .env("GIT_TERMINAL_PROMPT","0").output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    // Fixture-created checkout only: baseline, stage, and working content differ.
    let file=folder.join("review.txt");
    let original=std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file,b"staged synthetic\n").unwrap();
    git(&["add","--","review.txt"]);
    std::fs::write(&file,b"working synthetic\n").unwrap();
    let read=choice().compare_git_file("review.txt",d()).unwrap();
    assert_eq!(read.path,"review.txt");
    assert_eq!(read.head.as_deref(),Some(original.as_str()));
    assert_eq!(read.index.as_deref(),Some("staged synthetic\n"));
    assert_eq!(read.worktree.as_deref(),Some("working synthetic\n"));
    assert!(read.head_mode.is_some() && read.index_mode.is_some());
    std::fs::remove_file(&file).unwrap();
    let removed=choice().compare_git_file("review.txt",d()).unwrap();
    assert_eq!(removed.index.as_deref(),Some("staged synthetic\n"));
    assert_eq!(removed.worktree,None);
    std::fs::write(folder.join("added.txt"),b"new staged\n").unwrap();
    git(&["add","--","added.txt"]);
    let added=choice().compare_git_file("added.txt",d()).unwrap();
    assert_eq!(added.head,None);
    assert_eq!(added.index.as_deref(),Some("new staged\n"));
    assert_eq!(added.worktree.as_deref(),Some("new staged\n"));
    // Inventory is restricted to verified tracked candidates. Protected names
    // are withheld and make the result explicitly incomplete; untracked names
    // never enter the result.
    std::fs::write(folder.join("private-token.txt"), b"fixture withheld\n").unwrap();
    git(&["add","--","private-token.txt"]);
    std::fs::write(folder.join(".env.local"), b"fixture protected\n").unwrap();
    git(&["add","-f","--",".env.local"]);
    std::fs::write(folder.join("untracked-only.txt"), b"not in index\n").unwrap();
    let (changed,incomplete)=choice().changed_git_files(d()).unwrap();
    assert!(incomplete);
    assert!(changed.iter().any(|p|p=="review.txt"));
    assert!(changed.iter().any(|p|p=="added.txt"));
    assert!(!changed.iter().any(|p|p=="private-token.txt" || p==".env.local" || p=="untracked-only.txt"));
    let current=choice();
    for unsafe_path in ["../review.txt","/review.txt","notes/../review.txt",".git/config",".env",".env.local","secret.txt","credentials.json","config.json.bak","review.txt:stream","review.txt/.","review.txt ","review.txt.","review.txt::$DATA"] {
        assert!(current.compare_git_file(unsafe_path,d()).is_err(),"{unsafe_path}");
    }
    std::fs::write(folder.join("added.txt"),[0xff,0xfe]).unwrap();
    let binary_work=choice().compare_git_file("added.txt",d()).unwrap();
    assert!(binary_work.worktree_nontext && binary_work.worktree.is_none());
    assert!(!binary_work.index_nontext);
    assert_eq!(binary_work.index.as_deref(),Some("new staged\n"));
    git(&["add","--","added.txt"]);
    std::fs::write(folder.join("added.txt"), b"readable working\n").unwrap();
    let binary_index=choice().compare_git_file("added.txt",d()).unwrap();
    assert!(binary_index.index_nontext && binary_index.index.is_none());
    assert_eq!(binary_index.worktree.as_deref(),Some("readable working\n"));
    std::fs::write(folder.join("added.txt"), b"new staged\n").unwrap();
    git(&["add","--","added.txt"]);
    std::fs::write(folder.join("added.txt"),[0xff,0xfe]).unwrap();
    let (with_staged_binary, incomplete)=choice().changed_git_files(d()).unwrap();
    assert!(incomplete, "the unavailable working side must be disclosed");
    assert!(with_staged_binary.iter().any(|path|path=="added.txt"));
    assert!(with_staged_binary.iter().any(|path|path=="review.txt"));
    // An unrelated unmerged entry does not hide a provable staged addition.
    // Construct index stages only in this disposable checkout.
    let oid=git(&["rev-parse","HEAD:review.txt"]);
    let oid=oid.trim();
    std::fs::write(&file,b"ours synthetic\n").unwrap();
    let ours=git(&["hash-object","-w","--","review.txt"]);
    std::fs::write(&file,b"theirs synthetic\n").unwrap();
    let theirs=git(&["hash-object","-w","--","review.txt"]);
    let mut update=Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
        .args(["-c","core.autocrlf=false","-c","core.hooksPath=NUL","update-index","--index-info"])
        .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
        .env("GIT_TERMINAL_PROMPT","0").stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    use std::io::Write as _;
    write!(update.stdin.take().unwrap(), "0 0000000000000000000000000000000000000000\treview.txt\n100644 {oid} 1\treview.txt\n100644 {} 2\treview.txt\n100644 {} 3\treview.txt\n",ours.trim(),theirs.trim()).unwrap();
    let updated=update.wait_with_output().unwrap();
    assert!(updated.status.success(),"{}",String::from_utf8_lossy(&updated.stderr));
    // Only the detailed picker requests index metadata. A basic checkout
    // inspection has no reviewed conflict paths and cannot authorize a read.
    assert!(choice().inspect_git_conflict("review.txt",d()).is_err());
    let reviewed_choice = || SavedWorktreeChoice::inspect_picker(profile.clone(), project, Some(task), d())
        .unwrap().0.unwrap().into_iter().find(|row| row.id() == checkout).unwrap();
    let conflict_choice=reviewed_choice();
    assert_eq!(conflict_choice.conflicts_at_inspection().unwrap().1, [("review.txt".to_owned(), 14)]);
    let (partial,more,excluded,_)=conflict_choice.changed_git_files_page(0,None,d()).unwrap();
    assert!(excluded && !more);
    assert!(partial.iter().any(|path|path=="added.txt"));
    assert!(!partial.iter().any(|path|path=="review.txt"));
    let staged=conflict_choice.compare_git_file("added.txt",d()).unwrap();
    assert_eq!(staged.index.as_deref(),Some("new staged\n"));
    assert!(staged.worktree_nontext);
    assert!(conflict_choice.compare_git_file("review.txt",d()).is_err());
    let page = conflict_choice.git_conflict_page(0, None, d()).unwrap();
    assert_eq!(page.paths, [("review.txt".to_owned(), 14)]);
    assert!(!page.more);
    let sides=conflict_choice.inspect_git_conflict("review.txt",d()).unwrap();
    let stages = conflict_choice.inspect_git_conflict_page("review.txt", 14, page.start, &page.fingerprint, d()).unwrap();
    assert_eq!(stages, sides);
    assert!(conflict_choice.inspect_git_conflict_page("review.txt", 12, page.start, &page.fingerprint, d()).is_err());
    assert_eq!(sides[0].as_ref().map(|(mode,text)|(*mode,text.as_deref())),Some((0o100644,Some(original.as_str()))));
    assert_eq!(sides[1].as_ref().map(|(mode,text)|(*mode,text.as_deref())),Some((0o100644,Some("ours synthetic\n"))));
    assert_eq!(sides[2].as_ref().map(|(mode,text)|(*mode,text.as_deref())),Some((0o100644,Some("theirs synthetic\n"))));
    for path in ["added.txt", "untracked-only.txt", ".env.local", "../review.txt"] {
        assert!(conflict_choice.inspect_git_conflict(path,d()).is_err(),"{path}");
    }
    // The reviewed owner must still refer to this same retained checkout.
    let pointer=folder.join(".git");
    let saved_pointer=std::fs::read(&pointer).unwrap();
    std::fs::write(&pointer,b"gitdir: C:/unowned/other\n").unwrap();
    assert!(conflict_choice.inspect_git_conflict("review.txt",d()).is_err());
    std::fs::write(&pointer,saved_pointer).unwrap();
    // One omitted stage and one non-UTF-8 blob remain distinct from an empty file.
    std::fs::write(&file,[0xff,0xfe]).unwrap();
    let binary=git(&["hash-object","-w","--","review.txt"]);
    let mut update=Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
        .args(["-c","core.autocrlf=false","-c","core.hooksPath=NUL","update-index","--index-info"])
        .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
        .env("GIT_TERMINAL_PROMPT","0").stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    write!(update.stdin.take().unwrap(), "0 0000000000000000000000000000000000000000\treview.txt\n100644 {} 2\treview.txt\n100644 {} 3\treview.txt\n",ours.trim(),binary.trim()).unwrap();
    let updated=update.wait_with_output().unwrap();
    assert!(updated.status.success(),"{}",String::from_utf8_lossy(&updated.stderr));
    assert!(conflict_choice.inspect_git_conflict("review.txt",d()).is_err(), "changed conflict stages require a fresh review");
    let current=reviewed_choice();
    assert!(current.git_conflict_page(0, Some(&page.fingerprint), d()).is_err());
    assert!(current.inspect_git_conflict_page("review.txt", 12, 0, &page.fingerprint, d()).is_err());
    let sides=current.inspect_git_conflict("review.txt",d()).unwrap();
    assert!(sides[0].is_none());
    assert_eq!(sides[1].as_ref().map(|(mode,text)|(*mode,text.as_deref())),Some((0o100644,Some("ours synthetic\n"))));
    assert_eq!(sides[2].as_ref().map(|(mode,text)|(*mode,text.as_deref())),Some((0o100644,None)));
    // Reset only this disposable checkout, then exceed 128 tracked candidates.
    git(&["reset","-q","HEAD","--","."]);
    std::fs::write(&file,original.as_bytes()).unwrap();
    for name in ["private-token.txt",".env.local","untracked-only.txt","added.txt"] {
        std::fs::remove_file(folder.join(name)).unwrap();
    }
    for index in 0..160 {
        std::fs::write(folder.join(format!("aa-{index:03}.txt")),b"bounded fixture\n").unwrap();
    }
    git(&["add","--","aa-*.txt"]);
    // A staged addition remains visible even if its working side is non-text.
    std::fs::write(folder.join("aa-000.txt"),[0xff,0xfe]).unwrap();
    let binary_page=choice().changed_git_files_page(0,None,d()).unwrap();
    assert!(binary_page.1 && binary_page.2);
    assert!(binary_page.0.iter().any(|path|path=="aa-000.txt"));
    let next_after_binary=choice().changed_git_files_page(32,Some(&binary_page.3),d()).unwrap();
    assert_eq!(next_after_binary.0.len(),32);
    std::fs::write(folder.join("aa-000.txt"),b"bounded fixture\n").unwrap();
    let (limited,incomplete)=choice().changed_git_files(d()).unwrap();
    assert!(incomplete, "the candidate cap must be disclosed");
    assert_eq!(limited.len(),32);
    assert!(limited.iter().all(|path|path.starts_with("aa-")));
    // Each window holds at most 32 eligible candidates. A token binds the
    // current HEAD/index, not a cross-window working-tree snapshot.
    let first=choice().changed_git_files_page(0,None,d()).unwrap();
    assert_eq!(first.0, limited);
    assert!(first.1 && !first.2);
    assert_eq!(first.3.len(),64);
    assert!(first.3.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    let second=choice().changed_git_files_page(32,Some(&first.3),d()).unwrap();
    assert_eq!(second.0.len(),32);
    assert!(second.1 && !second.2);
    assert_eq!(second.3,first.3);
    assert!(second.0.iter().all(|p|p.starts_with("aa-") && !first.0.contains(p)));
    let late=choice().changed_git_files_page(128,Some(&first.3),d()).unwrap();
    assert_eq!(late.0.len(),32);
    assert!(late.0.iter().any(|p|p == "aa-159.txt"));
    assert_eq!(late.3,first.3);
    let selected=choice().compare_git_file("aa-159.txt",d()).unwrap();
    assert_eq!(selected.head,None);
    assert_eq!(selected.index.as_deref(),Some("bounded fixture\n"));
    assert_eq!(selected.worktree.as_deref(),Some("bounded fixture\n"));
    assert_eq!(choice().changed_git_files_page(32,None,d()).unwrap_err(), crate::ordinary_profile::ChangedFilesPageError::Unsupported);
    assert!(choice().changed_git_files_page(1,Some(&first.3),d()).is_err());
    assert!(choice().changed_git_files_page(4096,Some(&first.3),d()).is_err());
    assert!(choice().changed_git_files_page(32,Some(&"0".repeat(64)),d()).is_err());
    // A changed index invalidates the old token before reading the next page.
    std::fs::write(folder.join("aa-000.txt"),b"index changed\n").unwrap();
    git(&["add","--","aa-000.txt"]);
    assert_eq!(choice().changed_git_files_page(128,Some(&first.3),d()).unwrap_err(), crate::ordinary_profile::ChangedFilesPageError::Stale);
    let refreshed=choice().changed_git_files_page(0,None,d()).unwrap();
    assert_ne!(refreshed.3,first.3);
    git(&["reset","-q","HEAD","--","."]);
    for index in 0..160 { std::fs::remove_file(folder.join(format!("aa-{index:03}.txt"))).unwrap(); }
    // Force several similar committed blobs into a real delta pack. This is a
    // disposable fixture and Git is invoked only by this later test run.
    let large=(0..1500).map(|i|format!("line {i:04} fixed synthetic payload abcdefghijklmnopqrstuvwxyz\n")).collect::<String>();
    for version in 0..4 {
        std::fs::write(folder.join("packed.txt"),format!("{large}revision {version}\n")).unwrap();
        git(&["add","--","packed.txt"]);
        git(&["-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-qm","synthetic pack revision"]);
    }
    // These four existing fixture-only commits give distinct immutable trees.
    // Read by full object ID without checking out or advancing any other ref.
    let initial=git(&["rev-parse","HEAD~4"]);
    let base=git(&["rev-parse","HEAD~3"]);
    let tip=git(&["rev-parse","HEAD"]);
    let (initial,base,tip)=(initial.trim(),base.trim(),tip.trim());
    let history=choice();
    let parent=git(&["rev-parse","HEAD~1"]);
    let page=history.git_commit_history(0,d()).unwrap();
    assert_eq!(page.start,0);
    assert_eq!(page.rows.len(),5);
    assert!(!page.more);
    assert_eq!(page.rows[0].commit,tip);
    assert_eq!(page.rows[0].parent.as_deref(),Some(parent.trim()));
    assert!(!page.rows[0].merge);
    assert_eq!(page.rows[1].commit,parent.trim());
    assert_eq!(page.rows[3].commit,base);
    assert_eq!(page.rows[3].parent.as_deref(),Some(initial));
    assert!(!page.truncated);
    assert!(history.git_commit_history(1,d()).is_err());
    assert!(history.git_commit_history(8,d()).is_err());
    assert!(history.git_commit_history(usize::MAX,d()).is_err());
    assert_eq!(history.discover_commit_changes(base,tip,d()).unwrap(),vec!["packed.txt".to_owned()]);
    assert!(history.discover_commit_changes("HEAD",tip,d()).is_err());
    assert!(history.discover_commit_changes(base,base,d()).is_err());
    let compared=history.compare_git_commits("packed.txt",base,tip,d()).unwrap();
    assert_eq!(compared.path,"packed.txt");
    assert_eq!(compared.base,base);
    assert_eq!(compared.tip,tip);
    assert_eq!(compared.before.as_deref(),Some(format!("{large}revision 0\n").as_str()));
    assert_eq!(compared.after.as_deref(),Some(format!("{large}revision 3\n").as_str()));
    assert_eq!(compared.before_mode,Some(0o100644));
    assert_eq!(compared.after_mode,Some(0o100644));
    assert!(!compared.before_nontext && !compared.after_nontext);
    let added=history.compare_git_commits("packed.txt",initial,tip,d()).unwrap();
    assert!(added.before.is_none() && added.before_mode.is_none() && !added.before_nontext);
    assert_eq!(added.after.as_deref(),Some(format!("{large}revision 3\n").as_str()));
    let deleted=history.compare_git_commits("packed.txt",tip,initial,d()).unwrap();
    assert_eq!(deleted.before.as_deref(),Some(format!("{large}revision 3\n").as_str()));
    assert!(deleted.after.is_none() && deleted.after_mode.is_none() && !deleted.after_nontext);
    for path in [".env.local", "../packed.txt", "missing-in-both.txt"] {
        assert!(history.compare_git_commits(path,base,tip,d()).is_err(),"{path}");
    }
    for (a,b) in [("HEAD",tip),(base,"HEAD"),(base,base),("0000000000000000000000000000000000000000",tip),
        ("ABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCD",tip)] {
        assert!(history.compare_git_commits("packed.txt",a,b,d()).is_err(),"{a} {b}");
    }
    assert_eq!(git(&["rev-parse","HEAD"]).trim(),tip);
    git(&["-c","pack.window=50","-c","pack.depth=50","repack","-adf"]);
    let pack_path=git(&["rev-parse","--git-path","objects/pack"]);
    let pack_path=PathBuf::from(pack_path.trim());
    let pack_path=if pack_path.is_absolute(){pack_path}else{folder.join(pack_path)};
    let index=std::fs::read_dir(pack_path).unwrap().map(|v|v.unwrap().path())
        .find(|p|p.extension().is_some_and(|v|v=="idx")).unwrap();
    let report=git(&["verify-pack","-v",index.to_str().unwrap()]);
    let deltas:std::collections::HashSet<String>=report.lines().filter_map(|line| {
        let cols:Vec<_>=line.split_whitespace().collect();
        (cols.len()>=7 && cols[1]=="blob").then(||cols[0].to_owned())
    }).collect();
    // Select a historical packed.txt blob that verify-pack identifies as a
    // delta. Reset only this fixture checkout so HEAD lookup must decode it.
    let mut selected=None;
    for distance in 0..4 {
        let rev=format!("HEAD~{distance}");
        let object=git(&["rev-parse",&format!("{rev}:packed.txt")]);
        if deltas.contains(object.trim()) { selected=Some((rev,3-distance)); break; }
    }
    let (revision,version)=selected.expect("fixture must contain a packed.txt delta");
    git(&["reset","--hard",&revision]);
    let selected_head=git(&["rev-parse","HEAD:packed.txt"]);
    assert!(deltas.contains(selected_head.trim()),"the compared HEAD must be a delta blob");
    let packed=choice().compare_git_file("packed.txt",d()).unwrap();
    let expected=format!("{large}revision {version}\n");
    assert_eq!(packed.head.as_deref(),Some(expected.as_str()));
    assert_eq!(packed.index.as_deref(),Some(expected.as_str()));
    assert_eq!(packed.worktree.as_deref(),Some(expected.as_str()));
    let (packed_changes,incomplete)=choice().changed_git_files(d()).unwrap();
    assert!(!incomplete && packed_changes.is_empty());
    git(&["rm","--cached","--","packed.txt"]);
    assert!(choice().changed_git_files(d()).is_err(), "an untracked replacement makes inventory unavailable");
    assert!(choice().compare_git_file("packed.txt",d()).is_err(), "untracked replacement must not be read");
    std::fs::remove_file(folder.join("packed.txt")).unwrap();
    let staged_delete=choice().compare_git_file("packed.txt",d()).unwrap();
    assert_eq!(staged_delete.head.as_deref(),Some(expected.as_str()));
    assert_eq!(staged_delete.index,None);
    assert_eq!(staged_delete.worktree,None);
    let (deleted,incomplete)=choice().changed_git_files(d()).unwrap();
    assert!(!incomplete && deleted.iter().any(|p|p=="packed.txt"));
    // Replacing the Git pointer invalidates the captured checkout authority.
    let stale=choice();
    let pointer=folder.join(".git");
    let saved=std::fs::read(&pointer).unwrap();
    std::fs::write(&pointer,b"gitdir: C:/unowned/other\n").unwrap();
    assert!(stale.compare_git_file("review.txt",d()).is_err());
    assert!(stale.compare_git_commits("packed.txt",base,tip,d()).is_err());
    assert!(stale.git_commit_history(0,d()).is_err());
    assert!(stale.changed_git_files(d()).is_err());
    std::fs::write(pointer,saved).unwrap();
}

#[test]
fn managed_history_rechecks_merge_packed_objects_and_deadlines() {
    use super::super::closed_code_composer::SavedWorktreeChoice;
    use std::{process::Command, time::{Duration, Instant}};
    let fixture = short_git_fixture();
    let profile = Arc::new(fixture.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let output = Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-managed-review.mjs", "seed", &data, &projects])
        .output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let seed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let project = seed["project"].as_str().unwrap();
    let task = seed["parent"].as_str().unwrap();
    let checkout = seed["record"]["id"].as_str().unwrap();
    let folder = PathBuf::from(seed["folder"].as_str().unwrap());
    assert!(folder.canonicalize().unwrap().starts_with(fixture.root.canonicalize().unwrap()));
    let deadline = || Instant::now() + Duration::from_secs(20);
    let choice = || SavedWorktreeChoice::inspect(profile.clone(), project, Some(task), deadline()).unwrap()
        .into_iter().find(|row| row.id() == checkout).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
            .args(["-c", "core.hooksPath=NUL", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid"])
            .args(args).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_TERMINAL_PROMPT", "0").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let root = git(&["rev-parse", "HEAD"]);
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let side = git(&["commit-tree", &tree, "-p", &root, "-m", "side"]);
    let mut chain = vec![root.clone()];
    for n in 0..9 {
        let next = git(&["commit-tree", &tree, "-p", chain.last().unwrap(), "-m", &format!("linear {n}")]);
        chain.push(next);
    }
    let parent = chain.last().unwrap().clone();
    let merge = git(&["commit-tree", &tree, "-p", &parent, "-p", &side, "-m", "merge"]);
    git(&["update-ref", "HEAD", &merge, &root]);
    let reviewed = choice();
    let first = reviewed.git_commit_history(0, deadline()).unwrap();
    assert_eq!(first.rows.len(), 8);
    assert!(first.more && !first.truncated);
    assert_eq!(first.rows[0].commit, merge);
    assert!(first.rows[0].merge);
    assert_eq!(first.rows[0].parent.as_deref(), Some(parent.as_str()));
    let second = reviewed.git_commit_history(8, deadline()).unwrap();
    assert_eq!(second.rows.len(), 3);
    assert_eq!(second.rows.last().unwrap().commit, root);
    assert!(!second.more && !second.truncated);
    assert!(reviewed.git_commit_history(0, Instant::now() - Duration::from_secs(1)).is_err());
    drop(reviewed);

    let object_dir = PathBuf::from(git(&["rev-parse", "--git-path", "objects"]));
    let object_dir = if object_dir.is_absolute() { object_dir } else { folder.join(object_dir) };
    let object = object_dir.join(&parent[..2]).join(&parent[2..]);
    assert!(object.canonicalize().unwrap().starts_with(fixture.root.canonicalize().unwrap()));
    let bytes = std::fs::read(&object).unwrap();
    std::fs::remove_file(&object).unwrap();
    assert!(choice().git_commit_history(0, deadline()).is_err(), "missing parent must fail closed");
    std::fs::write(&object, b"invalid zlib fixture").unwrap();
    assert!(choice().git_commit_history(0, deadline()).is_err(), "corrupt parent must fail closed");
    std::fs::write(&object, bytes).unwrap();

    git(&["repack", "-ad"]);
    git(&["prune-packed"]);
    assert!(!object.exists(), "parent must be read from the pack");
    let packed = choice().git_commit_history(0, deadline()).unwrap();
    assert_eq!(packed.rows[0].commit, merge);
    assert!(packed.rows[0].merge);
    assert_eq!(packed.rows[0].parent.as_deref(), Some(parent.as_str()));
    assert_eq!(choice().git_commit_history(8, deadline()).unwrap().rows.last().unwrap().commit, root);
}

#[test]
fn synthetic_git_discovery_pages_at_combined_budget_and_rejects_overflow() {
    use super::super::closed_code_composer::SavedWorktreeChoice;
    use std::{process::Command, time::{Duration, Instant}};
    let f=short_git_fixture();
    let profile=Arc::new(f.create("db").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,projects)=roots.work_rehome_paths().unwrap();
    let output=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-managed-review.mjs","seed",&data,&projects]).output().unwrap();
    assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    let seed:serde_json::Value=serde_json::from_slice(&output.stdout).unwrap();
    let project=seed["project"].as_str().unwrap();
    let task=seed["parent"].as_str().unwrap();
    let checkout=seed["record"]["id"].as_str().unwrap();
    let folder=PathBuf::from(seed["folder"].as_str().unwrap());
    assert!(folder.canonicalize().unwrap().starts_with(f.root.canonicalize().unwrap()));
    let git=|args:&[&str]| {
        let out=Command::new(r"C:\Program Files\Git\cmd\git.exe").current_dir(&folder)
            .args(["-c","core.autocrlf=false","-c","core.hooksPath=NUL"]).args(args)
            .env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","NUL")
            .env("GIT_TERMINAL_PROMPT","0").output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let d=||Instant::now()+Duration::from_secs(120);
    let choice=||SavedWorktreeChoice::inspect(profile.clone(),project,Some(task),d()).unwrap()
        .into_iter().find(|row|row.id()==checkout).unwrap();
    // The discovery budget counts both index entries and HEAD tree entries.
    // Populate the largest index permitted with this unchanged HEAD tree.
    let baseline=git(&["ls-files","-z"]).bytes().filter(|b|*b==0).count();
    let head_count=baseline;
    assert!(head_count>0 && head_count<100);
    let additions=4096-head_count-baseline;
    for n in 0..additions {
        std::fs::write(folder.join(format!("aa-{n:04}.txt")),b"bounded fixture\n").unwrap();
    }
    git(&["add","--","aa-*.txt"]);
    let start=Instant::now();
    let selected=choice();
    let first=selected.changed_git_files_page(0,None,d()).unwrap();
    assert_eq!(first.0.len(),32);
    assert!(first.1 && !first.2);
    let middle=selected.changed_git_files_page(1024,Some(&first.3),d()).unwrap();
    assert_eq!(middle.0.len(),32);
    assert!(middle.1 && !middle.2);
    assert!(middle.0.iter().all(|p|!first.0.contains(p)));
    let final_start=((baseline+additions-1)/32)*32;
    let last=selected.changed_git_files_page(final_start,Some(&first.3),d()).unwrap();
    assert!(!last.1 && !last.2);
    assert_eq!(last.3,first.3);
    assert!(last.0.iter().any(|p|p==&format!("aa-{:04}.txt",additions-1)));
    eprintln!("combined discovery budget fixture: {} entries, three pages in {:?}",4096,start.elapsed());
    std::fs::write(folder.join("aa-overflow.txt"),b"overflow\n").unwrap();
    git(&["add","--","aa-overflow.txt"]);
    let overflow=choice();
    assert!(overflow.changed_git_files_page(0,None,d()).is_err(),"incomplete tree must fail closed");
    assert!(overflow.changed_git_files_page(32,Some(&first.3),d()).is_err(),"old token must not authorize overflow");
}