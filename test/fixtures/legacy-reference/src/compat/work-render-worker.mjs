import {createHash,randomUUID} from 'node:crypto';
import {lstat,realpath,readFile,writeFile,open} from 'node:fs/promises';
import path from 'node:path';
import {createRequire} from 'node:module';
import {validateWorkDocument} from '../shared/work-documents.mjs';
import {WORK_LIMITS} from '../shared/work-limits.mjs';
import {validateRenderRequest,renderGeneration,renderIdentifier,confirmedRenderCleanup} from '../shared/native-work-render-protocol.mjs';
import {exportWorkPptx} from '../../electron/work-pptx-export.mjs';
import {exportDocx} from '../../electron/work-docx-export.mjs';
import {pageIndexes} from '../../electron/work-studio.mjs';

const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
const require=createRequire(import.meta.url);
async function packageVersion(name) {let current=path.dirname(require.resolve(name));for(let i=0;i<5;i++,current=path.dirname(current)){try{const json=JSON.parse(await readFile(path.join(current,'package.json'),'utf8'));if(json.name===name)return json.version;}catch{}}return 'unverified';}
const scope=(record,context)=>record && ['generation','ownerId','itemId','revision'].every(key=>record[key]===context[key]);
// Only bound the lookup here. The existing document validator below owns item-ID
// grammar; unlike opaque grants/jobs, saved IDs may contain spaces and Unicode.
const boundedItemId=value=>typeof value==='string'&&value.trim().length>0&&value.length<=WORK_LIMITS.maxIdLength&&!value.includes('\0');
const formats={'scene-pdf':'pdf','document-pdf':'pdf','raster-decode':'png','video-encode':'mp4','presenter':'json','office-reference':'json'};
async function fileHash(filePath,limit,signal,destination) {
  const input=await open(filePath,'r');let output;const hash=createHash('sha256');let bytes=0;
  try {
    const info=await input.stat();if(!info.isFile()||info.size>limit)throw Error('Managed asset byte budget exceeded.');
    if(destination)output=await open(destination,'wx',0o600);
    for await(const chunk of input.createReadStream({autoClose:false})) {
      signal?.throwIfAborted();bytes+=chunk.length;if(bytes>limit)throw Error('Managed asset byte budget exceeded.');hash.update(chunk);
      if(output){let offset=0;while(offset<chunk.length){const written=await output.write(chunk,offset);offset+=written.bytesWritten;}}
    }
    if(bytes!==info.size)throw Error('Managed asset changed while reading.');
    return {bytes,sha256:hash.digest('hex')};
  } finally {await input.close();await output?.close();}
}

/** Host-created service. This module never starts arbitrary processes or publishes destinations.
 * authority.snapshot/asset/output resolve host-owned grants and return scope-bound records.
 * authority.recordOutcome persists staged/unknown state before a receipt is acknowledged.
 * renderer.run is a fixed helper launcher owned by the host. processOwner.descendantCleanup
 * obtains a receipt from the Windows job owner, never from the renderer or exit notification.
 */
