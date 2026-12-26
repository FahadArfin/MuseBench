//! Only the four startup checks performed by the original restricted exec adapter.
use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ExecProbe {
    Sandbox,
    ManagedConfiguration,
    Echo { shell: bool },
    ReadOnlyEcho,
    ChatOnlyEcho,
}
impl ExecProbe {
    pub(super) fn arguments(self, cwd: &Path) -> Result<Cow<'static, str>, ProcessError> {
        match self {
            Self::Sandbox => Ok(Cow::Borrowed("sandbox windows check")),
            Self::ManagedConfiguration => Ok(Cow::Borrowed("config status")),
            Self::ChatOnlyEcho => chat_only::arguments(cwd, false).map(Cow::Owned),
            Self::Echo { .. } | Self::ReadOnlyEcho => {
                let cwd = cwd.to_str().ok_or(ProcessError::Rejected)?;
                // The ordinary owner supplies a directory opened below its project roots.
                // Match the drive spelling returned by Node realpath on Windows.
                let cwd = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
                if cwd.as_bytes().get(1..3) != Some(b":\\")
                    || !cwd.as_bytes()[0].is_ascii_alphabetic()
                    || cwd.contains('"')
                    || cwd.ends_with('\\')
                    || cwd.chars().any(char::is_control)
                {
                    return Err(ProcessError::Rejected);
                }
                let permission = match self {
                    Self::Echo { shell: true } => ":ask-me --no-session-log",
                    Self::Echo { shell: false } => ":ask-me --no-session-log --disable-shell",
                    Self::ReadOnlyEcho => ":read-only --no-session-log --disable-shell --disable-write --contributor-mode off -c run.toolset=[]",
                    _ => unreachable!(),
                };
                Ok(format!("exec --provider echo --json --workspace \"{cwd}\" --permission-profile {permission} --disable-web-tools --disable-reminders --disable-request-user-input --no-foreign-personal-context --max-tool-output-bytes 65536 -c hooks={{}} -c managed_hooks_path=null --max-model-steps 1 -- \"Reply with MUSEBENCH_FORMAT_PROBE_ONLY\"").into())
            }
        }
    }
}

const READY: [(&str, &str); 8] = [
    ("backend", "windows_elevated"),
    ("status", "ready"),
    ("runner_trusted", "true"),
    ("runner_version_matches", "true"),
    ("sandbox_users_ready", "true"),
    ("capabilities_ready", "true"),
    ("restricted_network_required", "true"),
    ("wfp_ready", "true"),
];
pub(super) fn sandbox_ready(text: &str) -> bool {
    let mut seen = [false; READY.len()];
    for line in text.lines().map(str::trim) {
        if let Some((key, value)) = line.split_once('=') {
            if let Some(index) = READY.iter().position(|p| p.0 == key) {
                if seen[index] || READY[index].1 != value {
                    return false;
                }
                seen[index] = true;
            }
        }
    }
    seen.into_iter().all(|value| value)
}
pub(super) fn managed_absent(text: &str) -> bool {
    const PLANES: [&str; 4] = [
        "plane=defaults source_class=system_file state=absent",
        "plane=policy source_class=system_file state=absent",
        "plane=defaults source_class=windows_machine_policy state=absent",
        "plane=policy source_class=windows_machine_policy state=absent",
    ];
    let mut seen = [false; 4];
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("plane="))
    {
        let Some(index) = PLANES.iter().position(|p| *p == line) else {
            return false;
        };
        if seen[index] {
            return false;
        }
        seen[index] = true;
    }
    seen.into_iter().all(|value| value)
}

