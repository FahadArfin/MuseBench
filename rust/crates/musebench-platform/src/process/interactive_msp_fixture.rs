use super::*;
use std::fs;
fn until() -> Instant {
    Instant::now() + Duration::from_secs(7)
}
#[cfg(test)]
pub(crate) fn with_inert_interactive<T>(
    project: &str,
    task: &str,
    mode: &str,
    opening_command: &str,
    exercise: impl FnOnce(&InteractiveMspSession) -> T,
) -> T {
    with_inert_interactive_guarded(project, task, mode, opening_command, |_, _, _| true, exercise)
}
#[cfg(test)]
pub(crate) fn with_inert_interactive_guarded<T>(
    project: &str,
    task: &str,
    mode: &str,
    opening_command: &str,
    current: impl Fn(bool, Option<&str>, Instant) -> bool + Send + 'static,
    exercise: impl FnOnce(&InteractiveMspSession) -> T,
) -> T {
    with_owned_inert_peer(
        project,
        task,
        mode,
        opening_command,
        None,
        current,
        |peer| {
            let result = exercise(&peer);
            if mode != "start" {
                assert!(peer.close(until()).unwrap().cleanup_confirmed);
            }
            result
        },
    )
}

fn with_owned_inert_peer<T>(
    project: &str,
    task: &str,
    mode: &str,
    opening_command: &str,
    environment: Option<CliEnvironment>,
    current: impl Fn(bool, Option<&str>, Instant) -> bool + Send + 'static,
    exercise: impl FnOnce(InteractiveMspSession) -> T,
) -> T {
    assert!(matches!(
        mode,
        "start"
            | "resume"
            | "project-roster" | "project-roster-start"
            | "lost"
            | "ack-then-lost"
            | "access-drift"
            | "controls"
            | "restored-queue"
            | "pending-resume"
            | "pending-questions"
            | "child-work"
            | "steering"
            | "compaction"
            | "fork-ready"
            | "fork-lost-leave"
            | "primary-turn" | "primary-tool-activity" | "primary-switch-model" | "primary-switch-model-lost" | "context-usage" | "primary-turn-media" | "primary-turn-media-image-only" | "primary-turn-lost" | "primary-turn-report" | "primary-turn-partial-lost" | "primary-turn-late-report"
            | "restored-observe-complete" | "restored-observe-cancel" | "restored-observe-lost"
            | "fork-late-create"
            | "billing-account-child" | "billing-stale-child" | "billing-lost-child" | "billing-api-child" | "billing-account-primary"
    ));
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(node.status.success());
    let image_path = PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
    let tmp = std::env::temp_dir().join(format!(
        "musebench-retained-msp-{}-{}-{mode}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&tmp).unwrap();
    let cwd = tmp.join("project");
    fs::create_dir(&cwd).unwrap();
    let (version, fingerprint) = if matches!(mode,"project-roster"|"project-roster-start") {
        (musebench_core::msp_handshake::CURRENT_VERSION, musebench_core::msp_handshake::CURRENT_FINGERPRINT)
    } else {
        (musebench_core::msp_handshake::VERSION, musebench_core::msp_handshake::FINGERPRINT)
    };
    let fixture = include_str!("../../../../../test/fixtures/native-retained-msp.cjs")
        .replace("FIXTURE_FINGERPRINT", fingerprint)
        .replace("FIXTURE_VERSION", version)
        .replace("FIXTURE_MODE", mode);
    fs::write(cwd.join("serve"), fixture).unwrap();
    let shared = Arc::new(Shared::new());
    let inside = shared.clone();
    let (tx, commands) = mpsc::sync_channel(8);
    let (events, rx) = event_channel();
    let run_cwd = cwd.clone();
    let app = image_path.clone();
    let env = environment.unwrap_or_else(||CliEnvironment::for_fixture(&tmp));
    let resumed = !matches!(mode,"start"|"project-roster-start");
    let project = project.to_owned();
    let task = task.to_owned();
    let command = opening_command.to_owned();
    let account_fixture=mode.starts_with("billing-")&&mode!="billing-api-child";
    let late_fork = mode == "fork-late-create";
    let worker = std::thread::spawn(move || {
        let image = File::open(&app).unwrap();
        let helper = run_cwd.join("MuseBenchPilot.exe");
        let binding = Binding {
            project: &project,
            task: &task,
            cwd: run_cwd.to_str().unwrap(),
            helper: &helper,
            retained: resumed.then_some("owned-parent"),
            command: &command,
            seeded: resumed,
            configuration_current: &|| true,
        };
        let deadline = until();
        let out = run_probe(
            &image,
            &app,
            &env,
            &run_cwd,
            deadline,
            || true,
            Probe::InteractiveSession,
            |io| {
                // Account state is the only injected fixture authority; the
                // production field comes exclusively from the retained payer.
                if account_fixture {io.account_payer=true;}
                io.cli_version = Some(version);
                serve(
                    io,
                    binding,
                    deadline,
                    &inside,
                    &commands,
                    &events,
                    &|session, deadline| {
                        let opening = inside.life.lock().unwrap().opened.is_none();
                        let valid = current(opening, session, deadline);
                        if late_fork && !opening && valid {
                            // The inert peer must return its identity after the actual
                            // deadline but within the two-second observation window.
                            // Local review and durable admission consume variable time.
                            let left = deadline.saturating_duration_since(Instant::now());
                            let expiry = std::time::SystemTime::now() + left;
                            let millis = expiry.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
                            fs::write(run_cwd.join("fork-deadline-ms"), millis.to_string()).unwrap();
                        }
                        valid
                    },
                )
            },
        )
        .and_then(|(mut peer, _)| {
            peer.eof()
                .and_then(|_| peer.finish(true))
                .map_err(|_| ProcessError::Disconnected)
        });
        let terminal = inside.close(out.err());
        let _ = events.try_send(InteractiveMspEvent::Closed(terminal));
        out
    });
    let (gate, _) = shared
        .wake
        .wait_timeout_while(shared.life.lock().unwrap(), Duration::from_secs(7), |s| {
            s.opened.is_none() && s.closed.is_none()
        })
        .unwrap();
    let opened = gate.opened.clone().unwrap_or_else(|| {
        panic!(
            "no verified open, admission {:?}, terminal {:?}",
            gate.admission, gate.closed
        )
    });
    drop(gate);
    assert!(opened.verified_binding());
    assert_eq!(opened.seeded, resumed);
    assert_eq!(opened.session_id, "owned-parent");
    let mut modified = opened.clone();
    modified.command_id.push('x');
    assert!(!modified.verified_binding());
    let handle = InteractiveMspSession {
        opened,
        shared: shared.clone(),
        tx,
        events: rx,
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exercise(handle)));
    shared.stopping.store(true, Ordering::Release);
    let completed = worker.join().unwrap();
    if mode == "start" {
        assert!(completed.is_ok());
    }
    assert!(shared
        .life
        .lock()
        .unwrap()
        .closed
        .as_ref()
        .is_some_and(|r| r.cleanup_confirmed));
    fs::remove_dir_all(tmp).unwrap();
    match outcome {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e),
    }
}
#[cfg(test)]
#[test]
fn retained_project_roster_reads_current_peer_without_granting_child_access() {
    with_inert_interactive("p", "t", "project-roster", "019acc17-57c3-730f-a838-84c9ee44b1d9", |peer| {
        let rows = peer.roster(until()).unwrap().unwrap().rows;
        assert_eq!(rows.len(), 2);
        assert!(rows[0].result_ready);
        assert_eq!(rows[0].status, "resultReady");
        assert!(rows[0].inspection.is_some());
        assert_eq!(rows[1].status, "running");
        assert!(rows[1].inspection.is_none());
        let refreshed = peer.roster(until()).unwrap().unwrap().rows;
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0].status, "closed");
        assert!(refreshed[0].inspection.is_none());
    });
}

