// Deliberately fixture-only. These APIs have no installed-profile default or discovery.
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {constants} from 'node:fs';
import {open,opendir,readdir,lstat} from 'node:fs/promises';
import {inspectFixtureCapability,checkedFixturePath,StorageError} from './contracts.mjs';
import {claimNativeJournalHost,inspectNativeJournalStage,verifyNativeStageSource} from './storage-facade.mjs';
import {classifySnapshotPath} from './store-registry.mjs';
import {isProfileQuiescence} from './quiescence.mjs';
import {validateSnapshot,inspectProtectionPreparation} from './snapshot.mjs';

const snapshots=new WeakMap(),protectionSnapshots=new WeakMap(),stages=new WeakMap(),ownedStages=new WeakMap(),readyReceipts=new WeakMap(),pointers=new WeakMap(),plans=new WeakMap();
const states=['inventoried','leased','quiesced','snapshotted','validated','migrated','ready'];
const terminals=new Set(['interrupted','failed']);
const sha=x=>createHash('sha256').update(x).digest('hex');
const fail=code=>{throw new StorageError(code);};
// Node on Windows may report path.dev=0 while fstat reports the volume ID.
// Compare inode exactly and compare devices whenever both are available. The
// native held directory ancestry independently prevents cross-volume reparse.
const sameIdentity=(a,b)=>a&&b&&a.ino===b.ino&&(a.dev===0n||b.dev===0n||a.dev===b.dev);
const hash=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
const clone=value=>structuredClone(value);
const existsError=e=>e.code==='ENOENT';
async function json(file,{canonical=false}={}){
 const handle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
 try{const stat=await handle.stat({bigint:true});if(!stat.isFile()||stat.nlink!==1n||stat.size>1024n*1024n)fail('CORRUPT');
  const buffer=Buffer.alloc(Number(stat.size)+1);let count=0;while(count<buffer.length){const r=await handle.read(buffer,count,buffer.length-count,null);if(!r.bytesRead)break;count+=r.bytesRead;}
  if(BigInt(count)!==stat.size||!sameIdentity(await lstat(file,{bigint:true}),stat))fail('CORRUPT');
  const text=new TextDecoder('utf-8',{fatal:true}).decode(buffer.subarray(0,count)),value=JSON.parse(text);
  if(canonical&&JSON.stringify(value)!==text)fail('CORRUPT');return value;
 }finally{await handle.close();}
}
async function checked(state,relative=''){
 await state.native.verify();const {root}=inspectFixtureCapability(state.fixture);
 return checkedFixturePath(root,path.relative(root,path.join(state.directory,relative)));
}
async function sourceCheck(state){
 inspectFixtureCapability(state.fixture);
 for(const [file,identity] of state.identities){checkedFixturePath(state.root,path.relative(state.root,file));if(!sameIdentity(await lstat(file,{bigint:true}),identity))fail('PATH_UNSAFE');}
 const result=await (state.verifyPreparation?state.verifyPreparation():validateSnapshot(state.manifest,state.fixture));
 if(!result.allHashesMatch||!result.allReferencesResolve||!(state.verifyPreparation?result.protectionPreparationValid:result.allRequiredStoresSupported))fail('CORRUPT');
}
async function qualify(input,verifyPreparation){
 const {fixtureCapability:fixture,manifest}=input,{root}=inspectFixtureCapability(fixture);
 const identities=new Map();
 if(!manifest||!Array.isArray(manifest.assets)||manifest.assets.length>10000)fail('INVALID');
 for(const entry of manifest.assets){const classified=classifySnapshotPath(entry.path);if(['storeId','kind','disposition'].some(key=>entry[key]!==classified[key]))fail('CORRUPT');}
 for(const relative of ['',...manifest.assets.map(a=>a.destination),'snapshot-manifest.json']){
  const file=checkedFixturePath(root,path.relative(root,path.join(manifest.stageDirectory,relative)));
  const stat=await lstat(file,{bigint:true});identities.set(file,{dev:stat.dev,ino:stat.ino});
 }
 const state={fixture,root,manifest:clone(manifest),identities,verifyPreparation};await sourceCheck(state);return state;
}
export const verifyStageSnapshot=input=>verifyStageSource(input);
export async function verifyProtectionStageSnapshot(input){
 const prepared=inspectProtectionPreparation(input?.preparation,input?.fixtureCapability);
 return verifyStageSource({...input,manifest:prepared.manifest},prepared.verify);
}
async function verifyStageSource(input,verifyPreparation){
 const {quiescence,lease,fixtureCapability}=input??{};
 inspectFixtureCapability(fixtureCapability);
 if(!isProfileQuiescence(quiescence?.barrier))fail('INVALID');
 if(!input.manifest||typeof input.manifest.stageDirectory!=='string'||!Array.isArray(input.manifest.assets)||input.manifest.assets.length>10000||input.manifest.assets.some(entry=>!entry||typeof entry!=='object')||!Array.isArray(input.manifest.dbs))fail('INVALID');
 const nativeHost=claimNativeJournalHost(fixtureCapability,lease);
 return quiescence.barrier.withSnapshot(quiescence.receipt,async()=>{
  if(quiescence.receipt.sourceGeneration!==input.manifest?.sourceGeneration)fail('STALE_OWNER');
  await verifyNativeStageSource(fixtureCapability,lease,input.manifest);
  const state=await qualify(input,verifyPreparation),capability=Object.freeze({});
  (verifyPreparation?protectionSnapshots:snapshots).set(capability,{...state,nativeHost,lease,quiescence,verifyNative:()=>verifyNativeStageSource(fixtureCapability,lease,state.manifest)});return capability;
 }).catch(error=>{throw StorageError.from(error);});
}
async function fault(state,at,selected){
 if(selected===at||selected===at.replace('transition:','process:')){
  if(selected.startsWith('process:'))await state.native.interrupt().catch(()=>{});
  const error=new StorageError('CANCELLED');error.stage=state.handle;throw error;
 }
}
async function syncDirectory(directory){
 let file;try{file=await open(directory,constants.O_RDONLY);await file.sync();}
 catch(e){if(!['EISDIR','EPERM','EACCES','EINVAL','ENOTSUP','EBADF'].includes(e.code))throw e;}
 finally{await file?.close();}
}
// No deletion on failure: partials remain inert for diagnosis. File creation is
// exclusive, every ancestor is retained natively, and committed records only append.
async function atomic(state,relative,bytes,{replace=false,afterRename}={}){
 const parent=path.posix.dirname(relative);if(parent!=='.')await state.native.ensureDirectory(parent);
 const directory=parent==='.'?await checked(state):await checked(state,parent);
 const target=path.join(state.directory,relative),temporary=path.join(directory,`.journal-${randomUUID()}.partial`);
 const file=await open(temporary,constants.O_WRONLY|constants.O_CREAT|constants.O_EXCL|(constants.O_NOFOLLOW??0),0o600);
 try{await file.writeFile(bytes);await file.sync();}finally{await file.close();}
 await checked(state,parent==='.'?'':parent);
 if(replace)await checked(state,relative);
 else{try{await lstat(target);fail('CONFLICT');}catch(e){if(!existsError(e))throw e;}}
 // Native retained parent handles prohibit replacing ancestors on Windows.
 const {rename}=await import('node:fs/promises');await rename(temporary,target);await syncDirectory(directory);await afterRename?.();
}
async function journal(state,status,faultAt){
 const index=state.records.length;
 const record={schemaVersion:1,transactionId:state.transactionId,sourceGeneration:state.source.manifest.sourceGeneration,sourceManifestSha256:state.source.manifest.manifestSha256,
  sourceStageId:path.basename(state.source.manifest.stageDirectory),predecessorHash:index?sha(JSON.stringify(state.records.at(-1))):null,sequence:index,state:status};
 await atomic(state,`journal/${String(index).padStart(4,'0')}-${status}.json`,JSON.stringify(record),{afterRename:()=>fault(state,`rename:${status}`,faultAt)});
 state.records.push(record);await fault(state,`transition:${status}`,faultAt);
}
function makeStage(source,ownedStage,transactionId){
 const native=inspectNativeJournalStage(ownedStage),state={source,ownedStage,native,fixture:source.fixture,directory:native.directory,transactionId,records:[],busy:false,activeCutover:null};
 const handle=Object.freeze({directory:state.directory,transactionId,ownedStage});state.handle=handle;stages.set(handle,state);ownedStages.set(ownedStage,state);return state;
}
async function serial(state,operation){
 if(state.busy)fail('BUSY');state.busy=true;
 try{return await state.native.withLease(operation);}catch(e){throw e instanceof StorageError?e:StorageError.from(e);}finally{state.busy=false;}
}
export const createStage=(snapshot,options)=>createSourceStage(snapshots.get(snapshot),options);
export const createProtectionStage=(snapshot,options)=>createSourceStage(protectionSnapshots.get(snapshot),options);
async function createSourceStage(source,{faultAt}={}){
 if(!source)fail('INVALID');
 return source.quiescence.barrier.withSnapshot(source.quiescence.receipt,async()=>{
  await source.verifyNative();await sourceCheck(source);const owned=await source.nativeHost.allocate(),state=makeStage(source,owned,randomUUID());
  await state.native.pinSource(path.basename(source.manifest.stageDirectory));
  return serial(state,async()=>{for(const status of states.slice(0,5))await journal(state,status,faultAt);return state.handle;});
 }).catch(error=>{throw StorageError.from(error);});
}
async function copyAsset(state,entry){
 const source=checkedFixturePath(state.source.root,path.relative(state.source.root,path.join(state.source.manifest.stageDirectory,entry.destination))),file=await open(source,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
 try{
  const opened=await file.stat({bigint:true});if(!sameIdentity(opened,state.source.identities.get(source))||opened.size!==BigInt(entry.bytes))fail('CORRUPT');
  const parent=path.posix.dirname(entry.destination);await state.native.ensureDirectory(parent);await checked(state,parent);
  const destination=path.join(state.directory,entry.destination),out=await open(destination,constants.O_WRONLY|constants.O_CREAT|constants.O_EXCL|(constants.O_NOFOLLOW??0),0o600);
  try{const digest=createHash('sha256'),buffer=Buffer.alloc(65536);let count=0;
   while(true){const {bytesRead}=await file.read(buffer,0,buffer.length,null);if(!bytesRead)break;count+=bytesRead;if(count>entry.bytes)fail('CORRUPT');digest.update(buffer.subarray(0,bytesRead));await out.writeFile(buffer.subarray(0,bytesRead));}
   await out.sync();if(count!==entry.bytes||digest.digest('hex')!==entry.sha256)fail('CORRUPT');
  }finally{await out.close();}
  if(!sameIdentity(await lstat(source,{bigint:true}),opened))fail('PATH_UNSAFE');
 }finally{await file.close();}
}
async function candidateManifest(state){
 const stored=await json(await checked(state,'snapshot-manifest.json'));
 return {...stored,status:'complete',manifestSha256:sha(JSON.stringify(stored))};
}
// Infrastructure is separate from the profile payload; no filename pattern or
// registry fallback can make an unlisted payload file acceptable.
const CANDIDATE_INFRASTRUCTURE=new Map([['.journal-stage.json','file'],['snapshot-manifest.json','file'],['journal','directory']]);
async function candidateMembership(state,manifest,{validatorOutput=false}={}){
 const expected=new Map(manifest.assets.map(asset=>[asset.destination,asset])),directories=new Set(['data','opaque']),identities=new Map(),files=[],scratch=new Map(),sqliteScratch=new Set();let visited=0;
 if(expected.size!==manifest.assets.length)fail('CORRUPT');
 for(const asset of manifest.assets)if(asset.kind==='sqlite'&&manifest.dbs.some(db=>db.storeId===asset.storeId&&db.sha256===asset.sha256))for(const suffix of ['-wal','-shm'])sqliteScratch.add(asset.destination+suffix);
 for(const relative of expected.keys()){let parent=path.posix.dirname(relative);while(parent!=='.'){directories.add(parent);parent=path.posix.dirname(parent);}}
 async function members(relative){
  const result=[],directory=await checked(state,relative);
  for await(const entry of await opendir(directory)){if(++visited>15000)fail('UNSUPPORTED');result.push(entry.name);}
  return result.sort();
 }
 async function inspect(relative,kind){
  const file=await checked(state,relative),stat=await lstat(file,{bigint:true});
  if(kind==='directory'?!stat.isDirectory():!stat.isFile()||stat.nlink!==1n)fail('CORRUPT');
  identities.set(relative,{dev:stat.dev,ino:stat.ino,kind,bytes:kind==='file'?stat.size:null});return {file,stat};
 }
 async function payload(relative){
  const file=await checked(state,relative),stat=await lstat(file,{bigint:true});
  if(stat.isDirectory()){
   if(!directories.has(relative))fail('CORRUPT');await inspect(relative,'directory');
   for(const name of await members(relative))await payload(relative+'/'+name);
  }else{
   const asset=expected.get(relative),sealed=state.validationInfrastructure?.get(relative);
   if(!asset&&(!sqliteScratch.has(relative)||!validatorOutput&&!sealed))fail('CORRUPT');const inspected=await inspect(relative,'file');
   const handle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));try{const opened=await handle.stat({bigint:true});
    if(!sameIdentity(opened,inspected.stat)||opened.nlink!==1n||asset&&opened.size!==BigInt(asset.bytes)||!sameIdentity(await lstat(file,{bigint:true}),opened))fail('CORRUPT');
    if(!asset){
     // Only actual read-only validation may introduce these bounded SQLite
     // metadata files. A WAL containing recovery/user frames is never scratch.
     if(relative.endsWith('-wal')?opened.size!==0n:opened.size>32768n)fail('CORRUPT');
     const digest=createHash('sha256'),buffer=Buffer.alloc(65536);let count=0;while(true){const r=await handle.read(buffer,0,buffer.length,null);if(!r.bytesRead)break;count+=r.bytesRead;if(BigInt(count)>opened.size)fail('CORRUPT');digest.update(buffer.subarray(0,r.bytesRead));}
     const sha256=digest.digest('hex');if(BigInt(count)!==opened.size||!sameIdentity(await lstat(file,{bigint:true}),opened)||sealed&&(!sameIdentity(opened,sealed)||!validatorOutput&&(sealed.bytes!==opened.size||sealed.sha256!==sha256)))fail('CORRUPT');
     scratch.set(relative,{dev:opened.dev,ino:opened.ino,bytes:opened.size,sha256});identities.delete(relative);files.push([relative,sha256]);
    }else files.push([relative,asset.sha256]);
   }finally{await handle.close();}
  }
 }
 for(const name of await members('')){
  if(name==='data'||name==='opaque')await payload(name);
  else{const kind=CANDIDATE_INFRASTRUCTURE.get(name);if(!kind)fail('CORRUPT');await inspect(name,kind);}
 }
 if(files.length-scratch.size!==expected.size||[...expected.keys()].some(relative=>!identities.has(relative))||!validatorOutput&&state.validationInfrastructure&&[...state.validationInfrastructure.keys()].some(relative=>!scratch.has(relative)))fail('CORRUPT');
 return {identities,scratch,fingerprint:sha(JSON.stringify(files))};
}
function sameMembership(a,b){
 return a.size===b.size&&[...a].every(([relative,identity])=>{const other=b.get(relative);return other&&sameIdentity(identity,other)&&identity.kind===other.kind&&identity.bytes===other.bytes;});
}
async function candidateCheck(state){
 await checked(state);const manifest=await candidateManifest(state);
 const {status,manifestSha256,stageDirectory,...candidate}=manifest,{status:oldStatus,manifestSha256:oldSha,stageDirectory:oldDirectory,...source}=state.source.manifest;
 if(JSON.stringify(candidate)!==JSON.stringify(source))fail('CORRUPT');
 // Cold inspection cannot recover scratch provenance and never grants a ready
 // capability. It may inspect only the same bounded compiled SQLite metadata.
 const before=await candidateMembership(state,manifest,{validatorOutput:state.coldRecovery===true&&!state.validationInfrastructure}),result=await validateSnapshot(manifest,state.fixture),after=await candidateMembership(state,manifest,{validatorOutput:true});
 if(!result.allHashesMatch||!result.allReferencesResolve||!result.allRequiredStoresSupported||!sameMembership(before.identities,after.identities)||state.candidateIdentities&&!sameMembership(state.candidateIdentities,after.identities))fail('CORRUPT');
 state.candidateIdentities??=after.identities;state.validationInfrastructure=after.scratch;state.approvedFingerprint=after.fingerprint;
 return manifestSha256;
}
function ready(state,digest){
 const receipt=Object.freeze({schemaVersion:1,transactionId:state.transactionId,sourceGeneration:state.source.manifest.sourceGeneration,sourceManifestSha256:state.source.manifest.manifestSha256,
  stageManifestSha256:digest,migrationId:'preserve-current-v1',minReaderVersion:1,status:'ready',journalHeadHash:sha(JSON.stringify(state.records.at(-1)))});
 readyReceipts.set(receipt,state);return receipt;
}
export async function applyStageMigration(stage,{migrationId,faultAt}={}){
 const state=stages.get(stage);if(!state)fail('INVALID');
 return serial(state,async()=>{
  await checked(state);if(state.records.at(-1)?.state!=='validated')fail('CONFLICT');
  return state.source.quiescence.barrier.withSnapshot(state.source.quiescence.receipt,async()=>{
   try{
    // Preserve-current cannot interpret a legacy durable Finance envelope. A
    // synthetic protection receipt or session reauthentication cannot waive it.
    if(migrationId!=='preserve-current-v1'||state.source.verifyPreparation||state.source.manifest.assets.some(asset=>asset.storeId==='finance'))fail('UNSUPPORTED');await assertJournalBinding(state,'validated');await state.source.verifyNative();await sourceCheck(state.source);
    for(const asset of state.source.manifest.assets)await copyAsset(state,asset);await sourceCheck(state.source);
    const {status,manifestSha256,...manifest}=state.source.manifest;manifest.stageDirectory=state.directory;
    await atomic(state,'snapshot-manifest.json',JSON.stringify(manifest),{afterRename:()=>fault(state,'rename:manifest',faultAt)});
    const digest=await candidateCheck(state);await journal(state,'migrated',faultAt);await journal(state,'ready',faultAt);await assertJournalBinding(state,'ready');await candidateCheck(state);return ready(state,digest);
   }catch(e){if(e.code==='CANCELLED')throw e;if(state.records.at(-1)?.state!=='ready')await journal(state,'failed').catch(()=>{});throw e;}
  });
 });
}

