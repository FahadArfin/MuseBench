//! Probe only the held Muse image. The Windows loader assigns it to our Job
//! at creation, before the initial thread can run. No shell or account is used.
use super::*;
#[path="discovery_stdio.rs"]
pub(in crate::process) mod discovery_stdio;
#[path="sessionless_account.rs"]
mod sessionless_account;
#[path="native_account_login.rs"]
mod native_account_login;
pub use native_account_login::NativeAccountLoginProgress;
pub(in crate::process) use native_account_login::login as login_account;
pub use sessionless_account::{NativeAccountReceipt,NativeAccountState,NativeAllowance,AllowanceWindow};
pub(in crate::process) use sessionless_account::read_account;
use crate::ordinary_profile::CliEnvironment;
use crate::windows_services::VerifiedMuseExecutable;
#[cfg(test)]
#[path="native_billing_job_test.rs"]
mod native_billing_job_test;
#[cfg(test)]
pub(crate) use native_billing_job_test::assert_native_billing_provider_scope;
#[path = "exec_readiness_job.rs"]
mod exec_readiness_job;
#[path = "chat_only.rs"]
mod chat_only;
#[path="managed_git_job.rs"] pub(in crate::process) mod managed_git_job;
#[path = "interactive_msp_read.rs"]
mod interactive_msp_read;
#[path = "saved_msp_inventory.rs"]
mod saved_msp_inventory;
#[path="interactive_msp_job.rs"]
pub(in crate::process) mod interactive_msp_job;
pub(in crate::process) use saved_msp_inventory::read as read_saved_inventory;
pub use interactive_msp_read::MspCapabilityReceipt;
pub(in crate::process) use interactive_msp_read::read_interactive_capabilities;
#[path = "restricted_turn.rs"]
mod restricted_turn;
pub(in crate::process) use exec_readiness_job::{exec_readiness, exec_readiness_with_progress, readiness_failure, saved_chat_readiness_with_progress, temporary_chat_readiness_with_guidance};
pub(in crate::process) use exec_readiness_job::SavedChatReadiness;
use exec_readiness_job::ExecProbe;
pub use restricted_turn::{
    RestrictedTurnEvent, RestrictedTurnFault, RestrictedTurnMode, RestrictedTurnOutcome,
    RestrictedTurnRequest,
};
use std::{
    fs::File,
    io::{self, PipeReader, PipeWriter, Read},
    path::Path,
};

