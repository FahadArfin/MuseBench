import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { restoreRecentContext, validateRecentContext } from '../../src/controller/recent-context.mjs';
const [phase, dataDir, , taskId] = process.argv.slice(2);
const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'), { readOnly: true });
try {
  const task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  assert.deepEqual(app.task, task);
  const recent = restoreRecentContext(task.recentContext);
  if (phase === 'queued') {
    assert.equal(recent.stagedDigest, null);
    assert.equal(recent.prepared, null);
    assert.equal(task.queuePaused, true);
    assert.equal(task.queueHold, true);
    assert.equal(task.promptQueue.length, 1);
    const item = task.promptQueue[0];
    assert.equal(item.text, 'Review this local note Ω.');
    assert.equal(item.mode, 'chat');
    validateRecentContext(item.recentContext, task, task.nativeSession.id);
    const key = `${task.projectId}:${taskId}`;
    assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key), undefined);
    assert.equal(app.drafts[key], undefined);
  } else if (phase === 'staged') {
    assert.ok(recent.prepared);
    validateRecentContext(recent.prepared, task, task.nativeSession.id);
    assert.equal(recent.stagedDigest, recent.prepared.digest);
    assert.equal(recent.autoPrepare, true);
  } else if (phase === 'cleared') {
    assert.ok(recent.prepared);
    validateRecentContext(recent.prepared, task, task.nativeSession.id);
    assert.equal(recent.stagedDigest, null);
    assert.equal(recent.autoPrepare, false);
  } else if (phase === 'restaged') {
    assert.ok(recent.prepared);
    validateRecentContext(recent.prepared, task, task.nativeSession.id);
    assert.equal(recent.stagedDigest, recent.prepared.digest);
    assert.equal(recent.autoPrepare, false);
    assert.equal(recent.count, 4);
  } else throw Error('Unknown phase');
} finally { db.close(); }
