// Private disposable preparation only. Files/JSON never confer runtime authority.
import {promises as fs,constants as FS} from 'node:fs';
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {createPreparationV3Recipe,inspectPreparationV3Batches,preparationV3Hash} from './continuation-preparation-v3.mjs';

const LIMIT=16*1024*1024,PLAN='continuation-preparation-v3-plan.json',ATTEMPT='continuation-v3-attempt.json',LEASE='.rust-host-owner.json';
const NATIVE_LEASE='.continuation-v3-finance-owner.json';
const phases=['writer','reader','finance'],outputs={writer:'continuation-v3-work-writer.json',reader:'continuation-v3-work-observation.json',finance:'continuation-v3-finance-observation.json'};
const kinds={writer:'work-writer',reader:'work-reopened',finance:'finance-reopened'},previous={reader:'writer',finance:'reader'};
const parents=new WeakMap(),children=new WeakMap(),financeInputs=new WeakMap();
const must=(v,m)=>{if(!v)throw Error('v3 preparation '+m);};
const digest=b=>createHash('sha256').update(b).digest('hex');
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).length===keys.length&&Object.keys(v).every(k=>keys.includes(k));
const hash=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const uuid=v=>typeof v==='string'&&/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(v);
const same=(a,b)=>preparationV3Hash(a)===preparationV3Hash(b);
const identity=s=>({dev:String(s.dev),ino:String(s.ino),bytes:Number(s.size),mtimeNs:String(s.mtimeNs),ctimeNs:String(s.ctimeNs)});
// Windows lstat may report dev=0 while fstat reports the real volume ID.
// Compare known devices strictly; inode/length/times remain required always.
const sameIdentity=(a,b)=>a.ino===b.ino&&a.bytes===b.bytes&&a.mtimeNs===b.mtimeNs&&a.ctimeNs===b.ctimeNs&&(a.dev==='0'||b.dev==='0'||a.dev===b.dev);
const file=(dir,phase,suffix)=>path.join(dir,`continuation-v3-${phase}-${suffix}.json`);
const metadata=new Set([PLAN,ATTEMPT,LEASE,...Object.values(outputs),...phases.flatMap(p=>['permit','entered','closed','confirmed','failed'].map(s=>`continuation-v3-${p}-${s}.json`))]);

async function inspect(target,{directory=false}={}){
 must(typeof target==='string'&&path.isAbsolute(target)&&!target.includes('\0')&&!target.split(/[\\/]/).includes('..'),'absolute canonical path required');
 target=path.resolve(target);let current=path.parse(target).root;
 for(const part of path.relative(current,target).split(path.sep).filter(Boolean)){
  current=path.join(current,part);const info=await fs.lstat(current);
  must(!info.isSymbolicLink()&&path.relative(current,await fs.realpath(current))==='','linked path forbidden');
  if(current!==target)must(info.isDirectory(),'path ancestor is not a directory');
  if(current===target&&directory)must(info.isDirectory(),'profile directory required');
 }
 return target;
}
async function absent(target){try{await fs.lstat(target);return false;}catch(e){if(e.code==='ENOENT')return true;throw e;}}
async function readHeld(target,limit,expected,acquireBytes,consumeBytes){
 await inspect(target);const before=await fs.lstat(target,{bigint:true});
 must(before.isFile()&&before.nlink===1n&&before.size<=BigInt(limit),'regular single-link file within byte bound required');
 const handle=await fs.open(target,FS.O_RDONLY|(FS.O_NOFOLLOW??0));
 try{
  const opened=await handle.stat({bigint:true});must(sameIdentity(identity(opened),identity(before)),'opened file identity changed');
  if(expected)must(same(identity(opened),expected),'held file identity/length changed');
  // Inventory can overlap path and identity checks while retaining the old
  // four-file allocation ceiling. The permit covers the entire held read.
  const releaseBytes=acquireBytes?await acquireBytes():()=>{};
  try{
  const buffer=Buffer.alloc(Number(opened.size)+1);let offset=0;
  while(offset<buffer.length){const r=await handle.read(buffer,offset,buffer.length-offset,null);if(!r.bytesRead)break;offset+=r.bytesRead;}
  must(offset===Number(opened.size)&&offset<=limit,'file length changed or bound exceeded');
  const after=await handle.stat({bigint:true});await inspect(target);const named=await fs.lstat(target,{bigint:true});
  must(after.nlink===1n&&named.nlink===1n&&sameIdentity(identity(opened),identity(after))&&sameIdentity(identity(opened),identity(named)),'file identity changed during read');
  const held={bytes:buffer.subarray(0,offset),identity:identity(opened)};
  return consumeBytes?consumeBytes(held):held;
  }finally{releaseBytes();}
 }finally{await handle.close();}
}
function parse(bytes){const text=bytes.toString('utf8');must(!bytes.includes(0)&&Buffer.from(text).equals(bytes),'UTF8 JSON required');return JSON.parse(text);}
async function readJson(target,limit=LIMIT,expected){const held=await readHeld(target,limit,expected);return{...held,value:parse(held.bytes),sha256:digest(held.bytes)};}
async function writeExclusive(target,bytes,limit=LIMIT){
 must(Buffer.isBuffer(bytes)&&bytes.length<=limit,'output byte bound exceeded');await inspect(path.dirname(target),{directory:true});
 const handle=await fs.open(target,FS.O_WRONLY|FS.O_CREAT|FS.O_EXCL|(FS.O_NOFOLLOW??0),0o600);let writtenIdentity;
 try{
  const opened=await handle.stat({bigint:true});must(opened.isFile()&&opened.nlink===1n,'exclusive output identity invalid');
  await handle.writeFile(bytes);await handle.sync();const done=await handle.stat({bigint:true});
  must(done.size===BigInt(bytes.length)&&done.nlink===1n&&done.ino===opened.ino&&done.dev===opened.dev,'exclusive output changed while writing');writtenIdentity=identity(done);
 }finally{await handle.close();}
 const held=await readHeld(target,limit,writtenIdentity);must(held.bytes.equals(bytes),'exclusive output bytes changed');return{identity:held.identity,bytes:bytes.length,sha256:digest(bytes)};
}
const writeJson=(target,value,limit)=>writeExclusive(target,Buffer.from(JSON.stringify(value)+'\n'),limit);

