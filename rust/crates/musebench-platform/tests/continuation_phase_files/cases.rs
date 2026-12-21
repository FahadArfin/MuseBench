use super::{
    PhaseRead, PhaseReceiptSlot as Receipt, PilotProfile, UiRequestSlot as Request, phase_test,
};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

// Deliberately retained, including after assertion failures, for root evidence.
struct Fixture {
    root: PathBuf,
    data: PathBuf,
    phase: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "muse-phase-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let data = root.join("profiles/run");
        fs::create_dir_all(&data).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), br#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let phase = data.join("continuation-phase-v3");
        Self { root, data, phase }
    }
    fn owner(&self) -> PilotProfile {
        PilotProfile::open(&self.root, &self.data).unwrap()
    }
    fn dir(&self) {
        fs::create_dir(&self.phase).unwrap();
    }
    fn data_file(&self, name: &str) -> PathBuf {
        self.phase.join(format!("{name}.json"))
    }
    fn marker(&self, name: &str) -> PathBuf {
        self.phase.join(format!("{name}.json.ready"))
    }
    fn ready(&self, name: &str, bytes: &[u8]) {
        fs::write(self.data_file(name), bytes).unwrap();
        fs::write(self.marker(name), []).unwrap();
    }
}

#[test]
fn absent_directory_and_unmarked_growing_data_are_pending_without_creation_or_read() {
    let f = Fixture::new();
    let owner = f.owner();
    assert_eq!(
        owner.read_measurement_phase(Receipt::Armed).unwrap(),
        PhaseRead::Pending
    );
    assert!(!f.phase.exists());
    f.dir();
    let mut producer = fs::File::create(f.data_file("armed")).unwrap();
    producer.write_all(&vec![0xff; 16385]).unwrap();
    producer.flush().unwrap();
    assert_eq!(
        owner.read_measurement_phase(Receipt::Armed).unwrap(),
        PhaseRead::Pending
    );
    producer.write_all(b"still growing").unwrap();
    producer.flush().unwrap();
    assert_eq!(
        owner.read_measurement_phase(Receipt::Armed).unwrap(),
        PhaseRead::Pending
    );
    assert!(
        PilotProfile::open(&f.root, &f.data).is_err(),
        "original owner must retain lease"
    );
}

#[test]
fn all_fixed_receipt_names_and_checkpoint_bounds() {
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    let mut slots = vec![
        (Receipt::Armed, "armed".to_owned()),
        (Receipt::Active, "active".into()),
        (Receipt::Guard, "guard".into()),
        (Receipt::Terminal, "terminal".into()),
        (Receipt::Failure, "failure".into()),
        (Receipt::SourceClosed, "source-closed".into()),
        (
            Receipt::LateCloseObservation,
            "late-close-observation".into(),
        ),
    ];
    for i in 0..12 {
        slots.push((Receipt::Checkpoint(i), format!("checkpoint-{i:02}")));
    }
    for (slot, name) in slots {
        let bytes = format!("{{\"slot\":\"{name}\"}}\n").into_bytes();
        f.ready(&name, &bytes);
        assert_eq!(
            owner.read_measurement_phase(slot).unwrap(),
            PhaseRead::Present(bytes)
        );
    }
    assert!(
        owner
            .read_measurement_phase(Receipt::Checkpoint(12))
            .is_err()
    );
    assert!(
        owner
            .read_measurement_phase(Receipt::Checkpoint(255))
            .is_err()
    );
}

#[test]
fn ready_marker_requires_zero_length_and_existing_bounded_utf8_data() {
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    fs::write(f.marker("armed"), []).unwrap();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    fs::write(f.data_file("armed"), vec![b'x'; 16384]).unwrap();
    assert_eq!(
        owner.read_measurement_phase(Receipt::Armed).unwrap(),
        PhaseRead::Present(vec![b'x'; 16384])
    );
    fs::write(f.data_file("armed"), vec![b'x'; 16385]).unwrap();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    fs::write(f.data_file("armed"), [0xff]).unwrap();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    fs::write(f.data_file("armed"), b"{}\n").unwrap();
    fs::write(f.marker("armed"), b"x").unwrap();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
}

