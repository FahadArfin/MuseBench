// Private fixture consistency only. No held-lease witness, process authentication or execution admission.
import {open,lstat,realpath} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {validateMeasurementRunPlan} from './continuation-measurement-contract2.mjs';

const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const must=(ok,message)=>{if(!ok)throw Error(message);};
const digest=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
const text=value=>typeof value==='string'&&value.length>0&&Buffer.byteLength(value)<=160&&!/[\x00-\x1f\x7f]/.test(value);
const freeze=value=>{if(value&&typeof value==='object'){for(const child of Object.values(value))freeze(child);Object.freeze(value);}return value;};
function exact(value,fields){
 if(!value||typeof value!=='object'||Array.isArray(value)||![Object.prototype,null].includes(Object.getPrototypeOf(value))||Object.getOwnPropertySymbols(value).length)return false;
 const descriptors=Object.getOwnPropertyDescriptors(value);
 return Object.keys(descriptors).length===fields.length&&fields.every(key=>Object.hasOwn(descriptors,key)&&Object.hasOwn(descriptors[key],'value')&&descriptors[key].enumerable);
}
function parse(bytes){let value;try{value=new TextDecoder('utf-8',{fatal:true}).decode(bytes);}catch{throw Error('Invalid source binding UTF-8');}return JSON.parse(value);}
export function sameSourceFileIdentity(a,b){return typeof a?.ino==='bigint'&&a.ino>0n&&typeof b?.ino==='bigint'&&b.ino>0n&&a.ino===b.ino&&typeof a.dev==='bigint'&&a.dev>=0n&&typeof b.dev==='bigint'&&b.dev>=0n&&(a.dev===0n||b.dev===0n||a.dev===b.dev);}
async function inspect(file,directory=false){
 let current=path.parse(file).root;
 for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){
  current=path.join(current,part);const info=await lstat(current,{bigint:true});
  must(!info.isSymbolicLink(),'Linked source binding file or directory');
  if(current===file){must(directory?info.isDirectory():info.isFile()&&info.nlink===1n,'Source binding requires a single-link regular file');return info;}
  must(info.isDirectory(),'Invalid source binding ancestor');
 }
 throw Error('Invalid source binding path');
}
async function readBounded(file,limit){
 const named=await inspect(file),handle=await open(file,'r');
 try{
  const opened=await handle.stat({bigint:true});must(sameSourceFileIdentity(named,opened)&&opened.nlink===1n&&opened.size<=BigInt(limit),'Invalid bounded source binding file');
  const buffer=Buffer.alloc(limit+1),{bytesRead}=await handle.read(buffer,0,buffer.length,0),final=await handle.stat({bigint:true}),again=await inspect(file);
  must(bytesRead<=limit&&BigInt(bytesRead)===final.size&&opened.size===final.size&&opened.mtimeNs===final.mtimeNs&&sameSourceFileIdentity(opened,final)&&sameSourceFileIdentity(final,again),'Source binding file changed or exceeded byte bound');
  return buffer.subarray(0,bytesRead);
 }finally{await handle.close();}
}