// Chromium stores the Windows safeStorage key under sessionData/Local State.
// Keep that directory outside the sealed Finance store and bind it to one run.
const localStateLimit = 1024 * 1024;
async function readElectronLocalState(session) {
 const state = await readJson(path.join(session, 'Local State'), localStateLimit);
 return typeof state.value?.os_crypt?.encrypted_key === 'string' && state.value.os_crypt.encrypted_key.length > 0 ? state.bytes : null;
}

export async function waitForPreparedElectronLocalState(session) {
 // safeStorage can successfully decrypt in this process before Chromium's
 // delayed preference write. A new process needs the wrapped key on disk.
 const deadline = performance.now() + 30000;
 do {
  try {
   if (await readElectronLocalState(session)) return;
  } catch (error) {
   if (error.code !== 'ENOENT') throw error;
  }
  await new Promise(resolve => setTimeout(resolve, 200));
 } while (performance.now() < deadline);
 throw Error('Prepared Electron protection state was not persisted');
}

export async function preparedElectronSession(fixtureRoot, binding, phase) {
 must(binding?.target === 'electron' && uuid(binding.sessionId), 'Electron session binding required');
 must(phase === 'prepare' || phase === 'reopen', 'unknown Electron session phase');
 await inspect(fixtureRoot, {directory:true});
 // Each prepared root belongs to one session. Keep the Chromium path short:
 // a deeply nested session can encrypt in memory yet fail to write Local State.
 let session = path.join(fixtureRoot, 's');
 const ownerFile = path.join(session, 'preparation-owner.json');
 if (phase === 'prepare') {
  await fs.mkdir(session, {mode:0o700});
  await writeJson(ownerFile, {sessionId:binding.sessionId}, 256);
  return inspect(session, {directory:true});
 }
 try {
  await inspect(session, {directory:true});
 } catch (error) {
  if (error.code !== 'ENOENT') throw error;
  // Previously sealed preparations carry the complete identity in the path.
  session = path.join(fixtureRoot, 'electron-session-' + binding.sessionId);
  await inspect(session, {directory:true});
 }
 if (session === path.dirname(ownerFile)) {
  const {value} = await readJson(ownerFile, 256);
  must(exact(value, ['sessionId']) && value.sessionId === binding.sessionId, 'prepared Chromium session owner differs');
 }
 // Only the no-window preparer's Local State is needed. A fresh browser
 // session keeps its mutable caches and partitions separate on every launch.
 const state = await readElectronLocalState(session);
 must(state, 'prepared Electron protection state missing');
 const browser = await fs.mkdtemp(path.join(fixtureRoot, 'b-'));
 await writeExclusive(path.join(browser, 'Local State'), state, localStateLimit);
 return browser;
}

export async function readPreparationV3Plan({fixtureRoot,dataDir,target}={}){
 must(['native','electron'].includes(target),'exact target required');
 await inspect(fixtureRoot,{directory:true});await inspect(dataDir,{directory:true});fixtureRoot=path.resolve(fixtureRoot);dataDir=path.resolve(dataDir);
 const rel=path.relative(fixtureRoot,dataDir).split(path.sep);must(rel.length===2&&rel[0]==='profiles'&&rel[1]&&!['.','..'].includes(rel[1]),'direct profiles/<run> profile required');
 const marker=(await readJson(path.join(fixtureRoot,'.musebench-rust-pilot-fixture.json'),4096)).value;
 must(marker.schemaVersion===1&&marker.purpose==='MuseBench disposable Rust migration fixture'&&marker.seed===20261105,'marked disposable fixture required');
 const held=await readJson(path.join(dataDir,PLAN),8192),plan=held.value,recipe=createPreparationV3Recipe();
 must(exact(plan,['schemaVersion','scope','sessionId','target','sourceSha256','recipeSha256','profile','profileId','providers','batches'])&&plan.schemaVersion===3&&plan.scope==='continuation-source-preparation-v3','closed schema3 plan fields required');
 must(uuid(plan.sessionId)&&plan.target===target&&hash(plan.sourceSha256)&&plan.recipeSha256===preparationV3Hash(recipe)&&plan.profile===dataDir&&plan.profileId==='work-finance-active120'&&plan.providers===false,'plan binding differs');
 const batches=recipe.finance.batches.map(({id,bytes,sha256,count})=>({id,bytes,sha256,count}));
 must(same(plan.batches,batches),'plan batch fields/hash/count differ');
 const binding={sessionId:plan.sessionId,target,sourceSha256:plan.sourceSha256,recipeSha256:plan.recipeSha256,planSha256:held.sha256};
 return Object.freeze({fixtureRoot,dataDir,target,plan:Object.freeze(plan),binding:Object.freeze(binding),planSha256:held.sha256});
}

