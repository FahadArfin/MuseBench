import {createHash,randomUUID} from 'node:crypto';
import {lstat,realpath,mkdir,mkdtemp,readFile,writeFile,copyFile,rm,open,rename} from 'node:fs/promises';
import path from 'node:path';
import {constants} from 'node:fs';
import {createWorkRenderWorker} from './work-render-worker.mjs';
import {createWorkRenderHost,WORK_RENDER_DISPOSABLE_MARKER} from './work-render-host.mjs';
import {verifyWorkJobOutput} from '../work/jobs.mjs';
import {qualifyWorkMediaRuntime} from './work-media-runtime.mjs';
import {compileWorkRenderPlan} from '../shared/work-render-plan.mjs';
import {supportsPrivateStageRoot} from './work-private-stage.mjs';
import {hashWorkRenderFile} from './work-render-file-hash.mjs';

const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const capability=(kind,format)=>format==='mp4'&&kind==='video'?'video-encode':['mp4','gif'].includes(format)&&kind==='motion'?'motion-frames':format==='pptx'&&kind==='slides'?'pptx':format==='docx'&&kind==='document'?'docx':format==='pdf'?(kind==='document'?'document-pdf':['design','image','slides'].includes(kind)?'scene-pdf':null):['png','jpeg','webp'].includes(format)&&['design','image'].includes(kind)?'scene-raster':null;
const sourceWriter=(kind,format)=>format==='json'&&['design','image','slides','document','video','motion'].includes(kind)||kind==='video'&&['srt','vtt'].includes(format);
async function ordinary(target,{missing=false}={}){
 if(typeof target!=='string'||!path.isAbsolute(target)||target.includes('\0'))throw Error('Absolute host-owned path required.');
 const resolved=path.resolve(target);let cursor=path.parse(resolved).root;
 for(const part of path.relative(cursor,resolved).split(path.sep).filter(Boolean)){
  cursor=path.join(cursor,part);let info;try{info=await lstat(cursor);}catch(error){if(missing&&error.code==='ENOENT')continue;throw error;}
  if(info.isSymbolicLink()||path.resolve(await realpath(cursor))!==cursor)throw Error('Host render path changed.');
 }
 return resolved;
}
/** Host-only composition over the source studio's sole job writer. No part of
 * this object or its grants is accepted from a native/page request payload. */
