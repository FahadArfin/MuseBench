import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';

const [action, dataDir, projectsDir, ...chats] = process.argv.slice(2);
const options = { dataDir, projectsDir, newProjectsDir: projectsDir, executionPolicy: 'ordinary-code-only-v1', schedulePollMs: 0 };
if (action === 'seed') {
  const controller = await createController(options);
  const rows = [];
  for (let i = 0; i < 5; i++) {
    const dir = join(projectsDir, `Separate project ${i}`);
    await mkdir(dir);
    await writeFile(join(dir, 'readme.md'), `Project ${i}\n`);
    const opened = await controller.dispatch({ type: 'openProject', path: dir });
    assert.equal(opened.error, null);
    const state = await controller.dispatch({ type: 'newTask', request: `Manual source ${i}`, mode: 'manual' });
    assert.equal(state.error, null);
    rows.push([state.activeProject.id, state.task.id]);
  }
  await controller.close();
  console.log(JSON.stringify(rows));
} else if (action === 'verify') {
  assert.equal(chats.length, 5);
  const db = new DatabaseSync(join(dataDir, 'musebench.sqlite'), { readOnly: true });
  const app = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  assert.equal(app.task.id, chats[4]);
  for (const [i, id] of chats.entries()) {
    const row = JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
    assert.equal(row.request, `Native owner ${i}`);
    assert.equal(app.tasks.find(t => t.id === id).updatedAt, row.updatedAt);
    assert.deepEqual(row.messages.map(m=>m.role), ['system','system']);
    assert.equal(row.nativeSession?.id ?? null, i < 4 ? 'owned-parent' : null);
    assert.equal(row.nativeSession?.root ?? null, i < 4 ? app.projects.find(p=>p.id===row.projectId).root : null);
    const receipts=row.childControlReceipts ?? [];
    assert.equal(receipts.length, i === 0 ? 1 : 0);
    if (i === 0) {
      assert.equal(receipts[0].status, 'accepted');
      assert.equal(receipts[0].itemId, 'parent-item');
      assert.equal(receipts[0].action, 'readResult');
    }
    if (i===4) assert.deepEqual(app.task, row);
  }
  db.close();
  const original=await createController(options);
  assert.equal(original.getState().task.id,chats[4]);
  assert.equal(original.getState().error,null);
  await original.close();
} else throw new Error('Unrecognized fixture operation');