export function createWorkRenderWorker({generation,authority,renderer,processOwner,lifecycle,ownerId='work-render',timeoutMs=600000}={}) {
  if(!renderGeneration(generation)||!renderIdentifier(ownerId)||!authority||['snapshot','asset','output','recordOutcome'].some(key=>typeof authority[key]!=='function')||!Number.isSafeInteger(timeoutMs)||timeoutMs<1||timeoutMs>600000)throw Error('Invalid render host authority.');
  const used=new Set();let active=null,closing=false,unknown=false;
  async function run(context,wire) {
    const request=validateRenderRequest(wire);
    if(closing)throw Error('Render worker closed.');
    if(unknown)throw Error('Render worker has unknown outcome; recovery required.');
    if(active)throw Error('Render worker busy.');
    if(!context||context.generation!==generation||request.generation!==generation||!renderIdentifier(context.ownerId)||!boundedItemId(context.itemId)||!Number.isSafeInteger(context.revision)||context.revision<0)throw Error('Invalid render scope.');
    if(used.has(request.jobId)||used.size>=256)throw Error('Render job already used or budget exhausted.');
    used.add(request.jobId);
    const controller=new AbortController();let settle;const completion=new Promise(resolve=>settle=resolve);active={jobId:request.jobId,controller,completion};
    let dispatched=false,timer,interruption;
    const interrupted=new Promise((_,reject)=>{interruption=()=>reject(Error('Render interrupted.'));controller.signal.addEventListener('abort',interruption,{once:true});});interrupted.catch(()=>{});
    const bounded=promise=>Promise.race([promise,interrupted]);
    const base={generation,jobId:request.jobId,capability:request.capability,itemId:context.itemId,revision:context.revision,outputGrant:request.outputGrant,published:false};
    try {
      timer=setTimeout(()=>controller.abort(),timeoutMs);
      const snapshot=await bounded(authority.snapshot(context,request.snapshotGrant));
      if(!scope(snapshot,context))throw Error('Snapshot scope mismatch.');
      if(digest(Buffer.from(JSON.stringify(snapshot.document)))!==snapshot.sha256)throw Error('Snapshot hash mismatch.');
      const document=validateWorkDocument(snapshot.document);
      if(document.id!==context.itemId||document.revision!==context.revision)throw Error('Document scope mismatch.');
      let renderDocument=document,renderRequest=request;
      if(document.kind==='slides'&&['pptx','scene-pdf'].includes(request.capability)){
        let slides=pageIndexes(request.settings.range,document.data.slides.length).map(index=>document.data.slides[index]);
        if(request.capability==='scene-pdf'){slides=slides.filter(slide=>!slide.hidden);if(!slides.length)throw Error('This range has no visible slides to render.');}
        renderDocument=request.capability==='pptx'?{...document,data:{...document.data,slides}}:{...document,kind:'design',data:{artboards:slides.map(slide=>({id:slide.id,name:slide.name,width:document.data.width,height:document.data.height,background:slide.background,nodes:slide.nodes}))}};
        const {range,...settings}=request.settings;renderRequest={...request,settings};
      }
      const assets=new Map();let assetBytes=0;
      for(const grant of request.assetGrants) {
        const asset=await bounded(authority.asset(context,grant));
        const record=document.assets.find(record=>record.id===asset?.assetId);
        if(!scope(asset,context)||!record||assets.has(asset.assetId)||record.hash!==asset.sha256||record.mediaType!==asset.mediaType)throw Error('Managed asset scope or identity mismatch.');
        let bytes,sourcePath;
        if(Buffer.isBuffer(asset.bytes)) {
          const remaining=(request.capability==='video-encode'?4*1024**3:128*1024**2)-assetBytes;
          if(asset.bytes.length>128*1024**2||asset.bytes.length>remaining)throw Error('Managed asset byte budget exceeded.');
          bytes=Buffer.from(asset.bytes);
        }
        else if(typeof asset.filePath==='string'&&path.isAbsolute(asset.filePath)) {
          const info=await lstat(asset.filePath);if(!info.isFile()||info.isSymbolicLink()||info.size>2*1024**3)throw Error('Managed asset exceeds worker byte budget.');
          if(request.capability==='video-encode') {
            const verified=await fileHash(asset.filePath,2*1024**3,controller.signal);
            if(verified.sha256!==record.hash||verified.bytes!==record.bytes)throw Error('Managed asset hash mismatch.');
            sourcePath=asset.filePath;
          }else {if(info.size>128*1024**2)throw Error('Managed image byte budget exceeded.');bytes=await readFile(asset.filePath);}
        } else throw Error('Managed asset bytes unavailable.');
        assetBytes+=bytes?.length??record.bytes;
        if(bytes&&(bytes.length!==record.bytes||bytes.length>128*1024**2||digest(bytes)!==record.hash)||assetBytes>(request.capability==='video-encode'?4*1024**3:128*1024**2))throw Error('Managed asset hash or byte budget mismatch.');
        assets.set(asset.assetId,{bytes,sourcePath,mediaType:asset.mediaType,hash:record.hash,size:record.bytes});
      }
      const output=await bounded(authority.output(context,request.outputGrant));
      if(!scope(output,context)||output.private!==true||!path.isAbsolute(output.directory??''))throw Error('Private output scope mismatch.');
      const info=await lstat(output.directory);if(!info.isDirectory()||info.isSymbolicLink()||path.resolve(await realpath(output.directory))!==path.resolve(output.directory))throw Error('Private output directory changed.');
      const format=formats[request.capability]??(request.capability==='motion-frames'?request.settings.format??'mp4':request.capability==='scene-raster'?request.settings.format??'png':request.capability);
      // A new source queue may reserve its immutable output basename before
      // dispatch. Only the private authority can supply it, never page JSON.
      if(output.stagingName!==undefined&&(!/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}\.[a-z0-9]+$/.test(output.stagingName)||path.extname(output.stagingName)!==`.${format}`))throw Error('Private staged output binding changed.');
      const stagingName=output.stagingName??`${randomUUID()}.${format}`,destinationPath=path.join(output.directory,stagingName);
      const reserve=await open(destinationPath,'wx',0o600);await reserve.close();
      const resolveAsset=async id=>{const asset=assets.get(id);if(!asset)throw Error('Missing granted asset.');return asset;};
      const started=performance.now();let result,toolVersions={node:process.versions.node};
      dispatched=true;
      if(request.capability==='pptx'||request.capability==='docx') {
        const exporter=request.capability==='pptx'?exportWorkPptx:exportDocx;
        result=await bounded(exporter({document:renderDocument,destinationPath,resolveAsset,signal:controller.signal}));
        toolVersions[request.capability==='pptx'?'pptxgenjs':'docx']=await packageVersion(request.capability==='pptx'?'pptxgenjs':'docx');
      } else {
        if(typeof renderer?.run!=='function'||typeof processOwner?.descendantCleanup!=='function')throw Error('Retained Electron renderer or owned job authority unavailable.');
        // Materialize only verified originals under the host private staging directory.
        for(const asset of assets.values()) {
          asset.filePath=path.join(output.directory,`${randomUUID()}.asset`);
          if(asset.sourcePath) {const copied=await fileHash(asset.sourcePath,2*1024**3,controller.signal,asset.filePath);if(copied.sha256!==asset.hash||copied.bytes!==asset.size)throw Error('Managed asset changed before rendering.');delete asset.sourcePath;}
          else await writeFile(asset.filePath,asset.bytes,{flag:'wx',mode:0o600});
          asset.original=true;
        }
        const rendered=await bounded(renderer.run({request:renderRequest,document:renderDocument,assets,destinationPath,resolveAsset,signal:controller.signal}));
        const cleanup=await bounded(processOwner.descendantCleanup({generation,jobId:request.jobId}));
        if(!confirmedRenderCleanup(cleanup,request)||!rendered?.result)throw Error('Render receipt or owned descendants cleanup unconfirmed.');
        result=rendered.result;toolVersions={...toolVersions,...rendered.toolVersions};
      }
      controller.signal.throwIfAborted();
      if(!result||result.format!==format)throw Error('Exporter receipt format mismatch.');
      const fileInfo=await lstat(destinationPath);if(!fileInfo.isFile()||fileInfo.isSymbolicLink()||fileInfo.size<1)throw Error('Invalid staged output.');
      const outputHash=await fileHash(destinationPath,4*1024**3,controller.signal);
      const metadata={};for(const key of ['width','height','duration','fps','pages'])if(Number.isFinite(result[key]))metadata[key]=result[key];
      const receipt={...base,outcome:'confirmed',phase:'staged',outputGrant:request.outputGrant,output:{stagingName,...outputHash,format,...metadata},toolVersions,warnings:(result.warnings??[]).filter(x=>typeof x==='string').map(x=>x.slice(0,1000)).slice(0,64),timings:{engineMs:performance.now()-started}};
      if((await bounded(authority.recordOutcome(receipt)))?.persisted!==true)throw Error('Staged receipt persistence unconfirmed.');
      controller.signal.throwIfAborted();return receipt;
    } catch(error) {
      if(!dispatched&&!controller.signal.aborted)throw error;
      unknown=true;const receipt={...base,outcome:'unknown',phase:'interrupted',warnings:['Rendering or owned process cleanup was not confirmed. Private staged output requires recovery.']};
      if(dispatched&&!['pptx','docx'].includes(request.capability)&&typeof processOwner?.descendantCleanup==='function') {
        let cleanupTimer;
        try {await Promise.race([processOwner.descendantCleanup({generation,jobId:request.jobId,abort:true}),new Promise(resolve=>{cleanupTimer=setTimeout(resolve,Math.min(timeoutMs,5000));})]);}
        catch { /* Failure remains unknown even if some descendants were terminated. */ }
        finally {clearTimeout(cleanupTimer);}
      }
      let persistenceTimer;
      try {
        const persisted=await Promise.race([authority.recordOutcome(receipt),new Promise(resolve=>{persistenceTimer=setTimeout(()=>resolve(null),Math.min(timeoutMs,5000));})]);
        if(persisted?.persisted!==true)throw Error('unconfirmed');
      }catch {receipt.warnings.push('Unknown outcome persistence was not confirmed.');}
      finally{clearTimeout(persistenceTimer);}
      return receipt;
    } finally {clearTimeout(timer);controller.signal.removeEventListener('abort',interruption);active=null;settle();}
  }
  const service={run,cancel(jobId){if(active?.jobId!==jobId)return false;active.controller.abort();return true;},
    status(){return {persisted:!unknown,dirty:false,busy:!!active,unknown};},
    async flush(){closing=true;return {persisted:!unknown,dirty:false};},
    async stop(){closing=true;const job=active;if(job){job.controller.abort();await job.completion;}return {confirmed:!unknown,unknown};},
    async close(){return service.stop();},
  };
  lifecycle?.registerOwner(ownerId,service);return service;
}