// This local continuity check supplements, and cannot replace, the Rust root's
// retained process-handle and the outer supervisor's original Job verification.
async function captureNativeOwner(c,host){
 must(host&&typeof host.generation==='string'&&host.generation&&typeof host.profileCapability==='string'&&host.profileCapability&&typeof host.hostCapability==='string'&&host.hostCapability,'inherited native host context required');
 const parent=await readHeld(path.join(c.dataDir,'.rust-profile-owner.json'),8192),worker=await readHeld(path.join(c.dataDir,LEASE),8192);
 const pv=parse(parent.bytes),wv=parse(worker.bytes);
 must(pv.schemaVersion===1&&pv.capability===host.profileCapability&&pv.generation===host.generation&&pv.dataDir===c.dataDir&&Number.isSafeInteger(pv.pid)&&pv.pid>0,'inherited native profile owner differs');
 must(wv.schemaVersion===1&&wv.capability===host.hostCapability&&wv.generation===host.generation&&wv.dataDir===c.dataDir&&wv.pid===process.pid,'native host lease differs');
 process.kill(pv.pid,0);
 const lockPath=path.join(c.dataDir,'.musebench-pilot-owner.lock');await inspect(lockPath);
 const lock=await fs.lstat(lockPath,{bigint:true});must(lock.isFile()&&lock.nlink===1n,'native lock identity unavailable');
 return {parent,worker,lockIdentity:identity(lock)};
}
async function verifyNativeLock(dataDir,expected){
 must(expected&&typeof expected==='object','native lock identity missing');const lockPath=path.join(dataDir,'.musebench-pilot-owner.lock');await inspect(lockPath);
 const lock=await fs.lstat(lockPath,{bigint:true});must(lock.isFile()&&lock.nlink===1n&&sameIdentity(identity(lock),expected),'native profile lock identity changed');
}
async function verifyNativeOwner(c,evidence){
 const parent=await readHeld(path.join(c.dataDir,'.rust-profile-owner.json'),8192,evidence.parent.identity),worker=await readHeld(path.join(c.dataDir,LEASE),8192,evidence.worker.identity);
 must(parent.bytes.equals(evidence.parent.bytes)&&worker.bytes.equals(evidence.worker.bytes),'native owner records changed');await verifyNativeLock(c.dataDir,evidence.lockIdentity);
}

export async function createPreparationV3Attempt(options){
 const context=await readPreparationV3Plan(options),entries=await fs.readdir(context.dataDir);
 must(entries.length===1&&entries[0]===PLAN,'fresh profile with only fixed plan required');
 const attemptId=randomUUID(),marker={schemaVersion:3,scope:'continuation-v3-exclusive-attempt',attemptId,binding:context.binding};
 const written=await writeJson(path.join(context.dataDir,ATTEMPT),marker,8192),cap=Object.freeze({attemptId});
 parents.set(cap,{...context,attemptId,attemptSha256:written.sha256,state:'initial',closedHash:null});return cap;
}
function parent(cap){const value=parents.get(cap);must(value,'private parent attempt capability required');must(value.state!=='failed','attempt failed; no resume');return value;}
function child(cap,phase){const value=children.get(cap);must(value,'private phase capability required');must(value.state==='active','phase failed or already closed');if(phase)must(value.phase===phase,'wrong source phase');return value;}
const requireState=(c,state)=>must(c.state===state,'phase transition failed or ownership changed');
async function noFailures(dataDir){for(const phase of phases)must(await absent(file(dataDir,phase,'failed')),'attempt failed; no resume');}
async function validateAttempt(c){await noFailures(c.dataDir);const current=await readPreparationV3Plan(c),attempt=await readJson(path.join(c.dataDir,ATTEMPT),8192);must(same(current.binding,c.binding)&&attempt.sha256===c.attemptSha256,'attempt/plan binding changed');return current;}

export async function issuePreparationV3Permit(cap,{phase}={}){
 const c=parent(cap);must(phases.includes(phase),'unsupported preparation phase');
 must(c.state===(phase==='writer'?'initial':previous[phase]+'_confirmed'),'phase predecessor not normally closed/confirmed');c.state='issuing';
 try{
  await validateAttempt(c);requireState(c,'issuing');const nonce=randomUUID(),permit={schemaVersion:3,scope:'continuation-v3-parent-phase-permit',phase,nonce,attemptId:c.attemptId,attemptSha256:c.attemptSha256,binding:c.binding,previousClosedSha256:c.closedHash};
  const written=await writeJson(file(c.dataDir,phase,'permit'),permit,8192);requireState(c,'issuing');c.state=phase+'_issued';c.permit=permit;c.permitSha256=written.sha256;return Object.freeze({phase,nonce});
 }catch(e){c.state='failed';throw e;}
}

