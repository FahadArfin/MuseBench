// Private plan-bound four-stream owner. No protocol method or arbitrary action.
import {readFile,writeFile,lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {validateContinuationPlan,continuationHash as hash} from './continuation-workload-fixture.mjs';
const must=(value,message)=>{if(!value)throw Error(message);};
export async function attachContinuationLifecycleHost({fixtureRoot,dataDir,generation,fixture,controller,planFile,expectedPlanSha256}){
 if(!planFile)return null;
 must(path.resolve(planFile)===path.join(dataDir,'benchmark-plan.json'),'fixed continuation lifecycle plan required');
 const info=await lstat(planFile);must(info.isFile()&&!info.isSymbolicLink()&&info.nlink===1&&info.size<=16384,'bounded unlinked lifecycle plan required');
 must(await realpath(planFile)===path.join(dataDir,'benchmark-plan.json'),'canonical lifecycle plan required');
 const bytes=await readFile(planFile),plan=validateContinuationPlan(JSON.parse(bytes));
 if(expectedPlanSha256!==undefined&&hash(bytes)!==expectedPlanSha256)throw Error('Lifecycle source plan identity changed');
 if(plan.kind!=='lifecycle120s')return null;
 must(fixture&&controller&&typeof generation==='string','actual source fixture owner required');
 await fixture.select('streaming');
 // Ordinary source selection retains all four actual running runtimes.
 const selected=await controller.dispatch({type:'selectTask',id:'fixture-history'});must(!selected.error&&selected.task?.id==='fixture-history','lifecycle initial source selection failed');
 let closed=false;
 return {async capture(){
  if(closed)throw Error('lifecycle source observation already captured');closed=true;
  const diagnostics=fixture.diagnostics(),observation=fixture.benchmarkObservation();
  must(diagnostics.controllerStreamTasks===4&&diagnostics.providerRequests===0&&diagnostics.elapsedMs===120000&&observation.streams.length===4,'actual four-stream lifecycle incomplete');
  const receipt={schemaVersion:1,scope:'current-continuation-four-stream-lifecycle-source',sessionId:plan.sessionId,planSha256:hash(bytes),generation,pid:process.pid,fixtureRoot,profile:dataDir,diagnostics,observation};
  await writeFile(path.join(dataDir,'continuation-lifecycle-source.json'),JSON.stringify(receipt)+'\n',{flag:'wx'});return receipt;
 }};
}
