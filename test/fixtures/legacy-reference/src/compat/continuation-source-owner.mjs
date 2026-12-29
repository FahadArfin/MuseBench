// Private source cleanup composition only. No registration or outer lease authority.
import {createHash,randomUUID} from 'node:crypto';
import {performance} from 'node:perf_hooks';
import {createContinuationPhaseHost} from './continuation-phase-host.mjs';
import {validateMeasurementRunPlan} from './continuation-measurement-contract2.mjs';

const hash=value=>createHash('sha256').update(value).digest('hex');
const finite=value=>typeof value==='number'&&Number.isFinite(value)&&value>=0;
const exact=(value,keys)=>value!==null&&typeof value==='object'&&[Object.prototype,null].includes(Object.getPrototypeOf(value))&&Reflect.ownKeys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key)&&Object.hasOwn(Object.getOwnPropertyDescriptor(value,key),'value'));
const must=(ok,message)=>{if(!ok)throw Error(message);};
const freeze=value=>{if(value&&typeof value==='object'){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;};
const defaultScheduler={every(ms,fn){const timer=setInterval(fn,ms);timer.unref();return timer;},cancel:clearInterval};
const unavailable=Object.freeze({status:'unavailable',reason:'task-specific-history-revision-unavailable'});
const bindingFields=['fixtureRoot','dataDir','planFile','planFileSha256','phaseId','sourceOwnerId','sourceGeneration','appOwnerId','appGeneration','appPid','appCreatedAt'];
const label=value=>typeof value==='string'&&Buffer.byteLength(value)<=160&&value.length>0&&!/[\x00-\x1f\x7f]/.test(value);

function validateOptions(options,expectedTarget='native') {
 must(exact(options,Object.hasOwn(options??{},'onFence')?['binding','fixture','controller','drainSource','onFence']:['binding','fixture','controller','drainSource'])&&(!Object.hasOwn(options,'onFence')||typeof options.onFence==='function'),'Invalid private source owner fields');
 const {binding,fixture,controller,drainSource}=options;
 must(exact(binding,['scope','kind','plan','planSha256','planFileSha256','coordinatorBinding','runtimeAdmission','leaseWitnessAvailable','applicationIdentityVerified','historyBindingAvailable'])&&binding.scope==='private-source-binding-consistency-only'&&binding.kind==='guarded-code-source'&&['runtimeAdmission','leaseWitnessAvailable','applicationIdentityVerified','historyBindingAvailable'].every(key=>binding[key]===false),'Invalid guarded source binding');
 const plan=validateMeasurementRunPlan(binding.plan);
 must(plan.target===expectedTarget&&plan.kind==='interactive'&&plan.profileId==='code-active120'&&plan.phaseSource.coordinator==='code-source-3c2'&&binding.planSha256===hash(JSON.stringify(plan)),'Invalid guarded source plan');
 const identity=binding.coordinatorBinding;
 must(exact(identity,bindingFields)&&['phaseId','sourceOwnerId','sourceGeneration','appOwnerId','appGeneration'].every(key=>label(identity[key]))&&typeof binding.planFileSha256==='string'&&/^[a-f0-9]{64}$/.test(binding.planFileSha256)&&identity.planFileSha256===binding.planFileSha256&&['fixtureRoot','dataDir','planFile'].every(key=>typeof identity[key]==='string'&&identity[key].length<=32768)&&Number.isSafeInteger(identity.appPid)&&identity.appPid>0&&typeof identity.appCreatedAt==='string'&&/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(identity.appCreatedAt)&&new Date(identity.appCreatedAt).toISOString()===identity.appCreatedAt,'Invalid source owner identity consistency');
 must(fixture&&typeof fixture.diagnostics==='function'&&controller&&typeof controller==='object'&&typeof drainSource==='function','Invalid private source dependencies');
 return structuredClone(identity);
}
function drainValue(value){
 if(exact(value,['kind','persistence'])&&value.kind==='adapter'&&exact(value.persistence,['persistenceDrained','termination'])&&value.persistence.persistenceDrained===true&&value.persistence.termination==='owner-must-confirm')return{kind:'adapter',persistence:{persistenceDrained:true,termination:'owner-must-confirm'}};
 if(exact(value,['kind','controllerClosed'])&&value.kind==='startup-controller'&&value.controllerClosed===true)return{kind:'startup-controller',controllerClosed:true};
 throw Error('Invalid private source drain receipt');
}

export function createContinuationSourceOwner(options){
 return createOwner(options,{now:()=>performance.now(),scheduler:defaultScheduler,createCoordinator:createContinuationPhaseHost});
}

// Electron fixture route is in-process and only accepts its exact current owner.
export function createElectronContinuationSourceOwner(options){
 const b=options?.binding?.coordinatorBinding;
 if(options?.binding?.plan?.target!=='electron'||b?.appPid!==process.pid)throw Error('Invalid Electron source owner');
 return createOwner(options,{now:()=>performance.now(),scheduler:defaultScheduler,createCoordinator:createContinuationPhaseHost},'electron');
}

// Explicit deterministic test seam; never selected by a plan, CLI, request or host route.
// Injected coordinator tests provide no evidence of actual arming/publication or OS identity.
export function createContinuationSourceOwnerForTest(options,seams){
 must(exact(seams,Object.hasOwn(seams??{},'createCoordinator')?['now','scheduler','createCoordinator']:['now','scheduler']),'Invalid test-owned source seams');
 return createOwner(options,{...seams,createCoordinator:seams.createCoordinator??createContinuationPhaseHost});
}

function createOwner(options,{now,scheduler,createCoordinator},expectedTarget='native'){
 const identity=validateOptions(options,expectedTarget),{fixture,controller,drainSource}=options;
 must(typeof now==='function'&&typeof scheduler?.every==='function'&&typeof scheduler.cancel==='function'&&typeof createCoordinator==='function','Invalid private source owner dependencies');
 const sourceOwner=freeze({id:identity.sourceOwnerId,generation:identity.sourceGeneration,pid:process.pid});
 const operationId='source-drain-'+randomUUID();
 let coordinator=null,constructionState='pending',coordinatorStop=false,coordinatorResult=null,coordinatorClose=null;
 let closing=false,fenced=false,origin=null,previousClock=null,failure=null,unknown=false,result=null,observer={state:'pending',operationId};
 let pending='construction',hostDrain=null,drainState='not-started',joinState='pending',started=false,timer=null;
 let resolveClose,resolveJoin;
 const closePromise=new Promise(resolve=>{resolveClose=resolve;});
 const joinPromise=new Promise(resolve=>{resolveJoin=resolve;});
 const fail=reason=>{failure??=reason;};
 function cancelTimer(){if(timer!==null){const retained=timer;timer=null;try{scheduler.cancel(retained);}catch{fail('owner-timer-cancel-rejected');unknown=true;}}}
 function finishResult(status){
  if(result)return;
  cancelTimer();
  result=freeze({status:unknown?'unknown':status,sourceOwner,operationJoin:joinState,leaseRelease:'pending',closeOriginMs:origin,operationId,failure,runtimeAdmission:false});
  resolveClose(result);
 }
 function sample(){
  let at;try{at=now();}catch{fail('owner-clock-unavailable');unknown=true;return null;}
  if(!finite(at)||(previousClock!==null&&at<previousClock)){fail('owner-clock-invalid');unknown=true;return null;}
  previousClock=at;
  if(closing&&origin!==null&&at-origin>=5000){fail('owner-close-deadline');unknown=true;}
  return at;
 }
 function inspectCoordinator(){
  if(!coordinator)return null;
  try{return coordinator.snapshot();}catch{fail('coordinator-snapshot-rejected');unknown=true;return null;}
 }
 function retainOrigin(at,snapshot){
  const supplied=snapshot?.close?.originMs;
  if(supplied!==null&&supplied!==undefined){
   if(!finite(supplied)||(at!==null&&supplied>at)){fail('coordinator-close-origin-invalid');unknown=true;}
   else origin=origin===null?supplied:Math.min(origin,supplied);
  }
  if(origin===null)origin=at??previousClock;
 }
 function observeResult(value){
  const valid=value&&['confirmed','unknown'].includes(value.status)&&value.sourceOwner?.id===sourceOwner.id&&value.sourceOwner?.generation===sourceOwner.generation&&value.sourceOwner?.pid===sourceOwner.pid&&value.leaseRelease==='pending'&&['pending','settled'].includes(value.operationJoin);
  if(!valid){fail('coordinator-close-result-invalid');unknown=true;}
  else{coordinatorResult=value;if(value.failure)fail('coordinator-failed');if(value.status==='unknown')unknown=true;}
  if(unknown)finishResult('unknown');
 }
 function fenceCoordinator(){
  if(!coordinator||coordinatorStop)return;
  coordinatorStop=true;
  try{coordinator.stop();}catch{fail('coordinator-stop-rejected');unknown=true;}
  try{
   coordinatorClose=coordinator.close();
   Promise.resolve(coordinatorClose).then(observeResult,()=>{fail('coordinator-close-rejected');unknown=true;finishResult('unknown');});
  }catch{fail('coordinator-close-rejected');unknown=true;}
 }
 function beginClose(){
  if(joinState==='settled')return;
  if(!fenced){fenced=true;try{options.onFence?.();}catch{fail('source-fence-rejected');unknown=true;}}
  const at=sample(),state=inspectCoordinator();
  closing=true;retainOrigin(at,state);
  if(state?.failure||state?.status==='failed')fail('coordinator-failed');
  if(state?.close?.state==='unknown')unknown=true;
  fenceCoordinator();
  // An earlier coordinator origin is authoritative in this same local clock domain.
  sample();
  if(unknown)finishResult('unknown');
  if(!started){started=true;void orchestrate();}
 }
 function poll(){
  sample();const state=inspectCoordinator();
  if(unknown||closing||state&&(['complete','failed','stopped'].includes(state.status)||state.close?.state!=='open'))beginClose();
 }
 function afterAwait(){sample();if(unknown)finishResult('unknown');}
 async function orchestration(){
  try{await ready;}catch{/* Real construction failure is retained by ready and the closed reason. */}
  afterAwait();fenceCoordinator();
  if(coordinator){
   pending='pre-stop-tick';
   try{await coordinator.tick();}catch{fail('pre-stop-tick-rejected');}
   afterAwait();
  }
  pending='source-drain';drainState='pending';
  try{
   const actual=await drainSource();afterAwait();
   const drain=drainValue(actual);
   must(fixture.diagnostics()?.sourcePhase?.status==='closed','Source fixture close not observed');
   const record={schemaVersion:1,scope:'continuation-source-host-drain',sourceOwner,phaseId:identity.phaseId,operationId,drain,fixtureClosed:true,leaseRelease:'pending'};
   const canonicalJson=JSON.stringify(record);must(Buffer.byteLength(canonicalJson)<=2048,'Source drain evidence byte bound');
   hostDrain=freeze({record,canonicalJson,sha256:hash(canonicalJson)});drainState='confirmed';
   observer={state:'confirmed',operationId,receiptSha256:hostDrain.sha256};
  }catch{fail('source-drain-rejected');drainState='unknown';observer={state:'unknown',operationId};unknown=true;}
  afterAwait();
  if(coordinator){
   // Required continuation: join any timer-owned tick, or start exactly one closing tick.
   // This is actual publication I/O, including the immutable zero-byte ready marker.
   pending='final-drain-tick';
   try{await coordinator.tick();}catch{fail('final-tick-rejected');unknown=true;}
   afterAwait();
   let state=inspectCoordinator();
   // A timer-owned tick may have read the pending observer before drain settled.
   // Join it first, then allow one fresh drain-only tick within the SAME deadline.
   // This is a fixed continuation, not a retry loop or new close budget.
   if(!unknown&&observer.state==='confirmed'&&state?.close?.state==='pending'){
    pending='fresh-final-drain-tick';
    try{await coordinator.tick();}catch{fail('final-tick-rejected');unknown=true;}
    afterAwait();state=inspectCoordinator();
   }
   if(state?.failure)fail('coordinator-failed');
   if(state?.close?.state!=='confirmed'||state.pending!==null||!coordinatorResult||coordinatorResult.status!=='confirmed'||coordinatorResult.operationJoin!=='settled')unknown=true;
  }else unknown=true; // No manufactured source-closed publication after constructor failure.
 }
 async function orchestrate(){
  try{await orchestration();}catch{fail('owner-orchestration-rejected');unknown=true;}
  finally{pending=null;joinState='settled';cancelTimer();finishResult(unknown?'unknown':'confirmed');resolveJoin(snapshot());}
 }
 function snapshot(){return structuredClone({scope:'private-source-owner',sourceTiming:coordinator?.timingSnapshot?.()??null,phasePublication:coordinator?.publicationSnapshot?.()??null,sourceOwner,phaseId:identity.phaseId,operationId,constructionState,closing,closeOriginMs:origin,status:result?.status??(closing?'pending':'open'),failure,operationJoin:joinState,pending,drainState,hostDrain,leaseRelease:'pending',runtimeAdmission:false,leaseWitnessAvailable:false,applicationIdentityVerified:false,fixedHistoryBinding:unavailable});}
 function stop(){beginClose();return snapshot();}
 function close(){beginClose();return closePromise;}

 // Retain construction before invoking any supplied test seam. Public handle exists even if
 // the actual arm/write never settles. There is no fictional cancellation of that Promise.
 const ready=Promise.resolve().then(()=>createCoordinator({binding:identity,fixture,controller,observeHostDrain:()=>({...observer}),now,scheduler,automatic:true})).then(value=>{
  must(value&&['stop','close','tick','snapshot'].every(key=>typeof value[key]==='function'),'Invalid private coordinator handle');
  coordinator=value;constructionState='settled';pending=null;
  if(closing)fenceCoordinator();else poll();
 }).catch(error=>{constructionState='rejected';fail('construction-rejected');beginClose();throw error;});
 // Keep ready rejectable for the owning caller without an unhandled rejection when it closes first.
 void ready.catch(()=>{});
 sample();
 try{timer=scheduler.every(25,poll);}catch{fail('owner-timer-unavailable');unknown=true;}
 if(unknown)beginClose();
 return Object.freeze({ready,stop,close,join:()=>joinPromise,snapshot});
}
