use musebench_platform::{services::*, windows_services::*};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

#[derive(Default)]
struct Fake {
    selected: Option<PathBuf>,
    cancel: bool,
    clipboard: Option<String>,
    calls: usize,
}
impl WindowsBackend for Fake {
    fn pick(&mut self, _: &NativeActionContext, _: &PlatformRequest) -> PlatformOutcome<PathBuf> {
        self.calls += 1;
        if self.cancel {
            PlatformOutcome::Cancelled
        } else {
            self.selected
                .take()
                .map(PlatformOutcome::Completed)
                .unwrap_or(PlatformOutcome::Denied)
        }
    }
    fn clipboard_read(&mut self) -> PlatformOutcome<String> {
        self.clipboard
            .clone()
            .map(PlatformOutcome::Completed)
            .unwrap_or(PlatformOutcome::Unavailable(
                UnavailableReason::CapabilityUnavailable,
            ))
    }
    fn clipboard_write(&mut self, text: &str) -> PlatformOutcome<()> {
        self.clipboard = Some(text.into());
        PlatformOutcome::Completed(())
    }
    fn external_open(&mut self, _: &str) -> PlatformOutcome<()> {
        self.calls += 1;
        PlatformOutcome::Completed(())
    }
}
fn context(n: usize) -> NativeActionContext {
    NativeActionContext {
        generation: 1,
        window_id: "fixture".into(),
        action_id: format!("action-{n}"),
    }
}
fn muse_picker()->PlatformRequest {
    PlatformRequest::PickOpen{purpose:FilePurpose::MuseExecutable,filters:vec![FileFilter{name:"Muse CLI".into(),extensions:vec!["exe".into()]}]}
}

