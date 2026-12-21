// Offline paired oracle for a disposable cold native Chat/Plan turn.
import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {dirname,join,resolve} from 'node:path';
import {noLinks} from '../../scripts/rust-pilot-artifact.mjs';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createImageStore} from '../../src/controller/code-images.mjs';
import {createRunChangeStore} from '../../src/controller/run-changes.mjs';
import {restoreRuns} from '../../src/shared/activity.mjs';
import {createOrdinaryBoundCodeOperation} from '../../src/controller/native-code-boundary.mjs';

const [action,dataDir,projectsDir,taskId,receiptId,output] = process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const expectedPath=join(dataDir,'native-cold-exec-expected.json');
const text='Review this local note Ω.';
if(action==='seed'||action==='seed-refreshed'){
 const owner=Object.freeze({});
 const controller=await createController({...options,ordinaryOwner:owner});
 try {
  const state=controller.getState(),project=state.activeProject,task=state.task;
  assert.equal(task?.id,taskId);assert.equal(task.mode,'muse');assert.equal(task.nativeSession??null,null);
  if(action==='seed-refreshed'){
   assert.equal(resolve(dirname(project.root)),resolve(projectsDir));
   const packageFile=join(project.root,'package.json');await noLinks(packageFile);
   const pkg=JSON.parse(await readFile(packageFile,'utf8'));
   pkg.scripts={...pkg.scripts,'refreshed-local':'node never-executed.cjs'};
   await writeFile(packageFile,JSON.stringify(pkg));
   const selection=controller.readCodeSelection();
   const operation=createOrdinaryBoundCodeOperation({operationId:'fixture-refresh-before-reviewed-connect',method:'code.refresh',params:{target:selection.target,expected:{selection:selection.selection}}},{owner,authorize:async()=>{},assertLease:()=>true});
   assert.equal((await controller.dispatchBoundCode(operation)).outcome,'applied');
   const next=controller.getState();
   const listed=next.projects.find(p=>p.id===project.id);
   assert.equal(next.activeProject.scripts['refreshed-local'],'node never-executed.cjs');
   assert.notDeepEqual(listed.scripts,next.activeProject.scripts);
  }
  await controller.saveCodeDraft({projectId:project.id,taskId,text,mode:'chat',files:[],images:[],annotations:[]});
  const prepared=await controller.inspectContext({projectId:project.id,taskId,text,files:[],images:[],annotations:[]});
  assert.equal(prepared.historyMode,'replay');
  const {prompt,attachments,files,...summary}=prepared;
  assert.deepEqual(attachments,[]);
  const seed={project:project.id,task:taskId,draft:text,expectedPrompt:prompt,summary,revision:summary.receipt.revision};
  await writeFile(expectedPath,JSON.stringify({project:project.id,task:taskId,promptHash:summary.receipt.promptHash,revision:summary.receipt.revision}));
  console.log(JSON.stringify(seed));
 } finally { await controller.close(); }
}else if(action==='seed-retention'){
 const expected=JSON.parse(await readFile(expectedPath,'utf8'));
 const store=createImageStore(dataDir);
 const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=','base64');
 const source=await store.import(expected.project,{name:'Original source',dataUrl:`data:image/png;base64,${png.toString('base64')}`});
 const overlay=await store.import(expected.project,{name:'Annotated image',dataUrl:`data:image/png;base64,${Buffer.concat([png,Buffer.from([1])]).toString('base64')}`});
 overlay.annotation={source,marks:[{kind:'comment',x:0.5,y:1,text:'Reviewed'}]};
 await writeFile(join(dataDir,'native-cold-retention-images.json'),JSON.stringify({project:expected.project,source,overlay}));
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
 try {
  const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  assert.equal(app.task.id,taskId);
  const root=app.activeProject.root;
  task.runs=restoreRuns(Array.from({length:40},(_,i)=>({id:`retention-${String(i).padStart(2,'0')}`,promptId:`retention-${String(i).padStart(2,'0')}`,prompt:'Earlier fixture run',status:'completed',startedAt:'2026-01-01T00:00:00.000Z',activities:[],visuals:[]})),{interrupt:false});
  assert.equal(task.runs.length,40);
  task.runs[0].visuals=[{id:'visual:retention',kind:'tool',status:'completed',visual:{kind:'view',projectId:expected.project},images:[overlay]}];
  const captures=createRunChangeStore(db);
  for(let i=20;i<40;i++){const id=`retention-${String(i).padStart(2,'0')}`;captures.begin({taskId,runId:id,root,snapshot:{files:{}}});captures.finish(taskId,id,{files:{}},root);}
  assert.equal(db.prepare('SELECT count(*) AS n FROM run_changes WHERE task_id=?').get(taskId).n,20);
  app.task=task;
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),taskId);
  db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
 } finally {db.close();}
 const controller=await createController(options);
 try {assert.equal(controller.getState().task.runs.length,40);} finally {await controller.close();}
 console.log(JSON.stringify({runs:40,captures:20}));
}else if(action==='verify-retention'){
 const images=JSON.parse(await readFile(join(dataDir,'native-cold-retention-images.json'),'utf8'));
 const store=createImageStore(dataDir);
 await assert.rejects(store.read(images.project,images.source));
 await assert.rejects(store.read(images.project,images.overlay));
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
 try {
  const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.equal(task.runs.length,40);assert.ok(!task.runs.some(r=>r.id==='retention-00'));assert.ok(task.runs.some(r=>r.id===receiptId));
  const rows=db.prepare('SELECT run_id FROM run_changes WHERE task_id=? ORDER BY rowid').all(taskId).map(r=>r.run_id);
  assert.equal(rows.length,20);assert.ok(!rows.includes('retention-20'));assert.ok(rows.includes('retention-21'));assert.ok(rows.includes(receiptId));
  console.log(JSON.stringify({runs:40,captures:20,oldestRunRemoved:true,oldestCaptureRemoved:true,newRunRetained:true,annotatedOriginalsReleased:true}));
 } finally {db.close();}
}else if(action==='verify'){
 const expected=JSON.parse(await readFile(expectedPath,'utf8'));
 assert.equal(expected.task,taskId);
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
 let task,receipt,run,changes;
 try {
  task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  assert.deepEqual(app.task,task);assert.equal(app.activeProject.id,expected.project);
  assert.equal(app.drafts[expected.project+':'+taskId],undefined);
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(expected.project+':'+taskId),undefined);
  receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(receiptId,taskId).json);
  assert.equal(receipt.phase,'settled');assert.equal(receipt.result,'completed');assert.equal(receipt.acceptance,'accepted');
  assert.equal(receipt.promptHash,expected.promptHash);assert.equal(receipt.revision,expected.revision);
  assert.equal(task.nativeSession??null,null);assert.equal(task.contextSummary.receipt.promptHash,expected.promptHash);assert.equal(task.contextSummary.receipt.revision,expected.revision);
  run=task.runs.find(r=>r.id===receiptId||r.promptId===receiptId);assert.ok(run);assert.equal(run.status,'completed');
  const user=task.messages.find(m=>m.id===receiptId);assert.equal(user?.role,'user');assert.equal(user.text,text);
  const answer=task.messages.filter(m=>m.role==='assistant').at(-1);assert.equal(answer?.text,output);
  for(const message of [user,answer]){
   const history=db.prepare('SELECT role,text FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,message.id);
   assert.equal(history?.role,message.role);assert.equal(history?.text,message.text);
  }
  assert.ok(db.prepare('SELECT title FROM analytics_chats WHERE task_id=?').get(taskId));
  assert.ok(db.prepare("SELECT event_id FROM analytics_events WHERE task_id=? AND event_id=? AND kind='messages'").get(taskId,receiptId));
  const row=db.prepare('SELECT json FROM run_changes WHERE task_id=? AND run_id=?').get(taskId,receiptId);
  assert.ok(row);changes=JSON.parse(row.json);
  assert.equal(changes.status,'complete');assert.deepEqual(changes.files,[]);
  assert.deepEqual(changes.capturedFiles,[]);assert.deepEqual(changes.beforeFiles,changes.afterFiles);
  assert.ok(run.activities===undefined || Array.isArray(run.activities));
 } finally { db.close(); }
 const controller=await createController(options);
 try {
  assert.equal(controller.getState().task.id,taskId);
  assert.equal(controller.getState().task.nativeSession??null,null);
  const history=controller.readChatHistory({taskId,pageSize:20});
  assert.ok(history.messages.some(m=>m.id===receiptId&&m.text===text));
  assert.ok(history.messages.some(m=>m.role==='assistant'&&m.text===output));
  console.log(JSON.stringify({receipt:{phase:receipt.phase,result:receipt.result,acceptance:receipt.acceptance,promptHash:receipt.promptHash,revision:receipt.revision},run:{status:run.status,activities:run.activities??[]},changes:{status:changes.status,files:changes.files??[],reason:changes.reason??null},historyVerified:true,draftCleared:true,recentContext:controller.getState().task.recentContext}));
 } finally { await controller.close(); }
}else throw Error('Unknown cold execution fixture action.');

