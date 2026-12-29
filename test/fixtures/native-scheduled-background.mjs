// Disposable original-controller oracle for a native scheduled Chat.
import assert from 'node:assert/strict';
import {readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createCodeSchedules} from '../../src/controller/code-schedules.mjs';
import {execFileSync} from 'node:child_process';
import {isAbsolute,resolve} from 'node:path';

const [action,dataDir,projectsDir,selected] = process.argv.slice(2);
const path = join(dataDir,'musebench.sqlite');
const expectedPath = join(dataDir,'scheduled-background-expected.json');
const options = {dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
if(action==='seed') {
  const db = new DatabaseSync(path,{readOnly:true});
  try {
    const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.equal(app.task.id,selected);
    const key = `${app.activeProject.id}:${selected}`;
    const draft = JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key).json);
    await writeFile(expectedPath,JSON.stringify({task:app.task,project:app.activeProject,key,draft}));
    console.log(JSON.stringify({project:app.activeProject.id,selected,startAt:new Date(Date.now()+45000).toISOString()}));
  } finally { db.close(); }
} else if(action==='verify-paused') {
  const expected=JSON.parse(await readFile(expectedPath,'utf8'));
  // Reopen the original schedule owner without also normalizing the selected
  // chat through controller startup; this path does not execute a runtime.
  const db=new DatabaseSync(path);
  try {
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.deepEqual(app.task,expected.task);assert.deepEqual(app.activeProject,expected.project);
    assert.deepEqual(app.drafts[expected.key],expected.draft);
    assert.deepEqual(JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(expected.key).json),expected.draft);
    const rows=createCodeSchedules(db).list().filter(r=>r.spec.title==='Synthetic scheduled Chat');
    assert.equal(rows.length,1);assert.equal(rows[0].enabled,false);
    assert.equal(rows[0].active,null);assert.equal(rows[0].attempts,0);assert.deepEqual(rows[0].history,[]);
    assert.equal(db.prepare("SELECT count(*) AS n FROM tasks WHERE json_extract(json,'$.scheduleOrigin.id') IS NOT NULL").get().n,0);
    console.log(JSON.stringify({verified:true,paused:true,noScheduledChild:true}));
  } finally {db.close();}
} else if(action==='interrupt' || action==='history-interrupt' || action==='foreign-interrupt') {
  // Test-only crash image, reconstructed from the already-proven native child.
  const db=new DatabaseSync(path);
  try {
    db.exec('BEGIN IMMEDIATE');
    const row=db.prepare("SELECT id,json FROM code_schedules WHERE json_extract(json,'$.spec.title')='Synthetic scheduled Chat'").get();
    const schedule=JSON.parse(row.json), history=schedule.history[0];
    assert.ok(history?.taskId);
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(history.taskId).json);
    const run=task.runs.at(-1), record=db.prepare('SELECT json FROM execution_receipts WHERE id=?').get(run.promptId);
    const receipt=JSON.parse(record.json);
    Object.assign(receipt,{phase:'intent',result:'unknown',acceptance:'unknown',delivery:'not-requested',runId:null,nativeSessionId:null});
    if(action==='foreign-interrupt')delete receipt.nativeRecovery;
    Object.assign(run,{status:'queued',runId:null,ownedRunIds:[],activities:[]});
    task.runtimeComplete=false;
    const capture={taskId:task.id,runId:receipt.id,root:schedule.root,status:'pending',createdAt:receipt.createdAt,baseline:{}};
    db.prepare('UPDATE execution_receipts SET json=? WHERE id=?').run(JSON.stringify(receipt),receipt.id);
    db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),task.id);
    db.prepare('UPDATE run_changes SET json=? WHERE task_id=? AND run_id=?').run(JSON.stringify(capture),task.id,receipt.id);
    db.prepare("UPDATE app SET json=json_set(json,'$.tasks',json((SELECT json_group_array(json(CASE WHEN json_extract(value,'$.id')=? THEN json_set(value,'$.runtimeComplete',json('false')) ELSE value END)) FROM json_each(app.json,'$.tasks')))) WHERE id=1").run(task.id);
    if(action==='interrupt') {
      schedule.active={...history,status:'starting',endedAt:null,reason:null,spec:schedule.spec};
      schedule.history=[];schedule.outcomes=0;
    }
    db.prepare('UPDATE code_schedules SET json=? WHERE id=?').run(JSON.stringify(schedule),row.id);
    db.exec('COMMIT');
    console.log(JSON.stringify({task:task.id,receipt:receipt.id}));
  } catch(error) { db.exec('ROLLBACK');throw error; } finally {db.close();}
} else if(action==='verify-foreign') {
  const db=new DatabaseSync(path,{readOnly:true});
  try {
    const schedule=JSON.parse(db.prepare("SELECT json FROM code_schedules WHERE json_extract(json,'$.spec.title')='Synthetic scheduled Chat'").get().json);
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(schedule.history[0].taskId).json);
    const receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=?').get(task.runs.at(-1).promptId).json);
    assert.equal(receipt.phase,'intent');assert.equal(receipt.nativeRecovery,undefined);
    console.log(JSON.stringify({untouched:true}));
  } finally {db.close();}
} else if(action==='verify-recovery') {
  const expected=JSON.parse(await readFile(expectedPath,'utf8'));
  const db=new DatabaseSync(path,{readOnly:true});
  try {
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.deepEqual(app.task,expected.task); assert.deepEqual(app.drafts[expected.key],expected.draft);
    const schedule=JSON.parse(db.prepare("SELECT json FROM code_schedules WHERE json_extract(json,'$.spec.title')='Synthetic scheduled Chat'").get().json);
    assert.equal(schedule.active,null);assert.equal(schedule.history[0].status,'uncertain');
    const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(schedule.history[0].taskId).json);
    const run=task.runs.at(-1), receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=?').get(run.promptId).json);
    assert.equal(receipt.phase,'settled');assert.equal(receipt.result,'unknown');assert.equal(receipt.cleanup,'unknown');
    assert.equal(run.status,'interrupted');
    const capture=JSON.parse(db.prepare('SELECT json FROM run_changes WHERE task_id=? AND run_id=?').get(task.id,receipt.id).json);
    assert.equal(capture.status,'unavailable');
    console.log(JSON.stringify({verified:true,task:task.id}));
  } finally {db.close();}
} else if(action==='verify') {
  const expected = JSON.parse(await readFile(expectedPath,'utf8'));
  const db = new DatabaseSync(path,{readOnly:true});
  let task, run, receipt;
  try {
    const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.deepEqual(app.task,expected.task);
    assert.deepEqual(app.activeProject,expected.project);
    assert.deepEqual(app.drafts[expected.key],expected.draft);
    assert.deepEqual(JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(expected.key).json),expected.draft);
    const schedules=db.prepare('SELECT json FROM code_schedules').all().map(r=>JSON.parse(r.json));
    const schedule=schedules.find(r=>r.spec.title==='Synthetic scheduled Chat');
    assert.equal(schedules.filter(r=>r.spec.title==='Synthetic scheduled Chat').length,1);
    assert.ok(schedule); assert.equal(schedule.active,null); assert.equal(schedule.enabled,false);
    assert.equal(schedule.attempts,1); assert.equal(schedule.outcomes,1);
    assert.equal(schedule.history.length,1); assert.equal(schedule.history[0].status,'completed');
    assert.ok(Date.parse(schedule.nextAt)>Date.parse(schedule.history[0].dueAt));
    // Share the pinned Electron oracle with native-saved-schedules even when
    // npm's install scripts are disabled in the standalone test checkout.
    const electron=process.env.MUSEBENCH_TEST_ELECTRON_NODE ?? resolve('node_modules/electron/dist/electron.exe');
    assert.ok(isAbsolute(electron),'MUSEBENCH_TEST_ELECTRON_NODE must be an absolute path');
    const desktopRoot=JSON.parse(execFileSync(electron,
      [resolve('test/fixtures/native-saved-schedules.mjs'),'electron-root',expected.project.root],
      {encoding:'utf8',windowsHide:true,timeout:6000,env:{...process.env,ELECTRON_RUN_AS_NODE:'1'}}));
    assert.equal(schedule.rootIdentity,desktopRoot);
    const taskId=schedule.history[0].taskId;
    assert.ok(taskId); assert.notEqual(taskId,expected.task.id);
    const children=db.prepare("SELECT id FROM tasks WHERE json_extract(json,'$.scheduleOrigin.id')=?").all(schedule.id);
    assert.deepEqual(children.map(row=>row.id),[taskId]);
    assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(taskId).n,1);
    task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
    assert.equal(task.scheduleOrigin.id,schedule.id);
    assert.equal(task.scheduleOrigin.runId,schedule.history[0].id);
    assert.equal(task.request,'Review this local note Ω.');
    run=task.runs.at(-1); assert.equal(run.status,'completed');
    receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(run.promptId,taskId).json);
    assert.equal(receipt.phase,'settled'); assert.equal(receipt.result,'completed'); assert.equal(receipt.acceptance,'accepted');
    assert.ok(task.messages.some(m=>m.role==='user'&&m.text==='Review this local note Ω.'));
    assert.ok(task.messages.some(m=>m.role==='assistant'&&m.text==='Pinned inert answer Ω.'));
    assert.equal(db.prepare('SELECT count(*) AS n FROM code_drafts WHERE draft_key=?').get(`${expected.project.id}:${taskId}`).n,0);
  } finally { db.close(); }
  const runtime={snapshot:()=>({status:'unavailable',reason:'Disconnected fixture',binary:null,sdkVersion:'unavailable',liveVerified:false}),disconnect:async()=>{}};
  const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,runtime,
    runtimeFactory:()=>{throw Error('This read-only fixture must not launch a runtime.');}});
  try {
    assert.equal(controller.getState().task.id,expected.task.id);
    const history=controller.readChatHistory({taskId:task.id,pageSize:20});
    assert.ok(history.messages.some(m=>m.role==='assistant'&&m.text==='Pinned inert answer Ω.'));
    const schedules=controller.readCodeSchedules();
    assert.equal(schedules.available,true);
    const row=schedules.rows.find(r=>r.spec.title==='Synthetic scheduled Chat');
    assert.ok(row); assert.equal(row.history[0].status,'completed');
    console.log(JSON.stringify({verified:true,selected:expected.task.id,task:task.id,receipt:receipt.id,exactlyOneChildAndReceipt:true}));
  } finally { await controller.close(); }
} else throw Error('Unexpected scheduled background fixture action');
