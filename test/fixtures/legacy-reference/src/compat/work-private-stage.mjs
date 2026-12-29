// Host-private association and read-only observations. No path in a saved record
// is authority: both supported layouts are derived from the original queue root.
import path from 'node:path';
import {lstat,realpath,open} from 'node:fs/promises';
import {constants} from 'node:fs';
import {createHash,randomUUID} from 'node:crypto';

const SESSION=/^render-[a-f0-9]{32}$/,STAGE=/^job-[A-Za-z0-9]{6,32}$/;
const UUID='[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}';
const OUTPUT=new RegExp(`^${UUID}\\.(png|jpeg|webp|pdf|pptx|docx|mp4|gif)$`);
const MARKER='.work-render-session-v1.json',BINDING='.work-job-binding-v1.json';
const MAX_OUTPUT=32*1024*1024,MAX_METADATA=32*1024,TIME_MS=1500;
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const same=(a,b)=>process.platform==='win32'?path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase():path.resolve(a)===path.resolve(b);
const fail=()=>{throw Error('Private output association unavailable.');};
const id=st=>({dev:String(st.dev),ino:String(st.ino)});
const ids=(a,b)=>a&&b&&Object.keys(a).sort().join(',')==='dev,ino'&&Object.keys(b).sort().join(',')==='dev,ino'&&a.ino===b.ino&&a.dev===b.dev;
// On Windows lstat can omit the volume serial (dev=0), while fstat retains it.
// Persisted directory identities below always come from a real open handle.
const stable=(a,b)=>a.ino===b.ino&&(a.dev===0n||b.dev===0n||a.dev===b.dev)&&a.size===b.size&&a.mtimeNs===b.mtimeNs&&a.ctimeNs===b.ctimeNs;
const exact=(v,keys)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).sort().join(',')===[...keys].sort().join(',');
const tick=deadline=>{if(performance.now()>deadline)fail();};
async function directoryIdentity(directory){
 const before=await lstat(directory,{bigint:true});if(!before.isDirectory()||before.isSymbolicLink()||before.ino===0n||!same(await realpath(directory),directory))fail();
 const handle=await open(directory,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
 try{const held=await handle.stat({bigint:true}),after=await lstat(directory,{bigint:true});
  if(!held.isDirectory()||!after.isDirectory()||after.isSymbolicLink()||held.ino!==before.ino||after.ino!==held.ino||before.dev!==0n&&held.dev!==before.dev||after.dev!==0n&&held.dev!==after.dev||!same(await realpath(directory),directory))fail();return id(held);
 }finally{await handle.close();}
}
async function chain(directory){
 if(typeof directory!=='string'||!path.isAbsolute(directory)||directory.includes('\0'))fail();
 const target=path.resolve(directory),parts=path.relative(path.parse(target).root,target).split(path.sep).filter(Boolean);if(parts.length>96)fail();
 let cursor=path.parse(target).root;const held=[];
 for(const part of [null,...parts]){if(part!==null)cursor=path.join(cursor,part);held.push({path:cursor,id:await directoryIdentity(cursor)});}
 return held;
}
async function recheck(held){for(const entry of held)if(!ids(entry.id,await directoryIdentity(entry.path)))fail();}
async function named(file,before,held){await recheck(held);const st=await lstat(file,{bigint:true});if(!st.isFile()||st.isSymbolicLink()||st.nlink!==1n||!stable(before,st)||!same(await realpath(file),file))fail();}
async function read(file,held,maximum,deadline,{optional=false,metadata=true}={}){
 tick(deadline);await recheck(held);let entry;
 try{entry=await lstat(file,{bigint:true});}catch(error){if(optional&&error.code==='ENOENT'){await recheck(held);try{await lstat(file);fail();}catch(second){if(second.code==='ENOENT')return null;throw second;}}throw error;}
 if(!entry.isFile()||entry.isSymbolicLink()||entry.nlink!==1n||entry.size>BigInt(maximum)||!same(await realpath(file),file))fail();
 const fileHandle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
 try{
  const before=await fileHandle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n||!stable(entry,before))fail();await named(file,before,held);
  const digest=createHash('sha256'),chunks=[],buffer=Buffer.alloc(32768);let offset=0;
  while(offset<Number(before.size)){tick(deadline);const n=(await fileHandle.read(buffer,0,Math.min(buffer.length,Number(before.size)-offset),offset)).bytesRead;if(n<1)fail();digest.update(buffer.subarray(0,n));if(metadata)chunks.push(Buffer.from(buffer.subarray(0,n)));offset+=n;}
  buffer.fill(0);tick(deadline);if(!stable(before,await fileHandle.stat({bigint:true})))fail();await named(file,before,held);
  return {bytes:metadata?Buffer.concat(chunks):null,size:offset,sha256:digest.digest('hex'),stat:before};
 }finally{await fileHandle.close();}
}
async function writeNew(file,bytes,held){await recheck(held);const handle=await open(file,'wx',0o600);let saved;try{const before=await handle.stat({bigint:true});if(!before.isFile()||before.nlink!==1n)fail();await handle.writeFile(bytes);await handle.sync();saved=await handle.stat({bigint:true});if(!ids(id(before),id(saved))||saved.nlink!==1n)fail();}finally{await handle.close();}await named(file,saved,held);}
function layout(jobRoot){
 const root=path.resolve(jobRoot),parent=path.dirname(root);if(path.basename(root)!=='jobs')fail();
 if(SESSION.test(path.basename(parent)))return {root,staging:path.join(parent,'staging')};
 if(path.basename(parent)==='studio')return {root,staging:path.join(path.dirname(parent),'render-staging')};
 fail();
}
export function supportsPrivateStageRoot(stagingRoot){return path.basename(stagingRoot)==='render-staging'||path.basename(stagingRoot)==='staging'&&SESSION.test(path.basename(path.dirname(stagingRoot)));}

