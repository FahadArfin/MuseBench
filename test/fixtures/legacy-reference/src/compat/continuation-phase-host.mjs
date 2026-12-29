// Source-only fixture coordinator. No registration, input, presentation or lease-release authority.
import {open,lstat,mkdir} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {performance} from 'node:perf_hooks';
import {createSourceTiming} from './continuation-source-timing.mjs';
import {validateFixtureProfile,validateFixtureSqliteFiles} from './rust-host.mjs';
import {validateMeasurementRunPlan} from './continuation-measurement-contract2.mjs';
import {CODE_SOURCE_POLICY,CODE_SOURCE_POLICY_SHA256,createCodeSourceSchedule} from './continuation-code-source-policy.mjs';

const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k));
const text=v=>typeof v==='string'&&v.length>0&&v.length<=160&&!/[\x00-\x1f\x7f]/.test(v);
const digest=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const finite=v=>typeof v==='number'&&Number.isFinite(v)&&v>=0;
const must=(ok,message)=>{if(!ok)throw Error(message);};
// Only fixed, source-owned failure labels may leave this fixture. Filesystem
// paths, provider output and arbitrary callback messages stay private.
const knownPhaseFailures=new Set([
 'Source body progress gap','Source chunk count mismatch','Actual canonical source prefix mismatch',
 'Source fixture policy changed','Immutable source receipt changed','Immutable UI request changed',
 'UI source receipt lineage','Invalid ended request','UI ended before source-local interval',
 'Incomplete source phase','Future UI request order','Invalid UI request fields or lineage',
]);
const scope='continuation-source-phase-v3';
const historyUnavailable=Object.freeze({status:'unavailable',reason:'task-specific-history-revision-unavailable'});
const defaultScheduler={every(ms,fn){const timer=setInterval(fn,ms);timer.unref();return timer;},cancel(timer){clearInterval(timer);}};
const uiKinds=['ui-ready','ui-started','ui-ended'];
const sourceKinds=new Set(['armed','active','guard','terminal','failure','source-closed','late-close-observation',...Array.from({length:12},(_,i)=>`checkpoint-${String(i).padStart(2,'0')}`)]);
// Pure metadata predicate; no filesystem or caller-supplied execution authority.
export function samePhaseFileIdentity(a,b){return typeof a?.ino==='bigint'&&a.ino>0n&&typeof b?.ino==='bigint'&&b.ino>0n&&a.ino===b.ino&&typeof a.dev==='bigint'&&a.dev>=0n&&typeof b.dev==='bigint'&&b.dev>=0n&&(a.dev===0n||b.dev===0n||a.dev===b.dev);}
function parseJson(bytes){let decoded;try{decoded=new TextDecoder('utf-8',{fatal:true}).decode(bytes);}catch{throw Error('Invalid phase JSON UTF-8');}return JSON.parse(decoded);}
async function inspect(file,{directory=false}={}){
 let current=path.parse(file).root;
 for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){
  current=path.join(current,part);const info=await lstat(current,{bigint:true});
  must(!info.isSymbolicLink(),'Linked phase file or directory');
  if(current===file){must(directory?info.isDirectory():info.isFile()&&info.nlink===1n,'Invalid single-link phase file');return info;}
  must(info.isDirectory(),'Invalid phase ancestor');
 }
 throw Error('Invalid phase path');
}
async function readBounded(file,limit){
 const named=await inspect(file),handle=await open(file,'r');
 try{const opened=await handle.stat({bigint:true});must(samePhaseFileIdentity(named,opened)&&opened.nlink===1n&&opened.size<=BigInt(limit),'Invalid bounded phase file');
  const bytes=Buffer.alloc(limit+1),{bytesRead}=await handle.read(bytes,0,bytes.length,0);
  const final=await handle.stat({bigint:true}),again=await inspect(file);
  must(bytesRead<=limit&&BigInt(bytesRead)===final.size&&samePhaseFileIdentity(opened,final)&&samePhaseFileIdentity(final,again)&&opened.size===final.size&&opened.mtimeNs===final.mtimeNs,'Changed bounded phase file');
  return bytes.subarray(0,bytesRead);
 }finally{await handle.close();}
}
async function optional(file,limit){try{return await readBounded(file,limit);}catch(error){if(error.code==='ENOENT')return null;throw error;}}
async function createImmutable(file,bytes,observe){
 observe('publish-directory');await inspect(path.dirname(file),{directory:true});observe('publish-open');const handle=await open(file,'wx');
 try{observe('publish-write');await handle.writeFile(bytes);observe('publish-sync');await handle.sync();observe('publish-stat');const opened=await handle.stat({bigint:true}),named=await inspect(file);must(opened.nlink===1n&&opened.size===BigInt(bytes.length)&&samePhaseFileIdentity(opened,named),'Changed immutable phase file');}
 finally{observe('publish-close');await handle.close();}
 observe('publish-reread');must((await readBounded(file,Math.max(bytes.length,1))).equals(bytes),'Changed immutable phase bytes');observe('publish-complete');
}

