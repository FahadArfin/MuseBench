import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {realpath} from 'node:fs/promises';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
import {createWorkService} from '../../src/work/index.mjs';

const [directory,itemId,hash]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory);
const relative=path.relative(root,profile).split(path.sep);
assert.ok(relative.length===2 && /^a2-[a-f0-9]{32}$/.test(relative[0]) && relative[1]==='cold-legacy');
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
const service=await createWorkService({dataDir:path.join(profile,'source-data','work'),projectsDir:path.join(profile,'new-projects','musebench-native-workspaces'),runtime});
try {
  const state=service.getState();
  const item=state.items.find(row=>row.id===itemId);
  assert.equal(item.team,'engineering');
  const artifact=await service.getArtifact(itemId);
  assert.equal(createHash('sha256').update(JSON.stringify(artifact)).digest('hex'),hash);
  process.stdout.write(JSON.stringify({items:state.items.length,team:item.team}));
}finally{await service.close();}
