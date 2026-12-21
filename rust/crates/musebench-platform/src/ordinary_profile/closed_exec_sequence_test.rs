#[test]
fn reviewed_queue_sequence_advances_only_confirmed_original_heads_and_keeps_opaque_tail() {
    use crate::{
        ordinary_profile::{OrdinarySavedNavigation as Nav, SavedQueueSequence},
        process::SavedRestrictedConnection,
        windows_services::VerifiedMuseExecutable,
    };
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-queue-sequence").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(8);
    let run = |file: &str, op: &str, task: &[&str]| {
        let output = std::process::Command::new("node")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs"))
            .args([op, &data, &projects])
            .args(task)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let ids: serde_json::Value =
        serde_json::from_slice(&run("native-cold-navigation", "seed", &[])).unwrap();
    let project = ids["projects"][1].as_str().unwrap();
    let task = Nav::create_disconnected_muse(
        profile.clone(),
        project,
        ids["chats"][3].as_str(),
        "Queue sequence",
        until(),
    )
    .unwrap();
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let connection = SavedRestrictedConnection::connect(
            profile.clone(),
            project,
            &task,
            image.clone(),
            selection,
            Instant::now() + Duration::from_secs(25),
        )
        .unwrap();
        run("native-cold-queue-sequence", "seed", &[&task]);
        let review = || {
            let queue = Nav::review_queue(profile.clone(), project, &task, until()).unwrap();
            SavedQueueSequence::load(profile.clone(), project, &task, &queue, until()).unwrap()
        };
        let mut stale = review();
        assert_eq!(stale.steps().len(), 2);
        assert_eq!(stale.unreviewed_count(), 1);
        run("native-cold-queue-sequence", "mutate", &[&task]);
        assert!(stale.next_turn(until()).is_err());
        image.expire_fixture_admission();
        assert!(!image.is_current_for(selection));
        let mut seq = review();
        assert_eq!(seq.steps().iter().map(|s| s.steps).sum::<u16>(), 16);
        seq.original_public_fixture(&connection);
        assert!(seq.next_turn(until()).unwrap().is_none());
        connection.disconnect();
    });
    run("native-cold-queue-sequence", "verify", &[&task]);
    run("native-cold-queue-sequence", "recovery-seed", &[&task]);
    let q = Nav::review_queue(profile.clone(), project, &task, until()).unwrap();
    let mut interrupted =
        SavedQueueSequence::load(profile.clone(), project, &task, &q, until()).unwrap();
    let reviewed = interrupted.next_turn(until()).unwrap().unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut ticket = reviewed
        .prepare(exe.to_str().unwrap(), Some("1.4.14"), until())
        .unwrap();
    ticket.mark_dispatched(until()).unwrap();
    drop(ticket);
    let recovered =
        crate::ordinary_profile::SavedExecReview::latest(profile.clone(), project, &task, until())
            .unwrap()
            .unwrap();
    assert_eq!(recovered.result, "unknown");
    assert!(interrupted.confirm_completed(&recovered).is_err());
    assert!(interrupted.next_turn(until()).is_err());
    run("native-cold-queue-sequence", "recovery-verify", &[&task]);
}
