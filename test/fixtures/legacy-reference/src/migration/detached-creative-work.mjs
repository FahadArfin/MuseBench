import { createHash, randomUUID } from 'node:crypto';
import { validateWorkDocument } from '../shared/work-documents.mjs';

// The caller holds an unpublished destination and reviewed source lease. Any
// failure requires discarding the whole destination stage, including workspaces.
const UUID = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i;
const SHA = /^[a-f0-9]{64}$/;
const TEAMS = new Set([
  'finance',
  'operations',
  'marketing',
  'sales',
  'analytics',
  'engineering',
]);
const IMAGE = new Set(['image/png', 'image/jpeg', 'image/webp']);
const digest = (value) => createHash('sha256').update(value).digest('hex');
const documentHash = (value) => digest(JSON.stringify(value));
export async function importDetachedCreativeWork({
  work,
  assets,
  reviewed,
  readReviewedDocument,
  readReviewedAsset,
  assertCurrent,
  expectedDestination = [],
}) {
  if (
    !work ||
    !assets ||
    typeof readReviewedDocument !== 'function' ||
    typeof readReviewedAsset !== 'function' ||
    typeof assertCurrent !== 'function'
  )
    throw Error('Detached creative Work owner unavailable.');
  if (
    !reviewed ||
    Object.keys(reviewed).sort().join(',') !==
      'documentSha256,itemId,kind,revision,team' ||
    !UUID.test(reviewed.itemId) ||
    !SHA.test(reviewed.documentSha256) ||
    !['document', 'design'].includes(reviewed.kind) ||
    !TEAMS.has(reviewed.team) ||
    !Number.isSafeInteger(reviewed.revision) ||
    reviewed.revision < 0
  )
    throw Error('Unsupported reviewed creative Work receipt.');
  const read = async () => {
    await assertCurrent();
    const document = validateWorkDocument(
      await readReviewedDocument(reviewed.itemId)
    );
    await assertCurrent();
    if (
      document.id !== reviewed.itemId ||
      document.kind !== reviewed.kind ||
      document.revision !== reviewed.revision ||
      documentHash(document) !== reviewed.documentSha256 ||
      Buffer.byteLength(JSON.stringify(document)) > 512 * 1024
    )
      throw Error('Reviewed creative Work document changed.');
    return document;
  };
  await assertCurrent();
  const state = work.getState();
  if (
    state.error ||
    !Array.isArray(expectedDestination) ||
    state.items.length !== expectedDestination.length ||
    state.items.some((item) => !expectedDestination.includes(item.id))
  )
    throw Error('Detached Work destination changed.');
  const source = await read();
  if (
    source.assets.length > 8 ||
    source.assets.some(
      (a) =>
        !IMAGE.has(a.mediaType) ||
        typeof a.origin !== 'string' ||
        a.bytes < 1 ||
        a.bytes > 512 * 1024
    ) ||
    source.assets.reduce((n, a) => n + a.bytes, 0) > 2 * 1024 * 1024
  )
    throw Error('Creative Work assets are unsupported.');
  const payloads = [];
  for (const asset of source.assets) {
    await assertCurrent();
    const bytes = await readReviewedAsset(reviewed.itemId, asset.id);
    await assertCurrent();
    if (
      !Buffer.isBuffer(bytes) ||
      bytes.length !== asset.bytes ||
      digest(bytes) !== asset.hash
    )
      throw Error('Reviewed Work asset changed.');
    payloads.push({ asset, bytes });
  }
  const candidate = structuredClone(source);
  candidate.id = randomUUID();
  candidate.revision = 0;
  let batch;
  try {
    if (payloads.length) {
      batch = await assets.importFreshBatch({ itemId: candidate.id, payloads });
      const mapping = new Map(
        payloads.map((p, i) => [p.asset.id, batch.assets[i].id])
      );
      const remap = (value, depth = 0) => {
        if (depth > 64) throw Error('Work reference depth exceeded.');
        if (!value || typeof value !== 'object') return;
        for (const [key, child] of Object.entries(value)) {
          if (key === 'sourceAssetId' || key === 'referenceAssetIds')
            throw Error('Unsupported Work asset reference.');
          if (key === 'assetId') {
            if (typeof child !== 'string' || !mapping.has(child))
              throw Error('Work asset reference is unavailable.');
            value[key] = mapping.get(child);
          } else remap(child, depth + 1);
        }
      };
      remap(candidate.data);
      candidate.assets = batch.assets.map((a) =>
        Object.fromEntries(
          [
            'id',
            'hash',
            'name',
            'mediaType',
            'bytes',
            'storageRef',
            'origin',
            'width',
            'height',
          ]
            .filter((key) => a[key] !== undefined)
            .map((key) => [key, a[key]])
        )
      );
    }
    const normalized = validateWorkDocument(candidate);
    await assertCurrent();
    const created = await work.createDocument({
      kind: normalized.kind,
      document: normalized,
      team: reviewed.team,
    });
    await assertCurrent();
    const saved = await work.readWorkDocument(created.itemId, { revision: 0 }),
      item = work.getItem(created.itemId);
    await work.getWorkspace(created.itemId);
    if (
      saved.recovered ||
      documentHash(saved.document) !== documentHash(normalized) ||
      !item ||
      item.projectId === undefined ||
      item.taskId === undefined
    )
      throw Error('Detached creative Work could not be verified.');
    await read();
    for (let i = 0; i < payloads.length; i++) {
      const payload = payloads[i];
      await assertCurrent();
      const bytes = await readReviewedAsset(reviewed.itemId, payload.asset.id);
      if (
        !Buffer.isBuffer(bytes) ||
        bytes.length !== payload.asset.bytes ||
        digest(bytes) !== payload.asset.hash
      )
        throw Error('Reviewed Work asset changed.');
      const stored = await assets.read({
        itemId: candidate.id,
        assetId: batch.assets[i].id,
        hash: payload.asset.hash,
      });
      if (
        stored.buffer.length !== payload.asset.bytes ||
        digest(stored.buffer) !== payload.asset.hash
      )
        throw Error('Detached Work asset could not be verified.');
    }
    await assertCurrent();
    await batch?.commit();
    return {
      sourceItemId: reviewed.itemId,
      itemId: item.id,
      projectId: item.projectId,
      taskId: item.taskId,
      revision: 0,
      documentSha256: documentHash(saved.document),
      assets: payloads.map((p, i) => ({
        sourceAssetId: p.asset.id,
        assetId: batch.assets[i].id,
        sha256: p.asset.hash,
        bytes: p.asset.bytes,
      })),
    };
  } catch (error) {
    if (batch) await batch.rollback();
    throw error;
  }
}