#[test]
fn linked_marker_or_data_is_rejected_and_sentinel_is_untouched() {
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    let sentinel = f.root.join("sentinel");
    fs::write(&sentinel, b"{}\n").unwrap();
    fs::hard_link(&sentinel, f.data_file("armed")).unwrap();
    fs::write(f.marker("armed"), []).unwrap();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    assert_eq!(fs::read(&sentinel).unwrap(), b"{}\n");
    let empty = f.root.join("empty");
    fs::write(&empty, []).unwrap();
    fs::write(f.data_file("active"), b"{}\n").unwrap();
    fs::hard_link(&empty, f.marker("active")).unwrap();
    assert!(owner.read_measurement_phase(Receipt::Active).is_err());
}

#[test]
fn publish_fixed_slots_exact_bytes_and_refuses_overwrite_or_partial_marker() {
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    for (slot, name) in [
        (Request::Ready, "ui-ready"),
        (Request::Started, "ui-started"),
        (Request::Ended, "ui-ended"),
    ] {
        let bytes = format!("{{\"kind\":\"{name}\"}}\n").into_bytes();
        owner.publish_measurement_phase(slot, &bytes).unwrap();
        assert_eq!(fs::read(f.data_file(name)).unwrap(), bytes);
        assert_eq!(fs::metadata(f.marker(name)).unwrap().len(), 0);
        assert!(
            owner
                .publish_measurement_phase(slot, b"replacement")
                .is_err()
        );
        assert_eq!(fs::read(f.data_file(name)).unwrap(), bytes);
    }
}

#[test]
fn invalid_publish_and_existing_entries_never_overwrite_or_delete() {
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"")
            .is_err()
    );
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, &[0xff])
            .is_err()
    );
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, &vec![b'x'; 16385])
            .is_err()
    );
    assert!(!f.data_file("ui-ready").exists());
    fs::write(f.data_file("ui-ready"), b"partial").unwrap();
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"new")
            .is_err()
    );
    assert_eq!(fs::read(f.data_file("ui-ready")).unwrap(), b"partial");
    assert!(!f.marker("ui-ready").exists());
    fs::write(f.marker("ui-started"), b"old").unwrap();
    assert!(
        owner
            .publish_measurement_phase(Request::Started, b"new")
            .is_err()
    );
    assert_eq!(fs::read(f.marker("ui-started")).unwrap(), b"old");
    // A failed marker create must not remove any data it already created.
    if f.data_file("ui-started").exists() {
        assert_eq!(fs::read(f.data_file("ui-started")).unwrap(), b"new");
    }
}

#[test]
fn publishing_does_not_create_missing_source_directory_and_public_paths_cannot_rebind() {
    let f = Fixture::new();
    let other = Fixture::new();
    other.dir();
    let mut owner = f.owner();
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"{}")
            .is_err()
    );
    assert!(!f.phase.exists());
    owner.data_dir = other.data.clone();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"{}")
            .is_err()
    );
    assert!(!other.data_file("ui-ready").exists());
}

#[test]
fn retained_phase_parent_cannot_be_replaced_after_first_observation() {
    let f = Fixture::new();
    f.dir();
    f.ready("armed", b"owned");
    let owner = f.owner();
    assert_eq!(
        owner.read_measurement_phase(Receipt::Armed).unwrap(),
        PhaseRead::Present(b"owned".to_vec())
    );
    let held = f.data.join("held-original");
    match fs::rename(&f.phase, &held) {
        Err(_) => {
            assert!(f.phase.exists());
        } // Windows retained handle denies delete sharing.
        Ok(()) => {
            fs::create_dir(&f.phase).unwrap();
            f.ready("armed", b"alternate");
            assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
            assert!(
                owner
                    .publish_measurement_phase(Request::Ready, b"owned")
                    .is_err()
            );
            assert_eq!(fs::read(f.data_file("armed")).unwrap(), b"alternate");
            assert!(!f.data_file("ui-ready").exists());
            assert_eq!(fs::read(held.join("armed.json")).unwrap(), b"owned");
        }
    }
}

