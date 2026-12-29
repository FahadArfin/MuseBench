// Source endpoint remains unregistered until a separately reviewed pilot owner exists.
import {randomUUID} from 'node:crypto';
import {validateHistoryRevisionRequest,validateHistoryRevisionResponse,validateHistoryRevisionEvent} from '../shared/native-history-revision-protocol.mjs';
const failure=code=>Object.assign(Error('Qualified history endpoint is unavailable.'),{code});
const unavailable=()=>{throw failure('unavailable');};
export const createHistoryRevisionEndpoint=unavailable;
const freeze=value=>{if(value&&typeof value==='object'){for(const item of Object.values(value))freeze(item);Object.freeze(value);}return value;};
const same=(a,b)=>a?.status==='current'&&b?.status==='current'&&['storeGeneration','taskId','taskRevision','databaseEpoch'].every(key=>a[key]===b[key]);
const MAX=18446744073709551615n;

// Lexical constructor only. The production module exports no factory that can
// accept controller, owner, publisher or transport callbacks. Fixture loader
// exposes this binding only in a controlled test process.
export function createPrivateHistoryRevisionEndpoint({controller,generation,owner,send,codeRevision,idleSource,canSendEvent=()=>false}){
 let state='unattempted',lease=null,reader=null,closing=false,closePromise=null,serial=0n,lastAck=null,failed=false,inFlightEvent=null,pendingCause=null,inFlightSentAt=null,retryPending=null;
 let retainedCleanup=false,peerClosing=false,lastIdleSerial=null;
 const seen=new Set(),slots=new Map(),pending=new Set(),outputs=new Set();let wake=()=>{};
 const pulse=()=>{const previous=wake;wake=()=>{};previous();};
 const stop=()=>{if(closing)throw failure('closing');};
 const current=async token=>{stop();owner.assert(token);await owner.revalidate();stop();owner.assert(token);};
 const reserve=()=>{if(slots.size>=64)throw failure('capacity');if(serial===MAX){state='unavailable';throw failure('capacity');}const id=String(++serial);slots.set(id,'reserved');return id;};
 const cancel=id=>{if(slots.get(id)==='reserved'){slots.delete(id);pulse();}};
 const reserveOutput=()=>{if(outputs.size>=64)throw failure('capacity');const ticket=Object.freeze({});outputs.add(ticket);return ticket;};
 const cancelOutput=ticket=>{if(outputs.delete(ticket))pulse();};
 function output(frame,id,ticket,onSettled=()=>{}){
  let settled=false,returned=false,early;
  const finish=ok=>{if(settled)return;settled=true;outputs.delete(ticket);if(ok!==true)failed=true;if(id){if(ok===true)slots.set(id,'sent');else slots.delete(id);}pulse();onSettled(ok===true);};
  const settle=ok=>{if(!returned){if(early===undefined)early=ok===true;return;}finish(ok===true);};
  try{const accepted=send(frame,settle);returned=true;if(accepted!==true){finish(false);throw failure('unknown');}if(early!==undefined)finish(early);}catch(error){returned=true;finish(false);throw error;}
 }
 const base=req=>({protocol:2,generation,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.response',domain:'code-history',requestId:req.requestId,method:req.method,...(req.method==='bind'?{}:{leaseId:req.leaseId})});
 function response(req,result,context){const value={...base(req),result};validateHistoryRevisionResponse(value,req,context);return value;}
 const observations=()=>{const state=controller.getState();return lease.targets.map(target=>{if(!state.projects.some(project=>project.id===target.projectId)||!state.tasks.some(task=>task.id===target.taskId&&task.projectId===target.projectId))throw failure('stale');return{target,historyRevision:controller.readChatHistoryRevision(target.taskId)};});};
 function assertSame(before,after){if(!same(before,after))throw failure(after?.status==='pending'?'pending':after?.status==='unknown'?'unknown':'stale');}
 async function work(req,context,token){
  if(req.method==='ack'){
   if(retainedCleanup){await owner.revalidateDrain();owner.assertDrain(token);}
   if(retainedCleanup&&failed)throw failure('unknown');
   const id=req.params.sourceSerial;
   if(slots.get(id)!=='sent'&&lastAck!==id)throw failure('stale');
   const ticket=reserveOutput();
   try{
    const frame=response(req,{acknowledgedSourceSerial:id},context);
    if(slots.get(id)==='sent'){slots.delete(id);lastAck=id;if(inFlightEvent===id){inFlightEvent=null;inFlightSentAt=null;}pulse();}
    output(frame,null,ticket);if(!closing&&!inFlightEvent&&pendingCause){const next=pendingCause;pendingCause=null;try{owner.assert(token);if(next.atSerial===serial&&JSON.stringify(observations())===JSON.stringify(next.observations))publishCause(next.cause,next.observations);}catch{/* Changed or unknown source drops the old cause. */}}return;
   }catch(error){cancelOutput(ticket);throw error;}
  }
  if(failed)throw failure('unavailable');
  const ticket=reserveOutput();let id,enqueued=false;
  try{
   // A source observation serial denotes emission order. Revalidation can
   // yield while a real invalidation is published, so reserve only after it.
   await current(token);if(!['idleStart','idleObserve','idleEnd'].includes(req.method))id=reserve();let frame;
   if(req.method==='bind'){
    const targets=freeze(structuredClone(req.params.targets));const initial=targets.map(target=>controller.readChatHistoryRevision(target.taskId));
    if(initial.some(item=>item.storeGeneration!==initial[0].storeGeneration))throw failure('stale');
    const candidate=freeze({leaseId:randomUUID(),sourceOwnerEpoch:randomUUID(),storeGeneration:initial[0].storeGeneration,targets});
    const instance=controller.createQualifiedHistoryReader({generation,lease:candidate});
    if(closing){instance.close();throw failure('closing');}lease=candidate;reader=instance;
    const values=observations();frame=response(req,{lease,sourceSerial:id,observations:values},context);state='bound';
   }else if(req.method==='observe'){
    const values=observations(),revision=req.params.codeWatermark===true?codeRevision():null;frame=response(req,{sourceSerial:id,observations:values,...(revision===null?{}:{codeRevision:revision})},context);
   }else if(['idleStart','idleObserve','idleEnd'].includes(req.method)){
    if(!idleSource||lastIdleSerial&&slots.has(lastIdleSerial))throw failure('unavailable');
    const idle=await idleSource.operation(req.method,{lease,params:req.params,codeRevision});
    id=reserve();frame=response(req,{sourceSerial:id,codeRevision:idle.codeRevision,idle},context);lastIdleSerial=id;
   }else{
    const revision=codeRevision();frame=req.method==='readPage'?reader.readPage(req,{sourceSerial:id,codeRevision:revision}):reader.readBody(req,{sourceSerial:id,codeRevision:revision});
    const expected=frame.result.historyRevision;assertSame(expected,controller.readChatHistoryRevision(expected.taskId));
    validateHistoryRevisionResponse(frame,req,context);
   }
   stop();owner.assert(token);output(frame,id,ticket);enqueued=true;
  }catch(error){if(req.method==='bind'){state='unavailable';reader?.close();reader=null;}throw error;}
  finally{if(!enqueued){cancel(id);cancelOutput(ticket);}}
 }
 // Called only at the actual Code publisher's private causal boundary.
 // A missing fence remains conservative; receipt/snapshot causes are not queued.
 function publishCause(cause,capturedObservations=null){
  if(closing||failed||state!=='bound')return false;
  let token,ticket,id,transferred=false,released=false;
  const release=ok=>{if(token&&!released){released=true;owner.release(token,ok);}};
  try{
   token=owner.acquire();owner.assert(token);
   if((inFlightEvent&&cause.kind!=='code-event')||slots.size>=64||outputs.size>=64||!canSendEvent()){
    if(cause.kind==='code-event'){pendingCause=null;pendingCause=freeze({cause:structuredClone(cause),observations:structuredClone(observations()),atSerial:serial});}return false;
   }
   ticket=reserveOutput();id=reserve();const captured=freeze(structuredClone(cause));
   const event={protocol:2,generation,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.invalidated',domain:'code-history',leaseId:lease.leaseId,sourceSerial:id,cause:captured,observations:capturedObservations??observations()};
   validateHistoryRevisionEvent(event,{generation,lease,expectedCause:captured});owner.assert(token);inFlightEvent=id;
   output(event,id,ticket,ok=>{try{if(inFlightEvent===id){if(ok&&!closing&&!failed)inFlightSentAt=performance.now();else{inFlightEvent=null;inFlightSentAt=null;}}}finally{release(ok);}});transferred=true;return true;
  }catch{if(id)cancel(id);if(ticket)cancelOutput(ticket);if(inFlightEvent===id)inFlightEvent=null;return false;}finally{if(!transferred)release(true);}
 }
 // Retry is a fresh source observation, never a synthetic Code publication.
 function checkAckDeadline(){
  if(closing||failed||state!=='bound'||!inFlightEvent||inFlightSentAt===null||retryPending||performance.now()-inFlightSentAt<2000||slots.size>=64||outputs.size>=64||!canSendEvent())return false;
  const parent=inFlightEvent;let token,ticket,id,attempt,transferred=false,released=false;
  const release=ok=>{if(token&&!released){released=true;owner.release(token,ok);}};
  try{
   token=owner.acquire();owner.assert(token);const values=observations(),revision=codeRevision();owner.assert(token);
   if(closing||failed||inFlightEvent!==parent||retryPending||slots.size>=64||outputs.size>=64||!canSendEvent())return false;
   ticket=reserveOutput();id=reserve();const cause=freeze({kind:'history-retry',version:1,previousSourceSerial:parent,codeRevision:revision});
   const event={protocol:2,generation,contract:'native-code-history-v1',endpointVersion:1,kind:'history.native.invalidated',domain:'code-history',leaseId:lease.leaseId,sourceSerial:id,cause,observations:values};
   validateHistoryRevisionEvent(event,{generation,lease,expectedCause:cause});owner.assert(token);
   if(closing||failed||inFlightEvent!==parent)throw failure('closing');attempt=Object.freeze({parent,id});retryPending=attempt;
   output(event,id,ticket,ok=>{try{if(retryPending!==attempt)return;retryPending=null;if(!ok||closing||failed||inFlightEvent!==parent)return;try{owner.assert(token);}catch{return;}if(!closing&&!failed&&inFlightEvent===parent){inFlightEvent=id;inFlightSentAt=performance.now();}}finally{release(ok);}});transferred=true;return true;
  }catch{if(id)cancel(id);if(ticket)cancelOutput(ticket);if(retryPending===attempt)retryPending=null;return false;}finally{if(!transferred)release(true);}
 }
 function request(input,token){
  try{
   const cleanup=input?.method==='ack'||input?.method==='close';
   if(peerClosing||closing&&(!retainedCleanup||!cleanup))throw failure('closing');
   if(cleanup&&owner.assertDrain)owner.assertDrain(token);else if(input?.method==='close')owner.check();else owner.assert(token);const bind=input?.method==='bind',context={generation,lease:bind?null:lease};
   validateHistoryRevisionRequest(input,context);const req=freeze(structuredClone(input));
   if(seen.has(req.requestId))throw failure('invalid');if(seen.size>=100000)throw failure('capacity');seen.add(req.requestId);
   if(bind){if(state!=='unattempted')throw failure('unavailable');state='binding';}else if(state!=='bound'&&!(retainedCleanup&&cleanup&&state==='closed'))throw failure('unavailable');
   if(req.method==='close'){peerClosing=true;return retainedCleanup?closeRetained(req,context,token):close(req,context);}
   const operation=work(req,context,token);pending.add(operation);void operation.finally(()=>{pending.delete(operation);pulse();}).catch(()=>{});return operation;
  }catch(error){return Promise.reject(error);}
 }
 function close(req=null,context=null){
  if(closePromise)return req?Promise.reject(failure('closing')):closePromise;idleSource?.stop();closing=true;pendingCause=null;
  closePromise=(async()=>{
   while(pending.size)await Promise.allSettled([...pending]);
   while(outputs.size)await new Promise(resolve=>{wake=resolve;});
   reader?.close();reader=null;if(!retainedCleanup)slots.clear();state='closed';
   if(req){const ticket=reserveOutput();let done;const sent=new Promise(resolve=>{done=resolve;});
    try{output(response(req,{admissionClosed:true,pendingReads:0},context),null,ticket,done);}catch{cancelOutput(ticket);done(false);}
    await sent;
   }
   return Object.freeze({status:failed?'unknown':'confirmed',admissionClosed:true,pendingReads:0});
  })();return closePromise;
 }
 // Source termination does not revoke the held peer's exact ACK bookkeeping.
 // This lane can only retire already-sent observations, never read the controller.
 function drainSource(){idleSource?.stop();retainedCleanup=true;return close();}
 async function closeRetained(req,context,token){
  peerClosing=true;
  const drained=await closePromise;
  await owner.revalidateDrain();owner.assertDrain(token);
  while(pending.size)await Promise.allSettled([...pending]);
  while(outputs.size)await new Promise(resolve=>{wake=resolve;});
  if(drained?.status!=='confirmed'||failed||slots.size)throw failure('unknown');
  const ticket=reserveOutput();let done;const sent=new Promise(resolve=>{done=resolve;});
  try{output(response(req,{admissionClosed:true,pendingReads:0},context),null,ticket,done);}catch{cancelOutput(ticket);done(false);}
  if(!await sent)throw failure('unknown');
  slots.clear();lastAck=null;
 }
 return Object.freeze({request,close,drainSource,publishCause,checkAckDeadline});
}
