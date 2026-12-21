//! Fixed plugin inventory, package management and individual capability decisions.
//! The profile owner handles admission, grant revocation and response matching.
use super::*;
use std::cell::Cell;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            GetDriveTypeW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        },
    },
};

// Match pluginPart and pluginCapabilityId in src/runtime/plugin-capabilities.mjs.
// The two parts have independent limits. The middle token is not a free-form
// plugin kind, and neither part may supply a flag, colon or traversal.
fn plugin_part(value: &str) -> bool {
    value.len() <= 200
        && value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        && !value.contains("..")
}

fn capability_id(value: &str) -> bool {
    if value.len() > "plugin::mcp_server:".len() + 400 { return false; }
    let mut parts = value.split(':');
    parts.next() == Some("plugin")
        && parts.next().is_some_and(plugin_part)
        && matches!(parts.next(), Some("mcp_server" | "hook"))
        && parts.next().is_some_and(plugin_part)
        && parts.next().is_none()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Inspect<'a>(&'a str);

impl Inspect<'_> {
    pub(super) fn arguments(self) -> String {
        let mut args = String::from("plugins inspect");
        restricted_turn::push_arg(&mut args, self.0);
        args.push_str(" --json");
        args
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Decision<'a> {
    stable_id: &'a str,
    approve: bool,
    dispatched: &'a Cell<bool>,
}

impl Decision<'_> {
    pub(super) fn arguments(self) -> String {
        let mut args = String::from(if self.approve { "plugins approve" } else { "plugins reject" });
        restricted_turn::push_arg(&mut args, self.stable_id);
        args.push_str(" --json");
        args
    }

    pub(super) fn dispatching(self) {
        self.dispatched.set(true);
    }
}