export async function readContinuationSourceBinding(input,{expectedTarget='native'}={}){
 must(['native','electron'].includes(expectedTarget),'Unsupported fixed source target');
 must(exact(input,['fixtureRoot','dataDir','planFileSha256','sourceOwner','applicationOwner','phaseId']),'Exact private source binding fields required');
 must(exact(input.sourceOwner,['id','generation'])&&exact(input.applicationOwner,['id','generation','pid','createdAt']),'Exact source/application owner fields required');
 const supplied=structuredClone(input),{sourceOwner,applicationOwner}=supplied;
 must([sourceOwner.id,sourceOwner.generation,applicationOwner.id,applicationOwner.generation,supplied.phaseId].every(text)&&digest(supplied.planFileSha256),'Invalid source binding identity');
 must(Number.isSafeInteger(applicationOwner.pid)&&applicationOwner.pid>0&&typeof applicationOwner.createdAt==='string'&&/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(applicationOwner.createdAt)&&new Date(applicationOwner.createdAt).toISOString()===applicationOwner.createdAt,'Invalid application producer identity');
 const {fixtureRoot,dataDir}=supplied;
 must(typeof fixtureRoot==='string'&&path.isAbsolute(fixtureRoot)&&path.resolve(fixtureRoot)===fixtureRoot&&typeof dataDir==='string'&&path.isAbsolute(dataDir)&&path.resolve(dataDir)===dataDir,'Canonical absolute fixture profile paths required');
 await inspect(fixtureRoot,true);must(await realpath(fixtureRoot)===fixtureRoot,'Canonical fixture root required');
 const relative=path.relative(fixtureRoot,dataDir),parts=relative.split(path.sep);
 must(parts.length===2&&parts[0]==='profiles'&&parts[1]&&parts[1]!=='.'&&parts[1]!=='..'&&!path.isAbsolute(relative),'Fixture profile must be profiles/<owned run>');
 await inspect(dataDir,true);must(await realpath(dataDir)===dataDir,'Canonical fixture profile required');
 const markerFile=path.join(fixtureRoot,'.musebench-rust-pilot-fixture.json'),markerBytes=await readBounded(markerFile,4096),marker=parse(markerBytes);
 must(marker?.schemaVersion===1&&marker.purpose==='MuseBench disposable Rust migration fixture'&&marker.seed===20261105,'Invalid disposable fixture marker');
 const ownerFile=path.join(dataDir,'.rust-host-owner.json'),ownerBytes=await readBounded(ownerFile,4096),owner=parse(ownerBytes);
 must(exact(owner,['schemaVersion','generation','dataDir','capability','pid'])&&owner.schemaVersion===1&&owner.generation===sourceOwner.generation&&owner.dataDir===dataDir&&owner.pid===process.pid&&typeof owner.capability==='string'&&owner.capability.length>=16&&owner.capability.length<=256,'Source owner record identity mismatch');
 const planFile=path.join(fixtureRoot,'continuation-measurement-plan-v3.json'),planBytes=await readBounded(planFile,16384);
 must(hash(planBytes)===supplied.planFileSha256,'Source plan raw file hash mismatch');
 const plan=validateMeasurementRunPlan(parse(planBytes));must(plan.target===expectedTarget,'Private source binding target mismatch');
 if(expectedTarget==='electron')must(applicationOwner.pid===process.pid,'Electron source must share its original application owner');
 const guarded=plan.kind==='interactive'&&plan.profileId==='code-active120';
 // Exact C2 reconstruction above fixes phase dispatch, recipe and source-policy identities.
 must(guarded?plan.phaseSource.coordinator==='code-source-3c2':plan.phaseSource.coordinator==='none','Invalid closed source phase dispatch');
 // Recheck observed bytes; this is not a hostile same-user race or held-lease guarantee.
 for(const [file,bytes,limit]of [[markerFile,markerBytes,4096],[ownerFile,ownerBytes,4096],[planFile,planBytes,16384]])must((await readBounded(file,limit)).equals(bytes),'Source binding changed during read');
 return freeze({scope:'private-source-binding-consistency-only',kind:guarded?'guarded-code-source':'prepared-ui-local',plan,planSha256:hash(JSON.stringify(plan)),planFileSha256:supplied.planFileSha256,coordinatorBinding:guarded?{fixtureRoot,dataDir,planFile,planFileSha256:supplied.planFileSha256,phaseId:supplied.phaseId,sourceOwnerId:sourceOwner.id,sourceGeneration:sourceOwner.generation,appOwnerId:applicationOwner.id,appGeneration:applicationOwner.generation,appPid:applicationOwner.pid,appCreatedAt:applicationOwner.createdAt}:null,runtimeAdmission:false,leaseWitnessAvailable:false,applicationIdentityVerified:false,historyBindingAvailable:false});
}
