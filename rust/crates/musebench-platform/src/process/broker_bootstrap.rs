//! Fixed packaged broker bootstrap with retained held-image proofs.
#[path = "muse_version_job.rs"]
pub(super) mod muse_version_job;
use super::{
    broker_bootstrap_lines::BootstrapLines,
    broker_pipe::{BrokerPipe, Received},
    normal_path,
    owned_job::{parse_root_accepted, parse_root_offer},
    pending_broker::PendingBroker,
    OwnedHost, PilotProfile, ProcessError,
};
use crate::artifact::PackagedAuthority;
use std::{
    ffi::c_void,
    fs::OpenOptions,
    io::Write,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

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
    fn CreateJobObjectW(attrs: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: i32, data: *const c_void, size: u32)
        -> i32;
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
    fn GetCurrentProcess() -> *mut c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn GetProcessId(h: *mut c_void) -> u32;
    fn GetProcessIdOfThread(h: *mut c_void) -> u32;
    fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
    fn TerminateJobObject(job: *mut c_void, code: u32) -> i32;
    fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
    fn GetProcessTimes(h: *mut c_void, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    fn ResumeThread(h: *mut c_void) -> u32;
    fn DuplicateHandle(
        source: *mut c_void,
        handle: *mut c_void,
        target: *mut c_void,
        duplicate: *mut *mut c_void,
        access: u32,
        inherit: i32,
        options: u32,
    ) -> i32;
    fn GetFinalPathNameByHandleW(file: *mut c_void, out: *mut u16, len: u32, flags: u32) -> u32;
    fn QueryFullProcessImageNameW(
        process: *mut c_void,
        flags: u32,
        out: *mut u16,
        len: *mut u32,
    ) -> i32;
    fn CompareStringOrdinal(a: *const u16, alen: i32, b: *const u16, blen: i32, ignore: i32)
        -> i32;
}
#[repr(C)]
struct SecurityAttributes {
    length: u32,
    descriptor: *mut c_void,
    inherit: i32,
}
#[repr(C)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: u32,
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(
        token: *mut c_void,
        class: i32,
        information: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: *mut c_void, string: *mut *mut u16) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}