// Persistent state is not a recoverable parent capability. Only the original
// parent may issue a next permit after its real supervisor verified closure.
export async function enterPreparationV3Phase({phase,nonce,nativeHost,...options}={}){
 must(phases.includes(phase)&&uuid(nonce),'fixed phase and owned nonce required');const c=await readPreparationV3Plan(options);await noFailures(c.dataDir);
 const native=phase==='finance'&&c.binding.target==='native';
 must(native?nativeHost!==undefined:nativeHost===undefined,'native Finance host scope mismatch');
 const nativeEvidence=native?await captureNativeOwner(c,nativeHost):null;
 const attempt=await readJson(path.join(c.dataDir,ATTEMPT),8192),permit=await readJson(file(c.dataDir,phase,'permit'),8192);
 must(exact(attempt.value,['schemaVersion','scope','attemptId','binding'])&&attempt.value.schemaVersion===3&&attempt.value.scope==='continuation-v3-exclusive-attempt'&&uuid(attempt.value.attemptId)&&same(attempt.value.binding,c.binding),'attempt plan binding changed');
 const p=permit.value;must(exact(p,['schemaVersion','scope','phase','nonce','attemptId','attemptSha256','binding','previousClosedSha256'])&&p.schemaVersion===3&&p.scope==='continuation-v3-parent-phase-permit'&&p.phase===phase&&p.nonce===nonce&&p.attemptId===attempt.value.attemptId&&p.attemptSha256===attempt.sha256&&same(p.binding,c.binding),'phase permit/plan binding mismatch');
 if(native)must(await absent(path.join(c.dataDir,NATIVE_LEASE)),'native phase already owned');
 else for(const owner of [LEASE,'.rust-profile-owner.json','.musebench-pilot-owner.lock',NATIVE_LEASE])must(await absent(path.join(c.dataDir,owner)),'profile owner conflict');
 if(phase==='writer'){
  must(p.previousClosedSha256===null,'writer predecessor mismatch');const allowed=new Set([PLAN,ATTEMPT,`continuation-v3-writer-permit.json`]);
  must((await fs.readdir(c.dataDir)).every(e=>allowed.has(e)),'writer profile changed before fresh admission');
 }else{
  const ack=await readJson(file(c.dataDir,previous[phase],'confirmed'),8192),prior=await readJson(file(c.dataDir,previous[phase],'closed'));
  must(ack.value.closedSha256===p.previousClosedSha256&&prior.sha256===p.previousClosedSha256&&ack.value.attemptId===p.attemptId&&same(ack.value.binding,c.binding),'reader predecessor confirmation mismatch');
  if(native)await verifyNativeOwner(c,nativeEvidence);
  must(same(await inventory(c.dataDir,native),prior.value.inventory),'persisted Work inventory changed before reader');
 }
 const owner={pid:process.pid,nonce,phase,attemptId:p.attemptId,startedAt:new Date().toISOString(),...(native?{nativeLockIdentity:nativeEvidence.lockIdentity}: {})};
 const leaseName=native?NATIVE_LEASE:LEASE;
 const entered=await writeJson(file(c.dataDir,phase,'entered'),{schemaVersion:3,owner,binding:c.binding,permitSha256:permit.sha256},8192);
 const leaseBytes=Buffer.from(JSON.stringify({schemaVersion:3,scope:'continuation-v3-source-owner',dataDir:c.dataDir,...owner,binding:c.binding})+'\n');
 const lease=await writeExclusive(path.join(c.dataDir,leaseName),leaseBytes,8192),admission=Object.freeze({phase});
 children.set(admission,{...c,nativeEvidence,leaseName,attemptId:p.attemptId,attemptSha256:attempt.sha256,permitSha256:permit.sha256,enteredSha256:entered.sha256,previousClosedSha256:p.previousClosedSha256,phase,owner,state:'active',lease,leaseBytes,sourceClaimed:false,outputAttempted:false,receipt:null});return admission;
}

