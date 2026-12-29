// Candidate test module to place under `artifact::tests` after including the
// private `image_proof` module. Root owns integration and execution. These use
// the existing actual Windows package fixture, real pinned Node/helper files,
// and real CreateProcessW; no mock process or path-only authority is used.

use super::*;

#[cfg(windows)]
#[test]
fn held_image_proofs_retain_original_package_and_fence_alias_mutations() {
    use std::sync::Arc;

    // Positive controls run in an independent disposable fixture before the
    // target package exists or any target ancestor handles are acquired.
    let control_package = Package::new();
    let decoy = control_package.root.join("unleased-positive-control.tmp");
    fs::write(&decoy, b"control").unwrap();
    drop(fs::OpenOptions::new().write(true).open(&decoy).expect("unleased control remains writable"));
    let decoy_moved = control_package.root.join("unleased-positive-control-moved.tmp");
    fs::rename(&decoy, &decoy_moved).expect("unleased control can be renamed");
    let decoy_alias = control_package.root.join("unleased-positive-control-hardlink.tmp");
    fs::hard_link(&decoy_moved, &decoy_alias).expect("filesystem supports hardlink positive control");
    fs::remove_file(&decoy_alias).unwrap();
    fs::remove_file(&decoy_moved).unwrap();

    let node = PathBuf::from(std::env::var_os("MUSEBENCH_LG_NODE").expect("pinned Node"));
    let (validation, package_root) = owner_launch_fixture("packaged", &node, b"fixture worker");
    let authority = test_mint_packaged_authority(validation).expect("marked fixture package");
    let package_weak = Arc::downgrade(authority.package());
    #[repr(C)]
    struct FileIdInfo { volume_serial: u64, identifier: [u8; 16] }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(file: *mut std::ffi::c_void, class: i32, data: *mut std::ffi::c_void, size: u32) -> i32;
    }
    let mut original_helper_id = FileIdInfo { volume_serial: 0, identifier: [0; 16] };
    let original_helper = authority.held_helper_handle().unwrap() as *mut std::ffi::c_void;
    assert_ne!(unsafe { GetFileInformationByHandleEx(original_helper, 18, (&mut original_helper_id as *mut FileIdInfo).cast(), std::mem::size_of::<FileIdInfo>() as u32) }, 0);
    let helper = authority.held_helper_image_proof().expect("original held helper proof");
    let runtime = authority.held_node_image_proof().expect("original held Node proof");
    assert_eq!(helper.kind(), HeldImageKind::Helper);
    assert_eq!(runtime.kind(), HeldImageKind::Node);
    assert_eq!(helper.identity(), HeldFileId { volume_serial: original_helper_id.volume_serial, identifier: original_helper_id.identifier }, "proof comes from exact authority-held helper handle");
    helper.revalidate_held_source().unwrap();
    runtime.revalidate_held_source().unwrap();
    assert_ne!(helper.identity(), runtime.identity());
    drop(authority);
    assert!(package_weak.upgrade().is_some(), "proofs retain the exact validated package Arc");

    let helper_path = helper.application_path().to_path_buf();


    assert!(
        sharing_or_access_denied(&fs::OpenOptions::new().write(true).open(&helper_path).expect_err("retained original helper guard denies a write open")),
        "write refusal is attributable to Windows sharing/access guard"
    );
    let renamed = package_root.join("native/bin/MuseBenchJob.rename-attempt.exe");
    let rename_error = fs::rename(&helper_path, &renamed).expect_err("held file cannot be renamed");
    assert!(sharing_or_access_denied(&rename_error), "rename refusal is attributable to Windows sharing/access guard: {rename_error}");
    assert!(!renamed.exists());
    let delete_error = fs::remove_file(&helper_path).expect_err("held file cannot be deleted");
    assert!(sharing_or_access_denied(&delete_error), "delete refusal is attributable to Windows sharing/access guard: {delete_error}");
    let moved_root = package_root.with_extension("rename-attempt");
    let ancestor_error = fs::rename(&package_root, &moved_root).expect_err("retained ancestor handles fence rename");
    assert!(sharing_or_access_denied(&ancestor_error), "ancestor rename refusal is attributable to guard: {ancestor_error}");
    assert!(!moved_root.exists());
    // A real symlink alias to this exact validated package is rejected by the
    // production validator, even while the original authority remains held.
    let reparse_alias = package_root.with_extension("reparse-alias");
    std::os::windows::fs::symlink_dir(&package_root, &reparse_alias)
        .expect("create actual disposable package-root reparse alias");
    assert!(validate_package(&reparse_alias, None).is_err(), "validator rejects reparse-root alias");
    fs::remove_dir(reparse_alias).unwrap();

    // A filesystem may allow creating a hard link despite the sharing lease.
    // Either the OS refuses it or revalidation sees the extra link and refuses
    // authority. Clean the disposable alias only after dropping every proof.
    let alias = package_root.join("external-helper-alias.exe");
    let alias_created = fs::hard_link(&helper_path, &alias).is_ok();
    if alias_created {
        assert!(helper.revalidate_held_source().is_err(), "new link invalidates held-image proof");
    } else {
        helper.revalidate_held_source().unwrap();
    }
    drop(helper);
    drop(runtime);
    assert!(package_weak.upgrade().is_none(), "last proof releases exact package Arc");
    if alias_created {
        fs::remove_file(alias).expect("remove disposable alias after proof release");
    }
}

