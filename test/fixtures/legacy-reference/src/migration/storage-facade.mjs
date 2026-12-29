// Private disposable-fixture adapter. The child retains native lease/stage/file
// handles; JSON receipts and returned directory strings never authorize copying.
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
import {inspectFixtureCapability,StorageError,MAX_RESPONSE_BYTES} from './contracts.mjs';
import {bindQuiescenceLease} from './quiescence.mjs';
const hosts=new WeakMap(),stages=new WeakMap(),journalStages=new WeakMap();
const executable=fileURLToPath(new URL(`../../rust/target/debug/examples/storage_profile_fixture${process.platform==='win32'?'.exe':''}`,import.meta.url));
export async function openNativeFixtureStorage(fixture,{recoveryOnly=false}={}){
 if(typeof recoveryOnly!=='boolean')throw new StorageError('INVALID');
 const {root}=inspectFixtureCapability(fixture);
 const child=spawn(executable,[root,...(recoveryOnly?['--journal-recovery']:[])],{stdio:['pipe','pipe','pipe'],windowsHide:true});
 const pending=[],retained=new Set();let dead=false,closed=false,closing=false,tail=Promise.resolve(),errorBytes=0;
 const fail=()=>{dead=true;for(const p of pending.splice(0))p.reject(new StorageError('UNKNOWN'));};
 child.on('error',fail);child.on('exit',fail);child.stderr.on('data',bytes=>{errorBytes+=bytes.length;if(errorBytes>4096)child.stderr.destroy();});
 let lineBytes=0;child.stdout.on('data',bytes=>{lineBytes+=bytes.length;if(lineBytes>MAX_RESPONSE_BYTES+1){fail();child.stdout.destroy();}});
 const lines=createInterface({input:child.stdout});lines.on('line',line=>{lineBytes=0;const waiter=pending.shift();if(!waiter)return fail();try{if(Buffer.byteLength(line)>MAX_RESPONSE_BYTES)throw Error();const response=JSON.parse(line);if(response.ok===true)waiter.resolve(response.data);else waiter.reject(new StorageError(response.code));}catch{waiter.reject(new StorageError('INVALID'));}});
 function call(op,args={}){const operation=tail.then(()=>{if(dead||closed)throw new StorageError('STALE_OWNER');const request=JSON.stringify({op,...args});if(Buffer.byteLength(request)>MAX_RESPONSE_BYTES)throw new StorageError('INVALID');return new Promise((resolve,reject)=>{pending.push({resolve,reject});child.stdin.write(request+'\n',error=>{if(error)fail();});});});tail=operation.catch(()=>{});return operation;}
 function withLease(operation){
  if(closing||closed||dead)return Promise.reject(new StorageError('STALE_OWNER'));
  const job=Promise.resolve().then(operation);retained.add(job);void job.finally(()=>retained.delete(job)).catch(()=>{});return job;
 }
 const native={verify:()=>call('verify'),async close(){closing=true;await Promise.allSettled([...retained]);await tail;if(closed)return;closed=true;child.stdin.end();await new Promise(resolve=>{if(dead)return resolve();child.once('exit',resolve);});lines.close();}};
 const lease=bindQuiescenceLease(fixture,native),state={fixture,lease,call,withLease};hosts.set(lease,state);
 try{await native.verify();}catch(error){await native.close();throw error;}
 return Object.freeze({lease,async createStage({maxBytes=16*1024**3}={}){if(!Number.isSafeInteger(maxBytes)||maxBytes<0)throw new StorageError('INVALID');const data=await call('stage',{maxBytes}),stage=Object.freeze({});stages.set(stage,{state,directory:path.resolve(data.directory.replace(/^\\\\\?\\/,'')),used:false});return stage;},close:()=>lease.close()});
}
export function claimNativeSnapshot(fixture,lease,destination){
 const state=hosts.get(lease),stage=stages.get(destination);inspectFixtureCapability(fixture);
 if(!state||state.fixture!==fixture||!stage||stage.state!==state||stage.used)throw new StorageError('INVALID');stage.used=true;
 return {directory:stage.directory,verify:()=>state.call('verify'),async capture(){const captured=await state.call('capture');stage.capture=structuredClone(captured);return captured;},verifyCapture:()=>state.call('verifyCapture'),async complete(manifest){const result=await state.call('complete',{manifest});state.completedSnapshot={directory:stage.directory,capture:stage.capture,manifestSha256:result.manifestSha256};return result;}};
}

export async function verifyNativeStageSource(fixture,lease,manifest){
 const state=hosts.get(lease);inspectFixtureCapability(fixture);
 if(!state||state.fixture!==fixture)throw new StorageError('INVALID');
 const completed=state.completedSnapshot,captured=completed?.capture;
 if(!captured||completed.directory!==manifest?.stageDirectory||completed.manifestSha256!==manifest?.manifestSha256||captured.sourceGeneration!==manifest?.sourceGeneration||JSON.stringify(captured.dbs)!==JSON.stringify(manifest?.dbs)||JSON.stringify(captured.files)!==JSON.stringify(manifest?.assets?.map(({path,destination,sha256,bytes})=>({path,destination,sha256,bytes}))))throw new StorageError('CORRUPT');
 await state.call('verifyCapture');
}

// Fixture-only journal capabilities are backed by retained native stage and
// ancestor directory handles. Neither an ID/path nor a copied receipt is one.
export function claimNativeJournalHost(fixture,lease){
 const state=hosts.get(lease);inspectFixtureCapability(fixture);
 if(!state||state.fixture!==fixture)throw new StorageError('INVALID');
 async function wrap(op,args={}){
  const data=await state.call(op,args),capability=Object.freeze({});
  const directory=path.resolve(data.directory.replace(/^\\\\\?\\/,''));
  journalStages.set(capability,{fixture,lease,directory,stageId:data.stageId,
   verify:()=>state.call('verifyJournalStage',{token:data.token}),
   ensureDirectory:relative=>state.call('journalDirectory',{token:data.token,relative}),
   pinSource:stageId=>state.call('pinJournalSource',{token:data.token,stageId}),
   interrupt:()=>state.call('interruptJournalStage',{token:data.token}),withLease:state.withLease});
  return capability;
 }
 return Object.freeze({allocate:()=>state.withLease(()=>wrap('journalStage')),reopen:stageId=>{
  if(typeof stageId!=='string'||!/^[a-f0-9]{32}$/.test(stageId))throw new StorageError('INVALID');
  return state.withLease(()=>wrap('openJournalStage',{stageId}));
 }});
}
export function inspectNativeJournalStage(capability){
 const state=journalStages.get(capability);if(!state)throw new StorageError('INVALID');
 inspectFixtureCapability(state.fixture);return {...state};
}
