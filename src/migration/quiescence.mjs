import {randomUUID} from 'node:crypto';
import {StorageError,inspectFixtureCapability} from './contracts.mjs';
import {STORE_REGISTRY,REGISTRY_FINGERPRINT} from './store-registry.mjs';

const leases=new WeakMap();
const profileBarriers=new WeakSet();
// Host-private identity check; a callable lookalike is not a prepared barrier.
export const isProfileQuiescence=value=>profileBarriers.has(value);
const storeIds=new Set(STORE_REGISTRY.map(entry=>entry.storeId));
const requiredIds=STORE_REGISTRY.filter(entry=>entry.required).map(entry=>entry.storeId);
const token=value=>typeof value==='string'&&value.length>0&&value.length<=128;
const fault=code=>new StorageError(code);

// Host-private binding only. The adapter must own a retained native lease, and
// route ALL closes through this wrapper. A JSON OwnerReceipt cannot bind a lease.
export function bindQuiescenceLease(fixture,nativeLease){
 inspectFixtureCapability(fixture);
 if(!nativeLease||typeof nativeLease.verify!=='function'||typeof nativeLease.close!=='function')throw fault('UNSUPPORTED');
 const state={fixture,nativeLease,pins:0,closing:false,closed:false,closePromise:null,wake:null};
 const lease=Object.freeze({close(){
  if(state.closePromise)return state.closePromise;
  state.closing=true;
  state.closePromise=(async()=>{
   if(state.pins)await new Promise(resolve=>{state.wake=resolve;});
   try{await nativeLease.close();state.closed=true;}catch(error){throw StorageError.from(error);}
  })();return state.closePromise;
 }});
 leases.set(lease,state);return lease;
}
function pinLease(lease){
 const state=leases.get(lease);if(!state)throw fault('INVALID');
 if(state.closing||state.closed)throw fault('STALE_OWNER');
 inspectFixtureCapability(state.fixture);state.pins++;let released=false;
 const unpin=()=>{state.pins--;if(!state.pins)state.wake?.();};
 return {
  async verify(){
   if(released||state.closed)throw fault('STALE_OWNER');state.pins++;
   try{inspectFixtureCapability(state.fixture);const result=await state.nativeLease.verify();if(released||state.closed||!token(result?.generation))throw fault('STALE_OWNER');return result.generation;}
   catch(error){throw StorageError.from(error);}
   finally{unpin();}
  },
  release(){if(released)return;released=true;unpin();},
 };
}

// An owner calls assertAdmission at each external write/job/GC entry point.
// Already-admitted work remains allowed to finish. drain must await its actual
// completion, including children and cleanup; abort alone is not completion.
export function createSnapshotAdmission({storeId,drain,inspect,pause=()=>{},resume=()=>{}}){
 if(!storeIds.has(storeId)||[drain,inspect,pause,resume].some(fn=>typeof fn!=='function'))throw fault('INVALID');
 const admissionGeneration=randomUUID();let active=null;const pending=new Set();
 const assertAdmission=()=>{if(active)throw fault('BUSY');};
 const snapshotOwner=Object.freeze({storeId,admissionGeneration,
  async prepareSnapshot({transactionId,leaseGeneration,signal}){
   if(active)throw fault('BUSY');
   if(!token(transactionId)||!token(leaseGeneration))throw fault('INVALID');
   const state={receipt:null,settled:false};active=state;
   let drained=false,health={childrenStopped:false,gcPaused:false,unknownWork:true};
   try{pause();await Promise.allSettled([...pending]);await drain({transactionId,leaseGeneration,signal});drained=true;health=inspect();}catch{/* Unknown work is evidence, never implicit completion. */}
   state.settled=true;
   state.receipt=Object.freeze({storeId,transactionId,generation:admissionGeneration,leaseGeneration,admissionStopped:true,writesDrained:drained,
    childrenStopped:health?.childrenStopped===true,gcPaused:health?.gcPaused===true,unknownWork:health?.unknownWork!==false});
   return state.receipt;
  },
  async releaseSnapshot(receipt){
   if(!active||!active.settled||receipt!==active.receipt)throw fault('STALE_OWNER');
   await resume();active=null;
  },
 });
 function guard(api,{allow=[]}={}){
  return Object.fromEntries(Object.entries(api).map(([name,operation])=>[name,typeof operation!=='function'||allow.includes(name)?operation:(...args)=>{
   assertAdmission();const result=operation(...args);
   if(result&&typeof result.then==='function'){const job=Promise.resolve(result);pending.add(job);void job.finally(()=>pending.delete(job)).catch(()=>{});}
   return result;
  }]));
 }
 return Object.freeze({assertAdmission,snapshotOwner,guard,isStopped:()=>active!==null});
}