export async function createRenderSessionMarker(sessionDirectory){
 if(!SESSION.test(path.basename(sessionDirectory)))return false; // Existing custom host fixtures stay unassociated.
 const held=await chain(sessionDirectory),children={};
 for(const name of ['jobs','staging','artifacts'])children[name]=(await chain(path.join(sessionDirectory,name))).at(-1).id;
 const value={schemaVersion:1,profile:held.at(-2).id,session:held.at(-1).id,children};
 await writeNew(path.join(sessionDirectory,MARKER),Buffer.from(JSON.stringify(value)),held);return true;
}
export async function readRenderSessionMarker(profileRoot,sessionName){
 if(!SESSION.test(sessionName))fail();const directory=path.join(profileRoot,sessionName),held=await chain(directory);
 const saved=await read(path.join(directory,MARKER),held,MAX_METADATA,performance.now()+TIME_MS,{optional:true});if(!saved)return null;
 const value=JSON.parse(saved.bytes.toString('utf8'));
 if(!exact(value,['schemaVersion','profile','session','children'])||value.schemaVersion!==1||!ids(value.profile,held.at(-2).id)||!ids(value.session,held.at(-1).id)||!exact(value.children,['jobs','staging','artifacts']))fail();
 for(const name of ['jobs','staging','artifacts'])if(!ids(value.children[name],(await chain(path.join(directory,name))).at(-1).id))fail();
 await named(path.join(directory,MARKER),saved.stat,held);return {jobRoot:path.join(directory,'jobs'),markerSha256:saved.sha256};
}

