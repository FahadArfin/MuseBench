import assert from 'node:assert/strict';
import { realpath } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createSitesGenerator } from '../../src/sites/generator.mjs';

const [profilePath, siteId, taskId, promptId] = process.argv.slice(2);
assert.equal(process.argv.length, 6);
assert.equal(process.platform, 'win32');
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
for (const id of [siteId, taskId, promptId]) assert.match(id, uuid);

// This fixture is an original-reader interoperability check. Refuse any
// path outside the checkout-bound, uniquely named native test fixture.
const checkout = fileURLToPath(new URL('../../', import.meta.url));
const fixtures = await realpath(path.join(checkout, 'artifacts', 'p3-ordinary-profile-tests'));
const profile = await realpath(profilePath);
assert.match(path.relative(fixtures, profile), /^a2-[0-9a-f]{32}[\\/]sites-generation-original-reader$/i);
const dataDir = path.join(profile, 'source-data', 'sites', 'generation');
const projectsDir = path.join(profile, 'projects', 'sites');

let requests = 0;
let generated = 0;
const runtimeState = {
  status: 'unavailable', reason: null, binary: 'native-fixture',
  sdkVersion: 'fixture', transport: 'exec', liveVerified: false,
  permissionVerified: false, messages: [], runId: null,
  activity: { items: [], truncated: false }, shellResults: [],
};
const forbidden = () => {
  requests++;
  throw new Error('History readback may not submit a provider request.');
};
const runtime = {
  snapshot: () => structuredClone(runtimeState),
  subscribe: () => () => {},
  connect: forbidden,
  send: forbidden,
  decide: forbidden,
  disconnect: async () => {},
};
const generator = await createSitesGenerator({
  dataDir, projectsDir, runtime,
  onGenerated() {
    generated++;
    throw new Error('History readback may not replay a completed result.');
  },
});
try {
  const restored = generator.getState();
  assert.equal(restored.error, null);
  const selected = await generator.select(siteId);
  assert.equal(selected.error, null);
  assert.equal(selected.busy, false);
  assert.equal(selected.task.id, taskId);
  const user = selected.task.messages.find(message => message.id === promptId);
  assert.equal(user?.role, 'user');
  assert.equal(user?.text, 'Make the fixture layout responsive.');
  const answer = selected.task.messages.findLast(message => message.role === 'assistant');
  assert.equal(answer?.text, 'Responsive layout saved locally.');
  const run = selected.task.runs.find(record => record.promptId === promptId);
  assert.equal(run?.status, 'completed');
  assert.equal(run?.prompt, user.text);
  assert.equal(requests, 0);
  assert.equal(generated, 0);
  console.log(JSON.stringify({ taskId, promptId, user: user.text, answer: answer.text, status: run.status }));
} finally {
  await generator.close();
  assert.equal(requests, 0);
  assert.equal(generated, 0);
}
