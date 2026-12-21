import assert from 'node:assert/strict';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {createRetainedModelClient} from '../../src/shared/native-retained-code-models.mjs';
import {normalizeModels} from '../../src/shared/models.mjs';
const [generation,projectId,taskId,selection]=process.argv.slice(2);
const replies=createInterface({input:process.stdin});
const exchange=async frame=>{
  const reading=once(replies,'line');process.stdout.write(JSON.stringify(frame)+'\n');
  return JSON.parse((await reading)[0]);
};
let n=0;
const id=()=>'session-model-'+(++n);
const target={projectId,taskId};
const client=createRetainedModelClient({generation,target,selection,requestId:id,exchange});
try{
  await assert.rejects(client.refresh());
  await client.hello();
  const stale=await exchange({protocol:2,generation,kind:'request',requestId:id(),method:'code.runtime.models',params:{target,expected:{selection:selection+'-stale'}}});
  assert.equal(stale.result.outcome,'rejected');assert.equal(stale.result.error.code,'stale');
  const actual=await client.refresh();
  const original={providerId:'meta',profileId:null,source:'configCatalog',models:Array.from({length:113},(_,n)=>({
    providerId:'meta',profileId:null,modelId:'model-'+n,displayLabel:'Model '+n,description:'Verified 🟣 '+n,
    variants:['low','high'],defaultReasoningEffort:'high',isDefault:n===0,contextLimit:65536,
  }))};
  assert.deepEqual(actual,normalizeModels(original));
}finally{replies.close();process.stdin.destroy();}
