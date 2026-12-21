#[test]
fn ordinary_snapshot_matches_original_controller_on_held_wal() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(fixture.create("code-snapshot").unwrap())).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let script = r#"
      import assert from 'node:assert/strict';
      import {mkdir,writeFile} from 'node:fs/promises';
      import {join} from 'node:path';
      import {createInterface} from 'node:readline';
      import {DatabaseSync} from 'node:sqlite';
      import {projectCodeSnapshot} from './src/compat/rust-code-projection.mjs';
      import {hasOrdinaryProjectOrder,ordinarySidebarState} from './src/controller/ordinary-sidebar.mjs';
      import {createController} from './src/controller/index.mjs';
      import {createNativeOrdinaryCodeAdapter} from './src/compat/native-ordinary-code-adapter.mjs';
      import {createOrdinaryCodeRequest,ORDINARY_CODE_SCOPE} from './src/shared/native-ordinary-code-protocol.mjs';
      const [dataDir,projectsDir]=process.argv.slice(1);
      const project=join(projectsDir,'café-月'),other=join(projectsDir,'other');await Promise.all([mkdir(project),mkdir(other)]);
      await writeFile(join(project,'package.json'),JSON.stringify({name:'fixture',scripts:{zeta:'node z.js',alpha:'node a.js'}}));
      const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
      for(const action of [{type:'openProject',path:other},{type:'newTask',request:'First project chat',mode:'manual'},{type:'openProject',path:project},{type:'newTask',request:'Lune 🌙',mode:'manual'},{type:'newTask',request:'Autre 月',mode:'manual'}]){
       const result=await controller.dispatch(action);assert.equal(result.error,null);
      }
      let captures=0,issued=0;
      const source={...controller,getState(){captures++;return controller.getState();},readSnapshotOwners:controller.readOrdinarySnapshotOwners};
      const adapter=createNativeOrdinaryCodeAdapter({source,generation:'native-snapshot',assertCurrent:async()=>{},authorizeProject:async p=>p,onClosing(){},closeSource:async()=>controller.close()});
      const snapshot=reader=>adapter.endpoint.request(createOrdinaryCodeRequest({generation:'native-snapshot',method:'code.snapshot',requestId:'snapshot-'+(++issued),params:{},expectedScope:ORDINARY_CODE_SCOPE}),undefined,reader);
      const original=await snapshot();assert.ok(original.result,JSON.stringify(original.error));
      const lines=createInterface({input:process.stdin})[Symbol.asyncIterator]();
      async function held(scope){
       console.log(JSON.stringify(scope));
       return JSON.parse((await lines.next()).value);
      }
      captures=0;
      const actual=await snapshot(held);
      assert.equal(actual.error,undefined,JSON.stringify(actual.error));
      assert.deepEqual(actual.result,original.result);
      assert.equal(captures,0,'native snapshot should not clone complete controller state');
      const stale=await snapshot(async scope=>{
       const rows=await held(scope);
       await controller.dispatch({type:'newTask',mode:'manual',request:'Selection changed'});
       return rows;
      });
      assert.equal(stale.error?.code,'stale');
      const fallback=await snapshot(async()=>null);
      assert.ok(fallback.result.tasks.items.some(row=>row.title.includes('Selection changed')));
      const selection=controller.readCodeSelection(),history=controller.readChatHistory({taskId:selection.target.taskId}).messages;
      await adapter.endpoint.close();
      // Closing persists queueHold and can advance the selected chat's updatedAt.
      // Compare the cold read against the original projector at that revision.
      const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
      const saved=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);db.close();
      const result=projectCodeSnapshot(ordinarySidebarState(saved),selection,'0',{preserveSidebarOrder:hasOrdinaryProjectOrder(saved)});
      console.log(JSON.stringify({active:result.active,activeProjectRoot:saved.activeProject?.root??null,projects:result.projects.items,tasks:result.tasks.items.map(({runtimeBusy,runtimeStatus,...task})=>task),memories:result.memories,workflows:result.workflows,history:history.map(({id,role,text})=>({id,role,text}))}));
      process.stdin.destroy();
    "#;
    let mut child = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", script, &data, &projects])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    for _ in 0..2 {
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let scope: serde_json::Value =
            serde_json::from_str(&line).expect("actual controller requested native snapshot");
        let read = roots
            .read_code_snapshot(&scope, Instant::now() + Duration::from_secs(2))
            .unwrap()
            .expect("held original schema supported");
        writeln!(child.stdin.as_mut().unwrap(), "{}", read).unwrap();
    }
    drop(child.stdin.take());
    let mut last = String::new();
    output.read_line(&mut last).unwrap();
    assert!(child.wait().unwrap().success());
    let mut expected: serde_json::Value = serde_json::from_str(&last).unwrap();
    let history = expected.as_object_mut().unwrap().remove("history").unwrap();
    let deadline = || Instant::now() + Duration::from_secs(2);
    let path = Path::new(&data);
    assert!(!path.join("musebench.sqlite-wal").exists());
    let cold = roots
        .read_bootstrap_sidebar(deadline())
        .unwrap()
        .expect("cold read without helper");
    assert_eq!(cold, expected);
    let active = cold["active"]["projectId"].as_str().unwrap();
    assert_eq!(
        roots
            .read_bootstrap_project_tasks(active, deadline())
            .unwrap()
            .unwrap(),
        cold["tasks"]
    );
    let other = cold["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] != active)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let other_tasks = roots
        .read_bootstrap_project_tasks(other, deadline())
        .unwrap()
        .unwrap();
    assert_eq!(other_tasks[0]["title"], "First project chat");
    assert_eq!(other_tasks[0]["projectId"], other);
    assert!(
        roots
            .read_bootstrap_project_tasks("missing", deadline())
            .is_err()
    );
    let page = roots
        .read_bootstrap_history(cold["active"]["taskId"].as_str().unwrap(), None, deadline())
        .unwrap()
        .unwrap();
    let mut actual = page["messages"].clone();
    for row in actual.as_array_mut().unwrap() {
        row.as_object_mut()
            .unwrap()
            .retain(|key, _| ["id", "role", "text"].contains(&key.as_str()));
    }
    assert_eq!(actual, history);
    assert!(!path.join("musebench.sqlite-wal").exists());
    assert!(!path.join("musebench.sqlite-shm").exists());
}