export function getPreparationV3Context(admission,phase){const c=child(admission,phase);return Object.freeze({fixtureRoot:c.fixtureRoot,dataDir:c.dataDir,binding:c.binding,attemptId:c.attemptId,phase:c.phase,owner:Object.freeze({...c.owner})});}
export function claimPreparationV3Source(admission,phase){
 const c=child(admission,phase);must(!c.sourceClaimed&&!c.outputAttempted,'one-use source operation already claimed');c.sourceClaimed=true;
 return getPreparationV3Context(admission,phase);
}
export async function validatePreparationV3Context(admission,phase){
 const c=child(admission,phase);await validateAttempt(c);
 if(c.nativeEvidence)await verifyNativeOwner(c,c.nativeEvidence);
 const lease=await readHeld(path.join(c.dataDir,c.leaseName),8192,c.lease.identity);must(lease.bytes.equals(c.leaseBytes),'source owner lease changed');
 const entered=await readJson(file(c.dataDir,c.phase,'entered'),8192),permit=await readJson(file(c.dataDir,c.phase,'permit'),8192);
 must(entered.sha256===c.enteredSha256&&permit.sha256===c.permitSha256,'source phase admission changed');
 if(c.phase==='writer'){
  const allowed=new Set([PLAN,ATTEMPT,LEASE,'continuation-v3-writer-permit.json','continuation-v3-writer-entered.json']);
  must((await fs.readdir(c.dataDir)).every(name=>allowed.has(name)),'fresh writer profile changed before source construction');
 }else{
  const prior=await readJson(file(c.dataDir,previous[c.phase],'closed'));must(prior.sha256===c.previousClosedSha256&&same(await inventory(c.dataDir,!!c.nativeEvidence),prior.value.inventory),'source inventory changed before reader/Finance construction');
 }
 return getPreparationV3Context(admission,phase);
}
function observation(c,observed){return{schemaVersion:3,scope:'continuation-v3-source-file-observation',binding:c.binding,attemptId:c.attemptId,phase:c.phase,owner:c.owner,observed};}
export async function describePreparationV3Observation(admission,observed){const c=child(admission),bytes=Buffer.from(JSON.stringify(observation(c,observed))+'\n');return{bytes:bytes.length};}
export async function writePreparationV3Observation(admission,observed){
 const c=child(admission);must(!c.outputAttempted,'observation already attempted');c.outputAttempted=true;
 try{
  await validateAttempt(c);requireState(c,'active');
  const written=await writeJson(path.join(c.dataDir,outputs[c.phase]),observation(c,observed));
  const receipt={schemaVersion:3,scope:'continuation-v3-file-receipt',binding:c.binding,attemptId:c.attemptId,phase:c.phase,nonce:c.owner.nonce,kind:kinds[c.phase],...written};
  must(Buffer.byteLength(JSON.stringify(receipt))<128*1024,'wire receipt bound exceeded');requireState(c,'active');c.receipt=receipt;return structuredClone(receipt);
 }catch(e){c.state='failed';throw e;}
}

async function inventory(dataDir,native=false){
 const result=[],pending=[];let total=0,queued=0,activeBytes=0;const waiters=[];
 // Eight paths can be checked concurrently, but at most four held reads may
 // allocate bytes. No path, identity, length, hashing or ordering check is reused.
 const acquireBytes=async()=>{
  if(activeBytes>=4)await new Promise(resolve=>waiters.push(resolve));else activeBytes++;
  let released=false;return()=>{if(released)return;released=true;const next=waiters.shift();if(next)next();else activeBytes--;};
 };
 async function flush(){
  const settled=await pending.shift();if(settled.error)throw settled.error;
  const row=settled.value;total+=row.bytes;must(total<=2*1024*1024*1024,'inventory total byte bound');result.push(row);
  if(result.length%1000===0)console.error(`work-preparation-v3: stage=inventory files=${result.length}`);
 }
 async function enqueue(rel,target){
  must(queued<100000,'inventory file count bound');queued++;
  if(pending.length>=8)await flush();
  pending.push(readHeld(target,64*1024*1024,undefined,acquireBytes,held=>({relative:rel,bytes:held.bytes.length,sha256:digest(held.bytes),identity:held.identity})).then(value=>({value})).catch(error=>({error:error??Error('inventory read failed')})));
 }
 async function walk(relative=''){
  const dir=path.join(dataDir,relative);
  await inspect(dir,{directory:true});
  const entries=await fs.readdir(dir,{withFileTypes:true});
  entries.sort((a,b)=>a.name<b.name?-1:a.name>b.name?1:0);
  for(const entry of entries){
   const name=entry.name;
   if(!relative&&(metadata.has(name)||native&&[NATIVE_LEASE,'.rust-profile-owner.json','.musebench-pilot-owner.lock'].includes(name)))continue;
   const rel=relative?relative+'/'+name:name;
   // Dirents choose the operation only. Both paths validate the name and all
   // ancestors again before opening the directory or the held file.
   if(entry.isDirectory())await walk(rel);
   else await enqueue(rel,path.join(dataDir,rel));
  }
 }
 try{await walk();while(pending.length)await flush();return result;}
 catch(error){await Promise.allSettled(pending);throw error;}
}