/// Fixed readiness stages. Never derive user-facing guidance from CLI output.
#[derive(Clone, Copy)]
enum ExecReadinessStage {
    Version,
    Sandbox,
    ManagedSettings,
    RestrictedExecution,
}
impl ExecReadinessStage {
    fn progress(self) -> &'static str {
        match self {
            Self::Version => "Checking the selected Muse CLI version…",
            Self::Sandbox => "Checking Windows sandbox readiness…",
            Self::ManagedSettings => "Checking managed Muse settings…",
            Self::RestrictedExecution => "Checking restricted command execution…",
        }
    }
    fn temporary_chat_guidance(self) -> &'static str {
        match self {
            Self::Version => "The selected Muse CLI version could not be confirmed. Choose the supported Muse CLI again.",
            Self::Sandbox => "Windows sandbox readiness could not be confirmed. Check Muse sandbox setup before reopening temporary chat.",
            Self::ManagedSettings => "Managed Muse settings could not be verified for temporary chat. Review the CLI configuration and applicable managed policy.",
            Self::RestrictedExecution => "Read-only Muse execution readiness could not be confirmed. Check the selected CLI and restricted execution setup.",
        }
    }
}

/// Convert an existing fixed progress label to a generic failure notice.
/// Callers retain the label only while a readiness probe is pending, so a
/// later command failure cannot be mistaken for a failed readiness check.
pub(in crate::process) fn readiness_failure(stage: &str) -> &'static str {
    match stage {
        "Checking the selected Muse CLI version…" =>
            "The selected Muse CLI version or executable could not be verified. Choose a supported Muse CLI again.",
        "Checking Windows sandbox readiness…" =>
            "Windows sandbox readiness could not be verified. Check the Muse sandbox setup.",
        "Checking managed Muse settings…" =>
            "Managed Muse settings could not be verified. Review the CLI configuration and applicable managed policy.",
        "Checking restricted command execution…" =>
            "The restricted Muse execution readiness probe could not be verified. Check the selected CLI and restricted execution setup.",
        _ => "Muse CLI startup readiness could not be verified.",
    }
}

pub(in crate::process) fn exec_readiness(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
) -> Result<bool, ProcessError> {
    exec_readiness_with_progress(image, selection, profile, cwd, deadline, current, |_| {})
}

pub(in crate::process) fn exec_readiness_with_progress(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
    mut report: impl FnMut(&'static str),
) -> Result<bool, ProcessError> {
    if image.saved_chat_only() {
        return Err(ProcessError::Rejected);
    }
    let shell = !path_in_profile(cwd, profile.home())?;
    check_readiness(image, selection, profile, cwd, deadline, current, ExecProbe::Echo { shell },
        |stage| report(stage.progress()))?;
    Ok(shell)
}

pub(in crate::process) enum SavedChatReadiness {
    Ready,
    SetupRequired,
}

/// Only a reviewed draft may enter this path. Tool-free chat still verifies
/// the host, configuration, exact setup status and its own offline echo.
pub(in crate::process) fn saved_chat_readiness_with_progress(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
    chat_only: bool,
    mut report: impl FnMut(&'static str),
) -> Result<SavedChatReadiness, ProcessError> {
    if !image.saved_chat_only() {
        if chat_only {
            return Err(ProcessError::Rejected);
        }
        exec_readiness_with_progress(image, selection, profile, cwd, deadline, current, report)?;
        return Ok(SavedChatReadiness::Ready);
    }
    path_in_profile(cwd, profile.home())?;
    let echo = if chat_only { ExecProbe::ChatOnlyEcho } else { ExecProbe::Echo { shell: false } };
    check_readiness(image, selection, profile, cwd, deadline, current, echo,
        |stage| report(stage.progress()))
}

// Readiness arguments accept local absolute drive paths. Compare whole
// components using Windows ordinal case rules and reject ambiguous spellings.
fn path_in_profile(path: &Path, home: &Path) -> Result<bool, ProcessError> {
    fn parts(path: &Path) -> Result<Vec<String>, ProcessError> {
        let raw = path.to_str().ok_or(ProcessError::Rejected)?;
        let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw).replace('/', "\\");
        let bytes = raw.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || &bytes[1..3] != b":\\" {
            return Err(ProcessError::Rejected);
        }
        let mut result = vec![raw[..2].to_owned()];
        let tail = &raw[3..];
        if !tail.is_empty() {
            for part in tail.split('\\') {
                if part.is_empty() || part == "." || part == ".." || part.ends_with(['.', ' '])
                    || part.chars().any(|c| c.is_control() || matches!(c, ':' | '"' | '*' | '?' | '<' | '>' | '|')) {
                    return Err(ProcessError::Rejected);
                }
                result.push(part.to_owned());
            }
        }
        Ok(result)
    }
    fn equal(a: &str, b: &str) -> Result<bool, ProcessError> {
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            extern "system" {
                fn CompareStringOrdinal(a: *const u16, alen: i32, b: *const u16, blen: i32, ignore: i32) -> i32;
            }
            let a: Vec<u16> = a.encode_utf16().collect();
            let b: Vec<u16> = b.encode_utf16().collect();
            let alen = i32::try_from(a.len()).map_err(|_| ProcessError::Rejected)?;
            let blen = i32::try_from(b.len()).map_err(|_| ProcessError::Rejected)?;
            match unsafe { CompareStringOrdinal(a.as_ptr(), alen, b.as_ptr(), blen, 1) } {
                2 => Ok(true), 1 | 3 => Ok(false), _ => Err(ProcessError::Rejected),
            }
        }
        #[cfg(not(windows))]
        { Ok(a == b) }
    }
    let path = parts(path)?;
    let home = parts(home)?;
    if path.len() < home.len() { return Ok(false); }
    for (a, b) in path.iter().zip(&home) {
        if !equal(a, b)? { return Ok(false); }
    }
    Ok(true)
}