// Windows owns the allocation until transferred here; LocalFree is its
// matching deallocator. No reference outlives this guard.
struct LocalAllocation(*mut c_void);
impl Drop for LocalAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}
fn valid_owned_handle(raw: *mut c_void) -> bool {
    !raw.is_null() && raw as isize != -1
}
#[cfg(test)]
#[test]
fn bootstrap_rejects_invalid_owned_handle_sentinels() {
    assert!(!valid_owned_handle(std::ptr::null_mut()));
    assert!(!valid_owned_handle((-1isize) as *mut c_void));
    assert!(valid_owned_handle(std::ptr::dangling_mut::<c_void>()));
}
fn private_pipe(path: &[u16], deadline: Instant) -> Result<OwnedHandle, ProcessError> {
    let mut raw = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), 8, &mut raw) } == 0 {
        return Err(failed());
    }
    if !valid_owned_handle(raw) {
        return Err(failed());
    }
    // SAFETY: successful OpenProcessToken returned a new owned handle; this is
    // its only Rust owner, and it remains live for the token information read.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut needed = 0u32;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            1,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed < size_of::<SidAndAttributes>() as u32 || needed > 65536 {
        return Err(failed());
    }
    let capacity = needed;
    let mut storage = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            1,
            storage.as_mut_ptr().cast(),
            capacity,
            &mut needed,
        )
    } == 0
        || needed > capacity
        || needed < size_of::<SidAndAttributes>() as u32
    {
        return Err(failed());
    }
    // SAFETY: storage is usize-aligned, is at least TOKEN_USER size, and the
    // successful call initialized that structure and its SID within the buffer.
    let user = unsafe { &*(storage.as_ptr() as *const SidAndAttributes) };
    if user.sid.is_null() {
        return Err(failed());
    }
    let mut sid = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.sid, &mut sid) } == 0 || sid.is_null() {
        return Err(failed());
    }
    let _sid = LocalAllocation(sid.cast());
    // SAFETY: successful ConvertSidToStringSidW returns a NUL-terminated SID
    // string, owned by _sid for the entire scan and UTF-16 conversion.
    let mut len = 0usize;
    while len < 256 && unsafe { *sid.add(len) } != 0 {
        len += 1;
    }
    if len == 0 || len == 256 {
        return Err(failed());
    }
    let sid = String::from_utf16(unsafe { std::slice::from_raw_parts(sid, len) })
        .map_err(|_| failed())?;
    let sddl = wide(std::ffi::OsStr::new(&format!(
        "D:P(A;;GA;;;{})(A;;GA;;;SY)",
        sid
    )));
    let mut desc = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut desc,
            std::ptr::null_mut(),
        )
    } == 0
        || desc.is_null()
    {
        return Err(failed());
    }
    let _desc = LocalAllocation(desc);
    let mut attrs = SecurityAttributes {
        length: size_of::<SecurityAttributes>() as u32,
        descriptor: desc,
        inherit: 0,
    };
    within(deadline)?;
    let pipe = unsafe {
        CreateNamedPipeW(
            path.as_ptr(),
            0x00080003,
            0x00000009,
            1,
            4096,
            4096,
            0,
            (&mut attrs as *mut SecurityAttributes).cast(),
        )
    };
    if !valid_owned_handle(pipe) {
        return Err(failed());
    }
    // SAFETY: CreateNamedPipeW returned a fresh handle. Adopt it before any
    // further fallible operation so it cannot be lost between creation and retention.
    Ok(unsafe { OwnedHandle::from_raw_handle(pipe) })
}
// The original Job and broker handles remain owned by PendingBroker (or are
// deliberately retained on a failed transfer) while this guard is armed.
// A termination request and bounded wait are not a cleanup receipt.
struct UnknownFence {
    job: *mut c_void,
    broker: *mut c_void,
    armed: bool,
}
impl Drop for UnknownFence {
    fn drop(&mut self) {
        if self.armed {
            unsafe {
                if !self.broker.is_null() {
                    TerminateProcess(self.broker, 125);
                }
                if !self.job.is_null() {
                    TerminateJobObject(self.job, 125);
                }
                if !self.broker.is_null() {
                    WaitForSingleObject(self.broker, 1000);
                }
            }
        }
    }
}
// The backing Vec is declared before this guard and therefore outlives its
// Drop; Windows attribute-list pointers are never retained beyond CreateProcessW.
struct Attributes(*mut c_void);
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0) }
    }
}
fn failed() -> ProcessError {
    ProcessError::CleanupUnknown
}
fn within(deadline: Instant) -> Result<(), ProcessError> {
    if Instant::now() < deadline {
        Ok(())
    } else {
        Err(failed())
    }
}
pub(crate) fn check_host_identity() -> Result<(u32, u64), ProcessError> {
    Ok((std::process::id(), created(unsafe { GetCurrentProcess() })?))
}
pub(crate) fn check_host_has_exited(pid: u32, started: u64) -> Result<bool, ProcessError> {
    if pid == 0 || started == 0 {
        return Err(failed());
    }
    let raw = unsafe { OpenProcess(0x00101000, 0, pid) };
    if raw.is_null() {
        return if std::io::Error::last_os_error().raw_os_error() == Some(87) {
            Ok(true)
        } else {
            Err(failed())
        };
    }
    if !valid_owned_handle(raw) {
        return Err(failed());
    }
    // SAFETY: successful OpenProcess returned a newly owned process handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if created(handle.as_raw_handle())? != started {
        return Ok(true);
    }
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
        0 => Ok(true),
        258 => Ok(false),
        _ => Err(failed()),
    }
}
fn live(h: *mut c_void) -> bool {
    unsafe { WaitForSingleObject(h, 0) == 258 }
}
fn created(h: *mut c_void) -> Result<u64, ProcessError> {
    let (mut c, mut e, mut k, mut u) = (0, 0, 0, 0);
    if unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) } == 0 || c == 0 {
        Err(failed())
    } else {
        Ok(c)
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|v| format!("{v:02x}")).collect()
}
fn random_hex<const N: usize>() -> Result<Zeroizing<String>, ProcessError> {
    let mut b = Zeroizing::new([0u8; N]);
    getrandom::fill(&mut *b).map_err(|_| failed())?;
    Ok(Zeroizing::new(hex(&*b)))
}
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}
// Both handles are borrowed from retained image/process owners and remain
// valid for each synchronous path query; no handle ownership is transferred.
fn same_native_name(held: usize, process: *mut c_void) -> bool {
    let mut a = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(held as *mut c_void, a.as_mut_ptr(), a.len() as u32, 2)
    } as usize;
    if n == 0 || n >= a.len() {
        return false;
    }
    a.truncate(n);
    let mut b = vec![0u16; 32768];
    let mut m = b.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process, 1, b.as_mut_ptr(), &mut m) } == 0
        || m == 0
        || m as usize > b.len()
    {
        return false;
    }
    b.truncate(m as usize);
    unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == 2 }
}
fn received(
    pipe: &mut BrokerPipe,
    process: *mut c_void,
    deadline: Instant,
) -> Result<Zeroizing<Vec<u8>>, ProcessError> {
    loop {
        if Instant::now() >= deadline || !live(process) {
            return Err(failed());
        }
        match pipe.receive(deadline).map_err(|_| failed())? {
            Received::Frame(v) => {
                return if Instant::now() < deadline {
                    Ok(v)
                } else {
                    Err(failed())
                }
            }
            Received::Idle => continue,
            Received::Eof => return Err(failed()),
        }
    }
}
fn same(frame: &[u8], expected: &str) -> Result<(), ProcessError> {
    if frame == expected.as_bytes() {
        Ok(())
    } else {
        Err(failed())
    }
}
fn offer(frame: &[u8], challenge: &str) -> Result<(u32, u64, usize), ProcessError> {
    let text = std::str::from_utf8(frame).map_err(|_| failed())?;
    let prefix = Zeroizing::new(format!(
        "{{\"kind\":\"offer\",\"challenge\":\"{}\",\"pid\":",
        challenge
    ));
    let rest = text.strip_prefix(&**prefix).ok_or_else(failed)?;
    let (p, rest) = rest.split_once(",\"created\":").ok_or_else(failed)?;
    let (c, rest) = rest.split_once(",\"slot\":\"").ok_or_else(failed)?;
    let h = rest.strip_suffix("\"}").ok_or_else(failed)?;
    if p.is_empty()
        || p.starts_with('0')
        || c.is_empty()
        || c.starts_with('0')
        || !p.bytes().all(|v| v.is_ascii_digit())
        || !c.bytes().all(|v| v.is_ascii_digit())
        || h.len() != 16
        || !h
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
    {
        return Err(failed());
    }
    let pid: u32 = p.parse().map_err(|_| failed())?;
    let time: u64 = c.parse().map_err(|_| failed())?;
    let slot = usize::from_str_radix(h, 16).map_err(|_| failed())?;
    if pid == 0 || time == 0 || slot == 0 || slot > isize::MAX as usize {
        return Err(failed());
    }
    Ok((pid, time, slot))
}
// Avoid allocating an unbounded copy of an inherited environment value before
// enforcing the Windows environment block limit.
fn bounded_environment_value(value: &std::ffi::OsStr) -> Result<Vec<u16>, ProcessError> {
    let mut units = value.encode_wide();
    let result: Vec<u16> = units.by_ref().take(32767).collect();
    if units.next().is_some() || result.contains(&0) {
        return Err(failed());
    }
    Ok(result)
}
#[cfg(test)]
#[test]
fn bootstrap_environment_value_is_bounded() {
    assert_eq!(bounded_environment_value(std::ffi::OsStr::new("ok")).unwrap(), vec![111, 107]);
    assert!(bounded_environment_value(std::ffi::OsStr::new(&"x".repeat(32768))).is_err());
    assert!(bounded_environment_value(std::ffi::OsStr::new("bad\0value")).is_err());
}
fn environment() -> Result<Zeroizing<Vec<u16>>, ProcessError> {
    let allowed = [
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "PATH",
        "PATHEXT",
        "COMSPEC",
    ];
    let mut selected = Vec::new();
    for (key, value) in std::env::vars_os() {
        if let Some(name) = key.to_str() {
            if let Some(canonical) = allowed.iter().find(|v| v.eq_ignore_ascii_case(name)) {
                if selected
                    .iter()
                    .any(|(k, _): &(String, std::ffi::OsString)| k.eq_ignore_ascii_case(canonical))
                {
                    return Err(failed());
                }
                selected.push(((*canonical).to_owned(), value));
            }
        }
    }
    if !selected
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("SystemRoot"))
    {
        return Err(failed());
    }
    selected.sort_by_key(|(k, _)| k.to_ascii_uppercase());
    let mut result = Zeroizing::new(Vec::with_capacity(32767));
    for (key, value) in selected {
        let v = bounded_environment_value(&value)?;
        if result.len() + key.len() + v.len() + 2 >= 32767 {
            return Err(failed());
        }
        result.extend(key.encode_utf16());
        result.push(61);
        result.extend(v);
        result.push(0);
    }
    result.push(0);
    Ok(result)
}

