// Local fixture contracts only. No network, installer execution, shutdown,
// installed-profile discovery, publication or app-control command is provided.
import {constants} from 'node:fs';
import {mkdir,lstat,open,readFile,readdir,rename} from 'node:fs/promises';
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
import yaml from 'js-yaml';
import {validateNativeManifest,closedObject} from './manifest.mjs';
import {safeRelative,sha256} from '../rust-pilot-artifact.mjs';
import {inspectFixtureCapability,checkedFixturePath} from '../../src/migration/contracts.mjs';
import {updateBlocked} from '../../electron/app-updates.mjs';
import * as storage from '../../src/migration/stage.mjs';

const plans=new WeakMap(),roots=new WeakMap(),stages=new WeakMap();
const sourceIdentity=Object.freeze({provider:'github',owner:'FahadArfin',repo:'MuseBench'});
const id=s=>`${s.dev}:${s.ino}`;
const fail=()=>{throw Error('Native update contract rejected.');};
function bytes(value,max=16*1024*1024){if(!(value instanceof Uint8Array)||value.byteLength>max)fail();return Buffer.from(value);}
function json(value){return JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes(value)));}
function filename(value){safeRelative(value);if(value.includes('/')||!value.endsWith('.exe'))fail();return value;}
function version(value){if(typeof value!=='string'||!/^\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(value))fail();return value.split('.').map(Number);}
function newer(next,old){const a=version(next),b=version(old);for(let i=0;i<3;i++){if(a[i]!==b[i])return a[i]>b[i];}return false;}
function recordMatches(row,name,value){closedObject(row,['name','size','sha256']);if(row.name!==name||row.size!==value.length||row.sha256!==sha256(value))fail();}

/** Feed identity is host input, never inferred from an installer filename. The
 * current experiment cannot accept a stable-to-experimental identity switch.
 * Native and release manifests bind freshly supplied final bytes, not authority
 * to publish or install. The opaque plan takes its own immutable byte snapshot. */
export function validateNativeUpdate({currentIdentity,metadata,artifact,releaseManifest}={}){
 closedObject(currentIdentity,['version','platform','arch','channel','appId','source']);
 closedObject(metadata,['name','bytes','channel','arch','source']);
 closedObject(artifact,['name','bytes','nativeManifest','files']);
 closedObject(releaseManifest,['bytes','nativeManifestBytes']);
 const identity=validateNativeManifest(artifact.nativeManifest,artifact.files);
 if(identity.channel!=='experimental'||currentIdentity.platform!==identity.platform||currentIdentity.arch!==identity.arch||currentIdentity.channel!==identity.channel||currentIdentity.appId!==identity.appId||!newer(identity.version,currentIdentity.version))fail();
 if(!isDeepStrictEqual(currentIdentity.source,sourceIdentity)||!isDeepStrictEqual(metadata.source,sourceIdentity)||metadata.channel!==identity.channel||metadata.arch!==identity.arch||metadata.name!=='latest.yml')fail();
 const name=filename(artifact.name),payload=bytes(artifact.bytes,0xffffffff),metadataBytes=bytes(metadata.bytes),nativeBytes=bytes(releaseManifest.nativeManifestBytes);
 if(name!==`MuseBench-Native-Experimental-Setup-${identity.version}.exe`||!isDeepStrictEqual(json(nativeBytes),artifact.nativeManifest))fail();
 const latest=yaml.load(new TextDecoder('utf-8',{fatal:true}).decode(metadataBytes),{schema:yaml.JSON_SCHEMA});
 closedObject(latest,['version','files','path','sha512'],['releaseDate','releaseNotes','releaseName']);
 if(latest.version!==identity.version||!Array.isArray(latest.files)||latest.files.length!==1||latest.path!==name)fail();
 const download=latest.files[0];closedObject(download,['url','sha512','size']);
 const sha512=createHash('sha512').update(payload).digest('base64');
 if(download.url!==name||download.sha512!==sha512||latest.sha512!==sha512||download.size!==payload.length)fail();
 const releaseBytes=bytes(releaseManifest.bytes),release=json(releaseBytes);
 closedObject(release,['version','commit','targets']);
 if(release.version!==identity.version||release.commit!==identity.commit||!Array.isArray(release.targets)||release.targets.length!==1)fail();
 const target=release.targets[0];closedObject(target,['version','commit','platform','arch','files']);
 if(target.version!==identity.version||target.commit!==identity.commit||target.platform!==identity.platform||target.arch!==identity.arch||!Array.isArray(target.files)||target.files.length!==3)fail();
 const expected=new Map([[name,payload],['latest.yml',metadataBytes],['native-manifest.json',nativeBytes]]),seen=new Set();
 for(const row of target.files){if(!expected.has(row?.name)||seen.has(row.name))fail();recordMatches(row,row.name,expected.get(row.name));seen.add(row.name);}
 const plan=Object.freeze({version:identity.version,previousVersion:currentIdentity.version,platform:identity.platform,arch:identity.arch,channel:identity.channel,appId:identity.appId,sha256:sha256(payload),sha512,size:payload.length,sourceFingerprint:identity.sourceFingerprint,artifactFingerprint:identity.artifactFingerprint,releaseManifestSha256:sha256(releaseBytes),nativeManifestSha256:sha256(nativeBytes),scope:'fixture-contract',publicationAvailable:false,installedUpdaterAccepted:false});
 plans.set(plan,{name,payload,metadataBytes,nativeBytes,releaseBytes,identity});return plan;
}