#[test]
fn muse_picker_refuses_freeform_filters_and_a_different_executable() {
    assert!(!PlatformRequest::PickOpen{purpose:FilePurpose::MuseExecutable,filters:vec![]}.valid());
    let root=fixture();
    let path=root.join("muse.exe");
    std::fs::write(&path,b"inert wrong executable").unwrap();
    let (mut service,files)=setup(Fake{selected:Some(path),..Default::default()});
    assert_eq!(service.request(context(1),muse_picker()),PlatformOutcome::Denied);
    assert_eq!(files.len(),0);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires the explicitly chosen pinned offline bundle file"]
fn muse_picker_verifies_offline_fixture_without_launching_it() {
    use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
    let path=std::env::var_os("MUSEBENCH_OFFLINE_PINNED_CLI_FIXTURE").expect("set the disposable offline bundle file");
    let (mut service,files)=setup(Fake{selected:Some(path.into()),..Default::default()});
    let PlatformOutcome::Completed(PlatformReply::FileGrant{grant_id,..})=service.request(context(1),muse_picker()) else {panic!("picker denied")};
    assert!(files.consume_file(service.grants_mut(),"fixture",&grant_id,FilePurpose::MuseExecutable).is_err());
    let current=Arc::new(AtomicBool::new(true));
    let flag=current.clone();
    let proof=files.consume_muse_executable(service.grants_mut(),"fixture",&grant_id,"selection-1".into(),move ||flag.load(Ordering::Acquire)).unwrap();
    assert!(proof.is_current_for("selection-1"));
    assert!(!proof.is_current_for("selection-2"));
    assert!(files.consume_muse_executable(service.grants_mut(),"fixture",&grant_id,"selection-1".into(),||true).is_err());
    current.store(false,Ordering::Release);
    assert!(!proof.is_current_for("selection-1"));
}
fn fixture() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "muse-platform-{}-{}",
        std::process::id(),
        rand_id()
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn rand_id() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
}
fn setup(fake: Fake) -> (PlatformService<PlatformWindows<Fake>>, RetainedFiles) {
    let files = RetainedFiles::new();
    let host = PlatformWindows::new(fake, files.clone());
    let store = files.grant_store(|| 1);
    (PlatformService::new(1, host, store), files)
}
fn picked(service: &mut PlatformService<PlatformWindows<Fake>>, purpose: FilePurpose) -> String {
    match service.request(
        context(1),
        PlatformRequest::PickOpen {
            purpose,
            filters: vec![],
        },
    ) {
        PlatformOutcome::Completed(PlatformReply::FileGrant { grant_id, .. }) => grant_id,
        other => panic!("{other:?}"),
    }
}
#[test]
fn picker_cancel_and_save_overwrite_decline_issue_no_grant() {
    for request in [
        PlatformRequest::PickOpen {
            purpose: FilePurpose::WorkImport,
            filters: vec![],
        },
        PlatformRequest::PickSave {
            purpose: FilePurpose::WorkExport,
            suggested_name: "fixture.txt".into(),
            filters: vec![],
        },
    ] {
        let (mut service, files) = setup(Fake {
            cancel: true,
            ..Default::default()
        });
        assert_eq!(
            service.request(context(1), request),
            PlatformOutcome::Cancelled
        );
        assert_eq!(files.len(), 0);
    }
}
#[test]
fn unicode_file_is_retained_and_consumed_once_for_exact_purpose() {
    let root = fixture();
    let path = root.join("測試-é.txt");
    std::fs::write(&path, b"fixture").unwrap();
    let (mut service, files) = setup(Fake {
        selected: Some(path),
        ..Default::default()
    });
    let id = picked(&mut service, FilePurpose::WorkImport);
    assert!(files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &id,
            FilePurpose::FinanceCsv
        )
        .is_err());
    let mut file = files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &id,
            FilePurpose::WorkImport,
        )
        .unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut file, &mut text).unwrap();
    assert_eq!(text, "fixture");
    assert!(files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &id,
            FilePurpose::WorkImport
        )
        .is_err());
    drop(file);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn revoke_and_expiry_never_yield_a_handle() {
    let root = fixture();
    let path = root.join("fixture.txt");
    std::fs::write(&path, b"fixture").unwrap();
    let files = RetainedFiles::new();
    let clock = Rc::new(RefCell::new(1));
    let now = clock.clone();
    let mut service = PlatformService::new(
        1,
        PlatformWindows::new(
            Fake {
                selected: Some(path),
                ..Default::default()
            },
            files.clone(),
        ),
        files.grant_store(move || *now.borrow()),
    );
    let id = picked(&mut service, FilePurpose::WorkImport);
    *clock.borrow_mut() = 40_000;
    assert!(files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &id,
            FilePurpose::WorkImport
        )
        .is_err());
    files.revoke_owner(service.grants_mut(), "fixture");
    assert_eq!(files.len(), 0);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn clipboard_bounds_and_unavailable_and_empty() {
    for (input, expected) in [
        (None, 0),
        (Some(String::new()), 1),
        (Some("x".repeat(MAX_TEXT_BYTES + 1)), 2),
    ] {
        let (mut service, _) = setup(Fake {
            clipboard: input,
            ..Default::default()
        });
        let result = service.request(context(1), PlatformRequest::ClipboardReadText {});
        match expected {
            0 => assert!(matches!(result, PlatformOutcome::Unavailable(_))),
            1 => assert_eq!(
                result,
                PlatformOutcome::Completed(PlatformReply::Text {
                    text: String::new()
                })
            ),
            _ => assert_eq!(result, PlatformOutcome::Denied),
        }
    }
}
#[test]
fn malformed_external_destinations_never_dispatch() {
    let files = RetainedFiles::new();
    let mut host = PlatformWindows::new(Fake::default(), files);
    for url in [
        "javascript:alert(1)",
        "file:///C:/fixture",
        "https://trusted.test@evil.test",
        "https://trusted.test\\evil",
        "https://example.test:443/",
    ] {
        assert!(matches!(
            host.request(
                &context(1),
                &PlatformRequest::ExternalOpen {
                    destination: url.into()
                }
            ),
            PlatformOutcome::Denied
        ));
    }
}
#[test]
fn wrong_picker_direction_denied() {
    let (mut service, _) = setup(Fake {
        cancel: true,
        ..Default::default()
    });
    assert_eq!(
        service.request(
            context(1),
            PlatformRequest::PickOpen {
                purpose: FilePurpose::WorkExport,
                filters: vec![]
            }
        ),
        PlatformOutcome::Denied
    );
}
#[cfg(windows)]
#[test]
fn retained_handle_prevents_path_swap_and_rejects_hardlinks() {
    let root = fixture();
    let path = root.join("fixture.txt");
    std::fs::write(&path, b"original").unwrap();
    let (mut service, files) = setup(Fake {
        selected: Some(path.clone()),
        ..Default::default()
    });
    let id = picked(&mut service, FilePurpose::WorkImport);
    assert!(std::fs::rename(&path, root.join("old.txt")).is_err());
    assert!(std::fs::write(&path, b"replacement").is_err());
    let file = files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &id,
            FilePurpose::WorkImport,
        )
        .unwrap();
    drop(file);
    std::fs::hard_link(&path, root.join("alias.txt")).unwrap();
    let (mut service, _) = setup(Fake {
        selected: Some(path),
        ..Default::default()
    });
    assert_eq!(
        service.request(
            context(1),
            PlatformRequest::PickOpen {
                purpose: FilePurpose::WorkImport,
                filters: vec![]
            }
        ),
        PlatformOutcome::Denied
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[cfg(windows)]
#[test]
fn null_or_foreign_window_never_admits_native_action() {
    let backend = SystemWindowsBackend::new(0, 1, "fixture".into());
    assert!(backend.is_err());
}
#[test]
fn cancelled_save_does_not_create_destination() {
    let root = fixture();
    let path = root.join("not-created.txt");
    let (mut service, _) = setup(Fake {
        selected: Some(path.clone()),
        cancel: true,
        ..Default::default()
    });
    assert_eq!(
        service.request(
            context(1),
            PlatformRequest::PickSave {
                purpose: FilePurpose::WorkExport,
                suggested_name: "not-created.txt".into(),
                filters: vec![]
            }
        ),
        PlatformOutcome::Cancelled
    );
    assert!(!path.exists());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn new_save_is_created_only_when_matching_grant_is_consumed() {
    let root = fixture();
    let path = root.join("new.txt");
    let (mut service, files) = setup(Fake {
        selected: Some(path.clone()),
        ..Default::default()
    });
    let result = service.request(
        context(1),
        PlatformRequest::PickSave {
            purpose: FilePurpose::WorkExport,
            suggested_name: "new.txt".into(),
            filters: vec![],
        },
    );
    let PlatformOutcome::Completed(PlatformReply::FileGrant { grant_id, .. }) = result else {
        panic!("{result:?}")
    };
    assert!(!path.exists());
    let file = files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &grant_id,
            FilePurpose::WorkExport,
        )
        .unwrap();
    assert!(path.exists());
    drop(file);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn intervening_new_save_target_is_rejected_and_preserved() {
    let root = fixture();
    let path = root.join("new.txt");
    let (mut service, files) = setup(Fake {
        selected: Some(path.clone()),
        ..Default::default()
    });
    let result = service.request(
        context(1),
        PlatformRequest::PickSave {
            purpose: FilePurpose::WorkExport,
            suggested_name: "new.txt".into(),
            filters: vec![],
        },
    );
    let PlatformOutcome::Completed(PlatformReply::FileGrant { grant_id, .. }) = result else {
        panic!("{result:?}")
    };
    std::fs::write(&path, b"other-owner").unwrap();
    assert!(files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &grant_id,
            FilePurpose::WorkExport
        )
        .is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"other-owner");
    files.revoke_owner(service.grants_mut(), "fixture");
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn symlink_file_and_ancestor_are_rejected() {
    let root = fixture();
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    let path = target.join("fixture.txt");
    std::fs::write(&path, b"fixture").unwrap();
    let link = root.join("linked.txt");
    std::os::windows::fs::symlink_file(&path, &link).unwrap();
    let directory = root.join("linked-dir");
    std::os::windows::fs::symlink_dir(&target, &directory).unwrap();
    for selected in [link.clone(), directory.join("fixture.txt")] {
        let (mut service, _) = setup(Fake {
            selected: Some(selected),
            ..Default::default()
        });
        assert_eq!(
            service.request(
                context(1),
                PlatformRequest::PickOpen {
                    purpose: FilePurpose::WorkImport,
                    filters: vec![]
                }
            ),
            PlatformOutcome::Denied
        );
    }
    std::fs::remove_file(link).unwrap();
    std::fs::remove_dir(directory).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn explicit_owner_revocation_releases_handles_and_denies_old_grant() {
    let root = fixture();
    let path = root.join("fixture.txt");
    std::fs::write(&path, b"fixture").unwrap();
    let (mut service, files) = setup(Fake {
        selected: Some(path.clone()),
        ..Default::default()
    });
    let id = picked(&mut service, FilePurpose::WorkImport);
    files.revoke_owner(service.grants_mut(), "fixture");
    assert!(files
        .consume_file(
            service.grants_mut(),
            "fixture",
            &id,
            FilePurpose::WorkImport
        )
        .is_err());
    assert!(files.is_empty());
    std::fs::write(path, b"released").unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
