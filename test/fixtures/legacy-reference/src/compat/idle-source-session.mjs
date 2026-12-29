// Retained source-only idle session; no supplied JSON grants source authority.
import {randomUUID} from 'node:crypto';
import {performance} from 'node:perf_hooks';
import {isDeepStrictEqual} from 'node:util';
const fail=(code,idleSourceReason)=>{throw Object.assign(Error('Owned idle source session is unavailable.'),{code,idleSourceReason});};
const same=isDeepStrictEqual;
const fields=['sourceOwner','planSha256','phaseId','target','selection','historyRevision','retainedCount','ordinalScope','firstOrdinal','lastOrdinal','corpusSha256','retainedContentSha256','loadedIdsSha256','loadedContentSha256','activeRuntimeCount','controllerStreamTasks'];
const reasons=new Set(['owner-closed-or-busy','operation-capacity','start-repeated','session-or-lease','owner-closed-during-read','code-revision-during-read','start-binding','start-source-proof','code-revision-drift','source-deadline','end-before-deadline','source-clock','source-observation-unknown',...fields.map(field=>'baseline-'+field)]);
// Fixed categories only. No source values, paths, draft text or arbitrary errors.
export function idleSourceDiagnostic(error){
 const code=['pending','stale','unavailable','closing','capacity','unknown'].includes(error?.code)?error.code:'unknown';
 return Object.freeze({code,reason:reasons.has(error?.idleSourceReason)?error.idleSourceReason:'unclassified-idle-failure'});
}
const durationMs=120000,maxElapsedMs=130000;
export function createIdleSourceSession(observe){
 return createSession(observe,()=>Math.floor(performance.now()),(ms,fn)=>{const timer=setTimeout(fn,ms);timer.unref();return timer;});
}
function createSession(observe,now,schedule){
 let attempted=false,active=null,busy=false,closed=false,expiry=null,lastClock=null,attempts=0;
 const sample=()=>{const at=now();if(!Number.isSafeInteger(at)||at<0||lastClock!==null&&at<lastClock)fail('unknown','source-clock');lastClock=at;return at;};
 const stop=()=>{closed=true;if(expiry!==null){clearTimeout(expiry);expiry=null;}};
 async function operation(method,{lease,params,codeRevision}){
  if(closed||busy||typeof codeRevision!=='function')fail('closing','owner-closed-or-busy');
  if(++attempts>32){stop();fail('capacity','operation-capacity');}
  if(method==='idleStart'){if(attempted)fail('unavailable','start-repeated');attempted=true;}
  else if(!active||active.receipt.state==='ended'||params.sessionId!==active.receipt.sessionId||!same(lease,active.lease))fail('stale','session-or-lease');
  busy=true;
  try{
   const revision=codeRevision();
   const observation=await observe();
   if(closed)fail('closing','owner-closed-during-read');
   if(codeRevision()!==revision)fail('stale','code-revision-during-read');
   if(method==='idleStart'){
    if(!same(params.target,observation.target)||!same(params.expectedHistoryRevision,observation.historyRevision)||params.expectedCodeRevision!==revision||params.loadedIdsSha256!==observation.loadedIdsSha256||params.loadedContentSha256!==observation.loadedContentSha256||lease.storeGeneration!==observation.historyRevision.storeGeneration||!lease.targets.some(target=>same(target,observation.target)))fail('stale','start-binding');
    if(observation.sourceOwner.generation===undefined||observation.retainedCount!==10000||observation.loadedIds.length!==600||observation.activeRuntimeCount!==0||observation.controllerStreamTasks!==0)fail('unknown','start-source-proof');
    const startedAtMs=sample(),baseline=Object.fromEntries(fields.map(key=>[key,structuredClone(observation[key])]));
    const receipt={sessionId:randomUUID(),state:'started',...baseline,selection:observation.selection.selection,leaseId:lease.leaseId,sourceOwnerEpoch:lease.sourceOwnerEpoch,codeRevision:revision,loadedCount:600,loadedFirstId:observation.loadedIds[0],loadedLastId:observation.loadedIds.at(-1),startedAtMs,observedAtMs:startedAtMs,elapsedMs:0,durationMs};
    active={receipt,baseline,lease:structuredClone(lease)};
    expiry=schedule(maxElapsedMs+1,stop);
   }else{
    for(const field of fields)if(!same(active.baseline[field],observation[field]))fail('stale','baseline-'+field);
    if(revision!==active.receipt.codeRevision)fail('stale','code-revision-drift');
    const observedAtMs=sample(),elapsedMs=observedAtMs-active.receipt.startedAtMs;
    if(elapsedMs>maxElapsedMs)fail('closing','source-deadline');
    if(method==='idleEnd'&&elapsedMs<durationMs)fail('unavailable','end-before-deadline');
    active.receipt={...active.receipt,state:method==='idleEnd'?'ended':'observed',observedAtMs,elapsedMs};
    if(method==='idleEnd'&&expiry!==null){clearTimeout(expiry);expiry=null;}
   }
   return structuredClone(active.receipt);
  }catch(error){if(!['pending','stale','unavailable','closing'].includes(error?.code)){stop();throw Object.assign(Error('Owned idle source outcome is unknown.'),{code:'unknown',idleSourceReason:error?.idleSourceReason??'source-observation-unknown'});}throw error;}
  finally{busy=false;}
 }
 return Object.freeze({operation,stop});
}
