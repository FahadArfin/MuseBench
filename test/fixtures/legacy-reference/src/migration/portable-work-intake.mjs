import path from 'node:path';
import { constants } from 'node:fs';
import { open, lstat, realpath, readdir } from 'node:fs/promises';
import { createHash, randomUUID } from 'node:crypto';
import {
  checkedFixturePath,
  inspectFixtureCapability,
  StorageError,
} from './contracts.mjs';
import { createSnapshotAdmission } from './quiescence.mjs';
import {
  validateWorkProjectPackage,
  importWorkProjectPackage,
} from '../work/project-packages.mjs';
import { createWorkService } from '../work/index.mjs';
import { validateArtifact } from '../shared/work-artifacts.mjs';
import { createWorkAssetStore } from '../work/assets.mjs';
import { decodeNativeWorkRaster } from '../compat/native-work-raster.mjs';

const LIMIT = 8 * 1024 * 1024;
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex');
const same = (a, b) =>
  path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
const sameId = (a, b) =>
  a.ino === b.ino && (a.dev === 0n || b.dev === 0n || a.dev === b.dev);
const plainAsset = (asset) =>
  Object.fromEntries(
    [
      'id',
      'hash',
      'name',
      'mediaType',
      'bytes',
      'storageRef',
      'width',
      'height',
      'duration',
      'origin',
    ]
      .filter((k) => asset[k] !== undefined)
      .map((k) => [k, asset[k]])
  );
const fail = (code) => {
  throw new StorageError(code);
};

// This helper alone owns the asset store. Its actual guarded methods and gate
// remain private; only the gate is returned, so callers cannot bypass admission.
export async function openPortableWorkIntake({
  sourceFile,
  legacyArtifact = false,
  fixtureCapability,
  projectsDir,
} = {}) {
  const { root } = inspectFixtureCapability(fixtureCapability);
  if (
    typeof sourceFile !== 'string' ||
    !path.isAbsolute(sourceFile) ||
    typeof legacyArtifact !== 'boolean' ||
    path.extname(sourceFile).toLowerCase() !== (legacyArtifact ? '.json' : '.musework') ||
    typeof projectsDir !== 'string' ||
    !path.isAbsolute(projectsDir)
  )
    fail('INVALID');
  const input = checkedFixturePath(sourceFile),
    projects = checkedFixturePath(projectsDir);
  if (
    !(await lstat(input)).isFile() ||
    !(await lstat(projects)).isDirectory() ||
    (await readdir(projects)).length ||
    !same(path.dirname(projects), path.dirname(root)) ||
    same(projects, root)
  )
    fail('PATH_UNSAFE');
  const lower = input.toLowerCase(),
    fixture = root.toLowerCase();
  if (lower === fixture || lower.startsWith(fixture + path.sep))
    fail('PATH_UNSAFE');
  for (const base of [process.env.APPDATA, process.env.LOCALAPPDATA].filter(
    Boolean
  ))
    for (const name of ['MuseBench', 'musebench-desktop', 'local.musebench']) {
      const forbidden = path.resolve(base, name).toLowerCase();
      if (lower === forbidden || lower.startsWith(forbidden + path.sep))
        fail('PATH_UNSAFE');
    }
  for (let at = path.dirname(input); ; at = path.dirname(at)) {
    for (const marker of [
      '.musebench-native-profile.json',
      'migration-fixture.json',
    ])
      try {
        await lstat(path.join(at, marker));
        fail('PATH_UNSAFE');
      } catch (error) {
        if (error?.code !== 'ENOENT') throw error;
      }
    const parent = path.dirname(at);
    if (parent === at) break;
  }
  const entries = await readdir(root);
  if (
    entries.some(
      (name) =>
        !['migration-fixture.json', '.storage-owner.lock', 'stages'].includes(
          name
        )
    )
  )
    fail('CONFLICT');
  try {
    await lstat(path.join(root, 'work'));
    fail('CONFLICT');
  } catch (error) {
    if (error?.code !== 'ENOENT') throw error;
  }
  const handle = await open(
    input,
    constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0)
  );
  let work,
    assetStore,
    closed = false,
    assetOpen = false;
  try {
    const original = await handle.stat({ bigint: true });
    if (
      !original.isFile() ||
      original.nlink !== 1n ||
      original.size < 1n ||
      original.size > BigInt(legacyArtifact ? 512 * 1024 : LIMIT)
    )
      fail('UNSUPPORTED');
    const read = async () => {
      checkedFixturePath(input);
      const before = await handle.stat({ bigint: true }),
        named = await lstat(input, { bigint: true });
      if (
        !before.isFile() ||
        !sameId(before, original) ||
        !sameId(named, original) ||
        before.size !== original.size ||
        before.mtimeNs !== original.mtimeNs ||
        !same(await realpath(input), input)
      )
        fail('CONFLICT');
      const bytes = Buffer.alloc(Number(original.size) + 1);
      let n = 0;
      while (n < bytes.length) {
        const part = await handle.read(bytes, n, bytes.length - n, n);
        if (!part.bytesRead) break;
        n += part.bytesRead;
      }
      const after = await handle.stat({ bigint: true }),
        last = await lstat(input, { bigint: true });
      if (
        n !== Number(original.size) ||
        !sameId(after, original) ||
        !sameId(last, original) ||
        after.size !== original.size ||
        after.mtimeNs !== original.mtimeNs
      )
        fail('CONFLICT');
      return bytes.subarray(0, n);
    };
    const bytes = await read(), sourceSha256 = sha(bytes);
    const admission = createSnapshotAdmission({
      storeId: 'work-assets',
      drain: async () => {},
      inspect: () => ({
        childrenStopped: assetOpen,
        gcPaused: assetOpen,
        unknownWork: !assetOpen,
      }),
    });
    let media;
    const mediaCapabilities = () => media ??= (async () => {
      const {loadWorkRenderRuntimeConfig} = await import('../compat/work-render-runtime-config.mjs');
      const {qualifyWorkMediaRuntime} = await import('../compat/work-media-runtime.mjs');
      const runtime = await loadWorkRenderRuntimeConfig({allowFixtureDevelopment:false});
      if (runtime.mode !== 'sealed' || !runtime.ffprobePath || !runtime.ffmpegPath) fail('UNSUPPORTED');
      return qualifyWorkMediaRuntime({ffmpegPath:runtime.ffmpegPath,ffprobePath:runtime.ffprobePath,
        runtimeHashes:{ffmpegPath:runtime.runtimeHashes.ffmpegPath,ffprobePath:runtime.runtimeHashes.ffprobePath}});
    })().catch(() => fail('UNSUPPORTED'));
    const rawStore = createWorkAssetStore({
      rootDir: path.join(root, 'work', 'studio', 'assets'),
      decodeImage: decodeNativeWorkRaster,
      probeMedia: async input => {
        const {probeWorkMedia} = await import('../../electron/work-media-worker.mjs');
        return probeWorkMedia({...input,capabilities:await mediaCapabilities()});
      },
    });
    assetStore = admission.guard(rawStore);
    await assetStore.initialize();
    assetOpen = true;
    work = await createWorkService({
      dataDir: path.join(root, 'work'),
      projectsDir: projects,
    });
    if (work.getState().error || work.getState().items.length) fail('CONFLICT');
    const content = legacyArtifact
      ? await importLegacy(work, bytes)
      : await importCreative(work, assetStore, bytes, mediaCapabilities);
    const verifySource = async () => {
      if (closed) fail('STALE_OWNER');
      if (sha(await read()) !== sourceSha256) fail('CONFLICT');
    };
    await verifySource();
    const receipt = Object.freeze({
      sourceSha256,
      sourceBytes: bytes.length,
      ...content,
    });
    return Object.freeze({
      receipt,
      workSnapshotOwners: work.snapshotOwners,
      assetSnapshotOwner: admission.snapshotOwner,
      verifySource,
      async close() {
        if (closed) return;
        await work.close();
        await assetStore.close();
        assetOpen = false;
        await handle.close();
        closed = true;
      },
    });
  } catch (error) {
    try {
      await work?.close();
      await assetStore?.close();
      await handle.close();
    } catch {
      throw new StorageError('UNKNOWN');
    }
    throw StorageError.from(error);
  }
}

