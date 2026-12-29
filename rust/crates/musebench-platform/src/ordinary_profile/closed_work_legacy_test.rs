#[test]
fn selected_export_process_exit_preserves_original_for_reviewed_recovery() {
    use super::super::closed_work_library::{interrupt_selected_export_for_child_fixture, OrdinaryWorkLibrary};
    use std::io::Write;
    use std::process::{Command, Stdio};
    const CHILD: &str = "MUSEBENCH_WORK_EXPORT_EXIT_FIXTURE";
    if std::env::var_os(CHILD).is_some() {
        let fixture = Fixture::new();
        let path = fixture.root.join("interrupted-work-export");
        let profile = Arc::new(fixture.create("interrupted-work-export").unwrap());
        let library = OrdinaryWorkLibrary::open(profile).unwrap();
        let selected = path.join("selected.bin");
        std::fs::write(&selected, b"original private bytes").unwrap();
        let mut output = std::fs::OpenOptions::new().read(true).write(true).open(&selected).unwrap();
        println!("WORK_EXPORT_FIXTURE={}", path.display());
        std::io::stdout().flush().unwrap();
        interrupt_selected_export_for_child_fixture();
        let _ = library.publish_selected_bytes(b"replacement", &mut output, || true);
        panic!("fault injection did not exit");
    }
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap(), "--nocapture", "--test-threads=1"])
        .env(CHILD, "1").stdin(Stdio::null()).output().unwrap();
    assert_eq!(child.status.code(), Some(86));
    let stdout = String::from_utf8(child.stdout).unwrap();
    let raw = stdout.lines().find_map(|line| line.split_once("WORK_EXPORT_FIXTURE=").map(|(_, path)| path))
        .expect("child fixture path");
    let path = std::path::PathBuf::from(raw);
    let physical = path.canonicalize().unwrap();
    let artifacts = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../artifacts/p3-ordinary-profile-tests").canonicalize().unwrap();
    assert!(physical.starts_with(&artifacts));
    assert_eq!(physical.parent().and_then(std::path::Path::parent), Some(artifacts.as_path()));
    assert_eq!(path.file_name().unwrap(), "interrupted-work-export");
    let request = NewOrdinaryProfileRequest::explicit_existing(&path).unwrap();
    let profile = Arc::new(OrdinaryProfile::open_existing(&request, RuntimeOwnerScope::OrdinaryCodeCliOwned).unwrap());
    let library = OrdinaryWorkLibrary::open(profile).unwrap();
    let selected = path.join("selected.bin");
    assert_eq!(std::fs::read(&selected).unwrap(), b"replinal private bytes");
    let backups = library.work_export_backups().unwrap();
    assert_eq!(backups.len(), 1);
    let (id, size, digest) = &backups[0];
    let recovered = path.join("recovered.bin");
    let output = crate::windows_services::WorkBackupDestination::for_fixture(&recovered).unwrap();
    assert_eq!(library.copy_work_export_backup(id, *size, digest, output, || true).unwrap(), *size as usize);
    assert_eq!(std::fs::read(&recovered).unwrap(), b"original private bytes");
    assert_eq!(library.work_export_backups().unwrap(), backups);
    assert_eq!(std::fs::read(&selected).unwrap(), b"replinal private bytes");
}

#[test]
fn retained_export_backup_pages_are_sorted_and_reject_changed_inventory() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("work-backup-pages").unwrap());
    let library=OrdinaryWorkLibrary::open(profile).unwrap();
    let data=fixture.root.join("work-backup-pages").join("source-data");
    for n in (0..17).rev() {
        let id=format!("00000000-0000-4000-8000-{n:012x}");
        std::fs::write(data.join(format!(".work-export-recovery-{id}.bak")),[n as u8]).unwrap();
    }
    let (first,next)=library.work_export_backups_page(None).unwrap();
    assert_eq!(first.len(),16);
    assert!(first.windows(2).all(|pair|pair[0].0<pair[1].0));
    let cursor=next.unwrap();
    let (last,next)=library.work_export_backups_page(Some(&cursor)).unwrap();
    assert_eq!(last.len(),1);
    assert!(first.last().unwrap().0<last[0].0);
    assert!(next.is_none());
    std::fs::write(data.join(".work-export-recovery-00000000-0000-4000-8000-000000000011.bak"),b"x").unwrap();
    assert!(library.work_export_backups_page(Some(&cursor)).is_err());
}