export async function closePreparationV3Phase(admission,receipt){
 const c=child(admission);must(c.receipt&&same(receipt,c.receipt),'exact written receipt required');c.state='closing';
 try{
  console.error('work-preparation-v3: stage=close-validate');await validateAttempt(c);requireState(c,'closing');if(c.nativeEvidence)await verifyNativeOwner(c,c.nativeEvidence);console.error('work-preparation-v3: stage=inventory-start');const stores=await inventory(c.dataDir,!!c.nativeEvidence);console.error('work-preparation-v3: stage=inventory-complete');requireState(c,'closing');
  const lease=await readHeld(path.join(c.dataDir,c.leaseName),8192,c.lease.identity);requireState(c,'closing');must(lease.bytes.equals(c.leaseBytes),'source owner lease changed');
  // A failed exclusive write/sync/readback must leave the exact lease intact.
  console.error('work-preparation-v3: stage=close-receipt');await writeJson(file(c.dataDir,c.phase,'closed'),{schemaVersion:3,scope:'continuation-v3-local-close-only',binding:c.binding,attemptId:c.attemptId,owner:c.owner,receipt:c.receipt,inventory:stores,runtimeAuthority:false});requireState(c,'closing');
  const currentLease=await readHeld(path.join(c.dataDir,c.leaseName),8192,c.lease.identity);requireState(c,'closing');must(currentLease.bytes.equals(c.leaseBytes),'source owner lease changed before release');
  console.error('work-preparation-v3: stage=lease-release');await fs.unlink(path.join(c.dataDir,c.leaseName));requireState(c,'closing');c.state='locally_closed';
 }catch(e){c.state='failed';throw e;}
}
export async function failPreparationV3Phase(admission,error){
 const c=children.get(admission);must(c,'private phase capability required');c.state='failed';
 const target=file(c.dataDir,c.phase,'failed');if(await absent(target))await writeJson(target,{schemaVersion:3,scope:'continuation-v3-failed-attempt',binding:c.binding,attemptId:c.attemptId,owner:c.owner,status:'unknown',error:String(error?.message??error).slice(0,500)},8192);
 // Retain any still-owned lease and partial files; never recreate a released
 // lease or claim successful release. Failure markers permanently block resume.
}

// Read-only admission of a completed native preparation. Authority to issue
// permits stays with its original parent. The native app verifies all control
// records again and pins the store inventory before it can attach either panel.
export async function verifyPreparedNativeWorkFinance({fixtureRoot,dataDir,sessionId,sourceSha256,finalSha256}){
 await verifyPreparedWorkFinanceFiles({fixtureRoot,dataDir,sessionId,sourceSha256,finalSha256},'native');
}

// File continuity only, never source/Job authority or a runtime owner. Electron
// keeps its original work/finance layout and has no native profile lease to omit.
export async function verifyPreparedElectronWorkFinance(options){
 return verifyPreparedWorkFinanceFiles(options,'electron');
}
// Private in-process handoff only. The witness must retain the actual exclusive
// .rust-host-owner.json handle and compare that one named file's identity/bytes.
// A JSON lock claim or a generic lock-file exclusion cannot supply this join.
export async function verifyPreparedElectronWorkFinanceUnderLease(options,verifyOwnedLease){
 must(typeof verifyOwnedLease==='function','held original lease witness required');
 let original;
 const inspectLease=async()=>{
  const witness=await verifyOwnedLease();
  must(witness?.handle&&typeof witness.handle.stat==='function'&&typeof witness.handle.read==='function'&&Buffer.isBuffer(witness.bytes)&&witness.bytes.length>0&&witness.bytes.length<=8192,'actual held original lease required');
  const target=path.join(options.dataDir,LEASE);await inspect(target);
  const held=await witness.handle.stat({bigint:true}),named=await fs.lstat(target,{bigint:true});
  must(held.isFile()&&held.nlink===1n&&named.isFile()&&named.nlink===1n&&sameIdentity(identity(held),identity(named))&&held.size===BigInt(witness.bytes.length),'held original lease identity differs');
  if(original)must(original.handle===witness.handle&&original.bytes.equals(witness.bytes)&&sameIdentity(original.identity,identity(held)),'held original lease replaced');
  const bytes=Buffer.alloc(witness.bytes.length+1),read=await witness.handle.read(bytes,0,bytes.length,0);
  must(read.bytesRead===witness.bytes.length&&bytes.subarray(0,read.bytesRead).equals(witness.bytes),'held original lease bytes differ');
  original??={handle:witness.handle,bytes:Buffer.from(witness.bytes),identity:identity(held)};
 };
 return verifyPreparedWorkFinanceFiles(options,'electron',inspectLease);
}
async function verifyPreparedWorkFinanceFiles({fixtureRoot,dataDir,sessionId,sourceSha256,finalSha256},target,verifyOwnedLease){
 if(verifyOwnedLease)await verifyOwnedLease();
 const {binding}=await readPreparationV3Plan({fixtureRoot,dataDir,target});
 must(binding.sessionId===sessionId && binding.sourceSha256===sourceSha256 && hash(finalSha256),'measurement binding differs');
 await noFailures(dataDir);
 must((verifyOwnedLease||await absent(path.join(dataDir,LEASE))) && await absent(path.join(dataDir,NATIVE_LEASE)),'source owner remains');
 if(target==='electron')for(const name of ['.rust-profile-owner.json','.musebench-pilot-owner.lock'])must(await absent(path.join(dataDir,name)),'profile owner remains');
 const attempt=await readJson(path.join(dataDir,ATTEMPT),8192);
 const attemptId=attempt.value.attemptId;
 must(uuid(attemptId) && same(attempt.value.binding,binding),'attempt identity differs');
 let lastClosed=null,finalInventory;const observations=[];
 for(const phase of phases){
  const permit=await readJson(file(dataDir,phase,'permit'),8192);
  const entered=await readJson(file(dataDir,phase,'entered'),8192);
  const closed=await readJson(file(dataDir,phase,'closed'));
  const confirmed=await readJson(file(dataDir,phase,'confirmed'),8192);
  for(const {value} of [permit,closed,confirmed]){
   must(value.schemaVersion===3 && value.attemptId===attemptId && same(value.binding,binding),'phase attempt changed');
  }
  must(permit.value.phase===phase && permit.value.attemptSha256===attempt.sha256 && permit.value.previousClosedSha256===lastClosed,'phase predecessor differs');
  const owner=entered.value.owner, v=closed.value, receipt=v.receipt;
  must(entered.value.schemaVersion===3 && same(entered.value.binding,binding) && entered.value.permitSha256===permit.sha256 && same(v.owner,owner) && v.scope==='continuation-v3-local-close-only' && v.runtimeAuthority===false,'local close changed');
  must(receipt.phase===phase && receipt.kind===kinds[phase] && receipt.nonce===permit.value.nonce && receipt.attemptId===attemptId && same(receipt.binding,binding),'output receipt differs');
  const output=await readHeld(path.join(dataDir,outputs[phase]),LIMIT,receipt.identity);
  must(output.bytes.length===receipt.bytes && digest(output.bytes)===receipt.sha256,'source observation changed');
  if(target==='electron')observations.push({phase,bytes:output.bytes.length,sha256:receipt.sha256});
  must(confirmed.value.scope==='continuation-v3-parent-confirmed-local-phase' && confirmed.value.closedSha256===closed.sha256 && confirmed.value.runtimeAuthority===false,'parent confirmation changed');
  if(phase==='finance')must(confirmed.sha256===finalSha256,'final confirmation changed');
  lastClosed=closed.sha256;
  finalInventory=v.inventory;
 }
 must(same(await inventory(dataDir,target==='native'),finalInventory),'prepared source inventory changed');
 await noFailures(dataDir);
 if(target==='native')return; // Preserve the existing native verifier's void API.
 for(const name of [NATIVE_LEASE,'.rust-profile-owner.json','.musebench-pilot-owner.lock',...(verifyOwnedLease?[]:[LEASE])])must(await absent(path.join(dataDir,name)),'profile owner remains');
 const current=await readPreparationV3Plan({fixtureRoot,dataDir,target});must(same(current.binding,binding),'preparation plan changed during verification');
 if(verifyOwnedLease)await verifyOwnedLease();
 return {binding,attemptId,finalSha256,observations,inventory:{files:finalInventory.length,bytes:finalInventory.reduce((sum,f)=>sum+f.bytes,0),sha256:preparationV3Hash(finalInventory)}};
}

