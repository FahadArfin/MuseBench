import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';

const [action, dataDir, projectsDir, taskId] = process.argv.slice(2);
assert.equal(action, 'verify');
const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'));
let receipts;
try {
  const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  const task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.deepEqual(app.task, task);
  assert.equal(task.nativeSession.status, 'running');
  assert.equal(task.runs.find(r => r.runId === 'owned-turn').status, 'working');
  assert.ok(task.inputReceipts.some(r => r.userInputId === 'question-one' && r.status === 'settled'));
  const { childControlReceipts } = task;
  const admitted = childControlReceipts.filter(r =>
    r.sessionId === 'owned-parent' && ['chat-item', 'result-item', 'workflow-item', 'closed-item'].includes(r.itemId));
  assert.deepEqual(admitted.map(r => r.action), ['sendMessage', 'followupTask', 'reopen', 'retry', 'skip', 'sendMessage']);
  assert.deepEqual(admitted.map(r => r.status), ['accepted','accepted','accepted','accepted','accepted','unknown']);
  assert.equal(new Set(admitted.map(r => r.commandId)).size, admitted.length);
  assert.ok(admitted.every(r => r.revision === 7 && r.commandId[14] === '7'));
  assert.deepEqual(admitted.map(r => r.body ?? null), ['  Ordered 🟣 message  ', '  Reviewed follow-up  ', null, null, null, 'lose this receipt']);
  assert.deepEqual(admitted.filter(r => r.childId).map(r => [r.key,r.childId,r.attempt]),
    [['workflow-item:step-one','step-one',2],['workflow-item:step-two','step-two',1]]);
  assert.equal(childControlReceipts.find(r => r.commandId === 'legacy-command').body, 'Original retained note');
  receipts = childControlReceipts;
} finally { db.close(); }
const controller = await createController({ dataDir, projectsDir, newProjectsDir: projectsDir, schedulePollMs: 0 });
try {
  const original = controller.getState();
  assert.equal(original.task.id, taskId);
  assert.deepEqual(original.task.childControlReceipts, receipts);
  assert.equal(original.task.nativeSession.status, 'needs-recovery');
} finally { await controller.close(); }
