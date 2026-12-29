// Private native Sites facade. A host must own and serialize the Sites storage
// slot before constructing this object; editor paths are keys in a saved bundle.
import {createHash,randomUUID} from 'node:crypto';
import path from 'node:path';
import {lstat} from 'node:fs/promises';
import {isDeepStrictEqual} from 'node:util';
import {createSitesService,readSavedSites} from '../sites/index.mjs';
import {isEditableSiteFile,isLosslessSiteFileEdit,LIMITS as BUNDLE_LIMITS,readSiteFile} from '../sites/files.mjs';
import {checkPath,readBytes} from '../sites/storage.mjs';
import {sitePreviewUrl} from '../../electron/sites-protocol.mjs';
import {prepareSitePreviewBundle} from './site-preview-source.mjs';
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const exact=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).sort().join(',')===[...keys].sort().join(',');
const fail=code=>Object.assign(Error('Local Sites unavailable.'),{code});
const blocked=()=>{throw Error('External Sites capability unavailable.');};
const opts=dataDir=>({dataDir,providerFactory:()=>new Proxy({},{get:()=>blocked})});
const SOURCE_BYTES=64*1024,SOURCE_PAGE=8;
const shortcut=file=>file==='index.html'||file==='styles.css';
const editableEntry=entry=>entry.bytes<=SOURCE_BYTES&&isEditableSiteFile(entry.path);
export async function openOrdinarySites({dataDir,assertCurrent,assertMutation,publishLocalFile}={}){
 if(!path.isAbsolute(dataDir??'')||typeof assertCurrent!=='function'||typeof assertMutation!=='function'||typeof publishLocalFile!=='function')throw fail('unavailable');
 await assertCurrent();let loadedRevision=null;
 const service=await createSitesService({...opts(dataDir),publishLocalFile,onInitialLibraryRevision:revision=>{loadedRevision=revision;}});
 let closed=false,busy=false,unknown=false,expected,selected=null;
 async function persisted(includeRaw=false){
  await assertCurrent();const file=path.join(dataDir,'library.json');let bytes;
  try{await checkPath(file);const stat=await lstat(file);if(!stat.isFile()||stat.isSymbolicLink()||stat.nlink!==1)throw fail('unavailable');bytes=await readBytes(file,4*1024*1024);}catch(e){if(e.code==='ENOENT')return {revision:null,items:[],activeId:null};throw e;}
  const value=JSON.parse(bytes.toString('utf8')),records=readSavedSites(value);await assertCurrent();return {revision:hash(bytes),activeId:value.activeId??null,items:[...records.values()].map(({item})=>({id:item.id,title:item.title,description:item.description,draftHash:item.draftHash})),...(includeRaw?{raw:value,normalized:[...records.values()]}:{})};
 }
 let selectedFile = null,sourceReview=null,preview=null;
 const revokePreview=()=>{if(preview){for(const buffer of preview.buffers)buffer?.fill(0);preview=null;}};
 let initial;
 try{initial=await persisted();if(initial.revision!==loadedRevision)throw fail('stale');}
 catch(error){await service.close();throw error;}
 expected=initial.revision;
 const sourceFile = params => Object.hasOwn(params,'file') ? params.file : 'index.html';
 function sourceState(item) {
  const state=service.getState();
  if(state.activeId!==item.id||state.site?.draftHash!==item.draftHash||state.files.length<1||state.files.length>BUNDLE_LIMITS.files)throw fail('stale');
  return state;
 }
 async function readSource(disk, item, file, allowOversizedIndex=false) {
  const files=sourceState(item).files;
  let text=null;
  if(file!==null){
   const entry=files.find(entry=>entry.path===file);
   if(!entry||!isEditableSiteFile(file))throw fail('unavailable');
   if(entry.bytes>SOURCE_BYTES){
    if(!allowOversizedIndex||file!=='index.html')throw fail('unavailable');
    file=null;
   }else{
    ({text}=await service.readFile(file));
    if(Buffer.byteLength(text)>SOURCE_BYTES)throw fail('unavailable');
   }
  }
  const final = await current();
  if (final.revision !== disk.revision) throw fail('stale');
  selected = item.id;
  selectedFile = file;
  return {revision:disk.revision,item,text,file,hasStyles:files.some(entry=>entry.path==='styles.css'&&editableEntry(entry))};
 }
 async function current(){if(closed||unknown)throw fail('unavailable');const state=await persisted();if(state.revision!==expected)throw fail('stale');return state;}
 async function confirmed(state,condition,{allowHostingError=false}={}){const fresh=await createSitesService(opts(dataDir));try{const snapshot=fresh.getState();if(snapshot.error&&!(allowHostingError&&snapshot.error.startsWith('The hosting connection could not be opened.'))||!condition(snapshot))throw fail('unknown');}finally{await fresh.close();}const disk=await persisted();if(disk.revision!==state.revision)throw fail('unknown');return disk;}
 async function adoptNativeReview(review,before){
  if(!exact(review,['revision','selection'])||!(review.revision===null||typeof review.revision==='string'&&/^[a-f0-9]{64}$/.test(review.revision)))throw fail('rejected');
  if(review.revision!==before.revision)throw fail('stale');
  const binding=review.selection;
  if(binding!==null&&(!exact(binding,['id','draftHash','file','bundleRevision'])||typeof binding.bundleRevision!=='string'||!/^[a-f0-9]{64}$/.test(binding.bundleRevision)||!(binding.file===null||isEditableSiteFile(binding.file))))throw fail('rejected');
  revokePreview();sourceReview=null;selected=null;selectedFile=null;
  if(binding===null)return;
  const item=before.items.find(item=>item.id===binding.id&&item.draftHash===binding.draftHash);
  if(!item)throw fail('stale');
  const state=await service.selectLocalRead(item.id,binding.bundleRevision);
  if(state.error||state.activeId!==item.id||state.site?.draftHash!==item.draftHash)throw fail('unavailable');
  const entry=state.files.find(entry=>entry.path===(binding.file??'index.html'));
  if(!entry||(binding.file===null?entry.bytes<=SOURCE_BYTES:!editableEntry(entry)))throw fail('stale');
  await current();selected=item.id;selectedFile=binding.file;
 }
 async function request(params,nativeReview){
  if(busy||!params||typeof params.operation!=='string')throw fail('rejected');busy=true;let dispatched=false;
  try{
   const before=await current();
   if(nativeReview!==undefined)await adoptNativeReview(nativeReview,before);
   if(params.operation==='list'&&exact(params,['operation']))return before;
   const file = sourceFile(params);
   const sameRevision = params.revision === before.revision;
   const selectedItem = before.items.find(item => item.id === params.id);
   if(params.operation==='files'||params.operation==='openFile'){
    const listing=params.operation==='files',keys=['operation','revision','id','draftHash'];
    if(!exact(params,[...keys,...(listing?['offset']:['file','pageId'])])||!sameRevision||selected!==params.id||!selectedItem||selectedItem.draftHash!==params.draftHash)throw fail('rejected');
    const binding={id:params.id,revision:before.revision,draftHash:params.draftHash};
    if(listing){
     const {offset}=params;
     if(!Number.isSafeInteger(offset)||offset<0||offset>=BUNDLE_LIMITS.files||offset%SOURCE_PAGE!==0)throw fail('rejected');
     sourceReview=null;
     const eligible=sourceState(selectedItem).files.filter(editableEntry);
     if(offset>0&&offset>=eligible.length)throw fail('rejected');
     const files=eligible.slice(offset,offset+SOURCE_PAGE).map(({path,bytes})=>({path,bytes}));
     const final=await current();if(final.revision!==before.revision)throw fail('stale');
     const page={owner:binding,offset,total:eligible.length,pageId:randomUUID(),files};
     sourceReview={pageId:page.pageId,owner:binding,paths:new Set(files.map(file=>file.path))};
     return page;
    }
    if(!sourceReview||sourceReview.pageId!==params.pageId||!isDeepStrictEqual(sourceReview.owner,binding)||!sourceReview.paths.has(file))throw fail('rejected');
    revokePreview();
    return await readSource(before,selectedItem,file);
   }
   if(['previewOpen','previewManifest','previewChunk','previewRevoke'].includes(params.operation)){
    const op=params.operation,keys=['operation','revision','id','draftHash',...(op==='previewOpen'?[]:['transferId']),...(op==='previewManifest'?['index']:op==='previewChunk'?['index','offset']:[])];
    if(!exact(params,keys)||!sameRevision||selected!==params.id||!selectedItem||selectedItem.draftHash!==params.draftHash)throw fail('rejected');
    const verify=async()=>{const disk=await current(),state=service.getState();if(disk.revision!==before.revision||selected!==params.id||state.activeId!==params.id||state.site?.draftHash!==params.draftHash)throw fail('stale');};
    await verify();
    if(op==='previewOpen'){
     revokePreview();const bundle=await service.getBundle(params.id,params.draftHash);if(!bundle||bundle.hash!==params.draftHash||!Array.isArray(bundle.files)||!bundle.files.length||bundle.files.length>200)throw fail('unavailable');
     const prepared=await prepareSitePreviewBundle({bundle,siteId:params.id,draftHash:params.draftHash,previewUrl:sitePreviewUrl(params.id,params.draftHash)});if(!prepared||prepared.buffers.some(b=>b.length>5*1024*1024)||prepared.buffers.reduce((n,b)=>n+b.length,0)>25*1024*1024)throw fail('unavailable');
     await verify();const {manifest,buffers}=prepared;preview={manifest,buffers,revision:before.revision,itemId:params.id,draftHash:params.draftHash,manifestOffset:Math.min(4,manifest.resources.length),index:0,offset:0};
     return {...manifest,resources:manifest.resources.slice(0,4),offset:0,totalResources:manifest.resources.length};
    }
    if(!preview||preview.manifest.id!==params.transferId||preview.revision!==before.revision||preview.itemId!==params.id||preview.draftHash!==params.draftHash||preview.manifest.expiresAt<Date.now()){revokePreview();throw fail('stale');}
    if(op==='previewRevoke'){revokePreview();return {revoked:true};}
    if(op==='previewManifest'){
     if(!Number.isSafeInteger(params.index)||params.index!==preview.manifestOffset||params.index>=preview.manifest.resources.length)throw fail('rejected');
     const offset=params.index,resources=preview.manifest.resources.slice(offset,offset+4);preview.manifestOffset+=resources.length;await verify();return {...preview.manifest,resources,offset,totalResources:preview.manifest.resources.length};
    }
    if(preview.manifestOffset!==preview.manifest.resources.length||!Number.isSafeInteger(params.index)||params.index!==preview.index||!Number.isSafeInteger(params.offset)||params.offset!==preview.offset||preview.index>=preview.buffers.length)throw fail('rejected');
    const buffer=preview.buffers[preview.index],end=Math.min(buffer.length,preview.offset+32768),done=end===buffer.length,chunk={id:preview.manifest.id,index:preview.index,offset:preview.offset,body:buffer.subarray(preview.offset,end).toString('base64'),done};await verify();
    if(done){buffer.fill(0);preview.buffers[preview.index]=null;preview.index++;preview.offset=0;}else preview.offset=end;return chunk;
   }
   // Any selection or saved-draft change invalidates issued preview material.
   if(['open','create','save','saveVersion','updateMetadata'].includes(params.operation))revokePreview();
   if(params.operation==='updateMetadata'){
    const updatesAddress=Object.hasOwn(params,'slug');
    if(!exact(params,['operation','revision','id','draftHash','title','description',...(updatesAddress?['slug']:[])])||updatesAddress&&(typeof params.slug!=='string'||!/^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$/.test(params.slug))||!sameRevision||selected!==params.id||!selectedItem||selectedItem.draftHash!==params.draftHash||typeof params.title!=='string'||!params.title.trim()||params.title!==params.title.trim()||params.title.length>160||params.title.includes('\0')||typeof params.description!=='string'||params.description!==params.description.trim()||params.description.length>2000||params.description.includes('\0'))throw fail('rejected');
    const snapshot=service.getState(),privateBefore=await persisted(true),site=snapshot.site;
    if(privateBefore.revision!==before.revision||snapshot.activeId!==params.id||!site||site.id!==params.id||site.draftHash!==params.draftHash||typeof site.slug!=='string'||!exact(privateBefore.raw,['version','activeId','teamId','sites'])||!(privateBefore.raw.activeId===null||privateBefore.raw.sites.some(row=>row.item.id===privateBefore.raw.activeId))||!(privateBefore.raw.teamId===null||typeof privateBefore.raw.teamId==='string')||!isDeepStrictEqual(privateBefore.raw.sites,privateBefore.normalized))throw fail('stale');
    const record=privateBefore.raw.sites.find(row=>row.item.id===params.id),nextSlug=updatesAddress?params.slug:site.slug;
    if(updatesAddress&&(!record||record.remote!==null||record.pending!==null||site.url!==null||site.remoteId!==null||site.liveVersionId!==null))throw fail('rejected');
    await assertMutation();await current();dispatched=true;
    const result=await service.updateLocalMetadata({type:'update',title:params.title,description:params.description,slug:nextSlug},privateBefore.raw.activeId);if(result.error)throw fail('unknown');
    const disk=await persisted(true),item=disk.items.find(row=>row.id===params.id),previous=privateBefore.raw.sites.find(row=>row.item.id===params.id),updated=disk.raw.sites.find(row=>row.item.id===params.id);
    if(!item||!previous||!updated||item.title!==params.title||item.description!==params.description||item.draftHash!==params.draftHash||disk.activeId!==privateBefore.raw.activeId||typeof updated.item.updatedAt!=='string'||!Number.isFinite(Date.parse(updated.item.updatedAt)))throw fail('unknown');
    const normalizedAfter=structuredClone(disk.raw),restored=normalizedAfter.sites.find(row=>row.item.id===params.id);restored.item.title=previous.item.title;restored.item.description=previous.item.description;restored.item.updatedAt=previous.item.updatedAt;if(updatesAddress)restored.item.slug=previous.item.slug;
    if(!isDeepStrictEqual(normalizedAfter,privateBefore.raw)||updated.item.slug!==nextSlug||result.site?.slug!==nextSlug||result.site?.title!==params.title||result.site?.description!==params.description)throw fail('unknown');
    await confirmed(disk,state=>state.activeId===privateBefore.raw.activeId&&state.items.some(item=>item.id===params.id&&item.slug===nextSlug&&item.title===params.title&&item.description===params.description&&item.draftHash===params.draftHash),{allowHostingError:true});
    sourceReview=null;expected=disk.revision;const opened=await readSource(disk,item,selectedFile);return updatesAddress?{...opened,localSlug:nextSlug}:opened;
   }
   if(params.operation==='versionRead'){
    const readableFile=shortcut(params.file)||(typeof selectedFile==='string'&&params.file===selectedFile&&isEditableSiteFile(selectedFile));
    if(!exact(params,['operation','revision','id','draftHash','versionId','versionHash','file'])||!sameRevision||selected!==params.id||!selectedItem||selectedItem.draftHash!==params.draftHash||!readableFile||typeof params.versionId!=='string'||typeof params.versionHash!=='string')throw fail('rejected');
    const state=service.getState(),version=state.versions.find(v=>v.id===params.versionId&&v.hash===params.versionHash);if(state.activeId!==params.id||state.site?.draftHash!==params.draftHash||!version)throw fail('stale');
    const bundle=await service.getBundle(params.id,version.hash);if(!bundle||bundle.hash!==version.hash)throw fail('unavailable');const entry=bundle.files.find(v=>v.path===params.file);let text=null;if(entry){if(entry.bytes>65536)throw fail('unavailable');text=readSiteFile(bundle,params.file);if(Buffer.byteLength(text)>65536)throw fail('unavailable');}
    const after=await current(),again=service.getState();if(after.revision!==before.revision||again.activeId!==params.id||again.site?.draftHash!==params.draftHash||!again.versions.some(v=>v.id===version.id&&v.hash===version.hash))throw fail('stale');
    return {revision:before.revision,itemId:params.id,draftHash:params.draftHash,versionId:version.id,versionHash:version.hash,file:params.file,present:!!entry,text};
   }
   if(params.operation==='versions'||params.operation==='saveVersion'){
    const save=params.operation==='saveVersion',keys=['operation','revision','id','draftHash',...(save?['label','expectedLatest']:[])];
    if(!exact(params,keys)||!sameRevision||selected!==params.id||!selectedItem||selectedItem.draftHash!==params.draftHash)throw fail('rejected');
    const snapshot=service.getState();if(snapshot.activeId!==params.id||snapshot.site?.draftHash!==params.draftHash||!Array.isArray(snapshot.versions)||snapshot.versions.length>30)throw fail('stale');
    const project=({id,number,label,createdAt,hash,fileCount,bytes,status})=>({id,number,label:typeof label==='string'?label:null,createdAt:typeof createdAt==='string'?createdAt:null,hash,fileCount:Number.isSafeInteger(fileCount)?fileCount:null,bytes:Number.isSafeInteger(bytes)?bytes:null,status:typeof status==='string'?status:null});const rows=snapshot.versions.map(project);
    if(!save){await current();return {revision:before.revision,item:selectedItem,versions:rows};}
    if(typeof params.label!=='string'||!params.label.trim()||params.label!==params.label.trim()||params.label.length>160||/[\x00-\x1f\x7f]/.test(params.label)||!(params.expectedLatest===null||typeof params.expectedLatest==='string')||params.expectedLatest!==(rows[0]?.id??null)||rows.length>=30||rows[0]?.hash===params.draftHash)throw fail('rejected');
    await assertMutation();await current();dispatched=true;const result=await service.dispatch({type:'saveVersion',label:params.label});if(result.error)throw fail('unknown');
    const disk=await persisted(),item=disk.items.find(item=>item.id===params.id),versions=result.versions?.map(project);
    if(!item||!isDeepStrictEqual(disk.items,before.items)||disk.activeId!==params.id||!Array.isArray(versions)||versions.length!==rows.length+1||!isDeepStrictEqual(versions.slice(1),rows)||versions[0].hash!==params.draftHash||versions[0].label!==params.label||versions[0].status!=='saved'||versions[0].number!==rows.length+1||rows.some(row=>row.id===versions[0].id))throw fail('unknown');
    await confirmed(disk,state=>state.activeId===params.id&&state.site?.draftHash===params.draftHash&&isDeepStrictEqual(state.versions,result.versions));sourceReview=null;expected=disk.revision;return {revision:disk.revision,item,versions};
   }
   if (params.operation === 'open') {
    const keys = ['operation','revision','id'];
    const bound=Object.hasOwn(params,'draftHash'),explicitFile=Object.hasOwn(params,'file');
    if(!exact(params,[...keys,...(bound?['draftHash']:[]),...(explicitFile?['file']:[])])
      ||!shortcut(file)||!sameRevision||!selectedItem||bound&&params.draftHash!==selectedItem.draftHash)throw fail('rejected');
    selected = null;
    selectedFile = null;
    sourceReview=null;
    const result = await service.selectLocalRead(params.id);
    if (result.error) throw fail('unavailable');
    return await readSource(before,selectedItem,file,bound&&!explicitFile);
   }
   if (params.operation === 'create') {
    const template = Object.hasOwn(params,'template') ? params.template : 'blank';
    const keys = ['operation','revision','title'];
    if (!(exact(params,keys) || exact(params,[...keys,'template'])) || !['blank','portfolio','landing'].includes(template)
      || !sameRevision || before.items.length >= 50 || typeof params.title !== 'string' || params.title !== params.title.trim()
      || params.title.length === 0 || params.title.length > 160) throw fail('rejected');
    await assertMutation();
    dispatched = true;
    const result = await service.dispatch({type:'create',title:params.title,description:'',template});
    if (result.error) throw fail('unknown');
    const disk = await persisted();
    const item = disk.items.find(item => item.id === result.activeId);
    if (!item || before.items.some(prior => prior.id === item.id) || item.title !== params.title) throw fail('unknown');
    await confirmed(disk,state => state.activeId === item.id && state.site?.draftHash === item.draftHash);
    sourceReview=null;
    expected = disk.revision;
    return await readSource(disk,item,'index.html');
   }
   if (params.operation === 'save') {
    const keys = ['operation','revision','id','draftHash','text'];
    if (!(exact(params,keys) || exact(params,[...keys,'file'])) || selectedFile !== file
      || !sameRevision || selected !== params.id || !selectedItem || selectedItem.draftHash !== params.draftHash
      || typeof params.text !== 'string' || Buffer.byteLength(params.text) > SOURCE_BYTES
      || !isLosslessSiteFileEdit(file,params.text)) throw fail('rejected');
    const files=sourceState(selectedItem).files,entry=files.find(entry=>entry.path===file);
    if(!entry||!editableEntry(entry)||files.reduce((bytes,row)=>bytes+row.bytes,0)-entry.bytes+Buffer.byteLength(params.text)>BUNDLE_LIMITS.totalBytes)throw fail('rejected');
    await assertMutation();
    await current();
    dispatched = true;
    const result = await service.dispatch({type:'saveFile',path:file,text:params.text});
    if (result.error) throw fail('unknown');
    const disk = await persisted();
    const item = disk.items.find(item => item.id === params.id);
    if (!item || item.draftHash !== result.site?.draftHash) throw fail('unknown');
    await confirmed(disk,state => state.activeId === item.id && state.site?.draftHash === item.draftHash);
    sourceReview=null;
    expected = disk.revision;
    const receipt = await readSource(disk,item,file);
    if (receipt.text !== params.text) throw fail('unknown');
    return receipt;
   }
   throw fail('rejected');
  }catch(error){if(error.code==='stale'){revokePreview();sourceReview=null;}if(dispatched||error.code==='unknown'){revokePreview();sourceReview=null;unknown=true;throw fail('unknown');}throw error;}finally{busy=false;}
 }
 return Object.freeze({request,async close(){if(!closed){closed=true;sourceReview=null;revokePreview();await service.close();}}});
}
