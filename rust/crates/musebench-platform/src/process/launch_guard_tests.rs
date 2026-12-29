//! Windows unit tests of the actual private launch path, not a model guard.
//! Intentionally retained leases live only in an independently bounded owner.
use super::*;
use std::{
    cell::Cell,
    ffi::c_void,
    os::windows::{io::AsRawHandle, process::CommandExt},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    AfterParentCreate,
    PanicAfterParentCreate,
    ParentPartialWrite,
    ParentSync,
    SecondRevalidation,
    Spawn,
    AfterHelperSpawn,
    PanicAfterHelperSpawn,
    MissingStdin,
    MissingStdout,
    MissingStderr,
    OutputThread,
    DiagnosticThread,
    BeforeReady,
    WriterUnjoined,
}
thread_local! {
    static FAULT: Cell<Option<Fault>> = const { Cell::new(None) };
    static HELPER_SPAWN_CALLS: Cell<u32> = const { Cell::new(0) };
}
pub(super) fn spawn_helper(command: &mut Command) -> std::io::Result<Child> {
    // Observation only: count the sole actual helper spawn operation before it
    // happens, then return its unmodified OS result. No alternate launcher,
    // success injection, ownership retention or post-Child callback exists.
    HELPER_SPAWN_CALLS.with(|calls| calls.set(calls.get() + 1));
    command.spawn()
}
fn helper_spawn_calls() -> u32 {
    HELPER_SPAWN_CALLS.with(Cell::get)
}
struct FaultScope(Option<Fault>);
impl FaultScope {
    fn new(fault: Fault) -> Self {
        Self(FAULT.with(|slot| slot.replace(Some(fault))))
    }
    fn consumed(&self) -> bool {
        FAULT.with(|slot| slot.get().is_none())
    }
}
impl Drop for FaultScope {
    fn drop(&mut self) {
        FAULT.with(|slot| slot.set(self.0));
    }
}
pub(super) fn take_fault(fault: Fault) -> bool {
    FAULT.with(|slot| {
        if slot.get() == Some(fault) {
            slot.set(None);
            true
        } else {
            false
        }
    })
}
pub(super) fn checkpoint(fault: Fault) -> Result<(), ProcessError> {
    if take_fault(fault) {
        Err(ProcessError::CleanupUnknown)
    } else {
        Ok(())
    }
}
pub(super) fn io_checkpoint(fault: Fault) -> std::io::Result<()> {
    if take_fault(fault) {
        Err(std::io::Error::other("synthetic launch operation failure"))
    } else {
        Ok(())
    }
}
pub(super) fn panic_checkpoint(fault: Fault) {
    assert!(!take_fault(fault), "synthetic launch unwind: {fault:?}");
}
const PARTIAL: &[u8] = b"{\"schemaVersion\":";
pub(super) fn partial_write(parent: &mut fs::File) -> std::io::Result<()> {
    if take_fault(Fault::ParentPartialWrite) {
        // Real bounded bytes go to the real create-new parent file. Then induce
        // the write error; no test guard or fabricated owner is substituted.
        parent.write_all(PARTIAL)?;
        return Err(std::io::Error::other(
            "synthetic partial parent write failure",
        ));
    }
    Ok(())
}
pub(super) fn revalidation_checkpoint() -> Result<(), crate::profile::ProfileError> {
    // Original launch maps its second failed observation to Rejected. Keep that
    // behavior in RED; GREEN must reclassify this post-record failure as unknown.
    if take_fault(Fault::SecondRevalidation) {
        Err(crate::profile::ProfileError(
            "synthetic identity observation failure".into(),
        ))
    } else {
        Ok(())
    }
}

const OWNER_TEST: &str = "process::launch_guard_tests::launch_guard_owner";
const OWNER_ROOT: &str = "MUSEBENCH_LG_OWNER_ROOT";
const OWNER_CASE: &str = "MUSEBENCH_LG_OWNER_CASE";
const OWNER_GATE: &str = "MUSEBENCH_LG_OWNER_GATE";
const MARKER: &str = r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#;
static WRITER_RELEASE: AtomicBool = AtomicBool::new(false);
pub(super) fn await_writer_release() {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !WRITER_RELEASE.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
}
// The bounded child intentionally retains the entire unjoined owner until exit.
// Inspect its live guards, never a pathname or a pre-launch identity snapshot.
thread_local! {
    static UNJOINED_OWNER: Cell<Option<&'static OwnedHost>> = const { Cell::new(None) };
}
pub(super) fn retain_unjoined_owner(host: OwnedHost) {
    UNJOINED_OWNER.with(|owner| owner.set(Some(Box::leak(Box::new(host)))));
}
fn unknown_held_package_identity() -> Option<(u32, u64)> {
    UNJOINED_OWNER.with(|owner| owner.get()?.test_packaged_helper_identity())
}
fn unknown_held_package_handle() -> Option<usize> {
    UNJOINED_OWNER.with(|owner| owner.get()?.test_packaged_helper_handle())
}
fn checked_held_file_identity(handle: usize) -> (u32, u64) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut c_void, info: *mut u32) -> i32;
    }
    assert_ne!(handle, 0);
    let mut info = [0u32; 13];
    assert_ne!(
        unsafe { GetFileInformationByHandle(handle as *mut c_void, info.as_mut_ptr()) },
        0,
        "original held file handle must remain valid"
    );
    (info[7], ((info[11] as u64) << 32) | info[12] as u64)
}
static LEAKED_HELPER: AtomicUsize = AtomicUsize::new(0);
static LEAKED_WRITER: AtomicUsize = AtomicUsize::new(0);
pub(super) fn record_leaked_helper(handle: *mut c_void) {
    LEAKED_HELPER.store(handle as usize, Ordering::Release);
}
pub(super) fn record_leaked_writer(handle: *mut c_void) {
    LEAKED_WRITER.store(handle as usize, Ordering::Release);
}
static NEXT: AtomicU32 = AtomicU32::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        // Root must explicitly select a short disposable base; never defaults
        // to any application profile or accepts a pre-existing fixture root.
        let base = required_path("MUSEBENCH_LG_BASE");
        let base = fs::canonicalize(base).expect("existing disposable base");
        checked_path(&base).expect("non-reparse disposable base");
        let root = base.join(format!(
            "lg-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("create-new disposable fixture");
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), MARKER).unwrap();
        fs::write(root.join("inert.mjs"), INERT_HOST).unwrap();
        Self(fs::canonicalize(root).unwrap())
    }
    fn data(&self) -> PathBuf {
        self.0.join("profiles/run")
    }
    fn record(&self) -> PathBuf {
        self.data().join(".rust-profile-owner.json")
    }
    fn profile(&self) -> Arc<PilotProfile> {
        Arc::new(PilotProfile::open(&self.0, &self.data()).unwrap())
    }
    fn launch(&self) -> HostLaunch {
        let node = required_path("MUSEBENCH_LG_NODE");
        let helper = required_path("MUSEBENCH_LG_HELPER");
        // The caller supplies the independently verified helper identity, while
        // launch_plan itself still checks its fixed official Node digest.
        let helper_hash = std::env::var("MUSEBENCH_LG_HELPER_SHA256")
            .expect("root must pin the selected verified helper digest");
        assert_eq!(helper_hash.len(), 64);
        assert!(helper_hash.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&helper).unwrap())),
            helper_hash.to_ascii_lowercase(),
            "selected helper changed"
        );
        HostLaunch {
            node_exe: node,
            helper_exe: helper,
            working_dir: self.0.join("project"),
            host_script: self.0.join("inert.mjs"),
            generation: "launch-guard-fixture".into(),
            timeout: Some(Duration::from_secs(3)),
        }
    }
}
fn required_path(key: &str) -> PathBuf {
    let path = PathBuf::from(std::env::var_os(key).unwrap_or_else(|| panic!("missing {key}")));
    assert!(path.is_absolute(), "{key} must be absolute");
    path
}

// Fixed inert host: no imports from MuseBench, Muse, SDK, providers or controller.
// It validates the actual inherited parent identity, creates its actual child
// record and speaks only hello/shutdown. The REAL helper supplies all ready,
// exit and Job-cleanup events. A real inert grandchild proves tree supervision.
const INERT_HOST: &str = r#"
import fs from 'node:fs';
import path from 'node:path';
import {spawn} from 'node:child_process';
const arg = name => process.argv[process.argv.indexOf(name) + 1];
const data = arg('--data-dir'), generation = arg('--generation');
const file = path.join(data,'.rust-profile-owner.json');
const parent = JSON.parse(fs.readFileSync(file,'utf8'));
if (parent.schemaVersion !== 1 || parent.generation !== generation || parent.dataDir !== data ||
    parent.capability !== process.env.MUSEBENCH_RUST_OWNER_CAPABILITY || parent.pid <= 0) process.exit(21);
process.kill(parent.pid,0);
const owner = path.join(data,'.rust-host-owner.json');
fs.writeFileSync(owner,JSON.stringify({schemaVersion:1,generation,dataDir:data,pid:process.pid}),{flag:'wx'});
const grandchild = spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore',windowsHide:true});
grandchild.on('error',()=>process.exit(22));
grandchild.unref();
let pending = Buffer.alloc(0);
process.stdin.on('data', chunk => {
 pending = Buffer.concat([pending,chunk]);
 while(pending.length >= 4) {
  const n = pending.readUInt32LE(0); if(n > 4096) process.exit(23);
  if(pending.length < n + 4) return;
  const request = JSON.parse(pending.subarray(4,n+4)); pending = pending.subarray(n+4);
  if(request.protocol !== 1 || request.generation !== generation ||
     !['hello','shutdown'].includes(request.method)) process.exit(24);
  const payload = Buffer.from(JSON.stringify({protocol:1,generation,kind:'response',requestId:request.requestId,result:{ok:true}}));
  const header = Buffer.alloc(4); header.writeUInt32LE(payload.length);
  process.stdout.write(Buffer.concat([header,payload]),()=>{if(request.method === 'shutdown') process.exit(0);});
 }
});
setInterval(()=>{},1000);
"#;

// The owner waits behind a gate until its supervisor assigns its PROCESS HANDLE
// to an outer non-breakaway Job. All helper/root/descendant processes inherit
// that membership. The supervisor retains the Job handle through active==0.
// No PID scan or Child::drop assumption participates in cleanup.
#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_limit: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
}
#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}
#[repr(C)]
#[derive(Default)]
struct Accounting {
    times: [i64; 4],
    faults: u32,
    total: u32,
    active: u32,
    terminated: u32,
}
#[repr(C)]
struct ProcessIds {
    assigned: u32,
    count: u32,
    ids: [usize; 64],
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: i32, data: *const c_void, size: u32)
        -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn QueryInformationJobObject(
        job: *mut c_void,
        class: i32,
        data: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
    fn TerminateJobObject(job: *mut c_void, code: u32) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn DuplicateHandle(
        source: *mut c_void,
        handle: *mut c_void,
        target: *mut c_void,
        duplicate: *mut *mut c_void,
        access: u32,
        inherit: i32,
        options: u32,
    ) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
    fn GetProcessId(process: *mut c_void) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn GetProcessTimes(
        process: *mut c_void,
        created: *mut u64,
        exited: *mut u64,
        kernel: *mut u64,
        user: *mut u64,
    ) -> i32;
    fn QueryFullProcessImageNameW(
        process: *mut c_void,
        flags: u32,
        image: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn GetSystemDirectoryW(directory: *mut u16, size: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}
struct OwnerJob(*mut c_void);
impl OwnerJob {
    fn new() -> Self {
        // SAFETY: null security/name creates an unnamed non-inheritable handle.
        let handle = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        assert!(
            !handle.is_null(),
            "CreateJobObjectW: {}",
            std::io::Error::last_os_error()
        );
        let job = Self(handle);
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE; no breakaway.
                                     // SAFETY: ABI-compatible owned struct and exact buffer length.
        assert_ne!(
            unsafe {
                SetInformationJobObject(
                    job.0,
                    9,
                    (&limits as *const ExtendedLimits).cast(),
                    std::mem::size_of::<ExtendedLimits>() as u32,
                )
            },
            0,
            "SetInformationJobObject: {}",
            std::io::Error::last_os_error()
        );
        job
    }
    fn assign(&self, child: &Child) -> bool {
        // SAFETY: live owned Job and process handles, neither consumed by API.
        unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) != 0 }
    }
    fn accounting(&self) -> Accounting {
        let mut info = Accounting::default();
        // SAFETY: correctly sized/aligned writable accounting buffer.
        assert_ne!(
            unsafe {
                QueryInformationJobObject(
                    self.0,
                    1,
                    (&mut info as *mut Accounting).cast(),
                    std::mem::size_of::<Accounting>() as u32,
                    std::ptr::null_mut(),
                )
            },
            0,
            "QueryInformationJobObject: {}",
            std::io::Error::last_os_error()
        );
        info
    }
    fn process_ids(&self) -> Vec<u32> {
        let mut info = ProcessIds {
            assigned: 0,
            count: 0,
            ids: [0; 64],
        };
        // SAFETY: fixed ABI buffer has aligned ULONG_PTR storage; a truncated
        // list or API refusal is an error, never an empty-Job observation.
        assert_ne!(
            unsafe {
                QueryInformationJobObject(
                    self.0,
                    3,
                    (&mut info as *mut ProcessIds).cast(),
                    std::mem::size_of::<ProcessIds>() as u32,
                    std::ptr::null_mut(),
                )
            },
            0,
            "QueryInformationJobObject(PIDs): {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            info.count, info.assigned,
            "complete owned-Job PID list required"
        );
        assert!(info.count <= 64);
        info.ids[..info.count as usize]
            .iter()
            .map(|pid| u32::try_from(*pid).unwrap())
            .collect()
    }
    fn terminate(&self) {
        // SAFETY: only this test's retained outer Job is terminated.
        assert_ne!(
            unsafe { TerminateJobObject(self.0, 124) },
            0,
            "TerminateJobObject: {}",
            std::io::Error::last_os_error()
        );
    }
}

fn child_identity(owner: &Child) -> (u32, u64, String) {
    let handle = owner.as_raw_handle();
    let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
    let mut image = [0u16; 32768];
    let mut size = image.len() as u32;
    // SAFETY: the live Child retains this process handle through every query;
    // FILETIME uses two DWORDs (eight bytes), compatible with each u64 buffer.
    let pid = unsafe { GetProcessId(handle) };
    assert_eq!(pid, owner.id(), "retained owner handle identity");
    assert_ne!(
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) },
        0,
        "GetProcessTimes: {}",
        std::io::Error::last_os_error()
    );
    assert_ne!(
        unsafe { QueryFullProcessImageNameW(handle, 0, image.as_mut_ptr(), &mut size) },
        0,
        "QueryFullProcessImageNameW: {}",
        std::io::Error::last_os_error()
    );
    assert_ne!(created, 0);
    let image = String::from_utf16(&image[..size as usize]).unwrap();
    (pid, created, image)
}
fn owner_identity(owner: &Child) -> (u32, u64, String) {
    let identity = child_identity(owner);
    assert_eq!(
        fs::canonicalize(&identity.2).unwrap(),
        fs::canonicalize(std::env::current_exe().unwrap()).unwrap(),
        "owner must be the exact test executable"
    );
    identity
}

struct ObservedJobProcess {
    handle: *mut c_void,
    pid: u32,
    created: u64,
    image: PathBuf,
    complete: bool,
}
impl Drop for ObservedJobProcess {
    fn drop(&mut self) {
        // SAFETY: sole retained query handle acquired by OpenProcess below.
        unsafe { CloseHandle(self.handle) };
    }
}
fn log_job_process_identities(pids: &[u32]) -> Vec<ObservedJobProcess> {
    let mut handles = Vec::new();
    for &pid in pids {
        // SAFETY: query/synchronization access only; no PID-based cleanup is
        // possible through these handles. The retained Job owns cleanup.
        let handle = unsafe { OpenProcess(0x00101000, 0, pid) };
        if handle.is_null() {
            eprintln!(
                "launch-guard actual-Job identity requested_pid={pid} open_error={}",
                std::io::Error::last_os_error()
            );
            continue;
        }
        let mut observed = ObservedJobProcess {
            handle,
            pid: 0,
            created: 0,
            image: PathBuf::new(),
            complete: false,
        };
        let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
        let mut image = [0u16; 32768];
        let mut size = image.len() as u32;
        // SAFETY: each live owned handle remains retained in handles throughout
        // this entire diagnostic and its following exact identity assertions.
        let actual_pid = unsafe { GetProcessId(handle) };
        let times_ok =
            unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
        let times_error = (times_ok == 0).then(std::io::Error::last_os_error);
        let image_ok =
            unsafe { QueryFullProcessImageNameW(handle, 0, image.as_mut_ptr(), &mut size) };
        let image_error = (image_ok == 0).then(std::io::Error::last_os_error);
        let image = if image_ok != 0 {
            String::from_utf16_lossy(&image[..size as usize])
        } else {
            String::new()
        };
        eprintln!("launch-guard actual-Job identity requested_pid={pid} handle_pid={actual_pid} created_filetime={created} exited_filetime={exited} image={image:?} times_error={times_error:?} image_error={image_error:?}");
        observed.pid = actual_pid;
        observed.created = created;
        observed.image = PathBuf::from(image);
        observed.complete = actual_pid == pid && times_ok != 0 && created != 0 && image_ok != 0;
        handles.push(observed);
    }
    handles
}

fn assert_no_launch_process_identities(
    pids: &[u32],
    identities: &[ObservedJobProcess],
    owner_pid: u32,
    owner_created: u64,
) {
    // Root captured the exact extra process as System32 conhost.exe, with a
    // creation time after the owner, in the fixed no-launch control. Permit
    // that observed Windows console host only; do not infer from a count/name.
    assert!((1..=2).contains(&pids.len()));
    assert!(pids.contains(&owner_pid));
    assert_eq!(pids.iter().filter(|&&pid| pid == owner_pid).count(), 1);
    assert_eq!(
        identities.len(),
        pids.len(),
        "every actual PID needs a retained identity"
    );
    let mut directory = [0u16; 32768];
    // SAFETY: owned writable UTF-16 output buffer with its exact capacity.
    let size = unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) };
    assert!(size > 0 && (size as usize) < directory.len());
    let system_directory = PathBuf::from(String::from_utf16(&directory[..size as usize]).unwrap());
    let console_host = fs::canonicalize(system_directory.join("conhost.exe")).unwrap();
    let owner_image = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
    for identity in identities {
        assert!(
            identity.complete,
            "actual process identity must be complete"
        );
        let image = fs::canonicalize(&identity.image).unwrap();
        if identity.pid == owner_pid {
            assert_eq!(identity.created, owner_created);
            assert_eq!(image, owner_image);
        } else {
            assert_eq!(
                image, console_host,
                "only the observed actual System32 console host is permitted"
            );
            assert!(
                identity.created > owner_created,
                "console host must be created after this exact owner"
            );
        }
    }
}
impl Drop for OwnerJob {
    fn drop(&mut self) {
        // SAFETY: sole owned Job handle, kill-on-close fallback preserves fixtures.
        unsafe { CloseHandle(self.0) };
    }
}

