import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { prepareRecentContext, validateRecentContext } from '../../src/controller/recent-context.mjs';
import { composeChatContext } from '../../src/shared/chat-context.mjs';
import { createHistoryStore } from '../../src/controller/chat-history.mjs';

const [phase, dataDir, , taskId, promptId, expectedDigest] = process.argv.slice(2);
const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'), { readOnly: phase !== 'seed' });
try {
  const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  const task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.deepEqual(app.task, task);
  const session = task.nativeSession.id;
  const key = `${task.projectId}:${taskId}`;
  if (phase === 'seed') {
    const previous = {id:'fixture-prior-message',role:'assistant',text:'Previous saved response Ω.',at:'2026-11-04T10:34:00.000Z'};
    createHistoryStore(db).put(taskId, previous);
    task.messages.push(previous);
    task.contextCompactions = [...(task.contextCompactions ?? []), { sessionId:session, itemId:'fixture-compaction', revision:1, status:'compacted' }];
    const capsule = prepareRecentContext(task, session, 4);
    const text = 'Review the saved project note Ω.';
    task.promptQueue = [{ id:'fixture-queued-request', text, mode:'chat', files:[], images:[], annotations:[],
      runOptions:task.runOptions, at:'2026-11-04T10:35:00.000Z', recentContext:capsule }];
    task.recentContext = {count:4,autoPrepare:true,prepared:null,stagedDigest:null};
    task.queuePaused = true;
    task.queueHold = true;
    const prompt = composeChatContext({task, project:app.activeProject, memories:app.memories, text,
      history:false, nativeSession:true, recentContext:capsule}).prompt;
    app.task = task;
    db.exec('BEGIN IMMEDIATE');
    db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task), taskId);
    db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));
    db.exec('COMMIT');
    console.log(JSON.stringify({prompt, digest:capsule.digest}));
  } else {
    const row = task.promptQueue.find(v => v.id === 'fixture-queued-request');
    const draft = JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key).json);
    assert.equal(draft.text, 'Review the saved project note Ω.');
    const receipt = JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(promptId,taskId).json);
    assert.equal(task.contextSummary.receipt.recentContext.digest, expectedDigest);
    if (phase === 'accepted') {
      assert.equal(row, undefined);
      assert.equal(receipt.acceptance, 'accepted');
      assert.equal(receipt.result, 'completed');
      assert.equal(task.recentContext.autoPrepare, true);
      assert.equal(task.recentContext.stagedDigest, null);
      validateRecentContext(task.recentContext.prepared, task, session);
    } else if (phase === 'accepted-unknown') {
      assert.equal(row, undefined);
      assert.equal(receipt.acceptance, 'accepted');
      assert.equal(receipt.result, 'unknown');
    } else if (phase === 'not-sent') {
      assert.equal(row.delivery, 'ready');
      validateRecentContext(row.recentContext, task, session);
      assert.equal(receipt.result, 'rejected');
      assert.equal(task.queueHold, true);
    } else if (phase === 'unknown') {
      assert.equal(row.delivery, 'unknown');
      validateRecentContext(row.recentContext, task, session);
      assert.equal(receipt.result, 'unknown');
      assert.equal(task.queueHold, true);
    } else throw Error('Unknown phase');
    console.log(JSON.stringify({phase}));
  }
} finally { db.close(); }