export async function confirmPreparationV3Phase(cap,{phase,receipt,verifyClosed}={}){
 const c=parent(cap);must(phases.includes(phase)&&c.state===phase+'_issued','phase not issued or already confirmed');
 const confirming=phase+'_confirming';c.state=confirming;
 try{
  must(typeof verifyClosed==='function','parent source-owned closure verifier required');await validateAttempt(c);requireState(c,confirming);
  const closed=await readJson(file(c.dataDir,phase,'closed')),v=closed.value;
  requireState(c,confirming);
  must(exact(v,['schemaVersion','scope','binding','attemptId','owner','receipt','inventory','runtimeAuthority'])&&v.schemaVersion===3&&v.scope==='continuation-v3-local-close-only'&&v.runtimeAuthority===false&&v.attemptId===c.attemptId&&same(v.binding,c.binding)&&same(v.receipt,receipt)&&v.owner.nonce===c.permit.nonce&&v.owner.phase===phase&&Number.isSafeInteger(v.owner.pid)&&v.owner.pid>0,'closed receipt identity/binding mismatch');
  // The parent supplies its actual owned Job/process verifier, not child JSON
  // booleans. Unit tests use an explicitly labelled double for this seam.
  const proof=await verifyClosed(Object.freeze(structuredClone(v.owner)));
  requireState(c,confirming);await noFailures(c.dataDir);requireState(c,confirming);
  must(exact(proof,['normalExit','jobEmpty','processIdentityMatches'])&&Object.values(proof).every(x=>x===true),'normal owner closure unknown');
  must(await absent(path.join(c.dataDir,LEASE))&&await absent(path.join(c.dataDir,NATIVE_LEASE)),'owner lease release unknown');requireState(c,confirming);
  const native=phase==='finance'&&c.binding.target==='native';
  if(native){must(await absent(path.join(c.dataDir,'.rust-profile-owner.json')),'profile owner release unknown');await verifyNativeLock(c.dataDir,v.owner.nativeLockIdentity);}
  must(same(await inventory(c.dataDir,native),v.inventory),'source inventory changed after closure');requireState(c,confirming);
  must(exact(receipt,['schemaVersion','scope','binding','attemptId','phase','nonce','kind','identity','bytes','sha256'])&&receipt.schemaVersion===3&&receipt.scope==='continuation-v3-file-receipt'&&same(receipt.binding,c.binding)&&receipt.attemptId===c.attemptId&&receipt.phase===phase&&receipt.nonce===c.permit.nonce&&receipt.kind===kinds[phase]&&Number.isSafeInteger(receipt.bytes)&&receipt.bytes<=LIMIT&&hash(receipt.sha256),'output receipt binding mismatch');
  const output=await readJson(path.join(c.dataDir,outputs[phase]),LIMIT,receipt.identity),o=output.value;
  requireState(c,confirming);
  must(output.bytes.length===receipt.bytes&&output.sha256===receipt.sha256,'output hash/length mismatch');
  must(exact(o,['schemaVersion','scope','binding','attemptId','phase','owner','observed'])&&o.schemaVersion===3&&o.scope==='continuation-v3-source-file-observation'&&same(o.binding,c.binding)&&o.attemptId===c.attemptId&&o.phase===phase&&same(o.owner,v.owner),'observation phase/binding changed');
  await noFailures(c.dataDir);requireState(c,confirming);
  await writeJson(file(c.dataDir,phase,'confirmed'),{schemaVersion:3,scope:'continuation-v3-parent-confirmed-local-phase',attemptId:c.attemptId,binding:c.binding,closedSha256:closed.sha256,runtimeAuthority:false},8192);requireState(c,confirming);
  c.state=phase+'_confirmed';c.closedHash=closed.sha256;return{observed:o.observed,receipt:structuredClone(receipt),inventory:v.inventory,runtimeAuthority:false};
 }catch(e){c.state='failed';throw e;}
}

