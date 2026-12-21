import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, unlink, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { createController } from '../../src/controller/index.mjs';
import { createOrdinaryBoundCodeOperation } from '../../src/controller/native-code-boundary.mjs';

const [mode, dataDir, projectsDir] = process.argv.slice(2);
const root = path.join(projectsDir, 'Refresh folder');
const database = path.join(dataDir, 'musebench.sqlite');
const write = (name, body) => writeFile(path.join(root, name), body);
const manifest = (scripts, description = '') => JSON.stringify({ name: 'refresh', scripts, description });
const largeText = marker => 'line 🧭 '.repeat(22000) + marker + '\n';
const hash = text => createHash('sha256').update(text).digest('hex');
const pageProof = text => {
  const chars = Array.from(text);
  const pages = Math.max(1, Math.ceil(chars.length / 3600));
  return { pages, first: hash(chars.slice(0, 3600).join('')), last: hash(chars.slice((pages - 1) * 3600).join('')) };
};

if (mode === 'stage') {
  const db = new DatabaseSync(database);
  try {
    const { json } = db.prepare('SELECT json FROM app WHERE id=1').get();
    const state = JSON.parse(json);
    const task = state.task;
    assert.equal(task.check.status, 'passed');
    // Restore historical acceptance and inspection pointers to both original task copies.
    task.acceptedRevision = task.previewRevision = task.revision;
    state.tasks.find(row => row.id === task.id).acceptedRevision = task.revision;
    db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task), task.id);
    db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(state));
  } finally {
    db.close();
  }
  await write('guide.txt', 'a\nchanged\n');
  await write('large.txt', largeText('reviewed after'));
  await unlink(path.join(root, 'unused.txt'));
  await write('Ω.bin', Buffer.from([0x48, 0x00, 0xff, 0x00]));
  await write('package.json', manifest({ verify: 'node proof.cjs', again: 'node proof.cjs' }, 'w'.repeat(140000)));
  console.log(JSON.stringify({ root }));
} else {
  const owner = Object.freeze({});
  const app = await createController({
    dataDir, projectsDir, newProjectsDir: projectsDir,
    executionPolicy: 'ordinary-code-only-v1', ordinaryOwner: owner, schedulePollMs: 0,
  });
  const dispatch = async action => {
    const state = await app.dispatch(action);
    assert.equal(state.error, null);
    return state;
  };
  try {
    if (mode === 'seed') {
      await mkdir(root);
      await write('guide.txt', 'a\nbefore\n');
      await write('unused.txt', 'removed\n');
      await write('large.txt', largeText('reviewed before'));
      await write('package.json', manifest({ verify: 'node proof.cjs' }));
      await write('proof.cjs', "console.log('verified original files');\n");
      await dispatch({ type: 'openProject', path: root });
      const state = await dispatch({ type: 'newTask', request: 'Refresh project source', mode: 'manual' });
      const project = state.activeProject.id;
      const task = state.task.id;
      await app.saveCodeDraft({
        projectId: project, taskId: task, text: 'keep this draft', mode: 'chat',
        files: [], images: [], annotations: [],
      });
      console.log(JSON.stringify({ project, task, root }));
    } else {
      assert.ok(mode === 'original' || mode === 'read');
      if (mode === 'original') {
        const selection = app.readCodeSelection();
        const operation = createOrdinaryBoundCodeOperation({
          operationId: 'refresh-assigned', method: 'code.refresh',
          params: { target: selection.target, expected: { selection: selection.selection } },
        }, { owner, authorize: async () => {}, assertLease: () => true });
        const reply = await app.dispatchBoundCode(operation);
        assert.equal(reply.outcome, 'applied', JSON.stringify(reply));
      }
      const { task, activeProject, projects } = app.getState();
      const diff = {};
      for (const change of task.changes) {
        const request = {
          taskId: task.id, path: change.path, revision: task.revision,
          beforeHash: change.beforeHash, afterHash: change.afterHash,
        };
        if (change.binary) {
          await assert.rejects(app.inspectSourceDiff(request), /binary/i);
          continue;
        }
        const { before, after } = await app.inspectSourceDiff(request);
        diff[change.path] = {
          before: pageProof(before), after: pageProof(after),
          ...(change.path === 'guide.txt' ? { beforeText: before, afterText: after } : {}),
        };
      }
      const db = new DatabaseSync(database, { readOnly: true });
      try {
        const stored = JSON.parse(db.prepare('SELECT json FROM projects WHERE id=?').get(activeProject.id).json);
        const listed = projects.find(row => row.id === activeProject.id);
        const key = activeProject.id + ':' + task.id;
        const draft = JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key).json);
        console.log(JSON.stringify({
          revision: task.revision, changes: task.changes, accepted: task.acceptedRevision,
          preview: task.previewRevision, check: task.check.status,
          receipts: task.checkReceipts.map(({ status, revision, script, log }) => ({ status, revision, script, log })),
          scripts: activeProject.scripts, catalogScripts: listed.scripts, storedScripts: stored.scripts,
          draft: draft.text, baseline: task.baselineRevision, diff,
        }));
      } finally {
        db.close();
      }
    }
  } finally {
    await app.close();
  }
}