const OUTPUT_LIMIT: usize = 16 * 1024;
const CATALOG_LIMIT: usize = 1024 * 1024;
const CATALOG_LINES: usize = 256;
#[derive(Clone, Copy, PartialEq)]
enum Probe<'a> {
    Version,
    Skills(Option<&'a str>),
    SkillChange(skill_changes::Operation<'a>),
    PluginList,
    PluginInspect(plugin_cli::Inspect<'a>),
    PluginDecision(plugin_cli::Decision<'a>),
    PluginManage(plugin_cli::Management<'a>),
    ConfiguredMcpAuth(McpAuth<'a>),
    Catalog,
    DiscoveryList(&'a crate::ordinary_profile::DiscoveryStartup),
    Account,
    Login,
    SettingsLogin(native_account_login::SettingsLogin),
    InteractiveCapabilities,
    InteractiveSession,
    SavedInventory(&'a saved_msp_inventory::Binding<'a>),
    Exec(ExecProbe),
    Turn(&'a restricted_turn::TurnCommand<'a>),
    Goal(&'a GoalProbe<'a>),
    ManagedGit(&'a managed_git_job::GitProbe),
}
#[path="direct_node_job.rs"]
mod direct_node_job;
use direct_node_job::GoalProbe;
pub use direct_node_job::ViteProcess;
pub(in crate::process) use direct_node_job::{run_goal_check,run_vite_preview,DirectNodeExit};
impl Probe<'_> {
    fn allowed_for_saved_chat(self) -> bool {
        match self {
            Self::Version | Self::Account | Self::Catalog => true,
            Self::Exec(ExecProbe::Sandbox | ExecProbe::ManagedConfiguration | ExecProbe::Echo { shell: false } | ExecProbe::ChatOnlyEcho) => true,
            Self::Turn(turn) => turn.is_saved_chat(),
            _ => false,
        }
    }

    fn saved_chat_arguments(self, cwd: &Path) -> Result<std::borrow::Cow<'static, str>, ProcessError> {
        if !self.allowed_for_saved_chat() {
            return Err(ProcessError::Rejected);
        }
        match self {
            Self::Catalog | Self::Account => Ok("serve --provider meta --disable-shell --disable-write --no-session-log --contributor-mode off -c hooks={} -c managed_hooks_path=null -c tools.web_fetch.enabled=false".into()),
            _ => self.arguments(cwd),
        }
    }

    fn arguments(self, cwd: &Path) -> Result<std::borrow::Cow<'static, str>, ProcessError> {
        match self {
            Self::Version => Ok("--version".into()),
            Self::DiscoveryList(args) => {
                let mut line = String::new();
                for arg in args.arguments() {
                    restricted_turn::push_arg(&mut line, arg);
                }
                Ok(std::borrow::Cow::Owned(line))
            }
            Self::Login | Self::SettingsLogin(_) => Ok("login".into()),
            Self::Skills(Some(workspace))=>Ok(format!("skills list --json --workspace \"{workspace}\"").into()),
            Self::Skills(None)=>Ok("skills list --json".into()),
            Self::SkillChange(operation) => operation.arguments().map(std::borrow::Cow::Owned),
            Self::PluginList => Ok("plugins list --json".into()),
            Self::PluginInspect(inspect) => Ok(inspect.arguments().into()),
            Self::PluginDecision(decision) => Ok(decision.arguments().into()),
            Self::PluginManage(request) => Ok(request.arguments().into()),
            Self::ConfiguredMcpAuth(auth) => {
                let mut args=String::from(if auth.login { "mcp login" } else { "mcp logout" });
                restricted_turn::push_arg(&mut args,auth.name);
                Ok(args.into())
            },
            Self::Catalog | Self::Account => Ok("serve --provider meta".into()),
            Self::InteractiveCapabilities | Self::InteractiveSession | Self::SavedInventory(_) => Ok(interactive_msp_read::SERVE_ARGS.into()),
            Self::Exec(step) => step.arguments(cwd),
            Self::Turn(turn) => turn.arguments(cwd).map(std::borrow::Cow::Owned),
            Self::ManagedGit(git)=>Ok(git.args.clone().into()),
            Self::Goal(goal) => Ok(goal.arguments().into()),
        }
    }
}
#[repr(C)]
#[derive(Default)]
struct Accounting {
    user: i64,
    kernel: i64,
    period_user: i64,
    period_kernel: i64,
    faults: u32,
    total: u32,
    active: u32,
    terminated: u32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryInformationJobObject(
        job: *mut c_void,
        class: i32,
        data: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    fn GetExitCodeProcess(process: *mut c_void, status: *mut u32) -> i32;
    fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
    fn SetNamedPipeHandleState(
        pipe: *mut c_void,
        mode: *const u32,
        count: *const u32,
        timeout: *const u32,
    ) -> i32;
    fn PeekNamedPipe(
        pipe: *mut c_void,
        data: *mut c_void,
        capacity: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
    fn GetWindowsDirectoryW(path: *mut u16, size: u32) -> u32;
}
#[repr(C)]
#[derive(Default)]
struct PipeLocalInformation {
    named_pipe_type: u32,
    named_pipe_configuration: u32,
    maximum_instances: u32,
    current_instances: u32,
    inbound_quota: u32,
    read_data_available: u32,
    outbound_quota: u32,
    write_quota_available: u32,
    named_pipe_state: u32,
    named_pipe_end: u32,
}
#[repr(C)]
#[derive(Default)]
struct PipeQueryStatus {
    status_or_pointer: usize,
    information: usize,
}
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationFile(
        file: *mut c_void,
        status: *mut PipeQueryStatus,
        information: *mut c_void,
        length: u32,
        class: i32,
    ) -> i32;
}

/// Query only local NPFS metadata on our synchronous anonymous-pipe writer.
/// This consumes no bytes and sends no input to the child. A failed or
/// unrecognized query is inconclusive; actual write and process-exit checks
/// remain authoritative on those paths.
fn writer_endpoint_closed(writer: &PipeWriter) -> bool {
    const FILE_PIPE_LOCAL_INFORMATION: i32 = 24;
    const PIPE_DISCONNECTED: u32 = 1;
    const PIPE_CLOSING: u32 = 4;
    const STATUS_PIPE_DISCONNECTED: u32 = 0xc00000b0;
    const STATUS_PIPE_CLOSING: u32 = 0xc00000b1;
    const STATUS_PIPE_BROKEN: u32 = 0xc000014b;
    let mut status = PipeQueryStatus::default();
    let mut local = PipeLocalInformation::default();
    // SAFETY: the borrowed writer and the two correctly sized output structs
    // remain live for this synchronous local metadata query.
    let result = unsafe {
        NtQueryInformationFile(
            writer.as_raw_handle(),
            &mut status,
            (&mut local as *mut PipeLocalInformation).cast(),
            size_of::<PipeLocalInformation>() as u32,
            FILE_PIPE_LOCAL_INFORMATION,
        )
    } as u32;
    if matches!(result, STATUS_PIPE_DISCONNECTED | STATUS_PIPE_CLOSING | STATUS_PIPE_BROKEN) {
        return true;
    }
    result == 0
        && status.information == size_of::<PipeLocalInformation>()
        && local.named_pipe_type == 0 // Byte stream.
        && local.named_pipe_end <= 1
        && matches!(local.named_pipe_state, PIPE_DISCONNECTED | PIPE_CLOSING)
}
// Own no handles: the referenced handles outlive this guard. On unwinding or
// early failure, also terminate the exact root in case job membership could
// not be established; closing a process handle alone does not kill it.
struct ChildTermination<'a> {
    process: &'a OwnedHandle,
    job: &'a OwnedHandle,
    armed: bool,
}
impl Drop for ChildTermination<'_> {
    fn drop(&mut self) {
        if self.armed {
            // SAFETY: both owned handles remain live until after this guard is
            // dropped. These APIs do not retain either borrowed handle.
            unsafe {
                TerminateProcess(self.process.as_raw_handle(), 125);
                TerminateJobObject(self.job.as_raw_handle(), 125);
            }
        }
    }
}

fn active(job: &OwnedHandle) -> Result<u32, ProcessError> {
    let mut info = Accounting::default();
    let mut written = 0;
    // SAFETY: job is live, and info/written point to writable C-layout
    // storage of the exact size for the basic accounting information class.
    if unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            1,
            (&mut info as *mut Accounting).cast(),
            size_of::<Accounting>() as u32,
            &mut written,
        )
    } == 0
        || written as usize != size_of::<Accounting>()
    {
        return Err(ProcessError::CleanupUnknown);
    }
    Ok(info.active)
}
fn inherit(file: &impl AsRawHandle) -> Result<OwnedHandle, ProcessError> {
    let mut h = std::ptr::null_mut();
    // SAFETY: current is the process pseudo-handle; file is borrowed and h is
    // writable. On success DuplicateHandle transfers one new owned handle.
    let current = unsafe { GetCurrentProcess() };
    if unsafe { DuplicateHandle(current, file.as_raw_handle(), current, &mut h, 0, 1, 2) } == 0 {
        return Err(ProcessError::Rejected);
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}
fn isolated_environment(profile: &CliEnvironment) -> Result<Vec<u16>, ProcessError> {
    isolated_environment_for_home(profile.home())
}
// A read-only project review can derive the same block from the retained
// directory without creating profile folders or opening a billing lease.
pub(crate) fn isolated_environment_for_home(home: &Path) -> Result<Vec<u16>, ProcessError> {
    isolated_environment_with_options(home, None)
}

fn isolated_environment_with_options(
    home: &Path,
    startup: Option<&crate::ordinary_profile::DiscoveryStartup>,
) -> Result<Vec<u16>, ProcessError> {
    let mut root = vec![0u16; 32768];
    let n = unsafe { GetWindowsDirectoryW(root.as_mut_ptr(), root.len() as u32) } as usize;
    if n == 0 || n >= root.len() {
        return Err(ProcessError::Rejected);
    }
    root.truncate(n);
    let windows = String::from_utf16(&root).map_err(|_| ProcessError::Rejected)?;
    let home = home
        .to_str()
        .filter(|s| !s.contains('\0'))
        .ok_or(ProcessError::Rejected)?;
    if windows.as_bytes().get(1..3) != Some(b":\\") || !windows.as_bytes()[0].is_ascii_alphabetic()
        || home.as_bytes().get(1..3) != Some(b":\\") || !home.as_bytes()[0].is_ascii_alphabetic()
    {
        return Err(ProcessError::Rejected);
    }
    let system32 = format!("{windows}\\System32");
    let comspec = format!("{system32}\\cmd.exe");
    let roaming = format!("{home}\\Roaming");
    let local = format!("{home}\\Local");
    let config = format!("{home}\\.config");
    let data = format!("{home}\\.local\\share");
    let cache = format!("{home}\\.cache");
    let temp = format!("{home}\\temp");
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "AMD64",
        "aarch64" => "ARM64",
        "x86" => "x86",
        _ => return Err(ProcessError::Rejected),
    };
    let mut block = Vec::new();
    // Case-insensitively sorted, with all paths derived from retained profile
    // directories or Windows itself. No process environment is inherited.
    let mut fields = vec![
        ("APPDATA", roaming.as_str()),
        ("COMSPEC", &comspec),
        ("HOME", home),
        ("HOMEDRIVE", &home[..2]),
        ("HOMEPATH", &home[2..]),
        ("LOCALAPPDATA", &local),
        ("OS", "Windows_NT"),
        ("PATH", &system32),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD"),
        ("PROCESSOR_ARCHITECTURE", architecture),
        ("SystemDrive", &windows[..2]),
        ("SystemRoot", &windows),
        ("TEMP", &temp),
        ("TMP", &temp),
        ("USERPROFILE", home),
        ("windir", &windows),
        ("XDG_CACHE_HOME", &cache),
        ("XDG_CONFIG_HOME", &config),
        ("XDG_DATA_HOME", &data),
    ];
    if let Some(startup) = startup {
        for (key, value) in startup.environment() {
            if !matches!(key.as_str(), "LANG" | "LC_ALL" | "NO_COLOR" | "DO_NOT_TRACK" | "FORCE_COLOR" | "TERM")
                || value.contains('\0') {
                return Err(ProcessError::Rejected);
            }
            fields.push((key.as_str(), value.as_str()));
        }
        fields.sort_by_cached_key(|(key, _)| key.to_ascii_uppercase());
    }
    for (key, value) in fields {
        block.extend(key.encode_utf16());
        block.push('=' as u16);
        block.extend(value.encode_utf16());
        block.push(0);
    }
    block.push(0);
    if block.len() > 32767 {
        return Err(ProcessError::Rejected);
    }
    Ok(block)
}
fn insert_provider_key(block:&mut Vec<u16>,profile:&CliEnvironment)->Result<(),ProcessError>{
    let Some(key)=profile.provider_api_key() else{return Ok(());};
    profile.revalidate().map_err(|_|ProcessError::Rejected)?;
    // Keep a sorted Windows environment; never copy the secret into argv/logs.
    let needle:Vec<u16>="META_API_KEY=".encode_utf16().collect();
    let mut at=0;while at+1<block.len(){let n=block[at..].iter().position(|v|*v==0).ok_or(ProcessError::Rejected)?;if n==0{break;}if block[at..at+n].iter().copied().cmp(needle.iter().copied()).is_gt(){break;}at+=n+1;}
    let mut entry=Zeroizing::new(needle);entry.extend(key.encode_utf16());entry.push(0);
    if block.len()+entry.len()>32767{return Err(ProcessError::Rejected);}block.splice(at..at,entry.iter().copied());Ok(())
}
fn goal_environment(profile:&CliEnvironment,app:&Path)->Result<Vec<u16>,ProcessError>{
    let home=profile.home().to_str().ok_or(ProcessError::Rejected)?;
    let node=app.parent().and_then(Path::to_str).ok_or(ProcessError::Rejected)?;
    if [home,node].iter().any(|s|s.contains(['\0',';'])) {return Err(ProcessError::Rejected);}
    let mut root=vec![0u16;32768];let n=unsafe{GetWindowsDirectoryW(root.as_mut_ptr(),root.len() as u32)} as usize;
    if n==0||n>=root.len(){return Err(ProcessError::Rejected)} root.truncate(n);
    let windows=String::from_utf16(&root).map_err(|_|ProcessError::Rejected)?;
    let roaming=format!("{home}\\Roaming");let local=format!("{home}\\Local");let mut block=Vec::new();
    for (k,v) in [("APPDATA",roaming.as_str()),("BROWSER","none"),("HOME",home),("LOCALAPPDATA",local.as_str()),
        ("NO_COLOR","1"),("PATH",node),("PATHEXT",".EXE"),("SystemRoot",windows.as_str()),("TEMP",home),("TMP",home),("USERPROFILE",home)]{
        block.extend(k.encode_utf16());block.push('=' as u16);block.extend(v.encode_utf16());block.push(0);
    }
    block.push(0);if block.len()>32767{return Err(ProcessError::Rejected)}Ok(block)
}
fn drain(
    pipe: &mut PipeReader,
    buffer: &mut Zeroizing<Vec<u8>>,
    limit: usize,
) -> Result<bool, ProcessError> {
    let mut available = 0;
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut available,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return if io::Error::last_os_error().raw_os_error() == Some(109) {
            Ok(true)
        } else {
            Err(ProcessError::Disconnected)
        };
    }
    let n = available as usize;
    if n > limit.saturating_sub(buffer.len()) {
        return Err(ProcessError::Rejected);
    }
    if n != 0 {
        // This owner is the sole reader. Read at most the bytes observed by
        // PeekNamedPipe in one bounded call, then recheck cancellation before
        // draining another chunk. A short read is valid.
        let start = buffer.len();
        let chunk = n.min(64 * 1024);
        buffer.resize(start + chunk, 0);
        match pipe.read(&mut buffer[start..]) {
            Ok(0) | Err(_) => {
                buffer.truncate(start);
                return Err(ProcessError::Disconnected);
            }
            Ok(read) => buffer.truncate(start + read),
        }
    }
    Ok(false)
}

