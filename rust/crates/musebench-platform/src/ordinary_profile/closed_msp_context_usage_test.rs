#[test]
fn retained_native_context_usage_matches_original_controller_and_cold_chat() {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinarySavedNavigation};
    use crate::process::{with_inert_interactive_guarded, InteractiveMspEvent};
    use std::time::{Duration, Instant};
    let until = || Instant::now() + Duration::from_secs(8);
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("context-usage").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let js = |script: &str, phase: &str, ids: &[&str]| {
        let r = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{script}.mjs"))
            .args([phase, &data, &projects])
            .args(ids)
            .output()
            .unwrap();
        assert!(
            r.status.success(),
            "{phase}: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()
    };
    let nav = js("native-cold-navigation", "seed", &[]);
    let project = nav["projects"][1].as_str().unwrap();
    let task = OrdinarySavedNavigation::create_disconnected_muse(
        profile.clone(),
        project,
        nav["chats"][3].as_str(),
        "Native context usage",
        until(),
    )
    .unwrap();
    js("native-cold-msp-followup", "seed", &[&task, "", ""]);
    let pending = OrdinaryMspReview::load(profile.clone(), project, &task, until())
        .unwrap()
        .prepare(until())
        .unwrap();
    pending.claim_opening().unwrap();
    let opening = pending.opening_fence();
    let live = pending.confirmed_fence();
    let command = pending.command_id().to_owned();
    with_inert_interactive_guarded(
        project,
        &task,
        "context-usage",
        &command,
        move |starting, session, end| {
            session == Some("owned-parent")
                && if starting {
                    opening(end).is_ok()
                } else {
                    live("owned-parent", end)
                }
        },
        |peer| {
            let mut saved = pending.confirm(peer.opened(), until()).unwrap();
            let mut prior: Option<serde_json::Value> = None;
            for (phase, used) in [
                ("restored", 41),
                ("live", 137),
                ("invalid", 137),
                ("latest", 169),
            ] {
                if phase != "restored" {
                    peer.models(until()).unwrap();
                }
                let end = until();
                let update = loop {
                    assert!(
                        Instant::now() < end,
                        "Missing {phase} native context reading"
                    );
                    match peer.try_event() {
                        Some(InteractiveMspEvent::ContextUsage(v)) => break v,
                        Some(InteractiveMspEvent::Closed(e)) => {
                            panic!("Closed before {phase}: {e:?}")
                        }
                        _ => std::thread::sleep(Duration::from_millis(5)),
                    }
                };
                let reading = saved
                    .observe_context_usage(peer, &update, until())
                    .unwrap()
                    .unwrap();
                assert_eq!(reading.used_tokens, used);
                assert_eq!(reading.tokens(), format!("{used} / 200 tokens"));
                assert_eq!(
                    reading.label(),
                    match phase {
                        "restored" => "Context · ≥20.5%",
                        "live" | "invalid" => "Context · ≥68.5%",
                        _ => "Context · ≥84.5%",
                    }
                );
                assert_eq!(reading.connected, phase != "invalid");
                assert!(
                    saved.observe_context_usage(peer, &update, until()).is_err(),
                    "stale reading overwrote current state"
                );
                let snapshot = js("native-cold-msp-context", phase, &[&task]);
                if phase == "invalid" {
                    assert_eq!(
                        snapshot["observedAt"],
                        prior.as_ref().unwrap()["observedAt"]
                    );
                }
                prior = Some(snapshot);
            }
            assert!(peer.close(until()).unwrap().cleanup_confirmed);
            saved.disconnect_context_usage(until()).unwrap();
        },
    );
    let history = roots
        .read_bootstrap_history(&task, None, until())
        .unwrap()
        .unwrap();
    assert_eq!(history["contextUsage"]["usedTokens"], 169);
    assert_eq!(history["contextUsage"]["connected"], false);
    js("native-cold-msp-context", "cold", &[&task]);
}
