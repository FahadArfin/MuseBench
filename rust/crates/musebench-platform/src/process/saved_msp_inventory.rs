//! A bounded restore/read/close exchange for an existing, explicitly selected session.
use super::*;
use musebench_core::{
    msp_handshake::{AppSessionConfig, Handshake, ReadResult},
    msp_inventory::Inventory,
};
use serde_json::{Value, json};

#[derive(PartialEq)]
pub(super) struct Binding<'a> {
    pub(super) app: &'a Path,
    pub(super) session: &'a str,
    pub(super) command: &'a str,
}

impl Binding<'_> {
    /// Independently constrain the bytes crossing the OS pipe. No caller-supplied
    /// command, extension, credential, turn or child action can be added here.
    pub(super) fn outbound(&self, stage: u8) -> Result<Value, ProcessError> {
        Ok(match stage {
            5 => json!({"jsonrpc":"2.0","id":3,"method":"session/resume","params":{
                "sessionId":self.session,"excludeItems":false,"history":"snapshot","commandId":self.command,
                "config":AppSessionConfig::for_app(self.app).map_err(|_|ProcessError::Rejected)?}}),
            7 => {
                json!({"jsonrpc":"2.0","id":4,"method":"session/read","params":{"sessionId":self.session}})
            }
            9 => {
                json!({"jsonrpc":"2.0","id":5,"method":"mcpServer/list","params":{"sessionId":self.session}})
            }
            _ => return Err(ProcessError::Rejected),
        })
    }
}

fn command_id() -> Result<String, ProcessError> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ms = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ProcessError::Rejected)?
            .as_millis(),
    )
    .map_err(|_| ProcessError::Rejected)?;
    if ms >> 48 != 0 {
        return Err(ProcessError::Rejected);
    }
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| ProcessError::Rejected)?;
    bytes[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    bytes[6] = bytes[6] & 15 | 0x70;
    bytes[8] = bytes[8] & 63 | 0x80;
    let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn exchange(
    mut peer: Handshake,
    io: &mut CatalogIo<'_>,
    binding: &Binding<'_>,
    cwd: &str,
    still_selected: &dyn Fn() -> bool,
) -> Result<(Handshake, Inventory), ProcessError> {
    let rejected = |_| ProcessError::Rejected;
    let send = |io: &mut CatalogIo<'_>, bytes: &[u8]| {
        io.send_line(bytes.strip_suffix(b"\n").ok_or(ProcessError::Rejected)?)
    };
    send(io, &peer.initialize_restricted_runtime().map_err(rejected)?)?;
    loop {
        let mut line = io.receive_line()?;
        line.push(b'\n');
        if let Some(initialized) = peer.receive(&line).map_err(rejected)? {
            let message: Value =
                serde_json::from_slice(&line).map_err(|_| ProcessError::Rejected)?;
            let host = &message["result"];
            if host["platformFamily"] != "windows" || host["platformOs"] != "windows" {
                return Err(ProcessError::Rejected);
            }
            send(io, initialized)?;
            send(io, &peer.list_permission_profiles().map_err(rejected)?)?;
        }
        if let Some(result) = peer.take_read_result() {
            let frame = match result {
                ReadResult::Permission(Ok(true)) if still_selected() => peer.resume_app_session(
                    cwd,
                    binding.session,
                    binding.command,
                    AppSessionConfig::for_app(binding.app).map_err(rejected)?,
                ),
                ReadResult::Started(Ok(opened))
                    if opened.session_id == binding.session
                        && opened.restored.as_ref().is_some_and(|s| {
                            s.active_turn.is_none()
                                && s.queued_turns.is_empty()
                                && s.pending_requests.is_empty()
                        }) =>
                {
                    peer.read_opened_policy()
                }
                ReadResult::OpenedPolicy(Ok(policy))
                    if policy.matches_restricted_policy
                        && policy.reviewer_attached != Some(true)
                        && still_selected() =>
                {
                    peer.read_opened_inventory()
                }
                ReadResult::Inventory(Ok(inventory)) if still_selected() => {
                    peer.begin_close().map_err(rejected)?;
                    io.close_input();
                    return Ok((peer, inventory));
                }
                _ => return Err(ProcessError::Rejected),
            }
            .map_err(rejected)?;
            send(io, &frame)?;
        }
    }
}