// This finite held-input capability is private to Electron preparation. It is
// not a native file grant, arbitrary path reader or caller-attested CSV array.
export async function takePreparationV3FinanceInputs(admission){
 const c=child(admission,'finance');must(c.binding.target==='electron'||c.binding.target==='native'&&c.nativeEvidence,'owned Finance inputs required');must(!c.inputsClaimed,'Finance input set already claimed');c.inputsClaimed=true;
 const held=[],batches=[];let failure;
 try{
  await validateAttempt(c);requireState(c,'active');const recipe=createPreparationV3Recipe();
  for(let i=0;i<3;i++){
   const target=path.join(c.fixtureRoot,'work-golden',`finance-${i+1}.csv`);await inspect(target);
   const named=await fs.lstat(target,{bigint:true});must(named.isFile()&&named.nlink===1n&&named.size<=2n*1024n*1024n,'Finance input regular single-link byte bound required');
   const handle=await fs.open(target,FS.O_RDONLY|(FS.O_NOFOLLOW??0));held.push({handle,target,identity:identity(named)});
   const opened=await handle.stat({bigint:true});must(sameIdentity(identity(opened),identity(named))&&opened.nlink===1n,'Finance input held identity changed');
   const bytes=Buffer.alloc(Number(opened.size)+1);let offset=0;
   while(offset<bytes.length){const r=await handle.read(bytes,offset,bytes.length-offset,null);if(!r.bytesRead)break;offset+=r.bytesRead;}
   const actual=bytes.subarray(0,offset),csv=actual.toString('utf8'),expected=recipe.finance.batches[i];
   must(offset===Number(opened.size)&&offset===expected.bytes&&digest(actual)===expected.sha256&&!actual.includes(0)&&Buffer.from(csv).equals(actual),'Finance input batch bytes/hash/UTF8 mismatch');
   batches.push({id:expected.id,csv});requireState(c,'active');
  }
  inspectPreparationV3Batches(batches);
  for(const h of held){await inspect(h.target);const current=await h.handle.stat({bigint:true}),named=await fs.lstat(h.target,{bigint:true});must(current.nlink===1n&&named.nlink===1n&&sameIdentity(h.identity,identity(current))&&sameIdentity(identity(current),identity(named)),'Finance input changed during validation');}
 }catch(e){failure=e;}
 for(const h of held)try{await h.handle.close();}catch(e){failure??=e;}
 if(failure){await failPreparationV3Phase(admission,failure);throw failure;}
 requireState(c,'active');const cap=Object.freeze({});financeInputs.set(cap,{admission,batches,consumed:false});return cap;
}

export function consumePreparationV3FinanceInputs(admission,cap){
 child(admission,'finance');const value=financeInputs.get(cap);must(value&&value.admission===admission,'private phase-bound Finance input capability required');must(!value.consumed,'Finance input capability already consumed');
 value.consumed=true;const result=value.batches;value.batches=null;return result;
}

export async function assertPreparationV3FinanceStoreAbsent(admission){
 const c=child(admission,'finance');must(c.binding.target==='electron'||c.binding.target==='native'&&c.nativeEvidence,'owned Finance store required');await validateAttempt(c);requireState(c,'active');
 const dir=c.binding.target==='native'?path.join(c.dataDir,'finance'):path.join(c.dataDir,'work','finance');
 if(c.binding.target==='electron')await inspect(path.join(c.dataDir,'work'),{directory:true});
 if(!await absent(dir)){await inspect(dir,{directory:true});must((await fs.readdir(dir)).length===0,'existing Finance store or partial writer refused');}requireState(c,'active');
}