#[cfg(test)]
pub(crate) fn assert_billing_child_fixture(mode:&str,environment:Option<CliEnvironment>){
    with_owned_inert_peer("p","t",mode,"019acc17-57c3-730f-a838-84c9ee44b1d9",environment,|_,_,_|true,|peer|{
        let first=peer.submit_control(ChildControlInput::Message{action:InteractiveChildAction::FollowupTask,body:"Reviewed follow-up".into()},Some("owned-turn".into()),"result-item",7,"019acc17-57c3-730f-a838-84c9ee44b1da",until(),None);
        if mode=="billing-lost-child"{assert!(first.is_err());return;}
        assert_eq!(first.unwrap().status,InteractiveReadStatus::Accepted);
        let second=peer.submit_control(ChildControlInput::Action(InteractiveChildAction::Reopen),Some("owned-turn".into()),"closed-item",7,"019acc17-57c3-730f-a838-84c9ee44b1db",until(),None);
        if mode=="billing-stale-child"{assert!(second.is_err());}else{assert_eq!(second.unwrap().status,InteractiveReadStatus::Accepted);}
        assert!(peer.close(until()).unwrap().cleanup_confirmed);
    });
}
#[cfg(all(debug_assertions, feature = "private-window-tests"))]
#[doc(hidden)]
pub fn with_fixture_pending_msp<T>(
    profile: Arc<crate::ordinary_profile::OrdinaryProfile>,
    multiple_questions: bool,
    project: &str,
    task: &str,
    exercise: impl FnOnce(InteractiveMspSession, crate::ordinary_profile::OrdinaryMspSession) -> T,
) -> T {
    private_window_fixture(profile, project, task, if multiple_questions { "pending-questions" } else { "pending-resume" }, exercise)
}

