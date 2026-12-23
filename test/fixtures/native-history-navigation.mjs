// Seed only the new, empty native workspace created by the navigation test.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const [data, projects] = process.argv.slice(2).map(p => resolve(p));
assert.match(basename(dirname(data)), /^saved-history-navigation-\d+-\d+$/);
assert.equal(data, join(dirname(projects), 'source-data'));
assert.equal(basename(projects), 'new-projects');
const db = new DatabaseSync(join(data, 'musebench.sqlite'));
try {
  db.exec('BEGIN IMMEDIATE');
  const state = JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  assert.deepEqual(state.projects, []);
  assert.equal(state.task, null);
  for (const table of ['projects', 'tasks', 'chat_history']) {
    assert.equal(db.prepare(`SELECT count(*) AS n FROM ${table}`).get().n, 0);
  }
  const at = '2026-11-05T15:00:00.000Z';
  const project = { id: 'navigation-project', name: 'History', root: join(projects, 'History') };
  await mkdir(project.root);
  const task = { id: 'navigation-chat', projectId: project.id, title: 'History navigation',
    mode: 'muse', request: 'Review saved messages', createdAt: at, updatedAt: at, messages: [] };
  db.prepare('INSERT INTO projects VALUES(?,?)').run(project.id, JSON.stringify(project));
  db.prepare('INSERT INTO tasks VALUES(?,?)').run(task.id, JSON.stringify(task));
  Object.assign(state, { projects: [project], activeProject: project, tasks: [task], task });
  db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(state));
  const insert = db.prepare('INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,?,?,?)');
  function add(id, body) {
    insert.run(task.id, id, 'assistant', body, JSON.stringify({ id, role: 'assistant', at, captureTruncated: false }));
  }
  for (let i = 0; i < 531; i++) add('earlier-' + i, 'Saved row ' + i);
  // Split the surrogate pair at the exact 12,000 UTF-16 unit page boundary.
  add('long-text', 'A'.repeat(11999) + '🌙after before' + '深'.repeat(140000));
  for (let i = 0; i < 3; i++) add('later-' + i, 'Later row ' + i);
  db.exec('COMMIT');
  console.log(JSON.stringify({ taskId: task.id, projectId: project.id, latest: ['later-0', 'later-1', 'later-2'] }));
} finally {
  db.close();
}