#[test]
fn selected_export_retains_and_copies_original_after_unknown_outcome() {
    use super::super::closed_work_library::{OrdinaryWorkLibrary, WorkSaveError};
    use std::cell::Cell;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("work-export-recovery").unwrap());
    let library = OrdinaryWorkLibrary::open(profile).unwrap();
    let target = fixture.root.join("work-export-recovery").join("selected.bin");
    std::fs::write(&target, b"original private bytes").unwrap();
    let mut selected = std::fs::OpenOptions::new().read(true).write(true).open(&target).unwrap();
    let calls = Cell::new(0);
    let result = library.publish_selected_bytes(b"replacement", &mut selected, || {
        calls.set(calls.get()+1);
        calls.get() < 3
    });
    assert!(matches!(result, Err(WorkSaveError::Rejected)));
    assert_eq!(std::fs::read(&target).unwrap(), b"original private bytes");
    assert!(library.work_export_backups().unwrap().is_empty());

    // Cancel only after the destination has been replaced. The number of
    // cancellation checks during backup depends on the size of the original.
    let observed = selected.try_clone().unwrap();
    let original_len = observed.metadata().unwrap().len();
    let result = library.publish_selected_bytes(b"replacement", &mut selected, || {
        observed.metadata().unwrap().len() == original_len
    });
    assert!(matches!(result, Err(WorkSaveError::Unknown)));
    assert_eq!(std::fs::read(&target).unwrap(), b"replacement");
    let backups = library.work_export_backups().unwrap();
    assert_eq!(backups.len(), 1);
    let (id,size,digest)=&backups[0];
    let copy = fixture.root.join("work-export-recovery").join("recovered.bin");
    let output = crate::windows_services::WorkBackupDestination::for_fixture(&copy).unwrap();
    assert!(library.copy_work_export_backup(id,*size,&"0".repeat(64),output,||true).is_err());
    assert!(!copy.exists());
    let output = crate::windows_services::WorkBackupDestination::for_fixture(&copy).unwrap();
    let calls=Cell::new(0);
    assert!(library.copy_work_export_backup(id,*size,digest,output,||{calls.set(calls.get()+1);calls.get()<4}).is_err());
    assert!(!copy.exists());
    let output = crate::windows_services::WorkBackupDestination::for_fixture(&copy).unwrap();
    assert_eq!(library.copy_work_export_backup(id,*size,digest,output,||true).unwrap(), *size as usize);
    assert_eq!(std::fs::read(&copy).unwrap(), b"original private bytes");
    assert_eq!(library.work_export_backups().unwrap(),backups);
    assert!(crate::windows_services::WorkBackupDestination::for_fixture(&copy).is_err());
}

#[test]
fn closed_work_legacy_original_read_copy_and_reopen() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::{
        json::js_stringify,
        legacy_artifact::{Artifact, validate_artifact},
    };
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::time::{Instant, Duration};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-legacy").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    let path = fixture.root.join("cold-legacy");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-legacy.mjs");
    let original = |mode| {
        let r = std::process::Command::new("node")
            .arg(&script)
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice::<Value>(&r.stdout).unwrap()
    };
    let seeded = original("seed");
    for row in seeded.as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let expected = validate_artifact(&row["raw"]).unwrap();
        let bytes = js_stringify(&expected).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(bytes.as_bytes())),
            row["hash"]
        );
        let mut with_bom = vec![0xef, 0xbb, 0xbf];
        with_bom.extend(bytes.bytes());
        assert_eq!(Artifact::from_bytes(&with_bom).unwrap().value(), &expected);
        assert!(library.legacy_artifact(id).is_err());
        library.list("", None, None).unwrap();
        let artifact = library.legacy_artifact(id).unwrap();
        assert_eq!(artifact.value(), &expected);
        let fingerprint = Sha256::digest(bytes.as_bytes()).into();
        for format in musebench_core::work::legacy_export::Format::ALL {
            assert!(library.export_reviewed_legacy(id, [0; 32], format).is_err());
            let (file, n) = library
                .export_reviewed_legacy(id, fingerprint, format)
                .unwrap();
            let output = std::fs::read(&file).unwrap();
            assert_eq!(n, output.len());
            assert_eq!(file.extension().unwrap(), format.extension());
            let selected=path.join(format!("{id}.{}",format.extension()));
            std::fs::write(&selected,vec![b'x';output.len()+47]).unwrap();
            let mut handle=std::fs::OpenOptions::new().read(true).write(true).open(&selected).unwrap();
            assert!(library.write_selected_legacy(id,fingerprint,format,&mut handle,||false).is_err());
            assert_eq!(std::fs::metadata(&selected).unwrap().len(),(output.len()+47) as u64);
            assert_eq!(library.write_selected_legacy(id,fingerprint,format,&mut handle,||true).unwrap(),n);
            drop(handle);
            assert_eq!(std::fs::read(&selected).unwrap(),output);
            assert_eq!(
                format!("{:x}", Sha256::digest(&output)),
                row["exports"][format.extension()]
            );
        }
        assert!(
            library
                .copy_verified_legacy("engineering", &artifact, Instant::now())
                .is_err()
        );
        let fresh = library
            .copy_verified_legacy(
                "engineering",
                &artifact,
                Instant::now() + Duration::from_secs(30),
            )
            .unwrap();
        assert_ne!(id, fresh);
    }
    drop(library);
    assert_eq!(
        original("verify"),
        serde_json::json!({"originals":4,"copies":4})
    );
    println!(
        "Original Work cold-opened 4 private copies and their tasks. All 12 workspace exports and 12 selected-file replacements matched original JSON, Markdown and CSV bytes."
    );
}