#[cfg(all(debug_assertions, feature = "private-window-tests"))]
#[doc(hidden)]
pub fn with_fixture_primary_msp<T>(
    profile: Arc<crate::ordinary_profile::OrdinaryProfile>,
    project: &str,
    task: &str,
    exercise: impl FnOnce(InteractiveMspSession, crate::ordinary_profile::OrdinaryMspSession) -> T,
) -> T {
    private_window_fixture(profile, project, task, "primary-switch-model", exercise)
}

#[cfg(all(debug_assertions, feature = "private-window-tests"))]
#[doc(hidden)]
pub fn with_fixture_project_msp<T>(
    profile: Arc<crate::ordinary_profile::OrdinaryProfile>, project: &str, task: &str,
    exercise: impl FnOnce(InteractiveMspSession, crate::ordinary_profile::OrdinaryMspSession) -> T,
) -> T {
    private_window_fixture(profile,project,task,"project-roster-start",exercise)
}

#[cfg(all(debug_assertions, feature = "private-window-tests"))]
fn private_window_fixture<T>(
    profile: Arc<crate::ordinary_profile::OrdinaryProfile>, project: &str, task: &str, mode: &'static str,
    exercise: impl FnOnce(InteractiveMspSession, crate::ordinary_profile::OrdinaryMspSession) -> T,
) -> T {
    use crate::ordinary_profile::OrdinaryMspReview;
    let primary = mode == "primary-switch-model";
    let fresh = mode == "project-roster-start";
    let physical = std::fs::canonicalize(profile.data_dir()).unwrap();
    let target = std::fs::canonicalize(
        std::env::var_os("CARGO_TARGET_DIR").expect("a disposable Cargo target directory"),
    )
    .unwrap();
    let relative = physical
        .strip_prefix(target.join("private-window-proofs"))
        .expect("private window proof directory");
    assert!(
        relative.components().count() == 2
            && relative.file_name() == Some(std::ffi::OsStr::new("disposable-profile"))
    );
    let review = OrdinaryMspReview::load(profile, project, task, until()).unwrap();
    assert!(
        if fresh { review.matches_private_project_fixture() }
        else if primary { review.matches_private_primary_fixture() } else { review.matches_private_pending_fixture() },
        "expected the original seeded pending receipt"
    );
    let admission = review.prepare(until()).unwrap();
    admission.claim_opening().unwrap();
    let opening = admission.opening_fence();
    let confirmed = admission.confirmed_fence();
    let command = admission.command_id().to_owned();
    with_owned_inert_peer(
        project,
        task,
        mode,
        &command,
        None,
        move |starting, session, deadline| {
            if starting {
                session == (if fresh { None } else { Some("owned-parent") }) && opening(deadline).is_ok()
            } else {
                session.is_some_and(|s| confirmed(s, deadline))
            }
        },
        |peer| {
            let saved = admission.confirm(peer.opened(), until()).unwrap();
            assert_eq!(saved.owned_active_turn_id(), if primary || fresh { None } else { Some("owned-turn") });
            exercise(peer, saved)
        },
    )
}
