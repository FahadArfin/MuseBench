import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';
import { prepareNativeSession, settleNativeSession } from '../../src/shared/native-session.mjs';

const [action, dataDir, projectsDir, id] = process.argv.slice(2);
const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'));
const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
const task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
assert.deepEqual(app.task, task);

if (action.startsWith('seed-')) {
  const variant = action.slice(5);
  const entered = prepareNativeSession(null, app.activeProject.root, variant === 'legacy' ? {} : {
    transport: 'exec', fullAccess: variant === 'full', workspaceTools: false,
  }).session;
  task.nativeSession = settleNativeSession(entered, { nativeSessionId: entered.id, status: 'failed', cleanup: 'confirmed' }, variant !== 'unseeded');
  assert.equal(task.nativeSession.status, 'needs-recovery');
  const raw = JSON.stringify(task);
  db.exec('BEGIN IMMEDIATE');
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(raw, id);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(raw);
  db.exec('COMMIT');
} else if (action === 'snapshot') {
  // The updated timestamp and link are the only original chat fields recovery owns.
  delete task.updatedAt;
  delete task.nativeSession;
  const history = db.prepare('SELECT * FROM chat_history WHERE task_id=? ORDER BY rowid').all(id);
  const receipts = db.prepare('SELECT * FROM execution_receipts WHERE task_id=? ORDER BY rowid').all(id);
  console.log(JSON.stringify({ task, drafts: app.drafts, history, receipts }));
} else {
  assert.ok(['verify-ready','verify-fresh'].includes(action));
  const expected = action === 'verify-ready' ? task.nativeSession : null;
  if (expected) { assert.equal(expected.status, 'ready'); assert.equal(expected.seeded, true); }
  else { assert.equal(task.nativeSession, null); }
  assert.equal(app.tasks.find(row => row.id === id).updatedAt, task.updatedAt);
  const controller = await createController({ dataDir, projectsDir, newProjectsDir: projectsDir, schedulePollMs: 0 });
  try {
    assert.equal(controller.getState().task.id, id);
    assert.deepEqual(controller.getState().task.nativeSession, expected);
    assert.equal(controller.getState().runtime.permissionVerified === true, false);
  } finally { await controller.close(); }
}
db.close();
