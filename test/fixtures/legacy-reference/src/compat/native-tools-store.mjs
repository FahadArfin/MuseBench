// Host-private reverse leaf. Registration/authentication remains with the parent
// Settings request and shared process budget; this module accepts no file paths.
import {AsyncLocalStorage} from 'node:async_hooks';
import {frameByteLength,identifier} from '../shared/native-host-protocol.mjs';
export const TOOLS_STORE_BYTES=64*1024;
// 256 KiB content (base64 + per-file padding), 256 names of 240 UTF-8
// bytes (even doubled JSON escaping), and fixed record fields fit in 512 KiB.
// The surrounding bounded envelope remains below the inherited 1-MiB frame.
export const TOOLS_PACKAGE_RESULT_BYTES=512*1024;
export const TOOLS_CAPABILITY='settings.tools.fixture.v1';
const STORES=new Set(['settings','settingsBackup','reviews','inventory','skills','imports']);
const WRITABLE=new Set(['settings','settingsBackup','reviews','inventory','skills']);
const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
const text=value=>typeof value==='string'&&Buffer.byteLength(value)<=TOOLS_STORE_BYTES;
const failure=(code='unavailable')=>Object.assign(Error('Native Tools store '+code+'.'),{code});
export function createNativeToolsTransport({generation,send,budget,onFatal=()=>{}}){
 identifier(generation,'generation');
 if(typeof send!=='function'||typeof budget?.tryAcquire!=='function'||typeof budget?.release!=='function')throw failure();
 const parents=new AsyncLocalStorage(),pending=new Map(),drainers=new Set();let next=0,closing=false,unknown=false,dead=false;
 const status=()=>({busy:pending.size>0,unknown,closed:closing});
 function settleWaiters(){if(!pending.size||dead){for(const resolve of drainers)resolve();drainers.clear();}}
 function fatal(){if(dead)return;dead=true;closing=true;unknown=true;for(const entry of pending.values())entry.reject(failure('unknown'));settleWaiters();try{onFatal();}catch{}}
 async function request(method,params){
  const parentRequestId=parents.getStore();if(!parentRequestId||closing||unknown||dead)throw failure();identifier(parentRequestId,'parentRequestId');
  if(method==='read'){if(!exact(params,['store'])||!STORES.has(params.store))throw failure('denied');}
  else if(method==='cas'){if(!exact(params,['store','expected','next'])||!WRITABLE.has(params.store)||!text(params.expected)||!text(params.next))throw failure('denied');}
  else if(method!=='package'||!exact(params,[]))throw failure('denied');
  const frame={protocol:2,generation,kind:'tools.store.request',capability:TOOLS_CAPABILITY,parentRequestId,requestId:`tools-store-${++next}`,method,params};
  // Reserve the largest permitted serialized result before sending. JSON may
  // escape every byte of a 64-KiB store as six ASCII bytes. The bounded envelope
  // fits in the additional 4096 bytes; package already has its JSON bound.
  const bytes=Math.max(frameByteLength(frame),method==='read'?6*TOOLS_STORE_BYTES+4096:method==='package'?TOOLS_PACKAGE_RESULT_BYTES+4096:4096);if(!budget.tryAcquire(bytes,parentRequestId))throw failure('busy');
  return new Promise((resolve,reject)=>{pending.set(frame.requestId,{method,parentRequestId,bytes,resolve,reject});try{const accepted=send(frame);if(accepted===false||accepted&&typeof accepted.then==='function')fatal();}catch{fatal();}});
 }
 function accept(frame){
  if(dead)return false;
  try{
   frameByteLength(frame);const entry=pending.get(frame.requestId),field=Object.hasOwn(frame,'result')?'result':'error';
   if(!entry||!exact(frame,['protocol','generation','kind','capability','parentRequestId','requestId','method',field])||frame.protocol!==2||frame.generation!==generation||frame.kind!=='tools.store.response'||frame.capability!==TOOLS_CAPABILITY||frame.parentRequestId!==entry.parentRequestId||frame.method!==entry.method)throw failure();
   if(field==='error'){if(!exact(frame.error,['code'])||!['unavailable','denied','conflict','unknown'].includes(frame.error.code))throw failure();if(frame.error.code==='unknown')unknown=true;}
   else if(entry.method==='read'){if(!exact(frame.result,['text'])||!text(frame.result.text))throw failure();}
   else if(entry.method==='cas'){if(!exact(frame.result,['written'])||frame.result.written!==true)throw failure();}
   else if(!exact(frame.result,['records'])||!Array.isArray(frame.result.records)||frame.result.records.length>256||Buffer.byteLength(JSON.stringify(frame.result))>TOOLS_PACKAGE_RESULT_BYTES)throw failure();
   pending.delete(frame.requestId);budget.release(entry.bytes,entry.parentRequestId);
   if(field==='error')entry.reject(failure(frame.error.code));else entry.resolve(frame.result);settleWaiters();return true;
  }catch{fatal();return false;}
 }
 const stores=Object.freeze({
  async read(store){return(await request('read',{store})).text;},
  async compareAndSwap(store,expected,next,beforeCommit){await beforeCommit?.();await request('cas',{store,expected,next});},
  async writeSettings(expected,next,beforeCommit){const backup=await this.read('settingsBackup');await beforeCommit?.();await this.compareAndSwap('settingsBackup',backup,expected);await this.compareAndSwap('settings',expected,next,beforeCommit);},
  async package(cachePath){if(cachePath!=='plugins/cache/native-tools-fixture')throw failure('denied');return(await request('package',{})).records;},
  hookPresets:Object.freeze({async snapshot(){throw failure('unavailable');}}),
 });
 return Object.freeze({stores,run:(parent,operation)=>parents.run(parent,operation),accept,status,
  async close(){closing=true;if(pending.size&&!dead)await new Promise(resolve=>drainers.add(resolve));return{ownerId:'native-tools',persisted:!unknown,dirty:false,busy:pending.size>0,confirmed:!unknown&&!pending.size,unknown};},
  // Only the process owner may call this after confirmed host/job termination.
  hostTerminated(){closing=true;dead=true;if(pending.size)unknown=true;for(const entry of pending.values()){budget.release(entry.bytes,entry.parentRequestId);entry.reject(failure('unknown'));}pending.clear();settleWaiters();},
 });
}
