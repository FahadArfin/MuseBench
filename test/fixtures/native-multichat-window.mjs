// Reopen the normal-window fixture with the original controller in a separate process.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';

const root=path.resolve(process.argv[2]);
assert.equal(path.basename(path.dirname(root)),'private-window-proofs');
const profile=path.join(root,'disposable-profile');
const dataDir=path.join(profile,'source-data'),projectsDir=path.join(profile,'new-projects');
const read=async file=>JSON.parse(await readFile(file,'utf8'));
const observed=await read(path.join(root,'run','observed.json'));
const [a,b,c]=observed.rows;
assert.equal(new Set(observed.rows.map(r=>r[0])).size,3);
assert.equal(new Set(observed.rows.map(r=>r[1])).size,3);
assert.equal(new Set(observed.prompts).size,2);
assert.equal(new Set(observed.pids).size,2);
const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'),{readOnly:true});
try{
 const original=(sql,...args)=>JSON.parse(db.prepare(sql).get(...args).json);
 const app=original('SELECT json FROM app WHERE id=1');
 assert.equal(app.activeProject.id,a[0]);assert.equal(app.task.id,a[1]);
 for(const [i,[project,task]] of [a,b].entries()){
  const chat=original('SELECT json FROM tasks WHERE id=?',task);
  const id=observed.prompts[i],result=i?'cancelled':'completed';
  assert.equal(chat.projectId,project);
  assert.equal(chat.runs.find(r=>r.id===id).status,result);
  const receipt=original('SELECT json FROM execution_receipts WHERE task_id=? AND id=?',task,id);
  assert.deepEqual([receipt.phase,receipt.acceptance,receipt.result,receipt.cleanup],['settled','accepted',result,'confirmed']);
  assert.equal(receipt.nativeRecovery.projectId,project);assert.equal(receipt.nativeRecovery.taskId,task);
  assert.equal(db.prepare('SELECT count(*) n FROM execution_receipts WHERE task_id=?').get(task).n,1);
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(project+':'+task),undefined);
 }
 const originalC=original('SELECT json FROM tasks WHERE id=?',c[1]);
 assert.equal(originalC.nativeSession.id,'owned-parent');
 assert.ok(originalC.runs.find(r=>r.id==='75a32058-cd31-4679-9787-2cae4b0b835b'&&r.runId==='owned-turn'));
}finally{db.close()}
// Original task JSON has no approval-decision ledger. The same matched native
// receipt which enabled the UI confirmation persists only the command and status.
const requirement=createHash('sha256').update(JSON.stringify([c[0],c[1],'owned-parent','owned-turn','approval-one',0])).digest('hex');
const marker=await read(path.join(profile,'ordinary-msp-approval-'+requirement+'.json'));
assert.equal(marker.requirement,requirement);
const disposition=await read(path.join(profile,'ordinary-msp-response-'+marker.command+'-settled.json'));
assert.deepEqual(disposition,{version:1,command:marker.command,status:'settled'});
const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
try{
 assert.equal(controller.getState().task.id,a[1]);
 for(const [i,[,task]] of [a,b].entries()){
  const {messages}=controller.readChatHistory({taskId:task,pageSize:24});
  assert.ok(messages.some(m=>m.role==='user'&&m.id===observed.prompts[i]&&m.text===(i?'Private-window second chat Ω.':'Private-window first chat Ω.')));
  assert.equal(messages.some(m=>m.role==='assistant'&&m.turnId===observed.prompts[i]&&m.text==='Pinned inert answer Ω. [Readme](README.md)'),!i);
 }
 console.log(JSON.stringify({originalSelected:a[1],outcomes:['completed','cancelled'],approvalTask:c[1],approvalCommand:marker.command,approvalReceipt:disposition.status}));
}finally{await controller.close()}
