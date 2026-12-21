import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { mkdir, writeFile } from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import { createSpacesClient } from '../../src/spaces/client.mjs';

const root = process.argv[2];
const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const saved = JSON.parse(Buffer.concat(chunks));
const current = saved.connections.find(row => row.id === saved.activeId);
const other = saved.connections.find(row => row.id !== saved.activeId);
const { url, spaceId } = current;
assert.equal(new URL(url).hostname, '127.0.0.1');
assert.equal(other.url, url);
const artifact = { version: 1, kind: 'document', title: 'Published artifact', sections: [{ heading: 'First', body: 'Résumé' }] };
const clients = [];
// Opaque, process-local stand-ins for client storage keep fixture credentials off disk.
// The native window supplies its own original DPAPI envelope on stdin.
async function client(folder, initial) {
  const dataDir = path.join(root, folder);
  await mkdir(dataDir);
  const values = new Map();
  function encrypt(text) {
    const key = randomUUID();
    values.set(key, text);
    return Buffer.from(key);
  }
  if (initial) await writeFile(path.join(dataDir, 'connections.bin'), encrypt(JSON.stringify(initial)));
  const result = await createSpacesClient({
    dataDir, encrypt, decrypt: bytes => values.get(bytes.toString()),
    getLocalHub: async () => ({ url }), publishWork: async () => artifact,
  });
  clients.push(result);
  return result;
}
async function run(client, type, fields = {}) {
  const state = await client.dispatch({ type, ...fields });
  assert.equal(state.error, null, type);
  return state;
}
function request(body, token, headers = {}) {
  return new Promise((resolve, reject) => {
    const req = http.request(new URL('/v1', url), {
      method: 'POST', headers: { 'Content-Type': 'application/json', ...(token && { Authorization: 'Bearer ' + token }), ...headers },
    }, res => {
      let data = '';
      res.setEncoding('utf8').on('data', chunk => data += chunk);
      res.on('end', () => resolve({ status: res.statusCode, data: JSON.parse(data) }));
    });
    req.on('error', reject);
    req.end(JSON.stringify(body));
  });
}

try {
  const owner = await client('owner-client', saved);
  const {snapshot} = await run(owner, 'refresh');
  assert.equal(snapshot.self.role, 'owner');
  if (process.argv[3] !== undefined) assert.equal(snapshot.space.description, process.argv[3]);
  const note = (await run(owner, 'savePage', { title: 'Native hub note', body: 'Original draft 🌙' })).page.id;
  await run(owner, 'savePage', { pageId: note, expectedRevision: 1, title: 'Revised', body: 'Later text' });
  const stale = await owner.dispatch({ type: 'savePage', pageId: note, expectedRevision: 1, title: 'Rejected', body: '' });
  assert.equal(stale.conflict, true);
  const restored = await run(owner, 'restorePage', { pageId: note, revision: 1, expectedRevision: 2 });
  assert.equal(restored.page.revision, 3);
  assert.equal(restored.history.length, 3);
  const published = await run(owner, 'publishWork', { workId: randomUUID() });
  assert.deepEqual(published.page.artifact.sections, artifact.sections);
  const invite = (await run(owner, 'invite', { role: 'commenter' })).invitation.text;
  const member = await client('commenter-client');
  const joined = await run(member, 'join', { invitation: invite, displayName: 'Guest' });
  const memberId = joined.snapshot.self.id;
  assert.equal(joined.snapshot.self.role, 'commenter');
  assert.equal(joined.snapshot.invites.length, 0);
  const reuse = await request({ op: 'join', spaceId, secret: new URL(invite).hash.slice(1), displayName: 'Other guest' });
  assert.equal(reuse.data.code, 'INVALID_INVITE');
  const comment = (await run(member, 'comment', { pageId: note, text: 'Reviewed' })).comments[0];
  assert.equal(comment.canResolve, true);
  await run(member, 'resolveComment', { pageId: note, commentId: comment.id, resolved: true });
  const forbidden = await member.dispatch({ type: 'savePage', title: 'No permission', body: '' });
  assert.match(forbidden.error, /role/i);
  assert.equal(forbidden.snapshot, null);
  const canceled = await run(owner, 'invite', { role: 'viewer' });
  const unused = canceled.snapshot.invites.find(v => !v.used && !v.revoked);
  await run(owner, 'revokeInvite', { inviteId: unused.id });
  assert.equal((await request({ op: 'join', spaceId, displayName: 'Guest', secret: new URL(canceled.invitation.text).hash.slice(1) })).data.code, 'INVALID_INVITE');
  await run(owner, 'removeMember', { memberId });
  assert.equal((await member.dispatch({ type: 'refresh' })).snapshot, null);
  assert.equal((await request({ op: 'read', spaceId }, other.token)).status, 401);
  assert.equal((await request({ op: 'read', spaceId }, current.token, { Origin: url })).data.code, 'ORIGIN_FORBIDDEN');
  assert.equal((await request({ op: 'read', spaceId }, current.token, { Host: 'invalid.test' })).data.code, 'HOST_FORBIDDEN');
  assert.equal((await request({ op: 'read', spaceId }, current.token, { 'Content-Encoding': 'gzip' })).status, 415);
  assert.equal((await request({ op: 'createSpace' }, current.token)).status, 401);
  const final = await run(owner, 'openPage', { pageId: note });
  assert.equal(final.comments[0].resolved, true);
  assert.equal(final.page.body, 'Original draft 🌙');
  process.stdout.write(JSON.stringify({ space: spaceId, note, port: Number(new URL(url).port) }));
} finally {
  await Promise.all(clients.map(c => c.close()));
}
