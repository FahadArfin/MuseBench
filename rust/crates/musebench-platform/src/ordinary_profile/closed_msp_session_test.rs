include!("closed_exec_link_test.rs");
include!("closed_msp_parallel_test.rs");
include!("closed_msp_recent_context_test.rs");
include!("closed_msp_queue_send_test.rs");
include!("closed_msp_rich_queue_test.rs");
include!("closed_msp_primary_test.rs");
include!("closed_msp_observed_run_test.rs");
include!("closed_msp_context_usage_test.rs");

#[test]
fn public_saved_msp_recovery_requires_original_ready_or_confirmed_cleanup(){
    use super::super::closed_code_composer::{msp_session,OrdinarySavedNavigation as Nav};
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("msp-recovery").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,projects)=roots.work_rehome_paths().unwrap();
    let run=|file:&str,op:&str,ids:&[&str]|{
        let out=std::process::Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs")).args([op,&data,&projects]).args(ids).output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));out.stdout
    };
    let ids:serde_json::Value=serde_json::from_slice(&run("native-cold-navigation","seed",&[])).unwrap();
    let p=ids["projects"][1].as_str().unwrap();
    let t=Nav::create_disconnected_muse(profile.clone(),p,ids["chats"][3].as_str(),"Recover retained Muse",std::time::Instant::now()+std::time::Duration::from_secs(7)).unwrap();
    run("native-cold-msp-pending","seed-unowned",&[&t]);
    msp_session::public_recovery_fixture(profile,p,&t);
}

#[test]
fn native_compaction_observes_verified_root_terminal_and_original_saved_receipts(){
    use super::super::closed_code_composer::{msp_session,OrdinarySavedNavigation as Nav};
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("cold-compact").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data,projects)=roots.work_rehome_paths().unwrap();
    let run=|file:&str,op:&str,ids:&[&str]|{
        let out=std::process::Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs")).args([op,&data,&projects]).args(ids).output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));out.stdout
    };
    let ids:serde_json::Value=serde_json::from_slice(&run("native-cold-navigation","seed",&[])).unwrap();
    let p=ids["projects"][1].as_str().unwrap();
    let t=Nav::create_disconnected_muse(profile.clone(),p,ids["chats"][3].as_str(),"Compact retained turn",std::time::Instant::now()+std::time::Duration::from_secs(7)).unwrap();
    run("native-cold-msp-pending","seed-owned",&[&t]);run("native-cold-msp-compaction","seed",&[&t]);
    msp_session::compaction_fixture(profile.clone(),p,&t);
    let history=super::super::closed_code_composer::OrdinarySavedTranscript::control_receipts(profile,p,&t,std::time::Instant::now()+std::time::Duration::from_secs(7)).unwrap();
    assert_eq!(history.iter().filter(|v|v.kind=="Compaction").map(|v|v.status.as_str()).collect::<Vec<_>>(),["unknown","rejected","noop","compacted"]);
    assert_eq!(history.iter().filter(|v|v.kind=="Context").count(),3);
    run("native-cold-msp-compaction","verify",&[&t]);
}

#[test]
fn interactive_msp_session_reopens_in_the_original_controller_and_retains_uncertain_child_result() {
    use super::super::closed_code_composer::{msp_session, OrdinarySavedNavigation as Nav};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-msp").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(7);
    let run = |helper: &str, action: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                format!("test/fixtures/{helper}.mjs"),
                action.to_owned(),
                data.clone(),
                projects.clone(),
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let ids: serde_json::Value =
        serde_json::from_slice(&run("native-cold-navigation", "seed", &[])).unwrap();
    let p = ids["projects"][1].as_str().unwrap();
    let t = Nav::create_disconnected_muse(
        profile.clone(),
        p,
        ids["chats"][3].as_str(),
        "Interactive owner",
        until(),
    )
    .unwrap();
    run("native-cold-msp-session", "seed", &[&t]);
    let history_oracle = run("native-retained-history-client", "seed", &[&t]);
    msp_session::original_fixture(profile.clone(), p, &t, &history_oracle);
    run("native-cold-msp-session", "verify", &[&t]);
    let retained = run("native-cold-msp-session", "snapshot-retained", &[&t]);
    let fresh = msp_session::OrdinaryMspReview::load(profile.clone(),p,&t,until()).unwrap();
    assert_eq!(fresh.saved_session_id(),Some("owned-parent"));
    fresh.start_fresh(until()).unwrap();
    assert_eq!(run("native-cold-msp-session","snapshot-retained",&[&t]),retained);
    run("native-cold-msp-session","verify-fresh",&[&t]);

    run("native-cold-msp-pending", "seed-unowned", &[&t]);
    msp_session::pending_fixture(profile.clone(), p, &t, false);
    run("native-cold-msp-pending", "verify-unowned", &[&t]);
    run("native-cold-msp-pending", "seed-owned", &[&t]);
    msp_session::pending_fixture(profile.clone(), p, &t, true);
    run("native-cold-msp-pending", "verify-owned", &[&t]);
    msp_session::work_commands_fixture(profile.clone(), p, &t);
    run("native-cold-msp-work", "verify", &[&t]);
    let saved = super::super::closed_code_composer::OrdinarySavedTranscript::control_receipts(
        profile.clone(), p, &t, until()).unwrap();
    assert!(saved.iter().any(|r| r.kind == "Child" && r.status == "unknown" && r.detail.is_some()));
    assert!(saved.iter().any(|r| r.kind == "Question" && r.status.starts_with("settled") && r.target == "question-one"));

    let expected:serde_json::Value=serde_json::from_slice(&run("native-cold-msp-steering","seed",&[&t])).unwrap();
    msp_session::steering_fixture(profile.clone(),p,&t,expected["wire"].as_str().unwrap());
    run("native-cold-msp-steering","verify",&[&t]);
    msp_session::unknown_fixture(profile, p, &t);
}