#[test]
fn original_work_task_reads_selected_source_and_exact_prepared_request(){
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use sha2::{Digest,Sha256};
    use std::fs::{self,File};
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("cold-legacy").unwrap());
    let path=fixture.root.join("cold-legacy");
    let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-cold-legacy.mjs");
    let original=|phase:&str|{
        let run=std::process::Command::new("node").arg(&script).arg(&path).arg(phase).output().unwrap();
        assert!(run.status.success(),"{}",String::from_utf8_lossy(&run.stderr));
        serde_json::from_slice::<serde_json::Value>(&run.stdout).unwrap()
    };
    let mut native=OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    let seeded=original("seed-sources");
    let id=seeded["id"].as_str().unwrap();
    assert!(native.legacy_sources(id).is_err());
    native.list("",None,None).unwrap();
    let prior=native.legacy_sources(id).unwrap();
    assert_eq!(prior.sources.len(),1);
    assert_eq!(prior.project_id,seeded["projectId"]);
    assert_eq!(prior.task_id,seeded["taskId"]);
    let prompt=native.prepare_legacy_prompt(&prior,"  Summarize the totals. ").unwrap();
    assert_eq!(prompt.text(),"Summarize the totals.");
    let selected=path.join("q4-\u{1f319} average.TXT");
    fs::write(&selected,b"bad\0text").unwrap();
    assert!(native.attach_legacy_source_files(&prior,vec![File::open(&selected).unwrap()],&||true).is_err());
    fs::write(&selected,"\u{feff}City,\u{0394}\r\nMontr\u{00e9}al,42\r\n").unwrap();
    assert!(native.attach_legacy_source_files(&prior,vec![File::open(&selected).unwrap()],&||false).is_err());
    assert_eq!(native.legacy_sources(id).unwrap(),prior);
    let second = path.join("notes.md");
    fs::write(&second,b"invalid\0source").unwrap();
    let batch = || vec![File::open(&selected).unwrap(), File::open(&second).unwrap()];
    assert!(native.attach_legacy_source_files(&prior,batch(),&||true).is_err());
    assert_eq!(native.legacy_sources(id).unwrap(),prior);
    let inputs = path.join("new-projects/musebench-native-workspaces").join(format!("work-{id}")).join("inputs");
    assert_eq!(fs::read_dir(&inputs).unwrap().count(), 1);
    fs::write(&second,b"Quarterly notes").unwrap();
    let sources=native.attach_legacy_source_files(&prior,batch(),&||true).unwrap();
    assert!(native.verify_legacy_prompt(&prompt).is_err());
    assert!(native.attach_legacy_source_files(&prior,vec![File::open(&selected).unwrap()],&||true).is_err());
    assert_eq!(sources.sources.len(),3);
    let reviewed=native.prepare_legacy_prompt(&sources,prompt.text()).unwrap();
    native.verify_legacy_prompt(&reviewed).unwrap();
    let observed=format!("{:x}",Sha256::digest(reviewed.prompt().as_bytes()));
    drop(native);
    let read=original("verify-sources");
    assert_eq!(read["promptSha256"],observed);
    let mut reopened=OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.list("",None,None).unwrap();
    reopened.verify_legacy_prompt(&reviewed).unwrap();
    let saved=path.join("new-projects/musebench-native-workspaces").join(format!("work-{id}")).join(read["sourcePath"].as_str().unwrap());
    fs::write(saved,"City,\u{0394}\r\nMontr\u{00e9}al,43\r\n").unwrap();
    assert!(reopened.verify_legacy_prompt(&reviewed).is_err());
}