export async function createWorkRenderIntegration({work,generation,stagingRoot,artifactRoot,electronPath,helperPath,entryPath,ffmpegPath,ffprobePath,runtimeHashes,runtimeLoader,qualificationTimeoutMs=45000,timeoutMs=180000}={}){
 if(!work||typeof generation!=='string'||!generation)throw Error('Work source and generation required.');
 if(!Number.isSafeInteger(qualificationTimeoutMs)||qualificationTimeoutMs<1||qualificationTimeoutMs>45000)throw Error('Finite runtime qualification deadline required.');
 for(const directory of [stagingRoot,artifactRoot]){await ordinary(directory,{missing:true});await mkdir(directory,{recursive:true});await ordinary(directory);}
 if(path.resolve(stagingRoot)===path.resolve(artifactRoot))throw Error('Private stages and managed artifacts require separate roots.');
 const paths={electronPath,helperPath,entryPath};
 async function qualify(signal){
  if(process.platform!=='win32'||!runtimeHashes||Object.values(paths).some(value=>!value))return false;
  for(const [key,file]of Object.entries(paths)){
   signal?.throwIfAborted();await ordinary(file);if(!(await lstat(file)).isFile()||! /^[a-f0-9]{64}$/.test(runtimeHashes[key]??'')||(await hashWorkRenderFile(file,{signal})).sha256!==runtimeHashes[key])throw Error('Retained render runtime integrity mismatch.');
  }
  return true;
 }
 let electronAvailable=false,mediaRuntime,nativePdf;
 // One fail-closed object is retained by the source studio/cache. It never
 // falls through to ambient tool discovery while optional checks are pending.
 const mediaCapabilities={available:false,mp4:false,gif:false,reasons:['The sealed native media runtime has not been qualified.']};
 let assets,jobs,closed=false,closing;
 const readiness={retained:{status:'idle'},media:{status:'idle'}},readyListeners=new Set();
 const unavailable=()=>Object.assign(Error('Retained Work runtime qualification is pending or unavailable.'),{code:'unavailable'});
 function beginQualification(kind){
  const state=readiness[kind];if(closed||state.promise)return state.promise;
  state.status='pending';state.controller=new AbortController();
  state.promise=(async()=>{
   let timer;
   try{
    if(kind==='media'){await beginQualification('retained');if(readiness.retained.status!=='ready')throw unavailable();}
    const signal=state.controller.signal;signal.throwIfAborted();
    timer=setTimeout(()=>state.controller.abort(Error('Optional Work runtime qualification timed out.')),qualificationTimeoutMs);
    if(kind==='retained'){
     if(runtimeLoader){const runtime=await runtimeLoader({signal});signal.throwIfAborted();for(const key of Object.keys(paths))paths[key]=runtime[key];runtimeHashes=runtime.runtimeHashes;ffmpegPath=runtime.ffmpegPath;ffprobePath=runtime.ffprobePath;nativePdf=runtime.nativePdf;}
     electronAvailable=await qualify(signal);if(!electronAvailable)throw unavailable();
     mediaRuntime=ffmpegPath||ffprobePath?{ffmpegPath,ffprobePath,runtimeHashes:{ffmpegPath:runtimeHashes?.ffmpegPath,ffprobePath:runtimeHashes?.ffprobePath}}:undefined;
    }else{
     const qualified=await qualifyWorkMediaRuntime(mediaRuntime,{signal});signal.throwIfAborted();if(!qualified?.available)throw unavailable();
     Object.assign(mediaCapabilities,qualified);
    }
    signal.throwIfAborted();if(closed)throw unavailable();state.status='ready';
   }catch{state.status=closed?'closed':'unavailable';if(kind==='retained')electronAvailable=false;}
   finally{clearTimeout(timer);if(!closed)for(const listener of readyListeners)try{listener();}catch{ /* Observers cannot change qualification. */ }}
  })();return state.promise;
 }
 function readinessReason(kind){return readiness[kind].status==='pending'?'Retained Work tools are being checked. Qualification is pending.':'The verified retained Work runtime is unavailable for this session.';}
 function requireReady(kind){if(closed)throw unavailable();beginQualification(kind);if(readiness[kind].status!=='ready')throw Object.assign(Error(readinessReason(kind)),{code:'unavailable'});}
 const active=new Map(),owned=new Map(),ownerRecords=new Map(),revoked=new WeakSet(),observations=new Map(),pending=new Set();
 function available(document,format){
  if(closed)return false;const name=capability(document?.kind,format);
  if(sourceWriter(document?.kind,format)||['pptx','docx'].includes(name))return true;
  if(!name)return false;const kind=['video-encode','motion-frames'].includes(name)?'media':'retained';beginQualification(kind);
  return readiness[kind].status==='ready'&&(kind!=='media'||mediaCapabilities[format]===true);
 }
 async function run(input){
  const {document,format,destinationPath,settings,signal,jobId}=input,name=capability(document.kind,format);
  if(closed||signal.aborted||!name||!available(document,format))throw unavailable();
  if(!assets||!jobs)throw Error('Source Work studio is not bound.');
  // The source queue supplies its own frozen document and private temporary path.
  await ordinary(artifactRoot);if(path.dirname(destinationPath)!==artifactRoot||!/^\.musebench-[a-f0-9-]{36}\.[a-z0-9]+$/.test(path.basename(destinationPath))||path.extname(destinationPath)!==`.${format}`)throw Error('Source job destination is not privately managed.');
  const source=(await work.readWorkDocument(document.id,{revision:document.revision})).document;
  const snapshotHash=hash(JSON.stringify(source));if(snapshotHash!==hash(JSON.stringify(document)))throw Error('Source job snapshot changed.');
  if(!['pptx','docx'].includes(name)&&!await qualify(signal))throw Error('Retained renderer unavailable.');
  await ordinary(stagingRoot);
  const directory=await mkdtemp(path.join(stagingRoot,'job-'));await writeFile(path.join(directory,'.work-render-disposable'),WORK_RENDER_DISPOSABLE_MARKER,{flag:'wx'});
  const context={generation,ownerId:`render-${jobId}`,itemId:document.id,revision:document.revision};
  const surface=name==='scene-raster'?document.data.artboards.find(board=>board.id===document.data.activeArtboardId)??document.data.artboards[0]:null;
  let required=null;
  if(name==='video-encode')required=new Set(compileWorkRenderPlan(document,settings).assetIds);
  if(surface)required=new Set(surface.nodes.filter(node=>node.type==='image').map(node=>node.assetId));
  if(name==='document-pdf'||name==='docx'){
   required=new Set(document.data.blocks.filter(block=>block.type==='image').map(block=>block.assetId));
  }
  const snapshotGrant=randomUUID(),outputGrant=randomUUID(),grants=new Map(document.assets.filter(asset=>!required||required.has(asset.id)).map(asset=>[randomUUID(),asset]));
  if(required&&[...required].some(id=>!document.assets.some(asset=>asset.id===id)))throw Error('Render plan references a missing asset.');
  const stageBinding=supportsPrivateStageRoot(stagingRoot)&&typeof input.bindPrivateStage==='function'?await input.bindPrivateStage({directory,generation,snapshotSha256:snapshotHash,outputGrant}):null;
  let live=true,outcome=null,tail=Promise.resolve();
  const check=(scope,grant,expected)=>{if(!live||closed||signal.aborted||grant!==expected||Object.keys(context).some(key=>context[key]!==scope?.[key]))throw Error('Render grant is stale or outside its owner.');};
  const authority={
   async snapshot(scope,grant){check(scope,grant,snapshotGrant);return {...context,document:structuredClone(source),sha256:snapshotHash};},
   async asset(scope,grant){const record=grants.get(grant);check(scope,grant,record?grant:null);if(!record)throw Error('Asset grant unavailable.');
    const ref={itemId:document.id,assetId:record.id,hash:record.hash};
    const combined=typeof assets.resolveOriginal==='function';
    const original=combined?await assets.resolveOriginal(ref):null;
    const managed=combined?original.record:await assets.describe(ref);
    if(['id','hash','mediaType','bytes','storageRef','width','height','duration'].some(key=>managed[key]!==record[key]))throw Error('Managed asset identity changed.');
    const filePath=combined?original.filePath:await assets.resolve(ref);check(scope,grant,grant);
    return {...context,assetId:record.id,sha256:record.hash,mediaType:record.mediaType,filePath};
   },
   async output(scope,grant){check(scope,grant,outputGrant);return {...context,private:true,directory,...(stageBinding?{stagingName:stageBinding.stagingName}:{})};},
   recordOutcome(receipt){const operation=tail.then(async()=>{
    if(receipt.jobId!==jobId||receipt.generation!==generation||receipt.itemId!==document.id||receipt.revision!==document.revision||receipt.outputGrant!==outputGrant)throw Error('Render outcome scope mismatch.');
    if(outcome?.outcome==='unknown'&&receipt.outcome!=='unknown')throw Error('Unknown render outcome cannot be replaced.');
    outcome=structuredClone(receipt);const temporary=path.join(directory,`${randomUUID()}.receipt`),handle=await open(temporary,'wx',0o600);
    try{await handle.writeFile(JSON.stringify(outcome));await handle.sync();}finally{await handle.close();}
    await rename(temporary,path.join(directory,'outcome.json'));return {persisted:true};
   });tail=operation.catch(()=>{});return operation;},
  };
  const host=electronAvailable?createWorkRenderHost({stagingRoot:directory,...paths,mediaRuntime,nativePdf,timeoutMs}):null;
  const worker=createWorkRenderWorker({generation,ownerId:context.ownerId,authority,renderer:host?.renderer,processOwner:host?.processOwner,timeoutMs});
  active.set(jobId,{worker,host,snapshotHash});const cancel=()=>worker.cancel(jobId);signal.addEventListener('abort',cancel,{once:true});
  let confirmed=false;
  try{
   if(signal.aborted||closed)throw Error('Render owner closed before dispatch.');
   const {range,...rasterSettings}=settings;
   const receipt=await worker.run(context,{generation,jobId,capability:name,snapshotGrant,assetGrants:[...grants.keys()],outputGrant,settings:name==='scene-raster'?{...rasterSettings,format}:name==='motion-frames'?{...settings,format}:settings});
   observations.set(jobId,{snapshotHash,receipt,process:host?.inspect(jobId)??null});
   if(receipt.outcome!=='confirmed'||receipt.published!==false)throw Error('Retained render outcome unknown; private output requires recovery.');
   const file=path.join(directory,receipt.output.stagingName);await ordinary(file);
   const verified=await hashWorkRenderFile(file,{signal});if(verified.bytes!==receipt.output.bytes||verified.sha256!==receipt.output.sha256)throw Error('Independent staged output verification failed.');
   await verifyWorkJobOutput({path:file,format});
   signal.throwIfAborted();if(closed)throw Error('Work render integration closed.');
   await ordinary(artifactRoot);await ordinary(destinationPath,{missing:true});await copyFile(file,destinationPath,constants.COPYFILE_EXCL);
   signal.throwIfAborted();if(closed)throw Error('Work render integration closed.');
   confirmed=true;
   return {toolVersion:Object.entries(receipt.toolVersions).map(([key,value])=>`${key} ${value}`).join(' / '),warnings:receipt.warnings};
  }finally{
   live=false;grants.clear();signal.removeEventListener('abort',cancel);await worker.close();await tail;active.delete(jobId);
   // Unknown stages are retained, never mistaken for published output or retried.
   if(confirmed){await ordinary(directory);await rm(directory,{recursive:true,force:true});}
  }
 }
 const studioHooks={
  bind(source){if(jobs||!source.assets||!source.jobs)throw Error('Source Work renderer already bound.');assets=source.assets;jobs=source.jobs;},
  capability(document,format){const allowed=available(document,format),kind=['video-encode','motion-frames'].includes(capability(document?.kind,format))?'media':'retained';return {available:allowed,reason:allowed?undefined:readinessReason(kind),externalSave:false};},
  requireMedia(){requireReady('media');return mediaCapabilities;},
  async destination({format}){if(closed)throw Error('Work renderer closed.');await ordinary(artifactRoot);return {filePath:path.join(artifactRoot,`${randomUUID()}.${format}`),canceled:false};},
  run,
 };
 async function dispatch(owner,command,forward){
  if(closed||revoked.has(owner))throw Error('Work render owner is revoked.');
  ownerRecords.set(owner.ownerId,owner);
  if(['openJob','retryJob','present','presenterSlide','closePresenter'].includes(command.type))throw Error('This retained Work action is unavailable.');
  const operation=(async()=>{
   const result=await forward();
   if(command.type==='export'&&result?.job?.id){let ids=owned.get(owner);if(!ids)owned.set(owner,ids=new Set());ids.add(result.job.id);
    if(closed||revoked.has(owner)){await jobs.cancel(result.job.id);throw Error('Render owner revoked before job receipt.');}
   }
   return result;
  })();pending.add(operation);try{return await operation;}finally{pending.delete(operation);}
 }
 function revokeOwner(ownerId){const owner=ownerRecords.get(ownerId);if(!owner)return;revoked.add(owner);ownerRecords.delete(ownerId);for(const id of owned.get(owner)??[]){active.get(id)?.worker.cancel(id);const task=jobs.cancel(id);pending.add(task);void task.catch(()=>{}).finally(()=>pending.delete(task));}}
 function close(){return closing??=(async()=>{closed=true;for(const state of Object.values(readiness)){state.controller?.abort(Error('Work owner closed.'));state.status='closed';}readyListeners.clear();for(const ownerId of ownerRecords.keys())revokeOwner(ownerId);await Promise.allSettled([...pending,...Object.values(readiness).map(state=>state.promise)]);for(const {worker} of active.values())await worker.close();await jobs?.waitForIdle();})();}
 async function acquireOwnedOutput(binding,jobId){
  const owner=ownerRecords.get(binding.ownerId);
  if(closed||!owner||revoked.has(owner)||!owned.get(owner)?.has(jobId)||binding.generation!==generation)throw Error('Work output owner denied.');
  const job=await jobs.get(jobId);
  if(job.state!=='completed'||job.itemId!==binding.itemId||job.revision!==binding.sourceRevision||job.receipt?.itemId!==binding.itemId||job.receipt?.revision!==binding.sourceRevision||!job.receipt?.hash)throw Error('Work output revision is unavailable.');
  const filePath=await jobs.outputPath(jobId);await ordinary(filePath);
  if(path.dirname(filePath)!==artifactRoot)throw Error('Work output is outside managed artifacts.');
  const file=await open(filePath,'r');
  try{
   const stat=await file.stat();
   if(closed||revoked.has(owner)||ownerRecords.get(binding.ownerId)!==owner||!stat.isFile()||stat.nlink!==1||stat.size!==job.receipt.bytes)throw Error('Work output ownership changed.');
   return{file,totalBytes:stat.size,sha256:job.receipt.hash};
  }catch(error){await file.close();throw error;}
 }
 return {studioHooks,dispatch,revokeOwner,close,acquireOwnedOutput,mediaCapabilities,
  requireRuntime(){requireReady('retained');return {...paths,ffmpegPath,ffprobePath,runtimeHashes};},
  requireMedia:studioHooks.requireMedia,
  subscribeReady(listener){readyListeners.add(listener);return()=>readyListeners.delete(listener);},
  qualificationState:()=>Object.fromEntries(Object.entries(readiness).map(([kind,state])=>[kind,state.status])),
  inspect:jobId=>structuredClone(observations.get(jobId)??(active.has(jobId)?{snapshotHash:active.get(jobId).snapshotHash,process:active.get(jobId).host?.inspect(jobId)??null}:null))};
}
