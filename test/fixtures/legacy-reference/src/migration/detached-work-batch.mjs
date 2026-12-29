import { createHash } from 'node:crypto';
import { validateArtifact } from '../shared/work-artifacts.mjs';
import { validateWorkDocument } from '../shared/work-documents.mjs';
import { importDetachedLegacyWork } from './detached-legacy-work.mjs';
import { importDetachedCreativeWork } from './detached-creative-work.mjs';

// Source callbacks and the destination owner are held by the migration worker.
// Failure after admission means the entire unpublished stage must be discarded.
const SHA = /^[a-f0-9]{64}$/;
const UUID = /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i;
const TEAMS = new Set([
  'finance',
  'operations',
  'marketing',
  'sales',
  'analytics',
  'engineering',
]);
const IMAGE = new Set(['image/png', 'image/jpeg', 'image/webp']);
const hash = (value) => createHash('sha256').update(value).digest('hex');
const keys = (value) => Object.keys(value).sort().join(',');

export async function importDetachedWorkBatch({
  work,
  assets,
  reviewed,
  readReviewedArtifact,
  readReviewedDocument,
  readReviewedAsset,
  assertCurrent,
}) {
  if (
    !work ||
    !assets ||
    typeof assertCurrent !== 'function' ||
    typeof readReviewedArtifact !== 'function' ||
    typeof readReviewedDocument !== 'function' ||
    typeof readReviewedAsset !== 'function'
  )
    throw Error('Detached Work batch owner unavailable.');
  if (
    !Array.isArray(reviewed) ||
    !reviewed.length ||
    reviewed.length > 100 ||
    new Set(reviewed.map((row) => row?.itemId)).size !== reviewed.length
  )
    throw Error('Invalid reviewed Work batch.');
  await assertCurrent();
  const initial = work.getState();
  if (initial.error || initial.items.length)
    throw Error('Detached Work destination must be empty.');
  let total = 0;
  async function verify(row) {
    if (!row || !UUID.test(row.itemId) || !TEAMS.has(row.team))
      throw Error('Invalid reviewed Work receipt.');
    await assertCurrent();
    if (row.type === 'legacy') {
      if (
        keys(row) !== 'artifactSha256,itemId,kind,team,type' ||
        !SHA.test(row.artifactSha256) ||
        !['dashboard', 'document', 'slides', 'motion'].includes(row.kind)
      )
        throw Error('Unsupported legacy Work receipt.');
      const value = validateArtifact(await readReviewedArtifact(row.itemId)),
        bytes = Buffer.byteLength(JSON.stringify(value));
      await assertCurrent();
      if (
        value.kind !== row.kind ||
        bytes > 512 * 1024 ||
        hash(JSON.stringify(value)) !== row.artifactSha256
      )
        throw Error('Reviewed Work artifact changed.');
      return bytes;
    }
    if (
      row.type !== 'creative' ||
      keys(row) !== 'documentSha256,itemId,kind,revision,team,type' ||
      !SHA.test(row.documentSha256) ||
      !['document', 'design'].includes(row.kind) ||
      !Number.isSafeInteger(row.revision) ||
      row.revision < 0
    )
      throw Error('Unsupported creative Work receipt.');
    const doc = validateWorkDocument(await readReviewedDocument(row.itemId));
    await assertCurrent();
    const bytes = Buffer.byteLength(JSON.stringify(doc));
    if (
      doc.id !== row.itemId ||
      doc.kind !== row.kind ||
      doc.revision !== row.revision ||
      bytes > 512 * 1024 ||
      hash(JSON.stringify(doc)) !== row.documentSha256
    )
      throw Error('Reviewed creative Work document changed.');
    if (
      doc.assets.length > 8 ||
      doc.assets.some(
        (a) =>
          !IMAGE.has(a.mediaType) ||
          typeof a.origin !== 'string' ||
          a.bytes < 1 ||
          a.bytes > 512 * 1024
      ) ||
      doc.assets.reduce((n, a) => n + a.bytes, 0) > 2 * 1024 * 1024
    )
      throw Error('Creative Work assets are unsupported.');
    const ids = new Set(doc.assets.map((a) => a.id));
    const inspect = (v, depth = 0) => {
      if (depth > 64) throw Error('Work reference depth exceeded.');
      if (!v || typeof v !== 'object') return;
      for (const [key, child] of Object.entries(v)) {
        if (key === 'sourceAssetId' || key === 'referenceAssetIds')
          throw Error('Unsupported Work asset reference.');
        if (key === 'assetId' && (typeof child !== 'string' || !ids.has(child)))
          throw Error('Work asset reference unavailable.');
        inspect(child, depth + 1);
      }
    };
    inspect(doc.data);
    let size = bytes;
    for (const asset of doc.assets) {
      await assertCurrent();
      const data = await readReviewedAsset(row.itemId, asset.id);
      await assertCurrent();
      if (
        !Buffer.isBuffer(data) ||
        data.length !== asset.bytes ||
        hash(data) !== asset.hash
      )
        throw Error('Reviewed Work asset changed.');
      size += data.length;
    }
    return size;
  }
  // Every selected receipt and byte sequence is checked before the first write.
  for (const row of reviewed) {
    total += await verify(row);
    if (total > 8 * 1024 * 1024)
      throw Error('Reviewed Work batch exceeds bounds.');
  }
  const results = [],
    destination = [];
  for (const row of reviewed) {
    await assertCurrent();
    const snapshot = work.getState();
    if (
      snapshot.error ||
      snapshot.items.length !== destination.length ||
      snapshot.items.some((item) => !destination.includes(item.id))
    )
      throw Error('Detached Work destination changed.');
    let output;
    if (row.type === 'legacy') {
      const { type, ...receipt } = row;
      const copies = await importDetachedLegacyWork({
        work,
        reviewed: [receipt],
        readReviewedArtifact,
        assertCurrent,
        expectedDestination: destination,
      });
      if (
        !Array.isArray(copies) ||
        copies.length !== 1 ||
        keys(copies[0]) !==
          'artifactSha256,itemId,projectId,sourceItemId,taskId'
      )
        throw Error('Unknown legacy Work output.');
      output = copies[0];
    } else {
      const { type, ...receipt } = row;
      output = await importDetachedCreativeWork({
        work,
        assets,
        reviewed: receipt,
        readReviewedDocument,
        readReviewedAsset,
        assertCurrent,
        expectedDestination: destination,
      });
      if (
        !output ||
        keys(output) !==
          'assets,documentSha256,itemId,projectId,revision,sourceItemId,taskId' ||
        !Array.isArray(output.assets) ||
        output.assets.some(
          (a) => keys(a) !== 'assetId,bytes,sha256,sourceAssetId'
        )
      )
        throw Error('Unknown creative Work output.');
    }
    if (
      output.sourceItemId !== row.itemId ||
      !UUID.test(output.itemId) ||
      !UUID.test(output.projectId) ||
      !UUID.test(output.taskId) ||
      destination.includes(output.itemId)
    )
      throw Error('Invalid detached Work identity.');
    destination.push(output.itemId);
    results.push({ source: { ...row }, output });
  }
  for (const row of reviewed) await verify(row);
  await assertCurrent();
  const final = work.getState();
  if (
    final.error ||
    final.items.length !== destination.length ||
    final.items.some((item) => !destination.includes(item.id))
  )
    throw Error('Detached Work destination changed.');
  return results;
}