#[test]
fn injected_partial_publication_failures_are_retained_and_cannot_be_retried() {
    use phase_test::{Action, Point};
    for point in [
        Point::AfterDataCreate,
        Point::AfterDataWrite,
        Point::BeforeDataSync,
        Point::AfterDataSync,
        Point::BeforeMarkerCreate,
    ] {
        let f = Fixture::new();
        f.dir();
        let owner = f.owner();
        phase_test::set(point, Action::Fail);
        assert!(
            owner
                .publish_measurement_phase(Request::Ready, b"payload")
                .is_err()
        );
        assert!(
            phase_test::was_fired(),
            "fault boundary was not reached: {point:?}"
        );
        assert!(f.data_file("ui-ready").exists());
        let retained = fs::read(f.data_file("ui-ready")).unwrap();
        if point == Point::AfterDataCreate {
            assert!(retained.is_empty());
        } else {
            assert_eq!(retained, b"payload");
        }
        assert!(!f.marker("ui-ready").exists());
        assert!(
            owner
                .publish_measurement_phase(Request::Ready, b"replacement")
                .is_err()
        );
        assert_eq!(fs::read(f.data_file("ui-ready")).unwrap(), retained);
        assert!(PilotProfile::open(&f.root, &f.data).is_err());
    }
}

#[test]
fn held_parent_is_used_for_read_even_when_substitution_is_attempted_after_check() {
    use phase_test::{Action, Point};
    let f = Fixture::new();
    f.dir();
    f.ready("armed", b"original");
    let owner = f.owner();
    let held = f.data.join("held-after-check");
    phase_test::set(
        Point::AfterParentCheck,
        Action::Substitute {
            phase: f.phase.clone(),
            held: held.clone(),
        },
    );
    let result = owner.read_measurement_phase(Receipt::Armed);
    assert!(phase_test::was_fired());
    assert!(
        matches!(&result, Ok(PhaseRead::Present(bytes)) if bytes == b"original") || result.is_err()
    );
    if held.exists() {
        assert_eq!(fs::read(held.join("armed.json")).unwrap(), b"original");
        assert_eq!(fs::read(f.data_file("armed")).unwrap(), b"alternate");
    } else {
        assert_eq!(fs::read(f.data_file("armed")).unwrap(), b"original");
    }
}

#[test]
fn held_parent_is_used_for_exclusive_create_after_substitution_attempt() {
    use phase_test::{Action, Point};
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    let held = f.data.join("held-after-check");
    phase_test::set(
        Point::AfterParentCheck,
        Action::Substitute {
            phase: f.phase.clone(),
            held: held.clone(),
        },
    );
    let _result = owner.publish_measurement_phase(Request::Ready, b"original");
    assert!(phase_test::was_fired());
    if held.exists() {
        assert!(
            !f.data_file("ui-ready").exists(),
            "alternate parent must receive no created file"
        );
        if held.join("ui-ready.json").exists() {
            assert_eq!(fs::read(held.join("ui-ready.json")).unwrap(), b"original");
        }
    } else if f.data_file("ui-ready").exists() {
        assert_eq!(fs::read(f.data_file("ui-ready")).unwrap(), b"original");
    }
}