// Several registry stores may share one real service queue. These aliases hold
// that one gate until every issued acknowledgement has been released.
export function snapshotOwnerAliases(owner,ids){
 if(!Array.isArray(ids)||!ids.length||new Set(ids).size!==ids.length||ids.some(id=>!storeIds.has(id)))throw fault('INVALID');
 let current=null;
 return Object.freeze(ids.map(storeId=>Object.freeze({storeId,admissionGeneration:owner.admissionGeneration,
  async prepareSnapshot(request){
   if(current&&current.transactionId!==request.transactionId)throw fault('BUSY');
   if(!current)current={transactionId:request.transactionId,preparation:owner.prepareSnapshot(request),receipts:new Set()};
   const state=current,base=await state.preparation,receipt=Object.freeze({...base,storeId});state.receipts.add(receipt);return receipt;
  },
  async releaseSnapshot(receipt){
   if(!current?.receipts.has(receipt))throw fault('STALE_OWNER');
   const state=current;state.receipts.delete(receipt);
   if(!state.receipts.size){await owner.releaseSnapshot(await state.preparation);current=null;}
  },
 })));
}

export function createProfileQuiescence({requiredStores=requiredIds}={}){
 if(!Array.isArray(requiredStores)||!requiredStores.length||new Set(requiredStores).size!==requiredStores.length||requiredStores.some(id=>!storeIds.has(id)))throw fault('INVALID');
 const required=Object.freeze([...requiredStores]),owners=new Map(),receipts=new WeakMap();let active=null,lastSettlement=Promise.resolve();
 function registerOwner(owner){
  if(active)throw fault('BUSY');
  if(!owner||!storeIds.has(owner.storeId)||!token(owner.admissionGeneration)||typeof owner.prepareSnapshot!=='function'||typeof owner.releaseSnapshot!=='function')throw fault('UNSUPPORTED');
  if(owners.has(owner.storeId))throw fault('CONFLICT');
  // Capture trusted callbacks now; later mutation cannot replace their authority.
  owners.set(owner.storeId,Object.freeze({storeId:owner.storeId,admissionGeneration:owner.admissionGeneration,prepareSnapshot:owner.prepareSnapshot.bind(owner),releaseSnapshot:owner.releaseSnapshot.bind(owner)}));
 }
 async function cleanup(state){
  if(state.cleanup)return state.cleanup;
  state.status='releasing';
  state.cleanup=(async()=>{
   await Promise.allSettled([...state.copies]);
   const prepared=await state.preparations;
   const outcomes=await Promise.allSettled(prepared.map((result,index)=>result.status==='fulfilled'
    ?Promise.resolve().then(()=>state.owners[index].releaseSnapshot(result.value))
    // A rejected callback may have stopped admission before it failed. With no
    // acknowledgement, its cleanup cannot be proved; retain ownership forever.
    :Promise.reject(fault('UNKNOWN'))));
   const unsettled=prepared.some(result=>result.status!=='fulfilled'||result.value?.writesDrained!==true||result.value?.childrenStopped!==true);
   if(unsettled||outcomes.some(result=>result.status==='rejected')){state.status='unknown';throw fault('UNKNOWN');}
   state.pin.release();state.status='released';if(active===state)active=null;
  })();return state.cleanup;
 }
 async function prepareSnapshot({transactionId,lease,signal,timeoutMs=5000}={}){
  if(active)throw fault('BUSY');
  if(!token(transactionId)||!Number.isSafeInteger(timeoutMs)||timeoutMs<1||timeoutMs>300000||(signal!==undefined&&!(signal instanceof AbortSignal)))throw fault('INVALID');
  if(signal?.aborted)throw fault('CANCELLED');
  if(required.some(id=>!owners.has(id)))throw fault('UNSUPPORTED');
  const state={pin:pinLease(lease),owners:[...owners.values()],status:'preparing',preparations:Promise.resolve([]),cleanup:null,copies:new Set()};active=state;
  const abort=new AbortController();let timer,onAbort;
  const interrupted=new Promise((_,reject)=>{
   const interrupt=code=>{abort.abort();reject(fault(code));};
   timer=setTimeout(()=>interrupt('BUSY'),timeoutMs);
   if(signal){onAbort=()=>interrupt('CANCELLED');signal.addEventListener('abort',onAbort,{once:true});}
  });
  // verify may itself be slow: the retained pin still outlives the caller.
  let workSettled=false;
  const work=(async()=>{
   state.generation=await state.pin.verify();
   if(abort.signal.aborted)throw fault('CANCELLED');
   // Invoke every prepare before awaiting any drain: admission stops together.
   state.preparations=Promise.allSettled(state.owners.map(owner=>{
    try{return Promise.resolve(owner.prepareSnapshot({transactionId,lease,leaseGeneration:state.generation,signal:abort.signal}));}
    catch(error){return Promise.reject(error);}
   }));
   const results=await state.preparations;
   for(let index=0;index<results.length;index++){
    const result=results[index],owner=state.owners[index],value=result.value;
    if(result.status!=='fulfilled')throw fault('BUSY');
    if(value?.storeId!==owner.storeId||value.transactionId!==transactionId||value.generation!==owner.admissionGeneration||value.leaseGeneration!==state.generation)throw fault('STALE_OWNER');
    if(value.admissionStopped!==true||value.writesDrained!==true||value.childrenStopped!==true||value.gcPaused!==true||value.unknownWork!==false)throw fault('BUSY');
   }
   if(await state.pin.verify()!==state.generation)throw fault('STALE_OWNER');
   if(abort.signal.aborted)throw fault('CANCELLED');
   const receipt=Object.freeze({schemaVersion:1,transactionId,sourceGeneration:state.generation,registryFingerprint:REGISTRY_FINGERPRINT,
    scope:requiredIds.every(id=>required.includes(id))?'whole-profile':'partial',status:'complete',owners:Object.freeze(results.map(result=>Object.freeze({...result.value})))});
   state.receipt=receipt;state.status='prepared';receipts.set(receipt,state);return receipt;
  })().finally(()=>{workSettled=true;});
  try{return await Promise.race([work,interrupted]);}
  catch(error){
   abort.abort();
   // Return bounded refusal now, but never free the pin or resume admissions
   // while a late callback/write/child is still running. Sticky cleanup failure
   // blocks replacement even when every promise has finally settled.
   lastSettlement=work.catch(()=>{}).then(()=>cleanup(state));
   void lastSettlement.catch(()=>{});
   if(workSettled)await Promise.race([lastSettlement,interrupted]).catch(()=>{});
   throw StorageError.from(error);
  }finally{clearTimeout(timer);if(onAbort)signal.removeEventListener('abort',onAbort);}
 }
 async function assertPrepared(receipt){
  const state=receipts.get(receipt);if(!state)throw fault('INVALID');
  if(state!==active||state.status!=='prepared')throw fault('STALE_OWNER');
  if(await state.pin.verify()!==state.generation||state!==active||state.status!=='prepared')throw fault('STALE_OWNER');
 }
 function withSnapshot(receipt,operation){
  const state=receipts.get(receipt);if(!state)throw fault('INVALID');
  if(typeof operation!=='function')throw fault('INVALID');
  if(state!==active||state.status!=='prepared')throw fault('STALE_OWNER');
  // Reserve before asynchronous verification. Releasing the barrier waits for
  // this actual copy promise, including its cleanup, even if its caller times out.
  const pending=Promise.resolve().then(async()=>{await assertPrepared(receipt);return operation();});
  state.copies.add(pending);void pending.finally(()=>state.copies.delete(pending)).catch(()=>{});return pending;
 }
 async function releaseSnapshot(receipt){
  const state=receipts.get(receipt);if(!state)throw fault('INVALID');
  if(state!==active||state.status!=='prepared')throw fault('STALE_OWNER');
  lastSettlement=cleanup(state);return lastSettlement;
 }
 const barrier=Object.freeze({registerOwner,prepareSnapshot,assertPrepared,withSnapshot,releaseSnapshot,settled:()=>lastSettlement});
 profileBarriers.add(barrier);return barrier;
}
