import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';

const [action, dataDir, projectsDir, taskId, id] = process.argv.slice(2);
assert.equal(action, 'verify');
const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'), { readOnly: true });
try {
  const receipt = JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(id,taskId).json);
  assert.deepEqual([receipt.phase,receipt.result,receipt.acceptance,receipt.cleanup], ['settled','cancelled','accepted','confirmed']);
  assert.ok(receipt.runId && receipt.nativeSessionId);
  const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.deepEqual(JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json).task,task);
  assert.equal(task.nativeSession ?? null, null);
  assert.equal(task.runs.find(run=>run.id===id).status,'cancelled');
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(task.projectId+':'+task.id), undefined);
  assert.equal(db.prepare('SELECT count(*) n FROM activity_inbox WHERE task_id=? AND source_id=? AND kind=?').get(taskId,id,'run_stopped').n,1);
} finally { db.close(); }
const ctrl=await createController({ dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0 });
try {
  const state=ctrl.getState();
  assert.equal(state.task.id,taskId);
  assert.equal(state.task.executionReceipts.find(row=>row.id===id).result,'cancelled');
  assert.equal(state.task.messages.find(row=>row.id===id).outcome,'cancelled');
  assert.ok(ctrl.readChatHistory({taskId,pageSize:20}).messages.some(row=>row.id===id && row.outcome==='cancelled'));
  console.log(JSON.stringify({historyVerified:true}));
} finally { await ctrl.close(); }