struct Pipes<'a> {
    input: Option<PipeWriter>,
    stdout: PipeReader,
    stderr: PipeReader,
    out: Zeroizing<Vec<u8>>,
    err: Zeroizing<Vec<u8>>,
    delivered: usize,
    limit: usize,
    stderr_limit: usize,
    deadline: Instant,
    recheck: &'a dyn Fn() -> bool,
}
impl Pipes<'_> {
    fn current(&self) -> Result<(), ProcessError> {
        if Instant::now() >= self.deadline || !(self.recheck)() {
            Err(ProcessError::Rejected)
        } else {
            Ok(())
        }
    }
    fn poll(&mut self) -> Result<(bool, bool), ProcessError> {
        self.current()?;
        let out = drain(&mut self.stdout, &mut self.out, self.limit - self.delivered)?;
        let err = drain(&mut self.stderr, &mut self.err, self.stderr_limit)?;
        Ok((out, err))
    }
}

pub struct CatalogIo<'a> {
    cli_version: Option<&'static str>,
    pipes: Pipes<'a>,
    stage: u8,
    lines: usize,
    buffered_before_request: usize,
    interactive_read: bool,
    account_read: bool,
    account_payer: bool,
    resume: Option<&'a saved_msp_inventory::Binding<'a>>,
}
impl CatalogIo<'_> {
    fn handshake(&self) -> Result<musebench_core::msp_handshake::Handshake, ProcessError> {
        let version = self.cli_version.ok_or(ProcessError::Rejected)?;
        use musebench_core::msp_handshake::Handshake;
        if self.interactive_read || self.resume.is_some() {
            Handshake::for_version(version)
        } else {
            Handshake::for_sessionless(version)
        }.map_err(|_| ProcessError::Rejected)
    }
    pub fn read_model_catalog(
        &mut self,
    ) -> Result<
        (
            musebench_core::msp_handshake::Handshake,
            musebench_core::msp_models::ModelCatalog,
        ),
        ProcessError,
    > {
        let wire = |io: &mut Self, bytes: &[u8]| {
            io.send_line(bytes.strip_suffix(b"\n").ok_or(ProcessError::Rejected)?)
        };
        let bad = |_| ProcessError::Rejected;
        let mut protocol = self.handshake()?;
        wire(
            self,
            &protocol
                .initialize("musebench_catalog", "0.1.0")
                .map_err(bad)?,
        )?;
        loop {
            let mut line = self.receive_line()?;
            line.push(b'\n');
            if let Some(initialized) = protocol.receive(&line).map_err(bad)? {
                wire(self, initialized)?;
                wire(self, &protocol.list_models(None).map_err(bad)?)?;
            }
            if let Some(result) = protocol.take_model_catalog() {
                let catalog = result.map_err(|_| ProcessError::Rejected)?;
                protocol.begin_close().map_err(bad)?;
                self.close_input();
                return Ok((protocol, catalog));
            }
        }
    }
    /// Frame bodies have no newline. Only the three catalog messages can be written.
    pub fn send_line(&mut self, line: &[u8]) -> Result<(), ProcessError> {
        use serde_json::{json, Value};
        self.pipes.current()?;
        if line.len() > (if self.resume.is_some() {32768} else {2048}) || line.contains(&b'\n') {
            return Err(ProcessError::Rejected);
        }
        let value: Value = serde_json::from_slice(line).map_err(|_| ProcessError::Rejected)?;
        let id = value.get("id");
        let has_id = id.is_some_and(|v| {
            v.as_u64().is_some()
                || v.as_str().is_some_and(|s| {
                    !s.is_empty()
                        && s.len() <= 80
                        && s.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
        });
        let expected = match self.stage {
            0 | 3 | 5 | 7 if self.account_read => sessionless_account::outbound(self.stage)?,
            5 | 7 | 9 if self.resume.is_some() => self.resume.ok_or(ProcessError::Rejected)?.outbound(self.stage)?,
            0 if self.interactive_read && id == Some(&Value::from(1)) => {
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"musebench","version":"0.1.0"},"capabilities":{"experimentalApi":true,"userInputDialogs":true,"requestedCapabilities":["sessionMcp"]}}})
            }
            3 if self.interactive_read && id == Some(&Value::from(2)) => {
                json!({"jsonrpc":"2.0","id":2,"method":"permissionProfile/list","params":{}})
            }
            0 | 3 if self.interactive_read => return Err(ProcessError::Rejected),
            0 if has_id => {
                json!({"jsonrpc":"2.0","id":id,"method":"initialize","params":{"clientInfo":{"name":"musebench_catalog","version":"0.1.0"},"capabilities":{"experimentalApi":true,"userInputDialogs":false}}})
            }
            2 => json!({"jsonrpc":"2.0","method":"initialized"}),
            3 if has_id => json!({"jsonrpc":"2.0","id":id,"method":"model/list","params":{}}),
            _ => return Err(ProcessError::Rejected),
        };
        if value != expected {
            return Err(ProcessError::Rejected);
        }
        // Emit the canonical checked object; ambiguous/duplicate input keys are
        // never forwarded as a second wire interpretation.
        self.write_checked(&expected)?;
        self.stage += 1;
        Ok(())
    }
    fn write_checked(&mut self, expected:&serde_json::Value)->Result<(),ProcessError>{
        self.write_while_current(expected,||true)
    }
    fn write_while_current(&mut self,expected:&serde_json::Value,live:impl Fn()->bool)->Result<(),ProcessError>{
        let mut frame = Zeroizing::new(serde_json::to_vec(expected).map_err(|_| ProcessError::Rejected)?);
        frame.push(b'\n');
        let mut at = 0;
        while at < frame.len() {
            if !live(){return Err(ProcessError::Disconnected);}
            self.pipes.poll()?;
            // Preserve interleaved notes, even those split across a write.
            // Bytes already received cannot be the reply to this request.
            self.buffered_before_request = self.pipes.out.len();
            let input = self
                .pipes
                .input
                .as_mut()
                .ok_or(ProcessError::Disconnected)?;
            match input.write(&frame[at..]) {
                Ok(0) => std::thread::sleep(Duration::from_millis(2)),
                Ok(n) => at += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                Err(_) => return Err(ProcessError::Disconnected),
            }
        }
        Ok(())
    }
    pub fn receive_line(&mut self) -> Result<Zeroizing<Vec<u8>>, ProcessError> {
        if !(matches!(self.stage, 1 | 4) || (self.resume.is_some() && matches!(self.stage, 6 | 8 | 10)) || (self.account_read && matches!(self.stage, 6 | 8))) {
            return Err(ProcessError::Rejected);
        }
        let mut searched = 0;
        loop {
            let (end, _) = self.pipes.poll()?;
            if let Some(pos) = self.pipes.out[searched..]
                .iter()
                .position(|b| *b == b'\n')
                .map(|i| searched + i)
            {
                self.lines += 1;
                if self.lines > CATALOG_LINES {
                    return Err(ProcessError::Rejected);
                }
                let mut frame = Zeroizing::new(self.pipes.out.drain(..=pos).collect::<Vec<_>>());
                frame.pop();
                if frame.last() == Some(&b'\r') {
                    frame.pop();
                }
                self.pipes.delivered += pos + 1;
                let text = std::str::from_utf8(&frame).map_err(|_| ProcessError::Rejected)?;
                if !text.trim().is_empty() {
                    let value: serde_json::Value =
                        serde_json::from_str(text).map_err(|_| ProcessError::Rejected)?;
                    if value.get("id").is_some() && value.get("method").is_none() {
                        if self.buffered_before_request > 0 {
                            return Err(ProcessError::Rejected);
                        }
                        self.stage += 1;
                    }
                }
                self.buffered_before_request = self.buffered_before_request.saturating_sub(pos + 1);
                return Ok(frame);
            }
            if end {
                return Err(ProcessError::Disconnected);
            }
            searched = self.pipes.out.len();
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    pub fn close_input(&mut self) {
        self.pipes.input.take();
    }
}

enum ProbeImage<'a> {
    File(&'a File),
    Muse(&'a VerifiedMuseExecutable),
}
impl<'a> From<&'a File> for ProbeImage<'a> {
    fn from(file: &'a File) -> Self { Self::File(file) }
}
impl<'a> From<&'a VerifiedMuseExecutable> for ProbeImage<'a> {
    fn from(exe: &'a VerifiedMuseExecutable) -> Self { Self::Muse(exe) }
}

fn run_probe<'a, T>(
    image: impl Into<ProbeImage<'a>>,
    app: &Path,
    profile: &CliEnvironment,
    directory: &Path,
    deadline: Instant,
    recheck: impl Fn() -> bool,
    probe: Probe,
    exchange: impl FnOnce(&mut CatalogIo<'_>) -> Result<T, ProcessError>,
) -> Result<(T, Zeroizing<Vec<u8>>), ProcessError> {
    run_probe_with_session_config(image, app, profile, directory, deadline, recheck, probe, None, exchange)
}

#[allow(clippy::too_many_arguments)]
fn run_probe_with_session_config<'a, T>(
    source: impl Into<ProbeImage<'a>>,
    app: &Path,
    profile: &CliEnvironment,
    directory: &Path,
    deadline: Instant,
    recheck: impl Fn() -> bool,
    probe: Probe,
    session: Option<&crate::ordinary_profile::ExecConfig>,
    exchange: impl FnOnce(&mut CatalogIo<'_>) -> Result<T, ProcessError>,
) -> Result<(T, Zeroizing<Vec<u8>>), ProcessError> {
    let rejected = || ProcessError::Rejected;
    let (image, verified) = match source.into() {
        ProbeImage::File(file) => (file, None),
        ProbeImage::Muse(exe) => (exe.held_image(), Some(exe)),
    };
    let saved_chat_only = verified.is_some_and(VerifiedMuseExecutable::saved_chat_only);
    if !saved_chat_only && (probe == Probe::Exec(ExecProbe::ChatOnlyEcho)
        || matches!(probe, Probe::Turn(turn) if turn.chat_only))
    {
        return Err(rejected());
    }
    let settings_login = matches!(probe, Probe::SettingsLogin(_));
    if settings_login {
        if !saved_chat_only || directory != profile.home() || session.is_some()
            || profile.billing_mode() != crate::ordinary_profile::NativeBillingMode::Cli
            || profile.provider_api_key().is_some()
        {
            return Err(rejected());
        }
    } else if saved_chat_only && !probe.allowed_for_saved_chat() {
        return Err(rejected());
    }
    if !recheck()
        || Instant::now() >= deadline
        || !app.is_absolute()
        || profile.revalidate().is_err()
        || !directory.is_absolute()
    {
        return Err(rejected());
    }
    // Only real Muse provider invocations may consume the selected API payer.
    // Version/config/echo/inventory/Git/project commands remain secret-free.
    let provider = matches!(probe,Probe::Catalog|Probe::Turn(_)|Probe::InteractiveSession);
    if provider && profile.billing_mode()==crate::ordinary_profile::NativeBillingMode::Account {
        // Retained sessions also prove the account on their own connection
        // before each provider-consuming operation.
        sessionless_account::verify_account(verified.ok_or(ProcessError::Rejected)?,app,profile,deadline,&recheck)?;
    }
    let (stdin, input) = io::pipe().map_err(|_| rejected())?;
    let duplex = matches!(probe, Probe::DiscoveryList(_) | Probe::Catalog | Probe::Account | Probe::InteractiveCapabilities | Probe::InteractiveSession | Probe::SavedInventory(_));
    // Vite may exit on stdin EOF. Retain a private, unwritten writer for the
    // preview lifetime only. No interactive command channel is exposed.
    let terminal = match probe {
        Probe::Goal(goal) if !goal.is_preview() => goal.input,
        _ => None,
    };
    let _preview_stdin;
    let input = if matches!(probe, Probe::Goal(goal) if goal.is_preview()) {
        _preview_stdin = input;
        None
    } else if !duplex && terminal.is_none() {
        drop(input);
        None
    } else {
        // Synchronous anonymous pipe in nonblocking byte mode. A peer that
        // never reads cannot hold the owner inside WriteFile past the deadline.
        if unsafe {
            SetNamedPipeHandleState(
                input.as_raw_handle(),
                &1,
                std::ptr::null(),
                std::ptr::null(),
            )
        } == 0
        {
            return Err(rejected());
        }
        Some(input)
    };
    let (stdout, output) = io::pipe().map_err(|_| rejected())?;
    let (stderr, errors) = io::pipe().map_err(|_| rejected())?;
    // An ordinary project check has one user-facing output artifact. Place both
    // child streams on the same pipe so its observed write order survives storage.
    let child_stderr = if matches!(probe,Probe::Goal(_)){&output}else{&errors};
    let inherited = [inherit(&stdin)?, inherit(&output)?, inherit(child_stderr)?];
    drop((stdin, output, errors));
    let mut handles = inherited.each_ref().map(AsRawHandle::as_raw_handle);
    let job_raw = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
    if job_raw.is_null() {
        return Err(rejected());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(job_raw) };
    let mut limits = ExtendedLimits::default();
    limits.basic.flags = 0x2000;
    if unsafe {
        SetInformationJobObject(
            job_raw,
            9,
            (&limits as *const ExtendedLimits).cast(),
            size_of::<ExtendedLimits>() as u32,
        )
    } == 0
    {
        return Err(rejected());
    }
    let mut size = 0;
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut size) };
    if size == 0 || size > 65536 {
        return Err(rejected());
    }
    // The attribute buffer is pointer-aligned and remains allocated until the
    // later-declared Attributes guard deletes the initialized list.
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    let attrs = storage.as_mut_ptr().cast();
    let mut job_value = job_raw;
    // SAFETY: attrs points to aligned writable storage covering the size
    // returned by the preceding sizing call; size remains writable.
    if unsafe { InitializeProcThreadAttributeList(attrs, 2, 0, &mut size) } == 0 {
        return Err(rejected());
    }
    let _attributes = Attributes(attrs);
    // Attribute values, inherited handles and job_value all outlive the list
    // and the CreateProcess call; the list is deleted before their storage.
    for (attr, ptr, len) in [
        (
            0x0002000d,
            (&mut job_value as *mut *mut c_void).cast(),
            size_of::<*mut c_void>(),
        ),
        (
            0x00020002,
            handles.as_mut_ptr().cast(),
            std::mem::size_of_val(&handles),
        ),
    ] {
        // SAFETY: attrs is initialized; ptr identifies live storage of len
        // bytes, retained until CreateProcessW and attribute-list destruction.
        if unsafe {
            UpdateProcThreadAttribute(
                attrs,
                0,
                attr,
                ptr,
                len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(rejected());
        }
    }
    let name = app
        .to_str()
        .filter(|s| !s.contains(['"', '\0']))
        .ok_or_else(rejected)?;
    let app = wide(app.as_os_str());
    let cwd = wide(directory.as_os_str());
    let mut args = match session {
        Some(config) if probe == Probe::InteractiveSession && config.cwd() == directory
            && std::ptr::eq(config.cli(), profile) && config.revalidate().is_ok() => {
            interactive_msp_read::reviewed_arguments(config)?
        }
        Some(_) => return Err(rejected()),
        None if settings_login => probe.arguments(directory)?,
        None if saved_chat_only => probe.saved_chat_arguments(directory)?,
        None => probe.arguments(directory)?,
    };
    let raw = Zeroizing::new(format!("\"{name}\" {args}"));
    if let std::borrow::Cow::Owned(s) = &mut args {
        zeroize::Zeroize::zeroize(s);
    }
    let mut line = Zeroizing::new(wide(std::ffi::OsStr::new(&*raw)));
    drop(raw);
    if line.len() > 32767 {
        return Err(rejected());
    }
    let mut env = Zeroizing::new(if let Probe::ManagedGit(git) = probe {
        git.environment()?
    } else if matches!(probe, Probe::Goal(_)) {
        goal_environment(profile, Path::new(name))?
    } else if let Probe::DiscoveryList(startup) = probe {
        isolated_environment_with_options(profile.home(), Some(startup))?
    } else {
        isolated_environment(profile)?
    });
    if provider { insert_provider_key(&mut env, profile)?; }
    let running = std::cell::Cell::new(false);
    let env_checked = std::cell::Cell::new(Instant::now());
    let recheck = || {
        if let Probe::Goal(goal) = probe {
            if goal.interrupted(deadline) {return false;}
        }
        if !recheck() {
            return false;
        }
        // Long turns can be quiet for minutes. Keep cancellation and the
        // ordinary owner responsive without repeatedly traversing immutable
        // directory handles on every short pipe poll.
        if matches!(probe, Probe::Turn(_) | Probe::InteractiveSession)
            && running.get()
            && env_checked.get().elapsed() < Duration::from_millis(75)
        {
            return true;
        }
        if profile.revalidate().is_err() {
            return false;
        }
        env_checked.set(Instant::now());
        true
    };
    // SAFETY: both C-layout structs permit zero initialization; required
    // startup fields are filled before CreateProcessW, which writes pi.
    let mut start: StartupInfoEx = unsafe { std::mem::zeroed() };
    start.startup.cb = size_of::<StartupInfoEx>() as u32;
    start.startup.flags = 0x100;
    start.startup.stdin = handles[0];
    start.startup.stdout = handles[1];
    start.startup.stderr = handles[2];
    start.attributes = attrs;
    let mut pi: ProcessInfo = unsafe { std::mem::zeroed() };
    // The interactive owner's periodic recheck may be cached. Revalidate the
    // exact configuration used for its command line at both launch boundaries.
    if !recheck()
        || session.is_some_and(|config| config.revalidate_launch(env.as_slice()).is_err())
        || Instant::now() >= deadline
        // SAFETY: app/cwd are NUL-terminated UTF-16, line and env are
        // writable NUL-terminated buffers, and startup references the live
        // attribute list and the three live inheritable handles.
        || unsafe {
            CreateProcessW(
                app.as_ptr(),
                line.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                1,
                0x08080404,
                env.as_mut_ptr().cast(),
                cwd.as_ptr(),
                &mut start.startup,
                &mut pi,
            )
        } == 0
    {
        return Err(rejected());
    }
    // SAFETY: successful CreateProcessW returns two fresh owned handles.
    // Wrap each once; job and pipe handles remain live through cleanup.
    let process = unsafe { OwnedHandle::from_raw_handle(pi.process) };
    let main_thread = unsafe { OwnedHandle::from_raw_handle(pi.thread) };
    let mut cleanup = ChildTermination { process: &process, job: &job, armed: true };
    drop(inherited);

    let operation = (|| {
        let mut member = 0;
        if unsafe { IsProcessInJob(process.as_raw_handle(), job_raw, &mut member) } == 0
            || member == 0
            || !same_native_name(image.as_raw_handle() as usize, process.as_raw_handle())
            || !recheck()
            || session.is_some_and(|config| config.revalidate_launch(env.as_slice()).is_err())
            || Instant::now() >= deadline
        {
            return Err(rejected());
        }
        drop(env);
        if let Probe::Goal(goal) = probe {
            if goal.is_preview()
                && (!goal.admit_preview(pi.pid, &process) || !recheck()
                    || goal.interrupted(deadline) || Instant::now() >= deadline)
            {
                return Err(rejected());
            }
        }
        // Once resumption is attempted, an unexpected suspension count or a
        // lost response cannot establish that the settings were untouched.
        if let Probe::PluginDecision(decision) = probe { decision.dispatching(); }
        if let Probe::PluginManage(request) = probe { request.dispatching(); }
        if let Probe::ConfiguredMcpAuth(auth) = probe { auth.dispatched.set(true); }
        if unsafe { ResumeThread(main_thread.as_raw_handle()) } != 1 {
            return Err(rejected());
        }
        running.set(true);
        if let Probe::Goal(goal)=probe {goal.retain_pipe(&stdout)?;goal.started.set(true);}
        let mut io = CatalogIo {
            cli_version: verified.map(VerifiedMuseExecutable::cli_version),
            pipes: Pipes {
                input,
                stdout,
                stderr,
                out: Zeroizing::new(Vec::new()),
                err: Zeroizing::new(Vec::new()),
                delivered: 0,
                limit: match probe {
                    Probe::Skills(_) | Probe::SkillChange(_) | Probe::Turn(_) => 4 * 1024 * 1024,
                    Probe::SavedInventory(_) | Probe::InteractiveSession => 4 * 1024 * 1024,
                    Probe::PluginList | Probe::PluginManage(_) => 4 * 1024 * 1024,
                    Probe::PluginInspect(_) | Probe::PluginDecision(_) => CATALOG_LIMIT,
                    Probe::Catalog | Probe::Account | Probe::InteractiveCapabilities | Probe::Exec(ExecProbe::Echo { .. } | ExecProbe::ReadOnlyEcho | ExecProbe::ChatOnlyEcho) => CATALOG_LIMIT,
                    Probe::ManagedGit(_) => 2*1024*1024,
                    Probe::Login | Probe::SettingsLogin(_) | Probe::ConfiguredMcpAuth(_) => 65536,
                    Probe::Goal(_) => crate::process::MANAGED_COMMAND_OUTPUT_BYTES,
                    _ => OUTPUT_LIMIT,
                },
                stderr_limit:if matches!(probe,Probe::Goal(_) | Probe::ConfiguredMcpAuth(_)){65536}else{OUTPUT_LIMIT},
                deadline,
                recheck: &recheck,
            },
            stage: 0,
            lines: 0,
            buffered_before_request: 0,
            account_read: probe == Probe::Account,
            account_payer: profile.billing_mode()==crate::ordinary_profile::NativeBillingMode::Account,
            interactive_read: matches!(probe, Probe::InteractiveCapabilities | Probe::SavedInventory(_)),
            resume: match probe { Probe::SavedInventory(binding) => Some(binding), _ => None },
        };
        let value = exchange(&mut io)?;
        let completed = if probe==Probe::Account { matches!(io.stage,5|7|9) } else { io.stage == (if io.resume.is_some() {11} else {5}) };
        if duplex && probe != Probe::InteractiveSession && !completed {
            return Err(ProcessError::Rejected);
        }
        // Interactive operations each set a fresh deadline. Shutdown has its
        // own bound independent of the initial connection deadline.
        let deadline=if probe==Probe::Account{Instant::now()+Duration::from_secs(4)}else if probe==Probe::InteractiveSession{Instant::now()+Duration::from_secs(3)}else{deadline};
        if matches!(probe,Probe::InteractiveSession|Probe::Account){io.pipes.deadline=deadline;}
        if terminal.is_none() { io.close_input(); }
        loop {
            let read = io.pipes.poll();
            if let Probe::Goal(goal)=probe {
                goal.capture(&io.pipes.out)?;
                if goal.interrupted(deadline) {return Err(rejected());}
            }
            let (out_end, err_end) = read?;
            if let (Some(terminal), Some(writer)) = (terminal, io.pipes.input.as_mut()) {
                // Do not pass new lines to descendants once the approved root exits.
                // Polling and capture can take time. Recheck before touching stdin.
                if !recheck() || Instant::now() >= deadline {
                    if let Probe::Goal(goal) = probe { goal.interrupted(deadline); }
                    return Err(rejected());
                }
                let Probe::Goal(goal) = probe else { return Err(rejected()) };
                const WAIT_TIMEOUT: u32 = 258;
                if writer_endpoint_closed(writer) || !terminal.pump_if(writer, || {
                    // Ownership checks above can outlast a Stop or the deadline.
                    // Fence each nonblocking write, including partial retries.
                    let running = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_TIMEOUT;
                    running && !goal.interrupted(deadline)
                }) {
                    terminal.finish();
                    io.close_input();
                    if goal.interrupted(deadline) { return Err(rejected()); }
                }
            }
            if duplex {
                if !io.pipes.out.iter().all(u8::is_ascii_whitespace) {
                    return Err(ProcessError::Rejected);
                }
                io.lines += io.pipes.out.iter().filter(|b| **b == b'\n').count();
                if io.lines > CATALOG_LINES {
                    return Err(ProcessError::Rejected);
                }
                io.pipes.delivered += io.pipes.out.len();
                io.pipes.out.clear();
            }
            if unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == 0
                && active(&job)? == 0
                && out_end
                && err_end
            {
                break;
            }
            if Instant::now() >= deadline || !recheck() {
                if let Probe::Goal(goal)=probe {goal.interrupted(deadline);}
                return Err(rejected());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        running.set(false);
        let mut exit = 0;
        if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut exit) } == 0 || !recheck() {
            return Err(rejected());
        }
        if let Probe::Turn(turn) = probe {
            turn.exit_code.set(Some(exit));
            turn.diagnostic
                .set(restricted_turn::stderr_fault(&io.pipes.err));
        } else if let Probe::ManagedGit(git)=probe {git.exit.set(Some(exit));
        } else if let Probe::Goal(goal)=probe {
            goal.exit.set(Some(exit));
            // Direct Node stdout and stderr share the same bounded pipe.
        } else if saved_chat_only && probe == Probe::Exec(ExecProbe::Sandbox) {
            // This CLI reports missing Windows setup as exit 1. Only this
            // exact signed host's diagnostic may reach the readiness parser.
            let text = std::str::from_utf8(&io.pipes.out).map_err(|_| rejected())?;
            if !chat_only::valid_sandbox_result(exit, text, Path::new(name)) {
                return Err(rejected());
            }
        } else if exit != 0 {
            // Project folders in a checkout may share the enclosing repository
            // with their CLI home. Never pass back the private paths on stderr.
            if saved_chat_only && matches!(probe, Probe::Exec(ExecProbe::Echo { shell: false } | ExecProbe::ChatOnlyEcho))
                && std::str::from_utf8(&io.pipes.err).is_ok_and(|s| {
                    s.starts_with("runtime host failed to start: TMPDIR ")
                        && s.trim_end().ends_with("inside the configured workspace or repository")
                })
            {
                return Err(ProcessError::ProfileInsideRepository);
            }
            return Err(rejected());
        }
        Ok((value, io.pipes.out))
    })();
    if let Some(terminal) = terminal { terminal.finish(); }
    if let Err(e) = operation {
        // Observe the exact owned process and whole tree even for a suspended
        // child or a writer that exceeded the bounded output allowance.
        // SAFETY: both handles are still owned and valid. Terminating the root
        // separately covers failure to prove job membership before resume.
        unsafe { TerminateProcess(process.as_raw_handle(), 125); TerminateJobObject(job_raw, 125); }
        let limit = Instant::now() + Duration::from_secs(2);
        loop {
            if unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == 0 && active(&job)? == 0
            {
                if let Probe::Goal(goal) = probe {
                    goal.cleanup_proven.set(true);
                }
                cleanup.armed = false;
                return Err(match (probe, e) {
                    (Probe::Catalog | Probe::InteractiveCapabilities | Probe::Exec(_), ProcessError::Disconnected) => {
                        ProcessError::Rejected
                    }
                    (_, fault) => fault,
                });
            }
            if Instant::now() >= limit {
                return Err(ProcessError::CleanupUnknown);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    cleanup.armed = false;
    operation
}

fn collect_version(
    image: &File,
    app: &Path,
    profile: &CliEnvironment,
    deadline: Instant,
    recheck: impl Fn() -> bool,
) -> Result<Zeroizing<Vec<u8>>, ProcessError> {
    Ok(run_probe(
        image,
        app,
        profile,
        profile.home(),
        deadline,
        recheck,
        Probe::Version,
        |_| Ok(()),
    )?
    .1)
}

#[path = "skill_changes.rs"]
pub(crate) mod skill_changes;
#[path = "plugin_cli.rs"]
pub(in crate::process) mod plugin_cli;

// The caller separately verifies the exact reviewed server configuration.
#[derive(Clone, Copy, PartialEq)]
struct McpAuth<'a> {
    name: &'a str,
    login: bool,
    dispatched: &'a std::cell::Cell<bool>,
}

/// Run exactly one official configured-server OAuth command. The verified
/// executable owns any browser handoff. MuseBench does not consume its output
/// as instructions or URLs, and no provider API payer is injected.
pub(crate) fn configured_mcp_auth(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    name: &str,
    login: bool,
    deadline: Instant,
    current: impl Fn() -> bool,
    admission: impl Fn() -> bool,
) -> Result<(), ProcessError> {
    let now = Instant::now();
    let deadline = deadline.min(now + Duration::from_secs(180));
    if !cfg!(feature = "standalone-image") || now >= deadline || !current()
        || name.len() > 64 || !name.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(ProcessError::Rejected);
    }
    let app = image.checked_application_path(selection).map_err(|_| ProcessError::Rejected)?;
    let admitted = || current() && image.is_current_for(selection) && Instant::now() < deadline;
    let version_deadline = deadline.min(Instant::now() + Duration::from_secs(10));
    let version = collect_version(image.held_image(), app, profile, version_deadline, admitted)
        .map_err(|fault| if fault == ProcessError::CleanupUnknown { fault } else { ProcessError::Rejected })?;
    let version = std::str::from_utf8(&version).map_err(|_| ProcessError::Rejected)?;
    if !musebench_core::runtime_state::matches_muse_version_for(version, image.cli_version())
        || !admitted() || !admission()
    {
        return Err(ProcessError::Rejected);
    }
    let dispatched = std::cell::Cell::new(false);
    let auth = McpAuth { name, login, dispatched: &dispatched };
    let live = || current() && Instant::now() < deadline && if dispatched.get() {
        // Picker admission is needed through launch. Once the authorized
        // process starts, the exact selection remains held for the bounded
        // login operation even if the picker admission timer expires.
        image.owns_selection(selection)
    } else {
        // The exact settings and selection must also survive the version
        // probe and both suspended-process launch checks.
        image.is_current_for(selection) && admission()
    };
    let result = run_probe(image, app, profile, profile.home(), deadline, live,
        Probe::ConfiguredMcpAuth(auth), |_| Ok(()));
    match result {
        Ok(_) if live() && image.check_committed_identity().is_ok() => Ok(()),
        Err(ProcessError::CleanupUnknown) => Err(ProcessError::CleanupUnknown),
        _ if dispatched.get() => Err(ProcessError::Disconnected),
        _ => Err(ProcessError::Rejected),
    }
}

// Do not turn an extended UNC path into a relative path by stripping its prefix.
// Reject it until the CLI has a verified extended-UNC argument contract.
fn skill_workspace_argument(path: &Path) -> Result<String, ProcessError> {
    let text = path.to_str().ok_or(ProcessError::Rejected)?;
    let path = if text.get(..8).is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\")) {
        return Err(ProcessError::Rejected);
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1..3) != Some(b":\\")
            || !rest.as_bytes()[0].is_ascii_alphabetic() {
            return Err(ProcessError::Rejected);
        }
        rest.to_owned()
    } else {
        text.to_owned()
    };
    if path.is_empty() || path.ends_with('\\') || path.chars().any(|c| c == '"' || c.is_control()) {
        return Err(ProcessError::Rejected);
    }
    Ok(path)
}

