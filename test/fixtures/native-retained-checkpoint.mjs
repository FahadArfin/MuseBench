import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile, realpath, writeFile, lstat, mkdtemp, rm, rmdir} from 'node:fs/promises';
import {basename, dirname, join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {DatabaseSync} from 'node:sqlite';
import {noLinks} from '../../scripts/rust-pilot-artifact.mjs';
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');

export async function retainedFixtureRoots(inputData,inputProjects,taskId) {
  assert.match(taskId, /^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}$/i);
  await noLinks(inputData);
  await noLinks(inputProjects);
  const dataDir = await realpath(inputData);
  const projectsDir = await realpath(inputProjects);
  const base = dirname(dirname(dataDir));
  assert.equal(dirname(projectsDir), dirname(dataDir));
  assert.equal(basename(dataDir), 'source-data');
  assert.equal(basename(projectsDir), 'new-projects');
  const checkout = fileURLToPath(new URL('../../', import.meta.url));
  const fixtureBase = resolve(checkout,'artifacts','p3-ordinary-profile-tests');
  const windowBase = process.env.CARGO_TARGET_DIR && resolve(process.env.CARGO_TARGET_DIR, 'private-window-proofs');
  assert.ok((dirname(base) === fixtureBase && /^a2-[a-f0-9]{32}$/.test(basename(base)))
    || (dirname(base) === windowBase && /^(?:joined|composer|schedule)-[a-f0-9]{32}$/.test(basename(base))), 'Expected a disposable native workspace');
  return {dataDir,projectsDir,base};
}

// Even a read-only SQLite connection creates WAL sidecars on Windows. Read a stable,
// fully checkpointed copy for live assertions so the ordinary native owner keeps its lease.
export async function readRetainedCheckpoint(dataDir,base,inspect) {
  const source=join(dataDir,'musebench.sqlite');
  const closed=async()=>{
    for (const suffix of ['-wal','-journal']) {
      const side=await lstat(source+suffix).catch(e=>{if(e.code!=='ENOENT')throw e;});
      assert.ok(!side || (side.isFile() && side.size===0), 'Incomplete SQLite checkpoint');
    }
  };
  const stamp=async()=>{
    const st=await lstat(source,{bigint:true});
    assert.ok(st.isFile() && st.nlink===1n && st.size>0n && st.size<32n*1024n*1024n);
    return [st.dev,st.ino,st.size,st.mtimeNs];
  };
  await closed();
  const original=await stamp(),bytes=await readFile(source),digest=hash(bytes);
  assert.equal(hash(await readFile(source)),digest);
  assert.deepEqual(await stamp(),original);
  await closed();
  const temp=await mkdtemp(join(base,'retained-followup-read-'));
  const copy=join(temp,'musebench.sqlite');
  try {
    await writeFile(copy,bytes,{flag:'wx'});
    assert.equal(hash(await readFile(copy)),digest);
    const db=new DatabaseSync(copy,{readOnly:true});
    try {return inspect(db);} finally {db.close();}
  } finally {
    for (const suffix of ['-shm','-wal','-journal','']) await rm(copy+suffix,{force:true});
    await rmdir(temp);
  }
}