#[test]
fn legacy_sidebar_reopens_without_writing_and_rejects_null_and_busy_owner() {
    use serde_json::Value;
    use rusqlite::Connection;
    use std::{process::Command, time::{Duration, Instant}};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("legacy-sidebar-defaults").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let seeded = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-navigation.mjs", "seed", &data, &projects])
        .output().unwrap();
    assert!(seeded.status.success(), "{}", String::from_utf8_lossy(&seeded.stderr));
    let ids: Value = serde_json::from_slice(&seeded.stdout).unwrap();
    let path = Path::new(&data).join("musebench.sqlite");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=DELETE;").unwrap();
        db.execute("UPDATE app SET json=json_remove(json,'$.memories','$.workflows') WHERE id=1", []).unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let until = || Instant::now() + Duration::from_secs(5);
    let first = crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until()).unwrap().unwrap();
    assert_eq!(first["active"]["projectId"], ids["projects"][1]);
    assert_eq!(first["active"]["taskId"], ids["chats"][3]);
    assert_eq!(first["memories"], "");
    assert_eq!(first["workflows"], super::fresh_controller::default_workflows().unwrap());
    let second = crate::process::OrdinaryWorker::read_bootstrap_sidebar(profile.clone(), until()).unwrap().unwrap();
    assert_eq!(first, second);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // A competing native database writer fences a new reader until its deadline.
    let held = roots.handles.database_access.write(until()).unwrap();
    let other = profile.clone();
    let blocked = std::thread::spawn(move || crate::process::OrdinaryWorker::read_bootstrap_sidebar(
        other, Instant::now() + Duration::from_millis(30))).join().unwrap();
    assert!(blocked.is_err());
    drop(held);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    {
        let db = Connection::open(&path).unwrap();
        db.execute("UPDATE app SET json=json_set(json,'$.memories',NULL) WHERE id=1", []).unwrap();
    }
    let null_bytes = std::fs::read(&path).unwrap();
    assert!(crate::process::OrdinaryWorker::read_bootstrap_sidebar(profile, until()).unwrap().is_none());
    assert_eq!(std::fs::read(&path).unwrap(), null_bytes);
}
