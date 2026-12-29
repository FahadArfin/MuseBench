// Read-only view of the retained Work job records. This reader never starts
// the queue: queue initialization would recover and mutate unfinished jobs.
import path from 'node:path';
import {lstat,opendir,realpath} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import {parseSavedWorkJob} from '../work/jobs.mjs';
import {projectWorkJobDiagnostics} from '../shared/work-job-diagnostics.mjs';
import {readRenderSessionMarker,inspectWorkPrivateStage} from './work-private-stage.mjs';
const NAME=/^[a-f0-9-]{36}\.json$/;
const MAX_ENTRIES=1000,MAX_FILE=20*1024*1024,MAX_BYTES=32*1024*1024,PAGE_SIZE=20;
const samePath=(a,b)=>path.resolve(a).toLowerCase()===path.resolve(b).toLowerCase();
const identity=(a,b)=>a.ino===b.ino&&(a.dev===0n||b.dev===0n||a.dev===b.dev)&&a.size===b.size&&a.mtimeNs===b.mtimeNs&&a.ctimeNs===b.ctimeNs;
const safeTitle=value=>{const text=typeof value==='string'?value.replace(/[\x00-\x1f\x7f]/g,' ').trim():'';if(/[\\/]|[A-Za-z]:/.test(text))return 'Saved Work job';return Array.from(text).slice(0,120).join('')||'Saved Work job';};
const date=v=>typeof v==='string'&&v.length<=40&&Number.isFinite(Date.parse(v))?v:null;
function project(entry){
 const title=safeTitle(entry.document?.title);
 return {id:entry.id,title,format:entry.format,state:entry.state,revision:Number.isSafeInteger(entry.revision)&&entry.revision>=0?entry.revision:null,createdAt:date(entry.createdAt),updatedAt:date(entry.updatedAt),remote:entry.remote===true,uncertain:entry.uncertainOutcome===true||entry.persistenceError!==undefined||['queued','running','cancelling'].includes(entry.state),diagnostics:projectWorkJobDiagnostics(entry),stageInspectionAvailable:entry.privateStage!==undefined};
}
async function jobNames(dir){
 const names=[];let count=0;const handle=await opendir(dir);
 for await(const entry of handle){if(++count>MAX_ENTRIES)throw Error('Saved jobs exceed the inventory limit.');if(NAME.test(entry.name))names.push(entry.name);}
 return names.sort();
}
async function roots(data,profileRoot){
 const result=[];
 let dir=data;
 let present=true;
 for(const part of ['studio','jobs']){dir=path.join(dir,part);let info;try{info=await lstat(dir,{bigint:true});}catch(error){if(error.code==='ENOENT'){present=false;break;}throw error;}if(!info.isDirectory()||info.isSymbolicLink()||!samePath(await realpath(dir),dir))throw Error('Job directory unavailable.');}
 if(present)result.push({dir,base:data,parts:['studio','jobs'],marker:null});
 if(profileRoot){
  const deadline=performance.now()+1500,handle=await opendir(profileRoot),sessions=[];let count=0;
  for await(const entry of handle){if(++count>MAX_ENTRIES||performance.now()>deadline)throw Error('Saved job roots exceed the inventory limit.');if(/^render-[a-f0-9]{32}$/.test(entry.name))sessions.push(entry.name);}
  for(const name of sessions.sort()){if(performance.now()>deadline)throw Error('Saved render inventory timed out.');const marked=await readRenderSessionMarker(profileRoot,name);if(marked)result.push({dir:marked.jobRoot,base:profileRoot,parts:[name,'jobs'],marker:marked.markerSha256});}
 }
 return result;
}
async function snapshot(data,profileRoot,readOwned){
 const inventory=await roots(data,profileRoot),items=[],proof=[],records=new Map(),rootProof=[];let total=0;
 for(const root of inventory){
  const before=await lstat(root.dir,{bigint:true}),names=await jobNames(root.dir);
  for(const name of names){const info=await lstat(path.join(root.dir,name),{bigint:true});if(!info.isFile()||info.isSymbolicLink()||info.nlink!==1n||info.size<1n||info.size>BigInt(MAX_FILE))throw Error('Saved job unavailable.');total+=Number(info.size);if(total>MAX_BYTES||proof.length>=MAX_ENTRIES)throw Error('Saved jobs exceed the read limit.');proof.push({root,name,info});}
  rootProof.push({root,before,names});
 }
 for(const record of proof){const {root,name,info}=record,bytes=await readOwned(root.base,[...root.parts,name],Number(info.size)),after=await lstat(path.join(root.dir,name),{bigint:true});if(!identity(info,after))throw Error('Saved job changed.');const entry=parseSavedWorkJob(bytes.toString('utf8'));if(name!==entry.id+'.json'||records.has(entry.id))throw Error('Saved job identity changed.');items.push(project(entry));records.set(entry.id,{entry,jobRoot:root.dir});record.hash=createHash('sha256').update(bytes).digest('hex');}
 for(const {root,before,names} of rootProof){const after=await lstat(root.dir,{bigint:true});if(!after.isDirectory()||after.isSymbolicLink()||!identity(before,after)||!samePath(await realpath(root.dir),root.dir)||JSON.stringify(names)!==JSON.stringify(await jobNames(root.dir)))throw Error('Saved jobs changed.');}
 for(const record of proof){const current=await lstat(path.join(record.root.dir,record.name),{bigint:true});if(!identity(record.info,current)||current.nlink!==1n||current.isSymbolicLink())throw Error('Saved job changed.');}
 const afterRoots=await roots(data,profileRoot);if(JSON.stringify(inventory)!==JSON.stringify(afterRoots))throw Error('Saved job roots changed.');
 const time=job=>Date.parse(job.updatedAt??job.createdAt??'')||0;items.sort((a,b)=>time(b)-time(a)||a.id.localeCompare(b.id));
 return {revision:createHash('sha256').update(JSON.stringify([inventory,rootProof.map(({before})=>[String(before.ino),String(before.dev),String(before.mtimeNs),String(before.ctimeNs)]),proof.map(({name,hash})=>[name,hash])])).digest('hex'),items,records};
}
export function createOrdinarySavedJobsReader({data,profileRoot,readOwned,assertCurrent,isClosing}){
 if(profileRoot&&!samePath(path.join(profileRoot,'work'),data))throw Error('Saved jobs profile owner mismatch.');
 const cursors=new Map();let serial=0,revision=null,pageOffset=0,pageIds=[];
 return async function jobs(params){
  if(isClosing()||!params||params.operation!=='jobs'||Object.keys(params).some(key=>!['operation','cursor','revision','inspectJobId'].includes(key))||params.cursor!==undefined&&(typeof params.cursor!=='string'||!params.cursor||params.cursor.length>100)||params.inspectJobId!==undefined&&(typeof params.inspectJobId!=='string'||!NAME.test(params.inspectJobId+'.json')||params.cursor!==undefined))throw Error('Invalid saved jobs request.');
  const inspecting=params.inspectJobId!==undefined;let offset=0;
  if(inspecting){if(params.revision!==revision||!pageIds.includes(params.inspectJobId))throw Error('Saved job inspection is stale.');offset=pageOffset;}
  else if(!params.cursor){serial++;cursors.clear();revision=null;}else{if(params.revision!==revision||!cursors.has(params.cursor))throw Error('Saved jobs page changed.');offset=cursors.get(params.cursor);cursors.delete(params.cursor);}
  const generation=serial;await assertCurrent();const current=await snapshot(data,profileRoot,readOwned);await assertCurrent();if(isClosing()||generation!==serial)throw Error('Saved jobs owner changed.');
  if(params.cursor||inspecting){if(current.revision!==revision)throw Error('Saved jobs changed.');}else revision=current.revision;
  const items=current.items.slice(offset,offset+PAGE_SIZE);
  if(inspecting){const record=current.records.get(params.inspectJobId),row=items.find(item=>item.id===params.inspectJobId);if(!record||!row?.stageInspectionAvailable)throw Error('Saved job inspection unavailable.');row.diagnostics.privateOutput=await inspectWorkPrivateStage(record);await assertCurrent();const after=await snapshot(data,profileRoot,readOwned);if(isClosing()||serial!==generation||after.revision!==current.revision)throw Error('Saved job changed during inspection.');await assertCurrent();}
  pageOffset=offset;pageIds=items.map(item=>item.id);cursors.clear();let nextCursor=null;if(offset+items.length<current.items.length){nextCursor=randomUUID();cursors.set(nextCursor,offset+items.length);}return {revision,items,nextCursor};
 };
}
