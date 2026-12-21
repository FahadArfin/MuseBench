import assert from 'node:assert/strict';
import {mkdir} from 'node:fs/promises';
import path from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {openNativeCodeSource} from '../../src/compat/native-code-host.mjs';
import {DEFAULT_WORKFLOWS} from '../../src/shared/workflows.mjs';

const [nativeData, projectRoot, fixture] = process.argv.slice(2);
const originalData = path.join(fixture, 'original-controller');
const profile = path.join(fixture, 'test-home');
await mkdir(profile);

function readClosed(dir) {
  const db = new DatabaseSync(path.join(dir, 'musebench.sqlite'), {readOnly:true});
  try {
    return {
      app: JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json),
      schema: db.prepare('SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY type,name').all(),
      journal: db.prepare('PRAGMA journal_mode').get().journal_mode,
    };
  } finally { db.close(); }
}

async function openOriginal(dataDir) {
  const admission = {};
  const unavailable = () => { throw new Error('This empty profile has no selected executable or project'); };
  const source = await openNativeCodeSource({admission}, {
    verifyAdmission(token) {
      assert.equal(token, admission);
      return {
        scope:'ordinary-code-v1', generation:'new-profile-comparison', dataDir,
        projectsDir:projectRoot, newProjectsDir:projectRoot, helperPath:path.join(fixture,'unused.exe'), profile,
        environment:{PATH:'', USERPROFILE:profile, HOME:profile, TEMP:fixture, TMP:fixture},
        assertCurrent() {},
        authorizeProject(root) { assert.equal(root, projectRoot); return projectRoot; },
        resolveBinary:unavailable,
      };
    },
    loadRuntime:unavailable,
  });
  try {
    assert.deepEqual(source.controller.getState().projects, []);
    assert.equal(source.controller.getState().activeProject, null);
  } finally { await source.closeSource(); }
}

const native = readClosed(nativeData);
await openOriginal(originalData);
const original = readClosed(originalData);
assert.equal(original.journal, 'wal');
assert.deepEqual(native, original);
assert.deepEqual(native.app.workflows, DEFAULT_WORKFLOWS);
await openOriginal(nativeData);
assert.deepEqual(readClosed(nativeData), original);
console.log('Native new workspace matched original app fields, SQLite schema, WAL mode, workflows and original cold reopen.');