async function checkRoot(state){
 const fixture=inspectFixtureCapability(state.fixture);
 if(fixture.root!==state.fixtureRoot)fail();
 checkedFixturePath(fixture.root,path.relative(fixture.root,state.directory));
 for(const [file,identity] of state.identities){checkedFixturePath(fixture.root,path.relative(fixture.root,file));if(id(await lstat(file,{bigint:true}))!==identity)fail();}
 return state.directory;
}
/** The only constructor creates a fresh directory under an authenticated marked
 * disposable fixture. Descriptive directories and copied handles have no power.
 * Path identities are retained and rechecked at every async boundary. These JS
 * checks are fixture evidence; they are not native retained-handle acceptance. */
export async function createOwnedStagingRoot(fixture){
 const {root}=inspectFixtureCapability(fixture),directory=path.join(root,`update-${randomUUID()}`);
 await mkdir(directory,{recursive:false});checkedFixturePath(root,path.relative(root,directory));
 const identities=new Map();for(const file of [root,directory])identities.set(file,id(await lstat(file,{bigint:true})));
 const handle=Object.freeze({directory,scope:'disposable-fixture'});
 roots.set(handle,{fixture,fixtureRoot:root,directory,identities,busy:false,used:false});return handle;
}
async function writeExclusive(state,name,value){
 await checkRoot(state);const file=path.join(state.directory,name),handle=await open(file,constants.O_CREAT|constants.O_EXCL|constants.O_WRONLY|(constants.O_NOFOLLOW??0),0o600);
 try{await handle.writeFile(value);await handle.sync();}finally{await handle.close();}
 await checkRoot(state);return file;
}
async function verifyStaged(state){
 await checkRoot(state.root);
 const names=(await readdir(state.root.directory)).sort(),expected=[state.planData.name,'latest.yml','native-manifest.json','release-manifest.json'].sort();
 if(!isDeepStrictEqual(names,expected))fail();
 for(const [name,value] of state.files){
  const file=checkedFixturePath(state.root.directory,name),stat=await lstat(file,{bigint:true});
  if(!stat.isFile()||stat.nlink!==1n||id(stat)!==state.identities.get(name)||sha256(await readFile(file))!==sha256(value))fail();
  await checkRoot(state.root);if(id(await lstat(file,{bigint:true}))!==id(stat))fail();
 }
}
export async function stageNativeUpdate(plan,ownedRoot){
 const planData=plans.get(plan),root=roots.get(ownedRoot);if(!planData||!root||root.busy||root.used)fail();root.busy=true;
 try{
  await checkRoot(root);if((await readdir(root.directory)).length)fail();root.used=true;
  const files=new Map([['latest.yml',planData.metadataBytes],['native-manifest.json',planData.nativeBytes],['release-manifest.json',planData.releaseBytes]]);
  for(const [name,value] of files)await writeExclusive(root,name,value);
  const partial=await writeExclusive(root,planData.name+'.partial',planData.payload);
  if(sha256(await readFile(partial))!==plan.sha256)fail();await checkRoot(root);
  if(!isDeepStrictEqual((await readdir(root.directory)).sort(),[...files.keys(),planData.name+'.partial'].sort()))fail();
  const file=path.join(root.directory,planData.name);await rename(partial,file);await checkRoot(root);files.set(planData.name,planData.payload);
  const identities=new Map();for(const name of files.keys())identities.set(name,id(await lstat(path.join(root.directory,name),{bigint:true})));
  const staged=Object.freeze({file,version:plan.version,scope:'fixture-contract',installedUpdaterAccepted:false});
  const state={root,plan,planData,files,identities,receipt:null,pending:null};await verifyStaged(state);stages.set(staged,state);return staged;
 }finally{root.busy=false;}
}
function receipt(outcome,extra={}){return Object.freeze({outcome,scope:'fixture-contract',retryAllowed:false,rollbackRetained:true,storageAccepted:false,publicationAvailable:false,installedUpdaterAccepted:false,...extra});}
async function apply(state,{readiness,installAdapter,rollbackAdapter}){
 if(typeof readiness!=='function'||typeof installAdapter!=='function'||typeof rollbackAdapter!=='function')return receipt('blocked');
 let observed;
 try{await verifyStaged(state);observed=await readiness();await verifyStaged(state);
  if(!observed||!Array.isArray(observed.states)||observed.states.length>64||observed.states.some(s=>!s||typeof s!=='object')||updateBlocked(...observed.states)||observed.shutdown!=='confirmed'||observed.children!=='stopped')return receipt('blocked');
 }catch{return receipt('blocked');}
 const handoff=observed.storage;
 if(!handoff||typeof storage.validateFixtureUpdateStorage!=='function')return receipt('blocked');
 try{await storage.validateFixtureUpdateStorage(handoff);}catch{return receipt('blocked');}
 let result;
 try{
  await verifyStaged(state);
  result=await installAdapter(Object.freeze({file:path.join(state.root.directory,state.planData.name),version:state.plan.version,previousVersion:state.plan.previousVersion,scope:'fixture-contract'}));
 }catch{return receipt('unknown',{storageAccepted:true});}
 if(result?.effect==='unknown')return receipt('unknown',{storageAccepted:true});
 if(result?.outcome==='blocked'&&result.effect==='confirmed-no-change')return receipt('blocked',{storageAccepted:true});
 if(result?.outcome==='failed'&&result.effect==='confirmed-no-change')return receipt('failed',{storageAccepted:true});
 if(!['applied','interrupted'].includes(result?.outcome)||result.effect!=='confirmed'||typeof result.generation!=='string')return receipt('unknown',{storageAccepted:true});
 let rollbackPlan;
 try{rollbackPlan=await storage.planRollback(handoff.stage,{expectedGeneration:result.generation});await storage.validateFixtureRollbackStorage({pointer:handoff.pointer,plan:rollbackPlan,readerVersion:handoff.oldReaderVersion});}
 catch{return receipt('unknown',{storageAccepted:true});}
 if(result.outcome==='applied')return receipt('applied',{storageAccepted:true});
 try{
  const restored=await rollbackAdapter(Object.freeze({version:state.plan.previousVersion,scope:'fixture-contract',rollbackPlan}));
  if(restored?.outcome!=='restored'||restored.effect!=='confirmed')return receipt('unknown',{storageAccepted:true});
  const rollback=await storage.rollbackFixtureProfile(handoff.pointer,rollbackPlan);
  return receipt('rolled-back',{storageAccepted:true,rollback});
 }catch{return receipt('unknown',{storageAccepted:true});}
}
/** Trusted injected callbacks model effects only. Any uncertain install/child or
 * rollback effect is terminal for this staged handle, including concurrent calls.
 * Real stage/ready/rollback capabilities are revalidated by the storage owner. */
export async function applyFixtureUpdate(staged,adapters={}){
 const state=stages.get(staged);if(!state)fail();if(state.receipt)return state.receipt;
 if(!state.pending)state.pending=apply(state,adapters).then(value=>(state.receipt=value));
 return state.pending;
}
