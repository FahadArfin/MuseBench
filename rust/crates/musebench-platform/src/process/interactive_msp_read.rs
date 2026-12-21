//! Fixed identity and permission reads for an explicitly selected Windows interactive host.
use super::*;
use musebench_core::msp_handshake::{Handshake, ReadResult};
#[cfg(test)]
use musebench_core::msp_handshake::{CURRENT_FINGERPRINT, CURRENT_VERSION, FINGERPRINT, VERSION};

// These are the original interactive serve arguments with Full access explicitly
// selected, default billing, no approved workspace trust, and an empty hook set.
pub(super) const SERVE_ARGS: &str =
    "serve --disable-sandbox -c hooks={} -c managed_hooks_path=null -c tools.web_fetch.enabled=false";

/// Mirror nativeHooks(..., "win32"). Encode the whole configuration as one
/// argument to the already verified CLI. Neither the broker nor the desktop
/// interprets the user's commands.
pub(super) fn reviewed_arguments(
    config: &crate::ordinary_profile::ExecConfig,
) -> Result<std::borrow::Cow<'static, str>, ProcessError> {
    let rows = config.reviewed_hooks();
    let trust_workspace = config.trust_workspace();
    if rows.is_empty() && !trust_workspace { return Ok(SERVE_ARGS.into()); }
    if !cfg!(feature = "standalone-image") || rows.len() > 6 {
        return Err(ProcessError::Rejected);
    }
    let mut events = std::collections::BTreeMap::<&str, Vec<serde_json::Value>>::new();
    for hook in rows {
        if !hook.enabled || !matches!(hook.event.as_str(), "UserPromptSubmit" | "Stop")
            || !(1..=30).contains(&hook.timeout) || hook.command.trim().is_empty()
            || hook.command.encode_utf16().count() > 1500 || hook.command.contains(['\r','\n','\0'])
        {
            return Err(ProcessError::Rejected);
        }
        events.entry(hook.event.as_str()).or_default().push(serde_json::json!({
            "hooks":[{"type":"command","commandWindows":hook.command,"timeout":hook.timeout}]
        }));
    }
    let mut args = String::from("serve --disable-sandbox");
    // The pinned session review is the only source of workspace trust. Approval
    // for hooks or Full access by itself never enables project instructions.
    if trust_workspace {
        args.push_str(" --trust-workspace");
    }
    args.push_str(" -c");
    if rows.is_empty() {
        args.push_str(" hooks={}");
    } else {
        let json = serde_json::to_string(&events).map_err(|_| ProcessError::Rejected)?;
        restricted_turn::push_arg(&mut args, &format!("hooks={json}"));
    }
    args.push_str(" -c managed_hooks_path=null -c tools.web_fetch.enabled=false");
    Ok(args.into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MspCapabilityReceipt {
    pub host_version: &'static str,
    pub schema_fingerprint: &'static str,
    pub session_mcp: bool,
    pub sandbox_available: bool,
    pub ask_me_available: bool,
}

fn exchange(io: &mut CatalogIo<'_>) -> Result<(Handshake, MspCapabilityReceipt), ProcessError> {
    let rejected = |_| ProcessError::Rejected;
    let send = |io: &mut CatalogIo<'_>, frame: &[u8]| {
        io.send_line(frame.strip_suffix(b"\n").ok_or(ProcessError::Rejected)?)
    };
    let mut peer = io.handshake()?;
    send(io, &peer.initialize_restricted_runtime().map_err(rejected)?)?;
    let mut advertised = None;
    loop {
        let mut line = io.receive_line()?;
        line.push(b'\n');
        if let Some(initialized) = peer.receive(&line).map_err(rejected)? {
            // The protocol parser verified server version, schema, experimental
            // capabilities and this request ID. Keep only these non-sensitive flags.
            let reply: serde_json::Value =
                serde_json::from_slice(&line).map_err(|_| ProcessError::Rejected)?;
            let host = &reply["result"];
            if host["platformFamily"] != "windows" || host["platformOs"] != "windows" {
                return Err(ProcessError::Rejected);
            }
            let caps = host["grantedCapabilities"]
                .as_array()
                .ok_or(ProcessError::Rejected)?;
            advertised = Some((
                caps.iter().any(|cap| cap == "sessionMcp"),
                host["sandboxAvailability"] == "available",
            ));
            send(io, initialized)?;
            send(io, &peer.list_permission_profiles().map_err(rejected)?)?;
        }
        if let Some(result) = peer.take_read_result() {
            let ReadResult::Permission(Ok(ask_me_available)) = result else {
                return Err(ProcessError::Rejected);
            };
            let (session_mcp, sandbox_available) = advertised.ok_or(ProcessError::Rejected)?;
            peer.begin_close().map_err(rejected)?;
            io.close_input();
            let host_version = peer.host_version();
            let schema_fingerprint = peer.schema_fingerprint();
            return Ok((
                peer,
                MspCapabilityReceipt {
                    host_version,
                    schema_fingerprint,
                    session_mcp,
                    sandbox_available,
                    ask_me_available,
                },
            ));
        }
    }
}

