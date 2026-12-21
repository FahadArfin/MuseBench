#[test]
fn native_workspace_draft_retains_connected_chat_across_projects() {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinarySavedNavigation as Nav};
    use crate::process::with_inert_interactive_guarded;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-hub-owner").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let until = || Instant::now() + Duration::from_secs(15);
    let other = Nav::create_project(profile.clone(), None, None, "Other project", "", "", until()).unwrap();
    let project = Nav::create_project(profile.clone(), Some(&other), None, "Connected project", "", "", until()).unwrap();
    let task = Nav::create_disconnected_muse(profile.clone(), &project, None, "Original chat", until()).unwrap();
    let review = OrdinaryMspReview::load(profile.clone(), &project, &task, until()).unwrap();
    let admission = review.prepare(until()).unwrap();
    admission.claim_opening().unwrap();
    let opening = admission.opening_fence();
    let confirmed = admission.confirmed_fence();
    with_inert_interactive_guarded(
        &project, &task, "start", admission.command_id().to_owned().as_str(),
        move |_, session, deadline| match session {
            None => opening(deadline).is_ok(),
            Some(id) => confirmed(id, deadline),
        },
        |peer| {
            let mut saved = admission.confirm(peer.opened(), until()).unwrap();
            let grant = saved.navigation_grant(peer, until()).unwrap();
            let owners = std::slice::from_ref(&grant);
            let defaults = crate::ordinary_profile::NewChatDefaults::default();
            let draft = |grants: &[_]| Nav::create_workspace_chat(
                profile.clone(), Some(&project), Some(&task), &other,
                "Outline a release", true, &defaults, grants, until(),
            );
            assert!(draft(&[]).is_err(), "a live owner must never be omitted");
            let second = draft(owners).unwrap();
            let blank = Nav::create_workspace_chat(
                profile.clone(), Some(&other), Some(&second), &project,
                "", true, &defaults, owners, until(),
            ).unwrap();
            assert_ne!(blank, task);
            assert_eq!(grant.active_binding().unwrap().task, task);
            Nav::select_retained(profile.clone(), Some(&project), Some(&blank),
                &project, Some(&task), owners, until()).unwrap();
            let stamp=Nav::fixture_task_stamp(&roots,&task,until()).unwrap();
            let review = crate::ordinary_profile::OrdinarySavedRelations::review_workspace_side(
                profile.clone(),(Some(&project),Some(&task)),&project,&task,&stamp,owners,until(),
            ).unwrap();
            assert!(review.create_workspace_side("Side draft",&[],until()).is_err());
            let side=review.create_workspace_side("Side draft",owners,until()).unwrap();
            assert_ne!(side,task);
            assert!(review.create_workspace_side("Duplicate",owners,until()).is_err());
            Nav::select_retained(profile.clone(), Some(&project), Some(&side),
                &project, Some(&task), owners, until()).unwrap();
            assert!(saved.navigation_grant(peer, until()).is_ok());
            assert!(peer.close(until()).unwrap().cleanup_confirmed);
            drop(saved);
            assert!(!grant.is_active());
        },
    );
}