async function importLegacy(work, bytes) {
  const artifact = validateArtifact(JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes)));
  const canonical = JSON.stringify(artifact);
  const state = await work.copyArtifact(artifact, 'marketing');
  const item = state.item;
  if (state.error || state.items.length !== 1 || !item || item.kind !== artifact.kind) fail('CORRUPT');
  await work.getWorkspace(item.id);
  if (JSON.stringify(await work.getArtifact(item.id)) !== canonical) fail('CORRUPT');
  return { itemId:item.id, kind:item.kind, artifactSha256:sha(canonical), sourceHistoryCount:0, assets:[] };
}

async function importCreative(work, assetStore, bytes, mediaCapabilities) {
    const parsed = validateWorkProjectPackage(bytes),
      versions = [...parsed.history, parsed.document];
    if (
      !['document', 'design', 'image', 'slides', 'motion', 'video'].includes(parsed.document.kind) ||
      versions.some(
        (doc) =>
          Buffer.byteLength(JSON.stringify(doc)) > 512 * 1024 ||
          doc.assets.length > 256 ||
          doc.assets.some(
            (a) =>
              !['image/png','image/jpeg','image/webp','application/zip',
                'application/vnd.openxmlformats-officedocument.presentationml.presentation',
                'application/vnd.openxmlformats-officedocument.wordprocessingml.document','video/mp4','video/quicktime',
                'video/webm','video/x-matroska','audio/mpeg','audio/wav','audio/mp4','audio/ogg','audio/aac'].includes(
                a.mediaType
              ) ||
              a.bytes < 1 ||
              a.bytes > LIMIT
          )
      ) ||
      parsed.assets.reduce((n, a) => n + a.bytes.length, 0) > LIMIT
    )
      fail('UNSUPPORTED');
    const newId = randomUUID();
    const snapshotVersions = new Map(versions.map((v, index) => [v.revision, {v, index}]));
    const originals = new Map(), managed = new Map(), loading = new Set();
    const assetKey = a => JSON.stringify([a.id, a.hash]);
    for (const version of versions) for (const asset of version.assets) {
      const key = assetKey(asset), earlier = originals.get(key);
      if (earlier && JSON.stringify(earlier) !== JSON.stringify(asset)) fail('UNSUPPORTED');
      originals.set(key, asset);
    }
    const payloads = new Map(parsed.assets.map(entry => [entry.hash, entry.bytes]));
    // The cited revision decides which original bytes a generated asset used.
    async function materialize(asset) {
      const key = assetKey(asset);
      if (managed.has(key)) return managed.get(key);
      if (loading.has(key)) fail('UNSUPPORTED');
      loading.add(key);
      let origin = structuredClone(asset.origin);
      if (origin && typeof origin === 'object') {
        const source = snapshotVersions.get(origin.sourceRevision);
        if (origin.sourceItemId !== parsed.document.id || !source) fail('UNSUPPORTED');
        const mapped = new Map();
        for (const id of origin.referenceAssetIds) {
          const referenced = source.v.assets.find(a => a.id === id);
          if (!referenced) fail('UNSUPPORTED');
          mapped.set(id, (await materialize(referenced)).id);
        }
        origin.sourceItemId = newId;
        origin.sourceRevision = source.index;
        origin.referenceAssetIds = origin.referenceAssetIds.map(id => mapped.get(id));
        if (origin.settings?.mask) {
          const id = mapped.get(origin.settings.mask.sourceAssetId);
          if (!id) fail('UNSUPPORTED');
          origin.settings.mask.sourceAssetId = id;
        }
      }
      // Qualify the source's pinned media process before the original importer wraps its errors.
      if (/^(audio|video)\//.test(asset.mediaType)) await mediaCapabilities();
      const result = plainAsset(await assetStore.importBytes({
        itemId: newId, asset, buffer: payloads.get(asset.hash), origin, validated: true
      }));
      for (const field of ['hash','name','mediaType','bytes','width','height','duration'])
        if (asset[field] !== result[field]) fail('UNSUPPORTED');
      if (JSON.stringify(result.origin) !== JSON.stringify(origin)) fail('CORRUPT');
      managed.set(key,result);
      loading.delete(key);
      return result;
    }
    for (const asset of originals.values()) await materialize(asset);
    // The original importer writes each (id,hash) in first-seen revision order.
    const pending = [...originals.values()][Symbol.iterator]();
    let first = true;
    const imported = await importWorkProjectPackage({
      bytes,
      createId: () => {
        if (first) {
          first = false;
          return newId;
        }
        return randomUUID();
      },
      writeAsset: async ({asset, bytes: content}) => {
        const source = pending.next().value;
        if (!source || source.hash !== asset.hash || sha(content) !== source.hash) fail('CORRUPT');
        return managed.get(assetKey(source));
      },
    });
    if (!pending.next().done) fail('CORRUPT');
    const docs = [...imported.history, imported.document],
      head = docs.shift();
    let saved = await work.createDocument({
      kind: head.kind,
      document: { ...head, revision: 0 },
    });
    for (const doc of docs)
      saved = {
        itemId: saved.itemId,
        ...(await work.commitWorkEdit({
          itemId: saved.itemId,
          expectedRevision: saved.revision,
          origin: 'import',
          operations: [
            { type: 'replaceAssets', assets: doc.assets },
            { type: 'replaceData', data: doc.data },
            { type: 'rename', title: doc.title },
          ],
        })),
      };
    const result = await work.readWorkDocument(saved.itemId, {
      revision: saved.revision,
    });
    await work.getWorkspace(saved.itemId);
    if (
      result.recovered ||
      result.document.id !== newId ||
      result.revision !== saved.revision
    )
      fail('CORRUPT');
    const assets = [];
    for (const asset of result.document.assets) {
      const value = await assetStore.read({
        itemId: newId,
        assetId: asset.id,
        hash: asset.hash,
      });
      if (
        value.buffer.length !== asset.bytes ||
        sha(value.buffer) !== asset.hash
      )
        fail('CORRUPT');
      assets.push({ id: asset.id, sha256: asset.hash, bytes: asset.bytes });
    }
    return {
      itemId:newId, kind:result.document.kind, revision:result.revision,
      documentSha256:sha(JSON.stringify(result.document)), assets:Object.freeze(assets.map(Object.freeze)),
      workPackage: {sha256:sha(bytes),itemId:parsed.document.id,snapshotItemId:newId,
        versions:versions.map((v,snapshotRevision)=>({revision:v.revision,snapshotRevision,documentSha256:sha(JSON.stringify(v))})),
        assets:[...originals].map(([key,v])=>({assetId:v.id,snapshotAssetId:managed.get(key).id,sha256:v.hash}))},
      sourceHistoryCount:parsed.history.length
    };
}