pub(in crate::process) fn read(
    image: &VerifiedMuseExecutable,
    selection: &str,
    profile: &CliEnvironment,
    cwd: &Path,
    app: &Path,
    session: &str,
    deadline: Instant,
    current: impl Fn() -> bool,
    selected: impl Fn() -> bool,
) -> Result<Inventory, ProcessError> {
    let path = image
        .checked_application_path(selection)
        .map_err(|_| ProcessError::Rejected)?;
    let valid = || image.is_current_for(selection) && current();
    // Check the selected host and its managed configuration before session/resume.
    for probe in [Probe::Version, Probe::Exec(ExecProbe::ManagedConfiguration)] {
        let (_, out) = run_probe(
            image.held_image(),
            path,
            profile,
            cwd,
            deadline,
            &valid,
            probe,
            |_| Ok(()),
        )?;
        let out = std::str::from_utf8(&out).map_err(|_| ProcessError::Rejected)?;
        let ok = if probe == Probe::Version {
            musebench_core::runtime_state::matches_muse_version_for(out, image.cli_version())
        } else {
            exec_readiness_job::managed_absent(out)
        };
        if !ok {
            return Err(ProcessError::Rejected);
        }
    }
    let peer = Handshake::for_version(image.cli_version()).map_err(|_| ProcessError::Rejected)?;
    let command = command_id()?;
    let binding = Binding {
        app,
        session,
        command: &command,
    };
    let directory = cwd.to_str().ok_or(ProcessError::Rejected)?;
    let directory = directory.strip_prefix(r"\\?\").unwrap_or(directory);
    let ((mut peer, inventory), _) = run_probe(
        image.held_image(),
        path,
        profile,
        cwd,
        deadline,
        &valid,
        Probe::SavedInventory(&binding),
        |io| exchange(peer, io, &binding, directory, &selected),
    )?;
    peer.eof()
        .and_then(|()| peer.finish(true))
        .map_err(|_| ProcessError::Rejected)?;
    Ok(inventory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn saved_msp_inventory_uses_one_scoped_resume_and_redacts_server_details() {
        let node = std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .unwrap();
        assert!(node.status.success());
        let app = PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
        let image = File::open(&app).unwrap();
        let temp =
            std::env::temp_dir().join(format!("musebench-msp-inventory-{}", command_id().unwrap()));
        std::fs::create_dir(&temp).unwrap();
        let env = CliEnvironment::for_fixture(&temp);
        let cwd = temp.join("project");
        std::fs::create_dir(&cwd).unwrap();
        let helper = cwd.join("MuseBenchPilot.exe");
        let command = command_id().unwrap();
        let binding = Binding {
            app: &helper,
            session: "saved-parent",
            command: &command,
        };
        let source = include_str!("../../../../../test/fixtures/native-saved-msp-inventory.cjs")
            .replace(
                "FIXTURE_FINGERPRINT",
                musebench_core::msp_handshake::FINGERPRINT,
            );
        let run = || {
            let ((mut peer, result), _) = run_probe(
                &image,
                &app,
                &env,
                &cwd,
                Instant::now() + Duration::from_secs(7),
                || true,
                Probe::SavedInventory(&binding),
                |io| exchange(Handshake::default(), io, &binding, cwd.to_str().unwrap(), &|| true),
            )?;
            peer.eof()
                .and_then(|_| peer.finish(true))
                .map_err(|_| ProcessError::Rejected)?;
            Ok::<_, ProcessError>(result)
        };
        std::fs::write(cwd.join("serve"), &source).unwrap();
        let result = serde_json::to_value(run().unwrap()).unwrap();
        assert_eq!(
            result,
            json!({"servers":[{"name":"musebench_web","source":"session","transport":"stdio","oauth":"notSupported"}],"omitted":0})
        );
        std::fs::write(
            cwd.join("serve"),
            source.replace("network:'restricted'", "network:'open'"),
        )
        .unwrap();
        assert!(matches!(run(), Err(ProcessError::Rejected)));
        drop(env);
        std::fs::remove_dir_all(temp).unwrap();
    }
}
