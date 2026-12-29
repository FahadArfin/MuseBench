// Private fixture observation, installed only by the guarded native source host.
// Exports still run through the ordinary studio and retained render integration.
import {readFile,writeFile,lstat} from 'node:fs/promises';
import path from 'node:path';
import {validateContinuationPlan,fixtureItemId,continuationHash as hash,CONTINUATION_ENCODER,canonicalContinuationValue} from './continuation-workload-fixture.mjs';
import {observeContinuationEncoding} from './continuation-media-observation.mjs';
const must=(v,m)=>{if(!v)throw Error(m);},pause=ms=>new Promise(r=>setTimeout(r,ms));
export async function attachContinuationMediaHost({dataDir,generation,work,studio,renderIntegration,runtime,planFile,expectedPlanSha256}){
 if(!planFile)return null;must(path.resolve(planFile)===path.join(dataDir,'benchmark-plan.json'),'fixed media plan required');
 const info=await lstat(planFile);must(info.isFile()&&!info.isSymbolicLink()&&info.nlink===1&&info.size<=16384,'bounded media plan required');
 const bytes=await readFile(planFile),plan=validateContinuationPlan(JSON.parse(bytes),'native');
 if(expectedPlanSha256!==undefined&&hash(bytes)!==expectedPlanSha256)throw Error('Media source plan identity changed');
 if(plan.workload!=='work-encoding')return null;
 must(work&&studio?.dispatch&&renderIntegration&&runtime,'sealed actual media source owner required');
 let stopped=false,started=false,closing;const pending=new Set(),dispatch=studio.dispatch.bind(studio);
 const publish=value=>writeFile(path.join(dataDir,'continuation-media-source.json'),JSON.stringify({schemaVersion:1,scope:'current-continuation-actual-source-media',sessionId:plan.sessionId,planSha256:hash(bytes),generation,pid:process.pid,...value})+'\n',{flag:'wx'});
 async function inspect(jobId,source){
  try{const until=performance.now()+60000;for(;;){if(stopped)return;const job=await studio.jobs.get(jobId);if(['failed','cancelled','interrupted','unknown'].includes(job?.state))throw Error(`actual media job ${job.state}`);if(job?.state==='completed')break;must(performance.now()<until,'actual media job observation deadline');await pause(100);}
   const semantic=await observeContinuationEncoding({studio,integration:renderIntegration,runtime,jobId,source,inputDuringJob:false});if(!stopped)await publish({status:'complete',jobId,semantic});
  }catch(error){if(!stopped)await publish({status:'failed',jobId,error:String(error.message)});}
 }
 const wrapped=async action=>{
  if(action?.type!=='export'||action.itemId!==fixtureItemId(4))return dispatch(action);
  must(!stopped&&!started&&action.format==='mp4'&&JSON.stringify(canonicalContinuationValue(action.settings))===JSON.stringify(canonicalContinuationValue(CONTINUATION_ENCODER.settings)),'only the exact one source media export is observed');
  // Known pre-admission pending qualification must not consume the one-shot.
  renderIntegration.requireMedia();must(runtime.ffmpegPath&&runtime.ffprobePath,'qualified actual media source owner required');
  started=true;const saved=await work.readWorkDocument(action.itemId);must(saved.revision===action.revision,'media frozen source revision changed');const source=structuredClone(saved.document),result=await dispatch(action);must(typeof result?.job?.id==='string','actual source export job missing');
  const operation=inspect(result.job.id,source);pending.add(operation);operation.catch(()=>{}).finally(()=>pending.delete(operation));return result;
 };
 studio.dispatch=wrapped;
 return {async close(){return closing??=(async()=>{stopped=true;if(studio.dispatch===wrapped)studio.dispatch=dispatch;await Promise.all(pending);})();}};
}
