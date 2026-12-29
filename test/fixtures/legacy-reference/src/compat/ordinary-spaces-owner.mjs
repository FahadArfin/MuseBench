// Ordinary local Spaces owner: the native host owns the fixed directories and
// protection/publication capabilities; only the retained loopback hub is used.
import path from 'node:path';
import {lstat,readFile,open,unlink} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import {createSpacesHub} from '../spaces/hub.mjs';
import {createSpacesClient} from '../spaces/client.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const exact=(v,k)=>v&&typeof v==='object'&&!Array.isArray(v)&&Object.keys(v).sort().join(',')===[...k].sort().join(',');
const error=code=>Object.assign(Error('Local Spaces unavailable.'),{code});
const textOk=(v,max,empty=false)=>typeof v==='string'&&v.length<=max&&(empty||v.trim().length>0)&&!/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/.test(v);
const uuid=v=>typeof v==='string'&&/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/i.test(v);
function reviewDigest(value) {
 return sha(JSON.stringify(value,(_key,item)=>item&&typeof item==='object'&&!Array.isArray(item)?
  Object.fromEntries(Object.keys(item).sort().map(key=>[key,item[key]])):item));
}
async function verifyColdDatabase(root,expected) {
 const target=path.join(root,'hub','spaces.sqlite');
 const noJournal=async()=>{
  for(const suffix of ['-wal','-shm','-journal']){
   try{await lstat(target+suffix);}catch(e){if(e.code==='ENOENT')continue;throw e;}
   throw error('stale');
  }
 };
 await noJournal();
 const before=await lstat(target,{bigint:true}),regular=stat=>stat.isFile()&&!stat.isSymbolicLink()&&stat.nlink===1n;
 if(!regular(before)||before.size>64n*1024n*1024n)throw error('stale');
 const size=Number(before.size),same=stat=>regular(stat)&&stat.ino===before.ino&&stat.size===before.size;
 const file=await open(target,'r'),chunk=Buffer.alloc(64*1024),hash=createHash('sha256');
 try{
  const opened=await file.stat({bigint:true});
  // Windows path stats and handle stats use different device identifiers.
  // Compare each against its own preimage and compare the file ID across both.
  if(!same(opened)||process.platform!=='win32'&&opened.dev!==before.dev)throw error('stale');
  let count=0;
  while(count<size){const {bytesRead}=await file.read(chunk,0,Math.min(chunk.length,size-count),count);
   if(!bytesRead)throw error('stale');hash.update(chunk.subarray(0,bytesRead));count+=bytesRead;}
  const end=await file.stat({bigint:true}),named=await lstat(target,{bigint:true});
  if(!same(end)||end.dev!==opened.dev||!same(named)||named.dev!==before.dev||hash.digest('hex')!==expected)throw error('stale');
  await noJournal();
 }finally{chunk.fill(0);await file.close();}
}
export async function openOrdinarySpaces({dataDir,assertCurrent,protection,publishFile}={}){
 if(!path.isAbsolute(dataDir??'')||typeof assertCurrent!=='function'||typeof protection?.encrypt!=='function'||typeof protection?.decrypt!=='function'||typeof publishFile!=='function')throw error('unavailable');
 let hub,opening,closed=false,unknown=false,busy=false,serial=0,reviewingSnapshot=false;const config=path.join(dataDir,'hub.json');
 async function localHub(){
  await assertCurrent();if(closed)throw error('unavailable');if(hub)return hub;if(opening)return opening;
  opening=(async()=>{let port=0;try{const st=await lstat(config);if(!st.isFile()||st.isSymbolicLink()||st.nlink!==1||st.size>1000)throw error('unavailable');const value=JSON.parse(await readFile(config,'utf8'));if(!exact(value,['port'])||!Number.isInteger(value.port)||value.port<1||value.port>65535)throw error('unavailable');port=value.port;}catch(e){if(e.code!=='ENOENT')throw e;}
   if(reviewingSnapshot){
    if(!port)throw error('stale');
    const db=await lstat(path.join(dataDir,'hub','spaces.sqlite'));
    if(!db.isFile()||db.isSymbolicLink()||db.nlink!==1)throw error('stale');
   }
   const created=await createSpacesHub({dataDir:path.join(dataDir,'hub'),host:'127.0.0.1',port});try{if(!port){const bytes=Buffer.from(JSON.stringify({port:Number(new URL(created.url).port)})),tempLeaf=`.hub-${randomUUID()}.tmp`,tmp=path.join(dataDir,tempLeaf);let h;try{h=await open(tmp,'wx',0o600);await h.writeFile(bytes);await h.sync();await h.close();h=null;await publishFile({phase:'port',tempLeaf,destinationLeaf:'hub.json',bytes:bytes.length,sha256:sha(bytes),expectedSha256:null});}finally{await h?.close();await unlink(tmp).catch(()=>{});}}await assertCurrent();hub=created;return hub;}catch(e){await created.close();throw e;}})();
  try{return await opening;}finally{opening=null;}
 }
 const fetcher=(url,options)=>{if(closed||!hub||url!==hub.url+'/v1'||options.redirect!=='error')throw error('unavailable');return fetch(url,options);};
 let initialConnections='missing';
 const decryptConnections=async bytes=>{
  const plaintext=await protection.decrypt(bytes);
  initialConnections=sha(bytes);
  return plaintext;
 };
 await assertCurrent();const client=await createSpacesClient({dataDir,encrypt:protection.encrypt,decrypt:decryptConnections,getLocalHub:localHub,fetcher,publishConnections:publishFile});if(client.getState().error){await client.close();throw error('unavailable');}
 let commentPageId=null,commentOffset=0;
 const pageSize=5;
 function projection(state){
  const local=state.spaces.filter(s=>s.local),pageId=state.page?.id??null;
  if(pageId!==commentPageId){commentPageId=pageId;commentOffset=0;}
  const comments=pageId?state.comments:[];
  commentOffset=Math.min(commentOffset,Math.floor(Math.max(0,comments.length-1)/pageSize)*pageSize);
  const discussion={offset:commentOffset,total:comments.length,items:comments.slice(commentOffset,commentOffset+pageSize)};
  return {serial,spaces:local.map(s=>({id:s.id,name:s.name})),activeId:local.some(s=>s.id===state.activeId)?state.activeId:null,snapshot:state.snapshot?{space:state.snapshot.space,self:state.snapshot.self,pages:state.snapshot.pages}:null,page:state.page,history:state.history,discussion,conflict:state.conflict===true};
 }
 async function request(p){
  if(closed||unknown||busy||!p||typeof p.operation!=='string')throw error('unavailable');busy=true;let dispatched=false;
  try{await assertCurrent();const before=client.getState();if(p.operation==='list'&&exact(p,['operation']))return projection(before);
   let command,prior;
   const ownsPage=p.serial===serial&&uuid(p.pageId)&&p.pageId===before.page?.id&&before.page.type==='note'&&before.spaces.some(s=>s.id===before.activeId&&s.local)&&before.snapshot?.self?.role==='owner';
   if(p.operation==='pageComments'&&ownsPage&&exact(p,['operation','serial','pageId','offset'])){
    if(!Number.isSafeInteger(p.offset)||p.offset<0||p.offset>=before.comments.length||p.offset%pageSize!==0)throw error('rejected');
    commentOffset=p.offset;serial++;return projection(before);
   }
   if(p.operation==='create'&&exact(p,['operation','serial','name','displayName'])&&p.serial===serial&&textOk(p.name,100)&&textOk(p.displayName,100))command={type:'create',name:p.name,description:'',displayName:p.displayName};
   else if(p.operation==='select'&&exact(p,['operation','serial','id'])&&p.serial===serial&&uuid(p.id)&&before.spaces.some(s=>s.id===p.id&&s.local))command={type:'select',id:p.id};
   else if(p.operation==='refresh'&&exact(p,['operation','serial'])&&p.serial===serial&&before.spaces.some(s=>s.id===before.activeId&&s.local))command={type:'refresh'};
   else if(p.operation==='openPage'&&exact(p,['operation','serial','pageId'])&&p.serial===serial&&uuid(p.pageId)&&before.snapshot?.pages.some(x=>x.id===p.pageId&&x.type==='note')&&before.spaces.some(s=>s.id===before.activeId&&s.local))command={type:'openPage',pageId:p.pageId};
   else if(p.operation==='savePage'&&exact(p,['operation','serial','pageId','expectedRevision','title','body'])&&p.serial===serial&&before.spaces.some(s=>s.id===before.activeId&&s.local)&&before.snapshot?.self?.role==='owner'&&textOk(p.title,160)&&textOk(p.body,100000,true)&&(p.pageId===null&&p.expectedRevision===null||uuid(p.pageId)&&Number.isSafeInteger(p.expectedRevision)&&before.page?.id===p.pageId&&before.page?.revision===p.expectedRevision&&before.page?.type==='note'))command={type:'savePage',...(p.pageId?{pageId:p.pageId,expectedRevision:p.expectedRevision}:{}),title:p.title,body:p.body};
   else if(ownsPage&&p.operation==='restorePage'&&exact(p,['operation','serial','pageId','expectedRevision','revision'])&&Number.isSafeInteger(p.expectedRevision)&&p.expectedRevision===before.page.revision&&Number.isSafeInteger(p.revision)&&p.revision>0&&p.revision<p.expectedRevision&&before.history.some(row=>row.revision===p.revision)){
    const local=await localHub();prior=local.inspectNoteRevision({spaceId:before.snapshot.space.id,pageId:p.pageId,revision:p.revision});await assertCurrent();
    command={type:'restorePage',pageId:p.pageId,expectedRevision:p.expectedRevision,revision:p.revision};
   }
   else if(ownsPage&&p.operation==='comment'&&exact(p,['operation','serial','pageId','text'])&&textOk(p.text,4000)&&before.comments.length<200)command={type:'comment',pageId:p.pageId,text:p.text};
   else if(ownsPage&&p.operation==='resolveComment'&&exact(p,['operation','serial','pageId','commentId','resolved'])&&uuid(p.commentId)&&typeof p.resolved==='boolean'&&before.comments.some(c=>c.id===p.commentId&&c.canResolve&&c.resolved!==p.resolved))command={type:'resolveComment',pageId:p.pageId,commentId:p.commentId,resolved:p.resolved};
   else throw error('rejected');
   dispatched=['create','select','savePage','restorePage','comment','resolveComment'].includes(p.operation);const state=await client.dispatch(command);await assertCurrent();if(state.conflict){serial++;return projection(state);}if(state.error){if(dispatched)throw error('unknown');throw error('unavailable');}
   if(p.operation==='create'&&(!state.spaces.some(s=>s.id===state.activeId&&s.local)||state.snapshot?.self?.role!=='owner'))throw error('unknown');
   if(p.operation==='savePage'&&(!state.page||state.page.title!==p.title||state.page.body!==p.body||state.page.revision!==(p.pageId?p.expectedRevision+1:1)))throw error('unknown');
   if(p.operation==='restorePage'){
    const history=state.history,retained=before.history.slice(0,29);const published=hub.inspectNoteRevision({spaceId:before.snapshot.space.id,pageId:p.pageId,revision:p.expectedRevision+1});
    if(state.activeId!==before.activeId||state.page?.id!==p.pageId||state.page?.type!=='note'||state.page?.revision!==p.expectedRevision+1||state.page.title!==prior.title||state.page.body!==prior.body||published.title!==prior.title||published.body!==prior.body||history[0]?.revision!==p.expectedRevision+1||retained.some(row=>!history.some(now=>now.revision===row.revision&&now.title===row.title&&now.by===row.by&&now.at===row.at)))throw error('unknown');
   }
   if(p.operation==='comment'||p.operation==='resolveComment'){
    if(state.activeId!==before.activeId||state.page?.id!==p.pageId)throw error('unknown');
    let index;
    if(p.operation==='comment'){
     const ids=new Set(before.comments.map(c=>c.id));
     const added=state.comments.filter(c=>!ids.has(c.id)&&c.text===p.text&&c.by===before.snapshot.self.name&&!c.resolved);
     if(added.length!==1)throw error('unknown');
     index=state.comments.findIndex(c=>c.id===added[0].id);
    }else{
     index=state.comments.findIndex(c=>c.id===p.commentId&&c.resolved===p.resolved);
     if(index<0)throw error('unknown');
    }
    commentOffset=Math.floor(index/pageSize)*pageSize;
   }
   serial++;return projection(state);
  }catch(e){if(dispatched||e.code==='unknown'){unknown=true;throw error('unknown');}throw e;}finally{busy=false;}
 }
 async function resumeSnapshot(review){
  if(serial!==0||hub||opening||busy||reviewingSnapshot||closed||unknown||
   !exact(review,['database','state','pageId','offset','serial'])||typeof review.database!=='string'||!/^[a-f0-9]{64}$/.test(review.database)||
   typeof review.state!=='string'||!/^[a-f0-9]{64}$/.test(review.state)||!(review.pageId===null||uuid(review.pageId))||
   !Number.isSafeInteger(review.offset)||review.offset<0||review.offset>=200||review.offset%5||review.pageId===null&&review.offset!==0||
   !Number.isSafeInteger(review.serial)||review.serial<1+(review.pageId===null?0:1)+(review.offset?1:0))throw error('stale');
  reviewingSnapshot=true;
  try{
   await assertCurrent();await verifyColdDatabase(dataDir,review.database);
   let actual=await request({operation:'refresh',serial:0});
   if(review.pageId!==null)actual=await request({operation:'openPage',serial:actual.serial,pageId:review.pageId});
   if(review.offset)actual=await request({operation:'pageComments',serial:actual.serial,pageId:review.pageId,offset:review.offset});
   if(reviewDigest({...actual,serial:review.serial})!==review.state)throw error('stale');
   serial=review.serial;
  }catch{throw error('stale');}finally{reviewingSnapshot=false;}
 }
 return Object.freeze({request,initialConnections,resumeSnapshot,async close(){if(closed)return;closed=true;let failure;try{await client.close();}catch(e){failure=e;}try{await opening?.catch(()=>{});await hub?.close();}catch(e){failure??=e;}if(failure)throw failure;}});
}
