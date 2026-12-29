// Fixed disposable-fixture admission for the private Electron Code diagnostic.
// Hashes provide cooperative consistency; this does not assert runtime acceptance.
import {createRequire} from 'node:module';
import {promisify} from 'node:util';
import {createHash} from 'node:crypto';
import path from 'node:path';
import {fixturePath} from './rust-migration-fixture.mjs';
import {validateMeasurementRunPlan} from '../src/compat/continuation-measurement-contract2.mjs';
// Electron virtualizes .asar paths in fs; the sealed inventory covers the
// actual archive bytes and must be checked using the real filesystem.
const rawFs=createRequire(import.meta.url)(process.versions.electron?'original-fs':'node:fs');
const [readFile,lstat,readdir,realpath,open,fstat,close]=['readFile','lstat','readdir','realpath','open','fstat','close'].map(name=>promisify(rawFs[name]));
async function noFixtureLinks(file){let current=path.parse(file).root;for(const part of path.relative(current,file).split(path.sep).filter(Boolean)){current=path.join(current,part);try{if((await lstat(current)).isSymbolicLink())throw Error('Fixture path cannot contain a symbolic link or junction.');}catch(error){if(error.code!=='ENOENT')throw error;}}}
const sha=v=>createHash('sha256').update(v).digest('hex');
const must=(v,m)=>{if(!v)throw Error(m);};
export async function boundedFixtureInput(file,limit){
 await noFixtureLinks(file);const info=await lstat(file);must(info.isFile()&&!info.isSymbolicLink()&&info.size<=limit,'fixed input invalid');
 const fd=await open(file,'r');try{const before=await fstat(fd);const same=(a,b)=>a.ino===b.ino&&(!a.dev||!b.dev||a.dev===b.dev)&&a.size===b.size&&a.mtimeMs===b.mtimeMs;
  must(before.isFile()&&same(info,before),'fixed input changed');const bytes=await readFile(fd);const after=await fstat(fd),named=await lstat(file);await noFixtureLinks(file);must(bytes.length===before.size&&bytes.length<=limit&&same(before,after)&&named.isFile()&&!named.isSymbolicLink()&&same(before,named),'fixed input changed');return bytes;
 }finally{await close(fd);}
}
const bounded=boundedFixtureInput;
// Concurrency is finite, and the first failure prevents new work while all
// already-open handles are joined. Each digest holds only one 128 KiB buffer.
export async function mapFixtureBounded(values,worker,concurrency=4){
 must(Array.isArray(values)&&Number.isInteger(concurrency)&&concurrency>=1&&concurrency<=4,'invalid fixture concurrency');
 let index=0,failure=null;await Promise.all(Array.from({length:Math.min(concurrency,values.length)},async()=>{while(!failure){const next=index++;if(next>=values.length)return;try{await worker(values[next],next);}catch(error){failure??=error;}}}));if(failure)throw failure;
}
export async function hashFixtureInput(file,limit,expectedBytes){
 await noFixtureLinks(file);const info=await lstat(file);must(info.isFile()&&!info.isSymbolicLink()&&info.size<=limit,'fixed input invalid');
 const fd=await open(file,'r');try{const before=await fstat(fd),same=(a,b)=>a.ino===b.ino&&(!a.dev||!b.dev||a.dev===b.dev)&&a.size===b.size&&a.mtimeMs===b.mtimeMs;
  must(before.isFile()&&same(info,before),'fixed input changed');
  must(expectedBytes===undefined||expectedBytes===before.size,'preparation input changed');
  const hash=createHash('sha256'),buffer=Buffer.allocUnsafe(Math.max(1,Math.min(before.size,128*1024)));let offset=0;
  while(offset<before.size){const count=await new Promise((resolve,reject)=>rawFs.read(fd,buffer,0,Math.min(buffer.length,before.size-offset),null,(error,n)=>error?reject(error):resolve(n)));must(count>0,'fixed input changed');hash.update(buffer.subarray(0,count));offset+=count;}
  const extra=await new Promise((resolve,reject)=>rawFs.read(fd,buffer,0,1,null,(error,n)=>error?reject(error):resolve(n)));const after=await fstat(fd),named=await lstat(file);await noFixtureLinks(file);
  must(extra===0&&offset===before.size&&same(before,after)&&named.isFile()&&!named.isSymbolicLink()&&same(before,named),'fixed input changed');return hash.digest('hex');
 }finally{await close(fd);}
}
export async function admitElectronRunArtifactV3({root,profile,rawPlanSha256,profileKind}){
 must(/^[a-f0-9]{64}$/.test(rawPlanSha256??''),'independent fixed plan hash required');
 const relative=path.relative(root,profile).split(path.sep);must(relative.length===2&&relative[0]==='profiles'&&relative[1]&&relative[1]!=='..','profile outside marked fixture');
 const owned=await fixturePath(root,path.join(...relative));must(await realpath(profile)===await realpath(owned),'fixture profile mismatch');
 const planFile=await fixturePath(root,'continuation-measurement-plan-v3.json'),planBytes=await bounded(planFile,16384);must(sha(planBytes)===rawPlanSha256,'fixed plan hash mismatch');
 const plan=validateMeasurementRunPlan(JSON.parse(planBytes));const code=plan.target==='electron'&&plan.kind==='interactive'&&(plan.profileId==='code-active120'&&plan.phaseSource.coordinator==='code-source-3c2'||plan.profileId==='code-idle120'&&plan.durationMs===120000&&plan.phaseSource.owner==='prepared-ui-local'&&plan.phaseSource.coordinator==='none'),workFinance=plan.target==='electron'&&plan.kind==='interactive'&&plan.profileId==='work-finance-active120'&&plan.selection.measurementProfile==='full120s'&&plan.durationMs===120000&&plan.actions.length===42&&plan.activity.buckets.length===12&&plan.phaseSource.owner==='prepared-ui-local'&&plan.phaseSource.coordinator==='none';must(profileKind==='code'?code:profileKind==='work-finance'?workFinance:false,profileKind==='code'?'fixed Electron Code plan required':'fixed Electron Work/Finance plan required');
 const candidateBytes=await bounded(await fixturePath(root,'continuation-measurement-candidate.json'),16*1024*1024),candidate=JSON.parse(candidateBytes);
 must(candidate.scope==='current-continuation'&&candidate.providers===false&&sha(JSON.stringify(candidate))===plan.sourceSha256,'candidate binding mismatch');
 must(candidate.sources&&Object.keys(candidate.sources).length>0&&Object.keys(candidate.sources).length<=50000,'candidate sources invalid');const sourceEntries=Object.entries(candidate.sources),sourceStarted=performance.now();await mapFixtureBounded(sourceEntries,async([file,expected])=>{must(path.isAbsolute(file)&&/^[a-f0-9]{64}$/.test(expected),'candidate source invalid');must(await hashFixtureInput(file,512*1024*1024)===expected,'candidate source changed');});console.error(`electron-fixture-admission: source-inventory files=${sourceEntries.length} elapsed_ms=${Math.round(performance.now()-sourceStarted)}`);
 const artifact=candidate.targets?.electron;must(artifact&&sha(JSON.stringify(artifact))===plan.artifactSha256&&Array.isArray(artifact.roots)&&artifact.roots.length>0&&Array.isArray(artifact.files)&&artifact.files.length>0&&artifact.files.length<=20000,'Electron artifact binding mismatch');
 must(path.isAbsolute(artifact.executable)&&await realpath(artifact.executable)===await realpath(process.execPath),'Electron executable mismatch');
 const expected=new Map();for(const file of artifact.files){must(path.isAbsolute(file.path)&&/^[a-f0-9]{64}$/.test(file.sha256??'')&&!expected.has(path.resolve(file.path)),'artifact inventory invalid');expected.set(path.resolve(file.path),file.sha256);}
 must(expected.has(path.resolve(artifact.executable)),'executable absent from artifact inventory');
 const actual=new Set(),artifactFiles=[],artifactStarted=performance.now();async function walk(file){await noFixtureLinks(file);const info=await lstat(file);must(!info.isSymbolicLink(),'linked artifact forbidden');if(info.isDirectory()){for(const name of await readdir(file))await walk(path.join(file,name));return;}must(info.isFile()&&info.size<=512*1024*1024,'invalid artifact entry');const key=path.resolve(file);must(!actual.has(key)&&expected.has(key),'unexpected artifact entry');actual.add(key);artifactFiles.push({file,key});}
 for(const rootPath of artifact.roots){must(path.isAbsolute(rootPath),'artifact root must be absolute');await walk(rootPath);}must(actual.size===expected.size,'artifact inventory incomplete');await mapFixtureBounded(artifactFiles,async({file,key})=>{must(await hashFixtureInput(file,512*1024*1024)===expected.get(key),'artifact changed');});console.error(`electron-fixture-admission: artifact-inventory files=${artifactFiles.length} elapsed_ms=${Math.round(performance.now()-artifactStarted)}`);
 return {plan,planFile,planFileSha256:rawPlanSha256,planSha256:sha(JSON.stringify(plan)),candidate,relative};
}

