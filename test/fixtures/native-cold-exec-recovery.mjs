// Original controller cold-reopen oracle, used only with disposable profiles.
import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {join} from 'node:path';
import {createController} from '../../src/controller/index.mjs';
const [dataDir,projectsDir,taskId,promptId,expectedAcceptance] = process.argv.slice(2);
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
let before;
try {
 const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
 const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
 const receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE task_id=? AND id=?').get(taskId,promptId).json);
 const capture=JSON.parse(db.prepare('SELECT json FROM run_changes WHERE task_id=? AND run_id=?').get(taskId,promptId).json);
 assert.deepEqual(app.task,task);assert.equal(receipt.phase,'settled');assert.equal(receipt.result,'unknown');
 assert.equal(receipt.acceptance,expectedAcceptance);assert.equal(receipt.cleanup,'unknown');
 assert.equal(receipt.reason,'App restarted before a settled result was recorded.');
 assert.equal(capture.status,'unavailable');assert.equal(capture.reason,'The app restarted before the after-snapshot was confirmed.');
 assert.equal(task.runs.find(r=>r.id===promptId)?.status,'interrupted');
 assert.equal(task.messages.find(m=>m.id===promptId)?.outcome,'interrupted');
 assert.ok(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(task.projectId+':'+taskId));
 before={tasks:db.prepare('SELECT id,json FROM tasks WHERE id<>? ORDER BY id').all(taskId),project:task.projectId};
} finally {db.close();}
const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
try {
 const state=controller.getState();assert.equal(state.task.id,taskId);
 const receipt=state.task.executionReceipts.find(r=>r.id===promptId);
 assert.equal(receipt.result,'unknown');assert.equal(receipt.phase,'settled');
 assert.equal(state.task.runs.find(r=>r.id===promptId)?.status,'interrupted');
 assert.equal(state.task.messages.find(r=>r.id===promptId)?.outcome,'interrupted');
 assert.ok(controller.readChatHistory({taskId,pageSize:20}).messages.some(m=>m.id===promptId));
} finally {await controller.close();}
const after=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
try {assert.deepEqual(after.prepare('SELECT id,json FROM tasks WHERE id<>? ORDER BY id').all(taskId),before.tasks);}
finally {after.close();}
console.log(JSON.stringify({unknown:true,originalReopened:true,draftRetained:true,otherTasksPreserved:true}));