// Called solely by the original queue runner closure, before any renderer output
// is reserved. Its immutable association is saved by that queue's existing writer.
export async function bindWorkPrivateStage({jobRoot,entry,directory,generation,snapshotSha256,outputGrant}){
 const owner=layout(jobRoot);if(!same(path.dirname(directory),owner.staging)||!STAGE.test(path.basename(directory))||typeof generation!=='string'||!/^[A-Za-z0-9_.:-]{1,200}$/.test(generation)||typeof outputGrant!=='string'||!/^[A-Za-z0-9_.:-]{1,200}$/.test(outputGrant)||entry.kind!=='export'||!new RegExp(`^${UUID}$`).test(entry.id)||!/^[a-zA-Z0-9_-]{1,128}$/.test(entry.itemId)||!Number.isSafeInteger(entry.revision)||entry.revision<0||!['png','jpeg','webp','pdf','pptx','docx','mp4','gif'].includes(entry.format))fail();
 if(snapshotSha256!==hash(JSON.stringify(entry.document)))fail();
 const roots=await chain(owner.root),stages=await chain(directory),outputName=`${randomUUID()}.${entry.format}`;
 const binding={schemaVersion:1,jobId:entry.id,itemId:entry.itemId,revision:entry.revision,kind:entry.kind,format:entry.format,generation,outputGrant,documentSha256:snapshotSha256,settingsSha256:hash(JSON.stringify(entry.settings??{})),
  queue:roots.at(-1).id,stagingRoot:stages.at(-2).id,stage:stages.at(-1).id,stageName:path.basename(directory),outputName,token:randomUUID()};
 const bytes=Buffer.from(JSON.stringify(binding));await writeNew(path.join(directory,BINDING),bytes,stages);await recheck(roots);
 return {...binding,bindingSha256:hash(bytes)};
}

// A current bounded observation, separate from the saved job's historical state.
// The caller must revalidate its exact catalog/profile after this read as well.
export async function inspectWorkPrivateStage({jobRoot,entry}){
 try{
  const deadline=performance.now()+TIME_MS,owner=layout(jobRoot),b=entry.privateStage;
  if(!exact(b,['schemaVersion','jobId','itemId','revision','kind','format','generation','outputGrant','documentSha256','settingsSha256','queue','stagingRoot','stage','stageName','outputName','token','bindingSha256'])||b.schemaVersion!==1||b.jobId!==entry.id||b.itemId!==entry.itemId||b.revision!==entry.revision||b.kind!=='export'||b.kind!==entry.kind||b.format!==entry.format||b.settingsSha256!==hash(JSON.stringify(entry.settings??{}))||b.documentSha256!==hash(JSON.stringify(entry.document))||!STAGE.test(b.stageName)||!OUTPUT.test(b.outputName)||path.extname(b.outputName)!==`.${entry.format}`||!/^[a-f0-9]{64}$/.test(b.bindingSha256))fail();
  const roots=await chain(owner.root),stages=await chain(path.join(owner.staging,b.stageName));
  if(!ids(b.queue,roots.at(-1).id)||!ids(b.stagingRoot,stages.at(-2).id)||!ids(b.stage,stages.at(-1).id))fail();
  const bindingPath=path.join(owner.staging,b.stageName,BINDING),binding=await read(bindingPath,stages,MAX_METADATA,deadline);
  const {bindingSha256,...expected}=b;if(binding.sha256!==bindingSha256||JSON.stringify(JSON.parse(binding.bytes.toString('utf8')))!==JSON.stringify(expected))fail();
  const outcomePath=path.join(owner.staging,b.stageName,'outcome.json'),outcome=await read(outcomePath,stages,MAX_METADATA,deadline,{optional:true});let expectedOutput=null;
  if(outcome){const value=JSON.parse(outcome.bytes.toString('utf8'));if(value.jobId!==b.jobId||value.generation!==b.generation||value.itemId!==b.itemId||value.revision!==b.revision||value.outputGrant!==b.outputGrant||value.published!==false||!['confirmed','unknown'].includes(value.outcome))fail();
   if(value.outcome==='confirmed'){const out=value.output;if(out?.stagingName!==b.outputName||out.format!==b.format||!Number.isSafeInteger(out.bytes)||out.bytes<1||!/^[a-f0-9]{64}$/.test(out.sha256??''))fail();expectedOutput=out;}}
  const outputPath=path.join(owner.staging,b.stageName,b.outputName),output=await read(outputPath,stages,MAX_OUTPUT,deadline,{optional:true,metadata:false});
  await named(bindingPath,binding.stat,stages);if(outcome)await named(outcomePath,outcome.stat,stages);if(output)await named(outputPath,output.stat,stages);else{try{await lstat(outputPath);fail();}catch(error){if(error.code!=='ENOENT')throw error;}await recheck(stages);}await recheck(roots);tick(deadline);
  if(!output)return 'absent';
  return expectedOutput?(output.size===expectedOutput.bytes&&output.sha256===expectedOutput.sha256?'matches-recorded':'changed'):'present';
 }catch{return 'unavailable';}
}