/// Official Muse inventory. Only this finite listing and the image's version
/// check are admitted. Never opts a workspace into loading trusted project skills.
pub(crate) fn skill_inventory(executable:&VerifiedMuseExecutable,selection:&str,profile:&CliEnvironment,
    workspace:Option<&Path>,deadline:Instant,current:impl Fn()->bool)->Result<serde_json::Value,ProcessError>{
    let app=executable.checked_application_path(selection).map_err(|_|ProcessError::Rejected)?;
    let path = workspace.map(skill_workspace_argument).transpose()?;
    if !current(){return Err(ProcessError::Rejected);}
    let verify=||executable.is_current_for(selection)&&current();
    let version=collect_version(executable.held_image(),app,profile,deadline,verify)?;
    if !musebench_core::runtime_state::matches_muse_version_for(std::str::from_utf8(&version).map_err(|_|ProcessError::Rejected)?,executable.cli_version()){return Err(ProcessError::Rejected);}
    let (_,out)=run_probe(executable.held_image(),app,profile,profile.home(),deadline,verify,Probe::Skills(path.as_deref()),|_|Ok(()))?;
    if !verify(){return Err(ProcessError::Rejected);}
    serde_json::from_slice(&out).map_err(|_|ProcessError::Rejected)
}

pub(in crate::process) fn catalog<T>(
    executable: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
    exchange: impl FnOnce(&mut CatalogIo<'_>) -> Result<T, ProcessError>,
) -> Result<T, ProcessError> {
    let app = executable
        .checked_application_path(selection)
        .map_err(|_| ProcessError::Rejected)?;
    let deadline = deadline.min(Instant::now() + Duration::from_secs(10));
    Ok(run_probe(
        executable,
        app,
        profile,
        cwd,
        deadline,
        || executable.is_current_for(selection) && current(),
        Probe::Catalog,
        exchange,
    )?
    .0)
}

pub(in crate::process) fn check(
    executable: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    deadline: Instant,
) -> Result<bool, ProcessError> {
    check_with_current(executable, selection, profile, deadline, || true)
}

pub(in crate::process) fn check_with_current(
    executable: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    deadline: Instant,
    current: impl Fn() -> bool,
) -> Result<bool, ProcessError> {
    let app = executable
        .checked_chat_or_version_path(selection)
        .map_err(|_| ProcessError::Rejected)?;
    let valid = || executable.is_current_for(selection) && current();
    let out = collect_version(executable.held_image(), app, profile, deadline, valid)?;
    if !valid() || Instant::now() >= deadline {
        return Err(ProcessError::Rejected);
    }
    Ok(executable.version_matches(std::str::from_utf8(&out).map_err(|_| ProcessError::Rejected)?))
}


#[cfg(test)]
mod drain_tests {
    use super::*;

    #[test]
    fn drain_preserves_chunked_output_and_rejects_limit_without_consuming() {
        use std::io::Write;
        let (mut reader, mut writer) = io::pipe().unwrap();
        writer.write_all(b"abcdef").unwrap();
        let mut out = Zeroizing::new(Vec::new());
        assert!(matches!(drain(&mut reader, &mut out, 5), Err(ProcessError::Rejected)));
        assert!(out.is_empty());
        assert!(!drain(&mut reader, &mut out, 6).unwrap());
        assert_eq!(&out[..], b"abcdef");
        drop(writer);
        assert!(drain(&mut reader, &mut out, 6).unwrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_chat_cli_probe_scope_cannot_open_a_shell_or_session() {
        let cwd = Path::new(r"C:\scratch");
        for probe in [
            Probe::InteractiveCapabilities, Probe::InteractiveSession, Probe::Login,
            Probe::PluginList, Probe::Skills(None),
            Probe::Exec(ExecProbe::Echo { shell: true }), Probe::Exec(ExecProbe::ReadOnlyEcho),
        ] {
            assert!(probe.saved_chat_arguments(cwd).is_err());
        }
        for probe in [Probe::Account, Probe::Catalog] {
            let args = probe.saved_chat_arguments(cwd).unwrap();
            assert!(args.starts_with("serve --provider meta --disable-shell --disable-write --no-session-log"));
            assert!(args.contains("--contributor-mode off -c hooks={} -c managed_hooks_path=null"));
            assert!(!args.contains("--disable-sandbox"));
        }
        assert!(Probe::Exec(ExecProbe::Echo { shell: false })
            .saved_chat_arguments(cwd).unwrap().contains("--disable-shell"));
    }

    #[test]
    fn skills_workspace_rejects_unsupported_extended_unc() {
        assert!(skill_workspace_argument(Path::new(r"\\?\UNC\server\share\project")).is_err());
        assert!(skill_workspace_argument(Path::new(r"\\?\unc\server\share\project")).is_err());
        assert_eq!(skill_workspace_argument(Path::new(r"\\?\C:\project")).unwrap(), r"C:\project");
        assert!(skill_workspace_argument(Path::new(r"\\?\Volume{abc}\project")).is_err());
        assert!(skill_workspace_argument(Path::new("C:\\bad\"name")).is_err());
    }


    #[test]
    fn isolated_environment_homepath_is_rooted() {
        let block = isolated_environment_for_home(Path::new(r"C:\fixture\home")).unwrap();
        let entries: Vec<String> = block.split(|unit| *unit == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| String::from_utf16(entry).unwrap()).collect();
        assert!(entries.iter().any(|entry| entry == r"HOMEDRIVE=C:"));
        assert!(entries.iter().any(|entry| entry == r"HOMEPATH=\fixture\home"));
        let root = isolated_environment_for_home(Path::new(r"C:\")).unwrap();
        assert!(root.split(|unit| *unit == 0).any(|entry| String::from_utf16(entry).ok().as_deref() == Some(r"HOMEPATH=\")));
    }

    const HELLO:&[u8]=br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"musebench_catalog","version":"0.1.0"},"capabilities":{"experimentalApi":true,"userInputDialogs":false}}}"#;
    const INITIALIZED: &[u8] = br#"{"jsonrpc":"2.0","method":"initialized"}"#;
    const LIST: &[u8] = br#"{"jsonrpc":"2.0","id":2,"method":"model/list","params":{}}"#;

    #[test]
    fn catalog_job_limits_the_exchange_and_observes_eof_on_inert_peer() {
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        assert!(node.status.success());
        let app = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
        let image = File::open(&app).unwrap();
        let temp =
            std::env::temp_dir().join(format!("musebench-catalog-job-{}", std::process::id()));
        std::fs::create_dir(&temp).unwrap();
        let environment = CliEnvironment::for_fixture(&temp);
        let cwd = temp.join("project");
        std::fs::create_dir(&cwd).unwrap();
        let script = cwd.join("serve");
        let fixture = r#"const assert = require('node:assert/strict');
const readline = require('node:readline');
assert.deepEqual(process.argv.slice(2), ['--provider', 'meta']);
assert.notEqual(process.cwd(), process.env.USERPROFILE);
assert.equal(process.env.META_API_KEY, undefined);
readline.createInterface({input:process.stdin}).on('line', line=>{
  const msg=JSON.parse(line);
  if(msg.method==='initialized')return;
  if(msg.method==='initialize') {
    process.stdout.write('\r\n{"jsonrpc":"2.0","method":"ready"}\n{"id":1}\n{"jsonrpc":"2.0","method":"progress"}\n');
  } else {
    process.stdout.write('  \n'+JSON.stringify({id:msg.id})+'\n');
  }
});"#;
        let exchange = |io: &mut CatalogIo<'_>| {
            io.send_line(HELLO)?;
            assert!(io.receive_line()?.is_empty());
            assert_eq!(
                &**io.receive_line()?,
                br#"{"jsonrpc":"2.0","method":"ready"}"#
            );
            assert_eq!(&**io.receive_line()?, br#"{"id":1}"#);
            io.send_line(INITIALIZED)?;
            io.send_line(LIST)?;
            assert_eq!(
                &**io.receive_line()?,
                br#"{"jsonrpc":"2.0","method":"progress"}"#
            );
            assert_eq!(&**io.receive_line()?, b"  ");
            assert_eq!(&**io.receive_line()?, br#"{"id":2}"#);
            io.close_input();
            Ok(())
        };
        let run = |callback: fn(&mut CatalogIo<'_>) -> Result<(), ProcessError>| {
            run_probe(
                &image,
                &app,
                &environment,
                &cwd,
                Instant::now() + Duration::from_secs(5),
                || true,
                Probe::Catalog,
                callback,
            )
            .map(|v| v.0)
        };
        std::fs::write(&script, fixture).unwrap();
        assert_eq!(run(exchange), Ok(()));
        assert_eq!(
            run(|io| io
                .send_line(br#"{"jsonrpc":"2.0","id":1,"method":"session/start","params":{}}"#)),
            Err(ProcessError::Rejected)
        );
        std::fs::write(
            &script,
            format!("{fixture}\nprocess.stdin.on('end',()=>console.log('unexpected'));"),
        )
        .unwrap();
        assert_eq!(run(exchange), Err(ProcessError::Rejected));
        std::fs::write(&script, "process.stdin.once('data',()=>process.exit(0));").unwrap();
        assert_eq!(run(exchange), Err(ProcessError::Rejected));
        std::fs::write(&script, "process.stdin.resume(); setInterval(()=>{},1000);").unwrap();
        let stopped = run_probe(
            &image,
            &app,
            &environment,
            &cwd,
            Instant::now() + Duration::from_millis(250),
            || true,
            Probe::Catalog,
            |io| {
                io.send_line(HELLO)?;
                io.receive_line()
            },
        );
        assert!(matches!(stopped, Err(ProcessError::Rejected)));
        std::fs::remove_file(script).unwrap();
        std::fs::remove_dir(cwd).unwrap();
        environment.release_fixture();
        std::fs::remove_dir(temp).unwrap();
    }
    #[test]
    fn version_job_runs_only_the_held_fixture_and_observes_its_exit() {
        // Use the same inert Node runtime as the other compatibility tests.
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        assert!(node.status.success());
        let node = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
        let image = File::open(&node).unwrap();
        let tmp =
            std::env::temp_dir().join(format!("musebench-version-job-{}", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        let environment = CliEnvironment::for_fixture(&tmp);
        let result = collect_version(
            &image,
            &node,
            &environment,
            Instant::now() + Duration::from_secs(5),
            || true,
        );
        environment.release_fixture();
        std::fs::remove_dir(&tmp).unwrap();
        let bytes = result.unwrap();
        let version = std::str::from_utf8(&bytes).unwrap().trim();
        assert!(version.starts_with('v') && version[1..].split('.').count() == 3);
        assert!(musebench_core::runtime_state::matches_muse_version(
            "Muse Code CLI v1.4.14 (Windows)\n"
        ));
        assert!(!musebench_core::runtime_state::matches_muse_version(
            "1.4.14\nextra"
        ));
    }
}
