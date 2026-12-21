import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';
import { createExecutionLedger } from '../../src/controller/execution-ledger.mjs';
import { confirmedInputText } from '../../src/shared/user-input.mjs';

const [action, dataDir, projectsDir, taskId] = process.argv.slice(2);
const selected = (db) => {
  const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  const task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.deepEqual(app.task, task);
  return { app, task };
};
const promptId = '75a32058-cd31-4679-9787-2cae4b0b835b';
const nativeId = 'owned-parent', turnId = 'owned-turn';
const text = 'Retained original user prompt';
const old = { sessionId: 'older', userInputId: 'older-question', status: 'settled', outcome: 'cancelled', legacyKey: 7 };

const outstanding = { sessionId: 'older', userInputId: 'old-in-flight', status: 'accepted', commandId: 'older-command', original: 'retained' };
function seed(db, withEvidence) {
  const { app, task } = selected(db);
  assert.equal(task.mode, 'muse');
  task.nativeSession = { id: nativeId, root: app.activeProject.root, transport: 'msp',
    seeded: true, status: 'needs-recovery', fullAccess: true, workspaceTools: false };
  task.inputReceipts = [old, outstanding];
  if (withEvidence) {
    const date = '2026-11-04T10:35:00.000Z';
    const message = { id: promptId, text, role: 'user', at: date, outcome: 'interrupted' };
    task.messages.push(message);
    task.runs = [{ id: promptId, promptId, prompt: text, runId: turnId, status: 'interrupted',
      ownedRunIds: [turnId], startedAt: date, reason: '', activities: [], visuals: [], visualsTruncated: false, truncated: false }];
    const ledger = createExecutionLedger(db);
    ledger.begin(taskId, { id: promptId, nativeSessionId: nativeId, runId: turnId, revision: 'r109-fixture',
      promptHash: 'synthetic', binary: null, hostVersion: null, processId: null });
    ledger.patch(promptId, { phase: 'settled', result: 'unknown', acceptance: 'accepted' });
    const { text: _full, ...metadata } = message;
    db.prepare("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,'user',?,?)")
      .run(taskId, promptId, text, JSON.stringify({ ...metadata, captureTruncated: false }));
  }
  const json = JSON.stringify(task);
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(json, taskId);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(json);
}
function checkUnowned(db) {
  const { task } = selected(db);
  assert.equal(task.nativeSession.status, 'needs-recovery');
  assert.equal(task.queuePaused, true);
  assert.equal(task.queueHold, true);
  assert.deepEqual(task.inputReceipts, [old, { ...outstanding, status: 'unknown' }]);
  assert.equal(db.prepare('SELECT count(*) n FROM execution_receipts WHERE task_id=?').get(taskId).n, 0);
}
function checkSaved(db) {
  const { app, task } = selected(db);
  assert.equal(app.tasks.find(r => r.id === taskId).updatedAt, task.updatedAt);
  assert.equal(task.nativeSession.status, 'running');
  const run = task.runs.find(r => r.id === promptId && r.runId === turnId);
  assert.equal(run.status, 'waiting');
  assert.deepEqual(task.inputReceipts.find(r => r.userInputId === 'older-question'), old);
  assert.deepEqual(task.inputReceipts.find(r => r.userInputId === 'old-in-flight'), { ...outstanding, status: 'unknown' });
  const answer = task.inputReceipts.find(r => r.userInputId === 'question-one');
  assert.equal(answer.status, 'settled');
  assert.equal(answer.outcome, 'answered');
  assert.equal(answer.operation, 'answer');
  assert.deepEqual(answer.submittedAnswers, answer.confirmedAnswers);
  const formatted = confirmedInputText(answer);
  assert.ok(formatted?.includes('My answer: Blue'));
  const id = 'input:owned-parent:question-one';
  const message = task.messages.filter(v => v.id === id);
  assert.equal(message.length, 1);
  assert.equal(message[0].turnId, promptId);
  assert.equal(message[0].text, formatted);
  const history = db.prepare('SELECT role,text,metadata FROM chat_history WHERE task_id=? AND message_id=?').get(taskId, id);
  assert.equal(history.text, formatted);
  assert.equal(history.role, 'user');
  assert.equal(JSON.parse(history.metadata).turnId, promptId);
  assert.ok(db.prepare('SELECT count(*) n FROM history_terms WHERE task_id=? AND message_id=?').get(taskId, id).n);
  const cancelled = task.inputReceipts.find(r => r.userInputId === 'question-cancel');
  assert.equal(cancelled.status,'settled');assert.equal(cancelled.operation,'cancel');assert.equal(cancelled.outcome,'cancelled');
  assert.ok(!task.messages.some(m=>m.id==='input:owned-parent:question-cancel'));
  const lost = task.inputReceipts.find(r => r.userInputId === 'question-lost');
  assert.equal(lost.status, 'unknown');
  assert.ok(!Object.hasOwn(lost, 'confirmedAnswers'));
  assert.ok(!task.messages.some(v => v.id === 'input:owned-parent:question-lost'));
  return task.inputReceipts;
}
const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'));
let receipts;
try {
  if (action === 'seed-unowned' || action === 'seed-owned') {
    db.exec('BEGIN IMMEDIATE');
    seed(db, action === 'seed-owned');
    db.exec('COMMIT');
  } else if (action === 'verify-unowned') checkUnowned(db);
  else if (action === 'verify-owned') receipts = checkSaved(db);
  else throw Error('Unknown MSP restoration check.');
} finally { db.close(); }
if (receipts) {
  const controller = await createController({ dataDir, projectsDir, newProjectsDir: projectsDir, schedulePollMs: 0 });
  try {
    const original = controller.getState();
    assert.equal(original.task.id, taskId);
    assert.deepEqual(original.task.inputReceipts, receipts);
    assert.equal(original.task.nativeSession.status, 'needs-recovery');
    assert.equal(original.task.executionReceipts.find(r => r.id === promptId).result, 'unknown');
    assert.equal(original.task.messages.filter(m => m.id === 'input:owned-parent:question-one').length, 1);
  } finally { await controller.close(); }
}
