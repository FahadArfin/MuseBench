import { createHash } from 'node:crypto';
import { validateArtifact } from '../shared/work-artifacts.mjs';

// Internal staged-owner operation. The caller must hold the reviewed source and
// an unpublished, empty destination, and discard the entire stage on failure.
// This does not authorize paths, publish a stage, or migrate controller state.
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
const KINDS = new Set(['dashboard', 'document', 'slides', 'motion']);
const digest = (value) =>
  createHash('sha256').update(JSON.stringify(value)).digest('hex');

export async function importDetachedLegacyWork({
  work,
  reviewed,
  readReviewedArtifact,
  assertCurrent,
  expectedDestination = [],
}) {
  if (
    !work ||
    typeof work.getState !== 'function' ||
    typeof work.copyArtifact !== 'function' ||
    typeof work.getArtifact !== 'function' ||
    typeof work.getWorkspace !== 'function' ||
    typeof readReviewedArtifact !== 'function' ||
    typeof assertCurrent !== 'function'
  )
    throw Error('Detached Work owner unavailable.');
  if (
    !Array.isArray(reviewed) ||
    !reviewed.length ||
    reviewed.length > 100 ||
    new Set(reviewed.map((row) => row?.itemId)).size !== reviewed.length
  )
    throw Error('Invalid reviewed Work selection.');
  for (const row of reviewed)
    if (
      !row ||
      Object.keys(row).sort().join(',') !== 'artifactSha256,itemId,kind,team' ||
      !UUID.test(row.itemId) ||
      !SHA.test(row.artifactSha256) ||
      !KINDS.has(row.kind) ||
      !TEAMS.has(row.team)
    )
      throw Error('Invalid reviewed Work receipt.');
  const verify = async (row) => {
    await assertCurrent();
    const artifact = validateArtifact(await readReviewedArtifact(row.itemId));
    await assertCurrent();
    if (
      artifact.kind !== row.kind ||
      Buffer.byteLength(JSON.stringify(artifact)) > 512 * 1024 ||
      digest(artifact) !== row.artifactSha256
    )
      throw Error('Reviewed Work artifact changed.');
    return artifact;
  };
  await assertCurrent();
  let state = work.getState();
  if (
    state.error ||
    !Array.isArray(expectedDestination) ||
    state.items.length !== expectedDestination.length ||
    state.items.some((item) => !expectedDestination.includes(item.id))
  )
    throw Error('Detached Work destination changed.');
  const results = [];
  for (const row of reviewed) {
    const artifact = await verify(row);
    await assertCurrent();
    state = await work.copyArtifact(artifact, row.team);
    await assertCurrent();
    const item = state.item;
    if (
      state.error ||
      !item ||
      state.items.length !== expectedDestination.length + results.length + 1 ||
      item.id === row.itemId ||
      item.kind !== row.kind ||
      item.team !== row.team
    )
      throw Error('Detached Work copy did not complete.');
    const saved = await work.getArtifact(item.id);
    await work.getWorkspace(item.id);
    await verify(row);
    await assertCurrent();
    if (!saved || digest(saved) !== row.artifactSha256)
      throw Error('Detached Work copy could not be verified.');
    results.push({
      sourceItemId: row.itemId,
      itemId: item.id,
      projectId: item.projectId,
      taskId: item.taskId,
      artifactSha256: row.artifactSha256,
    });
  }
  for (const row of reviewed) await verify(row);
  await assertCurrent();
  return results;
}