#[test]
fn publish_accepts_exact_16k_and_refuses_one_byte_more() {
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    owner
        .publish_measurement_phase(Request::Ready, &vec![b'x'; 16384])
        .unwrap();
    assert_eq!(
        fs::read(f.data_file("ui-ready")).unwrap(),
        vec![b'x'; 16384]
    );
    assert_eq!(fs::metadata(f.marker("ui-ready")).unwrap().len(), 0);
    assert!(
        owner
            .publish_measurement_phase(Request::Started, &vec![b'x'; 16385])
            .is_err()
    );
    assert!(!f.data_file("ui-started").exists());
}

#[test]
fn symlinked_phase_or_child_is_rejected_when_fixture_can_create_links() {
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.dir();
    outside.ready("armed", b"outside");
    #[cfg(windows)]
    let directory_link = std::os::windows::fs::symlink_dir(&outside.phase, &f.phase);
    #[cfg(unix)]
    let directory_link = std::os::unix::fs::symlink(&outside.phase, &f.phase);
    if let Err(error) = directory_link {
        eprintln!("link fixture unavailable; no reparse evidence: {error}");
        return;
    }
    let owner = f.owner();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"new")
            .is_err()
    );
    assert_eq!(fs::read(outside.data_file("armed")).unwrap(), b"outside");
    assert!(!outside.data_file("ui-ready").exists());
}

#[test]
fn failed_attempt_remains_spent_after_partial_fixture_file_disappears() {
    use phase_test::{Action, Point};
    let f = Fixture::new();
    f.dir();
    let owner = f.owner();
    // Invalid input is refused before the slot is reserved.
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"")
            .is_err()
    );
    phase_test::set(Point::AfterDataCreate, Action::Fail);
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"first")
            .is_err()
    );
    assert!(phase_test::was_fired());
    let partial = f.data_file("ui-ready");
    assert!(partial.exists());
    assert_eq!(fs::read(&partial).unwrap(), b"");
    // This fixture-owned removal models external disappearance, not production cleanup.
    fs::remove_file(&partial).unwrap();
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"retry")
            .is_err()
    );
    assert!(!partial.exists(), "spent slot must not be recreated");
    assert!(!f.marker("ui-ready").exists());
    // Other slots remain independent and valid pre-admission refusal did not globally poison them.
    owner
        .publish_measurement_phase(Request::Started, b"other")
        .unwrap();
    assert_eq!(fs::read(f.data_file("ui-started")).unwrap(), b"other");
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
}

#[test]
fn injected_create_close_and_marker_sync_failures_remain_spent() {
    use phase_test::{Action, Point};
    for point in [
        Point::BeforeDataCreate,
        Point::BeforeDataClose,
        Point::BeforeMarkerSync,
        Point::BeforeMarkerClose,
    ] {
        let f = Fixture::new();
        f.dir();
        let owner = f.owner();
        phase_test::set(point, Action::Fail);
        assert!(
            owner
                .publish_measurement_phase(Request::Ready, b"payload")
                .is_err()
        );
        assert!(phase_test::was_fired());
        match point {
            Point::BeforeDataCreate => {
                assert!(!f.data_file("ui-ready").exists());
                assert!(!f.marker("ui-ready").exists());
            }
            Point::BeforeDataClose => {
                assert_eq!(fs::read(f.data_file("ui-ready")).unwrap(), b"payload");
                assert!(!f.marker("ui-ready").exists());
            }
            Point::BeforeMarkerSync | Point::BeforeMarkerClose => {
                assert_eq!(fs::read(f.data_file("ui-ready")).unwrap(), b"payload");
                assert_eq!(fs::metadata(f.marker("ui-ready")).unwrap().len(), 0);
            }
            _ => unreachable!(),
        }
        assert!(
            owner
                .publish_measurement_phase(Request::Ready, b"retry")
                .is_err()
        );
    }
}