#[cfg(windows)]
fn sharing_or_access_denied(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

#[cfg(windows)]
#[test]
fn original_held_node_path_stays_suspended_until_verified_and_mismatch_never_resumes() {
    use std::{
        ffi::{c_void, OsString},
        os::windows::ffi::{OsStrExt, OsStringExt},
    };

    #[repr(C)]
    struct StartupInfo {
        cb: u32, reserved: *mut u16, desktop: *mut u16, title: *mut u16,
        x: u32, y: u32, x_size: u32, y_size: u32, x_chars: u32, y_chars: u32,
        fill: u32, flags: u32, show: u16, reserved_count: u16,
        reserved_bytes: *mut u8, stdin: *mut c_void, stdout: *mut c_void, stderr: *mut c_void,
    }
    #[repr(C)]
    struct ProcessInfo { process: *mut c_void, thread: *mut c_void, pid: u32, tid: u32 }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateProcessW(app: *const u16, cmd: *mut u16, pa: *mut c_void, ta: *mut c_void,
            inherit: i32, flags: u32, env: *mut c_void, cwd: *const u16,
            startup: *mut StartupInfo, info: *mut ProcessInfo) -> i32;
        fn QueryFullProcessImageNameW(process: *mut c_void, flags: u32, image: *mut u16, size: *mut u32) -> i32;
        fn CompareStringOrdinal(a: *const u16, alen: i32, b: *const u16, blen: i32, ignore_case: i32) -> i32;
        fn ResumeThread(thread: *mut c_void) -> u32;
        fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn GetProcessId(process: *mut c_void) -> u32;
        fn GetProcessIdOfThread(thread: *mut c_void) -> u32;
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(job: *mut c_void, class: i32, data: *const c_void, size: u32) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
        fn QueryInformationJobObject(job: *mut c_void, class: i32, data: *mut c_void, size: u32, returned: *mut u32) -> i32;
        fn GetProcessTimes(process: *mut c_void, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    #[repr(C)]
    struct BasicJobAccounting {
        total_user_time: i64, total_kernel_time: i64, this_period_user_time: i64,
        this_period_kernel_time: i64, total_page_faults: u32, total_processes: u32, active_processes: u32,
        total_terminated_processes: u32,
    }
    #[repr(C)]
    struct JobPidList { assigned: u32, count: u32, ids: [usize; 64] }
    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        process_time: i64, job_time: i64, flags: u32, min_working_set: usize,
        max_working_set: usize, active_limit: u32, affinity: usize, priority: u32,
        scheduling: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits, io: [u64; 6], process_memory: usize,
        job_memory: usize, peak_process_memory: usize, peak_job_memory: usize,
    }
    struct TestJob(*mut c_void);
    impl TestJob {
        fn new() -> Self {
            let handle = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
            assert!(!handle.is_null(), "create disposable child Job");
            let mut limits = ExtendedLimits::default();
            limits.basic.flags = 0x00002000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            assert_ne!(unsafe { SetInformationJobObject(handle, 9, (&limits as *const ExtendedLimits).cast(), std::mem::size_of::<ExtendedLimits>() as u32) }, 0, "close job kills any child left by a test failure");
            Self(handle)
        }
        fn assign(&self, process: *mut c_void) {
            assert_ne!(unsafe { AssignProcessToJobObject(self.0, process) }, 0, "assign exact suspended process handle to test Job");
            let mut member = 0;
            assert_ne!(unsafe { IsProcessInJob(process, self.0, &mut member) }, 0);
            assert_ne!(member, 0, "exact suspended process is in test Job");
        }
        #[track_caller]
        fn assert_drained(&self) {
            // The process handle can signal before Job accounting catches up.
            // Require both views to be empty together before reusing this Job.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let mut accounting: BasicJobAccounting = unsafe { std::mem::zeroed() };
                assert_ne!(unsafe { QueryInformationJobObject(self.0, 1, (&mut accounting as *mut BasicJobAccounting).cast(), std::mem::size_of::<BasicJobAccounting>() as u32, std::ptr::null_mut()) }, 0);
                let mut pids = JobPidList { assigned: 0, count: 64, ids: [0; 64] };
                assert_ne!(unsafe { QueryInformationJobObject(self.0, 3, (&mut pids as *mut JobPidList).cast(), std::mem::size_of::<JobPidList>() as u32, std::ptr::null_mut()) }, 0);
                if accounting.active_processes == 0 && pids.count == 0 && pids.assigned == 0 {
                    return;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "test Job did not drain within 5s (active {}, PID count {}, assigned {})",
                    accounting.active_processes, pids.count, pids.assigned,
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    impl Drop for TestJob { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
    struct Suspended(*mut c_void, *mut c_void, bool);
    impl Drop for Suspended {
        fn drop(&mut self) {
            unsafe {
                if !self.2 { let _ = TerminateProcess(self.0, 125); let _ = WaitForSingleObject(self.0, 5000); }
                let _ = CloseHandle(self.1); let _ = CloseHandle(self.0);
            }
        }
    }
    fn wide(s: &std::ffi::OsStr) -> Vec<u16> { s.encode_wide().chain([0]).collect() }
    fn launch(app: &std::path::Path, marker: &std::path::Path, cwd: &std::path::Path, job: &TestJob) -> Suspended {
        let app_w = wide(app.as_os_str());
        let cwd_w = wide(cwd.as_os_str());
        let command = format!("\"{}\" -e \"require('node:fs').writeFileSync(process.argv[1], 'ran')\" \"{}\"", app.display(), marker.display());
        let mut command_w: Vec<u16> = OsStrExt::encode_wide(std::ffi::OsStr::new(&command)).chain([0]).collect();
        let mut startup: StartupInfo = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<StartupInfo>() as u32;
        let mut info: ProcessInfo = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { CreateProcessW(app_w.as_ptr(), command_w.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), 0, 0x08000004, std::ptr::null_mut(), cwd_w.as_ptr(), &mut startup, &mut info) }, 0, "launch from handle-derived path: {}", std::io::Error::last_os_error());
        let child = Suspended(info.process, info.thread, false);
        assert_ne!(info.pid, 0);
        assert_eq!(unsafe { GetProcessId(child.0) }, info.pid, "original CreateProcessW process handle");
        assert_eq!(unsafe { GetProcessIdOfThread(child.1) }, info.pid, "original CreateProcessW thread belongs to process");
        job.assign(child.0);
        child
    }
    fn process_path_matches(process: *mut c_void, expected: &std::path::Path) -> bool {
        let mut actual = vec![0u16; 32768]; let mut count = actual.len() as u32;
        assert_ne!(unsafe { QueryFullProcessImageNameW(process, 0, actual.as_mut_ptr(), &mut count) }, 0);
        actual.truncate(count as usize);
        let actual_path = fs::canonicalize(PathBuf::from(OsString::from_wide(&actual))).unwrap();
        let expected_path = fs::canonicalize(expected).unwrap();
        let actual = wide(actual_path.as_os_str());
        let expected = wide(expected_path.as_os_str());
        unsafe { CompareStringOrdinal(actual.as_ptr(), (actual.len() - 1) as i32, expected.as_ptr(), (expected.len() - 1) as i32, 1) == 2 }
    }

    // Positive controls run in an independent disposable fixture before the
    // target package exists or any target ancestor handles are acquired.
    let control_package = Package::new();
    let decoy = control_package.root.join("unleased-positive-control.tmp");
    fs::write(&decoy, b"control").unwrap();
    drop(fs::OpenOptions::new().write(true).open(&decoy).expect("unleased control remains writable"));
    let decoy_moved = control_package.root.join("unleased-positive-control-moved.tmp");
    fs::rename(&decoy, &decoy_moved).expect("unleased control can be renamed");
    let decoy_alias = control_package.root.join("unleased-positive-control-hardlink.tmp");
    fs::hard_link(&decoy_moved, &decoy_alias).expect("filesystem supports hardlink positive control");
    fs::remove_file(&decoy_alias).unwrap();
    fs::remove_file(&decoy_moved).unwrap();

    let node = PathBuf::from(std::env::var_os("MUSEBENCH_LG_NODE").expect("pinned Node"));
    let (first, first_root) = owner_launch_fixture("packaged", &node, b"fixture worker");
    let first = test_mint_packaged_authority(first).unwrap();
    let expected = first.held_node_image_proof().unwrap();
    let job = TestJob::new();
    let helper_proof = first.held_helper_image_proof().unwrap();
    let helper_unused_marker = first_root.join("held-helper-never-started-node-argument");
    let mut helper_child = launch(helper_proof.application_path(), &helper_unused_marker, &first_root, &job);
    assert_eq!(unsafe { WaitForSingleObject(helper_child.0, 0) }, 258, "original held helper remains suspended");
    assert!(process_path_matches(helper_child.0, helper_proof.application_path()), "suspended helper path agrees with original held helper proof");
    helper_proof.revalidate_held_source().unwrap();
    assert_ne!(unsafe { TerminateProcess(helper_child.0, 125) }, 0, "terminate exact suspended helper handle");
    assert_eq!(unsafe { WaitForSingleObject(helper_child.0, 5000) }, 0);
    // No marker is claimed here: the helper is not Node and ignores the `-e`
    // payload. The evidence is suspended state, no ResumeThread call in this
    // branch, and successful termination/wait on the original process handle.
    helper_child.2 = true;
    drop(helper_child);
    drop(helper_proof);
    job.assert_drained();
    let marker = first_root.join("held-node-ran");
    assert!(expected.revalidate_held_source().is_ok());
    let mut child = launch(expected.application_path(), &marker, &first_root, &job);
    assert_ne!(unsafe { GetProcessId(child.0) }, 0, "retain exact process handle returned by CreateProcessW");
    assert_eq!(unsafe { WaitForSingleObject(child.0, 0) }, 258, "process must still be suspended");
    let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
    assert_ne!(unsafe { GetProcessTimes(child.0, &mut created, &mut exited, &mut kernel, &mut user) }, 0);
    assert_ne!(created, 0);
    assert!(process_path_matches(child.0, expected.application_path()), "reported image name is only a consistency check");
    assert!(expected.revalidate_held_source().is_ok());
    assert!(!marker.exists(), "payload did not run before the proof gate");
    assert_eq!(unsafe { ResumeThread(child.1) }, 1, "first resume count proves still suspended");
    // The child can finish between a marker read and a process status query.
    // Its only action is a synchronous write, so inspect the file after exit.
    assert_eq!(unsafe { WaitForSingleObject(child.0, 8000) }, 0);
    assert_eq!(fs::read(&marker).unwrap(), b"ran", "complete marker after normal child exit");
    child.2 = true;
    drop(child);
    job.assert_drained();
    drop(expected);
    drop(first);

    // Launch a different validated package's Node while holding the expected
    // proof for package one. The suspended process path mismatch must terminate
    // through this original process handle; there is deliberately no resume.
    let (second, second_root) = owner_launch_fixture("packaged", &node, b"fixture worker");
    let second = test_mint_packaged_authority(second).unwrap();
    let wrong = second.held_node_image_proof().unwrap();
    let expected = { let (v, _) = owner_launch_fixture("packaged", &node, b"fixture worker"); let a = test_mint_packaged_authority(v).unwrap(); a.held_node_image_proof().unwrap() };
    let marker = second_root.join("wrong-held-node-ran");
    let mut mismatch = launch(wrong.application_path(), &marker, &second_root, &job);
    assert_eq!(unsafe { WaitForSingleObject(mismatch.0, 0) }, 258);
    assert!(!process_path_matches(mismatch.0, expected.application_path()), "wrong package image must mismatch expected held proof");
    assert_ne!(unsafe { TerminateProcess(mismatch.0, 125) }, 0);
    assert_eq!(unsafe { WaitForSingleObject(mismatch.0, 5000) }, 0);
    assert!(!marker.exists(), "mismatched suspended image must never execute");
    mismatch.2 = true;
    drop(mismatch);
    job.assert_drained();
}