export async function verifyPreparedCodeInputs(root,profileRelative,files){
 const prepared=new Set();
 for(const file of files){
  must(typeof file.relative==='string'&&!path.isAbsolute(file.relative)&&!file.relative.includes(':')&&!file.relative.split(/[\\/]/).some(v=>!v||v==='.'||v==='..')&&/^[a-f0-9]{64}$/.test(file.sha256??''),'preparation entry invalid');
  const name=file.relative.replaceAll('\\','/');
  must(!prepared.has(name),'duplicate preparation entry');
  prepared.add(name);
 }
 await mapFixtureBounded(files,async file=>{
  const name=file.relative.replaceAll('\\','/');
  const input=await fixturePath(root,profileRelative+'/'+name);
  must(await hashFixtureInput(input,512*1024*1024,file.bytes)===file.sha256,'preparation input changed');
 });
 return prepared;
}
export async function admitElectronCodeV3({root,profile,rawPlanSha256}){
 const {plan,planFile,candidate,relative}=await admitElectronRunArtifactV3({root,profile,rawPlanSha256,profileKind:'code'});
 const prepBytes=await bounded(await fixturePath(root,path.join(...relative,'continuation-preparation.json')),2*1024*1024);must(sha(prepBytes)===plan.preparationSha256,'preparation mismatch');const prep=JSON.parse(prepBytes);
 must(prep.schemaVersion===1&&prep.scope==='source-backed-prelaunch-not-runtime-evidence'&&prep.closed===true&&await realpath(prep.profile)===await realpath(profile)&&Array.isArray(prep.ownerReceipts)&&prep.ownerReceipts.some(o=>o.name==='work'&&o.status==='closed')&&prep.ownerReceipts.some(o=>o.name==='controller'&&o.status==='closed')&&prep.ownerReceipts.every(o=>o.status==='closed')&&Array.isArray(prep.files)&&prep.files.length>0&&prep.files.length<=4096,'preparation ownership invalid');
 const target=prep.observed?.editorTarget;must(prep.observed?.library?.count===200&&target?.itemId==='20261106-0000-4000-8000-000000000000'&&target.kind==='design'&&target.revision===0&&/^[a-f0-9]{64}$/.test(target.documentSha256??''),'preparation target invalid');
 const prepared=await verifyPreparedCodeInputs(root,relative.join('/'),prep.files);
 const found=new Set();async function profileWalk(dir,prefix=''){for(const name of await readdir(dir)){if(!prefix&&['continuation-preparation.json','.musebench-pilot-owner.lock','benchmark-plan.json','continuation-phase-v3'].includes(name))continue;const rel=prefix?prefix+'/'+name:name,file=await fixturePath(root,relative.join('/')+'/'+rel),info=await lstat(file);must(!info.isSymbolicLink(),'linked preparation entry');if(info.isDirectory())await profileWalk(file,rel);else{must(info.isFile()&&info.nlink===1,'invalid prepared entry');found.add(rel);must(found.size<=4096,'preparation inventory too large');}}}await profileWalk(profile);must(found.size===prepared.size&&[...prepared].every(v=>found.has(v)),'preparation inventory differs');
 const corpus=await bounded(await fixturePath(root,'work-golden/manifest.json'),16*1024*1024);must(sha(corpus)===plan.corpusSha256,'corpus manifest mismatch');
 const manifest=JSON.parse(corpus);must(manifest.schemaVersion===1&&manifest.purpose==='synthetic-source-corpus-not-product-evidence','unsupported corpus');
 for(const entry of [...(manifest.assets??[]),...(manifest.cases??[])]){must(typeof entry.path==='string'&&!path.isAbsolute(entry.path)&&!entry.path.split(/[\\/]/).some(v=>!v||v==='.'||v==='..')&&/^[a-f0-9]{64}$/.test(entry.sha256??''),'invalid corpus entry');must(sha(await bounded(await fixturePath(root,'work-golden/'+entry.path),64*1024*1024))===entry.sha256,'corpus entry changed');}
 must(sha(await bounded(planFile,16384))===rawPlanSha256&&sha(await bounded(await fixturePath(root,path.join(...relative,'continuation-preparation.json')),2*1024*1024))===plan.preparationSha256,'fixed input changed before source ownership');
 return Object.freeze({plan,planFile,planFileSha256:rawPlanSha256,planSha256:sha(JSON.stringify(plan)),candidate,preparation:prep});
}