// The fixed producer retains the validated package and image proofs. Desktop
// plan admission and the same-owner exchange are separate required boundaries.
#[cfg(test)]
pub(super) fn launch_measurement(
    profile: Arc<PilotProfile>,
    authority: PackagedAuthority,
    generation: String,
) -> Result<OwnedHost, PendingBroker> {
    launch_measurement_at(profile, authority, generation, Instant::now())
}
pub(super) fn launch_measurement_at(
    profile: Arc<PilotProfile>,
    authority: PackagedAuthority,
    generation: String,
    started: Instant,
) -> Result<OwnedHost, PendingBroker> {
    let mut pending = PendingBroker::begin_at(profile, authority, started);
    let Some(deadline) = started.checked_add(Duration::from_secs(8)) else {
        return Err(pending);
    };
    if started > Instant::now() || Instant::now() >= deadline {
        return Err(pending);
    }
    let mut fence = UnknownFence {
        job: std::ptr::null_mut(),
        broker: std::ptr::null_mut(),
        armed: true,
    };
    let attempt = run(&mut pending, &generation, &mut fence);
    let (capability, chunk, pipe) = match attempt {
        Ok(v) => v,
        Err(_) => return Err(pending),
    };
    match pending.promote_retained_root(generation, capability, chunk, pipe) {
        Ok(host) => {
            fence.armed = false;
            Ok(host)
        }
        Err(pending) => {
            eprintln!(
                "continuation-broker: phase=promotion elapsed_ms={} deadline_expired={}",
                started.elapsed().as_millis(),
                Instant::now() >= deadline
            );
            Err(pending)
        }
    }
}
// Static diagnostics only: never include protocol data, paths, or capabilities.
fn diagnostic_win32_failure(operation: &'static str) -> ProcessError {
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    eprintln!(
        "continuation-broker: operation={} win32_error={}",
        operation, code
    );
    failed()
}
struct StartupDiagnostic {
    started: Instant,
    deadline: Instant,
    phase: &'static str,
    complete: bool,
}
impl Drop for StartupDiagnostic {
    fn drop(&mut self) {
        if !self.complete {
            eprintln!(
                "continuation-broker: phase={} elapsed_ms={} deadline_expired={}",
                self.phase,
                self.started.elapsed().as_millis(),
                Instant::now() >= self.deadline
            );
        }
    }
}
fn run(
    pending: &mut PendingBroker,
    generation: &str,
    fence: &mut UnknownFence,
) -> Result<(Zeroizing<String>, Zeroizing<Vec<u8>>, BrokerPipe), ProcessError> {
    let deadline = pending
        .started()
        .checked_add(Duration::from_secs(8))
        .ok_or_else(failed)?;
    if generation.is_empty()
        || generation.len() > 200
        || !generation
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(failed());
    }
    let mut diagnostic = StartupDiagnostic {
        started: pending.started(),
        deadline,
        phase: "initial-validation",
        complete: false,
    };
    let authority = pending.package_authority();
    let root = authority.package().directory().to_path_buf();
    let held = authority.held_helper_handle().ok_or_else(failed)?;
    let node = authority.held_node_handle().ok_or_else(failed)?;
    let _worker = authority.held_worker_handle().ok_or_else(failed)?;
    let helper_proof = authority.held_helper_image_proof().map_err(|_| failed())?;
    let node_proof = authority.held_node_image_proof().map_err(|_| failed())?;
    pending.retain_image_proofs(helper_proof, node_proof)?;
    pending.revalidate_image_proofs()?;
    diagnostic.phase = "profile-validation";
    let profile = pending.profile().clone();
    profile.revalidate_owned_paths().map_err(|_| failed())?;
    let fixture = profile.fixture_root.clone();
    let data = profile.data_dir.clone();
    diagnostic.phase = "owner-record";
    let capability = random_hex::<32>()?;
    let record=Zeroizing::new(format!("{{\"schemaVersion\":1,\"capability\":\"{}\",\"generation\":\"{}\",\"dataDir\":{},\"pid\":{}}}",*capability,generation,serde_json::to_string(&normal_path(&data)).map_err(|_|failed())?,std::process::id()));
    within(deadline)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(data.join(".rust-profile-owner.json"))
        .map_err(|_| failed())?;
    within(deadline)?;
    file.write_all(record.as_bytes()).map_err(|_| failed())?;
    within(deadline)?;
    file.sync_all().map_err(|_| failed())?;
    within(deadline)?;
    profile.revalidate_owned_paths().map_err(|_| failed())?;
    diagnostic.phase = "pipe-setup";
    let name = random_hex::<16>()?;
    let challenge = random_hex::<32>()?;
    let pipe_name = Zeroizing::new(format!("musebench-package-broker-{}", *name));
    let pipe_path = Zeroizing::new(format!(r"\\.\pipe\{}", *pipe_name));
    let path = Zeroizing::new(wide(std::ffi::OsStr::new(&**pipe_path)));
    let pipe_handle = private_pipe(&path, deadline)?;
    let pipe_raw = pipe_handle.as_raw_handle();
    pending.retain_pipe(pipe_handle)?;
    diagnostic.phase = "job-setup";
    within(deadline)?;
    let job = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
    if !valid_owned_handle(job) {
        return Err(diagnostic_win32_failure("create-job"));
    }
    // SAFETY: a successful CreateJobObjectW transfers one new handle into the
    // pending bundle; `job` is only a borrowed value while that bundle is held.
    pending.retain_job(unsafe { OwnedHandle::from_raw_handle(job) })?;
    fence.job = job;
    let mut limits = ExtendedLimits::default();
    limits.basic.flags = 0x2000;
    within(deadline)?;
    if unsafe {
        SetInformationJobObject(
            job,
            9,
            (&limits as *const ExtendedLimits).cast(),
            size_of::<ExtendedLimits>() as u32,
        )
    } == 0
    {
        return Err(diagnostic_win32_failure("set-job-limits"));
    }
    within(deadline)?;
    let mut size = 0usize;
    unsafe {
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
    }
    if size == 0 {
        return Err(failed());
    }
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    let attrs = storage.as_mut_ptr().cast::<c_void>();
    if unsafe { InitializeProcThreadAttributeList(attrs, 1, 0, &mut size) } == 0 {
        return Err(diagnostic_win32_failure("initialize-attributes"));
    }
    let _attrs = Attributes(attrs);
    let mut job_value = job;
    within(deadline)?;
    if unsafe {
        UpdateProcThreadAttribute(
            attrs,
            0,
            0x0002000d,
            (&mut job_value as *mut *mut c_void).cast(),
            size_of::<*mut c_void>(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(failed());
    }
    diagnostic.phase = "broker-create";
    let app = normal_path(pending.helper_image_path()?);
    let cwd = normal_path(&root);
    let app_w = wide(std::ffi::OsStr::new(&app));
    let cwd_w = wide(std::ffi::OsStr::new(&cwd));
    let parent = created(unsafe { GetCurrentProcess() })?;
    let command_text = Zeroizing::new(format!(
        "\"{}\" --broker-v1 --pipe {} --parent-pid {} --parent-created {}",
        app,
        *pipe_name,
        std::process::id(),
        parent
    ));
    let mut command = Zeroizing::new(command_text.encode_utf16().chain([0]).collect::<Vec<u16>>());
    let mut env = environment()?;
    let mut startup: StartupInfoEx = unsafe { std::mem::zeroed() };
    startup.startup.cb = size_of::<StartupInfoEx>() as u32;
    startup.attributes = attrs;
    let mut pi: ProcessInfo = unsafe { std::mem::zeroed() };
    if Instant::now() >= deadline
        || unsafe {
            CreateProcessW(
                app_w.as_ptr(),
                command.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                0x08080404,
                env.as_mut_ptr().cast(),
                cwd_w.as_ptr(),
                &mut startup.startup,
                &mut pi,
            )
        } == 0
    {
        return Err(failed());
    }
    diagnostic.phase = "broker-identity";
    let process = pi.process;
    let thread = pi.thread;
    if !valid_owned_handle(process) || !valid_owned_handle(thread) {
        // A malformed success result cannot be wrapped as an OwnedHandle. Retain
        // any valid half, fence the process when possible, and report unknown.
        if valid_owned_handle(process) {
            fence.broker = process;
            // SAFETY: this valid half was returned as a newly owned process handle.
            std::mem::forget(unsafe { OwnedHandle::from_raw_handle(process) });
        }
        if valid_owned_handle(thread) {
            // SAFETY: this valid half was returned as a newly owned thread handle.
            std::mem::forget(unsafe { OwnedHandle::from_raw_handle(thread) });
        }
        return Err(failed());
    }
    // Arm termination before the fallible retention step. Even if retention
    // refuses the new pair, its implementation retains both handles on failure.
    // SAFETY: successful CreateProcessW returned these two independently owned
    // handles; pending now owns them, and the fence only borrows the process.
    fence.broker = process;
    pending.retain_broker(unsafe { OwnedHandle::from_raw_handle(process) }, unsafe {
        OwnedHandle::from_raw_handle(thread)
    })?;
    let broker_created = created(process)?;
    let mut member = 0;
    if unsafe { IsProcessInJob(process, job, &mut member) } == 0
        || member == 0
        || unsafe { GetProcessId(process) } != pi.pid
        || unsafe { GetProcessIdOfThread(thread) } != pi.pid
        || !live(process)
        || !same_native_name(held, process)
        || Instant::now() >= deadline
    {
        return Err(failed());
    }
    diagnostic.phase = "broker-resume";
    pending.revalidate_image_proofs()?;
    within(deadline)?;
    if unsafe { ResumeThread(thread) } != 1 {
        unsafe {
            TerminateProcess(process, 125);
            TerminateJobObject(job, 125);
            WaitForSingleObject(process, 1000);
        }
        return Err(failed());
    }
    diagnostic.phase = "pipe-connect";
    loop {
        if !live(process) || Instant::now() >= deadline {
            return Err(failed());
        }
        if unsafe { ConnectNamedPipe(pipe_raw, std::ptr::null_mut()) } != 0 {
            break;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(535) => break,
            Some(536) => std::thread::sleep(Duration::from_millis(2)),
            _ => return Err(failed()),
        }
    }
    diagnostic.phase = "pipe-peer";
    // The pending bundle owns the exact synchronous pipe for this borrowed
    // decoder and transfers both together on successful promotion.
    let mut peer = 0;
    if unsafe { GetNamedPipeClientProcessId(pipe_raw, &mut peer) } == 0
        || peer != pi.pid
        || !live(process)
    {
        return Err(failed());
    }
    let mut pipe = unsafe { BrokerPipe::new(pipe_raw) };
    diagnostic.phase = "broker-hello";
    let begin = Zeroizing::new(format!(
        "{{\"kind\":\"begin\",\"challenge\":\"{}\"}}",
        *challenge
    ));
    pipe.send(begin.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let hello = received(&mut pipe, process, deadline)?;
    let expected = Zeroizing::new(format!(
        "{{\"kind\":\"hello\",\"challenge\":\"{}\",\"brokerPid\":{},\"brokerCreated\":{}}}",
        *challenge, pi.pid, broker_created
    ));
    same(&hello, &expected)?;
    diagnostic.phase = "helper-offer";
    let spawn=Zeroizing::new(format!("{{\"kind\":\"spawn\",\"challenge\":\"{}\",\"policy\":\"owned-measurement-v1\",\"packageRoot\":{},\"fixtureRoot\":{},\"dataDir\":{},\"generation\":\"{}\",\"capability\":\"{}\"}}",*challenge,serde_json::to_string(&normal_path(&root)).map_err(|_|failed())?,serde_json::to_string(&normal_path(&fixture)).map_err(|_|failed())?,serde_json::to_string(&normal_path(&data)).map_err(|_|failed())?,generation,*capability));
    pipe.send(spawn.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let frame = received(&mut pipe, process, deadline)?;
    let (pid, creation, slot) = offer(&frame, &challenge)?;
    let mut helper = std::ptr::null_mut();
    if !live(process)
        || unsafe {
            DuplicateHandle(
                process,
                slot as *mut c_void,
                GetCurrentProcess(),
                &mut helper,
                0x00101040,
                0,
                0,
            )
        } == 0
        || !valid_owned_handle(helper)
    {
        return Err(failed());
    }
    // SAFETY: DuplicateHandle created a distinct local owned process handle;
    // the pending bundle retains it for all later borrowed uses of `helper`.
    pending.retain_helper(unsafe { OwnedHandle::from_raw_handle(helper) })?;
    pending.revalidate_image_proofs()?;
    if unsafe { GetProcessId(helper) } != pid
        || created(helper)? != creation
        || !same_native_name(held, helper)
        || pending.check_membership().is_err()
        || Instant::now() >= deadline
    {
        return Err(failed());
    }
    diagnostic.phase = "helper-accept";
    let token = random_hex::<32>()?;
    if *token == *challenge {
        return Err(failed());
    }
    let transferred = Zeroizing::new(format!(
        "{{\"kind\":\"transferred\",\"challenge\":\"{}\"}}",
        *challenge
    ));
    pipe.send(transferred.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let accept = Zeroizing::new(format!(
        "{{\"kind\":\"accept\",\"challenge\":\"{}\",\"token\":\"{}\"}}",
        *challenge, *token
    ));
    pipe.send(accept.as_bytes(), deadline)
        .map_err(|_| failed())?;
    diagnostic.phase = "helper-resumed";
    let resumed = received(&mut pipe, process, deadline)?;
    let expected = Zeroizing::new(format!(
        "{{\"kind\":\"resumed\",\"challenge\":\"{}\",\"token\":\"{}\"}}",
        *challenge, *token
    ));
    same(&resumed, &expected)?;
    pending.check_membership()?;
    profile.revalidate_owned_paths().map_err(|_| failed())?;
    diagnostic.phase = "bridge-ready";
    let start = Zeroizing::new(format!(
        "{{\"kind\":\"bridgeStart\",\"challenge\":\"{}\"}}",
        *challenge
    ));
    pipe.send(start.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let ready = received(&mut pipe, process, deadline)?;
    let expected = Zeroizing::new(format!(
        "{{\"kind\":\"bridgeReady\",\"challenge\":\"{}\"}}",
        *challenge
    ));
    same(&ready, &expected)?;
    diagnostic.phase = "root-offer";
    let mut lines = BootstrapLines::new(pipe);
    let root_challenge = random_hex::<32>()?;
    if *root_challenge == *challenge || *root_challenge == *token {
        return Err(failed());
    }
    let begin = Zeroizing::new(format!(
        "{{\"action\":\"rootIdentityBegin\",\"version\":1,\"challenge\":\"{}\"}}\n",
        *root_challenge
    ));
    lines
        .send_control(begin.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let root_offer = lines.read_line(deadline).map_err(|_| failed())?;
    let (root_pid, root_slot) =
        parse_root_offer(&root_offer, &root_challenge).map_err(|_| failed())?;
    diagnostic.phase = "root-identity";
    let mut root_raw = std::ptr::null_mut();
    if Instant::now() >= deadline
        || !live(helper)
        || unsafe {
            DuplicateHandle(
                helper,
                root_slot as usize as *mut c_void,
                GetCurrentProcess(),
                &mut root_raw,
                0x00101000,
                0,
                0,
            )
        } == 0
        || !valid_owned_handle(root_raw)
    {
        return Err(failed());
    }
    // SAFETY: this is the distinct local handle returned by DuplicateHandle;
    // transfer its sole ownership before validation or promotion can fail.
    pending.retain_root(unsafe { OwnedHandle::from_raw_handle(root_raw) })?;
    let (root_seen, root_created) = pending.check_retained_root()?;
    pending.revalidate_image_proofs()?;
    if root_seen != root_pid || !same_native_name(node, root_raw) || Instant::now() >= deadline {
        return Err(failed());
    }
    diagnostic.phase = "root-ack";
    let ack_token = random_hex::<32>()?;
    if *ack_token == *root_challenge || *ack_token == *challenge || *ack_token == *token {
        return Err(failed());
    }
    let ack=Zeroizing::new(format!("{{\"action\":\"rootIdentityAck\",\"version\":1,\"challenge\":\"{}\",\"ackToken\":\"{}\"}}\n",*root_challenge,*ack_token));
    lines
        .send_control(ack.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let accepted = lines.read_line(deadline).map_err(|_| failed())?;
    parse_root_accepted(&accepted, &root_challenge, &ack_token, root_pid).map_err(|_| failed())?;
    diagnostic.phase = "root-accepted";
    pending.revalidate_image_proofs()?;
    if pending.check_retained_root()? != (root_pid, root_created) || Instant::now() >= deadline {
        return Err(failed());
    }
    let active = Zeroizing::new(format!(
        "{{\"kind\":\"bridgeActive\",\"challenge\":\"{}\"}}",
        *challenge
    ));
    lines
        .send_outer(active.as_bytes(), deadline)
        .map_err(|_| failed())?;
    let (mut pipe, chunk) = lines.into_parts().map_err(|_| failed())?;
    pipe.settle_partial(deadline).map_err(|_| failed())?;
    diagnostic.complete = true;
    Ok((capability, chunk, pipe))
}