fn run_owner(case: &str, expects_helper: bool, expects_grandchild: bool) {
    let fixture = Fixture::new();
    // No fixture Drop: every panic/timeout preserves it unless actual owner and
    // all Job descendants have been observed exited and its OS lease reopened.
    let job = OwnerJob::new();
    let gate = fixture.0.join("supervisor.ready");
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", OWNER_TEST, "--nocapture", "--test-threads=1"])
        .env(OWNER_ROOT, &fixture.0)
        .env(OWNER_CASE, case)
        .env(OWNER_GATE, &gate)
        .stdin(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()
        .unwrap();
    if !job.assign(&owner) {
        let error = std::io::Error::last_os_error();
        // The unopened gate guarantees this owner has not launched a helper.
        let _ = owner.kill();
        let _ = owner.wait();
        panic!(
            "outer Job assignment refused ({error}); preserved {}",
            fixture.0.display()
        );
    }
    // No fixture operation can run before the gate. Bind the complete actual
    // Job PID list to the exact process handle, then baseline lifetime accounting.
    // TotalProcesses is association accounting, not a unique-process inventory.
    let identity = owner_identity(&owner);
    let initial_ids = job.process_ids();
    let initial = job.accounting();
    eprintln!("launch-guard gated case={case} owner={} created_filetime={} image={} actual_job_pids={initial_ids:?} total={} active={}", identity.0, identity.1, identity.2, initial.total, initial.active);
    let initial_identities = log_job_process_identities(&initial_ids);
    assert_no_launch_process_identities(&initial_ids, &initial_identities, owner.id(), identity.1);
    drop(initial_identities);
    assert!(initial.total >= 1);
    fs::write(&gate, b"assigned").unwrap();
    if case.starts_with("broker-job-death-") {
        let ready = fixture.0.join("broker-job-ready");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !ready.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "parent exited before broker proof"
            );
            assert!(
                Instant::now() < deadline,
                "broker proof deadline; fixture retained"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let identity = fs::read_to_string(&ready).unwrap();
        let parts: Vec<_> = identity.split_whitespace().collect();
        assert_eq!(parts.len(), 2);
        let pid: u32 = parts[0].parse().unwrap();
        let created: u64 = parts[1].parse().unwrap();
        let ids = job.process_ids();
        assert!(
            ids.contains(&pid),
            "broker must be in independent outer Job"
        );
        let observed = log_job_process_identities(&ids);
        let broker = observed
            .iter()
            .find(|entry| entry.pid == pid && entry.complete)
            .expect("live broker identity");
        assert_eq!(broker.created, created);
        assert_eq!(
            fs::canonicalize(&broker.image).unwrap(),
            fs::canonicalize(required_path("MUSEBENCH_LG_NODE")).unwrap()
        );
        assert_eq!(
            fixture.0.join("broker-job-ran").exists(),
            case == "broker-job-death-running"
        );
        assert_eq!(
            unsafe { WaitForSingleObject(broker.handle, 0) },
            258,
            "broker alive before parent death"
        );
        // The outer supervisor never opens the inner Job. Retain this independently
        // opened exact process handle across parent death and observe kernel exit.
        owner.kill().expect("terminate exact disposable parent");
        assert_eq!(
            unsafe { WaitForSingleObject(broker.handle, 8000) },
            0,
            "broker survived parent death; fixture retained"
        );
        drop(observed);
    }

    if case == "broker-transfer" || case == "broker-owner-fault-helper" {
        let path = fixture.0.join("broker-transfer-proof.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !path.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "owner exited before actual transfer proof"
            );
            assert!(Instant::now() < deadline, "actual transfer proof deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let content = fs::read_to_string(&path).unwrap();
        let p: Vec<_> = content.split_whitespace().collect();
        assert_eq!(p.len(), 4);
        let broker: u32 = p[0].parse().unwrap();
        let broker_time: u64 = p[1].parse().unwrap();
        let helper: u32 = p[2].parse().unwrap();
        let helper_time: u64 = p[3].parse().unwrap();
        let ids = job.process_ids();
        assert!(ids.contains(&broker) && ids.contains(&helper));
        let identities = log_job_process_identities(&ids);
        let b = identities
            .iter()
            .find(|x| x.pid == broker && x.complete)
            .expect("actual live broker");
        let h = identities
            .iter()
            .find(|x| x.pid == helper && x.complete)
            .expect("actual live helper");
        assert_eq!((b.created, h.created), (broker_time, helper_time));
        assert_eq!(
            fs::canonicalize(&b.image).unwrap(),
            fs::canonicalize(required_path("MUSEBENCH_LG_BROKER_FIXTURE")).unwrap()
        );
        assert_eq!(
            fs::canonicalize(&h.image).unwrap(),
            fs::canonicalize(required_path("MUSEBENCH_LG_NODE")).unwrap()
        );
        assert!(
            !fixture.0.join("broker-transfer-ran").exists(),
            "helper must still be suspended"
        );
        fs::write(fixture.0.join("broker-transfer-verified"), b"verified").unwrap();
        drop(identities);
    }

    if case == "packaged-broker-optin" || case == "packaged-broker-spawn" || case == "broker-entry-normal" || case == "broker-entry-early" || case == "broker-entry-resume" || (case == "broker-entry-root" || (case.starts_with("broker-close-fault-") || case.starts_with("broker-input-stall-"))) || (((((case == "broker-entry-adopt" || case == "broker-entry-history-early") || case == "broker-bootstrap-lines") || case == "broker-pipe-transfer") || case == "broker-adopt-fault-worker") || case == "broker-entry-measurement-argv") {
        let stopped = fixture.0.join("packaged-control-stopped");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !stopped.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "owner exited before control cleanup"
            );
            assert!(
                Instant::now() < deadline,
                "control cleanup observation deadline"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let ids = job.process_ids();
        let handles = log_job_process_identities(&ids);
        assert_no_launch_process_identities(&ids, &handles, owner.id(), identity.1);
        fs::write(
            fixture.0.join("packaged-control-verified"),
            b"outer quiescent",
        )
        .unwrap();
        drop(handles);
    }
    if case == "packaged-broker-optin" || case == "packaged-broker-spawn" || case == "broker-entry-normal" || case == "broker-entry-early" || case == "broker-entry-resume" || (case == "broker-entry-root" || (case.starts_with("broker-close-fault-") || case.starts_with("broker-input-stall-"))) || (((((case == "broker-entry-adopt" || case == "broker-entry-history-early") || case == "broker-bootstrap-lines") || case == "broker-pipe-transfer") || case == "broker-adopt-fault-worker") || case == "broker-entry-measurement-argv") {
        let path = fixture.0.join("packaged-broker-proof.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !path.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "owner exited before packaged broker proof"
            );
            assert!(Instant::now() < deadline, "packaged broker proof deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let data = fs::read_to_string(&path).unwrap();
        let values: Vec<_> = data.split_whitespace().collect();
        assert_eq!(values.len(), 2);
        let pid: u32 = values[0].parse().unwrap();
        let created: u64 = values[1].parse().unwrap();
        let ids = job.process_ids();
        assert!(ids.contains(&pid));
        let handles = log_job_process_identities(&ids);
        let actual = handles
            .iter()
            .find(|x| x.pid == pid && x.complete)
            .expect("actual suspended packaged broker");
        assert_eq!(actual.created, created);
        let expected =
            PathBuf::from(fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap());
        assert_eq!(
            fs::canonicalize(&actual.image).unwrap(),
            fs::canonicalize(expected).unwrap()
        );
        fs::write(fixture.0.join("packaged-broker-verified"), b"verified").unwrap();
        drop(handles);
    }

    if case == "packaged-broker-spawn" || case == "broker-entry-normal" || case == "broker-entry-early" || case == "broker-entry-resume" || (case == "broker-entry-root" || (case.starts_with("broker-close-fault-") || case.starts_with("broker-input-stall-"))) || (((((case == "broker-entry-adopt" || case == "broker-entry-history-early") || case == "broker-bootstrap-lines") || case == "broker-pipe-transfer") || case == "broker-adopt-fault-worker") || case == "broker-entry-measurement-argv") {
        let path = fixture.0.join("packaged-spawn-offer-proof.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !path.exists() {
            assert!(owner.try_wait().unwrap().is_none(), "owner exited before actual spawn offer");
            assert!(Instant::now() < deadline, "spawn offer observation deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let proof = fs::read_to_string(path).unwrap();
        let values: Vec<_> = proof.split_whitespace().collect();
        assert_eq!(values.len(), 2);
        let pid: u32 = values[0].parse().unwrap();
        let created: u64 = values[1].parse().unwrap();
        let ids = job.process_ids();
        assert!(ids.contains(&pid));
        let handles = log_job_process_identities(&ids);
        let actual = handles.iter().find(|x| x.pid == pid && x.complete).expect("actual offered helper");
        assert_eq!(actual.created, created);
        let expected = PathBuf::from(fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap());
        assert_eq!(fs::canonicalize(&actual.image).unwrap(), fs::canonicalize(expected).unwrap());
        if case == "broker-entry-normal" || case == "broker-entry-early" || case == "broker-entry-resume" || (case == "broker-entry-root" || (case.starts_with("broker-close-fault-") || case.starts_with("broker-input-stall-"))) || (((((case == "broker-entry-adopt" || case == "broker-entry-history-early") || case == "broker-bootstrap-lines") || case == "broker-pipe-transfer") || case == "broker-adopt-fault-worker") || case == "broker-entry-measurement-argv") {
            let marker = fixture.0.join("broker-entry-observed");
            let present = marker.try_exists().expect("entry marker state must be observable");
            assert!(!fixture.0.join("broker-entry-pending").try_exists().expect("pending marker state must be observable"));
            assert_eq!(present, case == "broker-entry-early", "unexpected actual helper entry state");
            if present { assert_eq!(fs::read(&marker).unwrap(), b"managed-entry\n"); }
        }
        fs::write(fixture.0.join("packaged-spawn-offer-verified"), b"verified").unwrap();
        drop(handles);
    }

    if case == "broker-entry-resume" || (case == "broker-entry-root" || (case.starts_with("broker-close-fault-") || case.starts_with("broker-input-stall-"))) || (((((case == "broker-entry-adopt" || case == "broker-entry-history-early") || case == "broker-bootstrap-lines") || case == "broker-pipe-transfer") || case == "broker-adopt-fault-worker") || case == "broker-entry-measurement-argv") {
        let proof = fixture.0.join("broker-resumed-proof.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !proof.exists() {
            assert!(owner.try_wait().unwrap().is_none(), "owner exited before actual resumed proof");
            assert!(Instant::now() < deadline, "resumed proof deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let values = fs::read_to_string(proof).unwrap();
        let values: Vec<_> = values.split_whitespace().collect();
        assert_eq!(values.len(), 4);
        let broker: u32 = values[0].parse().unwrap();
        let broker_time: u64 = values[1].parse().unwrap();
        let child: u32 = values[2].parse().unwrap();
        let child_time: u64 = values[3].parse().unwrap();
        let ids = job.process_ids();
        let handles = log_job_process_identities(&ids);
        let b = handles.iter().find(|x| x.pid == broker && x.complete).expect("live original broker");
        let h = handles.iter().find(|x| x.pid == child && x.complete).expect("live resumed helper");
        assert_eq!((b.created, h.created), (broker_time, child_time));
        let expected = PathBuf::from(fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap());
        assert_eq!(fs::canonicalize(&b.image).unwrap(), fs::canonicalize(&expected).unwrap());
        assert_eq!(fs::canonicalize(&h.image).unwrap(), fs::canonicalize(&expected).unwrap());
        assert_eq!(fs::read(fixture.0.join("broker-entry-observed")).unwrap(), b"managed-entry\n");
        fs::write(fixture.0.join("broker-resumed-verified"), b"verified").unwrap();
        drop(handles);
    }

    if (case == "broker-entry-root" || (case.starts_with("broker-close-fault-") || case.starts_with("broker-input-stall-"))) || (((((case == "broker-entry-adopt" || case == "broker-entry-history-early") || case == "broker-bootstrap-lines") || case == "broker-pipe-transfer") || case == "broker-adopt-fault-worker") || case == "broker-entry-measurement-argv") {
        let proof = fixture.0.join("broker-root-proof.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !proof.exists() {
            assert!(owner.try_wait().unwrap().is_none(), "owner exited before actual root identity proof");
            assert!(Instant::now() < deadline, "actual root identity observation deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let proof = fs::read_to_string(proof).unwrap();
        let parts: Vec<_> = proof.split_whitespace().collect();
        assert_eq!(parts.len(), 2);
        let pid: u32 = parts[0].parse().unwrap();
        let creation: u64 = parts[1].parse().unwrap();
        let ids = job.process_ids();
        let handles = log_job_process_identities(&ids);
        let root = handles.iter().find(|x| x.pid == pid && x.complete).expect("live actual root in outer Job");
        assert_eq!(root.created, creation);
        let helper = PathBuf::from(fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap());
        let package = helper.parent().unwrap().parent().unwrap().parent().unwrap();
        assert_eq!(fs::canonicalize(&root.image).unwrap(), fs::canonicalize(package.join("runtime/node.exe")).unwrap());
        fs::write(fixture.0.join("broker-root-verified"), b"verified").unwrap();
        drop(handles);
    }

    if let Some(fault) = case.strip_prefix("broker-close-fault-") {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        let deadline = Instant::now() + Duration::from_secs(15);
        while !fixture.0.join("fault-inspection-ready").try_exists().unwrap() {
            assert!(owner.try_wait().unwrap().is_none(), "owner exited before fault observation");
            assert!(Instant::now() < deadline, "fault observation deadline");
            thread::sleep(Duration::from_millis(5));
        }
        let proof = fs::read_to_string(fixture.0.join("packaged-broker-proof.txt")).unwrap();
        let values: Vec<_> = proof.split_whitespace().collect(); assert_eq!(values.len(), 2);
        let pid: u32 = values[0].parse().unwrap(); let expected_created: u64 = values[1].parse().unwrap();
        assert!(job.process_ids().contains(&pid), "broker remains in outer Job");
        let source = unsafe { OpenProcess(0x00101040, 0, pid) }; assert!(!source.is_null());
        let source = unsafe { OwnedHandle::from_raw_handle(source) };
        let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
        assert_eq!(unsafe { GetProcessId(source.as_raw_handle()) }, pid);
        assert_ne!(unsafe { GetProcessTimes(source.as_raw_handle(), &mut created, &mut exited, &mut kernel, &mut user) }, 0);
        assert_eq!(created, expected_created); assert_eq!(unsafe { WaitForSingleObject(source.as_raw_handle(), 0) }, 258);
        let identities = log_job_process_identities(&job.process_ids());
        let actual = identities.iter().find(|v| v.pid == pid && v.complete).expect("independent actual broker");
        assert_eq!(actual.created, expected_created);
        let image = fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap();
        assert_eq!(fs::canonicalize(&actual.image).unwrap(), fs::canonicalize(image).unwrap());
        assert!(PilotProfile::open(&fixture.0, &fixture.data()).is_err(), "original OS profile lease remains");
        let path = fixture.0.join(format!("{fault}-entered"));
        let slots = fs::read_to_string(path).unwrap(); let slots: Vec<_> = slots.split_whitespace().collect();
        assert_eq!(slots.len(), if fault == "writer" { 3 } else { 1 });
        let mut observed = Vec::new();
        for slot in slots {
            assert!(slot.len() == 16 && slot.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
            let value = usize::from_str_radix(slot, 16).unwrap(); assert!(value > 0 && value <= isize::MAX as usize);
            let mut copy = std::ptr::null_mut();
            assert_ne!(unsafe { DuplicateHandle(source.as_raw_handle(), value as *mut c_void, GetCurrentProcess(), &mut copy, 0, 0, 2) }, 0, "duplicate actual observation object");
            observed.push(unsafe { OwnedHandle::from_raw_handle(copy) });
        }
        for object in &observed {
            let wait = unsafe { WaitForSingleObject(object.as_raw_handle(), if fault == "race" { 1000 } else { 0 }) };
            if fault == "worker" { assert_eq!(wait, 258, "actual stdout worker remains live"); }
            else { assert_eq!(wait, 0, "actual completion object must signal"); }
            if fault == "race" {
                // A second immediate wait rejects auto-reset events rather than consuming the production signal.
                assert_eq!(unsafe { WaitForSingleObject(object.as_raw_handle(), 0) }, 0, "completion event must remain signaled");
            }
        }
        let mut done = fs::OpenOptions::new().write(true).create_new(true).open(fixture.0.join("fault-inspection-complete")).unwrap();
        done.write_all(b"observed").unwrap(); done.sync_all().unwrap();
        drop(observed); drop(identities); drop(source);
    }
    if case.starts_with("broker-producer") {
        let deadline = Instant::now() + Duration::from_secs(12);
        let entry = fixture.0.join("broker-entry-observed");
        while !entry.try_exists().expect("entry marker observation") {
            assert!(owner.try_wait().unwrap().is_none(), "owner exited before producer entry observation");
            assert!(Instant::now() < deadline, "producer entry observation deadline");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(fs::read(&entry).unwrap(), b"managed-entry\n");
        let helper = fs::canonicalize(fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap()).unwrap();
        let ids = job.process_ids(); let handles = log_job_process_identities(&ids);
        let helpers = handles.iter().filter(|p| p.complete && fs::canonicalize(&p.image).ok().as_ref() == Some(&helper)).count();
        assert_eq!(helpers, 2, "actual broker and helper live at managed entry");
        let mut release = fs::OpenOptions::new().write(true).create_new(true).open(fixture.0.join("broker-entry-release")).unwrap();
        release.write_all(b"observed").unwrap(); release.sync_all().unwrap();
        drop(handles);
    }
    if case == "broker-entry-adopt" || case == "broker-entry-history-early" || case == "broker-bootstrap-lines" || case == "broker-pipe-transfer" || case == "broker-adopt-fault-worker" || case == "broker-entry-measurement-argv" || case.starts_with("broker-producer") {
        let proof = fixture.0.join("broker-adopt-proof.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !proof.exists() {
            assert!(owner.try_wait().unwrap().is_none(), "owner exited before consuming original owner");
            assert!(Instant::now() < deadline, "adopted original owner observation deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let proof = fs::read_to_string(proof).unwrap();
        let values: Vec<_> = proof.split_whitespace().collect(); assert_eq!(values.len(), 6);
        let broker: u32 = values[0].parse().unwrap(); let broker_time: u64 = values[1].parse().unwrap();
        let helper: u32 = values[2].parse().unwrap(); let helper_time: u64 = values[3].parse().unwrap();
        let root: u32 = values[4].parse().unwrap(); let root_time: u64 = values[5].parse().unwrap();
        let ids = job.process_ids(); let handles = log_job_process_identities(&ids);
        for (pid, time) in [(broker, broker_time), (helper, helper_time), (root, root_time)] {
            let actual = handles.iter().find(|x| x.pid == pid && x.complete).expect("live original process");
            assert_eq!(actual.created, time);
        }
        let helper_path = PathBuf::from(fs::read_to_string(fixture.0.join("packaged-broker-image.txt")).unwrap());
        let expected = fs::canonicalize(helper_path).unwrap();
        let same_image = handles.iter().filter(|x| x.complete && fs::canonicalize(&x.image).ok().as_ref() == Some(&expected)).count();
        assert_eq!(same_image, 2, "only original broker and helper use the held image");
        fs::write(fixture.0.join("broker-adopt-verified"), b"verified").unwrap();
        drop(handles);
    }

    if case == "guid-helper" {
        let path = fixture.0.join("guid-helper-identity.txt");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !path.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "GUID owner exited before identity"
            );
            assert!(
                Instant::now() < deadline,
                "GUID identity deadline; fixture preserved"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let text = fs::read_to_string(&path).unwrap();
        let parts: Vec<_> = text.split_whitespace().collect();
        assert_eq!(parts.len(), 2);
        let pid: u32 = parts[0].parse().unwrap();
        let created: u64 = parts[1].parse().unwrap();
        let pids = job.process_ids();
        assert!(
            pids.contains(&pid),
            "actual helper must be a live Job member"
        );
        let handles = log_job_process_identities(&pids);
        let actual = handles
            .iter()
            .find(|entry| entry.pid == pid && entry.complete)
            .expect("live GUID helper identity");
        assert_eq!(actual.created, created);
        assert_eq!(
            fs::canonicalize(&actual.image).unwrap(),
            fs::canonicalize(fixture.0.join("guid-helper.exe")).unwrap()
        );
        fs::write(fixture.0.join("guid-helper-verified"), b"verified").unwrap();
    }
    if case.starts_with("dos-suspended-") {
        let path = fixture.0.join("suspended-identity.txt");
        let deadline = Instant::now() + Duration::from_secs(12);
        while !path.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "suspended owner exited before observation"
            );
            assert!(
                Instant::now() < deadline,
                "suspended identity deadline; fixture preserved"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let text = fs::read_to_string(&path).unwrap();
        let values: Vec<_> = text.split_whitespace().collect();
        assert_eq!(values.len(), 2);
        let pid: u32 = values[0].parse().unwrap();
        let created: u64 = values[1].parse().unwrap();
        let pids = job.process_ids();
        assert!(
            pids.contains(&pid),
            "suspended process must be in actual outer Job"
        );
        let observed = log_job_process_identities(&pids);
        let process = observed
            .iter()
            .find(|p| p.pid == pid && p.complete)
            .expect("live actual process identity");
        assert_eq!(process.created, created);
        let expected = if case == "dos-suspended-wrong" {
            "image-b.exe"
        } else {
            "image-a.exe"
        };
        assert_eq!(
            fs::canonicalize(&process.image).unwrap(),
            fs::canonicalize(fixture.0.join(expected)).unwrap()
        );
        assert!(
            !fixture.0.join("suspended-ran").exists(),
            "payload ran before approval boundary"
        );
        fs::write(fixture.0.join("suspended-verified"), b"verified").unwrap();
    }
    if case == "slot-lifetime" {
        let path = fixture.0.join("slot-root-identity.txt");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !path.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "slot owner exited before identity"
            );
            assert!(
                Instant::now() < deadline,
                "slot identity deadline; fixture preserved"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let text = fs::read_to_string(&path).unwrap();
        let parts: Vec<_> = text.split_whitespace().collect();
        assert_eq!(parts.len(), 2);
        let pid: u32 = parts[0].parse().unwrap();
        let created: u64 = parts[1].parse().unwrap();
        let pids = job.process_ids();
        assert!(
            pids.contains(&pid),
            "actual root is in independently supervised outer Job"
        );
        let handles = log_job_process_identities(&pids);
        let actual = handles
            .iter()
            .find(|entry| entry.pid == pid && entry.complete)
            .expect("live independently queried Job root");
        assert_eq!(actual.created, created);
        assert_eq!(
            fs::canonicalize(&actual.image).unwrap(),
            fs::canonicalize(required_path("MUSEBENCH_LG_NODE")).unwrap()
        );
        fs::write(fixture.0.join("slot-root-identity-verified"), b"verified").unwrap();
        drop(handles);
    }
    if case == "root-identity-transfer" {
        let identity_file = fixture.0.join("root-identity-observed.txt");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !identity_file.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "owner exited before identity; fixture preserved"
            );
            assert!(
                Instant::now() < deadline,
                "identity observation deadline; fixture preserved"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let text = fs::read_to_string(&identity_file).unwrap();
        let parts: Vec<_> = text.split_whitespace().collect();
        assert_eq!(parts.len(), 2);
        let pid: u32 = parts[0].parse().unwrap();
        let created: u64 = parts[1].parse().unwrap();
        let pids = job.process_ids();
        assert!(
            pids.contains(&pid),
            "reported root must be in actual supervised outer Job"
        );
        let handles = log_job_process_identities(&pids);
        let actual = handles
            .iter()
            .find(|entry| entry.pid == pid && entry.complete)
            .expect("actual live Job member must have retained query handle");
        assert_eq!(
            actual.created, created,
            "actual independent creation identity"
        );
        assert_eq!(
            fs::canonicalize(&actual.image).unwrap(),
            fs::canonicalize(required_path("MUSEBENCH_LG_NODE")).unwrap()
        );
        fs::write(fixture.0.join("root-identity-verified"), b"verified").unwrap();
        // Independent observation handles are held until this point; outer Job
        // cleanup remains the existing active-zero and empty-PID proof below.
        drop(handles);
    }
    if case == "accounting-only" {
        let reached = fixture.0.join("accounting-before-return");
        let observation_deadline = Instant::now() + Duration::from_secs(5);
        while !reached.exists() {
            assert!(
                owner.try_wait().unwrap().is_none(),
                "diagnostic owner exited before observation"
            );
            assert!(
                Instant::now() < observation_deadline,
                "diagnostic observation deadline"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let alive_ids = job.process_ids();
        let alive = job.accounting();
        eprintln!(
            "launch-guard NO-LAUNCH owner-before-return pids={alive_ids:?} total={} active={}",
            alive.total, alive.active
        );
        let identities = log_job_process_identities(&alive_ids);
        assert_no_launch_process_identities(&alive_ids, &identities, owner.id(), identity.1);
        drop(identities);
        fs::write(fixture.0.join("accounting-may-return"), b"observed").unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = owner.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            job.terminate();
            break owner.wait().unwrap();
        }
        thread::sleep(Duration::from_millis(20));
    };
    let descendant_deadline = Instant::now() + Duration::from_secs(10);
    while job.accounting().active != 0 && Instant::now() < descendant_deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let mut info = job.accounting();
    let unbounded_descendant = info.active != 0;
    if unbounded_descendant {
        job.terminate();
        let cleanup_deadline = Instant::now() + Duration::from_secs(5);
        while job.accounting().active != 0 && Instant::now() < cleanup_deadline {
            thread::sleep(Duration::from_millis(20));
        }
        info = job.accounting();
    }
    eprintln!("launch-guard case={case} owner={} status={status} gated_total={} total={} active={} terminated={} timed_out={timed_out} preserved={}", owner.id(), initial.total, info.total, info.active, info.terminated, fixture.0.display());
    assert_eq!(info.active, 0, "live descendants: preserve fixture");
    assert!(
        job.process_ids().is_empty(),
        "actual owned-Job PID list must also be empty"
    );
    assert!(
        !timed_out && !unbounded_descendant,
        "outer deadline exceeded; fixture preserved even after emergency Job cleanup"
    );
    if case == "broker-adopt-fault-worker" {
        assert!(fixture.0.join("worker-entered").try_exists().unwrap(), "actual worker gate was entered");
        assert!(fixture.0.join("worker-join-timeout").try_exists().unwrap(), "actual join deadline elapsed");
        assert!(!fixture.0.join("worker-timeout").try_exists().unwrap(), "worker gate itself must not time out");
    }
    // The owner process's actual exit must release any deliberately retained
    // original lease. This is independent of whether sidecar bytes survived.
    drop(fixture.profile());
    let minimum = if expects_grandchild {
        4
    } else if expects_helper {
        2
    } else {
        1
    };
    assert!(
        info.total >= minimum,
        "expected real process count {minimum}"
    );
    // Lifetime accounting is retained as diagnostic evidence. It is not the
    // no-helper oracle: the owner asserts actual command.spawn call counts at
    // the production operation boundary. Actual Job identities/active==0 above
    // remain the independent OS cleanup proof, including every descendant.
    // Delete only this create-new direct child of the explicit disposable base,
    // after the retained Job proved every descendant dead and the lock reopened.
    // Failed assertions stay reviewable for root; no failed fixture is deleted.
    assert!(
        if case.starts_with("broker-job-death-") {
            !status.success()
        } else {
            status.success()
        },
        "owner assertions failed; fixture preserved"
    );
    let base = fs::canonicalize(required_path("MUSEBENCH_LG_BASE")).unwrap();
    assert_eq!(fixture.0.parent(), Some(base.as_path()));
    assert_eq!(
        fs::read_to_string(fixture.0.join(".musebench-rust-pilot-fixture.json")).unwrap(),
        MARKER
    );
    fs::remove_dir_all(&fixture.0).unwrap();
}

macro_rules! owner_test {
    ($name:ident, $case:literal, $helper:literal) => {
        #[test]
        fn $name() {
            run_owner($case, $helper, false);
        }
    };
}
// Break caught: arming on refusal/collision leaks a lease or alters foreign bytes.
owner_test!(
    invalid_node_hash_releases_original_lease,
    "invalid-node",
    false
);
owner_test!(
    invalid_node_path_releases_original_lease,
    "invalid-path",
    false
);
owner_test!(
    parent_collision_preserves_foreign_bytes_and_releases_lease,
    "collision",
    false
);
// Break caught: dropping the original Arc after a real record effect unlocks it.
owner_test!(
    after_parent_create_retains_original_lease,
    "after-parent",
    false
);
owner_test!(
    partial_parent_write_retains_original_lease,
    "partial-write",
    false
);
owner_test!(parent_sync_error_retains_original_lease, "sync", false);
owner_test!(
    second_revalidation_error_retains_original_lease,
    "identity",
    false
);
owner_test!(spawn_error_retains_original_lease, "spawn", false);
owner_test!(
    real_nonexecutable_helper_retains_original_lease,
    "real-spawn",
    false
);
// Break caught: a raw Child / incomplete setup returns without actual Arc retention.
owner_test!(
    post_spawn_failure_retains_original_lease,
    "post-spawn",
    true
);
owner_test!(missing_stdout_retains_original_lease, "stdout", true);
owner_test!(missing_stderr_retains_original_lease, "stderr", true);
owner_test!(
    output_thread_error_retains_original_lease,
    "output-thread",
    true
);
owner_test!(
    second_thread_error_retains_original_lease,
    "diagnostic-thread",
    true
);
owner_test!(
    before_ready_failure_retains_original_lease,
    "before-ready",
    true
);
owner_test!(
    parent_create_unwind_retains_original_lease,
    "unwind-parent",
    false
);
owner_test!(
    post_spawn_unwind_retains_original_lease,
    "unwind-spawn",
    true
);
owner_test!(missing_stdin_keeps_optional_input_policy, "stdin", true);
owner_test!(
    unjoined_identity_writer_retains_exact_owner,
    "writer-unjoined",
    true
);
owner_test!(
    packaged_same_arc_through_real_owner_normal_cleanup,
    "package-normal",
    true
);
owner_test!(
    packaged_same_arc_survives_unjoined_writer,
    "package-unjoined",
    true
);
owner_test!(
    packaged_rewrapped_unmarked_variants_refused_before_spawn,
    "package-rewrap",
    false
);
owner_test!(
    packaged_different_package_refused_before_spawn,
    "package-wrong",
    false
);
owner_test!(
    pending_unwind_before_effects_retains_leases,
    "broker-owner-fault-begin",
    false
);
owner_test!(
    pending_unwind_after_pipe_retains_leases,
    "broker-owner-fault-pipe",
    false
);
owner_test!(
    pending_duplicate_pipe_insertion_retains_both,
    "broker-owner-fault-duplicate",
    false
);
owner_test!(
    pending_unwind_after_job_retains_leases,
    "broker-owner-fault-job",
    false
);
owner_test!(
    pending_unwind_after_broker_retains_leases,
    "broker-owner-fault-broker",
    true
);
owner_test!(
    pending_unwind_after_helper_retains_leases,
    "broker-owner-fault-helper",
    true
);
owner_test!(
    partial_broker_owner_retains_every_lease,
    "broker-transfer-partial",
    true
);
owner_test!(
    packaged_broker_transfer_reaches_owner_seam,
    "broker-transfer",
    true
);
owner_test!(
    packaged_helper_broker_optin_protocol_hello,
    "packaged-broker-optin",
    true
);
owner_test!(packaged_broker_fixed_spawn_offer, "packaged-broker-spawn", true);
owner_test!(packaged_broker_entry_remains_unobserved_before_accept, "broker-entry-normal", true);
owner_test!(packaged_broker_entry_early_resume_is_detected, "broker-entry-early", true);
owner_test!(packaged_broker_actual_accept_and_resumed, "broker-entry-resume", true);
owner_test!(packaged_broker_actual_root_identity_and_eof, "broker-entry-root", true);
owner_test!(broker_close_fault_writer, "broker-close-fault-writer", true);
owner_test!(broker_close_fault_completed_read, "broker-close-fault-race", true);
owner_test!(broker_close_fault_unjoined_worker, "broker-close-fault-worker", true);
owner_test!(broker_input_stall_refusal, "broker-input-stall-refusal", true);
owner_test!(broker_input_stall_stop, "broker-input-stall-stop", true);
owner_test!(broker_input_stall_eof, "broker-input-stall-eof", true);
owner_test!(packaged_broker_consumes_original_owner_and_channel, "broker-entry-adopt", true);
owner_test!(packaged_broker_fences_queued_history_commit, "broker-entry-history-early", true);
owner_test!(packaged_broker_bootstrap_lines_keep_same_owner, "broker-bootstrap-lines", true);
owner_test!(packaged_broker_transfers_queued_pipe_state, "broker-pipe-transfer", true);
owner_test!(packaged_broker_producer_returns_original_owner, "broker-producer", true);
owner_test!(packaged_broker_public_h3_exchange_retains_original_owner, "broker-producer-h3", true);
owner_test!(promoted_broker_close_failure_retains_original_owner, "broker-adopt-fault-worker", true);
owner_test!(packaged_broker_measurement_argv_is_fixed, "broker-entry-measurement-argv", true);
owner_test!(
    original_node_worker_file_association_survives_pending,
    "package-original-file-association",
    false
);
owner_test!(actual_named_pipe_peer_binding, "broker-pipe-peer", true);
owner_test!(
    broker_parent_death_kills_suspended_job_member,
    "broker-job-death-suspended",
    true
);
owner_test!(
    broker_parent_death_kills_stalled_job_member,
    "broker-job-death-running",
    true
);
owner_test!(
    dos_suspended_exact_native_identity_and_normal_exit,
    "dos-suspended-normal",
    true
);
owner_test!(
    dos_suspended_wrong_image_is_never_resumed,
    "dos-suspended-wrong",
    true
);
owner_test!(
    dos_suspended_unexpected_earlier_resume_is_unknown,
    "dos-suspended-early",
    true
);
owner_test!(
    actual_held_helper_guid_path_starts_exact_job_member,
    "guid-helper",
    true
);
#[test]
fn successful_transfer_releases_original_lease_and_descendants() {
    run_owner("success", true, true);
}
#[test]
fn successful_unfenced_stop_still_releases_original_lease() {
    run_owner("stop", true, true);
}
#[test]
fn helper_source_slot_survives_its_dispose_decision() {
    run_owner("slot-lifetime", true, false);
}
#[test]
fn exact_root_handle_identity_survives_until_normal_cleanup() {
    run_owner("root-identity-transfer", true, true);
}
#[test]
fn job_accounting_without_any_launch() {
    run_owner("accounting-only", false, false);
}

fn request(host: &mut OwnedHost, method: &str) {
    let payload = serde_json::to_vec(&json!({"protocol":1,"generation":host.generation(),"kind":"request","requestId":method,"method":method,"params":{}})).unwrap();
    let mut frame = (payload.len() as u32).to_le_bytes().to_vec();
    frame.extend(payload);
    host.write_frame(&frame).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "inert response deadline");
        if let Some(chunk) = host.read_stdout(Duration::from_millis(20)).unwrap() {
            bytes.extend(chunk);
            if bytes.len() >= 4 {
                let n = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
                assert!(n <= 4096);
                if bytes.len() >= n + 4 {
                    let response: Value = serde_json::from_slice(&bytes[4..n + 4]).unwrap();
                    assert_eq!(response["requestId"], method);
                    assert_eq!(response["result"]["ok"], true);
                    return;
                }
            }
        }
    }
}

#[test]
fn launch_guard_owner() {
    let Some(root) = std::env::var_os(OWNER_ROOT) else {
        return;
    };
    let gate = required_path(OWNER_GATE);
    let gate_deadline = Instant::now() + Duration::from_secs(5);
    while !gate.exists() {
        assert!(Instant::now() < gate_deadline, "no supervisor Job grant");
        thread::sleep(Duration::from_millis(10));
    }
    let f = Fixture(PathBuf::from(root));
    let mode = std::env::var(OWNER_CASE).unwrap();
    assert_eq!(
        helper_spawn_calls(),
        0,
        "fresh dedicated owner spawn observation"
    );
    if mode == "accounting-only" {
        // Deliberately return BEFORE profile creation and BEFORE any call into
        // OwnedHost::launch or Fixture::launch. This is a no-launch reproducer,
        // not a substituted launch path or fabricated process receipt.
        fs::write(f.0.join("accounting-before-return"), b"no launch called").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !f.0.join("accounting-may-return").exists() {
            assert!(
                Instant::now() < deadline,
                "diagnostic owner release deadline"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(helper_spawn_calls(), 0);
        eprintln!("launch-guard NO-LAUNCH owner-return actual_helper_spawn_calls=0");
        return;
    }
    if mode == "broker-transfer"
        || mode == "broker-transfer-partial"
        || mode.starts_with("broker-owner-fault-")
    {
        use std::os::windows::{
            ffi::OsStrExt,
            io::{FromRawHandle, OwnedHandle},
        };
        #[repr(C)]
        struct StartupInfo {
            cb: u32,
            reserved: *mut u16,
            desktop: *mut u16,
            title: *mut u16,
            x: u32,
            y: u32,
            x_size: u32,
            y_size: u32,
            x_chars: u32,
            y_chars: u32,
            fill: u32,
            flags: u32,
            show: u16,
            reserved_count: u16,
            reserved_bytes: *mut u8,
            stdin: *mut c_void,
            stdout: *mut c_void,
            stderr: *mut c_void,
        }
        #[repr(C)]
        struct StartupInfoEx {
            startup: StartupInfo,
            attributes: *mut c_void,
        }
        #[repr(C)]
        struct ProcessInfo {
            process: *mut c_void,
            thread: *mut c_void,
            pid: u32,
            tid: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn InitializeProcThreadAttributeList(
                list: *mut c_void,
                count: u32,
                flags: u32,
                size: *mut usize,
            ) -> i32;
            fn UpdateProcThreadAttribute(
                list: *mut c_void,
                flags: u32,
                attribute: usize,
                value: *mut c_void,
                size: usize,
                previous: *mut c_void,
                returned: *mut usize,
            ) -> i32;
            fn DeleteProcThreadAttributeList(list: *mut c_void);
            fn CreateProcessW(
                app: *const u16,
                cmd: *mut u16,
                pa: *mut c_void,
                ta: *mut c_void,
                inherit: i32,
                flags: u32,
                env: *mut c_void,
                cwd: *const u16,
                startup: *mut StartupInfo,
                info: *mut ProcessInfo,
            ) -> i32;
            fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
            fn ResumeThread(thread: *mut c_void) -> u32;
            fn CreateNamedPipeW(
                name: *const u16,
                open: u32,
                mode: u32,
                max: u32,
                out_size: u32,
                in_size: u32,
                timeout: u32,
                attrs: *mut c_void,
            ) -> *mut c_void;
            fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
            fn GetNamedPipeClientProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
            fn GetHandleInformation(handle: *mut c_void, flags: *mut u32) -> i32;
            fn ReadFile(
                file: *mut c_void,
                buffer: *mut c_void,
                count: u32,
                read: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
            fn WriteFile(
                file: *mut c_void,
                buffer: *const c_void,
                count: u32,
                written: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
        }
        struct Attr(*mut c_void);
        impl Drop for Attr {
            fn drop(&mut self) {
                unsafe {
                    DeleteProcThreadAttributeList(self.0);
                }
            }
        }
        fn created(h: *mut c_void) -> u64 {
            let (mut a, mut b, mut c, mut d) = (0, 0, 0, 0);
            assert_ne!(
                unsafe { GetProcessTimes(h, &mut a, &mut b, &mut c, &mut d) },
                0
            );
            a
        }
        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        }
        fn send(pipe: *mut c_void, body: &str, deadline: Instant) {
            let b = body.as_bytes();
            assert!(b.len() <= 4096);
            let mut frame = (b.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(b);
            let mut offset = 0;
            while offset < frame.len() {
                let mut n = 0;
                let ok = unsafe {
                    WriteFile(
                        pipe,
                        frame[offset..].as_ptr().cast(),
                        (frame.len() - offset) as u32,
                        &mut n,
                        std::ptr::null_mut(),
                    )
                };
                assert!(
                    ok != 0 || std::io::Error::last_os_error().raw_os_error() == Some(232),
                    "pipe write"
                );
                offset += n as usize;
                assert!(Instant::now() < deadline, "pipe write deadline");
                if n == 0 {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        fn receive(pipe: *mut c_void, deadline: Instant) -> Vec<u8> {
            let mut all = Vec::new();
            let mut total = None;
            loop {
                let mut b = 0u8;
                let mut n = 0;
                let ok = unsafe {
                    ReadFile(
                        pipe,
                        (&mut b as *mut u8).cast(),
                        1,
                        &mut n,
                        std::ptr::null_mut(),
                    )
                };
                assert!(
                    ok != 0 || std::io::Error::last_os_error().raw_os_error() == Some(232),
                    "pipe read"
                );
                if n == 1 {
                    all.push(b);
                    if all.len() == 4 {
                        let len = u32::from_le_bytes(all[..4].try_into().unwrap()) as usize;
                        assert!((1..=4096).contains(&len));
                        total = Some(len + 4);
                    }
                    if total == Some(all.len()) {
                        return all[4..].to_vec();
                    }
                }
                assert!(Instant::now() < deadline, "pipe read deadline");
                if n == 0 {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        let profile = f.profile();
        let profile_weak = Arc::downgrade(&profile);
        let profile_ptr = Arc::as_ptr(&profile);
        let node_for_package = required_path("MUSEBENCH_LG_NODE");
        let (validation, package_root) = crate::artifact::tests::owner_launch_fixture(
            "packaged",
            &node_for_package,
            INERT_HOST.as_bytes(),
        );
        let authority = crate::artifact::test_mint_packaged_authority(validation)
            .expect("marked package branch");
        let package_ptr = Arc::as_ptr(authority.package());
        let package_weak = Arc::downgrade(authority.package());
        let helper_file = authority
            .held_helper_handle()
            .expect("original held helper file");
        let helper_file_id = checked_held_file_identity(helper_file);
        let mut pending = super::pending_broker::PendingBroker::begin(profile.clone(), authority);
        let mut audit_handles: Vec<*mut c_void> = Vec::new();
        macro_rules! unwind_at {
            ($stage:literal) => {
                if mode == concat!("broker-owner-fault-", $stage) {
                    drop(profile);
                    let caught = catch_unwind(AssertUnwindSafe(move || {
                        let _owned = pending;
                        panic!("fixed registration unwind");
                    }));
                    assert!(caught.is_err(), "unwind injection must occur");
                    assert!(
                        profile_weak.upgrade().is_some() && package_weak.upgrade().is_some(),
                        "unwind retains both original leases"
                    );
                    assert!(
                        PilotProfile::open(&f.0, &f.data()).is_err(),
                        "OS profile lock remains held"
                    );
                    assert_eq!(
                        checked_held_file_identity(helper_file),
                        helper_file_id,
                        "original package File remains open"
                    );
                    for &handle in &audit_handles {
                        let mut flags = 0u32;
                        assert_ne!(
                            unsafe { GetHandleInformation(handle, &mut flags) },
                            0,
                            "registered actual handle remains valid"
                        );
                    }
                    eprintln!("pending registration unwind retained actual handles and OS leases");
                    return;
                }
            };
        }
        unwind_at!("begin");
        let broker = required_path("MUSEBENCH_LG_BROKER_FIXTURE");
        let expected =
            std::env::var("MUSEBENCH_LG_BROKER_FIXTURE_SHA256").expect("test broker digest");
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&broker).unwrap())),
            expected
        );
        let node = required_path("MUSEBENCH_LG_NODE");
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&node).unwrap())),
            "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b"
        );
        let marker = f.0.join("broker-transfer-ran");
        let mut random = [0u8; 48];
        getrandom::fill(&mut random).unwrap();
        let name = format!("musebench-transfer-{}", hex(&random[..16]));
        let challenge = hex(&random[16..]);
        let path: Vec<u16> = std::ffi::OsStr::new(&format!(r"\\.\pipe\{}", name))
            .encode_wide()
            .chain([0])
            .collect();
        let pipe_raw = unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                0x00080003,
                0x00000009,
                1,
                4096,
                4096,
                0,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(pipe_raw as isize, -1);
        pending
            .retain_pipe(unsafe { OwnedHandle::from_raw_handle(pipe_raw) })
            .unwrap();
        audit_handles.push(pipe_raw);
        unwind_at!("pipe");
        if mode == "broker-owner-fault-duplicate" {
            let mut extra = std::ptr::null_mut();
            assert_ne!(
                unsafe {
                    DuplicateHandle(
                        GetCurrentProcess(),
                        pipe_raw,
                        GetCurrentProcess(),
                        &mut extra,
                        0,
                        0,
                        2,
                    )
                },
                0,
                "duplicate actual pipe handle"
            );
            assert!(
                matches!(
                    pending.retain_pipe(unsafe { OwnedHandle::from_raw_handle(extra) }),
                    Err(ProcessError::CleanupUnknown)
                ),
                "duplicate insertion fails closed"
            );
            audit_handles.push(extra);
            unwind_at!("duplicate");
        }
        let job_raw = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        assert!(!job_raw.is_null());
        pending
            .retain_job(unsafe { OwnedHandle::from_raw_handle(job_raw) })
            .unwrap();
        audit_handles.push(job_raw);
        unwind_at!("job");
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = 0x2000;
        assert_ne!(
            unsafe {
                SetInformationJobObject(
                    job_raw,
                    9,
                    (&limits as *const ExtendedLimits).cast(),
                    std::mem::size_of::<ExtendedLimits>() as u32,
                )
            },
            0
        );
        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
        assert!(size > 0);
        let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let ptr = storage.as_mut_ptr().cast::<c_void>();
        assert_ne!(
            unsafe { InitializeProcThreadAttributeList(ptr, 1, 0, &mut size) },
            0
        );
        let _attrs = Attr(ptr);
        let mut j = job_raw;
        assert_ne!(
            unsafe {
                UpdateProcThreadAttribute(
                    ptr,
                    0,
                    0x0002000d,
                    (&mut j as *mut *mut c_void).cast(),
                    std::mem::size_of::<*mut c_void>(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let app = normal_path(&broker);
        let cwd = normal_path(&f.0);
        let app_w: Vec<u16> = std::ffi::OsStr::new(&app)
            .encode_wide()
            .chain([0])
            .collect();
        let cwd_w: Vec<u16> = std::ffi::OsStr::new(&cwd)
            .encode_wide()
            .chain([0])
            .collect();
        let parent_time = created(unsafe { GetCurrentProcess() });
        let mut cmd: Vec<u16> = format!(
            "\"{}\" {} {} {} \"{}\" \"{}\"",
            app,
            name,
            std::process::id(),
            parent_time,
            normal_path(&node),
            normal_path(&marker)
        )
        .encode_utf16()
        .chain([0])
        .collect();
        let mut si: StartupInfoEx = unsafe { std::mem::zeroed() };
        si.startup.cb = std::mem::size_of::<StartupInfoEx>() as u32;
        si.attributes = ptr;
        let mut pi: ProcessInfo = unsafe { std::mem::zeroed() };
        assert_ne!(
            unsafe {
                CreateProcessW(
                    app_w.as_ptr(),
                    cmd.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                    0x08080004,
                    std::ptr::null_mut(),
                    cwd_w.as_ptr(),
                    &mut si.startup,
                    &mut pi,
                )
            },
            0,
            "fixture broker launch: {}",
            std::io::Error::last_os_error()
        );
        let broker_raw = pi.process;
        let thread_raw = pi.thread;
        pending
            .retain_broker(
                unsafe { OwnedHandle::from_raw_handle(broker_raw) },
                unsafe { OwnedHandle::from_raw_handle(thread_raw) },
            )
            .unwrap();
        audit_handles.push(broker_raw);
        audit_handles.push(thread_raw);
        unwind_at!("broker");
        let broker_created = created(broker_raw);
        let mut member = 0;
        assert_ne!(
            unsafe { IsProcessInJob(broker_raw, job_raw, &mut member) },
            0
        );
        assert_ne!(member, 0);
        if mode == "broker-transfer-partial" {
            assert!(
                matches!(
                    pending.check_membership(),
                    Err(ProcessError::CleanupUnknown)
                ),
                "missing helper remains unknown"
            );
            drop(profile);
            drop(pending);
            assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some());
            assert!(
                PilotProfile::open(&f.0, &f.data()).is_err(),
                "partial owner retains OS lock"
            );
            assert_eq!(
                unsafe { WaitForSingleObject(broker_raw, 0) },
                258,
                "suspended broker retained"
            );
            assert_eq!(checked_held_file_identity(helper_file), helper_file_id);
            eprintln!(
                "partial pending owner retained original package/profile and suspended broker"
            );
            return;
        }
        assert_eq!(unsafe { ResumeThread(thread_raw) }, 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ok = unsafe { ConnectNamedPipe(pipe_raw, std::ptr::null_mut()) };
            if ok != 0 {
                break;
            }
            let e = std::io::Error::last_os_error().raw_os_error();
            if e == Some(535) {
                break;
            }
            assert_eq!(e, Some(536));
            assert_eq!(unsafe { WaitForSingleObject(broker_raw, 0) }, 258);
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        let mut peer = 0;
        assert_ne!(
            unsafe { GetNamedPipeClientProcessId(pipe_raw, &mut peer) },
            0
        );
        assert_eq!(peer, pi.pid);
        assert_eq!(unsafe { GetProcessId(broker_raw) }, peer);
        assert_eq!(unsafe { WaitForSingleObject(broker_raw, 0) }, 258);
        send(
            pipe_raw,
            &format!("{{\"kind\":\"begin\",\"challenge\":\"{challenge}\"}}"),
            deadline,
        );
        let hello = receive(pipe_raw, deadline);
        assert!(hello==format!("{{\"kind\":\"hello\",\"challenge\":\"{challenge}\",\"brokerPid\":{},\"brokerCreated\":{broker_created}}}",pi.pid).as_bytes(),"noncanonical hello");
        send(
            pipe_raw,
            &format!("{{\"kind\":\"spawn\",\"challenge\":\"{challenge}\"}}"),
            deadline,
        );
        let bytes = receive(pipe_raw, deadline);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let pid = value["pid"].as_u64().unwrap() as u32;
        let time = value["created"].as_u64().unwrap();
        let slot = value["slot"].as_str().unwrap();
        assert!(bytes==format!("{{\"kind\":\"offer\",\"challenge\":\"{challenge}\",\"pid\":{pid},\"created\":{time},\"slot\":\"{slot}\"}}").as_bytes(),"noncanonical offer");
        assert!(
            slot.len() == 16
                && slot
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "noncanonical source slot"
        );
        let source_value = usize::from_str_radix(slot, 16).unwrap();
        assert!(
            source_value != 0 && source_value <= isize::MAX as usize,
            "invalid source slot"
        );
        let source = source_value as *mut c_void;
        let mut duplicate = std::ptr::null_mut();
        assert_ne!(
            unsafe {
                DuplicateHandle(
                    broker_raw,
                    source,
                    GetCurrentProcess(),
                    &mut duplicate,
                    0x00101000,
                    0,
                    0,
                )
            },
            0,
            "duplicate from actual broker"
        );
        let helper_raw = duplicate;
        pending
            .retain_helper(unsafe { OwnedHandle::from_raw_handle(helper_raw) })
            .unwrap();
        audit_handles.push(helper_raw);
        assert_eq!(unsafe { GetProcessId(helper_raw) }, pid);
        assert_eq!(created(helper_raw), time);
        assert_eq!(unsafe { WaitForSingleObject(helper_raw, 0) }, 258);
        member = 0;
        assert_ne!(
            unsafe { IsProcessInJob(helper_raw, job_raw, &mut member) },
            0
        );
        assert_ne!(member, 0, "actual helper inherited intended Job");
        assert!(!marker.exists(), "helper ran before acceptance");
        fs::write(
            f.0.join("broker-transfer-proof.tmp"),
            format!("{} {} {} {}", pi.pid, broker_created, pid, time),
        )
        .unwrap();
        fs::rename(
            f.0.join("broker-transfer-proof.tmp"),
            f.0.join("broker-transfer-proof.txt"),
        )
        .unwrap();
        let gate = Instant::now() + Duration::from_secs(8);
        while !f.0.join("broker-transfer-verified").exists() {
            assert!(Instant::now() < gate);
            thread::sleep(Duration::from_millis(5));
        }
        unwind_at!("helper");
        eprintln!("fixture broker with matching pipe peer PID, original-handle duplicate, inherited Job and suspended helper independently observed");
        pending
            .check_membership()
            .expect("production-compiled pending owner membership");
        assert_eq!(
            Arc::as_ptr(pending.profile()),
            profile_ptr,
            "exact profile Arc retained"
        );
        assert_eq!(
            Arc::as_ptr(pending.package_authority().package()),
            package_ptr,
            "exact package Arc retained"
        );
        assert!(
            pending.package_authority().held_helper_handle() == Some(helper_file),
            "original helper handle retained"
        );
        assert_eq!(checked_held_file_identity(helper_file), helper_file_id);
        assert!(fs::OpenOptions::new()
            .write(true)
            .open(package_root.join("native/bin/MuseBenchJob.exe"))
            .is_err());
        drop(profile);
        assert!(profile_weak.upgrade().is_some());
        assert!(package_weak.upgrade().is_some());
        assert!(
            PilotProfile::open(&f.0, &f.data()).is_err(),
            "pending owner retains actual OS profile lock"
        );
        drop(pending);
        assert!(
            profile_weak.upgrade().is_some() && package_weak.upgrade().is_some(),
            "unknown drop retains whole owner"
        );
        assert_eq!(unsafe { WaitForSingleObject(broker_raw, 0) }, 258);
        assert_eq!(unsafe { WaitForSingleObject(helper_raw, 0) }, 258);
        let mut still_member = 0;
        assert_ne!(
            unsafe { IsProcessInJob(helper_raw, job_raw, &mut still_member) },
            0
        );
        assert_ne!(still_member, 0);
        assert_eq!(checked_held_file_identity(helper_file), helper_file_id);
        return;
    }

    if mode.starts_with("broker-producer") || mode == "packaged-broker-optin" || mode == "packaged-broker-spawn" || mode == "broker-entry-normal" || mode == "broker-entry-early" || mode == "broker-entry-resume" || (mode == "broker-entry-root" || (mode.starts_with("broker-close-fault-") || mode.starts_with("broker-input-stall-"))) || (((((mode == "broker-entry-adopt" || mode == "broker-entry-history-early") || mode == "broker-bootstrap-lines") || mode == "broker-pipe-transfer") || mode == "broker-adopt-fault-worker") || mode == "broker-entry-measurement-argv") {
        fn no_managed_entry(root: &std::path::Path) -> Result<(), &'static str> {
            let pending = root.join("broker-entry-pending").try_exists().map_err(|_| "marker unknown")?;
            let observed = root.join("broker-entry-observed").try_exists().map_err(|_| "marker unknown")?;
            if pending || observed { Err("helper entered") } else { Ok(()) }
        }
        fn request_inert(host: &mut OwnedHost, method: &str, generation: &str, padding: usize) -> Value {
            let exact_max = padding == usize::MAX;
            let padding = if exact_max {
                let empty = serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":method,"requestId":1,"padding":""})).unwrap();
                (1024 * 1024usize).checked_sub(empty.len()).unwrap()
            } else { padding };
            let body = serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":method,"requestId":1,"padding":"x".repeat(padding)})).unwrap();
            if exact_max { assert_eq!(body.len(), 1024 * 1024); }
            let mut frame = (body.len() as u32).to_le_bytes().to_vec(); frame.extend_from_slice(&body);
            host.write_frame(&frame).expect("write through original owned channel");
            receive_inert(host)
        }
        fn receive_inert(host: &mut OwnedHost) -> Value {
            let deadline = Instant::now() + Duration::from_secs(6); let mut received = Vec::new();
            loop {
                if let Some(chunk) = host.read_stdout(Duration::from_millis(100)).expect("read original owned channel") { received.extend_from_slice(&chunk); }
                assert!(received.len() <= 4100, "bounded inert response");
                if received.len() >= 4 {
                    let n = u32::from_le_bytes(received[..4].try_into().unwrap()) as usize;
                    assert!(n <= 4096);
                    if received.len() == n + 4 { return serde_json::from_slice(&received[4..]).unwrap(); }
                    assert!(received.len() < n + 4, "unexpected second response");
                }
                assert!(Instant::now() < deadline, "inert response deadline");
            }
        }
        use std::os::windows::{
            ffi::{OsStrExt, OsStringExt},
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        };
        #[repr(C)]
        struct StartupInfo {
            cb: u32,
            reserved: *mut u16,
            desktop: *mut u16,
            title: *mut u16,
            x: u32,
            y: u32,
            x_size: u32,
            y_size: u32,
            x_chars: u32,
            y_chars: u32,
            fill: u32,
            flags: u32,
            show: u16,
            reserved_count: u16,
            reserved_bytes: *mut u8,
            stdin: *mut c_void,
            stdout: *mut c_void,
            stderr: *mut c_void,
        }
        #[repr(C)]
        struct StartupInfoEx {
            startup: StartupInfo,
            attributes: *mut c_void,
        }
        #[repr(C)]
        struct ProcessInfo {
            process: *mut c_void,
            thread: *mut c_void,
            pid: u32,
            tid: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn InitializeProcThreadAttributeList(
                list: *mut c_void,
                count: u32,
                flags: u32,
                size: *mut usize,
            ) -> i32;
            fn UpdateProcThreadAttribute(
                list: *mut c_void,
                flags: u32,
                attribute: usize,
                value: *mut c_void,
                size: usize,
                previous: *mut c_void,
                returned: *mut usize,
            ) -> i32;
            fn DeleteProcThreadAttributeList(list: *mut c_void);
            fn CreateProcessW(
                app: *const u16,
                cmd: *mut u16,
                pa: *mut c_void,
                ta: *mut c_void,
                inherit: i32,
                flags: u32,
                env: *mut c_void,
                cwd: *const u16,
                startup: *mut StartupInfo,
                info: *mut ProcessInfo,
            ) -> i32;
            fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
            fn GetProcessIdOfThread(thread: *mut c_void) -> u32;
            fn ResumeThread(thread: *mut c_void) -> u32;
            fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
            fn GetFinalPathNameByHandleW(
                file: *mut c_void,
                output: *mut u16,
                length: u32,
                flags: u32,
            ) -> u32;
            fn CompareStringOrdinal(
                a: *const u16,
                alen: i32,
                b: *const u16,
                blen: i32,
                ignore: i32,
            ) -> i32;
            fn CreateNamedPipeW(
                name: *const u16,
                open: u32,
                mode: u32,
                max: u32,
                out_size: u32,
                in_size: u32,
                timeout: u32,
                attrs: *mut c_void,
            ) -> *mut c_void;
            fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
            fn GetNamedPipeClientProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
            fn ReadFile(
                file: *mut c_void,
                buffer: *mut c_void,
                count: u32,
                read: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
            fn WriteFile(
                file: *mut c_void,
                buffer: *const c_void,
                count: u32,
                written: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
        }
        struct Attr(*mut c_void);
        impl Drop for Attr {
            fn drop(&mut self) {
                unsafe {
                    DeleteProcThreadAttributeList(self.0);
                }
            }
        }
        fn created(h: *mut c_void) -> u64 {
            let (mut a, mut b, mut c, mut d) = (0, 0, 0, 0);
            assert_ne!(
                unsafe { GetProcessTimes(h, &mut a, &mut b, &mut c, &mut d) },
                0
            );
            a
        }
        fn hex(b: &[u8]) -> String {
            b.iter().map(|x| format!("{x:02x}")).collect()
        }
        fn send(pipe: *mut c_void, body: &str, deadline: Instant) {
            let b = body.as_bytes();
            assert!(b.len() <= 4096);
            let mut frame = zeroize::Zeroizing::new((b.len() as u32).to_le_bytes().to_vec());
            frame.extend_from_slice(b);
            let mut offset = 0;
            while offset < frame.len() {
                let mut n = 0;
                let ok = unsafe {
                    WriteFile(
                        pipe,
                        frame[offset..].as_ptr().cast(),
                        (frame.len() - offset) as u32,
                        &mut n,
                        std::ptr::null_mut(),
                    )
                };
                assert!(ok != 0 || std::io::Error::last_os_error().raw_os_error() == Some(232));
                offset += n as usize;
                assert!(Instant::now() < deadline, "pipe write deadline");
                if n == 0 {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        fn receive(pipe: *mut c_void, process: *mut c_void, deadline: Instant) -> Vec<u8> {
            let mut all = zeroize::Zeroizing::new(Vec::new());
            let mut total = None;
            loop {
                let mut b = 0u8;
                let mut n = 0;
                let ok = unsafe {
                    ReadFile(
                        pipe,
                        (&mut b as *mut u8).cast(),
                        1,
                        &mut n,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    let error = std::io::Error::last_os_error().raw_os_error();
                    if error == Some(109) || unsafe { WaitForSingleObject(process, 0) } == 0 {
                        panic!("actual broker exited before expected protocol frame");
                    }
                    assert_eq!(error, Some(232), "pipe read error");
                }
                if n == 1 {
                    all.push(b);
                    if all.len() == 4 {
                        let len = u32::from_le_bytes(all[..4].try_into().unwrap()) as usize;
                        assert!((1..=4096).contains(&len));
                        total = Some(len + 4);
                    }
                    if total == Some(all.len()) {
                        return all[4..].to_vec();
                    }
                }
                assert!(Instant::now() < deadline, "pipe read deadline");
                if n == 0 {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        fn helper_input(pipe: *mut c_void, bytes: &[u8], deadline: Instant) {
            assert!(!bytes.is_empty() && bytes.len() <= 2048);
            let data = zeroize::Zeroizing::new(STANDARD.encode(bytes));
            let body = zeroize::Zeroizing::new(format!("{{\"kind\":\"helperInput\",\"data\":\"{}\"}}", &*data));
            send(pipe, &body, deadline);
        }
        fn helper_input_fragmented(pipe: *mut c_void, bytes: &[u8], deadline: Instant) {
            assert!(!bytes.is_empty() && bytes.len() <= 2048);
            let data = zeroize::Zeroizing::new(STANDARD.encode(bytes));
            let body = zeroize::Zeroizing::new(format!("{{\"kind\":\"helperInput\",\"data\":\"{}\"}}", &*data));
            let mut frame = zeroize::Zeroizing::new((body.len() as u32).to_le_bytes().to_vec());
            frame.extend_from_slice(body.as_bytes());
            let mut offset = 0usize;
            while offset < frame.len() {
                let take = if offset == 0 { 1 } else if offset < 4 { 3.min(4-offset) } else { 17.min(frame.len()-offset) };
                let end = offset + take;
                while offset < end {
                    let mut n = 0u32;
                    let ok = unsafe { WriteFile(pipe, frame[offset..end].as_ptr().cast(), (end-offset) as u32, &mut n, std::ptr::null_mut()) };
                    assert!(ok != 0 || std::io::Error::last_os_error().raw_os_error() == Some(232));
                    assert!((n as usize) <= end-offset); offset += n as usize;
                    assert!(Instant::now() < deadline, "fragment write deadline");
                    if n == 0 { thread::sleep(Duration::from_millis(2)); }
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
        fn helper_line(pipe: *mut c_void, process: *mut c_void, deadline: Instant,
            buffered: &mut zeroize::Zeroizing<Vec<u8>>, eof: &mut [bool; 2]) -> Option<zeroize::Zeroizing<Vec<u8>>> {
            loop {
                if let Some(index) = buffered.iter().position(|b| *b == b'\n') {
                    let rest = buffered.split_off(index + 1);
                    return Some(zeroize::Zeroizing::new(std::mem::replace(&mut **buffered, rest)));
                }
                if eof[0] && eof[1] { assert!(buffered.is_empty(), "truncated helper output"); return None; }
                let frame = zeroize::Zeroizing::new(receive(pipe, process, deadline));
                if &frame[..] == b"{\"kind\":\"helperEof\",\"stream\":\"stdout\"}" {
                    assert!(!eof[0] && buffered.is_empty(), "duplicate or truncated stdout EOF"); eof[0] = true;
                } else if &frame[..] == b"{\"kind\":\"helperEof\",\"stream\":\"stderr\"}" {
                    assert!(!eof[1], "duplicate stderr EOF"); eof[1] = true;
                } else {
                    assert!(!eof[0], "data after stdout EOF");
                    let text = std::str::from_utf8(&frame).expect("invalid output frame UTF-8");
                    let encoded = text.strip_prefix("{\"kind\":\"helperOutput\",\"data\":\"")
                        .and_then(|s| s.strip_suffix("\"}")).expect("noncanonical helper output frame");
                    let bytes = zeroize::Zeroizing::new(STANDARD.decode(encoded).expect("invalid base64"));
                    let canonical = zeroize::Zeroizing::new(STANDARD.encode(&*bytes));
                    assert!(!bytes.is_empty() && bytes.len() <= 2048 && &*canonical == encoded, "noncanonical output data");
                    assert!(buffered.len() + bytes.len() <= 8192, "bounded helper output");
                    buffered.extend_from_slice(&bytes);
                }
            }
        }
        let profile = f.profile();
        let profile_weak = Arc::downgrade(&profile);
        let node = required_path("MUSEBENCH_LG_NODE");
        let entry_probe = mode.starts_with("broker-producer") || mode == "broker-entry-normal" || mode == "broker-entry-early" || mode == "broker-entry-resume" || (mode == "broker-entry-root" || (mode.starts_with("broker-close-fault-") || mode.starts_with("broker-input-stall-"))) || (((((mode == "broker-entry-adopt" || mode == "broker-entry-history-early") || mode == "broker-bootstrap-lines") || mode == "broker-pipe-transfer") || mode == "broker-adopt-fault-worker") || mode == "broker-entry-measurement-argv");
        let worker = if mode == "broker-producer-h3" {
            // A controlled protocol peer, carried by the real package, broker,
            // helper, root, retained pipe and public OwnedHost entry points.
            r#"let buffered=Buffer.alloc(0), phase=0;
process.stdin.on('data', chunk => { buffered=Buffer.concat([buffered,chunk]);
 while(buffered.length>=4) { const n=buffered.readUInt32LE(0); if(!n || n>24576) process.exit(60);
  if(buffered.length<n+4) return; const body=JSON.parse(buffered.subarray(4,n+4)); buffered=buffered.subarray(n+4);
  if(phase===0 && body.kind==='measurement.bootstrap') { globalThis.boot=body; phase=1; reply('measurement.ready'); }
  else if(phase===1 && body.kind==='measurement.commit' && body.nonce===boot.nonce && body.planSha256===boot.planSha256 && body.phaseId===boot.phaseId && body.childPid===process.pid && body.sourceGeneration==='native-owned-v1' && body.sourceOwnerId==='source-12345678-1234-4234-8234-123456789abc') { phase=2; reply('measurement.active'); }
  else process.exit(61);
 }});
function reply(kind) {const body=Buffer.from(JSON.stringify({kind,version:1,nonce:boot.nonce,planSha256:boot.planSha256,phaseId:boot.phaseId,sourceGeneration:'native-owned-v1',childPid:process.pid,sourceOwnerId:'source-12345678-1234-4234-8234-123456789abc'}));const size=Buffer.alloc(4);size.writeUInt32LE(body.length);process.stdout.write(Buffer.concat([size,body]));}
"#.to_owned()
        } else if mode == "broker-entry-adopt" || mode == "broker-entry-history-early" || mode == "broker-bootstrap-lines" || mode == "broker-pipe-transfer" || mode == "broker-adopt-fault-worker" || mode == "broker-entry-measurement-argv" || mode.starts_with("broker-producer") {
            let old = "if(request.method === 'shutdown') process.exit(0);";
            assert_eq!(INERT_HOST.matches(old).count(), 1);
            let inert = INERT_HOST.replace(old, "if(request.method === 'shutdown') { grandchild.once('exit',()=>process.exit(0)); if(!grandchild.kill()) process.exit(25); }").replace("n > 4096", "n > 1024 * 1024");
            if mode == "broker-entry-measurement-argv" {
                // Synthetic worker only validates fixed argv on the actual broker child;
                // real source/bootstrap and authority require separate tests.
                format!("{}{}", r#"const args=process.argv.slice(2); const tail=['--protocol','2','--native-control','fixture','--fixture-plan','code-history-streams-v1','--fixture-workload','loaded-history','--measurement-source','native-owned-v1']; if(args.length!==16 || JSON.stringify(args.slice(6))!==JSON.stringify(tail)) process.exit(61);
"#, inert)
            } else { inert }
        } else { INERT_HOST.to_owned() };
        let (mut validation, package_root) = if entry_probe {
            // Opt in only inside this disposable profile. The same instrumented
            // helper also runs unobserved in the measurement closure test.
            fs::write(f.0.join("observe-managed-entry"), b"enabled").unwrap();
            crate::artifact::tests::owner_broker_entry_fixture(&node, worker.as_bytes())
        } else {
            crate::artifact::tests::owner_broker_hello_fixture(&node, worker.as_bytes())
        };
        if mode == "broker-producer-h3" {
            // This test uses an independently built controlled broker fixture;
            // production obtains this capability only from a validated marker.
            crate::artifact::test_mark_measurement_fixture(&mut validation);
            let helper_path = package_root.join("native/bin/MuseBenchJob.exe");
            fs::write(f.0.join("packaged-broker-image.txt"), helper_path.to_string_lossy().as_bytes()).unwrap();
            // The clock starts after package validation, immediately before launch.
            let started = Instant::now();
            let mut host = OwnedHost::launch_measurement(profile, validation, "native-owned-v1".to_owned(), started).expect("public fixed producer");
            let handles = super::pending_broker::test_promoted_handles(&host).expect("original owner");
            let (_, _, broker, helper, root) = handles;
            let (bp, hp, rp) = unsafe { (GetProcessId(broker as *mut c_void), GetProcessId(helper as *mut c_void), GetProcessId(root as *mut c_void)) };
            fs::write(f.0.join("broker-adopt-proof.tmp"), format!("{} {} {} {} {} {}", bp, created(broker as *mut c_void), hp, created(helper as *mut c_void), rp, created(root as *mut c_void))).unwrap();
            fs::rename(f.0.join("broker-adopt-proof.tmp"), f.0.join("broker-adopt-proof.txt")).unwrap();
            let gate = Instant::now() + Duration::from_secs(5);
            while !f.0.join("broker-adopt-verified").exists() { assert!(Instant::now() < gate); thread::sleep(Duration::from_millis(5)); }
            let plan = b"{\"fixture\":true}";
            let hash = format!("{:x}", Sha256::digest(plan));
            let mut raw = serde_json::to_vec(&json!({"kind":"measurement.bootstrap","version":1,
                "nonce":base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([7u8;32]),
                "planBase64":STANDARD.encode(plan),"planSha256":hash,"phaseId":"phase-h3",
                "applicationOwner":{"id":"app-fixture","generation":"app-generation","pid":std::process::id(),"createdAt":"2026-11-15T00:00:00.000Z"}})).unwrap();
            let ready = host.exchange_measurement(&mut raw).expect("actual retained owner H3");
            assert!(raw.iter().all(|b| *b == 0));
            assert_eq!((ready.child_pid, ready.source_generation.as_str(), ready.plan_sha256.as_str(), ready.phase_id.as_str()), (rp, "native-owned-v1", hash.as_str(), "phase-h3"));
            assert_eq!(ready.source_owner_id, "source-12345678-1234-4234-8234-123456789abc");
            assert_eq!(super::pending_broker::test_promoted_handles(&host), Some(handles));
            assert!(!host.replacement_fenced());
            let cleanup = host.stop().expect("owned fixture stop");
            assert_eq!(cleanup.active_processes, 0);
            drop(host);
            assert!(profile_weak.upgrade().is_none());
            return;
        }
        let authority = crate::artifact::test_mint_packaged_authority(validation)
            .expect("marked package branch");
        let package_weak = Arc::downgrade(authority.package());
        let held = authority
            .held_helper_handle()
            .expect("original held helper");
        let held_id = checked_held_file_identity(held);
        let held_node = authority.held_node_handle().expect("original held node");
        let held_worker = authority.held_worker_handle().expect("original held worker");
        let node_id = checked_held_file_identity(held_node);
        let worker_id = checked_held_file_identity(held_worker);
        if mode.starts_with("broker-producer") {
            let helper_path = package_root.join("native/bin/MuseBenchJob.exe");
            fs::write(f.0.join("packaged-broker-image.txt"), helper_path.to_string_lossy().as_bytes()).unwrap();
            let mut host = match super::broker_bootstrap::launch_measurement(profile, authority, "native-owned-v1".to_owned()) {
                Ok(host) => host,
                Err(pending) => {
                    assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some());
                    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
                    std::mem::forget(pending);
                    panic!("actual broker bootstrap producer is unavailable");
                }
            };
            let (pipe, job, broker, helper, root) = super::pending_broker::test_promoted_handles(&host).expect("producer returns original owner");
            for h in [broker, helper, root] { assert_eq!(unsafe { WaitForSingleObject(h as *mut c_void, 0) }, 258, "original process live"); }
            let bp = unsafe { GetProcessId(broker as *mut c_void) }; let hp = unsafe { GetProcessId(helper as *mut c_void) }; let rp = unsafe { GetProcessId(root as *mut c_void) };
            assert!(bp != 0 && hp != 0 && rp != 0 && pipe != 0 && job != 0);
            assert_eq!(checked_held_file_identity(held), held_id); assert_eq!(checked_held_file_identity(held_node), node_id); assert_eq!(checked_held_file_identity(held_worker), worker_id);
            fs::write(f.0.join("broker-adopt-proof.tmp"), format!("{} {} {} {} {} {}", bp, created(broker as *mut c_void), hp, created(helper as *mut c_void), rp, created(root as *mut c_void))).unwrap();
            fs::rename(f.0.join("broker-adopt-proof.tmp"), f.0.join("broker-adopt-proof.txt")).unwrap();
            let gate = Instant::now() + Duration::from_secs(5);
            while !f.0.join("broker-adopt-verified").try_exists().unwrap() { assert!(Instant::now() < gate); thread::sleep(Duration::from_millis(5)); }
            let hello = request_inert(&mut host, "hello", "native-owned-v1", 0);
            assert_eq!(hello["result"]["ok"], true);
            let shutdown = request_inert(&mut host, "shutdown", "native-owned-v1", 0);
            assert_eq!(shutdown["result"]["ok"], true);
            let cleanup = host.confirm_normal_exit(Duration::from_secs(8)).expect("producer original owner cleanup");
            assert_eq!(cleanup.root_exit, Some(0)); assert_eq!(cleanup.helper_exit, 0); assert_eq!(cleanup.active_processes, 0);
            drop(host);
            assert!(!f.record().exists() && !f.data().join(".rust-host-owner.json").exists());
            assert!(profile_weak.upgrade().is_none() && package_weak.upgrade().is_none());
            assert!(PilotProfile::open(&f.0, &f.data()).is_ok());
            return;
        }
        let fixture_root = profile.fixture_root.clone();
        let data_dir = profile.data_dir.clone();
        if let Some(fault) = mode.strip_prefix("broker-close-fault-") {
            assert!(matches!(fault, "writer" | "race" | "worker"));
            let mut flag = fs::OpenOptions::new().write(true).create_new(true).open(fixture_root.join(format!("close-fault-{fault}"))).unwrap();
            flag.write_all(b"enabled").unwrap(); flag.sync_all().unwrap();
        }
        if mode == "broker-adopt-fault-worker" {
            let mut flag = fs::OpenOptions::new().write(true).create_new(true).open(fixture_root.join("close-fault-worker")).unwrap();
            flag.write_all(b"enabled").unwrap(); flag.sync_all().unwrap();
        }
        let broker = package_root.join("native/bin/MuseBenchJob.exe");
        let mut pending = super::pending_broker::PendingBroker::begin(profile, authority);
        let generation = "native-owned-v1";
        let capability = if mode == "packaged-broker-spawn" || entry_probe {
            let mut secret = zeroize::Zeroizing::new([0u8; 32]);
            getrandom::fill(&mut *secret).unwrap();
            let capability = zeroize::Zeroizing::new(hex(&secret[..]));
            assert!(data_dir.to_str().is_some() && fixture_root.to_str().is_some() && package_root.to_str().is_some());
            pending.profile().revalidate_owned_paths().unwrap();
            let record = zeroize::Zeroizing::new(format!(
                "{{\"schemaVersion\":1,\"capability\":\"{}\",\"generation\":\"{}\",\"dataDir\":{},\"pid\":{}}}",
                &*capability, generation, serde_json::to_string(&normal_path(&data_dir)).unwrap(), std::process::id()
            ));
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(data_dir.join(".rust-profile-owner.json")).unwrap();
            file.write_all(record.as_bytes()).unwrap();
            file.sync_all().unwrap();
            pending.profile().revalidate_owned_paths().unwrap();
            if mode == "broker-entry-early" {
                let mut flag = fs::OpenOptions::new().write(true).create_new(true).open(fixture_root.join("broker-probe-early")).unwrap();
                flag.write_all(b"early-resume fault").unwrap();
                flag.sync_all().unwrap();
            }
            Some(capability)
        } else { None };
        let mut random = [0u8; 48];
        getrandom::fill(&mut random).unwrap();
        let name = format!("musebench-package-broker-{}", hex(&random[..16]));
        let challenge = hex(&random[16..]);
        let path: Vec<u16> = std::ffi::OsStr::new(&format!(r"\\.\pipe\{}", name))
            .encode_wide()
            .chain([0])
            .collect();
        let pipe = unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                0x00080003,
                0x00000009,
                1,
                4096,
                4096,
                0,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(pipe as isize, -1);
        pending
            .retain_pipe(unsafe { OwnedHandle::from_raw_handle(pipe) })
            .unwrap();
        let job = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        assert!(!job.is_null());
        pending
            .retain_job(unsafe { OwnedHandle::from_raw_handle(job) })
            .unwrap();
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = 0x2000;
        assert_ne!(
            unsafe {
                SetInformationJobObject(
                    job,
                    9,
                    (&limits as *const ExtendedLimits).cast(),
                    std::mem::size_of::<ExtendedLimits>() as u32,
                )
            },
            0
        );
        // Fixture-only valid control: same held helper, same inner Job,
        // suspended until the exact returned thread and membership are checked.
        // Explicit inheritable stdio exists only in this disposable test owner.
        use std::io::{BufRead, BufReader};
        #[repr(C)]
        struct SecurityAttrs {
            length: u32,
            descriptor: *mut c_void,
            inherit: i32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreatePipe(
                read: *mut *mut c_void,
                write: *mut *mut c_void,
                attrs: *mut c_void,
                size: u32,
            ) -> i32;
            fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
        }
        fn fixture_pipe() -> (OwnedHandle, OwnedHandle) {
            let mut read = std::ptr::null_mut();
            let mut write = std::ptr::null_mut();
            let mut attrs = SecurityAttrs {
                length: std::mem::size_of::<SecurityAttrs>() as u32,
                descriptor: std::ptr::null_mut(),
                inherit: 1,
            };
            assert_ne!(
                unsafe { CreatePipe(&mut read, &mut write, (&mut attrs as *mut SecurityAttrs).cast(), 0) },
                0
            );
            // Both real handles are immediately owned before any next operation.
            (unsafe { OwnedHandle::from_raw_handle(read) }, unsafe {
                OwnedHandle::from_raw_handle(write)
            })
        }
        let (stdin_read, stdin_write) = fixture_pipe();
        let (stdout_read, stdout_write) = fixture_pipe();
        assert_ne!(
            unsafe { SetHandleInformation(stdin_write.as_raw_handle(), 1, 0) },
            0
        );
        assert_ne!(
            unsafe { SetHandleInformation(stdout_read.as_raw_handle(), 1, 0) },
            0
        );
        let mut control_size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut control_size) };
        assert!(control_size > 0);
        let mut control_storage = vec![0usize; control_size.div_ceil(std::mem::size_of::<usize>())];
        let control_attrs = control_storage.as_mut_ptr().cast::<c_void>();
        assert_ne!(
            unsafe { InitializeProcThreadAttributeList(control_attrs, 2, 0, &mut control_size) },
            0
        );
        let _control_attrs = Attr(control_attrs);
        let mut control_job = job;
        let mut inherited = [stdin_read.as_raw_handle(), stdout_write.as_raw_handle()];
        assert_ne!(
            unsafe {
                UpdateProcThreadAttribute(
                    control_attrs,
                    0,
                    0x0002000d,
                    (&mut control_job as *mut *mut c_void).cast(),
                    std::mem::size_of::<*mut c_void>(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        assert_ne!(
            unsafe {
                UpdateProcThreadAttribute(
                    control_attrs,
                    0,
                    0x00020002,
                    inherited.as_mut_ptr().cast(),
                    std::mem::size_of_val(&inherited),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let control_app = normal_path(&broker);
        let control_cwd = normal_path(&package_root);
        let control_app_w: Vec<u16> = std::ffi::OsStr::new(&control_app)
            .encode_wide()
            .chain([0])
            .collect();
        let control_cwd_w: Vec<u16> = std::ffi::OsStr::new(&control_cwd)
            .encode_wide()
            .chain([0])
            .collect();
        let mut control_cmd:Vec<u16>=format!("\"{}\" --duplex --timeout-ms 12000 --run \"{}\" \"{}\" -- -e \"setInterval(()=>{{}},1000)\"",control_app,normal_path(&node),control_cwd).encode_utf16().chain([0]).collect();
        let mut control_start: StartupInfoEx = unsafe { std::mem::zeroed() };
        control_start.startup.cb = std::mem::size_of::<StartupInfoEx>() as u32;
        control_start.startup.flags = 0x100;
        control_start.startup.stdin = stdin_read.as_raw_handle();
        control_start.startup.stdout = stdout_write.as_raw_handle();
        control_start.startup.stderr = stdout_write.as_raw_handle();
        control_start.attributes = control_attrs;
        let mut control_info: ProcessInfo = unsafe { std::mem::zeroed() };
        assert_ne!(
            unsafe {
                CreateProcessW(
                    control_app_w.as_ptr(),
                    control_cmd.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    1,
                    0x08080004,
                    std::ptr::null_mut(),
                    control_cwd_w.as_ptr(),
                    &mut control_start.startup,
                    &mut control_info,
                )
            },
            0,
            "valid helper control launch: {}",
            std::io::Error::last_os_error()
        );
        let control_process = unsafe { OwnedHandle::from_raw_handle(control_info.process) };
        let control_thread = unsafe { OwnedHandle::from_raw_handle(control_info.thread) };
        drop(stdin_read);
        drop(stdout_write);
        assert_eq!(
            unsafe { GetProcessId(control_process.as_raw_handle()) },
            control_info.pid
        );
        assert_eq!(
            unsafe { GetProcessIdOfThread(control_thread.as_raw_handle()) },
            control_info.pid
        );
        let mut control_member = 0;
        assert_ne!(
            unsafe { IsProcessInJob(control_process.as_raw_handle(), job, &mut control_member) },
            0
        );
        assert_ne!(control_member, 0);
        let mut control_image = vec![0u16; 32768];
        let mut control_len = control_image.len() as u32;
        assert_ne!(
            unsafe {
                QueryFullProcessImageNameW(
                    control_process.as_raw_handle(),
                    0,
                    control_image.as_mut_ptr(),
                    &mut control_len,
                )
            },
            0
        );
        let control_file = fs::File::open(std::ffi::OsString::from_wide(
            &control_image[..control_len as usize],
        ))
        .unwrap();
        assert_eq!(
            checked_held_file_identity(control_file.as_raw_handle() as usize),
            held_id,
            "same held helper for positive control"
        );
        let control_stdout = fs::File::from(stdout_read);
        let mut control_stdin = fs::File::from(stdin_write);
        let (tx, rx) = std::sync::mpsc::sync_channel(32);
        let reader = thread::spawn(move || {
            for line in BufReader::new(control_stdout.take(65536)).lines().take(32) {
                if tx.try_send(line).is_err() {
                    break;
                }
            }
        });
        assert_eq!(unsafe { ResumeThread(control_thread.as_raw_handle()) }, 1);
        let control_deadline = Instant::now() + Duration::from_secs(8);
        let mut ready = false;
        while !ready {
            let remain = control_deadline.saturating_duration_since(Instant::now());
            assert!(!remain.is_zero(), "valid helper ready deadline");
            let line = rx
                .recv_timeout(remain)
                .expect("valid helper ready channel")
                .expect("valid helper output");
            let v: Value = serde_json::from_str(&line).expect("valid helper control frame");
            if v["kind"] == "ready" {
                assert_eq!(v["jobAssigned"], true);
                ready = true;
            }
        }
        control_stdin.write_all(b"{\"action\":\"stop\"}\n").unwrap();
        while unsafe { WaitForSingleObject(control_process.as_raw_handle(), 0) } == 258 {
            assert!(
                Instant::now() < control_deadline,
                "valid helper stop deadline"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let mut control_exit = 0;
        assert_ne!(
            unsafe { GetExitCodeProcess(control_process.as_raw_handle(), &mut control_exit) },
            0
        );
        assert_eq!(control_exit, 130, "valid helper stop exit");
        while !reader.is_finished() {
            assert!(
                Instant::now() < control_deadline,
                "valid helper reader deadline"
            );
            thread::sleep(Duration::from_millis(5));
        }
        reader.join().unwrap();
        let mut cleanup = false;
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if v["kind"] == "cleanup" {
                assert_eq!(v["confirmed"], true);
                assert_eq!(v["activeProcesses"], 0);
                assert_eq!(v["reason"], "stop");
                cleanup = true;
            }
        }
        assert!(cleanup, "valid helper control cleanup");
        fs::write(f.0.join("packaged-control-stopped"), b"control completed").unwrap();
        let observation_deadline = Instant::now() + Duration::from_secs(8);
        while !f.0.join("packaged-control-verified").exists() {
            assert!(
                Instant::now() < observation_deadline,
                "outer control-tree quiescence deadline"
            );
            thread::sleep(Duration::from_millis(5));
        }

        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
        assert!(size > 0);
        let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let attrs = storage.as_mut_ptr().cast::<c_void>();
        assert_ne!(
            unsafe { InitializeProcThreadAttributeList(attrs, 1, 0, &mut size) },
            0
        );
        let _attrs = Attr(attrs);
        let mut j = job;
        assert_ne!(
            unsafe {
                UpdateProcThreadAttribute(
                    attrs,
                    0,
                    0x0002000d,
                    (&mut j as *mut *mut c_void).cast(),
                    std::mem::size_of::<*mut c_void>(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let app = normal_path(&broker);
        let cwd = normal_path(&package_root);
        // The broker starts with exactly the reviewed system-variable snapshot.
        // Its capability is delivered later, only on the verified pipe.
        let allowed = ["SystemRoot", "WINDIR", "TEMP", "TMP", "PATH", "PATHEXT", "COMSPEC"];
        let mut selected: Vec<(String, std::ffi::OsString)> = Vec::new();
        for (key, value) in std::env::vars_os() {
            if let Some(name) = key.to_str() {
                if let Some(canonical) = allowed.iter().find(|item| item.eq_ignore_ascii_case(name)) {
                    assert!(!selected.iter().any(|(prior, _)| prior.eq_ignore_ascii_case(canonical)), "duplicate environment key");
                    selected.push(((*canonical).to_owned(), value));
                }
            }
        }
        assert!(selected.iter().any(|(key, _)| key.eq_ignore_ascii_case("SystemRoot")), "SystemRoot is required");
        selected.sort_by_key(|(key, _)| key.to_ascii_uppercase());
        let mut broker_environment: Vec<u16> = Vec::new();
        for (key, value) in selected {
            let value: Vec<u16> = value.encode_wide().collect();
            assert!(!value.contains(&0), "invalid environment value");
            broker_environment.extend(key.encode_utf16());
            broker_environment.push('=' as u16);
            broker_environment.extend(value);
            broker_environment.push(0);
        }
        broker_environment.push(0);
        let app_w: Vec<u16> = std::ffi::OsStr::new(&app)
            .encode_wide()
            .chain([0])
            .collect();
        let cwd_w: Vec<u16> = std::ffi::OsStr::new(&cwd)
            .encode_wide()
            .chain([0])
            .collect();
        let parent_time = created(unsafe { GetCurrentProcess() });
        // Fixed future opt-in: pipe endpoint and claimed parent identity are correlation, not authority.
        let mut cmd: Vec<u16> = format!(
            "\"{}\" --broker-v1 --pipe {} --parent-pid {} --parent-created {}",
            app,
            name,
            std::process::id(),
            parent_time
        )
        .encode_utf16()
        .chain([0])
        .collect();
        let mut si: StartupInfoEx = unsafe { std::mem::zeroed() };
        si.startup.cb = std::mem::size_of::<StartupInfoEx>() as u32;
        si.attributes = attrs;
        let mut pi: ProcessInfo = unsafe { std::mem::zeroed() };
        assert_ne!(
            unsafe {
                CreateProcessW(
                    app_w.as_ptr(),
                    cmd.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                    0x08080404,
                    broker_environment.as_mut_ptr().cast(),
                    cwd_w.as_ptr(),
                    &mut si.startup,
                    &mut pi,
                )
            },
            0,
            "packaged broker launch: {}",
            std::io::Error::last_os_error()
        );
        let process = pi.process;
        let thread = pi.thread;
        pending
            .retain_broker(unsafe { OwnedHandle::from_raw_handle(process) }, unsafe {
                OwnedHandle::from_raw_handle(thread)
            })
            .unwrap();
        let broker_created = created(process);
        assert_eq!(unsafe { GetProcessId(process) }, pi.pid);
        assert_eq!(unsafe { GetProcessIdOfThread(thread) }, pi.pid);
        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
        let mut member = 0;
        assert_ne!(unsafe { IsProcessInJob(process, job, &mut member) }, 0);
        assert_ne!(member, 0);
        let mut native_file = vec![0u16; 32768];
        let n = unsafe {
            GetFinalPathNameByHandleW(
                held as *mut c_void,
                native_file.as_mut_ptr(),
                native_file.len() as u32,
                2,
            )
        } as usize;
        assert!(n > 0 && n < native_file.len());
        native_file.truncate(n);
        let mut image = vec![0u16; 32768];
        let mut n = image.len() as u32;
        assert_ne!(
            unsafe { QueryFullProcessImageNameW(process, 1, image.as_mut_ptr(), &mut n) },
            0
        );
        image.truncate(n as usize);
        assert_eq!(
            unsafe {
                CompareStringOrdinal(
                    native_file.as_ptr(),
                    native_file.len() as i32,
                    image.as_ptr(),
                    image.len() as i32,
                    1,
                )
            },
            2,
            "held file and actual suspended process native names"
        );
        let mut dos_image = vec![0u16; 32768];
        let mut dos_len = dos_image.len() as u32;
        assert_ne!(
            unsafe { QueryFullProcessImageNameW(process, 0, dos_image.as_mut_ptr(), &mut dos_len) },
            0
        );
        let queried = fs::File::open(std::ffi::OsString::from_wide(
            &dos_image[..dos_len as usize],
        ))
        .unwrap();
        assert_eq!(
            checked_held_file_identity(queried.as_raw_handle() as usize),
            held_id
        );
        assert_eq!(checked_held_file_identity(held), held_id);
        fs::write(
            f.0.join("packaged-broker-image.txt"),
            broker.as_os_str().to_string_lossy().as_bytes(),
        )
        .unwrap();
        fs::write(
            f.0.join("packaged-broker-proof.tmp"),
            format!("{} {}", pi.pid, broker_created),
        )
        .unwrap();
        fs::rename(
            f.0.join("packaged-broker-proof.tmp"),
            f.0.join("packaged-broker-proof.txt"),
        )
        .unwrap();
        let gate = Instant::now() + Duration::from_secs(8);
        while !f.0.join("packaged-broker-verified").exists() {
            assert!(Instant::now() < gate, "independent observation deadline");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            unsafe { ResumeThread(thread) },
            1,
            "broker's exact original primary thread"
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let ok = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) };
            if ok != 0 {
                break;
            }
            let e = std::io::Error::last_os_error().raw_os_error();
            if e == Some(535) {
                break;
            }
            assert_eq!(e, Some(536), "broker connect result");
            if unsafe { WaitForSingleObject(process, 0) } == 0 {
                let mut code = 0;
                assert_ne!(unsafe { GetExitCodeProcess(process, &mut code) }, 0);
                panic!("actual package helper exited before broker opt-in connection, exit={code}");
            }
            assert!(
                Instant::now() < deadline,
                "actual packaged broker did not connect before deadline"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let mut peer = 0;
        assert_ne!(unsafe { GetNamedPipeClientProcessId(pipe, &mut peer) }, 0);
        assert_eq!(peer, pi.pid);
        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
        send(
            pipe,
            &format!("{{\"kind\":\"begin\",\"challenge\":\"{challenge}\"}}"),
            deadline,
        );
        let hello = receive(pipe, process, deadline);
        assert!(hello==format!("{{\"kind\":\"hello\",\"challenge\":\"{challenge}\",\"brokerPid\":{},\"brokerCreated\":{broker_created}}}",pi.pid).as_bytes(),"noncanonical broker hello");
        eprintln!("actual package-held broker connected and emitted canonical hello; fixture image consistency only");
        if let Some(capability) = capability {
            let spawn = zeroize::Zeroizing::new(format!(
                "{{\"kind\":\"spawn\",\"challenge\":\"{}\",\"policy\":\"{}\",\"packageRoot\":{},\"fixtureRoot\":{},\"dataDir\":{},\"generation\":\"{}\",\"capability\":\"{}\"}}",
                challenge, if mode == "broker-entry-measurement-argv" { "owned-measurement-v1" } else { "owned-host-v1" }, serde_json::to_string(&normal_path(&package_root)).unwrap(),
                serde_json::to_string(&normal_path(&fixture_root)).unwrap(),
                serde_json::to_string(&normal_path(&data_dir)).unwrap(), generation, &*capability
            ));
            send(pipe, &spawn, deadline);
            let frame = zeroize::Zeroizing::new(receive(pipe, process, deadline));
            let raw = std::str::from_utf8(&frame).expect("invalid offer UTF-8");
            let prefix = zeroize::Zeroizing::new(format!("{{\"kind\":\"offer\",\"challenge\":\"{}\",\"pid\":", challenge));
            let rest = raw.strip_prefix(&**prefix).expect("invalid offer prefix");
            let (pid_text, rest) = rest.split_once(",\"created\":").expect("invalid offer PID field");
            let (creation_text, rest) = rest.split_once(",\"slot\":\"").expect("invalid offer creation field");
            let slot = rest.strip_suffix("\"}").expect("invalid offer ending");
            let pid: u32 = pid_text.parse().expect("invalid offered PID");
            let creation: u64 = creation_text.parse().expect("invalid offered creation time");
            assert!(pid != 0 && creation != 0);
            assert!(slot.len() == 16 && slot.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
            let source = usize::from_str_radix(slot, 16).unwrap();
            assert!(source != 0 && source <= isize::MAX as usize);
            let canonical = zeroize::Zeroizing::new(format!("{{\"kind\":\"offer\",\"challenge\":\"{}\",\"pid\":{},\"created\":{},\"slot\":\"{}\"}}", challenge, pid, creation, slot));
            assert!(&frame[..] == canonical.as_bytes(), "noncanonical spawn offer");
            assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
            let mut duplicate = std::ptr::null_mut();
            let access = if (mode == "broker-entry-root" || (mode.starts_with("broker-close-fault-") || mode.starts_with("broker-input-stall-"))) || (((((mode == "broker-entry-adopt" || mode == "broker-entry-history-early") || mode == "broker-bootstrap-lines") || mode == "broker-pipe-transfer") || mode == "broker-adopt-fault-worker") || mode == "broker-entry-measurement-argv") { 0x00101040 } else { 0x00101000 };
            assert_ne!(unsafe { DuplicateHandle(process, source as *mut c_void, GetCurrentProcess(), &mut duplicate, access, 0, 0) }, 0, "duplicate offered original process handle");
            pending.retain_helper(unsafe { OwnedHandle::from_raw_handle(duplicate) }).unwrap();
            assert_eq!(unsafe { GetProcessId(duplicate) }, pid);
            assert_eq!(created(duplicate), creation);
            assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
            let mut member = 0;
            assert_ne!(unsafe { IsProcessInJob(duplicate, job, &mut member) }, 0);
            assert_ne!(member, 0);
            pending.check_membership().expect("both original process handles remain live in intended Job");
            let mut offered_native = vec![0u16; 32768];
            let mut n = offered_native.len() as u32;
            assert_ne!(unsafe { QueryFullProcessImageNameW(duplicate, 1, offered_native.as_mut_ptr(), &mut n) }, 0);
            offered_native.truncate(n as usize);
            assert_eq!(unsafe { CompareStringOrdinal(native_file.as_ptr(), native_file.len() as i32, offered_native.as_ptr(), offered_native.len() as i32, 1) }, 2);
            let mut offered_dos = vec![0u16; 32768];
            let mut n = offered_dos.len() as u32;
            assert_ne!(unsafe { QueryFullProcessImageNameW(duplicate, 0, offered_dos.as_mut_ptr(), &mut n) }, 0);
            let observed = fs::File::open(std::ffi::OsString::from_wide(&offered_dos[..n as usize])).unwrap();
            assert_eq!(checked_held_file_identity(observed.as_raw_handle() as usize), held_id);
            assert_eq!(checked_held_file_identity(held), held_id);
            assert_eq!(checked_held_file_identity(held_node), node_id);
            assert_eq!(checked_held_file_identity(held_worker), worker_id);
            fs::write(f.0.join("packaged-spawn-offer-proof.tmp"), format!("{} {}", pid, creation)).unwrap();
            fs::rename(f.0.join("packaged-spawn-offer-proof.tmp"), f.0.join("packaged-spawn-offer-proof.txt")).unwrap();
            let gate = Instant::now() + Duration::from_secs(8);
            while !f.0.join("packaged-spawn-offer-verified").exists() {
                assert!(Instant::now() < gate, "outer offered-helper observation deadline");
                thread::sleep(Duration::from_millis(5));
            }
            if entry_probe {
                assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258, "original broker still live");
                assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258, "offered actual helper still live");
                pending.check_membership().expect("original broker and helper remain in the intended Job");
                let marker = fixture_root.join("broker-entry-observed");
                let admission = no_managed_entry(&fixture_root);
                if mode == "broker-entry-early" {
                    assert_eq!(admission, Err("helper entered"), "actual early entry is rejected by the shared gate");
                    assert_eq!(fs::read(&marker).unwrap(), b"managed-entry\n");
                } else {
                    assert_eq!(admission, Ok(()), "actual offered helper must pass the shared gate");
                }
                if mode == "broker-entry-resume" || (mode == "broker-entry-root" || (mode.starts_with("broker-close-fault-") || mode.starts_with("broker-input-stall-"))) || (((((mode == "broker-entry-adopt" || mode == "broker-entry-history-early") || mode == "broker-bootstrap-lines") || mode == "broker-pipe-transfer") || mode == "broker-adopt-fault-worker") || mode == "broker-entry-measurement-argv") {
                    let mut bytes = zeroize::Zeroizing::new([0u8; 32]);
                    getrandom::fill(&mut *bytes).unwrap();
                    let token = zeroize::Zeroizing::new(hex(&bytes[..]));
                    let transferred = zeroize::Zeroizing::new(format!("{{\"kind\":\"transferred\",\"challenge\":\"{}\"}}", challenge));
                    send(pipe, &transferred, deadline);
                    let accept = zeroize::Zeroizing::new(format!("{{\"kind\":\"accept\",\"challenge\":\"{}\",\"token\":\"{}\"}}", challenge, &*token));
                    send(pipe, &accept, deadline);
                    let resumed = zeroize::Zeroizing::new(receive(pipe, process, deadline));
                    let expected = zeroize::Zeroizing::new(format!("{{\"kind\":\"resumed\",\"challenge\":\"{}\",\"token\":\"{}\"}}", challenge, &*token));
                    assert!(&resumed[..] == expected.as_bytes(), "noncanonical or mismatched resumed frame");
                    assert!(Instant::now() < deadline, "resumed must arrive on original deadline");
                    assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                    assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                    pending.check_membership().unwrap();
                    pending.profile().revalidate_owned_paths().unwrap();
                    assert_eq!(checked_held_file_identity(held), held_id);
                    assert_eq!(checked_held_file_identity(held_node), node_id);
                    assert_eq!(checked_held_file_identity(held_worker), worker_id);
                    let marker_deadline = deadline.min(Instant::now() + Duration::from_secs(3));
                    while !marker.try_exists().expect("entry marker state must remain observable") {
                        assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258, "helper exited before actual managed entry");
                        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258, "broker exited before actual managed entry");
                        assert!(Instant::now() < marker_deadline, "resumed helper entry deadline");
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert!(Instant::now() < marker_deadline, "actual managed entry arrived before deadline");
                    assert_eq!(fs::read(&marker).unwrap(), b"managed-entry\n");
                    fs::write(f.0.join("broker-resumed-proof.tmp"), format!("{} {} {} {}", pi.pid, broker_created, pid, creation)).unwrap();
                    fs::rename(f.0.join("broker-resumed-proof.tmp"), f.0.join("broker-resumed-proof.txt")).unwrap();
                    let gate = Instant::now() + Duration::from_secs(5);
                    while !f.0.join("broker-resumed-verified").exists() {
                        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                        assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                        assert!(Instant::now() < gate, "outer resumed observation deadline");
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                    assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                    pending.check_membership().unwrap();
                    pending.profile().revalidate_owned_paths().unwrap();
                    if (mode == "broker-entry-root" || (mode.starts_with("broker-close-fault-") || mode.starts_with("broker-input-stall-"))) || (((((mode == "broker-entry-adopt" || mode == "broker-entry-history-early") || mode == "broker-bootstrap-lines") || mode == "broker-pipe-transfer") || mode == "broker-adopt-fault-worker") || mode == "broker-entry-measurement-argv") {
                        let mut release = fs::OpenOptions::new().write(true).create_new(true).open(fixture_root.join("broker-entry-release")).unwrap();
                        release.write_all(b"continue").unwrap(); release.sync_all().unwrap();
                        let start = zeroize::Zeroizing::new(format!("{{\"kind\":\"bridgeStart\",\"challenge\":\"{}\"}}", challenge));
                        send(pipe, &start, deadline);
                        let ready = zeroize::Zeroizing::new(receive(pipe, process, deadline));
                        let expected = zeroize::Zeroizing::new(format!("{{\"kind\":\"bridgeReady\",\"challenge\":\"{}\"}}", challenge));
                        assert!(&ready[..] == expected.as_bytes(), "invalid actual bridge ready");
                        let mut random = zeroize::Zeroizing::new([0u8; 32]);
                        getrandom::fill(&mut *random).unwrap();
                        let root_challenge = zeroize::Zeroizing::new(hex(&random[..]));
                        assert!(*root_challenge != challenge && *root_challenge != *token, "fresh root challenge required");
                        let begin = zeroize::Zeroizing::new(format!("{{\"action\":\"rootIdentityBegin\",\"version\":1,\"challenge\":\"{}\"}}\n", &*root_challenge));
                        let mut bootstrap_lines = if mode == "broker-bootstrap-lines" {
                            Some(super::broker_bootstrap_lines::BootstrapLines::new(unsafe { super::broker_pipe::BrokerPipe::new(pipe) }))
                        } else { None };
                        if let Some(lines) = bootstrap_lines.as_mut() { lines.send_control(begin.as_bytes(), deadline).expect("actual root begin"); }
                        else { helper_input(pipe, begin.as_bytes(), deadline); }
                        let mut buffered = zeroize::Zeroizing::new(Vec::new());
                        let mut eof = [false; 2];
                        let offer = if let Some(lines) = bootstrap_lines.as_mut() { lines.read_line(deadline).expect("actual root offer") } else { helper_line(pipe, process, deadline, &mut buffered, &mut eof).expect("actual root offer before EOF") };
                        let (root_pid, root_slot) = super::owned_job::parse_root_offer(&offer, &root_challenge).expect("canonical real root offer");
                        let mut query = std::ptr::null_mut();
                        assert_ne!(unsafe { DuplicateHandle(process, source as *mut c_void, GetCurrentProcess(), &mut query, 0x00101000, 0, 0) }, 0);
                        let query = unsafe { OwnedHandle::from_raw_handle(query) };
                        let mut should_fail = std::ptr::null_mut();
                        let bad = unsafe { DuplicateHandle(query.as_raw_handle(), root_slot as usize as *mut c_void, GetCurrentProcess(), &mut should_fail, 0x00101000, 0, 0) };
                        if bad != 0 { drop(unsafe { OwnedHandle::from_raw_handle(should_fail) }); panic!("query-only helper duplicate unexpectedly duplicated root"); }
                        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(5), "query-only source must fail with access denied");
                        let mut root_raw = std::ptr::null_mut();
                        assert_ne!(unsafe { DuplicateHandle(duplicate, root_slot as usize as *mut c_void, GetCurrentProcess(), &mut root_raw, 0x00101000, 0, 0) }, 0, "duplicate exact helper-held root");
                        let root = std::mem::ManuallyDrop::new(unsafe { OwnedHandle::from_raw_handle(root_raw) });
                        assert_eq!(unsafe { GetProcessId(root_raw) }, root_pid);
                        let root_created = created(root_raw);
                        assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                        let mut root_member = 0;
                        assert_ne!(unsafe { IsProcessInJob(root_raw, job, &mut root_member) }, 0);
                        assert_ne!(root_member, 0);
                        let mut expected_native = vec![0u16; 32768];
                        let n = unsafe { GetFinalPathNameByHandleW(held_node as *mut c_void, expected_native.as_mut_ptr(), expected_native.len() as u32, 2) } as usize;
                        assert!(n > 0 && n < expected_native.len()); expected_native.truncate(n);
                        let mut actual_native = vec![0u16; 32768]; let mut n = actual_native.len() as u32;
                        assert_ne!(unsafe { QueryFullProcessImageNameW(root_raw, 1, actual_native.as_mut_ptr(), &mut n) }, 0); actual_native.truncate(n as usize);
                        assert_eq!(unsafe { CompareStringOrdinal(expected_native.as_ptr(), expected_native.len() as i32, actual_native.as_ptr(), actual_native.len() as i32, 1) }, 2);
                        let mut actual_dos = vec![0u16; 32768]; let mut n = actual_dos.len() as u32;
                        assert_ne!(unsafe { QueryFullProcessImageNameW(root_raw, 0, actual_dos.as_mut_ptr(), &mut n) }, 0);
                        let actual_file = fs::File::open(std::ffi::OsString::from_wide(&actual_dos[..n as usize])).unwrap();
                        assert_eq!(checked_held_file_identity(actual_file.as_raw_handle() as usize), node_id);
                        assert_eq!(checked_held_file_identity(held_node), node_id);
                        fs::write(f.0.join("broker-root-proof.tmp"), format!("{} {}", root_pid, root_created)).unwrap();
                        fs::rename(f.0.join("broker-root-proof.tmp"), f.0.join("broker-root-proof.txt")).unwrap();
                        let gate = deadline.min(Instant::now() + Duration::from_secs(5));
                        while !f.0.join("broker-root-verified").exists() {
                            assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                            assert!(Instant::now() < gate, "outer actual root observation deadline");
                            thread::sleep(Duration::from_millis(5));
                        }
                        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                        assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                        assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                        pending.check_membership().unwrap();
                        pending.profile().revalidate_owned_paths().unwrap();
                        let mut ack_bytes = zeroize::Zeroizing::new([0u8; 32]);
                        getrandom::fill(&mut *ack_bytes).unwrap();
                        let ack_token = zeroize::Zeroizing::new(hex(&ack_bytes[..]));
                        assert!(*ack_token != *root_challenge && *ack_token != *token && *ack_token != challenge, "fresh root ack token required");
                        let ack = zeroize::Zeroizing::new(format!("{{\"action\":\"rootIdentityAck\",\"version\":1,\"challenge\":\"{}\",\"ackToken\":\"{}\"}}\n", &*root_challenge, &*ack_token));
                        if let Some(lines) = bootstrap_lines.as_mut() { lines.send_control(ack.as_bytes(), deadline).expect("actual root ack"); } else { helper_input(pipe, ack.as_bytes(), deadline); }
                        let accepted = if let Some(lines) = bootstrap_lines.as_mut() { lines.read_line(deadline).expect("actual root accepted") } else { helper_line(pipe, process, deadline, &mut buffered, &mut eof).expect("actual root accepted before EOF") };
                        super::owned_job::parse_root_accepted(&accepted, &root_challenge, &ack_token, root_pid).expect("canonical real root accepted");
                        assert!(Instant::now() < deadline, "root accepted before original deadline");
                        assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                        assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                        assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                        pending.check_membership().unwrap();
                        pending.profile().revalidate_owned_paths().unwrap();
                        let active = zeroize::Zeroizing::new(format!("{{\"kind\":\"bridgeActive\",\"challenge\":\"{}\"}}", challenge));
                        if mode == "broker-bootstrap-lines" {
                            let mut lines = bootstrap_lines.take().expect("sole actual decoder");
                            lines.send_outer(active.as_bytes(), deadline).expect("actual bridge activation");
                            let body = serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":"hello","requestId":1})).unwrap();
                            let mut request = zeroize::Zeroizing::new((body.len() as u32).to_le_bytes().to_vec()); request.extend_from_slice(&body);
                            let data = zeroize::Zeroizing::new(STANDARD.encode(&*request));
                            let line = zeroize::Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n", &*data));
                            lines.send_control(line.as_bytes(), deadline).expect("actual worker request");
                            let (mut channel, read_ahead) = match lines.into_parts() { Ok(parts) => parts, Err(_) => panic!("failed decoder cannot promote") };
                            assert!(buffered.is_empty() && eof == [false, false]);
                            let queue_deadline = Instant::now() + Duration::from_secs(3);
                            while channel.test_poll_queued().expect("actual original channel") == 0 {
                                assert!(Instant::now() < queue_deadline, "worker output deadline");
                                thread::sleep(Duration::from_millis(2));
                            }
                            let mut host = match pending.into_owned_host_with_pipe(root, generation.to_owned(), std::mem::ManuallyDrop::new(capability), std::mem::ManuallyDrop::new(read_ahead), eof, channel) {
                                Ok(host) => host,
                                Err(refusal) => { std::mem::forget(refusal); panic!("decoder original-channel promotion refused"); }
                            };
                            assert!(super::pending_broker::test_promoted_handles(&host) == Some((pipe as usize, job as usize, process as usize, duplicate as usize, root_raw as usize)));
                            fs::write(f.0.join("broker-adopt-proof.tmp"), format!("{} {} {} {} {} {}", pi.pid, broker_created, pid, creation, root_pid, root_created)).unwrap();
                            fs::rename(f.0.join("broker-adopt-proof.tmp"), f.0.join("broker-adopt-proof.txt")).unwrap();
                            let gate = Instant::now() + Duration::from_secs(5);
                            while !f.0.join("broker-adopt-verified").try_exists().unwrap() { assert!(Instant::now() < gate); thread::sleep(Duration::from_millis(5)); }
                            let hello = receive_inert(&mut host); assert_eq!(hello["requestId"], 1); assert_eq!(hello["result"]["ok"], true);
                            let shutdown = request_inert(&mut host, "shutdown", generation, 0); assert_eq!(shutdown["result"]["ok"], true);
                            let cleanup = host.confirm_normal_exit(Duration::from_secs(8)).expect("decoder original-owner cleanup");
                            assert_eq!(cleanup.root_exit, Some(0)); assert_eq!(cleanup.helper_exit, 0); assert_eq!(cleanup.active_processes, 0);
                            drop(host);
                            assert!(!f.record().exists() && !f.data().join(".rust-host-owner.json").exists());
                            assert!(profile_weak.upgrade().is_none() && package_weak.upgrade().is_none());
                            assert!(PilotProfile::open(&f.0, &f.data()).is_ok());
                            return;
                        } else { send(pipe, &active, deadline); }
                        if mode == "broker-entry-adopt" || mode == "broker-entry-history-early" || mode == "broker-bootstrap-lines" || mode == "broker-pipe-transfer" || mode == "broker-adopt-fault-worker" || mode == "broker-entry-measurement-argv" {
                            // Obtain genuine already-read helper bytes before transfer.
                            let body = serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":"hello","requestId":1})).unwrap();
                            let mut frame = zeroize::Zeroizing::new((body.len() as u32).to_le_bytes().to_vec()); frame.extend_from_slice(&body);
                            let data = zeroize::Zeroizing::new(STANDARD.encode(&*frame));
                            let line = zeroize::Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n", &*data));
                            helper_input(pipe, line.as_bytes(), deadline);
                            let outer = zeroize::Zeroizing::new(receive(pipe, process, deadline));
                            let text = std::str::from_utf8(&outer).expect("actual helper response frame");
                            let encoded = text.strip_prefix("{\"kind\":\"helperOutput\",\"data\":\"").and_then(|v| v.strip_suffix("\"}")).expect("canonical helper output");
                            let decoded = zeroize::Zeroizing::new(super::owned_job::decode_output(encoded).expect("canonical actual helper bytes"));
                            assert!(!decoded.is_empty() && decoded.len() <= 2048);
                            buffered.extend_from_slice(&decoded);
                            assert!(!buffered.is_empty(), "transfer must carry observed read-ahead");
                            let capability_digest = Sha256::digest(capability.as_bytes());
                            let owned_generation = generation.to_owned();
                            let protected_capability = std::mem::ManuallyDrop::new(capability);
                            let read_ahead_digest = Sha256::digest(&*buffered);
                            let protected_read_ahead = std::mem::ManuallyDrop::new(buffered);
                            let mut host = if mode == "broker-pipe-transfer" {
                                let body = serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":"hello","requestId":2})).unwrap();
                                let mut second = zeroize::Zeroizing::new((body.len() as u32).to_le_bytes().to_vec()); second.extend_from_slice(&body);
                                let data = zeroize::Zeroizing::new(STANDARD.encode(&*second));
                                let line = zeroize::Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n", &*data));
                                helper_input(pipe, line.as_bytes(), deadline);
                                let mut channel = unsafe { super::broker_pipe::BrokerPipe::new(pipe) };
                                let queued_deadline = Instant::now() + Duration::from_secs(3);
                                while channel.test_poll_queued().expect("actual framed channel poll") == 0 {
                                    assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                                    assert!(Instant::now() < queued_deadline, "actual queued read-ahead deadline");
                                    thread::sleep(Duration::from_millis(2));
                                }
                                let queued_digest = channel.test_queued_digest();
                                match pending.into_owned_host_with_pipe(root, owned_generation, protected_capability, protected_read_ahead, eof, channel) {
                                    Ok(host) => host,
                                    Err(refusal) => {
                                        assert!(refusal.pipe.test_queued() > 0, "original queued frame returned");
                                        assert!(refusal.pipe.test_queued_digest() == queued_digest, "exact queued frame bytes returned");
                                        assert!(refusal.root.as_raw_handle() == root_raw);
                                        assert_eq!(refusal.generation, generation);
                                        assert!(Sha256::digest(refusal.capability.as_bytes()) == capability_digest);
                                        assert!(Sha256::digest(&**refusal.chunk) == read_ahead_digest);
                                        assert_eq!(refusal.helper_eof, eof);
                                        assert!(refusal.pending.check_membership().is_ok());
                                        assert!(PilotProfile::open(&f.0, &f.data()).is_err());
                                        std::mem::forget(refusal);
                                        panic!("actual pipe-state promotion is unavailable");
                                    }
                                }
                            } else { match pending.into_owned_host(root, owned_generation, protected_capability, protected_read_ahead, eof) {
                                Ok(host) => host,
                                Err(super::pending_broker::PromotionRefusal { error, pending: original_owner, root: original_root, generation: returned_generation, capability: original_capability, chunk: original_read_ahead, helper_eof: original_eof }) => {
                                    assert!(matches!(error, ProcessError::CleanupUnknown));
                                    assert!(Sha256::digest(&**original_read_ahead) == read_ahead_digest, "exact read-ahead returned");
                                    assert_eq!(original_eof, eof);
                                    assert_eq!(returned_generation, generation);
                                    assert!(Sha256::digest(original_capability.as_bytes()) == capability_digest, "exact capability returned");
                                    assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                                    assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                                    assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                                    assert!(original_root.as_raw_handle() == root_raw, "returned root handle must be original");
                                    assert!(original_owner.check_membership().is_ok());
                                    assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some());
                                    assert!(PilotProfile::open(&f.0, &f.data()).is_err(), "original OS profile lock remains held");
                                    assert_eq!(checked_held_file_identity(held), held_id);
                                    assert_eq!(checked_held_file_identity(held_node), node_id);
                                    assert_eq!(checked_held_file_identity(held_worker), worker_id);
                                    std::mem::forget(original_owner);
                                    panic!("actual original owner conversion is unavailable");
                                }
                            } };
                            assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some());
                            assert!(super::pending_broker::test_promoted_handles(&host) == Some((pipe as usize, job as usize, process as usize, duplicate as usize, root_raw as usize)), "host must retain original channel and process objects");
                            if mode == "broker-entry-adopt" || mode == "broker-entry-history-early" {
                                // Test only the held native owner gate, never source authority.
                                let original_deadline = match &host.transport {
                                    super::HostTransport::Broker(b) => b.started.checked_add(Duration::from_secs(60)).unwrap(),
                                    _ => panic!("original broker owner required"),
                                };
                                let ready = || super::measurement_bootstrap::Ready {
                                    source_owner_id:"source-11111111-1111-4111-8111-111111111111".into(),
                                    source_generation:generation.into(),child_pid:root_pid,
                                    plan_sha256:"a".repeat(64),phase_id:"synthetic-phase".into(),
                                };
                                assert!(super::measurement_broker_bridge::verify_held_owner(&mut host,&ready(),original_deadline).is_ok(), "same original live root, Job and profile must pass native owner gate");
                                let mut wrong_pid=ready();wrong_pid.child_pid=root_pid.checked_add(1).unwrap();
                                assert!(super::measurement_broker_bridge::verify_held_owner(&mut host,&wrong_pid,original_deadline).is_err(), "different child PID cannot pass held-root check");
                                let mut wrong_generation=ready();wrong_generation.source_generation="other-generation".into();
                                assert!(super::measurement_broker_bridge::verify_held_owner(&mut host,&wrong_generation,original_deadline).is_err(), "different generation cannot pass");
                                assert!(super::measurement_broker_bridge::verify_held_owner(&mut host,&ready(),original_deadline+Duration::from_secs(1)).is_err(), "a replaced startup deadline cannot pass");
                            }
                            assert!(PilotProfile::open(&f.0, &f.data()).is_err());
                            assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                            assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                            assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                            assert_eq!(checked_held_file_identity(held), held_id);
                            assert_eq!(checked_held_file_identity(held_node), node_id);
                            assert_eq!(checked_held_file_identity(held_worker), worker_id);
                            fs::write(f.0.join("broker-adopt-proof.tmp"), format!("{} {} {} {} {} {}", pi.pid, broker_created, pid, creation, root_pid, root_created)).unwrap();
                            fs::rename(f.0.join("broker-adopt-proof.tmp"), f.0.join("broker-adopt-proof.txt")).unwrap();
                            let gate = Instant::now() + Duration::from_secs(5);
                            while !f.0.join("broker-adopt-verified").exists() {
                                assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                                assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                                assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                                assert!(Instant::now() < gate, "outer same-owner observation deadline");
                                thread::sleep(Duration::from_millis(5));
                            }
                            if mode == "broker-entry-history-early" {
                                let pending=match &host.transport {super::HostTransport::Broker(t)=>t.test_has_queued_helper_bytes(),_=>false};
                                assert!(pending,"actual already-read helper bytes must exist before commit");
                                let deadline=match &host.transport {super::HostTransport::Broker(t)=>t.started.checked_add(Duration::from_secs(60)).unwrap(),_=>panic!("broker required")};
                                // Positive control: an actual earlier same-pipe worker write must
                                // advance the observer before the forbidden commit is attempted.
                                let body=serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":"hello","requestId":778})).unwrap();
                                let mut control=(body.len() as u32).to_le_bytes().to_vec();control.extend_from_slice(&body);host.write_frame(&control).unwrap();
                                let before=match &host.transport {super::HostTransport::Broker(t)=>t.pipe.test_written_bytes(),_=>panic!("broker required")};
                                assert!(before>0,"actual successful pipe write must be observed");
                                let frame=[1u8,0,0,0,b'x'];
                                assert!(super::measurement_broker_bridge::commit_worker_if_idle(&mut host,&frame,deadline).is_err(),"queued data must prevent any commit");
                                let after=match &host.transport {super::HostTransport::Broker(t)=>t.pipe.test_written_bytes(),_=>panic!("broker required")};
                                assert_eq!(after,before,"no commit bytes may reach the real pipe");
                                assert!(host.replacement_fenced && host.transport.state().failed,"refusal must fence the exact owner");
                                assert!(super::pending_broker::test_promoted_handles(&host)==Some((pipe as usize,job as usize,process as usize,duplicate as usize,root_raw as usize)));
                                drop(host);
                                assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some(),"unknown retains original leases");
                                assert!(PilotProfile::open(&f.0,&f.data()).is_err());
                                return;
                            }
                            let hello = receive_inert(&mut host);
                            if mode == "broker-pipe-transfer" { assert_eq!(hello["requestId"], 1); }
                            if mode == "broker-pipe-transfer" { let second = receive_inert(&mut host); assert_eq!(second["requestId"], 2); assert_eq!(second["result"]["ok"], true); }
                            assert_eq!(hello["generation"], generation); assert_eq!(hello["result"]["ok"], true);
                            let large = request_inert(&mut host, "hello", generation, usize::MAX);
                            assert_eq!(large["result"]["ok"], true, "maximum-sized bounded request");
                            let shutdown = request_inert(&mut host, "shutdown", generation, 0);
                            assert_eq!(shutdown["result"]["ok"], true);
                            if mode == "broker-adopt-fault-worker" {
                                let started = Instant::now();
                                assert!(matches!(host.confirm_normal_exit(Duration::from_secs(8)), Err(ProcessError::CleanupUnknown)));
                                assert!(started.elapsed() >= Duration::from_millis(7500) && started.elapsed() < Duration::from_secs(10), "bounded original owner close failure");
                                assert!(matches!(host.confirm_normal_exit(Duration::from_millis(100)), Err(ProcessError::CleanupUnknown)), "failure remains sticky");
                                assert!(super::pending_broker::test_promoted_handles(&host) == Some((pipe as usize, job as usize, process as usize, duplicate as usize, root_raw as usize)), "original owner objects remain held");
                                assert!(fixture_root.join("worker-entered").try_exists().unwrap(), "actual stdout worker reached the controlled gate");
                                let marker = fixture_root.join("worker-join-timeout"); let marker_deadline = Instant::now() + Duration::from_secs(3);
                                while !marker.try_exists().unwrap() { assert!(Instant::now() < marker_deadline, "actual unjoined worker deadline"); thread::sleep(Duration::from_millis(5)); }
                                assert!(!fixture_root.join("worker-timeout").try_exists().unwrap());
                                for h in [process, duplicate, root_raw] { assert!([0,258].contains(&unsafe { WaitForSingleObject(h, 0) }), "exact process handle remains valid"); }
                                assert!(f.record().exists() && f.data().join(".rust-host-owner.json").exists());
                                assert!(PilotProfile::open(&f.0, &f.data()).is_err());
                                assert_eq!(checked_held_file_identity(held), held_id); assert_eq!(checked_held_file_identity(held_node), node_id); assert_eq!(checked_held_file_identity(held_worker), worker_id);
                                drop(host);
                                #[link(name = "kernel32")]
                                unsafe extern "system" { fn GetHandleInformation(handle: *mut c_void, flags: *mut u32) -> i32; }
                                for h in [pipe, job, process, duplicate, root_raw] {
                                    let mut flags = 0u32;
                                    assert_ne!(unsafe { GetHandleInformation(h, &mut flags) }, 0, "original OS handle remains valid after host drop");
                                }
                                assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some(), "unknown retains original leases after drop");
                                assert!(f.record().exists() && f.data().join(".rust-host-owner.json").exists());
                                assert!(PilotProfile::open(&f.0, &f.data()).is_err(), "unknown retains actual OS profile lock after drop");
                                assert_eq!(checked_held_file_identity(held), held_id); assert_eq!(checked_held_file_identity(held_node), node_id); assert_eq!(checked_held_file_identity(held_worker), worker_id);
                                return;
                            }
                            let cleanup = host.confirm_normal_exit(Duration::from_secs(8)).expect("actual joined normal owner cleanup");
                            assert_eq!(cleanup.root_exit, Some(0)); assert_eq!(cleanup.helper_exit, 0); assert_eq!(cleanup.active_processes, 0);
                            drop(host);
                            assert!(!f.record().exists() && !f.data().join(".rust-host-owner.json").exists(), "records released only after confirmed cleanup");
                            assert!(profile_weak.upgrade().is_none() && package_weak.upgrade().is_none(), "original leases released only after cleanup");
                            assert!(PilotProfile::open(&f.0, &f.data()).is_ok(), "OS lease released after cleanup");
                            return;
                        }
                        if let Some(stall) = mode.strip_prefix("broker-input-stall-") {
                            assert!(matches!(stall, "refusal" | "stop" | "eof"));
                            let flag = fixture_root.join("child-stall-enabled");
                            let mut flag_file = fs::OpenOptions::new().write(true).create_new(true).open(flag).unwrap();
                            flag_file.write_all(b"enabled").unwrap(); flag_file.sync_all().unwrap();
                            let marker_deadline = Instant::now() + Duration::from_secs(4);
                            let wait_marker = |name: &str, expected: &[u8]| {
                                let path = fixture_root.join(name);
                                loop {
                                    if path.try_exists().expect("marker observation") { assert_eq!(fs::read(&path).unwrap(), expected); break; }
                                    assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258, "broker exited before marker");
                                    assert!(Instant::now() < marker_deadline, "stall checkpoint deadline");
                                    thread::sleep(Duration::from_millis(1));
                                }
                            };
                            let mut partial = vec![0u8; 1024]; partial[..4].copy_from_slice(&65536u32.to_le_bytes());
                            let frame = zeroize::Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n", STANDARD.encode(&partial)));
                            helper_input(pipe, frame.as_bytes(), marker_deadline);
                            wait_marker("child-stall-writer-entered", b"entered");
                            for _ in 0..9 { helper_input(pipe, frame.as_bytes(), marker_deadline); }
                            wait_marker("child-stall-queue-full", b"full");
                            assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258);
                            assert_eq!(unsafe { WaitForSingleObject(duplicate, 0) }, 258);
                            assert_eq!(unsafe { WaitForSingleObject(root_raw, 0) }, 258);
                            pending.check_membership().unwrap();
                            assert!(PilotProfile::open(&f.0, &f.data()).is_err());
                            if stall == "refusal" {
                                let path = fixture_root.join("child-stall-insert-timeout");
                                while !path.try_exists().unwrap() { assert!(Instant::now() < marker_deadline); thread::sleep(Duration::from_millis(1)); }
                                let elapsed: u64 = fs::read_to_string(path).unwrap().parse().unwrap();
                                assert!(elapsed >= 1000 && elapsed < 3000, "actual bounded full-queue refusal");
                                let mut observed_error = false;
                                while let Some(line) = helper_line(pipe, process, marker_deadline, &mut buffered, &mut eof) {
                                    let event: Value = serde_json::from_slice(&line).expect("valid actual helper event");
                                    if event["kind"] == "error" {
                                        assert_eq!(event["message"], "Child stdin queue exceeded its limit.");
                                        observed_error = true; break;
                                    }
                                }
                                assert!(observed_error, "actual helper queue error required");
                                assert!(PilotProfile::open(&f.0, &f.data()).is_err(), "OS profile lease remains after actual queue failure");
                                assert!(!fixture_root.join("child-stall-gate-timeout").try_exists().unwrap());
                                assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some());
                                assert_eq!(checked_held_file_identity(held), held_id);
                                assert_eq!(checked_held_file_identity(held_node), node_id);
                                assert_eq!(checked_held_file_identity(held_worker), worker_id);
                                std::mem::forget(pending);
                                let _ = &root;
                                return;
                            }
                            if stall == "stop" { helper_input(pipe, b"{\"action\":\"stop\"}\n", marker_deadline); }
                            else { send(pipe, "{\"kind\":\"helperInputEof\"}", marker_deadline); }
                            let mut release = fs::OpenOptions::new().write(true).create_new(true).open(fixture_root.join("child-stall-release")).unwrap();
                            release.write_all(b"release").unwrap(); release.sync_all().unwrap();
                            let path = fixture_root.join("child-stall-insert-ok");
                            while !path.try_exists().unwrap() { assert!(Instant::now() < marker_deadline); thread::sleep(Duration::from_millis(1)); }
                            let elapsed: u64 = fs::read_to_string(path).unwrap().parse().unwrap();
                            assert!(elapsed < 1000, "full checkpoint insertion must succeed in time");
                            assert!(!fixture_root.join("child-stall-insert-timeout").try_exists().unwrap());
                        } else {
                        let request = serde_json::to_vec(&json!({"protocol":1,"generation":generation,"method":"hello","requestId":1})).unwrap();
                        let mut worker_frame = zeroize::Zeroizing::new((request.len() as u32).to_le_bytes().to_vec());
                        worker_frame.extend_from_slice(&request);
                        let worker_data = zeroize::Zeroizing::new(STANDARD.encode(&*worker_frame));
                        let input = zeroize::Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n", &*worker_data));
                        helper_input_fragmented(pipe, input.as_bytes(), deadline);
                        let mut answer = zeroize::Zeroizing::new(Vec::new());
                        loop {
                            let line = helper_line(pipe, process, deadline, &mut buffered, &mut eof).expect("actual worker response before EOF");
                            let value: Value = serde_json::from_slice(&line).expect("actual helper output event");
                            assert_eq!(value["kind"], "stdout", "expected worker response");
                            let data = value["data"].as_str().expect("worker response data");
                            let decoded = zeroize::Zeroizing::new(STANDARD.decode(data).expect("worker response base64"));
                            assert!(STANDARD.encode(&*decoded) == data, "canonical worker response");
                            answer.extend_from_slice(&decoded);
                            assert!(answer.len() <= 4100, "bounded worker response");
                            if answer.len() >= 4 {
                                let n = u32::from_le_bytes(answer[..4].try_into().unwrap()) as usize;
                                assert!(n <= 4096 && answer.len() <= n + 4);
                                if answer.len() == n + 4 {
                                    let value: Value = serde_json::from_slice(&answer[4..]).unwrap();
                                    assert_eq!(value["generation"], generation);
                                    assert_eq!(value["result"]["ok"], true);
                                    break;
                                }
                            }
                        }
                        send(pipe, "{\"kind\":\"helperInputEof\"}", deadline);
                        }
                        let mut cleanup = false;
                        while let Some(line) = helper_line(pipe, process, deadline, &mut buffered, &mut eof) {
                            let value: Value = serde_json::from_slice(&line).expect("valid actual helper event");
                            if value["kind"] == "cleanup" {
                                assert_eq!(value["confirmed"], true); assert_eq!(value["activeProcesses"], 0); assert_eq!(value["reason"], if mode == "broker-input-stall-stop" { "stop" } else { "ownerEof" }); cleanup = true;
                            }
                        }
                        assert!(cleanup && eof == [true, true], "actual cleanup and ordered pipe EOF required");
                        loop {
                            let root_wait = unsafe { WaitForSingleObject(root_raw, 0) };
                            let helper_wait = unsafe { WaitForSingleObject(duplicate, 0) };
                            assert!((root_wait == 0 || root_wait == 258) && (helper_wait == 0 || helper_wait == 258), "exact child wait failed");
                            if root_wait == 0 && helper_wait == 0 { if mode.starts_with("broker-input-stall-") { assert!(!fixture_root.join("child-stall-gate-timeout").try_exists().unwrap(), "stall gate must not time out"); } break; }
                            assert!(Instant::now() < deadline, "exact child exit deadline"); thread::sleep(Duration::from_millis(5));
                        }
                        let mut close_bytes = zeroize::Zeroizing::new([0u8; 32]);
                        getrandom::fill(&mut *close_bytes).unwrap();
                        let close_token = zeroize::Zeroizing::new(hex(&close_bytes[..]));
                        let close_deadline = Instant::now() + Duration::from_secs(5);
                        let close_request = zeroize::Zeroizing::new(format!("{{\"kind\":\"bridgeClose\",\"token\":\"{}\"}}", &*close_token));
                        let fault_close_started = Instant::now();
                        send(pipe, &close_request, close_deadline);
                        if let Some(fault) = mode.strip_prefix("broker-close-fault-") {
                            let limit = Instant::now() + Duration::from_secs(12);
                            let entered = fixture_root.join(format!("{fault}-entered"));
                            while !entered.try_exists().expect("fault checkpoint observable") {
                                assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258, "broker exited before checkpoint");
                                assert!(Instant::now() < limit, "fault checkpoint deadline");
                                thread::sleep(Duration::from_millis(5));
                            }
                            if fault == "race" {
                                send(pipe, "{\"kind\":\"unexpected\"}", limit);
                            }
                            let mut ready = fs::OpenOptions::new().write(true).create_new(true).open(f.0.join("fault-inspection-ready")).unwrap();
                            ready.write_all(b"ready").unwrap(); ready.sync_all().unwrap();
                            while !f.0.join("fault-inspection-complete").try_exists().unwrap() {
                                assert_eq!(unsafe { WaitForSingleObject(process, 0) }, 258, "broker exited before independent inspection");
                                assert!(Instant::now() < limit, "independent fault inspection deadline");
                                thread::sleep(Duration::from_millis(5));
                            }
                            if fault == "writer" {
                                let owned_pipe = pending.test_take_pipe_for_close_fault().expect("sole owning pipe");
                                assert_eq!(owned_pipe.as_raw_handle(), pipe);
                                drop(owned_pipe); // the owning wrapper is consumed; no stale close
                            }
                            if fault != "worker" {
                                let mut release = fs::OpenOptions::new().write(true).create_new(true).open(fixture_root.join(format!("{fault}-release"))).unwrap();
                                release.write_all(b"release").unwrap(); release.sync_all().unwrap();
                            }
                            loop {
                                let wait = unsafe { WaitForSingleObject(process, 0) };
                                if wait == 0 { break; }
                                assert_eq!(wait, 258); assert!(Instant::now() < limit, "fault broker exit deadline");
                                thread::sleep(Duration::from_millis(5));
                            }
                            let mut code = 0u32; assert_ne!(unsafe { GetExitCodeProcess(process, &mut code) }, 0);
                            assert_ne!(code, 0, "fault must not claim successful close");
                            if fault == "worker" { assert!(fault_close_started.elapsed() >= Duration::from_millis(7500), "worker failure must reach bounded join timeout"); assert!(fixture_root.join("worker-join-timeout").try_exists().unwrap(), "actual unjoined worker exceeded close deadline"); }
                            if fault == "writer" { assert!(fixture_root.join("writer-failed").try_exists().unwrap(), "actual receipt write failed"); }
                            assert!(!fixture_root.join(format!("{fault}-timeout")).try_exists().unwrap(), "fault gate timed out");
                            assert!(profile_weak.upgrade().is_some() && package_weak.upgrade().is_some());
                            assert!(PilotProfile::open(&f.0, &f.data()).is_err(), "original OS profile lock remains");
                            assert_eq!(checked_held_file_identity(held), held_id);
                            assert_eq!(checked_held_file_identity(held_node), node_id);
                            assert_eq!(checked_held_file_identity(held_worker), worker_id);
                            std::mem::forget(pending);
                            let _ = &root;
                            return;
                        }
                        let receipt = zeroize::Zeroizing::new(receive(pipe, process, close_deadline));
                        assert!(Instant::now() < close_deadline, "receipt deadline");
                        let expected = zeroize::Zeroizing::new(format!("{{\"kind\":\"bridgeClosed\",\"token\":\"{}\"}}", &*close_token));
                        assert!(receipt.as_slice() == expected.as_bytes(), "canonical child-pump close receipt required");
                        loop {
                            let wait = unsafe { WaitForSingleObject(process, 0) };
                            if wait == 0 { break; }
                            assert_eq!(wait, 258, "exact broker wait failed");
                            assert!(Instant::now() < close_deadline, "actual broker exit deadline");
                            thread::sleep(Duration::from_millis(5));
                        }
                        assert!(Instant::now() < close_deadline, "broker exit observed before deadline");
                        let mut broker_exit = 0; assert_ne!(unsafe { GetExitCodeProcess(process, &mut broker_exit) }, 0);
                        assert_eq!(broker_exit, 0, "actual broker monitor/writer completion required");
                        loop {
                            let mut trailing = 0u8; let mut n = 0u32;
                            let ok = unsafe { ReadFile(pipe, (&mut trailing as *mut u8).cast(), 1, &mut n, std::ptr::null_mut()) };
                            assert_eq!(n, 0, "no bytes may follow the close receipt");
                            if ok == 0 {
                                let error = std::io::Error::last_os_error().raw_os_error();
                                if error == Some(109) { break; }
                                assert_eq!(error, Some(232), "close pipe state unknown");
                            }
                            assert!(Instant::now() < close_deadline, "close pipe EOF deadline");
                            thread::sleep(Duration::from_millis(5));
                        }
                        assert!(Instant::now() < close_deadline, "close pipe EOF observed before deadline");
                        let _ = &root; // ManuallyDrop deliberately retains the actual root handle until owner exit.
                    }
                }
            }
        }
        drop(pending);
        return;
    }

    if mode == "package-original-file-association" {
        let profile = f.profile();
        let profile_ptr = Arc::as_ptr(&profile);
        let profile_weak = Arc::downgrade(&profile);
        let node = required_path("MUSEBENCH_LG_NODE");
        let (validation, root) = crate::artifact::tests::owner_launch_fixture(
            "packaged-lock-control",
            &node,
            INERT_HOST.as_bytes(),
        );
        let authority = crate::artifact::test_mint_packaged_authority(validation)
            .expect("marked package branch");
        let package_ptr = Arc::as_ptr(authority.package());
        let package_weak = Arc::downgrade(authority.package());
        let helper = authority
            .held_helper_handle()
            .expect("existing helper association");
        let helper_id = checked_held_file_identity(helper);
        let node_path = root.join("runtime/node.exe");
        let worker_path = root.join("src/compat/rust-host.mjs");
        assert_eq!(
            fs::OpenOptions::new()
                .write(true)
                .open(&node_path)
                .unwrap_err()
                .raw_os_error(),
            Some(32),
            "validated Node sharing denial"
        );
        assert_eq!(
            fs::OpenOptions::new()
                .write(true)
                .open(&worker_path)
                .unwrap_err()
                .raw_os_error(),
            Some(32),
            "validated worker sharing denial"
        );
        let node_handle = authority
            .held_node_handle()
            .expect("missing original Node File association");
        let worker_handle = authority
            .held_worker_handle()
            .expect("missing original worker File association");
        let node_id = checked_held_file_identity(node_handle);
        let worker_id = checked_held_file_identity(worker_handle);
        let node_observed = fs::File::open(&node_path).unwrap();
        let worker_observed = fs::File::open(&worker_path).unwrap();
        assert_eq!(
            checked_held_file_identity(node_observed.as_raw_handle() as usize),
            node_id
        );
        assert_eq!(
            checked_held_file_identity(worker_observed.as_raw_handle() as usize),
            worker_id
        );
        let pending = super::pending_broker::PendingBroker::begin(profile.clone(), authority);
        assert_eq!(Arc::as_ptr(pending.profile()), profile_ptr);
        assert_eq!(
            Arc::as_ptr(pending.package_authority().package()),
            package_ptr
        );
        assert!(pending.package_authority().held_helper_handle() == Some(helper));
        assert!(pending.package_authority().held_node_handle() == Some(node_handle));
        assert!(pending.package_authority().held_worker_handle() == Some(worker_handle));
        assert_eq!(checked_held_file_identity(helper), helper_id);
        assert_eq!(checked_held_file_identity(node_handle), node_id);
        assert_eq!(checked_held_file_identity(worker_handle), worker_id);
        drop(node_observed);
        drop(worker_observed);
        drop(profile);
        drop(pending);
        assert!(
            profile_weak.upgrade().is_some() && package_weak.upgrade().is_some(),
            "unknown pending owner retains original Arcs"
        );
        assert!(
            PilotProfile::open(&f.0, &f.data()).is_err(),
            "original profile OS lock retained"
        );
        assert_eq!(
            fs::OpenOptions::new()
                .write(true)
                .open(&node_path)
                .unwrap_err()
                .raw_os_error(),
            Some(32)
        );
        assert_eq!(
            fs::OpenOptions::new()
                .write(true)
                .open(&worker_path)
                .unwrap_err()
                .raw_os_error(),
            Some(32)
        );
        assert_eq!(checked_held_file_identity(node_handle), node_id);
        assert_eq!(checked_held_file_identity(worker_handle), worker_id);
        return;
    }

    if mode == "broker-pipe-peer" {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateNamedPipeW(
                name: *const u16,
                open: u32,
                mode: u32,
                max: u32,
                out_size: u32,
                in_size: u32,
                timeout: u32,
                attrs: *mut c_void,
            ) -> *mut c_void;
            fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
            fn GetNamedPipeClientProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
            fn ReadFile(
                file: *mut c_void,
                buffer: *mut c_void,
                count: u32,
                read: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
            fn WriteFile(
                file: *mut c_void,
                buffer: *const c_void,
                count: u32,
                written: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
        }
        struct Pipe(*mut c_void);
        impl Drop for Pipe {
            fn drop(&mut self) {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let name = format!(
            "musebench-peer-test-{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let path: Vec<u16> = std::ffi::OsStr::new(&format!(r"\\.\pipe\{}", name))
            .encode_wide()
            .chain([0])
            .collect();
        // Test-only nonblocking pipe permits bounded polling. No secret, production
        // ACL assertion or overlapped-cancellation conclusion comes from this test.
        let pipe = Pipe(unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                0x00080003,
                0x00000009,
                1,
                4096,
                4096,
                0,
                std::ptr::null_mut(),
            )
        });
        assert_ne!(
            pipe.0 as isize,
            -1,
            "CreateNamedPipeW: {}",
            std::io::Error::last_os_error()
        );
        let exe = required_path("MUSEBENCH_LG_BROKER_PEER");
        let digest =
            std::env::var("MUSEBENCH_LG_BROKER_PEER_SHA256").expect("peer fixture digest required");
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&exe).unwrap())),
            digest
        );
        let mut child = Command::new(&exe)
            .arg(&name)
            .arg(std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let ok = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) };
            if ok != 0 {
                break;
            }
            let e = std::io::Error::last_os_error().raw_os_error();
            if e == Some(535) {
                break;
            } // client connected between create and connect
            assert_eq!(e, Some(536), "unexpected nonblocking connect result");
            assert!(
                child.try_wait().unwrap().is_none(),
                "peer exited before connect"
            );
            assert!(Instant::now() < deadline, "peer connect deadline");
            thread::sleep(Duration::from_millis(10));
        }
        let mut pid = 0u32;
        assert_ne!(
            unsafe { GetNamedPipeClientProcessId(pipe.0, &mut pid) },
            0,
            "GetNamedPipeClientProcessId"
        );
        assert_eq!(
            pid,
            child.id(),
            "pipe client must be original retained child"
        );
        assert_ne!(
            pid,
            std::process::id(),
            "actual mismatch is rejected before reading"
        );
        assert_eq!(
            unsafe { WaitForSingleObject(child.as_raw_handle(), 0) },
            258,
            "original peer remains live during check"
        );
        let mut byte = 0u8;
        let mut count = 0u32;
        loop {
            let ok = unsafe {
                ReadFile(
                    pipe.0,
                    (&mut byte as *mut u8).cast(),
                    1,
                    &mut count,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 && count == 1 {
                break;
            }
            let e = std::io::Error::last_os_error().raw_os_error();
            assert!(ok != 0 || e == Some(232), "peer read failed: {e:?}");
            assert!(
                child.try_wait().unwrap().is_none(),
                "peer exited before byte"
            );
            assert!(Instant::now() < deadline, "peer read deadline");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(byte, 0x42);
        let ack = 0x41u8;
        let mut written = 0;
        assert_ne!(
            unsafe {
                WriteFile(
                    pipe.0,
                    (&ack as *const u8).cast(),
                    1,
                    &mut written,
                    std::ptr::null_mut(),
                )
            },
            0,
            "peer ack"
        );
        assert_eq!(written, 1);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "peer status {status}");
                break;
            }
            assert!(Instant::now() < deadline, "peer exit deadline");
            thread::sleep(Duration::from_millis(10));
        }
        return;
    }

    if mode.starts_with("broker-job-death-") {
        use std::os::windows::ffi::OsStrExt;
        #[repr(C)]
        struct StartupInfo {
            cb: u32,
            reserved: *mut u16,
            desktop: *mut u16,
            title: *mut u16,
            x: u32,
            y: u32,
            x_size: u32,
            y_size: u32,
            x_chars: u32,
            y_chars: u32,
            fill: u32,
            flags: u32,
            show: u16,
            reserved_count: u16,
            reserved_bytes: *mut u8,
            stdin: *mut c_void,
            stdout: *mut c_void,
            stderr: *mut c_void,
        }
        #[repr(C)]
        struct StartupInfoEx {
            startup: StartupInfo,
            attributes: *mut c_void,
        }
        #[repr(C)]
        struct ProcessInfo {
            process: *mut c_void,
            thread: *mut c_void,
            pid: u32,
            tid: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn InitializeProcThreadAttributeList(
                list: *mut c_void,
                count: u32,
                flags: u32,
                size: *mut usize,
            ) -> i32;
            fn UpdateProcThreadAttribute(
                list: *mut c_void,
                flags: u32,
                attribute: usize,
                value: *mut c_void,
                size: usize,
                previous: *mut c_void,
                returned: *mut usize,
            ) -> i32;
            fn DeleteProcThreadAttributeList(list: *mut c_void);
            fn CreateProcessW(
                app: *const u16,
                cmd: *mut u16,
                pa: *mut c_void,
                ta: *mut c_void,
                inherit: i32,
                flags: u32,
                env: *mut c_void,
                cwd: *const u16,
                startup: *mut StartupInfo,
                info: *mut ProcessInfo,
            ) -> i32;
            fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
            fn ResumeThread(thread: *mut c_void) -> u32;
        }
        let inner = OwnerJob::new(); // sole, non-inheritable inner Job handle
        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
        assert!(size > 0);
        let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let attrs = storage.as_mut_ptr().cast::<c_void>();
        assert_ne!(
            unsafe { InitializeProcThreadAttributeList(attrs, 1, 0, &mut size) },
            0
        );
        struct Attributes(*mut c_void);
        impl Drop for Attributes {
            fn drop(&mut self) {
                unsafe { DeleteProcThreadAttributeList(self.0) }
            }
        }
        let _attrs = Attributes(attrs);
        let mut job_handle = inner.0;
        assert_ne!(
            unsafe {
                UpdateProcThreadAttribute(
                    attrs,
                    0,
                    0x0002000d,
                    (&mut job_handle as *mut *mut c_void).cast(),
                    std::mem::size_of::<*mut c_void>(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            0,
            "JOB_LIST: {}",
            std::io::Error::last_os_error()
        );
        let node = required_path("MUSEBENCH_LG_NODE");
        let app = normal_path(&node);
        let cwd = normal_path(&f.0);
        let app_w: Vec<u16> = std::ffi::OsStr::new(&app)
            .encode_wide()
            .chain([0])
            .collect();
        let cwd_w: Vec<u16> = std::ffi::OsStr::new(&cwd)
            .encode_wide()
            .chain([0])
            .collect();
        let marker = f.0.join("broker-job-ran");
        let mut cmd:Vec<u16>=format!("\"{}\" -e \"require('node:fs').writeFileSync(process.argv[1],'ran');for(;;){{}}\" \"{}\"",app,normal_path(&marker)).encode_utf16().chain([0]).collect();
        let mut startup: StartupInfoEx = unsafe { std::mem::zeroed() };
        startup.startup.cb = std::mem::size_of::<StartupInfoEx>() as u32;
        startup.attributes = attrs;
        let mut info: ProcessInfo = unsafe { std::mem::zeroed() };
        assert_ne!(
            unsafe {
                CreateProcessW(
                    app_w.as_ptr(),
                    cmd.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                    0x08080004,
                    std::ptr::null_mut(),
                    cwd_w.as_ptr(),
                    &mut startup.startup,
                    &mut info,
                )
            },
            0,
            "FALSE + JOB_LIST CreateProcessW: {}",
            std::io::Error::last_os_error()
        );
        struct Handles(*mut c_void, *mut c_void);
        impl Drop for Handles {
            fn drop(&mut self) {
                unsafe {
                    CloseHandle(self.1);
                    CloseHandle(self.0);
                }
            }
        }
        let child = Handles(info.process, info.thread);
        assert_eq!(unsafe { GetProcessId(child.0) }, info.pid);
        let mut in_job = 0;
        assert_ne!(unsafe { IsProcessInJob(child.0, inner.0, &mut in_job) }, 0);
        assert_ne!(
            in_job, 0,
            "broker must be in exact intended Job before resume"
        );
        assert!(
            !marker.exists(),
            "broker executed before membership verification"
        );
        let (mut created, mut exited, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        assert_ne!(
            unsafe { GetProcessTimes(child.0, &mut created, &mut exited, &mut kernel, &mut user) },
            0
        );
        if mode == "broker-job-death-running" {
            assert_eq!(unsafe { ResumeThread(child.1) }, 1);
            let deadline = Instant::now() + Duration::from_secs(8);
            while !marker.exists() {
                assert!(Instant::now() < deadline, "broker marker deadline");
                thread::sleep(Duration::from_millis(10));
            }
        }
        fs::write(
            f.0.join("broker-job-ready.tmp"),
            format!("{} {}", info.pid, created),
        )
        .unwrap();
        fs::rename(
            f.0.join("broker-job-ready.tmp"),
            f.0.join("broker-job-ready"),
        )
        .unwrap();
        // Keep the sole inner Job handle open until the outer supervisor kills
        // this disposable parent. No cleanup path or second Job handle is used.
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        panic!("outer supervisor did not terminate parent; fixture retained");
    }

    if mode.starts_with("dos-suspended-") {
        use std::{
            ffi::{c_void, OsString},
            os::windows::{
                ffi::{OsStrExt, OsStringExt},
                fs::OpenOptionsExt,
            },
        };
        #[repr(C)]
        struct StartupInfo {
            cb: u32,
            reserved: *mut u16,
            desktop: *mut u16,
            title: *mut u16,
            x: u32,
            y: u32,
            x_size: u32,
            y_size: u32,
            x_chars: u32,
            y_chars: u32,
            fill: u32,
            flags: u32,
            show: u16,
            reserved_count: u16,
            reserved_bytes: *mut u8,
            stdin: *mut c_void,
            stdout: *mut c_void,
            stderr: *mut c_void,
        }
        #[repr(C)]
        struct ProcessInfo {
            process: *mut c_void,
            thread: *mut c_void,
            pid: u32,
            tid: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateProcessW(
                app: *const u16,
                cmd: *mut u16,
                pa: *mut c_void,
                ta: *mut c_void,
                inherit: i32,
                flags: u32,
                env: *mut c_void,
                cwd: *const u16,
                startup: *mut StartupInfo,
                info: *mut ProcessInfo,
            ) -> i32;
            fn ResumeThread(thread: *mut c_void) -> u32;
            fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
            fn GetExitCodeProcess(process: *mut c_void, code: *mut u32) -> i32;
            fn GetFinalPathNameByHandleW(
                file: *mut c_void,
                output: *mut u16,
                length: u32,
                flags: u32,
            ) -> u32;
            fn GetFileInformationByHandle(file: *mut c_void, info: *mut u32) -> i32;
            fn CompareStringOrdinal(
                a: *const u16,
                alen: i32,
                b: *const u16,
                blen: i32,
                ignore: i32,
            ) -> i32;
        }
        struct RawChild {
            process: *mut c_void,
            thread: *mut c_void,
            done: bool,
        }
        impl Drop for RawChild {
            fn drop(&mut self) {
                unsafe {
                    if !self.done {
                        TerminateProcess(self.process, 125);
                        WaitForSingleObject(self.process, 5000);
                    }
                    CloseHandle(self.thread);
                    CloseHandle(self.process);
                }
            }
        }
        fn native_file(file: &fs::File) -> Vec<u16> {
            let mut name = vec![0u16; 32768];
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    file.as_raw_handle(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                    2,
                )
            } as usize;
            assert!(n > 0 && n < name.len());
            name.truncate(n);
            name
        }
        let node = required_path("MUSEBENCH_LG_NODE");
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&node).unwrap())),
            "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b"
        );
        let expected = f.0.join("image-a.exe");
        let wrong = f.0.join("image-b.exe");
        fs::copy(&node, &expected).unwrap();
        fs::copy(&node, &wrong).unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&expected)
            .unwrap();
        let wrong_held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&wrong)
            .unwrap();
        let expected_native = native_file(&held);
        let exe = if mode == "dos-suspended-wrong" {
            &wrong
        } else {
            &expected
        };
        let marker = f.0.join("suspended-ran");
        let app = normal_path(exe);
        let cwd = normal_path(&f.0);
        let app_w: Vec<u16> = std::ffi::OsStr::new(&app)
            .encode_wide()
            .chain([0])
            .collect();
        let cwd_w: Vec<u16> = std::ffi::OsStr::new(&cwd)
            .encode_wide()
            .chain([0])
            .collect();
        let mut cmd:Vec<u16>=format!("\"{}\" -e \"require('node:fs').writeFileSync(process.argv[1],'ran');setTimeout(()=>process.exit(0),3000)\" \"{}\"",app,normal_path(&marker)).encode_utf16().chain([0]).collect();
        let mut startup: StartupInfo = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<StartupInfo>() as u32;
        let mut info: ProcessInfo = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                app_w.as_ptr(),
                cmd.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                0x08000004,
                std::ptr::null_mut(),
                cwd_w.as_ptr(),
                &mut startup,
                &mut info,
            )
        };
        assert_ne!(
            ok,
            0,
            "CreateProcessW suspended: {}",
            std::io::Error::last_os_error()
        );
        let mut child = RawChild {
            process: info.process,
            thread: info.thread,
            done: false,
        };
        assert_eq!(unsafe { GetProcessId(child.process) }, info.pid);
        assert_eq!(unsafe { WaitForSingleObject(child.process, 0) }, 258);
        let (mut created, mut exited, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        assert_ne!(
            unsafe {
                GetProcessTimes(
                    child.process,
                    &mut created,
                    &mut exited,
                    &mut kernel,
                    &mut user,
                )
            },
            0
        );
        assert_ne!(created, 0);
        let mut native = vec![0u16; 32768];
        let mut len = native.len() as u32;
        assert_ne!(
            unsafe { QueryFullProcessImageNameW(child.process, 1, native.as_mut_ptr(), &mut len) },
            0
        );
        native.truncate(len as usize);
        let names_match = unsafe {
            CompareStringOrdinal(
                native.as_ptr(),
                native.len() as i32,
                expected_native.as_ptr(),
                expected_native.len() as i32,
                1,
            )
        } == 2;
        let actual_file = if mode == "dos-suspended-wrong" {
            &wrong_held
        } else {
            &held
        };
        let mut dos_image = vec![0u16; 32768];
        let mut dos_len = dos_image.len() as u32;
        assert_ne!(
            unsafe {
                QueryFullProcessImageNameW(child.process, 0, dos_image.as_mut_ptr(), &mut dos_len)
            },
            0
        );
        let queried_image =
            fs::File::open(OsString::from_wide(&dos_image[..dos_len as usize])).unwrap();
        let (mut expected_info, mut actual_info, mut queried_info) =
            ([0u32; 13], [0u32; 13], [0u32; 13]);
        assert_ne!(
            unsafe { GetFileInformationByHandle(held.as_raw_handle(), expected_info.as_mut_ptr()) },
            0
        );
        assert_ne!(
            unsafe {
                GetFileInformationByHandle(actual_file.as_raw_handle(), actual_info.as_mut_ptr())
            },
            0
        );
        assert_ne!(
            unsafe {
                GetFileInformationByHandle(queried_image.as_raw_handle(), queried_info.as_mut_ptr())
            },
            0
        );
        assert_eq!(
            (queried_info[7], queried_info[11], queried_info[12]),
            (actual_info[7], actual_info[11], actual_info[12]),
            "queried image must match separately held actual file"
        );
        let ids_match = (expected_info[7], expected_info[11], expected_info[12])
            == (actual_info[7], actual_info[11], actual_info[12]);
        assert_eq!(
            (names_match, ids_match),
            if mode == "dos-suspended-wrong" {
                (false, false)
            } else {
                (true, true)
            }
        );
        assert!(
            !marker.exists(),
            "no marker before supervisor verifies the suspended process"
        );
        fs::write(
            f.0.join("suspended-identity.tmp"),
            format!("{} {}", info.pid, created),
        )
        .unwrap();
        fs::rename(
            f.0.join("suspended-identity.tmp"),
            f.0.join("suspended-identity.txt"),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !f.0.join("suspended-verified").exists() {
            assert_eq!(unsafe { WaitForSingleObject(child.process, 0) }, 258);
            assert!(!marker.exists(), "payload must not run while suspended");
            assert!(Instant::now() < deadline, "supervisor observation deadline");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!marker.exists());
        if mode == "dos-suspended-wrong" {
            assert_ne!(
                unsafe { TerminateProcess(child.process, 125) },
                0,
                "terminate mismatched suspended process"
            );
            assert_eq!(unsafe { WaitForSingleObject(child.process, 5000) }, 0);
            assert!(!marker.exists(), "wrong image must never be resumed");
            eprintln!("suspended mismatch: exact process terminated without resume");
        } else {
            assert_eq!(
                unsafe { ResumeThread(child.thread) },
                1,
                "first resume prior count"
            );
            let deadline = Instant::now() + Duration::from_secs(8);
            while fs::read(&marker).ok().as_deref() != Some(b"ran") {
                assert_eq!(unsafe { WaitForSingleObject(child.process, 0) }, 258);
                assert!(Instant::now() < deadline, "resumed payload marker deadline");
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(fs::read(&marker).unwrap(), b"ran");
            if mode == "dos-suspended-early" {
                assert_eq!(
                    unsafe { ResumeThread(child.thread) },
                    0,
                    "already-resumed count must be zero"
                );
                eprintln!("unexpected prior count zero: prior execution unknown, marker proves it may have run");
            }
            assert_eq!(unsafe { WaitForSingleObject(child.process, 8000) }, 0);
            let mut code = 999u32;
            assert_ne!(unsafe { GetExitCodeProcess(child.process, &mut code) }, 0);
            assert_eq!(code, 0);
        }
        child.done = true;
        return;
    }
    if mode == "guid-helper" {
        use std::{
            ffi::{c_void, OsString},
            os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFinalPathNameByHandleW(
                file: *mut c_void,
                output: *mut u16,
                length: u32,
                flags: u32,
            ) -> u32;
            fn GetFileInformationByHandle(file: *mut c_void, info: *mut u32) -> i32;
        }
        struct Guard(Child);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let selected = f.launch(); // verifies the root-supplied exact helper hash
        let copy = f.0.join("guid-helper.exe");
        fs::copy(&selected.helper_exe, &copy).unwrap();
        assert_eq!(
            fs::read(&copy).unwrap(),
            fs::read(&selected.helper_exe).unwrap()
        );
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&copy)
            .unwrap();
        assert!(fs::OpenOptions::new()
            .write(true)
            .share_mode(7)
            .open(&copy)
            .is_err());
        assert!(fs::rename(&copy, f.0.join("replacement.exe")).is_err());
        let mut buffer = vec![0u16; 32768];
        let length = unsafe {
            GetFinalPathNameByHandleW(
                held.as_raw_handle(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                1,
            )
        } as usize;
        assert!(length > 0 && length < buffer.len());
        let guid = PathBuf::from(OsString::from_wide(&buffer[..length]));
        assert!(
            guid.to_string_lossy().starts_with(r"\\?\Volume{"),
            "held handle must yield volume GUID path"
        );
        // Positive control uses the same retained file, arguments, stdio and
        // normalized cwd, changing only the application path representation.
        let control = Command::new(normal_path(&copy))
            .args([
                "--duplex",
                "--root-handle-v1",
                "--timeout-ms",
                "12000",
                "--run",
            ])
            .arg(normal_path(&selected.node_exe))
            .arg(normal_path(&f.0))
            .arg("--")
            .args(["-e", "setInterval(()=>{},1000)"])
            .current_dir(normal_path(&f.0))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .spawn()
            .expect("ordinary-path control spawn");
        let mut control = Guard(control);
        assert!(
            control.0.try_wait().unwrap().is_none(),
            "ordinary-path control must be live"
        );
        let control_identity = child_identity(&control.0);
        assert_eq!(
            fs::canonicalize(&control_identity.2).unwrap(),
            fs::canonicalize(&copy).unwrap()
        );
        control
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"{\"action\":\"stop\"}\n")
            .unwrap();
        let control_deadline = Instant::now() + Duration::from_secs(8);
        let control_status = loop {
            if let Some(status) = control.0.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < control_deadline,
                "ordinary-path control did not stop"
            );
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            control_status.code(),
            Some(130),
            "ordinary-path control stop"
        );
        eprintln!("GUID path diagnostic: ordinary-path control succeeded; normalized cwd set");
        // Direct Win32 probe bypasses Rust Command's application-path conversion.
        // Both cases use the same held image, fixed no-argument invocation,
        // explicit normalized cwd and flags. Suspended creation allows identity
        // observation before invalid-argument helper exit; it launches no root.
        #[repr(C)]
        struct StartupInfo {
            cb: u32,
            reserved: *mut u16,
            desktop: *mut u16,
            title: *mut u16,
            x: u32,
            y: u32,
            x_size: u32,
            y_size: u32,
            x_chars: u32,
            y_chars: u32,
            fill: u32,
            flags: u32,
            show: u16,
            reserved_count: u16,
            reserved_bytes: *mut u8,
            stdin: *mut c_void,
            stdout: *mut c_void,
            stderr: *mut c_void,
        }
        #[repr(C)]
        struct ProcessInfo {
            process: *mut c_void,
            thread: *mut c_void,
            pid: u32,
            tid: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateProcessW(
                app: *const u16,
                cmd: *mut u16,
                process_attrs: *mut c_void,
                thread_attrs: *mut c_void,
                inherit: i32,
                flags: u32,
                env: *mut c_void,
                cwd: *const u16,
                startup: *mut StartupInfo,
                result: *mut ProcessInfo,
            ) -> i32;
            fn ResumeThread(thread: *mut c_void) -> u32;
            fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
        }
        struct RawChild {
            process: *mut c_void,
            thread: *mut c_void,
            finished: bool,
        }
        impl Drop for RawChild {
            fn drop(&mut self) {
                unsafe {
                    if !self.finished {
                        TerminateProcess(self.process, 125);
                        WaitForSingleObject(self.process, 5000);
                    }
                    CloseHandle(self.thread);
                    CloseHandle(self.process);
                }
            }
        }
        fn direct(app: &Path, cwd: &Path, held: &fs::File) -> std::io::Result<()> {
            use std::os::windows::ffi::OsStrExt;
            let application: Vec<u16> = app.as_os_str().encode_wide().chain([0]).collect();
            let mut command: Vec<u16> = format!("\"{}\"", app.display())
                .encode_utf16()
                .chain([0])
                .collect();
            let directory: Vec<u16> = cwd.as_os_str().encode_wide().chain([0]).collect();
            let mut startup: StartupInfo = unsafe { std::mem::zeroed() };
            startup.cb = std::mem::size_of::<StartupInfo>() as u32;
            let mut info: ProcessInfo = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                CreateProcessW(
                    application.as_ptr(),
                    command.as_mut_ptr(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                    0x08000004,
                    std::ptr::null_mut(),
                    directory.as_ptr(),
                    &mut startup,
                    &mut info,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut child = RawChild {
                process: info.process,
                thread: info.thread,
                finished: false,
            };
            assert_eq!(unsafe { GetProcessId(child.process) }, info.pid);
            assert_eq!(
                unsafe { WaitForSingleObject(child.process, 0) },
                258,
                "direct helper must be live and suspended"
            );
            let mut image = [0u16; 32768];
            let mut length = image.len() as u32;
            assert_ne!(
                unsafe {
                    QueryFullProcessImageNameW(child.process, 0, image.as_mut_ptr(), &mut length)
                },
                0
            );
            let image = fs::File::open(OsString::from_wide(&image[..length as usize])).unwrap();
            let (mut a, mut b) = ([0u32; 13], [0u32; 13]);
            assert_ne!(
                unsafe { GetFileInformationByHandle(held.as_raw_handle(), a.as_mut_ptr()) },
                0
            );
            assert_ne!(
                unsafe { GetFileInformationByHandle(image.as_raw_handle(), b.as_mut_ptr()) },
                0
            );
            assert_eq!(
                (a[7], a[11], a[12]),
                (b[7], b[11], b[12]),
                "direct process image consistency"
            );
            assert_eq!(unsafe { ResumeThread(child.thread) }, 1);
            assert_eq!(
                unsafe { WaitForSingleObject(child.process, 5000) },
                0,
                "direct helper must exit naturally"
            );
            child.finished = true;
            Ok(())
        }
        let cwd = PathBuf::from(normal_path(&f.0));
        let ordinary = PathBuf::from(normal_path(&copy));
        direct(&ordinary, &cwd, &held).expect("direct ordinary-path control");
        eprintln!("direct CreateProcessW ordinary control succeeded");
        let application = match direct(&guid, &cwd, &held) {
            Ok(()) => guid,
            // CreateProcessW rejects volume-GUID application names on some
            // versions of Windows. Resolve the exact GUID file back to its
            // DOS name. Keep the original no-delete/no-write handle and
            // verify the suspended control and actual Job member by file ID.
            Err(error) if error.raw_os_error() == Some(87) => {
                let alias = fs::File::open(&guid).expect("open volume-GUID alias");
                let n = unsafe {
                    GetFinalPathNameByHandleW(alias.as_raw_handle(), buffer.as_mut_ptr(), buffer.len() as u32, 0)
                } as usize;
                assert!(n > 0 && n < buffer.len());
                let resolved = PathBuf::from(OsString::from_wide(&buffer[..n]));
                assert_eq!(fs::canonicalize(&resolved).unwrap(), fs::canonicalize(&copy).unwrap());
                let dos = PathBuf::from(normal_path(&resolved));
                direct(&dos, &cwd, &held).expect("direct held GUID alias via DOS name");
                dos
            }
            Err(error) => panic!("unexpected GUID application failure: {error}"),
        };
        let child = Command::new(&application)
            .args([
                "--duplex",
                "--root-handle-v1",
                "--timeout-ms",
                "12000",
                "--run",
            ])
            .arg(normal_path(&selected.node_exe))
            .arg(normal_path(&f.0))
            .arg("--")
            .args(["-e", "setInterval(()=>{},1000)"])
            .current_dir(normal_path(&f.0))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .spawn()
            .unwrap_or_else(|error| {
                panic!(
                    "GUID-path spawn failed after ordinary-path control: {error}; raw={:?}",
                    error.raw_os_error()
                )
            });
        let mut child = Guard(child);
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "actual GUID helper must be live"
        );
        let identity = child_identity(&child.0);
        let image = fs::File::open(&identity.2).unwrap();
        let (mut a, mut b) = ([0u32; 13], [0u32; 13]);
        assert_ne!(
            unsafe { GetFileInformationByHandle(held.as_raw_handle(), a.as_mut_ptr()) },
            0
        );
        assert_ne!(
            unsafe { GetFileInformationByHandle(image.as_raw_handle(), b.as_mut_ptr()) },
            0
        );
        assert_eq!(
            (a[7], a[11], a[12]),
            (b[7], b[11], b[12]),
            "launched image consistency with held helper file"
        );
        fs::write(
            f.0.join("guid-helper-identity.tmp"),
            format!("{} {}", identity.0, identity.1),
        )
        .unwrap();
        fs::rename(
            f.0.join("guid-helper-identity.tmp"),
            f.0.join("guid-helper-identity.txt"),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !f.0.join("guid-helper-verified").exists() {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "helper exited before Job identity observation"
            );
            assert!(
                Instant::now() < deadline,
                "GUID helper supervisor observation timed out"
            );
            thread::sleep(Duration::from_millis(10));
        }
        child
            .0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"{\"action\":\"stop\"}\n")
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "GUID helper did not stop");
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(130));
        return;
    }
    let profile = f.profile();
    let weak = Arc::downgrade(&profile);
    let original = Arc::as_ptr(&profile);
    let mut launch = f.launch();
    if mode.starts_with("package-") {
        use crate::artifact::{test_mint_packaged_authority, tests::owner_launch_fixture};
        let node = required_path("MUSEBENCH_LG_NODE");
        let (validation, root) = owner_launch_fixture("packaged", &node, INERT_HOST.as_bytes());
        let authority = test_mint_packaged_authority(validation)
            .expect("missing Packaged-only branch authority");
        let original_package = Arc::as_ptr(authority.package());
        let original_helper = authority
            .held_helper_identity()
            .expect("original retained helper identity unavailable");
        let original_handle = authority
            .held_helper_handle()
            .expect("original retained helper handle unavailable");
        assert_eq!(checked_held_file_identity(original_handle), original_helper);
        let package_weak = Arc::downgrade(authority.package());
        let helper = root.join("native/bin/MuseBenchJob.exe");
        assert!(
            fs::OpenOptions::new().write(true).open(&helper).is_err(),
            "original package helper lock held"
        );
        if mode == "package-rewrap" {
            drop(authority);
            for variant in ["inspect", "inspect-rewrapped", "direct-rewrapped"] {
                let (value, _) = owner_launch_fixture(variant, &node, INERT_HOST.as_bytes());
                assert!(
                    test_mint_packaged_authority(value).is_err(),
                    "unmarked {variant} must be refused"
                );
            }
            let development_fixture = Fixture::new();
            eprintln!(
                "development rejection fixture preserved: {}",
                development_fixture.0.display()
            );
            let development =
                Arc::try_unwrap(development_fixture.profile()).expect("unique development profile");
            assert!(
                test_mint_packaged_authority(crate::artifact::LaunchValidation::Development(
                    development
                ))
                .is_err()
            );
            assert_eq!(
                helper_spawn_calls(),
                0,
                "unmarked validation must not spawn"
            );
            assert!(!f.record().exists());
            return;
        }
        launch.node_exe = root.join("runtime/node.exe");
        launch.helper_exe = helper.clone();
        launch.working_dir = root.clone();
        launch.host_script = root.join("src/compat/rust-host.mjs");
        if mode == "package-wrong" {
            let (other, _) = owner_launch_fixture("packaged", &node, INERT_HOST.as_bytes());
            let other = test_mint_packaged_authority(other).expect("second package authority");
            let result =
                OwnedHost::launch_packaged_identity_for_test(profile.clone(), launch, other);
            assert!(matches!(result, Err(ProcessError::Rejected)));
            assert_eq!(helper_spawn_calls(), 0, "different package must not spawn");
            assert!(!f.record().exists());
            return;
        }
        if mode == "package-unjoined" {
            let fault = FaultScope::new(Fault::WriterUnjoined);
            let result =
                OwnedHost::launch_packaged_identity_for_test(profile.clone(), launch, authority);
            assert!(fault.consumed(), "actual writer stall must be reached");
            assert!(matches!(result, Err(ProcessError::CleanupUnknown)));
            assert_eq!(
                helper_spawn_calls(),
                1,
                "unjoined case must own the actual helper"
            );
            let helper_handle = LEAKED_HELPER.load(Ordering::Acquire) as *mut c_void;
            let worker_handle = LEAKED_WRITER.load(Ordering::Acquire) as *mut c_void;
            assert!(!helper_handle.is_null() && !worker_handle.is_null());
            assert_ne!(unsafe { GetProcessId(helper_handle) }, 0);
            assert_eq!(unsafe { WaitForSingleObject(worker_handle, 0) }, 258);
            drop(result);
            drop(profile);
            let retained = package_weak
                .upgrade()
                .expect("unknown cleanup must retain original package Arc");
            assert_eq!(Arc::as_ptr(&retained), original_package);
            assert!(
                fs::OpenOptions::new().write(true).open(&helper).is_err(),
                "original package helper lock remains held"
            );
            assert_eq!(
                unknown_held_package_identity(),
                Some(original_helper),
                "unknown owner retains exact original helper file identity"
            );
            assert!(
                unknown_held_package_handle() == Some(original_handle),
                "unknown owner must retain original handle"
            );
            assert_eq!(checked_held_file_identity(original_handle), original_helper);
            assert!(
                weak.upgrade().is_some(),
                "original profile lease remains held"
            );
            assert!(
                PilotProfile::open(&f.0, &f.data()).is_err(),
                "original profile OS lock remains held"
            );
            assert!(
                f.record().exists(),
                "owner record remains after unknown cleanup"
            );
            WRITER_RELEASE.store(true, Ordering::Release);
            return;
        }
        let mut host =
            OwnedHost::launch_packaged_identity_for_test(profile.clone(), launch, authority)
                .expect("actual Packaged-only identity launch");
        assert_eq!(
            host.test_packaged_helper_identity(),
            Some(original_helper),
            "live owner retains exact original helper file identity"
        );
        assert!(
            host.test_packaged_helper_handle() == Some(original_handle),
            "live owner must retain original handle"
        );
        assert_eq!(checked_held_file_identity(original_handle), original_helper);
        let retained = package_weak
            .upgrade()
            .expect("live host owns original package Arc");
        assert_eq!(Arc::as_ptr(&retained), original_package);
        drop(retained);
        assert_eq!(helper_spawn_calls(), 1);
        request(&mut host, "hello");
        request(&mut host, "shutdown");
        let receipt = host.confirm_normal_exit(Duration::from_secs(8)).unwrap();
        assert_eq!(receipt.active_processes, 0);
        assert_eq!(receipt.root_exit, Some(0));
        assert_eq!(receipt.helper_exit, 0);
        drop(host);
        drop(profile);
        assert!(
            package_weak.upgrade().is_none(),
            "normal cleanup releases exact package Arc"
        );
        assert!(
            fs::OpenOptions::new().write(true).open(&helper).is_ok(),
            "helper lock released after cleanup"
        );
        return;
    }
    if mode == "slot-lifetime" {
        use std::io::{BufRead, BufReader};
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        struct Gate(PathBuf);
        impl Drop for Gate {
            fn drop(&mut self) {
                if let Ok(mut file) = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&self.0)
                {
                    let _ = file.write_all(b"release");
                }
            }
        }
        fn duplicate(helper: &Child, source: u64) -> std::io::Result<OwnedHandle> {
            let mut target = std::ptr::null_mut();
            // SAFETY: source value belongs to this retained exact helper Child.
            let ok = unsafe {
                DuplicateHandle(
                    helper.as_raw_handle(),
                    source as usize as *mut c_void,
                    GetCurrentProcess(),
                    &mut target,
                    0x00101000,
                    0,
                    0,
                )
            };
            if ok == 0 || target.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: successful DuplicateHandle produced an owned handle.
            Ok(unsafe { OwnedHandle::from_raw_handle(target) })
        }
        fn process_identity(handle: &OwnedHandle) -> (u32, u64) {
            let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
            let raw = handle.as_raw_handle();
            // SAFETY: caller retains handle while these queries run.
            let pid = unsafe { GetProcessId(raw) };
            assert_ne!(
                unsafe { GetProcessTimes(raw, &mut created, &mut exited, &mut kernel, &mut user) },
                0
            );
            assert_ne!(pid, 0);
            assert_ne!(created, 0);
            (pid, created)
        }
        // Observe the real managed Dispose point with an explicitly selected
        // fixture executable. The production helper contains no test gates.
        let slot_helper = required_path("MUSEBENCH_LG_ENTRY_BINARY");
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(&slot_helper).unwrap())),
            std::env::var("MUSEBENCH_LG_ENTRY_SHA256").expect("pinned disposal probe digest")
        );
        fs::write(f.0.join("observe-slot-dispose"), b"enabled").unwrap();
        let mut helper = Command::new(&slot_helper)
            .args([
                "--duplex",
                "--root-handle-v1",
                "--timeout-ms",
                "10000",
                "--run",
            ])
            .arg(normal_path(&launch.node_exe))
            .arg(normal_path(&launch.working_dir))
            .arg("--")
            .args(["-e", "setInterval(()=>{},1000)"])
            .env("MUSEBENCH_SLOT_TEST_ROOT", normal_path(&f.0))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        let mut input = helper.stdin.take().unwrap();
        let mut output = BufReader::new(helper.stdout.take().unwrap());
        let challenge = "a".repeat(64);
        writeln!(
            input,
            "{{\"action\":\"rootIdentityBegin\",\"version\":1,\"challenge\":\"{challenge}\"}}"
        )
        .unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "missing real helper Offer"
        );
        let offer: Value = serde_json::from_str(&line).unwrap();
        if offer["kind"] == "error" {
            // The pinned helper emits fixed operation/errors here; the fixture
            // has no credentials or provider state. Bound output and never log
            // a full wire frame, the challenge, or any offered handle value.
            let message = offer["message"]
                .as_str()
                .unwrap_or("<missing>")
                .replace(&challenge, "<redacted>");
            let safe: String = message
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
            eprintln!("slot-helper first-frame error: {safe}; win32={:?}; node_abs={} node_exists={} work_abs={} work_exists={} work_verbatim={}",
                offer["win32Error"].as_i64(), launch.node_exe.is_absolute(), launch.node_exe.exists(),
                launch.working_dir.is_absolute(), launch.working_dir.exists(),
                launch.working_dir.to_string_lossy().starts_with(r"\\?\"));
        }
        assert_eq!(offer["kind"], "rootIdentityOffer");
        assert_eq!(offer["challenge"], challenge);
        let pid = offer["pid"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap();
        let source_text = offer["handle"].as_str().unwrap();
        assert!(
            source_text.len() == 16
                && source_text
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
            "canonical helper source slot"
        );
        let source = u64::from_str_radix(source_text, 16).unwrap();
        assert_ne!(source, 0);
        let expected_frame=format!("{{\"kind\":\"rootIdentityOffer\",\"version\":1,\"challenge\":\"{challenge}\",\"pid\":{pid},\"handle\":\"{source_text}\"}}\n");
        assert!(
            line == expected_frame,
            "Offer must be exact canonical original bytes"
        );
        let first = duplicate(&helper, source).expect("duplicate original source slot before stop");
        let expected = process_identity(&first);
        assert_eq!(expected.0, pid);
        let pending = f.0.join("slot-root-identity-pending.txt");
        fs::write(&pending, format!("{} {}", expected.0, expected.1)).unwrap();
        fs::rename(pending, f.0.join("slot-root-identity.txt")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !f.0.join("slot-root-identity-verified").exists() {
            assert!(Instant::now() < deadline, "outer Job identity deadline");
            thread::sleep(Duration::from_millis(10));
        }
        writeln!(input, "{{\"action\":\"stop\"}}").unwrap();
        input.flush().unwrap();
        let mut saw_cleanup = false;
        while !saw_cleanup {
            line.clear();
            assert_ne!(
                output.read_line(&mut line).unwrap(),
                0,
                "missing real cleanup"
            );
            let frame: Value = serde_json::from_str(&line).unwrap();
            if frame["kind"] == "cleanup" {
                assert_eq!(frame["confirmed"], true);
                assert_eq!(frame["activeProcesses"], 0);
                assert_eq!(frame["reason"], "stop");
                saw_cleanup = true;
            }
        }
        let release = Gate(f.0.join("slot-dispose-release"));
        let deadline = Instant::now() + Duration::from_secs(4);
        while !f.0.join("slot-dispose-reached").exists() {
            assert!(
                helper.try_wait().unwrap().is_none(),
                "helper exited before gated disposition"
            );
            assert!(
                Instant::now() < deadline,
                "test-helper Dispose gate unavailable"
            );
            thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: helper retains its original process handle, queried non-destructively.
        assert_eq!(
            unsafe { WaitForSingleObject(helper.as_raw_handle(), 0) },
            258
        );
        assert!(
            !f.0.join("slot-dispose-timeout").exists(),
            "Dispose gate already timed out; inconclusive"
        );
        let second = duplicate(&helper, source);
        // SAFETY: retain and recheck the exact helper after the duplicate call,
        // including failure. A timeout/exit is inconclusive, not the slot RED.
        assert_eq!(
            unsafe { WaitForSingleObject(helper.as_raw_handle(), 0) },
            258,
            "helper exited during duplication; inconclusive"
        );
        drop(release);
        drop(input);
        drop(output);
        let deadline = Instant::now() + Duration::from_secs(8);
        let status = loop {
            if let Some(status) = helper.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "test-helper exit deadline");
            thread::sleep(Duration::from_millis(10));
        };
        // The gate writes timeout before helper exit, so only a post-exit
        // observation can distinguish timeout from a real source-slot failure.
        assert!(
            !f.0.join("slot-dispose-timeout").exists(),
            "Dispose gate timed out; inconclusive"
        );
        assert_eq!(status.code(), Some(130));
        let second = second.expect("same source slot must remain open until helper exit");
        assert_eq!(
            process_identity(&second),
            expected,
            "source slot must still reference exact root object"
        );
        drop(second);
        drop(first);
        drop(profile);
        assert!(weak.upgrade().is_none());
        return;
    }
    if mode == "root-identity-transfer" {
        launch.timeout = Some(Duration::from_secs(20));
        let mut host = OwnedHost::launch_root_identity_fixture_for_test(profile.clone(), launch)
            .expect("actual retained root identity transfer required");
        request(&mut host, "hello");
        let (pid, created) = host
            .retained_root_identity_for_test()
            .expect("retained live identity");
        assert_ne!(pid, 0);
        assert_ne!(created, 0);
        assert_eq!(host.root_pid(), Some(pid));
        assert!(host
            .assert_retained_root_identity_for_test(pid, created)
            .is_ok());
        assert!(host
            .assert_retained_root_identity_for_test(pid ^ 1, created)
            .is_err());
        assert!(host
            .assert_retained_root_identity_for_test(pid, created ^ 1)
            .is_err());
        let pending = f.0.join("root-identity-pending.txt");
        fs::write(&pending, format!("{pid} {created}")).unwrap();
        fs::rename(pending, f.0.join("root-identity-observed.txt")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !f.0.join("root-identity-verified").exists() {
            assert!(Instant::now() < deadline, "supervisor identity deadline");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(host
            .assert_retained_root_identity_for_test(pid, created)
            .is_ok());
        request(&mut host, "shutdown");
        let receipt = host.confirm_normal_exit(Duration::from_secs(8)).unwrap();
        assert_eq!(receipt.reason, "rootExit");
        assert_eq!(receipt.root_exit, Some(0));
        assert_eq!(receipt.active_processes, 0);
        assert!(host
            .assert_retained_root_identity_for_test(pid, created)
            .is_err());
        drop(host);
        drop(profile);
        assert!(weak.upgrade().is_none());
        drop(f.profile());
        assert!(!f.record().exists());
        assert!(!f.data().join(".rust-host-owner.json").exists());
        return;
    }
    if mode == "success" || mode == "stop" {
        let mut host = OwnedHost::launch(profile.clone(), launch).unwrap();
        assert_eq!(
            helper_spawn_calls(),
            1,
            "successful transfer must use actual helper spawn"
        );
        request(&mut host, "hello");
        let receipt = if mode == "success" {
            request(&mut host, "shutdown");
            host.confirm_normal_exit(Duration::from_secs(8)).unwrap()
        } else {
            host.stop().unwrap()
        };
        assert_eq!(
            receipt.root_exit,
            Some(if mode == "success" { 0 } else { 130 })
        );
        assert_eq!(receipt.helper_exit, if mode == "success" { 0 } else { 130 });
        assert_eq!(
            receipt.reason,
            if mode == "success" {
                "rootExit"
            } else {
                "stop"
            }
        );
        assert_eq!(receipt.active_processes, 0);
        assert!(!host.replacement_fenced());
        drop(host);
        drop(profile);
        assert!(
            weak.upgrade().is_none(),
            "successful ownership transfer must not leak a guard"
        );
        drop(f.profile());
        assert!(!f.record().exists());
        assert!(!f.data().join(".rust-host-owner.json").exists());
        return;
    }
    if matches!(mode.as_str(), "invalid-node" | "invalid-path" | "collision") {
        if mode == "invalid-node" {
            let invalid = f.0.join("invalid-node.exe");
            fs::write(&invalid, b"not the pinned Node runtime").unwrap();
            launch.node_exe = invalid;
        } else if mode == "invalid-path" {
            launch.node_exe = f.0.join("missing-node.exe");
        } else {
            fs::write(f.record(), b"foreign-owner-bytes").unwrap();
        }
        let result = OwnedHost::launch(profile.clone(), launch);
        eprintln!(
            "launch-guard refusal case={mode} actual_helper_spawn_calls={}",
            helper_spawn_calls()
        );
        assert_eq!(
            helper_spawn_calls(),
            0,
            "pre-effect refusal must never call helper spawn"
        );
        assert!(matches!(result, Err(ProcessError::Rejected)));
        drop(result);
        drop(profile);
        assert!(
            weak.upgrade().is_none(),
            "pre-effect refusal must be unarmed"
        );
        drop(f.profile());
        assert!(!f.data().join(".rust-host-owner.json").exists());
        if mode == "collision" {
            assert_eq!(fs::read(f.record()).unwrap(), b"foreign-owner-bytes");
        } else {
            assert!(!f.record().exists());
        }
        return;
    }
    let fault = match mode.as_str() {
        "after-parent" => Some(Fault::AfterParentCreate),
        "partial-write" => Some(Fault::ParentPartialWrite),
        "sync" => Some(Fault::ParentSync),
        "identity" => Some(Fault::SecondRevalidation),
        "spawn" => Some(Fault::Spawn),
        "post-spawn" => Some(Fault::AfterHelperSpawn),
        "stdout" => Some(Fault::MissingStdout),
        "stderr" => Some(Fault::MissingStderr),
        "output-thread" => Some(Fault::OutputThread),
        "diagnostic-thread" => Some(Fault::DiagnosticThread),
        "before-ready" => Some(Fault::BeforeReady),
        "unwind-parent" => Some(Fault::PanicAfterParentCreate),
        "unwind-spawn" => Some(Fault::PanicAfterHelperSpawn),
        "stdin" => Some(Fault::MissingStdin),
        "writer-unjoined" => Some(Fault::WriterUnjoined),
        "real-spawn" => None,
        _ => panic!("unknown fixed case"),
    };
    if mode == "real-spawn" {
        let invalid = f.0.join("nonexecutable-helper.exe");
        fs::write(&invalid, b"ordinary file, not a PE executable").unwrap();
        launch.helper_exe = invalid;
    }
    let scope = fault.map(FaultScope::new);
    let launched = catch_unwind(AssertUnwindSafe(|| {
        if mode == "writer-unjoined" {
            OwnedHost::launch_root_identity_fixture_for_test(profile.clone(), launch)
        } else {
            OwnedHost::launch(profile.clone(), launch)
        }
    }));
    if let Some(scope) = scope.as_ref() {
        assert!(
            scope.consumed(),
            "fault must reach the actual operation boundary"
        );
    }
    let expected_spawn_calls = match mode.as_str() {
        "after-parent" | "partial-write" | "sync" | "identity" | "spawn" | "unwind-parent" => 0,
        _ => 1,
    };
    eprintln!(
        "launch-guard operation case={mode} actual_helper_spawn_calls={}",
        helper_spawn_calls()
    );
    assert_eq!(
        helper_spawn_calls(),
        expected_spawn_calls,
        "actual helper spawn operation boundary"
    );
    if mode == "stdin" {
        // Missing stdin remains accepted by the take operation. Closing the real
        // handle can race helper ownerEof with ready, so an existing cleanup or
        // disconnect error is allowed; never introduce a new Rejected policy.
        match launched.unwrap() {
            Ok(mut host) => {
                assert!(matches!(&host.transport, super::HostTransport::Direct(job) if job.input.is_none()));
                assert_eq!(
                    host.write_frame(b"x").unwrap_err(),
                    ProcessError::Disconnected
                );
            }
            Err(error) => assert!(matches!(
                error,
                ProcessError::Disconnected | ProcessError::CleanupUnknown
            )),
        }
        return;
    }
    let error = match launched {
        Err(_) => {
            assert!(mode.starts_with("unwind-"), "unexpected launch panic");
            None
        }
        Ok(Err(error)) => Some(error),
        Ok(Ok(host)) => {
            drop(host);
            panic!("injected launch operation unexpectedly succeeded");
        }
    };
    if mode == "writer-unjoined" {
        let helper = LEAKED_HELPER.load(Ordering::Acquire) as *mut c_void;
        let writer = LEAKED_WRITER.load(Ordering::Acquire) as *mut c_void;
        assert!(
            !helper.is_null() && !writer.is_null(),
            "actual owner and writer handles retained"
        );
        // SAFETY: these exact raw handles remain owned by the deliberately leaked
        // complete host and worker; no PID reopening or close occurs here.
        assert_ne!(
            unsafe { GetProcessId(helper) },
            0,
            "retained original helper handle remains valid"
        );
        assert_eq!(
            unsafe { WaitForSingleObject(writer, 0) },
            258,
            "unjoined worker still lives"
        );
    }
    let record_before = fs::read(f.record()).ok();
    drop(profile);
    // Observe BOTH actual ownership signals before asserting, so RED logs show
    // the real Weak expiration and OS lock result, not just error classification.
    let retained = weak.upgrade();
    let exact_original = retained
        .as_ref()
        .is_some_and(|p| Arc::as_ptr(p) == original);
    let lock_blocked = PilotProfile::open(&f.0, &f.data()).is_err();
    eprintln!("actual ownership case={mode} same_original_arc={exact_original} actual_lock_blocked={lock_blocked} error={error:?}");
    assert!(
        exact_original,
        "partial launch must retain the actual original Arc"
    );
    assert!(
        lock_blocked,
        "partial launch must retain its actual OS profile lock"
    );
    assert!(
        record_before.is_some(),
        "our owner record must remain after unknown launch"
    );
    if mode == "partial-write" {
        assert_eq!(record_before.as_deref(), Some(PARTIAL));
    }
    if mode == "after-parent" || mode == "unwind-parent" {
        assert_eq!(record_before.as_deref(), Some(&b""[..]));
    }
    assert_eq!(
        fs::read(f.record()).ok(),
        record_before,
        "lock probe must not mutate record bytes"
    );
    if !mode.starts_with("unwind-") {
        assert_eq!(error, Some(ProcessError::CleanupUnknown));
    }
    // The retained upgrade is only an observation, not the retaining mechanism:
    // after it drops, the original Weak must still upgrade and the lock refuse.
    drop(retained);
    assert!(weak.upgrade().is_some());
    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
    if mode == "writer-unjoined" {
        WRITER_RELEASE.store(true, Ordering::Release);
    }
}