#[cfg(all(test, windows))]
#[test]
fn readiness_profile_uses_ordinal_components_and_rejects_ambiguous_paths() {
    let home = Path::new(r"C:\Users\Éva");
    assert!(path_in_profile(Path::new(r"\\?\c:\users\éva\project"), home).unwrap());
    assert!(path_in_profile(home, home).unwrap());
    assert!(!path_in_profile(Path::new(r"C:\Users\Évan\project"), home).unwrap());
    assert!(path_in_profile(Path::new(r"C:\Users\Éva\..\other"), home).is_err());
    assert!(path_in_profile(Path::new(r"C:\Users\Éva.\project"), home).is_err());
    assert!(path_in_profile(Path::new(r"relative"), home).is_err());
}

pub(in crate::process) fn temporary_chat_readiness_with_guidance(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
    mut report: impl FnMut(&'static str, &'static str),
) -> Result<(), ProcessError> {
    check_readiness(image, selection, profile, cwd, deadline, current, ExecProbe::ReadOnlyEcho,
        |stage| report(stage.progress(), stage.temporary_chat_guidance())).map(|_| ())
}

fn check_readiness(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
    echo: ExecProbe,
    mut report: impl FnMut(ExecReadinessStage),
) -> Result<SavedChatReadiness, ProcessError> {
    if image.saved_chat_only() && !matches!(echo, ExecProbe::Echo { shell: false } | ExecProbe::ChatOnlyEcho) {
        return Err(ProcessError::Rejected);
    }
    let mut setup_required = false;
    let current = || image.is_current_for(selection) && current();
    let steps = [
        Probe::Version,
        Probe::Exec(ExecProbe::Sandbox),
        Probe::Exec(ExecProbe::ManagedConfiguration),
        Probe::Exec(echo),
    ];
    for step in steps {
        if setup_required && step == Probe::Exec(echo) && echo != ExecProbe::ChatOnlyEcho {
            return Ok(SavedChatReadiness::SetupRequired);
        }
        // Fixed text only. Never include probe output, paths, or account data.
        report(match step {
            Probe::Version => ExecReadinessStage::Version,
            Probe::Exec(ExecProbe::Sandbox) => ExecReadinessStage::Sandbox,
            Probe::Exec(ExecProbe::ManagedConfiguration) => ExecReadinessStage::ManagedSettings,
            Probe::Exec(ExecProbe::Echo { .. } | ExecProbe::ReadOnlyEcho | ExecProbe::ChatOnlyEcho) => ExecReadinessStage::RestrictedExecution,
            _ => return Err(ProcessError::Rejected),
        });
        let path = image
            .checked_chat_or_version_path(selection)
            .map_err(|_| ProcessError::Rejected)?;
        let output = run_probe(
            image,
            path,
            profile,
            cwd,
            deadline.min(Instant::now() + Duration::from_secs(10)),
            &current,
            step,
            |_| Ok(()),
        )
        .map_err(|error| match error {
            // run_probe returns a pipe failure only after observing the owned
            // process and all descendants gone; it returns CleanupUnknown otherwise.
            ProcessError::Disconnected => ProcessError::Rejected,
            error => error,
        })?
        .1;
        let text = std::str::from_utf8(&output).map_err(|_| ProcessError::Rejected)?;
        let valid = match step {
            Probe::Version => image.version_matches(text),
            Probe::Exec(ExecProbe::Sandbox) => {
                setup_required = image.saved_chat_only() && chat_only::setup_required(text, path);
                if echo == ExecProbe::ChatOnlyEcho {
                    setup_required
                } else {
                    setup_required || sandbox_ready(text)
                }
            }
            Probe::Exec(ExecProbe::ManagedConfiguration) => managed_absent(text),
            Probe::Exec(ExecProbe::ChatOnlyEcho) => chat_only::verify_echo(&output),
            Probe::Exec(ExecProbe::Echo { .. } | ExecProbe::ReadOnlyEcho) => {
                musebench_core::exec_events::verify_echo(&output).is_ok()
            }
            // Only the fixed readiness probes above can establish readiness.
            // A management or session response cannot satisfy this gate.
            _ => return Err(ProcessError::Rejected),
        };
        if !valid || !current() {
            return Err(ProcessError::Rejected);
        }
    }
    Ok(SavedChatReadiness::Ready)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_requires_unique_positive_sandbox_and_managed_evidence() {
        let ready = READY
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(sandbox_ready(&ready));
        assert!(!sandbox_ready(
            &ready.replace("wfp_ready=true", "wfp_ready=false")
        ));
        assert!(!sandbox_ready(&format!(
            "{ready}\nbackend=windows_elevated"
        )));
        let managed = ["defaults", "policy"]
            .into_iter()
            .flat_map(|plane| {
                ["system_file", "windows_machine_policy"]
                    .map(move |source| format!("plane={plane} source_class={source} state=absent"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(managed_absent(&managed));
        assert!(!managed_absent(
            &managed.replace("state=absent", "state=present")
        ));
        assert!(!managed_absent(&format!(
            "{managed}\nplane=policy source_class=other state=absent"
        )));
        let args = ExecProbe::Echo { shell: false }
            .arguments(Path::new(r"\\?\C:\ordinary space\project"))
            .unwrap();
        assert!(args.contains(r#"--workspace "C:\ordinary space\project" --permission-profile :ask-me --no-session-log --disable-shell --disable-web-tools"#));
        assert!(
            args.ends_with(r#"--max-model-steps 1 -- "Reply with MUSEBENCH_FORMAT_PROBE_ONLY""#)
        );
        assert!(ExecProbe::Echo { shell: true }
            .arguments(Path::new(r#"C:\invalid"\project"#))
            .is_err());
    }
    #[test]
    fn fixed_readiness_job_runs_only_its_inert_peer_with_eof() {
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        assert!(node.status.success());
        let app = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
        let image = File::open(&app).unwrap();
        let dir =
            std::env::temp_dir().join(format!("musebench-exec-readiness-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let profile = dir.join("cli profile");
        let cwd = dir.join("project space");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir(&profile).unwrap();
        let environment = CliEnvironment::for_fixture(&profile);
        // A test-only Node script with the fixed first argument as its filename;
        // the product entry point still requires a verified Muse executable.
        let fixture = cwd.join("exec");
        std::fs::write(&fixture,r#"
const assert=require('node:assert/strict');
const args=process.argv.slice(2);
assert.deepEqual(args,['--provider','echo','--json','--workspace',process.cwd(),'--permission-profile',':ask-me','--no-session-log','--disable-web-tools','--disable-reminders','--disable-request-user-input','--no-foreign-personal-context','--max-tool-output-bytes','65536','-c','hooks={}','-c','managed_hooks_path=null','--max-model-steps','1','--','Reply with MUSEBENCH_FORMAT_PROBE_ONLY']);
assert.notEqual(process.env.USERPROFILE,process.cwd());
assert.equal(process.env.META_API_KEY,undefined);
const fs=require('node:fs'), path=require('node:path'), env=process.env;
assert.equal(env.MUSE_HOME,undefined);
assert.equal(env.HOME,env.USERPROFILE);
assert.equal(env.HOMEDRIVE,path.parse(env.HOME).root.slice(0,2));
assert.equal(env.HOMEDRIVE+env.HOMEPATH,env.HOME);
assert.equal(env.PATH,path.join(env.SystemRoot,'System32'));
assert.equal(env.COMSPEC,path.join(env.PATH,'cmd.exe'));
assert.equal(env.SystemDrive,path.parse(env.SystemRoot).root.slice(0,2));
assert.equal(fs.statSync(env.COMSPEC).isFile(),true);
for(const [key,dir] of Object.entries({APPDATA:'Roaming',LOCALAPPDATA:'Local',XDG_CONFIG_HOME:'.config',XDG_DATA_HOME:'.local/share',XDG_CACHE_HOME:'.cache',TEMP:'temp',TMP:'temp'})){
 assert.equal(env[key],path.join(env.HOME,dir));
 assert.equal(fs.lstatSync(env[key]).isDirectory(),true);
}
const scratch=path.join(env.TEMP,'temporary-data');
fs.writeFileSync(scratch,'inert');fs.unlinkSync(scratch);
assert.throws(()=>fs.renameSync(env.TEMP,env.TEMP+'-replaced'));
const run_stream={kind:'run',id:'fixture-run'}, command_id='fixture-command';
const rows=[
 ['runtime.command.accepted',{kind:'command_accepted',command_kind:'turn.submit',command_id}],
 ['session.run.linked',{kind:'session_run_linked',command_id,run_stream}],
 ['run.model.configured',{kind:'run_model_configured',command_id,run_stream,provider_id:'echo',model_id:'echo'}],
 ['run.lifecycle.started',{kind:'run_started',command_id,run_stream}],
 ['run.terminal.completed',{kind:'run_terminal',command_id,run_stream,terminal:'completed',text:'fixture observed EOF'}],
];
process.stdin.resume().on('end',()=>rows.forEach(([payload_type,payload],i)=>{
  console.log(JSON.stringify({schema_version:1,payload_schema_version:1,id:'event-'+i,
    stream:{kind:'session',id:'fixture-session'},sequence:i+1,recorded_at:i+1,record_type:'event',
    durability:'durable',causation_id:command_id,payload_type,payload}));
}));
"#).unwrap();
        let result = run_probe(
            &image,
            &app,
            &environment,
            &cwd,
            Instant::now() + Duration::from_secs(4),
            || true,
            Probe::Exec(ExecProbe::Echo { shell: true }),
            |_| Ok(()),
        );
        std::fs::remove_file(fixture).unwrap();
        std::fs::remove_dir(cwd).unwrap();
        environment.release_fixture();
        std::fs::remove_dir(profile).unwrap();
        std::fs::remove_dir(dir).unwrap();
        let output = result.unwrap().1;
        assert!(musebench_core::exec_events::verify_echo(&output).is_ok());
        let wrong_peer = std::str::from_utf8(&output)
            .unwrap()
            .replace(r#""provider_id":"echo""#, r#""provider_id":"meta""#);
        assert!(musebench_core::exec_events::verify_echo(wrong_peer.as_bytes()).is_err());
    }
}