#[cfg(windows)]
fn fixture_junction(link: &std::path::Path, target: &std::path::Path) {
    use std::{
        ffi::c_void,
        fs::OpenOptions,
        os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    };
    fs::create_dir(link).unwrap();
    let canonical = target
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let target = canonical.strip_prefix(r"\\?\").unwrap_or(&canonical);
    let substitute: Vec<u16> = format!(r"\??\{target}").encode_utf16().collect();
    let print: Vec<u16> = target.encode_utf16().collect();
    let sub_len = u16::try_from(substitute.len() * 2).unwrap();
    let print_len = u16::try_from(print.len() * 2).unwrap();
    let mut buffer = Vec::new();
    buffer.extend(0xa0000003u32.to_le_bytes());
    buffer.extend(
        u16::try_from(8 + (substitute.len() + print.len() + 2) * 2)
            .unwrap()
            .to_le_bytes(),
    );
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(sub_len.to_le_bytes());
    buffer.extend((sub_len + 2).to_le_bytes());
    buffer.extend(print_len.to_le_bytes());
    for unit in substitute.into_iter().chain([0]).chain(print).chain([0]) {
        buffer.extend(unit.to_le_bytes());
    }
    let handle = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(0x02000000 | 0x00200000)
        .share_mode(7)
        .open(link)
        .unwrap();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            h: *mut c_void,
            code: u32,
            input: *const u8,
            len: u32,
            out: *mut c_void,
            out_len: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    let mut returned = 0;
    // SAFETY: valid handle, buffer and result pointer for the synchronous junction request.
    assert_ne!(
        unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                0x000900a4,
                buffer.as_ptr(),
                buffer.len().try_into().unwrap(),
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        },
        0,
        "actual junction fixture required"
    );
}

#[cfg(windows)]
#[test]
fn actual_junction_parent_and_child_entries_are_rejected() {
    let outside = Fixture::new();
    outside.dir();
    outside.ready("armed", b"outside");
    let parent = Fixture::new();
    fixture_junction(&parent.phase, &outside.phase);
    let owner = parent.owner();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"payload")
            .is_err()
    );
    assert_eq!(fs::read(outside.data_file("armed")).unwrap(), b"outside");
    assert!(!outside.data_file("ui-ready").exists());
    let child = Fixture::new();
    child.dir();
    let owner = child.owner();
    fixture_junction(&child.data_file("armed"), &outside.phase);
    fs::write(child.marker("armed"), []).unwrap();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    fs::write(child.data_file("active"), b"owned").unwrap();
    fixture_junction(&child.marker("active"), &outside.phase);
    assert!(owner.read_measurement_phase(Receipt::Active).is_err());
    fixture_junction(&child.data_file("ui-ready"), &outside.phase);
    assert!(
        owner
            .publish_measurement_phase(Request::Ready, b"payload")
            .is_err()
    );
    assert_eq!(fs::read(outside.data_file("armed")).unwrap(), b"outside");
    assert!(!outside.data_file("ui-ready").exists());
}

#[cfg(windows)]
#[test]
fn actual_file_targeting_reparse_data_and_marker_are_rejected() {
    use std::os::windows::fs::symlink_file;
    let f = Fixture::new();
    f.dir();
    let outside_data = f.root.join("outside-data-sentinel");
    let outside_marker = f.root.join("outside-marker-sentinel");
    fs::write(&outside_data, b"outside-data").unwrap();
    fs::write(&outside_marker, []).unwrap();
    // A fixture setup failure is a test failure, never a silent coverage pass.
    symlink_file(&outside_data, f.data_file("armed"))
        .expect("actual Windows data-file symlink fixture required");
    fs::write(f.marker("armed"), []).unwrap();
    fs::write(f.data_file("active"), b"owned").unwrap();
    symlink_file(&outside_marker, f.marker("active"))
        .expect("actual Windows marker-file symlink fixture required");
    let owner = f.owner();
    assert!(owner.read_measurement_phase(Receipt::Armed).is_err());
    assert!(owner.read_measurement_phase(Receipt::Active).is_err());
    assert_eq!(fs::read(&outside_data).unwrap(), b"outside-data");
    assert_eq!(fs::metadata(&outside_marker).unwrap().len(), 0);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
}
