//! This adapter owns only stdin/stdout. Its supervisor owns the actual peer,
//! half-close, timeout/cancellation and OS exit observation.
use musebench_bridge::msp_handshake::{ChildReadReply, Error, Handshake, ReadResult};
use std::io::{Read, Write};

enum AfterOpen {
    Policy,
    Inventory,
    Child {
        item: String,
        revision: u64,
        command: Option<String>,
    },
}

enum Probe {
    Handshake,
    Models,
    Access {
        id: String,
        workspace: String,
    },
    Open {
        workspace: String,
        command_id: String,
        retained: Option<String>,
        next: AfterOpen,
    },
}
fn run() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let argument = |value: Option<std::ffi::OsString>| {
        value.and_then(|v| v.into_string().ok()).ok_or(Error::State)
    };
    use musebench_bridge::msp_handshake::{CURRENT_VERSION, VERSION};
    // Existing sealed bundles omit the pin and continue to require 1.4.14.
    let mut mode = argument(args.next())?;
    let version = if mode == "--cli-version" {
        let requested = argument(args.next())?;
        mode = argument(args.next())?;
        match requested.as_str() {
            VERSION => VERSION,
            CURRENT_VERSION => CURRENT_VERSION,
            _ => return Err(Error::Version),
        }
    } else {
        VERSION
    };
    let probe = match mode.as_str() {
        "--stdio" => Probe::Handshake,
        "--stdio-models" => Probe::Models,
        "--stdio-access" => Probe::Access {
            id: argument(args.next())?,
            workspace: argument(args.next())?,
        },
        mode @ ("--stdio-open" | "--stdio-resume" | "--stdio-inventory") => Probe::Open {
            workspace: argument(args.next())?,
            command_id: argument(args.next())?,
            next: if mode == "--stdio-inventory" {
                AfterOpen::Inventory
            } else {
                AfterOpen::Policy
            },
            retained: if mode == "--stdio-resume" {
                Some(argument(args.next())?)
            } else {
                None
            },
        },
        mode @ ("--stdio-child-inspect" | "--stdio-child-result") => Probe::Open {
            workspace: argument(args.next())?,
            command_id: argument(args.next())?,
            retained: Some(argument(args.next())?),
            next: AfterOpen::Child {
                item: argument(args.next())?,
                revision: argument(args.next())?.parse().map_err(|_| Error::State)?,
                command: if mode == "--stdio-child-result" {
                    Some(argument(args.next())?)
                } else {
                    None
                },
            },
        },
        _ => return Err(Error::State),
    };
    if args.next().is_some() {
        return Err(Error::State);
    }
    let mut session = Handshake::for_version(version)?;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let send = |out: &mut std::io::StdoutLock<'_>, bytes: &[u8]| {
        out.write_all(bytes)
            .and_then(|_| out.flush())
            .map_err(|_| Error::Io)
    };
    let initialize = match probe {
        Probe::Open { .. } => session.initialize_restricted_runtime()?,
        _ => session.initialize("musebench_offline_probe", "1.0.0")?,
    };
    send(&mut output, &initialize)?;
    let mut buf = [0; 8192];
    loop {
        let n = input.read(&mut buf).map_err(|_| Error::Io)?;
        if n == 0 {
            let result = session.eof();
            if session.take_interrupted_child_result().is_some() {
                child_receipt("subagent/readResult", "unknown")?;
            }
            return result;
        }
        let reply = session.receive(&buf[..n]);
        if reply.is_err() && session.take_interrupted_child_result().is_some() {
            child_receipt("subagent/readResult", "unknown")?;
        }
        if let Some(line) = reply? {
            send(&mut output, line)?;
            match &probe {
                Probe::Models => send(&mut output, &session.list_models(None)?)?,
                Probe::Access { .. } | Probe::Open { .. } => {
                    send(&mut output, &session.list_permission_profiles()?)?
                }
                Probe::Handshake => session.begin_close()?,
            }
        }
        match session.take_read_result() {
            Some(ReadResult::Permission(result)) => {
                if result.map_err(|_| Error::Remote)? {
                    let request = match &probe {
                        Probe::Access { id, workspace } => {
                            session.read_session_access(id, workspace)?
                        }
                        Probe::Open {
                            workspace,
                            command_id,
                            retained,
                            ..
                        } => match retained {
                            Some(id) => {
                                session.resume_restricted_session(workspace, id, command_id)?
                            }
                            None => session.start_restricted_session(workspace, command_id)?,
                        },
                        _ => return Err(Error::State),
                    };
                    send(&mut output, &request)?;
                } else {
                    access_receipt(false, false, None)?;
                    session.begin_close()?;
                }
            }
            Some(ReadResult::Started(result)) => {
                result.map_err(|_| Error::Remote)?;
                send(&mut output, &session.read_opened_policy()?)?;
            }
            Some(ReadResult::Session(result) | ReadResult::OpenedPolicy(result)) => {
                let access = result.map_err(|_| Error::Remote)?;
                if access.matches_restricted_policy {
                    let frame = match &probe {
                        Probe::Open {
                            next: AfterOpen::Inventory,
                            ..
                        } => Some(session.read_opened_inventory()?),
                        Probe::Open {
                            next:
                                AfterOpen::Child {
                                    item,
                                    revision,
                                    command,
                                },
                            ..
                        } => Some(match command {
                            None => session.inspect_observed_child(item, *revision)?,
                            Some(id) => session.read_observed_child_result(item, *revision, id)?,
                        }),
                        _ => None,
                    };
                    if let Some(frame) = frame {
                        send(&mut output, &frame)?;
                        continue;
                    }
                }
                access_receipt(
                    true,
                    access.matches_restricted_policy,
                    access.reviewer_attached,
                )?;
                session.begin_close()?;
            }
            Some(ReadResult::Inventory(result)) => {
                let receipt = match result {
                    Ok(page) => {
                        serde_json::json!({"supported":true,"serverCount":page.servers.len(),"omitted":page.omitted})
                    }
                    Err(denial) if denial.code == -32601 => serde_json::json!({"supported":false}),
                    Err(_) => return Err(Error::Remote),
                };
                let mut err = std::io::stderr().lock();
                writeln!(err, "{receipt}")
                    .and_then(|_| err.flush())
                    .map_err(|_| Error::Io)?;
                session.begin_close()?;
            }
            Some(ReadResult::ChildInspection(result)) => {
                let evidence = match result {
                    ChildReadReply::Verified(_) => "verified",
                    ChildReadReply::Refused(_) => "rejected",
                    ChildReadReply::Superseded => "stale",
                    ChildReadReply::Unconfirmed { .. } => return Err(Error::Protocol),
                };
                child_receipt("session/read", evidence)?;
                session.begin_close()?;
            }
            Some(ReadResult::ChildResult(result)) => {
                let evidence = match result {
                    ChildReadReply::Verified(_) => "accepted",
                    ChildReadReply::Refused(_) => "rejected",
                    ChildReadReply::Superseded | ChildReadReply::Unconfirmed { .. } => "unknown",
                };
                child_receipt("subagent/readResult", evidence)?;
                session.begin_close()?;
            }
            Some(ReadResult::Models(result)) => {
                let catalog = result.map_err(|_| Error::Remote)?;
                let mut evidence = std::io::stderr().lock();
                writeln!(
                    evidence,
                    "{{\"source\":\"{}\",\"modelCount\":{}}}",
                    catalog.receipt_source(),
                    catalog.models.len()
                )
                .and_then(|_| evidence.flush())
                .map_err(|_| Error::Io)?;
                session.begin_close()?;
            }
            // The offline client never issues live turn or mutation requests.
            Some(ReadResult::Roster(_) | ReadResult::Primary(_) | ReadResult::SetModel(_) | ReadResult::Fork(_)
                | ReadResult::PendingResponse(_) | ReadResult::Steering(_) | ReadResult::Compact)
                => return Err(Error::State),
            None => (),
        }
    }
}
// Diagnostic receipts exclude session IDs, native target IDs, and conversation content.
fn child_receipt(method: &str, outcome: &str) -> Result<(), Error> {
    let evidence = serde_json::json!({"method":method,"outcome":outcome});
    let mut err = std::io::stderr().lock();
    writeln!(err, "{evidence}")
        .and_then(|_| err.flush())
        .map_err(|_| Error::Io)
}
fn access_receipt(profile: bool, matches: bool, reviewer: Option<bool>) -> Result<(), Error> {
    let evidence = serde_json::json!({"askMeAvailable":profile,"matchesRestrictedPolicy":matches,"reviewerAttached":reviewer});
    let mut err = std::io::stderr().lock();
    writeln!(err, "{evidence}")
        .and_then(|_| err.flush())
        .map_err(|_| Error::Io)
}
fn main() {
    if let Err(e) = run() {
        std::process::exit(match e {
            Error::Protocol | Error::State => 10,
            Error::Capacity => 11,
            Error::Remote => 12,
            Error::Version => 13,
            Error::Fingerprint => 14,
            Error::UnexpectedEof => 15,
            Error::Cancelled => 16,
            Error::PeerExit | Error::Io => 17,
        });
    }
}
