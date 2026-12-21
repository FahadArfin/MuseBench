import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {join} from 'node:path';
import {createController} from '../../src/controller/index.mjs';
const [op,dataDir,projectsDir,taskId]=process.argv.slice(2);
const path=join(dataDir,'musebench.sqlite');
const options={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,executionPolicy:'ordinary-code-only-v1'};
const first='Review this local note Ω. First queued Plan.';
const second='Review this local note Ω. Second queued Plan.';
if(op==='seed'){
 const c=await createController(options);
 try{
  for(const text of [first,second,'Retain future Plan']) {
   const r=await c.dispatch({type:'queueMessage',text,mode:'plan',files:[],images:[],annotations:[],runOptions:{approval:'ask',reasoning:'high',budget:'standard'}});
   assert.equal(r.error,null);
  }
  const p=c.getState().activeProject.id;
  await c.saveCodeDraft({projectId:p,taskId,mode:'chat',text:'Preserve my draft.',files:[],images:[],annotations:[]});
 }finally{await c.close();}
 const db=new DatabaseSync(path);
 try {
  const record=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  record.promptQueue[2].futureAuthority={mode:'opaque',preserve:true};
  db.exec('BEGIN IMMEDIATE');
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(record),taskId);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(JSON.stringify(record));
  db.exec('COMMIT');
 }finally{db.close();}
 }else if(op==='recovery-seed'){
 const db=new DatabaseSync(path);
 try {
  const t=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  const original=t.promptQueue[0];
  const head={...original,id:'reviewed-sequence-crash',text:'Review this local note after a crash'};
  delete head.futureAuthority;
  t.promptQueue=[head,original];t.queuePaused=true;t.queueHold=true;
  db.exec('BEGIN IMMEDIATE');db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(t),taskId);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(JSON.stringify(t));db.exec('COMMIT');
 }finally{db.close();}
}else if(op==='recovery-verify'){
 const c=await createController(options);
 try{
  const t=c.getState().task;
  assert.equal(t.promptQueue[0].id,'reviewed-sequence-crash');assert.equal(t.promptQueue[0].delivery,'unknown');
  assert.equal(t.queuePaused,true);assert.equal(t.queueHold,true);
  assert.deepEqual(t.promptQueue[1].futureAuthority,{mode:'opaque',preserve:true});
 }finally{await c.close();}
}else if(op==='mutate'){
 const db=new DatabaseSync(path);
 try{
  const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  task.promptQueue[0].revision=(task.promptQueue[0].revision??0)+1;
  db.exec('BEGIN IMMEDIATE');
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),taskId);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(JSON.stringify(task));
  db.exec('COMMIT');
 }finally{db.close();}
}else if(op==='verify'){
 const c=await createController(options);
 try {
  const state=c.getState(),t=state.task;
  assert.equal(t.promptQueue.length,1);assert.deepEqual(t.promptQueue[0].futureAuthority,{mode:'opaque',preserve:true});
  assert.equal(t.queuePaused,true);assert.equal(t.queueHold,true);
  assert.deepEqual(t.runs.map(r=>r.prompt),[first,second]);assert.equal(t.runtimeComplete,true);
  assert.equal(state.drafts[t.projectId+':'+t.id].text,'Preserve my draft.');
 }finally{await c.close();}
 const db=new DatabaseSync(path);
 try{
  const rows=db.prepare('SELECT json FROM execution_receipts WHERE task_id=? ORDER BY rowid').all(taskId).map(r=>JSON.parse(r.json));
  assert.equal(rows.length,2);for(const r of rows){assert.equal(r.nativeQueuedPlan.resumed,true);assert.equal(r.result,'completed');assert.equal(r.cleanup,'confirmed');}
 }finally{db.close();}
}else throw Error('Unexpected fixture action.');
