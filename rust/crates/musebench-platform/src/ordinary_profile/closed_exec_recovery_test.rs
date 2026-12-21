#[test]
fn interrupted_restricted_turns_recover_only_owned_receipts_without_replay() {
    use super::super::closed_code_composer::{OrdinarySavedNavigation as Nav,SavedExecReview,ColdComposerError};
    use serde_json::Value;
    use std::{process::Command,time::{Duration,Instant}};
    for scenario in ["intent","dispatched","accepted","unowned"] {
        let fixture=Fixture::new();
        let profile=Arc::new(fixture.create("exec-recovery").unwrap());
        let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data,projects)=roots.work_rehome_paths().unwrap();
        let deadline=||Instant::now()+Duration::from_secs(12);
        let run=|helper:&str,args:&[&str]|{
            let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{helper}.mjs")).args(args).output().unwrap();
            assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));out.stdout
        };
        let ids:Value=serde_json::from_slice(&run("native-cold-navigation",&["seed",&data,&projects])).unwrap();
        let project=ids["projects"][1].as_str().unwrap();
        let task=Nav::create_disconnected_muse(profile.clone(),project,ids["chats"][3].as_str(),"Recover saved turn",deadline()).unwrap();
        run("native-cold-exec-turn",&["seed",&data,&projects,&task]);
        let review=SavedExecReview::load(profile.clone(),project,&task,deadline()).unwrap();
        let binary=std::env::current_exe().unwrap();
        let mut active=review.prepare(binary.to_str().unwrap(),Some("1.4.14"),deadline()).unwrap();
        let id=active.prompt_id().to_owned();
        assert!(matches!(SavedExecReview::latest(profile.clone(),project,&task,deadline()),Err(ColdComposerError::Stale)|Err(ColdComposerError::Unsupported)));
        if matches!(scenario,"dispatched"|"accepted") {active.mark_dispatched(deadline()).unwrap();}
        if scenario=="accepted" {
            use musebench_core::exec_events::{RestrictedMode,RestrictedTurnFold};
            use serde_json::json;
            let mut fold=RestrictedTurnFold::new(RestrictedMode::ChatNoShell,None);
            let mut counts=[0usize;2];
            for line in include_str!("../../../../../test/fixtures/native-mcp-startup.jsonl").lines() {
                let mut row:Value=serde_json::from_str(line).unwrap();
                let event=row["payload_type"].as_str().unwrap();
                if event.starts_with("task.lifecycle.") || event=="task.stream.linked" {continue}
                let stream=usize::from(row["stream"]["kind"]!="session");counts[stream]+=1;
                row["sequence"]=json!(counts[stream]);fold.accept(row.to_string().as_bytes()).unwrap();
                active.observe(&fold,deadline()).unwrap();
                if fold.observed().is_some_and(|o|o["inputAccepted"]==true){break}
            }
            assert!(fold.observed().is_some_and(|o|o["inputAccepted"]==true));
        }
        drop(active);
        if scenario=="unowned" {
            let db=rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
            db.execute("UPDATE execution_receipts SET json=json_remove(json,'$.nativeRecovery') WHERE id=?1",[&id]).unwrap();
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();drop(db);
            assert!(SavedExecReview::latest(profile.clone(),project,&task,deadline()).is_err());
            let db=rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
            let phase:String=db.query_row("SELECT json_extract(json,'$.phase') FROM execution_receipts WHERE id=?1",[&id],|r|r.get(0)).unwrap();
            assert_eq!(phase,"intent");continue;
        }
        let result=SavedExecReview::latest(profile.clone(),project,&task,deadline()).unwrap().unwrap();
        assert_eq!(result.prompt_id,id);assert_eq!(result.result,"unknown");assert_eq!(result.acceptance,if scenario=="accepted" {"accepted"} else {"unknown"});assert!(!result.cleanup_confirmed);
        let again=SavedExecReview::latest(profile.clone(),project,&task,deadline()).unwrap().unwrap();
        assert_eq!(again.result,"unknown");assert_eq!(again.prompt_id,id);
        let check:Value=serde_json::from_slice(&run("native-cold-exec-recovery",&[&data,&projects,&task,&id,if scenario=="accepted" {"accepted"} else {"unknown"}])).unwrap();
        assert_eq!(check["originalReopened"],true);assert_eq!(check["otherTasksPreserved"],true);
    }
}