// The seams below are constructor-owned timers/clock/close observation, never wire requests.
// An observer reports the existing host's actual drain; this module never closes the controller.
export async function createContinuationPhaseHost({binding:input,fixture,controller,observeHostDrain,now=()=>performance.now(),automatic=true,scheduler=defaultScheduler,hooks={}}){
 const fields=['fixtureRoot','dataDir','planFile','planFileSha256','phaseId','sourceOwnerId','sourceGeneration','appOwnerId','appGeneration','appPid','appCreatedAt'];
 must(exact(input,fields),'Invalid source binding fields');
 const supplied=structuredClone(input);
 must(['phaseId','sourceOwnerId','sourceGeneration','appOwnerId','appGeneration'].every(k=>text(supplied[k]))&&digest(supplied.planFileSha256)&&Number.isSafeInteger(supplied.appPid)&&supplied.appPid>0&&typeof supplied.appCreatedAt==='string'&&/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(supplied.appCreatedAt)&&new Date(supplied.appCreatedAt).toISOString()===supplied.appCreatedAt,'Invalid source binding identity');
 must(typeof observeHostDrain==='function'&&typeof now==='function'&&typeof automatic==='boolean'&&typeof scheduler.every==='function'&&typeof scheduler.cancel==='function'&&exact(hooks,Object.hasOwn(hooks,'beforeMarker')?['beforeMarker']:[])&&(!hooks.beforeMarker||typeof hooks.beforeMarker==='function'),'Invalid private coordinator dependencies');
 const {fixtureRoot,dataDir}=await validateFixtureProfile(supplied);
 must(path.isAbsolute(supplied.planFile)&&path.resolve(supplied.planFile)===supplied.planFile&&path.dirname(supplied.planFile)===fixtureRoot,'Plan outside fixed fixture root');
 const planBytes=await readBounded(supplied.planFile,16384);must(hash(planBytes)===supplied.planFileSha256,'Source plan file hash');
 const plan=validateMeasurementRunPlan(parseJson(planBytes));
 must(plan.kind==='interactive'&&plan.profileId==='code-active120'&&[30000,120000].includes(plan.durationMs),'Source coordinator requires fixed interactive Code plan');
 must(plan.phaseSource?.owner==='guarded-code-source'&&plan.phaseSource.coordinator==='code-source-3c2'&&plan.phaseSource.sourceDurationMs===CODE_SOURCE_POLICY.sourceDurationByUiMs[plan.durationMs]&&same(plan.phaseSource.requiredSourceSlots,['ACTIVE','START','END','terminal']),'Source coordinator phase dispatch mismatch');
 const ownerFile=path.join(dataDir,'.rust-host-owner.json'),ownerBytes=await readBounded(ownerFile,4096),owner=parseJson(ownerBytes);
 must(owner.schemaVersion===1&&owner.pid===process.pid&&owner.dataDir===dataDir&&owner.generation===supplied.sourceGeneration&&typeof owner.capability==='string'&&owner.capability.length>=16,'Source owner identity mismatch');
 const verifyOwner=async()=>{must((await readBounded(ownerFile,4096)).equals(ownerBytes),'Source owner changed');await validateFixtureSqliteFiles(dataDir);};
 const sourceSchedule=createCodeSourceSchedule(parseJson(await readBounded(path.join(fixtureRoot,'corpus','streams.json'),2*1024*1024)));
 const d=fixture.diagnostics();must(d.sourcePhase?.policyId===CODE_SOURCE_POLICY.id&&d.sourcePhase.policySha256===CODE_SOURCE_POLICY_SHA256&&d.elapsedMs===0&&d.sourcePhase.emittedChunks.every(v=>v===0)&&typeof controller.readChatHistory==='function','Unbound source fixture');
 const binding={contractId:plan.contractId,contractSha256:plan.contractSha256,sourcePolicyId:CODE_SOURCE_POLICY.id,sourcePolicySha256:CODE_SOURCE_POLICY_SHA256,sessionId:plan.sessionId,target:plan.target,phaseId:supplied.phaseId,planSha256:hash(JSON.stringify(plan)),planFileSha256:supplied.planFileSha256,sourceOwnerId:supplied.sourceOwnerId,sourceGeneration:supplied.sourceGeneration,sourcePid:process.pid,appOwnerId:supplied.appOwnerId,appGeneration:supplied.appGeneration,appPid:supplied.appPid,appCreatedAt:supplied.appCreatedAt};
 const directory=path.join(dataDir,'continuation-phase-v3');await inspect(dataDir,{directory:true});await mkdir(directory);await inspect(directory,{directory:true});
 const duration=plan.durationMs,sourceDuration=CODE_SOURCE_POLICY.sourceDurationByUiMs[duration];
 let previousClock=null,status='arming',failure=null,failureContext=null,failureAttempted=false,origin=null,armedAt=null,lastAdvance=null,inFlight=null,pending=null,sequence=0,previousHash=null,uiSequence=0,uiHash=null,checkpoints=0,guard=false,ended=null,samples=0,active=false,activeAt=null,lateRecorded=false,observationDigest=hash('continuation-source-phase-v3'),lastObservationAtMs=null;
 const timing=createSourceTiming();let timingStage='arming';
 // Additional clock reads are diagnostic only: they never update the deadline
 // clock, admit work, or turn a failed clock observation into success.
 const publicationTiming=observer=>stage=>{timingStage=stage;try{timing.observe(stage,now(),observer);}catch{/* Diagnostics cannot alter the owned publication outcome. */}};
 const published=new Map(),attempted=new Set(),requests=new Map(),timers=[];
 const closeState={state:'open',originMs:null,leaseRelease:'pending',operationId:null};
 let resolveClose,closeResolved=false;
 const closeResult=new Promise(resolve=>{resolveClose=resolve;});
 const streams=sourceSchedule.map((stream,i)=>({taskId:CODE_SOURCE_POLICY.streamIds[i],bodyId:'runtime:stream-chat-'+i,chunks:0,firstPayloadAtMs:null,lastPayloadAtMs:null,maxGapMs:0,textSha256:null,utf8Bytes:0,recordRevision:null}));
 function invalidClock(reason){fail(reason,previousClock);closeState.state='unknown';cancelTimers();settleClose();throw Error(reason);}
 function clock(){let value;try{value=now();}catch{invalidClock('source clock unavailable');}if(!finite(value)||(previousClock!==null&&value<previousClock))invalidClock('nonmonotonic source clock');previousClock=value;return value;}
 const elapsed=at=>origin===null?null:at-origin;
 function cancelTimers(){for(const token of timers.splice(0))scheduler.cancel(token);}
 function beginClose(at){if(closeState.originMs===null){closeState.originMs=at;closeState.state='pending';}return closeState.originMs;}
 function fail(reason,at){if(!failure){failure=reason;failureContext=structuredClone(pending);timing.fail(at,lastAdvance,origin);}status='failed';beginClose(at);}
 function settleClose(){
  if(closeResolved||!['confirmed','unknown'].includes(closeState.state)||closeState.state==='confirmed'&&(inFlight!==null||pending!==null))return;
  closeResolved=true;
  resolveClose(Object.freeze({status:closeState.state,sourceOwner:Object.freeze({id:binding.sourceOwnerId,generation:binding.sourceGeneration,pid:binding.sourcePid}),operationJoin:inFlight!==null||pending!==null?'pending':'settled',leaseRelease:'pending',closeOriginMs:closeState.originMs,failure}));
 }
 function deadlines(at){
  if(closeState.state==='pending'&&at-closeState.originMs>=5000){fail('source close deadline',at);closeState.state='unknown';cancelTimers();settleClose();}
  if(status==='failed'||status==='complete'||status==='stopped')return;
  if(origin===null){if(armedAt!==null&&at-armedAt>60000)fail('readiness deadline',at);return;}
  if(lastAdvance!==null&&at-lastAdvance>250){fail('source cadence gap',at);return;}
  if(uiSequence<2&&at-origin>2000){fail('UI started deadline',at);return;}
  if(uiSequence<3&&at-origin>duration+3000)fail('UI ended deadline',at);
 }
 function sample(stage=timingStage,observer='source'){timingStage=stage;const at=clock();timing.observe(stage,at,observer);deadlines(at);return at;}
 function running(){must(status!=='failed'&&status!=='stopped'&&closeState.state==='open',failure??'Source phase stopped');}
 function snapshot(){return structuredClone({binding,status,failure,failureContext,sourceOriginMs:origin,sourceElapsedMs:origin===null?null:previousClock-origin,sourceRecords:sequence,sourceRecordAttempts:attempted.size,uiRecords:uiSequence,samples,checkpoints,streams,observationDigest,lastObservationAtMs,close:closeState,pending,runtimeAcceptance:false,presentationVerified:false,fixedHistoryBinding:historyUnavailable});}
 async function operation(name,fn){const parent=pending,parentStage=timingStage;pending={operation:name,startedAtMs:sample(name.startsWith('publish:')?'publish-source':name==='arm-source'?'arming':'advance-source')};try{return await fn();}finally{sample();pending=parent;timingStage=parentStage;}}
 async function publish(kind,payload,{closing=false,observation=false}={}){
  must(sourceKinds.has(kind)&&!attempted.has(kind)&&attempted.size<19,'Invalid or repeated source slot');
  attempted.add(kind);
  await verifyOwner();const at=sample();
  if(!observation){if(closing)must(closeState.state==='pending','Source close deadline');else running();}
  const record={schemaVersion:1,scope,kind,binding,sequence:sequence+1,predecessorSha256:previousHash,sourceElapsedMs:elapsed(at),payload};
  const bytes=Buffer.from(JSON.stringify(record)+'\n');must(bytes.length<=16384,'Source receipt byte bound');const file=path.join(directory,kind+'.json');
  await operation('publish:'+kind,async()=>{
   await createImmutable(file,bytes,publicationTiming('data'));sample();await hooks.beforeMarker?.(kind);await verifyOwner();sample();
   if(!observation){if(closing)must(closeState.state==='pending','Source close deadline');else running();}
   await createImmutable(file+'.ready',Buffer.alloc(0),publicationTiming('marker'));sample();
   if(!observation){if(closing)must(closeState.state==='pending','Source close deadline');else running();}
  });
  const recordHash=hash(bytes);sequence++;previousHash=recordHash;published.set(kind,{hash:recordHash,bytes});return recordHash;
 }
 async function readRequest(kind){
  const file=path.join(directory,kind+'.json'),marker=await optional(file+'.ready',0);
  if(marker===null){must(!requests.has(kind),'Immutable UI request marker missing');return null;}
  const bytes=await optional(file,16384);must(bytes!==null,'Ready request missing file');return{bytes,hash:hash(bytes),value:parseJson(bytes)};
 }
 async function admitRequests(){
  for(let i=0;i<uiKinds.length;i++){
   const kind=uiKinds[i],request=await readRequest(kind);sample();if(!request)continue;
   if(requests.has(kind)){must(request.bytes.equals(requests.get(kind).bytes),'Immutable UI request changed');continue;}
   must(i===uiSequence,'Future UI request order');const v=request.value;
   must(exact(v,['schemaVersion','scope','kind','binding','sequence','predecessorSha256','sourceReceiptSha256','payload'])&&v.schemaVersion===1&&v.scope===scope&&v.kind===kind&&exact(v.binding,Object.keys(binding))&&Object.keys(binding).every(key=>v.binding[key]===binding[key])&&v.sequence===i+1&&v.predecessorSha256===uiHash,'Invalid UI request fields or lineage');
   must(v.sourceReceiptSha256===published.get(i===0?'armed':'active')?.hash,'UI source receipt lineage');
   if(i===0)must(exact(v.payload,['readinessReceiptSha256'])&&digest(v.payload.readinessReceiptSha256),'Invalid ready request');
   if(i===1)must(exact(v.payload,['phaseStartReceiptSha256','uiElapsedMs'])&&digest(v.payload.phaseStartReceiptSha256)&&v.payload.uiElapsedMs===0,'Invalid started request');
   if(i===2)must(exact(v.payload,['phaseEndReceiptSha256','uiElapsedMs'])&&digest(v.payload.phaseEndReceiptSha256)&&finite(v.payload.uiElapsedMs)&&v.payload.uiElapsedMs>=duration&&v.payload.uiElapsedMs<=duration+5000,'Invalid ended request');
   if(i===2)must(activeAt!==null&&sample()-activeAt>=duration,'UI ended before source-local interval');
   running();requests.set(kind,request);uiSequence++;uiHash=request.hash;
   if(i===0){origin=sample();lastAdvance=origin;status='released';}
   if(i===2)ended=request.hash;
  }
 }
 function observe(cursor){
  const observation=fixture.benchmarkObservation(),diagnostics=fixture.diagnostics();
  const at=sample();running();
  must(diagnostics.providerRequests===0&&diagnostics.sourcePhase?.policySha256===CODE_SOURCE_POLICY_SHA256,'Source fixture policy changed');
  for(let i=0;i<4;i++){
   const events=sourceSchedule[i].events.filter(event=>event.atMs<=cursor),count=events.length,row=observation.streams.find(v=>v.taskId===streams[i].taskId),previous=streams[i];
   const expected='Synthetic stream '+i+'\n'+events.map(event=>event.text).join('');
   must(diagnostics.sourcePhase.emittedChunks[i]===count,'Source chunk count mismatch');
   if(count===0)continue;
   must(row&&row.bodyId===previous.bodyId&&row.textSha256===hash(expected)&&row.utf8Bytes===Buffer.byteLength(expected)&&digest(row.recordRevision),'Actual canonical source prefix mismatch');
   if(count>previous.chunks){const gap=previous.lastPayloadAtMs===null?at-origin:at-origin-previous.lastPayloadAtMs;must(gap<=250,'Source body progress gap');previous.maxGapMs=Math.max(previous.maxGapMs,gap);previous.firstPayloadAtMs??=at-origin;previous.lastPayloadAtMs=at-origin;}
   Object.assign(previous,{chunks:count,textSha256:row.textSha256,utf8Bytes:row.utf8Bytes,recordRevision:row.recordRevision});
  }
  samples++;lastObservationAtMs=at-origin;
  observationDigest=hash(JSON.stringify({predecessorSha256:observationDigest,cursorMs:cursor,observedAtMs:lastObservationAtMs,streams}));
  return at;
 }
 const summary=()=>streams.map(row=>({...row}));
 async function drain(){
  const at=sample();if(closeState.state==='open'||closeState.state==='confirmed')return;
  const result=observeHostDrain();must(result&&!(result instanceof Promise)&&['pending','confirmed','unknown'].includes(result.state)&&text(result.operationId)&&exact(result,result.state==='confirmed'?['state','operationId','receiptSha256']:['state','operationId'])&&(result.state!=='confirmed'||digest(result.receiptSha256)),'Invalid private host drain observation');
  must(closeState.operationId===null||closeState.operationId===result.operationId,'Changed host drain operation');closeState.operationId=result.operationId;
  if(result.state==='unknown'){fail('source drain unknown',at);closeState.state='unknown';cancelTimers();settleClose();}
  if(result.state!=='confirmed')return;
  if(closeState.state==='unknown'){
   if(!lateRecorded){lateRecorded=true;await publish('late-close-observation',{sourceDrain:'observed-late',hostDrainReceiptSha256:result.receiptSha256,operationId:result.operationId,leaseRelease:'pending',closeOriginMs:closeState.originMs,observedAtMs:at},{observation:true});}return;
  }
  try{await publish('source-closed',{sourceDrain:'confirmed',hostDrainReceiptSha256:result.receiptSha256,operationId:result.operationId,leaseRelease:'pending',closeOriginMs:closeState.originMs,observedAtMs:at},{closing:true});}
  catch(error){closeState.state='unknown';cancelTimers();throw error;}
  sample();if(closeState.state==='pending'){closeState.state='confirmed';cancelTimers();}
 }
 async function body(){
  const hadFailure=!!failure;sample('verify-owner','tick');if(!hadFailure&&failure)throw Error(failure);await verifyOwner();sample('verify-receipts');
  // Every prior receipt and marker must still match on every tick. Verify four
  // file pairs at a time so growing checkpoint history does not serialize
  // dozens of independent, fully guarded Windows filesystem reads.
  const records=[...published];
  for(let start=0;start<records.length;start+=4){
   const checks=await Promise.allSettled(records.slice(start,start+4).map(async ([kind,record])=>{
    const file=path.join(directory,kind+'.json');
    must((await readBounded(file,16384)).equals(record.bytes)&&(await readBounded(file+'.ready',0)).length===0,'Immutable source receipt changed');
   }));
   for(const check of checks)if(check.status==='rejected')throw check.reason;
   sample();
  }
  if(closeState.state!=='open'){timingStage='drain';await drain();return;}
  if(status==='arming'||!published.has('armed'))return;
  running();timingStage='read-ui';await admitRequests();running();if(origin===null)return;
  const before=sample(),cursor=Math.min(before-origin,sourceDuration);running();
  if(lastAdvance===null||cursor>fixture.diagnostics().elapsedMs||samples===0){
   await operation('advance-source',()=>fixture.advanceSourcePhase(cursor));sample();running();timingStage='observe-source';lastAdvance=observe(cursor);
  }
  if(!active&&streams.every(row=>row.chunks>0)){
   await publish('active',{readyRequestSha256:requests.get('ui-ready').hash,firstPayloadAtMs:streams.map(row=>row.firstPayloadAtMs),streams:summary(),fixedHistoryBinding:historyUnavailable});activeAt=sample();running();active=true;status='active';
  }
  while(checkpoints<duration/10000&&cursor>=(checkpoints+1)*10000){
   const index=checkpoints;await publish(`checkpoint-${String(index).padStart(2,'0')}`,{index,startMs:index*10000,endMs:(index+1)*10000,observedThroughMs:cursor,cumulativeSamples:samples,observationDigest,lastObservationAtMs,streams:summary(),fixedHistoryBinding:historyUnavailable});checkpoints++;
  }
  if(!guard&&cursor===sourceDuration){await publish('guard',{startMs:duration,endMs:sourceDuration,observedThroughMs:cursor,cumulativeSamples:samples,observationDigest,lastObservationAtMs,streams:summary()});guard=true;}
  if(cursor===sourceDuration){
   must(ended&&active&&checkpoints===duration/10000,'Incomplete source phase');
   await publish('terminal',{status:'source-complete',endedRequestSha256:ended,checkpoints,samples,observationDigest,lastObservationAtMs,streams:summary(),fixedHistoryBinding:historyUnavailable,sourceDrain:'pending',leaseRelease:'pending',runtimeAcceptance:false,presentationVerified:false});
   status='complete';beginClose(sample());
  }
 }
 async function recordFailure(){if(failure&&!failureAttempted){failureAttempted=true;try{await publish('failure',{reason:failure,pending:failureContext,runtimeAcceptance:false},{observation:true});}catch{/* Preserve immutable incomplete bytes; no overwrite or inferred publication. */}}}
 function tick(){
  if(inFlight)return inFlight;
  inFlight=(async()=>{pending={operation:'poll-source',startedAtMs:previousClock};try{await body();if(failure)await recordFailure();}catch(error){let at=previousClock;try{at=clock();}catch{}fail(failure??(knownPhaseFailures.has(error?.message)?error.message:'source operation rejected'),at);await recordFailure();throw error;}finally{pending=null;inFlight=null;timingStage='between-ticks';settleClose();}})();return inFlight;
 }
 function stop(){let at;try{at=sample();}catch{at=previousClock;fail('source clock rejected',at);}beginClose(at);if(!['failed','complete'].includes(status))status='stopped';return snapshot();}
 function close(){stop();settleClose();return closeResult;}
 function watchdog(){try{sample(timingStage,'watchdog');}catch{fail('source clock rejected',previousClock);}/* No parallel I/O; the queued tick retains the in-flight owner. */}
 armedAt=clock();
 // Start the independent deadline observer before any arming/publication promise.
 // The progress callback cannot admit UI requests until ARMED is fully published.
 if(automatic){timers.push(scheduler.every(100,()=>{if(status!=='arming'&&published.has('armed'))void tick().catch(()=>{});}),scheduler.every(25,watchdog));}
 try{await verifyOwner();await operation('arm-source',()=>fixture.armSourcePhase());sample();running();status='armed';await publish('armed',{streamTaskIds:[...CODE_SOURCE_POLICY.streamIds],emittedChunks:[0,0,0,0],fixedHistoryBinding:historyUnavailable,runtimeAcceptance:false});}
 catch(error){fail('source arm rejected',previousClock);cancelTimers();throw error;}
 return Object.freeze({tick,stop,close,snapshot,timingSnapshot:()=>timing.snapshot(),publicationSnapshot:()=>({status,failure,activeReceiptSha256:published.get('active')?.hash??null})});
}
