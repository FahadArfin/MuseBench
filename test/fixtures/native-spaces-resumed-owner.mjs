import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { createSpacesClient } from '../../src/spaces/client.mjs';

// Its saved grant came from the original-format protected membership store
// of the second disposable native profile. Keep the decoded grant off disk.
const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const saved = Buffer.concat(chunks).toString('utf8');
const membership = JSON.parse(saved);
assert.equal(membership.connections.length, 1);
const grant = membership.connections[0];
assert.equal(grant.local, false);
assert.equal(grant.id, membership.activeId);
const url = new URL(grant.url);
assert.equal(url.hostname, '127.0.0.1');
assert.equal(url.protocol, 'http:');
assert.ok(url.port);
const dataDir = path.resolve(process.argv[2], 'reopened-original-guest');
await mkdir(dataDir);
const protectedValues = new Map();
function encrypt(plain) {
  const opaque = randomUUID();
  protectedValues.set(opaque, plain);
  return Buffer.from(opaque);
}
await writeFile(path.join(dataDir, 'connections.bin'), encrypt(saved), { flag:'wx' });
const guest = await createSpacesClient({
  dataDir, encrypt, decrypt: bytes => protectedValues.get(bytes.toString()),
  fetcher: (address, options) => {
    assert.equal(address, url.origin + '/v1');
    assert.equal(options.redirect, 'error');
    return fetch(address, options);
  },
});
try {
  const before = await guest.dispatch({ type: 'refresh' });
  assert.equal(before.error, null);
  assert.equal(before.snapshot.self.role, 'editor');
  assert.equal(before.snapshot.space.id, grant.spaceId);
  const result = await guest.dispatch({ type:'savePage', title:'Guest returned', body:'Written after the owner restarted.' });
  assert.equal(result.error, null);
  assert.equal(result.page.revision, 1);
  process.stdout.write(JSON.stringify({ page:result.page.id, space:result.snapshot.space.id, member:result.snapshot.self.id }));
} finally {
  await guest.close();
}