#[test]
fn original_work_refresh_recovers_after_cache_commit_and_preserves_bad_workspace(){
    use super::super::closed_work_library::{OrdinaryWorkLibrary,WorkSaveError};
    use std::{fs,os::windows::fs::OpenOptionsExt};
    use serde_json::Value;
    use sha2::{Digest,Sha256};
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("cold-legacy").unwrap());
    let path=fixture.root.join("cold-legacy");
    let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-cold-legacy.mjs");
    let original=|phase:&str|{
        let run=std::process::Command::new("node").arg(&script).arg(&path).arg(phase).output().unwrap();
        assert!(run.status.success(),"{}",String::from_utf8_lossy(&run.stderr));
        serde_json::from_slice::<Value>(&run.stdout).unwrap()
    };
    let mut native=OrdinaryWorkLibrary::open(profile).unwrap();
    let seeded=original("seed-refresh");
    let id=seeded["id"].as_str().unwrap();
    let mut document=seeded["artifact"].clone();
    let source=path.join("new-projects/musebench-native-workspaces").join(format!("work-{id}/work-artifact.json"));
    let work=path.join("source-data/work");
    let cache=work.join(format!("artifacts/{id}.json"));
    let marker=work.join(format!("musebench-refresh-{id}.json"));
    let manifest=work.join("manifest.json");
    native.list("",None,None).unwrap();
    let empty=native.refresh_legacy_item(id,false).unwrap();
    assert!(empty.artifact.is_none()&&empty.warning.is_none()&&!empty.changed);
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache,b"{unfinished").unwrap();
    let unreadable=native.refresh_legacy_item(id,false).unwrap();
    assert!(unreadable.artifact.is_none()&&!unreadable.changed);
    assert!(unreadable.warning.unwrap().starts_with("Saved preview could not be read:"));
    fs::write(&source,document.to_string()).unwrap();
    assert!(native.refresh_legacy_item(id,true).unwrap().changed);
    let previous=fs::read(&manifest).unwrap();
    let original_cache=fs::read(&cache).unwrap();
    fs::write(&source,b"{unfinished").unwrap();
    let fallback=native.refresh_legacy_item(id,true).unwrap();
    assert_eq!(fallback.artifact.unwrap().value(),&document);
    assert!(fallback.warning.is_some()&&!fallback.changed);
    assert_eq!(fs::read(&source).unwrap(),b"{unfinished");
    assert_eq!(fs::read(&cache).unwrap(),original_cache);
    document["title"]="Final saved title".into();
    fs::write(&source,serde_json::to_string_pretty(&document).unwrap()).unwrap();
    let blocker=std::fs::OpenOptions::new().read(true).share_mode(1).open(&manifest).unwrap();
    assert!(matches!(native.refresh_legacy_item(id,true),Err(WorkSaveError::Unknown)));
    assert_eq!(fs::read(&manifest).unwrap(),previous);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&cache).unwrap()).unwrap(),document);
    let intent:Value=serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    drop((blocker,native));
    let reopened=reopen_inner(&path,PolicySource::Test(fixture.local.clone(),fixture.roaming.clone())).unwrap();
    let mut native=OrdinaryWorkLibrary::open(Arc::new(reopened)).unwrap();
    native.list("",None,None).unwrap();
    let resumed=native.refresh_legacy_item(id,true).unwrap();
    assert!(resumed.changed&&resumed.warning.is_none());
    assert!(!marker.exists());
    let saved=fs::read(&manifest).unwrap();
    assert!(!native.refresh_legacy_item(id,true).unwrap().changed);
    assert_eq!(fs::read(&manifest).unwrap(),saved);
    drop(native);
    let read=original("verify-refresh");
    assert_eq!(read["timestamp"],intent["timestamp"]);
    assert_eq!(read["hash"],format!("{:x}",Sha256::digest(fs::read(cache).unwrap())));
}