const protectionAuthorities=new WeakMap();
// Controller-private fixture integration. Public paths/receipts never enter
// these WeakMaps. All reads/writes share the stage's admission and native lease.
export function claimStageProtectionAuthority(stage){
 const state=stages.get(stage);if(!state||state.coldRecovery||!state.source.verifyPreparation)fail('INVALID');
 if(protectionAuthorities.has(stage))return protectionAuthorities.get(stage);
 const sources=new WeakMap(),destinations=new WeakMap(),issued=new Map(),decisions=new Map();
 const protectedIds=new Set(['finance','browser-login','code-billing','discovery-oauth','spaces-connections','sites-hosting','mobile-pairing']);
 async function reserve(operation,commit){return serial(state,()=>withSourceAuthority(state,async()=>{
  await checked(state);if(state.records.at(-1)?.state!=='validated')fail('CONFLICT');
  await assertJournalBinding(state,'validated');await sourceCheck(state.source);
  const result=await operation();await checked(state);await sourceCheck(state.source);await assertJournalBinding(state,'validated');if(commit)await commit(result);return result;
 }));}
 function pair(request){
  const entry=sources.get(request?.source);
  if(!entry||destinations.get(request?.destination)!==entry||request.transactionId!==state.transactionId)fail('INVALID');return entry;
 }
 async function readSource(entry,max){
  if(entry.assets.length!==1)fail('UNSUPPORTED');const asset=entry.assets[0];
  if(!Number.isSafeInteger(max)||max<1||asset.bytes<1||asset.bytes>max)fail('INVALID');
  const file=checkedFixturePath(state.source.root,path.relative(state.source.root,path.join(state.source.manifest.stageDirectory,asset.destination))),handle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
  let bytes;
  try{const before=await handle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n||before.size!==BigInt(asset.bytes)||!sameIdentity(before,state.source.identities.get(file)))fail('CORRUPT');
   bytes=Buffer.alloc(asset.bytes+1);let count=0;while(count<bytes.length){const result=await handle.read(bytes,count,bytes.length-count,null);if(!result.bytesRead)break;count+=result.bytesRead;}
   if(count!==asset.bytes||sha(bytes.subarray(0,count))!==asset.sha256||!sameIdentity(await lstat(file,{bigint:true}),before))fail('CORRUPT');return bytes.subarray(0,count);
  }catch(error){bytes?.fill(0);throw error;}finally{await handle.close();}
 }
 async function outputValid(entry,digest){
  if(!entry.seal)return digest===null;
  await checked(entry.output);const file=await checked(entry.output,'ciphertext.bin'),handle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
  try{const before=await handle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n||!sameIdentity(before,entry.seal)||before.size!==entry.seal.size||digest!==entry.seal.digest)return false;
   const hash=createHash('sha256'),buffer=Buffer.alloc(65536);let count=0;while(true){const {bytesRead}=await handle.read(buffer,0,buffer.length,null);if(!bytesRead)break;count+=bytesRead;if(BigInt(count)>before.size)return false;hash.update(buffer.subarray(0,bytesRead));}
   return BigInt(count)===before.size&&hash.digest('hex')===digest&&sameIdentity(await lstat(file,{bigint:true}),before);
  }finally{await handle.close();}
 }
 const authority=Object.freeze({
  issue:storeId=>reserve(async()=>{
   if(!protectedIds.has(storeId))fail('INVALID');
   if(issued.has(storeId))return issued.get(storeId).request;
   const assets=state.source.manifest.assets.filter(asset=>asset.storeId===storeId);if(!assets.length)fail('INVALID');
   const source=Object.freeze({}),destination=Object.freeze({}),request=Object.freeze({source,destination,transactionId:state.transactionId});
   const entry={storeId,assets,request,attempted:false,sourceIdentityDigest:sha(JSON.stringify([state.transactionId,state.source.manifest.sourceGeneration,state.source.manifest.manifestSha256,assets.map(asset=>[asset.path,asset.sha256,asset.bytes])]))};
   sources.set(source,entry);destinations.set(destination,entry);issued.set(storeId,entry);return request;
  }),
  exchange:(request,operation)=>{let completed;return reserve(async()=>{
   const entry=pair(request);completed=entry;if(entry.attempted)fail('CONFLICT');entry.attempted=true;
   let active=true,operationFailed=false,operationError;const pending=new Set();
   function start(action){
    if(!active)return Promise.reject(new StorageError('STALE_OWNER'));
    const job=Promise.resolve().then(action);pending.add(job);
    // Observe failures even when a callback neglects to await its operation.
    void job.then(()=>pending.delete(job),error=>{pending.delete(job);if(!operationFailed){operationFailed=true;operationError=error;}});
    return job;
   }
   const context=Object.freeze({storeId:entry.storeId,sourceIdentityDigest:entry.sourceIdentityDigest,
    readCiphertext:max=>start(()=>readSource(entry,max)),
    writeCiphertext:bytes=>start(async()=>{
     if(entry.writeStarted)fail('CONFLICT');entry.writeStarted=true;
     if(!Buffer.isBuffer(bytes)||!bytes.length||bytes.length>40*1024*1024)fail('INVALID');
     await checked(state);await state.source.verifyNative();await assertJournalBinding(state,'validated');
     const owned=await state.source.nativeHost.allocate(),native=inspectNativeJournalStage(owned);entry.output={native,fixture:state.fixture,directory:native.directory};
     await native.pinSource(path.basename(state.source.manifest.stageDirectory));await atomic(entry.output,'ciphertext.bin',bytes);
     const stat=await lstat(await checked(entry.output,'ciphertext.bin'),{bigint:true});entry.seal={dev:stat.dev,ino:stat.ino,size:stat.size,digest:sha(bytes)};
     if(!await outputValid(entry,entry.seal.digest))fail('CORRUPT');return entry.seal.digest;
    })});
   let result,callbackFailed=false,callbackError;
   try{const returned=operation(context);result=returned&&typeof returned.then==='function'?await returned:returned;}
   catch(error){callbackFailed=true;callbackError=error;}
   finally{
    // Context access ends with the callback, but admitted I/O still owns the
    // enclosing stage serial slot, source barrier and native lease until drained.
    active=false;await Promise.allSettled([...pending]);
   }
   if(callbackFailed)throw callbackError;if(operationFailed)throw operationError;return result;
  },async result=>{
   // Only the fixed protection adapter receipt shape becomes an observation.
   // This stage remains nonpromotable regardless of any reported decision.
   if(!result||Object.keys(result).sort().join(',')!=='ciphertextDigest,outcome,sourceIdentityDigest,storeId'||result.storeId!==completed.storeId||result.sourceIdentityDigest!==completed.sourceIdentityDigest)return;
   if(result.outcome==='reauth-required'&&completed.storeId!=='finance'&&result.ciphertextDigest===null&&!completed.writeStarted)decisions.set(completed.storeId,{entry:completed,receipt:result});
   else if(result.outcome==='reprotected'&&completed.storeId==='finance'&&completed.seal&&await outputValid(completed,result.ciphertextDigest))decisions.set(completed.storeId,{entry:completed,receipt:result});
  });},
  review:()=>reserve(async()=>{
   const stores=[...new Set(state.source.manifest.assets.filter(asset=>protectedIds.has(asset.storeId)).map(asset=>asset.storeId))].sort(),items=[];
   for(const storeId of stores){const record=decisions.get(storeId);if(!record){items.push(Object.freeze({storeId,decision:'review-required',verified:false}));continue;}const verified=await outputValid(record.entry,record.receipt.ciphertextDigest);items.push(Object.freeze({storeId,decision:verified?record.receipt.outcome:'review-unavailable',verified}));}
   return Object.freeze({status:'blocked',promotable:false,items:Object.freeze(items)});
  }),
  verify:(request,digest)=>reserve(async()=>outputValid(pair(request),digest)),
  stores:()=>reserve(async()=>Object.freeze([...new Set(state.source.manifest.assets.filter(asset=>protectedIds.has(asset.storeId)).map(asset=>asset.storeId))])),
 });
 protectionAuthorities.set(stage,authority);return authority;
}
async function readJournal(state,{strictMembership=false}={}){
 await checked(state);const directory=await checked(state,'journal'),members=await readdir(directory),files=members.filter(p=>p.endsWith('.json')).sort();
 if(strictMembership&&files.length!==members.length)fail('CORRUPT');
 if(!files.length||files.length>9)fail('CORRUPT');const records=[];
 for(const name of files){
  const record=await json(await checked(state,`journal/${name}`),{canonical:true}),prior=records.at(-1),index=records.length;
  if(Object.keys(record).sort().join(',')!=='predecessorHash,schemaVersion,sequence,sourceGeneration,sourceManifestSha256,sourceStageId,state,transactionId'||record.schemaVersion!==1||record.sequence!==index||name!==`${String(index).padStart(4,'0')}-${record.state}.json`||!hash(record.sourceManifestSha256)||!/^[a-f0-9]{32}$/.test(record.sourceStageId)||typeof record.sourceGeneration!=='string'||!record.sourceGeneration||typeof record.transactionId!=='string'||!record.transactionId||record.predecessorHash!==(prior?sha(JSON.stringify(prior)):null))fail('CORRUPT');
  if(prior&&(prior.sourceGeneration!==record.sourceGeneration||prior.transactionId!==record.transactionId||prior.sourceManifestSha256!==record.sourceManifestSha256||prior.sourceStageId!==record.sourceStageId||terminals.has(prior.state)||prior.state==='ready'))fail('CORRUPT');
  if(record.state!==states[index]&&!(index>0&&terminals.has(record.state)))fail('CORRUPT');records.push(record);
 }
 return records;
}
async function assertJournalBinding(state,terminal,receipt){
 const records=await readJournal(state,{strictMembership:true}),first=records[0],last=records.at(-1),count=states.indexOf(terminal)+1;
 if(!count||records.length!==count||records.some((record,index)=>record.state!==states[index])||first.transactionId!==state.transactionId||first.sourceGeneration!==state.source.manifest.sourceGeneration||first.sourceManifestSha256!==state.source.manifest.manifestSha256||first.sourceStageId!==path.basename(state.source.manifest.stageDirectory)||JSON.stringify(records)!==JSON.stringify(state.records))fail('CORRUPT');
 const terminalHash=sha(JSON.stringify(last));
 if(receipt&&(receipt.status!=='ready'||receipt.transactionId!==first.transactionId||receipt.sourceGeneration!==first.sourceGeneration||receipt.sourceManifestSha256!==first.sourceManifestSha256||receipt.journalHeadHash!==terminalHash))fail('CORRUPT');
 return terminalHash;
}
export async function recoverInterruptedStage(ownedStage){
 const state=ownedStages.get(ownedStage);if(!state)fail('INVALID');
 return serial(state,async()=>{
  const records=await readJournal(state),first=records[0];
  if(first.transactionId!==state.transactionId||first.sourceManifestSha256!==state.source.manifest.manifestSha256||first.sourceGeneration!==state.source.manifest.sourceGeneration)fail('CORRUPT');
  await sourceCheck(state.source);state.records=records;
  if(!terminals.has(records.at(-1).state)&&records.at(-1).state!=='ready')await journal(state,'interrupted');
  const status=state.records.at(-1).state;
  if(status==='ready'){await assertJournalBinding(state,'ready');await candidateCheck(state);}
  return Object.freeze({schemaVersion:1,transactionId:state.transactionId,sourceGeneration:first.sourceGeneration,status,journalHeadHash:sha(JSON.stringify(state.records.at(-1))),promotable:status==='ready'&&!state.coldRecovery});
 });
}
// Reacquisition is explicit and fixture-scoped. No raw path is accepted, no
// interrupted migration is replayed, and disk records never grant cutover authority.
export async function openInterruptedStage({fixtureCapability:fixture,lease,stageId}={}){
 const nativeHost=claimNativeJournalHost(fixture,lease),ownedStage=await nativeHost.reopen(stageId),native=inspectNativeJournalStage(ownedStage),provisional={fixture,directory:native.directory,native};
 return native.withLease(async()=>{
 const records=await readJournal(provisional),first=records[0];await native.pinSource(first.sourceStageId);
 const {root}=inspectFixtureCapability(fixture),sourceDirectory=checkedFixturePath(root,`stages/${first.sourceStageId}`),stored=await json(checkedFixturePath(root,`stages/${first.sourceStageId}/snapshot-manifest.json`));
 const manifest={...stored,status:'complete',manifestSha256:sha(JSON.stringify(stored))};
 if(manifest.stageDirectory!==sourceDirectory||manifest.manifestSha256!==first.sourceManifestSha256||manifest.sourceGeneration!==first.sourceGeneration)fail('CORRUPT');
 const source=await qualify({fixtureCapability:fixture,manifest}),state=makeStage(source,ownedStage,first.transactionId);state.records=records;state.coldRecovery=true;
 await recoverInterruptedStage(ownedStage);return ownedStage;
 }).catch(error=>{throw StorageError.from(error);});
}
async function fingerprint(state){
 const files=[];let bytes=0;async function walk(relative){const directory=await checked(state,relative);
 for(const name of (await readdir(directory)).sort()){const rel=relative+'/'+name,file=await checked(state,rel),stat=await lstat(file);if(stat.isDirectory())await walk(rel);else{
   if(!stat.isFile()||stat.size>256*1024*1024||files.length>=10000||(bytes+=stat.size)>1024*1024*1024)fail('UNSUPPORTED');
   const handle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));try{const digest=createHash('sha256'),buffer=Buffer.alloc(65536),opened=await handle.stat({bigint:true});let count=0;
    if(opened.nlink!==1n)fail('PATH_UNSAFE');while(true){const r=await handle.read(buffer,0,buffer.length,null);if(!r.bytesRead)break;count+=r.bytesRead;if(count>stat.size)fail('CONFLICT');digest.update(buffer.subarray(0,r.bytesRead));}
    if(count!==stat.size||!sameIdentity(await lstat(file,{bigint:true}),opened))fail('CONFLICT');files.push([rel,digest.digest('hex')]);
   }finally{await handle.close();}
  }}
 }
 for(const relative of ['data','opaque']){try{await walk(relative);}catch(e){if(e.code!=='PATH_UNSAFE')throw e;try{await lstat(path.join(state.directory,relative));throw e;}catch(missing){if(missing.code!=='ENOENT')throw e;}}}
 return sha(JSON.stringify(files));
}
async function verifyPointer(state,{recover=false}={}){
 const stored=await json(await checked(state,'profile-pointer.json'));
 if(!recover&&sha(JSON.stringify(stored))!==state.digest)fail('STALE_OWNER');
 const records=new Map(),directory=await checked(state,'pointer-history'),names=await readdir(directory);if(names.length>1024)fail('UNSUPPORTED');
 for(const name of names){if(!/^[a-f0-9-]{1,64}\.json$/.test(name))continue;const record=await json(await checked(state,`pointer-history/${name}`));
  if(record.schemaVersion!==1||record.sourceGeneration!==state.source.manifest.sourceGeneration||record.sourceManifestSha256!==state.source.manifest.manifestSha256||!state.allowedProfiles.has(record.profileDirectory)||typeof record.generation!=='string'||!record.generation||name!==record.generation+'.json'||!(record.previousHash===null||hash(record.previousHash)))fail('CORRUPT');
  records.set(sha(JSON.stringify(record)),record);
 }
 let current=stored,seen=new Set();while(current){const digest=sha(JSON.stringify(current));if(seen.has(digest)||!records.has(digest))fail('CORRUPT');seen.add(digest);
  if(current.previousHash===null){if(current.profileDirectory!==state.source.root||current.generation!==state.source.manifest.sourceGeneration)fail('CORRUPT');break;}
  current=records.get(current.previousHash);if(!current)fail('CORRUPT');
 }
 return stored;
}
async function writePointer(state,record,label,faultAt){
 await atomic(state,`pointer-history/${record.generation}.json`,JSON.stringify(record),{afterRename:()=>fault(state,`rename:${label}-record`,faultAt)});
 await atomic(state,'profile-pointer.json',JSON.stringify(record),{replace:label!=='initial',afterRename:()=>fault(state,`rename:${label}-pointer`,faultAt)});
}
export async function recoverFixtureProfilePointer(pointer){
 const state=pointers.get(pointer);if(!state)fail('INVALID');return serial(state,async()=>{
  const current=await verifyPointer(state,{recover:true});state.current=current;state.digest=sha(JSON.stringify(current));return Object.freeze({...current});
 });
}
// Read-only cold inspection. Stage IDs are locators, never promotion authority.
// A fresh fixture owner pins every referenced directory and immutable source.
export async function recoverFixtureProfilePointerCold({fixtureCapability:fixture,lease,pointerStageId,sourceStageId}={}){
 const nativeHost=claimNativeJournalHost(fixture,lease),owned=await nativeHost.reopen(pointerStageId),native=inspectNativeJournalStage(owned);
 if(typeof sourceStageId!=='string'||!/^[a-f0-9]{32}$/.test(sourceStageId)||sourceStageId===pointerStageId)fail('INVALID');
 return native.withLease(async()=>{
  await native.pinSource(sourceStageId);
  const {root}=inspectFixtureCapability(fixture),sourceDirectory=checkedFixturePath(root,`stages/${sourceStageId}`);
  const stored=await json(checkedFixturePath(root,`stages/${sourceStageId}/snapshot-manifest.json`),{canonical:true});
  const manifest={...stored,status:'complete',manifestSha256:sha(JSON.stringify(stored))};
  if(manifest.stageDirectory!==sourceDirectory)fail('CORRUPT');
  const source=await qualify({fixtureCapability:fixture,manifest});
  const state={fixture,directory:native.directory,native,source,allowedProfiles:new Set([root])};
  const directory=await checked(state,'pointer-history'),names=(await readdir(directory)).sort();if(names.length>1024)fail('UNSUPPORTED');
  const rootNames=(await readdir(await checked(state))).sort();
  const records=[],candidates=new Map();let partialCount=rootNames.filter(name=>/^\.journal-[a-f0-9-]{36}\.partial$/.test(name)).length;
  for(const name of names){
   if(/^\.journal-[a-f0-9-]{36}\.partial$/.test(name)){partialCount++;continue;}
   if(!/^[a-f0-9-]{1,64}\.json$/.test(name))fail('CORRUPT');
   const record=await json(await checked(state,`pointer-history/${name}`),{canonical:true});
   if(Object.keys(record).sort().join(',')!=='generation,previousHash,profileDirectory,schemaVersion,sourceGeneration,sourceManifestSha256,transactionId'||record.schemaVersion!==1||record.sourceGeneration!==manifest.sourceGeneration||record.sourceManifestSha256!==manifest.manifestSha256||typeof record.generation!=='string'||!record.generation||name!==`${record.generation}.json`||!(record.previousHash===null||hash(record.previousHash)))fail('CORRUPT');
   if(record.previousHash===null){if(record.profileDirectory!==root||record.generation!==manifest.sourceGeneration||record.transactionId!==null)fail('CORRUPT');}
   else if(typeof record.transactionId!=='string'||!record.transactionId)fail('CORRUPT');
   if(record.profileDirectory!==root){
    const relative=path.relative(root,record.profileDirectory).split(path.sep),id=relative[1];
    if(relative.length!==3||relative[0]!=='stages'||!/^[a-f0-9]{32}$/.test(id)||relative[2]!=='data'||path.resolve(record.profileDirectory)!==path.join(root,'stages',id,'data'))fail('CORRUPT');
    if(!candidates.has(id)){
     const candidateOwned=await nativeHost.reopen(id),candidateNative=inspectNativeJournalStage(candidateOwned),candidate={fixture,directory:candidateNative.directory,native:candidateNative,source,coldRecovery:true};
     const journal=await readJournal(candidate,{strictMembership:true});candidate.records=journal;candidate.transactionId=journal[0].transactionId;
     await assertJournalBinding(candidate,'ready');
     const cm=await candidateManifest(candidate),{status,manifestSha256,stageDirectory,...candidateData}=cm,{status:originalStatus,manifestSha256:originalHash,stageDirectory:originalDirectory,...originalData}=manifest;
     if(JSON.stringify(candidateData)!==JSON.stringify(originalData))fail('CORRUPT');
     candidates.set(id,candidate.transactionId);
    }
    if(candidates.get(id)!==record.transactionId)fail('CORRUPT');state.allowedProfiles.add(record.profileDirectory);
   }
   records.push({name,record,digest:sha(JSON.stringify(record))});
  }
  const transactions=new Set(candidates.values());
  if(records.some(({record})=>record.previousHash!==null&&!transactions.has(record.transactionId)))fail('CORRUPT');
  const byHash=new Map(records.map(row=>[row.digest,row.record]));
  for(const {record} of records){
   let node=record;const seen=new Set();
   while(node.previousHash!==null){
    const digest=sha(JSON.stringify(node));if(seen.has(digest))fail('CORRUPT');seen.add(digest);
    const previous=byHash.get(node.previousHash);if(!previous)fail('CORRUPT');
    if(node.profileDirectory===root){if(previous.profileDirectory===root||previous.transactionId!==node.transactionId)fail('CORRUPT');}
    else if(previous.profileDirectory!==root)fail('CORRUPT');
    node=previous;
   }
  }
  const current=await verifyPointer(state,{recover:true});
  let item=current;const committed=new Set();while(item){const digest=sha(JSON.stringify(item));committed.add(digest);item=item.previousHash===null?null:byHash.get(item.previousHash);if(item===undefined)fail('CORRUPT');}
  // Reread the immutable history before returning; neither a transient nor
  // a missing/different committed pointer is interpreted as a successful switch.
  if(JSON.stringify((await readdir(directory)).sort())!==JSON.stringify(names)||JSON.stringify((await readdir(await checked(state))).sort())!==JSON.stringify(rootNames))fail('CONFLICT');
  for(const row of records)if(sha(JSON.stringify(await json(await checked(state,`pointer-history/${row.name}`),{canonical:true})))!==row.digest)fail('CONFLICT');
  const reread=await json(await checked(state,'profile-pointer.json'),{canonical:true});if(sha(JSON.stringify(reread))!==sha(JSON.stringify(current)))fail('CONFLICT');
  await native.verify();await sourceCheck(source);
  return Object.freeze({current:Object.freeze({...current}),committedRecords:committed.size,orphanRecords:records.filter(row=>!committed.has(row.digest)).length,incompleteRecords:partialCount,readOnly:true});
 }).catch(error=>{throw StorageError.from(error);});
}
export async function createFixtureProfilePointer(snapshot,{readerVersion=1}={}){
 const source=snapshots.get(snapshot);if(!source||!Number.isSafeInteger(readerVersion)||readerVersion<0||readerVersion>1)fail('INVALID');
 return source.quiescence.barrier.withSnapshot(source.quiescence.receipt,async()=>{
  await source.verifyNative();await sourceCheck(source);const ownedStage=await source.nativeHost.allocate(),native=inspectNativeJournalStage(ownedStage),state={source,fixture:source.fixture,native,directory:native.directory,readerVersion,busy:false,allowedProfiles:new Set([source.root])};
  state.current={schemaVersion:1,generation:source.manifest.sourceGeneration,profileDirectory:source.root,previousHash:null,transactionId:null,sourceGeneration:source.manifest.sourceGeneration,sourceManifestSha256:source.manifest.manifestSha256};state.digest=sha(JSON.stringify(state.current));
  const pointer=Object.freeze({stageId:native.stageId,get generation(){return state.current.generation;}});state.handle=pointer;pointers.set(pointer,state);await writePointer(state,state.current,'initial');return pointer;
 }).catch(error=>{throw StorageError.from(error);});
}
function withSourceAuthority(stage,operation){
 const q=stage.source.quiescence;if(!q||!isProfileQuiescence(q.barrier))fail('STALE_OWNER');
 return q.barrier.withSnapshot(q.receipt,async()=>{await stage.source.verifyNative();return operation();});
}
export async function switchFixtureProfile(pointer,readyReceipt,{faultAt}={}){
 const state=pointers.get(pointer),stage=readyReceipts.get(readyReceipt);if(!state||!stage)fail('INVALID');
 return serial(state,()=>withSourceAuthority(stage,async()=>{
  const current=await verifyPointer(state);await checked(stage);if(state.source!==stage.source||current.generation!==readyReceipt.sourceGeneration||stage.records.at(-1)?.state!=='ready'||stage.activeCutover)fail('STALE_OWNER');
  if(state.readerVersion<readyReceipt.minReaderVersion)fail('UNSUPPORTED');
  await assertJournalBinding(stage,'ready',readyReceipt);
  if(await candidateCheck(stage)!==readyReceipt.stageManifestSha256)fail('CORRUPT');
  const baseline=stage.approvedFingerprint,next={schemaVersion:1,generation:randomUUID(),profileDirectory:path.join(stage.directory,'data'),previousHash:state.digest,transactionId:stage.transactionId,sourceGeneration:stage.source.manifest.sourceGeneration,sourceManifestSha256:stage.source.manifest.manifestSha256};
  await assertJournalBinding(stage,'ready',readyReceipt);
  state.allowedProfiles.add(next.profileDirectory);stage.activeCutover={pointer,state,old:current,generation:next.generation,baseline};await writePointer(state,next,'switch',faultAt);state.current=next;state.digest=sha(JSON.stringify(next));return Object.freeze({...next});
 }));
}
export async function planRollback(stage,{expectedGeneration}={}){
 const state=stages.get(stage),cutover=state?.activeCutover;if(!state||!cutover)fail('INVALID');
 return serial(state,async()=>{
 await checked(state);const current=await verifyPointer(cutover.state);
 if(current.generation!==expectedGeneration||expectedGeneration!==cutover.generation)fail('STALE_OWNER');
 const observed=await fingerprint(state),plan=Object.freeze({schemaVersion:1,transactionId:state.transactionId,expectedGeneration,predecessorHash:cutover.state.digest,divergent:observed!==cutover.baseline,merged:false,minReaderVersion:1});
 plans.set(plan,{stage:state,cutover,observed});return plan;
 });
}
export async function rollbackFixtureProfile(pointer,plan,{faultAt}={}){
 const state=pointers.get(pointer),prepared=plans.get(plan);if(!state||!prepared)fail('INVALID');
 return serial(state,async()=>{
  const {stage,cutover,observed}=prepared,current=await verifyPointer(state);
  if(cutover.pointer!==pointer||current.generation!==plan.expectedGeneration||state.digest!==plan.predecessorHash)fail('STALE_OWNER');
  if(state.readerVersion<plan.minReaderVersion)fail('UNSUPPORTED');if(await fingerprint(stage)!==observed)fail('CONFLICT');
  await sourceCheck(stage.source);
  const next={schemaVersion:1,generation:randomUUID(),profileDirectory:cutover.old.profileDirectory,previousHash:state.digest,transactionId:stage.transactionId,sourceGeneration:stage.source.manifest.sourceGeneration,sourceManifestSha256:stage.source.manifest.manifestSha256};
  await writePointer(state,next,'rollback',faultAt);state.current=next;state.digest=sha(JSON.stringify(next));
  return Object.freeze({...next,divergent:plan.divergent,merged:false,preservedProfiles:Object.freeze([next.profileDirectory,path.join(stage.directory,'data')]),warning:plan.divergent?'New-profile writes are retained separately and were not merged.':null});
 });
}