/// Perform one approved CLI decision. Rejected is reserved for a command
/// that never reached dispatch. Disconnected and CleanupUnknown must be
/// reconciled from fresh settings, without retrying the decision.
pub(crate) fn plugin_decide(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    stable_id: &str,
    approve: bool,
    deadline: Instant,
    active: impl Fn() -> bool,
) -> Result<Vec<u8>, ProcessError> {
    if !cfg!(feature = "standalone-image") || !capability_id(stable_id) {
        return Err(ProcessError::Rejected);
    }
    let dispatched = Cell::new(false);
    let decision = Decision { stable_id, approve, dispatched: &dispatched };
    run_plugin_probe(image, selection, profile, Probe::PluginDecision(decision), deadline, active)
        .map_err(|error| match error {
            ProcessError::CleanupUnknown => ProcessError::CleanupUnknown,
            _ if dispatched.get() => ProcessError::Disconnected,
            _ => ProcessError::Rejected,
        })
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PluginOperation<'a> {
    Validate(&'a Path),
    Install(&'a Path),
    Enable(&'a str),
    Disable(&'a str),
    Remove(&'a str),
}

// Package IDs follow idOK in electron/customize.mjs. A namespace separator
// is allowed here, unlike the parts of a capability ID.
fn package_id(value: &str) -> bool {
    value.len() <= 200
        && value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
        && !value.contains("..")
}

fn package_path(path: &Path) -> Result<&str, ProcessError> {
    let raw = path.to_str().ok_or(ProcessError::Rejected)?;
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    if !raw.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        || raw.as_bytes().get(1..3) != Some(b":\\")
        || raw.encode_utf16().count() > 8192
        || raw[3..].chars().any(|c| c.is_control() || "<>:\"|?*/".contains(c))
        || raw[3..].split('\\').any(|part| {
            let base = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
            part.is_empty() || part.ends_with([' ', '.'])
                || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
                || base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT"))
                    .is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
        })
    {
        return Err(ProcessError::Rejected);
    }
    let root: Vec<_> = raw[..3].encode_utf16().chain(Some(0)).collect();
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != 3 {
        return Err(ProcessError::Rejected);
    }
    Ok(raw)
}

fn hold_directory(path: &Path) -> Result<File, ProcessError> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|_| ProcessError::Rejected)?;
    let meta = file.metadata().map_err(|_| ProcessError::Rejected)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(ProcessError::Rejected);
    }
    Ok(file)
}

fn directory_id(file: &File) -> Result<(u32, u32, u32), ProcessError> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| ProcessError::Rejected)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
    {
        return Err(ProcessError::Rejected);
    }
    Ok((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

// This holds the route to the caller's selected package, from the fixed drive
// root to the leaf. The caller retains the picker grant and reviewed contents.
struct FolderPins<'a> {
    path: &'a Path,
    chain: Vec<File>,
    identity: (u32, u32, u32),
}

impl<'a> FolderPins<'a> {
    fn take(path: &'a Path, current: impl Fn() -> bool) -> Result<Self, ProcessError> {
        let ancestors: Vec<_> = path.ancestors().collect();
        if ancestors.len() > 256 { return Err(ProcessError::Rejected); }
        let mut chain = Vec::with_capacity(ancestors.len());
        for part in ancestors.into_iter().rev() {
            if !current() { return Err(ProcessError::Rejected); }
            chain.push(hold_directory(part)?);
        }
        let leaf = chain.last().ok_or(ProcessError::Rejected)?;
        let identity = directory_id(leaf)?;
        let mut canonical = vec![0u16; 8192 + 5];
        let length = unsafe {
            GetFinalPathNameByHandleW(leaf.as_raw_handle(), canonical.as_mut_ptr(), canonical.len() as u32, 0)
        } as usize;
        if length == 0 || length >= canonical.len() { return Err(ProcessError::Rejected); }
        let name = String::from_utf16(&canonical[..length]).map_err(|_| ProcessError::Rejected)?;
        if !name.strip_prefix(r"\\?\").is_some_and(|s| s.eq_ignore_ascii_case(path.to_str().unwrap_or_default())) {
            return Err(ProcessError::Rejected);
        }
        Ok(Self { path, chain, identity })
    }

    fn current(&self) -> bool {
        self.chain.iter().all(|dir| dir.metadata().is_ok_and(|meta| {
            meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        })) && hold_directory(self.path).and_then(|file| directory_id(&file)).ok() == Some(self.identity)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Management<'a> {
    operation: PluginOperation<'a>,
    argument: &'a str,
    dispatched: &'a Cell<bool>,
}

impl Management<'_> {
    pub(super) fn arguments(self) -> String {
        let mut args = String::from(match self.operation {
            PluginOperation::Validate(_) => "plugins validate",
            PluginOperation::Install(_) => "plugins install",
            PluginOperation::Enable(_) => "plugins enable",
            PluginOperation::Disable(_) => "plugins disable",
            PluginOperation::Remove(_) => "plugins remove",
        });
        restricted_turn::push_arg(&mut args, self.argument);
        if matches!(self.operation, PluginOperation::Install(_)) { args.push_str(" --scope user"); }
        args.push_str(" --json");
        args
    }

    pub(super) fn dispatching(self) {
        if !matches!(self.operation, PluginOperation::Validate(_)) { self.dispatched.set(true); }
    }
}

/// Submit at most one reviewed operation. The owner must compare the response
/// and resulting inventory with its review before accepting any change.
pub(crate) fn plugin_manage(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    operation: PluginOperation<'_>,
    deadline: Instant,
    active: impl Fn() -> bool,
) -> Result<Vec<u8>, ProcessError> {
    let deadline = deadline.min(Instant::now() + Duration::from_secs(30));
    let current = || Instant::now() < deadline && image.is_current_for(selection) && active();
    if !cfg!(feature = "standalone-image") || !current() { return Err(ProcessError::Rejected); }
    let (argument, pins) = match operation {
        PluginOperation::Validate(path) | PluginOperation::Install(path) => {
            let arg = package_path(path)?;
            (arg, Some(FolderPins::take(Path::new(arg), current)?))
        }
        PluginOperation::Enable(id) | PluginOperation::Disable(id) | PluginOperation::Remove(id) => {
            if !package_id(id) { return Err(ProcessError::Rejected); }
            (id, None)
        }
    };
    let dispatched = Cell::new(false);
    let request = Management { operation, argument, dispatched: &dispatched };
    let guard = || active() && pins.as_ref().is_none_or(FolderPins::current);
    run_plugin_probe(image, selection, profile, Probe::PluginManage(request), deadline, guard)
        .map_err(|error| match error {
            ProcessError::CleanupUnknown => ProcessError::CleanupUnknown,
            _ if dispatched.get() => ProcessError::Disconnected,
            _ => ProcessError::Rejected,
        })
}

/// The list operation takes no plugin ID, flags, workspace or caller-supplied
/// arguments. The profile owner validates its bounded JSON against the inventory.
pub(crate) fn plugin_list(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    deadline: Instant,
    active: impl Fn() -> bool,
) -> Result<Vec<u8>, ProcessError> {
    run_plugin_probe(image, selection, profile, Probe::PluginList, deadline, active)
}

/// Return only bounded stdout. The owner checks the JSON against the
/// installed record and current settings before exposing any capabilities.
pub(crate) fn plugin_inventory(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    id: &str,
    deadline: Instant,
    active: impl Fn() -> bool,
) -> Result<Vec<u8>, ProcessError> {
    if !plugin_part(id) {
        return Err(ProcessError::Rejected);
    }
    run_plugin_probe(image, selection, profile, Probe::PluginInspect(Inspect(id)), deadline, active)
}

fn run_plugin_probe(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    probe: Probe<'_>,
    deadline: Instant,
    active: impl Fn() -> bool,
) -> Result<Vec<u8>, ProcessError> {
    // The version probe and plugin request share a single time budget,
    // image binding, cancellation guard and isolated profile environment.
    let now = Instant::now();
    let deadline = deadline.min(now + Duration::from_secs(30));
    if !matches!(probe, Probe::PluginList | Probe::PluginInspect(_) | Probe::PluginDecision(_) | Probe::PluginManage(_))
        || now >= deadline || !active()
    {
        return Err(ProcessError::Rejected);
    }
    let app = image.checked_application_path(selection).map_err(|_| ProcessError::Rejected)?;
    let current = || Instant::now() < deadline && active() && image.is_current_for(selection);
    let version = collect_version(image.held_image(), app, profile, deadline, current)?;
    let version = std::str::from_utf8(&version).map_err(|_| ProcessError::Rejected)?;
    if !musebench_core::runtime_state::matches_muse_version_for(version, image.cli_version()) || !current() {
        return Err(ProcessError::Rejected);
    }
    let (_, mut stdout) = run_probe(
        image.held_image(),
        app,
        profile,
        profile.home(),
        deadline,
        current,
        probe,
        |_| Ok(()),
    )?;
    if !current() || Instant::now() >= deadline {
        return Err(ProcessError::Rejected);
    }
    Ok(std::mem::take(&mut *stdout))
}