#[test]
fn four_retained_msp_jobs_keep_cross_project_receipts_with_their_original_owners() {
    use super::super::closed_code_composer::{
        chat_transactions::SavedChatNavigation, OrdinaryMspReview, OrdinaryMspSession,
        OrdinarySavedNavigation as Nav,
    };
    use crate::process::{with_inert_interactive_guarded, InteractiveMspSession};
    use std::time::{Duration, Instant};

    fn until() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }
    fn open_next(
        profile: &Arc<OrdinaryProfile>,
        chats: &[(String, String)],
        index: usize,
        grants: &mut Vec<SavedChatNavigation>,
        mut first: Option<(&mut OrdinaryMspSession, &InteractiveMspSession)>,
    ) {
        let (project, task) = &chats[index];
        let review = || OrdinaryMspReview::load(profile.clone(), project, task, until());
        if index == 4 {
            assert!(
                review().is_err(),
                "a fifth writable peer must not be admitted"
            );
            return;
        }
        let admission = review().unwrap().prepare(until()).unwrap();
        let opening = admission.opening_fence();
        let confirmed = admission.confirmed_fence();
        let command = admission.command_id().to_owned();
        with_inert_interactive_guarded(
            project,
            task,
            "start",
            &command,
            move |_, session, deadline| match session {
                None => opening(deadline).is_ok(),
                Some(id) => confirmed(id, deadline),
            },
            |peer| {
                // Reserve the first owner's operation while a different root's open
                // marker is outstanding. This changes the real source database.
                let pending = if index == 3 {
                    let (original, first_peer) = first.as_mut().unwrap();
                    Some(
                        original
                            .begin_child_result(first_peer, "parent-item", 7, until())
                            .unwrap(),
                    )
                } else {
                    None
                };
                let mut saved = admission.confirm(peer.opened(), until()).unwrap();
                let nav = saved.navigation_grant(peer, until()).unwrap();
                assert!(nav.is_active());
                grants.push(nav.clone());
                assert!(
                    review().is_err(),
                    "a second owner cannot open the same workspace"
                );
                let (next_project, next_task) = &chats[index + 1];
                Nav::select_retained(
                    profile.clone(),
                    Some(project),
                    Some(task),
                    next_project,
                    Some(next_task),
                    grants,
                    until(),
                )
                .unwrap();

                if index == 3 {
                    let (original, first_peer) = first.unwrap();
                    assert!(original.navigation_grant(peer, until()).is_err());
                    assert!(saved.navigation_grant(first_peer, until()).is_err());
                    open_next(profile, chats, index + 1, grants, None);
                    let command = pending.unwrap();
                    assert!(peer.control_admitted(&command, until()).is_err());
                    let response = first_peer.control_admitted(&command, until()).unwrap();
                    original
                        .finish_child_result(&command, &response, until())
                        .unwrap();
                    assert_eq!(
                        original
                            .child_receipts(until())
                            .unwrap()
                            .last()
                            .unwrap()
                            .status,
                        "accepted"
                    );
                    assert!(saved.child_receipts(until()).unwrap().is_empty());
                    assert!(first_peer.control_admitted(&command, until()).is_err());
                } else if index == 0 {
                    open_next(profile, chats, index + 1, grants, Some((&mut saved, peer)));
                } else {
                    open_next(profile, chats, index + 1, grants, first);
                }
                assert!(peer.close(until()).unwrap().cleanup_confirmed);
                drop(saved);
                assert!(!nav.is_active());
                grants.pop().unwrap();
            },
        );
    }

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("parallel-msp").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let js = |action: &str, chats: &[String]| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-msp-parallel.mjs",
                action,
                &data,
                &projects,
            ])
            .args(chats)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let rows: Vec<(String, String)> = serde_json::from_slice(&js("seed", &[])).unwrap();
    let (mut prior_project, mut prior_task) = rows.last().unwrap().clone();
    let mut chats = Vec::new();
    for (i, (project, manual)) in rows.into_iter().enumerate() {
        Nav::select(
            profile.clone(),
            Some(&prior_project),
            Some(&prior_task),
            &project,
            Some(&manual),
            until(),
        )
        .unwrap();
        let id = Nav::create_disconnected_muse(
            profile.clone(),
            &project,
            Some(&manual),
            &format!("Native owner {i}"),
            until(),
        )
        .unwrap();
        prior_project = project.clone();
        prior_task = id.clone();
        chats.push((project, id));
    }
    Nav::select(
        profile.clone(),
        Some(&prior_project),
        Some(&prior_task),
        &chats[0].0,
        Some(&chats[0].1),
        until(),
    )
    .unwrap();
    open_next(&profile, &chats, 0, &mut Vec::new(), None);
    // The original reader observes one background action and selection still on
    // the unconnected fifth chat. Every native process was closed explicitly.
    js(
        "verify",
        &chats.into_iter().map(|(_, t)| t).collect::<Vec<_>>(),
    );
}
