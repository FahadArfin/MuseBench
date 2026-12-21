import assert from 'node:assert/strict';
import path from 'node:path';
import { mkdir, readFile } from 'node:fs/promises';
import { inspectProjectActions, saveProjectAction } from '../../src/controller/project-actions.mjs';

const [stage, root, revision] = process.argv.slice(2);
assert.ok(path.isAbsolute(root));
const before = await inspectProjectActions(root);
if (stage === 'seed') {
  await mkdir(path.join(root, 'nested'));
  const saved = await saveProjectAction(root, { revision: before.revision, definition: {
    id: 'format', name: ' Format Ω ', cwd: 'nested', commands: { linux: 'printf linux', win32: 'node format.cjs', darwin: 'printf mac' }, timeoutSeconds: 31,
  } });
  process.stdout.write(JSON.stringify(saved));
} else if (stage === 'check') {
  assert.equal(before.revision, revision);
  assert.deepEqual(before.actions.map(v => v.id), ['format','docs']);
  assert.deepEqual(before.actions[0].commands,{linux:'printf linux',win32:'node updated.cjs',darwin:'printf mac'});
  assert.equal(before.actions[1].command,null);
  assert.equal(before.actions[1].shell,'Windows PowerShell');
  const raw = await readFile(path.join(root,'.musebench/actions.json'),'utf8');
  assert.equal(raw, JSON.stringify({version:1,actions:before.actions.map(({id,name,cwd,commands,timeoutSeconds})=>({id,name,cwd,commands,timeoutSeconds}))},null,2)+'\n');
  process.stdout.write(JSON.stringify(before));
} else throw Error('Unknown stage');