pub(in crate::process) fn read_interactive_capabilities(
    executable: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    deadline: Instant,
    current: impl Fn() -> bool,
) -> Result<MspCapabilityReceipt, ProcessError> {
    if deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(30) {
        return Err(ProcessError::Rejected);
    }
    let app = executable
        .checked_application_path(selection)
        .map_err(|_| ProcessError::Rejected)?;
    let valid = || executable.is_current_for(selection) && current();
    for probe in [Probe::Version, Probe::Exec(ExecProbe::ManagedConfiguration)] {
        let (_, output) = run_probe(
            executable.held_image(),
            app,
            profile,
            cwd,
            deadline,
            &valid,
            probe,
            |_| Ok(()),
        )?;
        let text = std::str::from_utf8(&output).map_err(|_| ProcessError::Rejected)?;
        let verified = match probe {
            Probe::Version => musebench_core::runtime_state::matches_muse_version_for(text, executable.cli_version()),
            _ => exec_readiness_job::managed_absent(text),
        };
        if !verified {
            return Err(ProcessError::Rejected);
        }
    }
    let ((mut peer, receipt), _) = run_probe(
        executable,
        app,
        profile,
        cwd,
        deadline,
        &valid,
        Probe::InteractiveCapabilities,
        exchange,
    )?;
    // run_probe observes both streams at EOF, a zero root exit and zero live
    // Job members. A cancelled, silent, or unreaped peer supplies no receipt.
    peer.eof().map_err(|_| ProcessError::Rejected)?;
    peer.finish(true).map_err(|_| ProcessError::Rejected)?;
    if !valid() {
        return Err(ProcessError::Rejected);
    }
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interactive_capabilities_require_real_frames_and_clean_job_exit() {
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        assert!(node.status.success());
        let app = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
        let image = File::open(&app).unwrap();
        let temp = std::env::temp_dir().join(format!("musebench-msp-cap-{}", std::process::id()));
        std::fs::create_dir(&temp).unwrap();
        let env = CliEnvironment::for_fixture(&temp);
        let cwd = temp.join("project");
        std::fs::create_dir(&cwd).unwrap();
        let script = cwd.join("serve");
        let fixture = r#"const assert=require('node:assert/strict'),readline=require('node:readline');
assert.deepEqual(process.argv.slice(2),['--disable-sandbox','-c','hooks={}','-c','managed_hooks_path=null','-c','tools.web_fetch.enabled=false']);
assert.equal(process.env.HOME,process.env.USERPROFILE);
const frames=readline.createInterface({input:process.stdin});let step=0;
frames.on('line',s=>{
 const m=JSON.parse(s);step++;
 if(step===1){assert.equal(m.method,'initialize');assert.deepEqual(m.params,{clientInfo:{name:'musebench',version:'0.1.0'},capabilities:{experimentalApi:true,userInputDialogs:true,requestedCapabilities:['sessionMcp']}});
  console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{serverInfo:{name:'inert peer',version:'HOST_VERSION'},platformFamily:'windows',platformOs:'windows',museHome:'fixture',userAgent:'fixture',experimentalApi:true,schema:{version:1,fingerprint:'HOST_FINGERPRINT',compatibilityEpoch:HOST_EPOCH},grantedCapabilities:['sessionMcp'],sandboxAvailability:'unavailable'}}));}
 else if(step===2){assert.deepEqual(m,{jsonrpc:'2.0',method:'initialized'});}
 else {assert.equal(step,3);assert.deepEqual(m,{jsonrpc:'2.0',id:2,method:'permissionProfile/list',params:{}});
  console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{profiles:[{profileId:':ask-me',available:true,reviewerAuthority:'human'}]}}));}
});
frames.on('close',()=>assert.equal(step,3));"#;
        let probe = |version: &'static str| {
            let ((mut peer, receipt), _) = run_probe(
                &image,
                &app,
                &env,
                &cwd,
                Instant::now() + Duration::from_secs(8),
                || true,
                Probe::InteractiveCapabilities,
                |io| { io.cli_version = Some(version); exchange(io) },
            )?;
            peer.eof()
                .and_then(|()| peer.finish(true))
                .map_err(|_| ProcessError::Rejected)?;
            Ok(receipt)
        };
        let legacy = fixture.replace("HOST_VERSION", VERSION).replace("HOST_FINGERPRINT", FINGERPRINT).replace("HOST_EPOCH", "1");
        std::fs::write(&script, &legacy).unwrap();
        let expected = MspCapabilityReceipt {
            host_version: VERSION,
            schema_fingerprint: FINGERPRINT,
            session_mcp: true,
            sandbox_available: false,
            ask_me_available: true,
        };
        assert_eq!(probe(VERSION), Ok(expected));
        let current = fixture.replace("HOST_VERSION", CURRENT_VERSION)
            .replace("HOST_FINGERPRINT", CURRENT_FINGERPRINT).replace("HOST_EPOCH", "2");
        std::fs::write(&script, &current).unwrap();
        assert_eq!(probe(CURRENT_VERSION), Ok(MspCapabilityReceipt {
            host_version: CURRENT_VERSION, schema_fingerprint: CURRENT_FINGERPRINT,
            session_mcp: true, sandbox_available: false, ask_me_available: true,
        }));
        for bad in [current.replace(CURRENT_VERSION, VERSION),
            current.replace(CURRENT_FINGERPRINT, FINGERPRINT),
            current.replace("compatibilityEpoch:2", "compatibilityEpoch:3")] {
            std::fs::write(&script, bad).unwrap();
            assert!(probe(CURRENT_VERSION).is_err());
        }
        std::fs::write(
            &script,
            legacy.replace(FINGERPRINT, "mismatching-provider"),
        )
        .unwrap();
        assert_eq!(probe(VERSION), Err(ProcessError::Rejected));
        std::fs::write(
            &script,
            legacy.replace("()=>assert.equal(step,3)", "()=>{process.exitCode=7}"),
        )
        .unwrap();
        assert_eq!(probe(VERSION), Err(ProcessError::Rejected));
        drop(env);
        std::fs::remove_dir_all(temp).unwrap();
    }
}
