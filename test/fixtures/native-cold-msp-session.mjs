import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';

const [action, dataDir, projectsDir, taskId] = process.argv.slice(2);
const legacy = {
  commandId: 'legacy-command', sessionId: 'old-parent', itemId: 'legacy-work',
  revision: 2, key: 'legacy-work:old-child', childId: 'old-child', attempt: 1,
  action: 'followupTask', status: 'accepted', body: 'Original retained note',
  at: '2026-11-01T12:00:00.000Z', legacyTag: 'keep',
};
const commandId = /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

function seed(db, task) {
  assert.equal(task.mode, 'muse');
  assert.equal(task.nativeSession ?? null, null);
  task.childControlReceipts = [legacy];
  db.exec('BEGIN IMMEDIATE');
  const json = JSON.stringify(task);
  db.prepare('UPDATE tasks SET json=? WHERE id=?').run(json, taskId);
  db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(json);
  db.exec('COMMIT');
}

function verifyRecords(db, app, task) {
  assert.equal(app.task.id, taskId);
  assert.deepEqual(task.nativeSession, {
    id: 'owned-parent', root: app.activeProject.root, transport: 'msp', seeded: true,
    status: 'ready', fullAccess: true, workspaceTools: false,
  });
  assert.equal(app.tasks.find(row => row.id === taskId).updatedAt, task.updatedAt);
  const analytics = db.prepare('SELECT title FROM analytics_chats WHERE task_id=?').get(taskId);
  assert.equal(analytics.title, task.title);
  const executions = db.prepare('SELECT count(*) n FROM execution_receipts WHERE task_id=?').get(taskId);
  assert.equal(executions.n, 0);
  const receipts = task.childControlReceipts;
  assert.deepEqual(receipts.find(row => row.commandId === legacy.commandId), legacy);
  const stopping = receipts.filter(row => row.action === 'close' && row.itemId==='parent-item');
  for(const [itemId,action] of [['run-item','interrupt'],['start-item','stop'],['second-result','close'],['public-result','readResult']]){
    const observed=receipts.filter(row=>row.itemId===itemId&&row.action===action);assert.equal(observed.length,1);
    assert.equal(observed[0].status,'accepted');assert.equal(observed[0].revision,7);assert.match(observed[0].commandId,commandId);
  }
  assert.equal(stopping.length, 1);
  assert.equal(stopping[0].status, 'accepted');
  assert.equal(stopping[0].key, 'parent-item:');
  assert.equal(stopping[0].revision, 7);
  const children = receipts.filter(row => row.action === 'readResult' && row.itemId==='parent-item');
  assert.deepEqual(children.map(row => row.status), ['accepted', 'unknown']);
  for (const row of children) {
    assert.equal(row.itemId, 'parent-item');
    assert.equal(row.revision, 7);
    assert.match(row.commandId, commandId);
  }
  assert.notEqual(children[0].commandId, children[1].commandId);
}

async function verifyOriginalReconnect(app, task) {
  let request;
  const offline = { status: 'unavailable', cleanup: 'confirmed', pending: null, permissionVerified: false, messages: [] };
  let state = offline;
  const runtime = {
    snapshot: () => structuredClone(state),
    subscribe: () => () => {},
    async disconnect() { state = offline; },
    async connect(options) {
      request = options;
      state = {
        status: 'ready', transport: 'msp', nativeSessionId: 'owned-parent',
        permissionVerified: true, sessionSeeded: true,
        restoration: { status: 'restored', activeTurnId: null },
        cleanup: 'confirmed', pending: null, messages: [],
      };
    },
    async send() { throw Error('No turns are permitted in this fixture'); },
  };
  const controller = await createController({
    dataDir, projectsDir, newProjectsDir: projectsDir, schedulePollMs: 0, runtime,
  });
  try {
    assert.deepEqual(controller.getState().task.nativeSession, task.nativeSession);
    const connected = await controller.dispatch({
      type: 'connectMuse', transport: 'msp', fullAccess: true, workspaceTools: false,
    });
    assert.equal(connected.error, null);
    assert.equal(request.sessionId, 'owned-parent');
    assert.equal(request.workspaceRoot, app.activeProject.root);
    assert.equal(request.fullAccess, true);
    assert.equal(request.workspaceTools, false);
    assert.deepEqual(connected.task.nativeSession, task.nativeSession);
    assert.deepEqual(connected.task.childControlReceipts, task.childControlReceipts);
    const closed = await controller.dispatch({ type: 'disconnectMuse' });
    assert.equal(closed.error, null);
  } finally {
    await controller.close();
  }
}

const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'));
let app, task;
try {
  app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  task = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.deepEqual(app.task, task);
  if (action === 'seed') seed(db, task);
  else if (action === 'verify') verifyRecords(db, app, task);
  else if (action === 'snapshot-retained') {
    const {nativeSession,updatedAt,...retained}=task;
    const rows=(sql, ...args)=>db.prepare(sql).all(...args);
    process.stdout.write(JSON.stringify([retained,rows('SELECT * FROM chat_history WHERE task_id=? ORDER BY message_id',taskId),
      rows('SELECT * FROM code_drafts ORDER BY draft_key'),rows('SELECT * FROM execution_receipts WHERE task_id=? ORDER BY id',taskId)]));
  } else if (action === 'verify-fresh') {
    assert.equal(task.nativeSession,null);
    assert.deepEqual(task.childControlReceipts.find(r=>r.commandId===legacy.commandId),legacy);
  }
  else throw Error('Unknown session fixture action.');
} finally {
  db.close();
}
if (action === 'verify') await verifyOriginalReconnect(app, task);

if(action==='verify-fresh'){
  const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0});
  try{assert.equal(controller.getState().task.id,taskId);assert.equal(controller.getState().task.nativeSession,null);}
  finally{await controller.close();}
}
