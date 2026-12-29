// Fixed inherited-channel entry. No source path, renderer method or command is admitted.
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { createHash } from 'node:crypto';
import { lstat, realpath, readdir, open } from 'node:fs/promises';
import { createWorkService } from '../work/index.mjs';
import { createWorkAssetStore } from '../work/assets.mjs';
import { validateArtifact } from '../shared/work-artifacts.mjs';
import { validateWorkDocument } from '../shared/work-documents.mjs';
import { decodeNativeWorkRaster } from './native-work-raster.mjs';
import { openOrdinaryWorkReader } from './ordinary-work-reader.mjs';
import { importDetachedWorkBatch } from '../migration/detached-work-batch.mjs';

const MAX_FRAME = 1024 * 1024,
  MAX_TOTAL = 8 * 1024 * 1024,
  MAX_PART = 512 * 1024;
const SHA = /^[a-f0-9]{64}$/,
  UUID = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i;
const must = (v) => {
  if (!v) throw Error('Private Work import rejected.');
};
const sha = (v) => createHash('sha256').update(v).digest('hex');
const keys = (v, n) =>
  must(
    v &&
      typeof v === 'object' &&
      !Array.isArray(v) &&
      Object.keys(v).sort().join(',') === n.split(',').sort().join(',')
  );
const same = (a, b) =>
  path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
const inside = (root, file) => {
  const r = path.relative(root, file);
  return (
    r && !path.isAbsolute(r) && r !== '..' && !r.startsWith('..' + path.sep)
  );
};
const runtime = Object.freeze({
  snapshot: () => ({
    status: 'unavailable',
    permissionVerified: false,
    cleanup: 'confirmed',
    messages: [],
  }),
  subscribe: () => () => {},
  disconnect: async () => {},
  connect: async () => {
    throw Error('Runtime unavailable.');
  },
  send: async () => {
    throw Error('Runtime unavailable.');
  },
});

async function directory(file) {
  must(typeof file === 'string' && path.isAbsolute(file));
  let current = path.parse(file).root;
  for (const part of path
    .relative(current, file)
    .split(path.sep)
    .filter(Boolean)) {
    current = path.join(current, part);
    const s = await lstat(current);
    must(s.isDirectory() && !s.isSymbolicLink());
  }
  const s = await lstat(file, { bigint: true });
  must(same(await realpath(file), file));
  return { file, dev: s.dev, ino: s.ino };
}
async function current(saved) {
  const s = await directory(saved.file);
  must(s.dev === saved.dev && s.ino === saved.ino);
}
async function absent(file) {
  try {
    await lstat(file);
    throw Error('Private Work destination is not empty.');
  } catch (e) {
    if (e.code !== 'ENOENT') throw e;
  }
}