const supportedReader=value=>Number.isSafeInteger(value)&&value>=0&&value<=1;
// Updater-facing inspection only. The returned DTO deliberately has no entry
// in either authority WeakMap and cannot be used to cut over or roll back.
export async function validateFixtureUpdateStorage({stage,pointer,readyReceipt,readerVersion,oldReaderVersion}={}){
 const candidate=stages.get(stage),owner=pointers.get(pointer);
 if(!candidate||!owner||readyReceipts.get(readyReceipt)!==candidate||!supportedReader(readerVersion)||!supportedReader(oldReaderVersion))fail('INVALID');
 return serial(owner,()=>withSourceAuthority(candidate,async()=>{
  await checked(candidate);const current=await verifyPointer(owner);
  if(owner.source!==candidate.source||current.generation!==readyReceipt.sourceGeneration||candidate.records.at(-1)?.state!=='ready'||candidate.activeCutover||candidate.coldRecovery)fail('STALE_OWNER');
  if(Math.min(readerVersion,oldReaderVersion,owner.readerVersion)<readyReceipt.minReaderVersion)fail('UNSUPPORTED');
  await sourceCheck(candidate.source);
  await assertJournalBinding(candidate,'ready',readyReceipt);
  if(await candidateCheck(candidate)!==readyReceipt.stageManifestSha256)fail('CORRUPT');
  await assertJournalBinding(candidate,'ready',readyReceipt);
  return Object.freeze({...readyReceipt});
 }));
}
export async function validateFixtureRollbackStorage({pointer,plan,readerVersion}={}){
 const owner=pointers.get(pointer),prepared=plans.get(plan);
 if(!owner||!prepared||!supportedReader(readerVersion))fail('INVALID');
 return serial(owner,async()=>{
  const {stage,cutover,observed}=prepared,current=await verifyPointer(owner);await checked(stage);
  if(cutover.pointer!==pointer||current.generation!==plan.expectedGeneration||owner.digest!==plan.predecessorHash)fail('STALE_OWNER');
  if(Math.min(readerVersion,owner.readerVersion)<plan.minReaderVersion)fail('UNSUPPORTED');
  if(await fingerprint(stage)!==observed)fail('CONFLICT');await sourceCheck(stage.source);return Object.freeze({...plan});
 });
}