// Strict finite transfer parser. Raw-byte hashes are retained separately from
// canonical original validator hashes, which may normalize stored JSON.
export function admitWorkRehomeBootstrap(value) {
  keys(
    value,
    'kind,version,nonce,generation,dataDir,newProjectsDir,sourceManifestSha256,items'
  );
  must(
    value.kind === 'work-rehome.bootstrap' &&
      value.version === 1 &&
      SHA.test(value.nonce) &&
      SHA.test(value.sourceManifestSha256) &&
      typeof value.generation === 'string' &&
      /^[a-f0-9]{32}$/.test(value.generation)
  );
  must(
    Array.isArray(value.items) &&
      value.items.length > 0 &&
      value.items.length <= 100
  );
  const parts = new Map(),
    ids = new Set();
  let total = 0;
  function part(id, bytes, hash) {
    must(
      Number.isSafeInteger(bytes) &&
        bytes > 0 &&
        bytes <= MAX_PART &&
        SHA.test(hash) &&
        !parts.has(id)
    );
    total += bytes;
    must(total <= MAX_TOTAL);
    parts.set(id, { bytes, hash, received: 0, chunks: [] });
  }
  for (const [i, row] of value.items.entries()) {
    keys(row, 'sourceItemId,mode,kind,team,revision,sourceSha256,bytes,assets');
    must(UUID.test(row.sourceItemId) && !ids.has(row.sourceItemId));
    ids.add(row.sourceItemId);
    must(
      ['legacy', 'creative'].includes(row.mode) &&
        [
          'finance',
          'operations',
          'marketing',
          'sales',
          'analytics',
          'engineering',
        ].includes(row.team)
    );
    must(
      row.mode === 'legacy'
        ? ['dashboard', 'document', 'slides', 'motion'].includes(row.kind) &&
            row.revision === null
        : ['document', 'design'].includes(row.kind) &&
            Number.isSafeInteger(row.revision) &&
            row.revision >= 0
    );
    part(`${i}:head`, row.bytes, row.sourceSha256);
    must(
      Array.isArray(row.assets) &&
        row.assets.length <= 8 &&
        (row.mode === 'creative' || row.assets.length === 0)
    );
    const assets = new Set();
    let assetBytes = 0;
    for (const [j, a] of row.assets.entries()) {
      keys(a, 'sourceAssetId,sha256,bytes');
      must(
        typeof a.sourceAssetId === 'string' &&
          a.sourceAssetId.length > 0 &&
          a.sourceAssetId.length <= 128 &&
          !assets.has(a.sourceAssetId)
      );
      assets.add(a.sourceAssetId);
      part(`${i}:${j}`, a.bytes, a.sha256);
      assetBytes += a.bytes;
    }
    must(assetBytes <= 2 * 1024 * 1024);
  }
  return { bootstrap: structuredClone(value), parts };
}
export function acceptWorkRehomeChunk(state, value) {
  keys(value, 'kind,part,offset,data');
  must(
    value.kind === 'work-rehome.chunk' &&
      typeof value.part === 'string' &&
      typeof value.data === 'string' &&
      value.data.length <= 256 * 1024
  );
  const p = state.parts.get(value.part);
  must(p && value.offset === p.received);
  const bytes = Buffer.from(value.data, 'base64');
  must(
    bytes.length > 0 &&
      bytes.length <= 192 * 1024 &&
      bytes.toString('base64') === value.data &&
      p.received + bytes.length <= p.bytes
  );
  p.chunks.push(bytes);
  p.received += bytes.length;
}
function materialize(state) {
  const parts = new Map();
  for (const [id, p] of state.parts) {
    must(p.received === p.bytes);
    const bytes = Buffer.concat(p.chunks);
    must(sha(bytes) === p.hash);
    parts.set(id, bytes);
  }
  return parts;
}
async function inventory(roots) {
  const outputs = [],
    directories = [];
  let total = 0;
  async function walk(root, base, relative) {
    const file = path.join(base, ...relative.split('/')),
      s = await lstat(file, { bigint: true });
    must(!s.isSymbolicLink() && same(await realpath(file), file));
    if (s.isDirectory()) {
      directories.push({ root, relative });
      must(directories.length <= 2048);
      for (const name of (await readdir(file)).sort()) {
        must(
          name && name !== '.' && name !== '..' && !/[\\/:\x00-\x1f]/.test(name)
        );
        await walk(root, base, `${relative}/${name}`);
      }
      return;
    }
    must(s.isFile() && s.nlink === 1n && s.size <= 16n * 1024n * 1024n);
    total += Number(s.size);
    must(total <= 64 * 1024 * 1024 && outputs.length < 2048);
    const h = await open(file, 'r');
    try {
      const held = await h.stat({ bigint: true });
      must(held.ino === s.ino && (s.dev === 0n || held.dev === s.dev));
      const hash = createHash('sha256'),
        buffer = Buffer.alloc(65536);
      let offset = 0;
      while (offset < Number(s.size)) {
        const { bytesRead } = await h.read(
          buffer,
          0,
          Math.min(buffer.length, Number(s.size) - offset),
          offset
        );
        must(bytesRead > 0);
        hash.update(buffer.subarray(0, bytesRead));
        offset += bytesRead;
      }
      const after = await h.stat({ bigint: true }),
        named = await lstat(file, { bigint: true });
      must(
        after.size === held.size &&
          after.mtimeNs === held.mtimeNs &&
          after.ctimeNs === held.ctimeNs &&
          after.ino === held.ino &&
          after.dev === held.dev &&
          named.ino === s.ino &&
          named.dev === s.dev &&
          !named.isSymbolicLink()
      );
      outputs.push({
        root,
        relative,
        sha256: hash.digest('hex'),
        bytes: offset,
      });
    } finally {
      await h.close();
    }
  }
  await walk('data', roots.dataDir, 'work');
  await walk(
    'new-projects',
    roots.newProjectsDir,
    'musebench-native-workspaces'
  );
  return { outputs, directories };
}
export async function executeWorkRehome(state) {
  const b = state.bootstrap,
    parts = materialize(state),
    data = await directory(b.dataDir),
    projects = await directory(b.newProjectsDir);
  must(
    !same(data.file, projects.file) &&
      !inside(data.file, projects.file) &&
      !inside(projects.file, data.file)
  );
  await absent(path.join(data.file, 'work'));
  await absent(path.join(projects.file, 'musebench-native-workspaces'));
  const assertCurrent = async () => {
    await current(data);
    await current(projects);
  };
  const values = new Map(),
    reviewed = [];
  for (const [i, row] of b.items.entries()) {
    const raw = JSON.parse(
      new TextDecoder('utf-8', { fatal: true }).decode(parts.get(`${i}:head`))
    );
    const value =
      row.mode === 'legacy' ? validateArtifact(raw) : validateWorkDocument(raw);
    must(value.kind === row.kind);
    if (row.mode === 'creative') {
      must(
        value.id === row.sourceItemId &&
          value.revision === row.revision &&
          value.assets.length === row.assets.length
      );
      for (const a of value.assets) {
        const receipt = row.assets.find((v) => v.sourceAssetId === a.id);
        must(receipt && receipt.sha256 === a.hash && receipt.bytes === a.bytes);
      }
    }
    const base = {
      type: row.mode,
      itemId: row.sourceItemId,
      kind: row.kind,
      team: row.team,
    };
    reviewed.push(
      row.mode === 'legacy'
        ? { ...base, artifactSha256: sha(JSON.stringify(value)) }
        : {
            ...base,
            revision: row.revision,
            documentSha256: sha(JSON.stringify(value)),
          }
    );
    values.set(row.sourceItemId, { value, index: i, row });
  }
  let work, assets, result;
  try {
    await assertCurrent();
    work = await createWorkService({
      dataDir: path.join(data.file, 'work'),
      projectsDir: path.join(projects.file, 'musebench-native-workspaces'),
      runtime,
    });
    assets = createWorkAssetStore({
      rootDir: path.join(data.file, 'work/studio/assets'),
      decodeImage: decodeNativeWorkRaster,
    });
    await assets.initialize();
    const read = async (id) => {
      const row = values.get(id);
      must(row);
      return structuredClone(row.value);
    };
    result = await importDetachedWorkBatch({
      work,
      assets,
      reviewed,
      readReviewedArtifact: read,
      readReviewedDocument: read,
      readReviewedAsset: async (id, asset) => {
        const row = values.get(id);
        must(row);
        const j = row.row.assets.findIndex((a) => a.sourceAssetId === asset);
        must(j >= 0);
        return Buffer.from(parts.get(`${row.index}:${j}`));
      },
      assertCurrent,
    });
  } finally {
    try {
      if (work) await work.close();
    } finally {
      if (assets) await assets.close();
    }
  }
  const workspace = path.join(projects.file, 'musebench-native-workspaces');
  const reader = await openOrdinaryWorkReader({
    generation: b.generation,
    dataDir: data.file,
    newProjectsDir: projects.file,
    assertCurrent,
    authorizeProject: async (file) => {
      must(inside(workspace, file));
      await directory(file);
      await assertCurrent();
      return file;
    },
  });
  try {
    const page = await reader.read('work.library.read', { pageSize: 100 });
    must(!page.nextCursor && page.items.length === result.length);
    for (const record of result) {
      const row = page.items.find((v) => v.id === record.output.itemId);
      must(row && row.kind === record.source.kind);
      if (record.source.type === 'creative') {
        const saved = await reader.read('work.document.read', {
          itemId: row.id,
          revision: row.documentRevision,
        });
        let doc = saved.document;
        if (!doc && saved.handle) {
          let text = '',
            cursor = 0;
          do {
            const chunk = await reader.read('work.document.readChunk', {
              handle: saved.handle,
              cursor,
            });
            text += chunk.text;
            must(Buffer.byteLength(text) <= MAX_PART);
            cursor = chunk.nextCursor;
          } while (cursor !== null);
          doc = JSON.parse(text);
        }
        must(
          sha(JSON.stringify(validateWorkDocument(doc))) ===
            record.output.documentSha256
        );
      }
      await reader.open(row.id, page.revision, row.documentRevision ?? null);
    }
  } finally {
    await reader.close();
  }
  await assertCurrent();
  const files = await inventory(b);
  await assertCurrent();
  return {
    kind: 'work-rehome.result',
    version: 1,
    nonce: b.nonce,
    generation: b.generation,
    sourceManifestSha256: b.sourceManifestSha256,
    status: 'complete',
    ordinaryReopenConfirmed: true,
    items: result.map((v, i) => ({
      ...v,
      sourceSha256: b.items[i].sourceSha256,
    })),
    ...files,
  };
}
async function* frames(input) {
  let pending = Buffer.alloc(0);
  for await (const chunk of input) {
    pending = Buffer.concat([pending, chunk]);
    must(pending.length <= MAX_FRAME + 65540);
    while (pending.length >= 4) {
      const size = pending.readUInt32LE();
      must(size > 0 && size <= MAX_FRAME);
      if (pending.length < size + 4) break;
      const value = JSON.parse(
        new TextDecoder('utf-8', { fatal: true }).decode(
          pending.subarray(4, size + 4)
        )
      );
      pending = pending.subarray(size + 4);
      yield value;
    }
  }
  must(pending.length === 0);
}
export async function serveWorkRehome(input, output) {
  const iterator = frames(input)[Symbol.asyncIterator](),
    first = await iterator.next();
  must(!first.done);
  const state = admitWorkRehomeBootstrap(first.value);
  for (;;) {
    const next = await iterator.next();
    must(!next.done);
    if (next.value?.kind === 'work-rehome.execute') {
      keys(next.value, 'kind,nonce');
      must(next.value.nonce === state.bootstrap.nonce);
      break;
    }
    acceptWorkRehomeChunk(state, next.value);
  }
  const result = await executeWorkRehome(state),
    bytes = Buffer.from(JSON.stringify(result));
  must(bytes.length <= MAX_FRAME);
  const frame = Buffer.alloc(bytes.length + 4);
  frame.writeUInt32LE(bytes.length);
  bytes.copy(frame, 4);
  await new Promise((resolve, reject) =>
    output.write(frame, (e) => (e ? reject(e) : resolve()))
  );
  input.destroy();
}
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href
) {
  const timer = setTimeout(() => process.exit(124), 120000);
  try {
    must(process.argv.length === 2);
    await serveWorkRehome(process.stdin, process.stdout);
  } catch {
    process.exitCode = 1;
    process.stdin.destroy();
  } finally {
    clearTimeout(timer);
  }
}
