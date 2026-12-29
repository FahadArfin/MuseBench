import {createHash,randomBytes} from 'node:crypto';
import {lstat,readFile,realpath,mkdir,writeFile,open} from 'node:fs/promises';
import path from 'node:path';
import {createServer} from 'node:net';
import {hashWorkRenderFile} from './work-render-file-hash.mjs';
import {createJobSpawner} from '../runtime/windows-job.mjs';
import {validateRenderRequest} from '../shared/native-work-render-protocol.mjs';
import {qualifyWorkMediaRuntime} from './work-media-runtime.mjs';

export const WORK_RENDER_DISPOSABLE_MARKER='MUSEBENCH_DISPOSABLE_WORK_RENDER_FIXTURE_V1\n';
const sha256=bytes=>createHash('sha256').update(bytes).digest('hex');
const MAX_MESSAGE=1024*1024;
export const WORK_RENDER_HOST_CAPABILITIES=Object.freeze({
  'scene-raster':'available','scene-pdf':'available','document-pdf':'available','raster-decode':'available',
  'video-encode':'unavailable: verified private media runtime not bound',
  'motion-frames':'unavailable: verified private media runtime not bound',
  presenter:'unavailable: private presenter lifetime not bound',
  'office-reference':'unavailable: private reference staging and report authority not bound',
});
const absolute=value=>typeof value==='string'&&path.isAbsolute(value)&&!value.includes('\0');
async function ordinaryDirectory(directory){
  if(!absolute(directory))throw Error('Absolute private render directory required.');
  const info=await lstat(directory);
  if(!info.isDirectory()||info.isSymbolicLink()||path.resolve(await realpath(directory))!==path.resolve(directory))throw Error('Private render directory changed.');
}

/** Fixed, one-request Electron launcher. Only a trusted Work service may construct it.
 * The native Windows Job supervisor, never the Electron reply, attests cleanup.
 */
export function createWorkRenderHost({stagingRoot,electronPath,helperPath,entryPath,
  mediaRuntime,nativePdf,spawnOwned,beforeLaunch,splitPrivateFrameAtUnicode=false,timeoutMs=180000}={}) {
  // The barrier and forced chunk split are trusted fixture seams, never Work wire fields.
  if(![stagingRoot,electronPath,helperPath,entryPath].every(absolute)||!Number.isSafeInteger(timeoutMs)||timeoutMs<1||timeoutMs>600000)
    throw Error('Fixed Work renderer paths and finite timeout required.');
  const launch=spawnOwned??createJobSpawner({helperPath});
  const jobs=new Map();
  async function run({request:input,document,assets,destinationPath,signal}) {
    const request=validateRenderRequest(input);
    if(!Object.hasOwn(WORK_RENDER_HOST_CAPABILITIES,request.capability))throw Error('Electron render capability required.');
    const isMedia=['video-encode','motion-frames'].includes(request.capability);
    if(WORK_RENDER_HOST_CAPABILITIES[request.capability]!=='available'&&!(isMedia&&mediaRuntime))throw Error(WORK_RENDER_HOST_CAPABILITIES[request.capability]);
    if(jobs.has(request.jobId))throw Error('Render job already launched.');
    let resolveLaunch;
    const launchSettled=new Promise(resolve=>{resolveLaunch=resolve;});
    const job={request,child:null,profile:null,cleanup:null,diagnostic:'',error:null,cancelled:signal?.aborted===true,launchSettled};
    jobs.set(request.jobId,job);
    const markCancelled=()=>{job.cancelled=true;};
    signal?.addEventListener('abort',markCancelled,{once:true});
    let server,socket,abortListener;
    try{
    await ordinaryDirectory(stagingRoot);
    if(await readFile(path.join(stagingRoot,'.work-render-disposable'),'utf8')!==WORK_RENDER_DISPOSABLE_MARKER)throw Error('Render root is not marked disposable.');
    await beforeLaunch?.();
    if(isMedia)await qualifyWorkMediaRuntime(mediaRuntime,{signal});
    if(!absolute(destinationPath)||path.dirname(destinationPath)!==stagingRoot||!/^[-a-f0-9]{36}\.(png|jpe?g|webp|pdf|mp4|gif|json)$/i.test(path.basename(destinationPath)))throw Error('Destination escapes private staging root.');
    const output=await lstat(destinationPath);
    if(!output.isFile()||output.isSymbolicLink()||output.size!==0)throw Error('Staging destination changed before launch.');
    const safeAssets=[];
    for(const [id,asset] of assets){
      const record=document.assets.find(row=>row.id===id);
      if(!record||!asset||!absolute(asset.filePath)||path.dirname(asset.filePath)!==stagingRoot||!asset.original||asset.hash!==record.hash||asset.size!==record.bytes||asset.mediaType!==record.mediaType)throw Error('Host asset scope mismatch.');
      const info=await lstat(asset.filePath);if(!info.isFile()||info.isSymbolicLink()||info.size!==record.bytes)throw Error('Staged render asset changed.');
      const verified=await hashWorkRenderFile(asset.filePath,{signal,maxBytes:record.bytes});
      if(verified.bytes!==record.bytes||verified.sha256!==record.hash)throw Error('Staged render asset hash mismatch.');
      safeAssets.push({id,filePath:asset.filePath,sha256:record.hash,bytes:record.bytes,mediaType:record.mediaType});
    }
    // The opt-in helper accepts only generated document HTML. Keep asset-heavy
    // documents on the existing renderer without allocating an oversize data URL.
    let nativeEligible=!!nativePdf&&request.capability==='document-pdf'&&document.kind==='document';
    let nativePayload;
    if(nativeEligible){
      let imageBytes=0,imageCount=0,chartCount=0;
      for(const block of document.data.blocks){
        if(block.type==='image'){
          const asset=assets.get(block.assetId);
          if(!asset||!['image/png','image/jpeg'].includes(asset.mediaType)||!Buffer.isBuffer(asset.bytes)){nativeEligible=false;break;}
          imageBytes+=asset.bytes.length;
          if(++imageCount>32||imageBytes>1024*1024){nativeEligible=false;break;}
        }else if(block.type==='chart'){chartCount++;}
        else if(!['paragraph','heading','list','table','pageBreak'].includes(block.type)){nativeEligible=false;break;}
      }
      if(nativeEligible){
        const {prepareDocumentPdf}=await import('../../electron/work-docx-export.mjs');
        const resolveAsset=id=>{
          const asset=assets.get(id);
          if(asset.bytes.length!==asset.size||sha256(asset.bytes)!==asset.hash)throw Error('Managed PDF image changed.');
          return asset;
        };
        const prepared=await prepareDocumentPdf({document,resolveAsset,settings:request.settings,signal});
        nativePayload=JSON.stringify({html:prepared.html,pageWidthPoints:prepared.pageWidthPoints,pageHeightPoints:prepared.pageHeightPoints,pageRanges:prepared.pageRanges,...(imageCount?{expectedImages:imageCount}:{}),...(chartCount?{expectedCharts:chartCount}:{})});
        if(prepared.html.includes('\0')||Buffer.byteLength(nativePayload)>2*1024*1024||prepared.pageWidthPoints<72||prepared.pageWidthPoints>1440||prepared.pageHeightPoints<72||prepared.pageHeightPoints>1440||prepared.pageRanges.length>20000)nativeEligible=false;
      }
    }
    if(nativeEligible){
      if(!absolute(nativePdf.executablePath)||!/^[a-f0-9]{64}$/.test(nativePdf.sha256??''))throw Error('Native PDF helper configuration invalid.');
      const exeInfo=await lstat(nativePdf.executablePath);if(!exeInfo.isFile()||exeInfo.isSymbolicLink()||(await hashWorkRenderFile(nativePdf.executablePath,{signal})).sha256!==nativePdf.sha256)throw Error('Native PDF helper changed.');
      await writeFile(path.join(stagingRoot,'native-pdf-input.json'),nativePayload,{flag:'wx',mode:0o600});
      if(job.cancelled)throw Error('Native PDF cancelled before launch.');
      const env=Object.fromEntries(['SystemRoot','WINDIR','TEMP','TMP','PATH','PATHEXT','COMSPEC'].filter(key=>process.env[key]!==undefined).map(key=>[key,process.env[key]]));
      const child=launch(nativePdf.executablePath,['--native-work-pdf-helper',stagingRoot],{cwd:stagingRoot,env});job.child=child;resolveLaunch();
      child.stderr.on('data',chunk=>{job.diagnostic=(job.diagnostic+chunk.toString('utf8')).slice(-2000);});
      let timer,onAbort;
      try{
        await new Promise((resolve,reject)=>{let settled=false;const finish=error=>{if(settled)return;settled=true;error?reject(error):resolve();};
          child.once('error',finish);child.once('close',code=>finish(code===0&&child.cleanupConfirmed===true?null:Error('Native PDF helper failed or cleanup unconfirmed.')));
          timer=setTimeout(()=>finish(Error('Native PDF helper timed out.')),timeoutMs);
          onAbort=()=>finish(Error('Native PDF helper cancelled.'));signal?.addEventListener('abort',onAbort,{once:true});if(signal?.aborted)onAbort();
        });
        signal?.throwIfAborted();
        const outputFile=path.join(stagingRoot,'native-pdf-output.pdf'),stat=await lstat(outputFile);
        if(!stat.isFile()||stat.isSymbolicLink()||stat.nlink!==1||stat.size<5||stat.size>64*1024*1024)throw Error('Native PDF output invalid.');
        const handle=await open(outputFile,'r');let bytes;
        try{const held=await handle.stat();if(!held.isFile()||held.nlink!==1||held.ino!==stat.ino||held.size!==stat.size)throw Error('Native PDF output identity changed.');bytes=await handle.readFile({signal});const after=await handle.stat();if(after.size!==held.size||after.nlink!==1||after.mtimeMs!==held.mtimeMs)throw Error('Native PDF output changed while reading.');}finally{await handle.close();}
        if(bytes.length!==stat.size||bytes.subarray(0,5).toString()!=='%PDF-')throw Error('Native PDF signature invalid.');
        const destination=await open(destinationPath,'r+');try{const held=await destination.stat();if(!held.isFile()||held.nlink!==1||held.ino!==output.ino||held.size!==0)throw Error('Native PDF staging identity changed.');await destination.writeFile(bytes);await destination.sync();}finally{await destination.close();}signal?.throwIfAborted();
        return {result:{format:'pdf',revision:document.revision,warnings:['Pagination uses an estimated layout. Review the exported PDF for clipping and table continuation.']},toolVersions:{webview2:'system-runtime'}};
      } finally {clearTimeout(timer);signal?.removeEventListener('abort',onAbort);}
    }
    const profile=path.join(stagingRoot,`.work-render-profile-${randomBytes(16).toString('hex')}`);
    job.profile=profile;
    await mkdir(profile,{recursive:false});
    const token=randomBytes(32).toString('hex');
    await writeFile(path.join(profile,'.work-render-profile'),token,{flag:'wx',mode:0o600});
    const payload={request,document,destinationPath,assets:safeAssets,...(isMedia?{mediaRuntime}:{})};
    const line=JSON.stringify({token,payload})+'\n';
    if(Buffer.byteLength(line)>MAX_MESSAGE)throw Error('Render bootstrap input exceeds bound.');
    const endpoint=`\\\\.\\pipe\\musebench-work-render-${randomBytes(16).toString('hex')}`;
    server=createServer();
    await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(endpoint,resolve);});
    const env={...process.env,MUSEBENCH_WORK_RENDER_TOKEN:token,MUSEBENCH_WORK_RENDER_PROFILE:profile,MUSEBENCH_WORK_RENDER_ROOT:stagingRoot,MUSEBENCH_WORK_RENDER_PIPE:endpoint,MUSEBENCH_WORK_RENDER_JOB_ID:request.jobId};
    delete env.ELECTRON_RUN_AS_NODE;
    if(job.cancelled)throw Error('Retained renderer cancelled.');
    const child=launch(electronPath,[entryPath],{cwd:path.dirname(entryPath),env});
    job.child=child;resolveLaunch();
    child.stderr.on('data',chunk=>{job.diagnostic=(job.diagnostic+chunk.toString('utf8')).slice(-2000);});
    let settled=false,timer,accepted=false;
    const response=new Promise((resolve,reject)=>{
      const fail=error=>{if(settled)return;settled=true;job.error=String(error?.message??error);clearTimeout(timer);reject(error);};
      child.on('error',fail);
      child.on('close',()=>{if(!settled)fail(Error('Renderer exited without authenticated result.'));});
      server.on('connection',connection=>{
        if(accepted){connection.destroy();return;}accepted=true;socket=connection;
        let pending='',stage='hello',receivedBytes=0;
        const decoder=new TextDecoder('utf-8',{fatal:true});
        connection.on('error',fail);
        connection.on('close',()=>{if(!settled)fail(Error('Private renderer channel closed.'));});
        connection.on('data',chunk=>{
          if(settled)return;
          try{receivedBytes+=chunk.length;if(receivedBytes>MAX_MESSAGE)throw Error('Renderer response exceeds bound.');pending+=decoder.decode(chunk,{stream:true});}
          catch(error){fail(error);return;}
          let at;
          while((at=pending.indexOf('\n'))>=0){
            const line=pending.slice(0,at);pending=pending.slice(at+1);
            try{
              const frame=JSON.parse(line);
              if(stage==='hello'){
                if(!frame||frame.token!==token||frame.jobId!==request.jobId||Object.keys(frame).length!==2)throw Error('Unauthenticated renderer channel.');
                stage='result';
                if(splitPrivateFrameAtUnicode){
                  const bytes=Buffer.from(lineToSend),at=bytes.findIndex(byte=>byte>=128);
                  if(at>=0){connection.write(bytes.subarray(0,at+1),()=>setTimeout(()=>connection.write(bytes.subarray(at+1)),30));continue;}
                }
                connection.write(lineToSend);continue;
              }
              if(stage!=='result'||frame?.token!==token||frame?.jobId!==request.jobId||typeof frame.ok!=='boolean'||Object.keys(frame).some(key=>!['token','jobId','ok','result','toolVersions','error'].includes(key)))throw Error('Unauthenticated renderer response.');
              if(!frame.ok)throw Error(typeof frame.error==='string'?frame.error.slice(0,300):'Renderer failed.');
              if(!frame.result||typeof frame.result.format!=='string')throw Error('Renderer result missing.');
              decoder.decode();
              if(pending.trim())throw Error('Renderer sent extra data.');
              settled=true;clearTimeout(timer);resolve({result:frame.result,toolVersions:frame.toolVersions});return;
            }catch(error){fail(error);return;}
          }
        });
      });
      timer=setTimeout(()=>fail(Error('Retained renderer timed out.')),timeoutMs);
      abortListener=()=>fail(Error('Retained renderer cancelled.'));
      signal?.addEventListener('abort',abortListener,{once:true});
      if(signal?.aborted)abortListener();
    });
    const lineToSend=line;
    return await response;
    }catch(error){job.error=String(error?.message??error).slice(0,2000);throw error;}finally{
      resolveLaunch();signal?.removeEventListener('abort',markCancelled);signal?.removeEventListener('abort',abortListener);
      socket?.destroy();if(server?.listening)server.close();
    }
  }
  async function descendantCleanup({generation,jobId,abort=false}){
    const job=jobs.get(jobId);
    if(!job||job.request.generation!==generation)return {generation,jobId,confirmed:false,ownedJob:false,descendants:null};
    if(!job.cleanup)job.cleanup=(async()=>{
      job.cancelled=true;
      await job.launchSettled;
      if(!job.child)return {generation,jobId,confirmed:true,ownedJob:false,descendants:0,notStarted:true};
      const confirmed=await job.child.stop();
      return {generation,jobId,confirmed:confirmed===true&&job.child.cleanupConfirmed===true,ownedJob:job.child.isSupervised===true,descendants:confirmed===true&&job.child.cleanupConfirmed===true?0:null,
        ownerPid:job.child.pid??null,rootPid:job.child.nativePid??null,terminationReason:job.child.terminationReason??null};
    })();
    return job.cleanup;
  }
  return {capabilities:WORK_RENDER_HOST_CAPABILITIES,renderer:{run},processOwner:{descendantCleanup},inspect(jobId){const job=jobs.get(jobId);return job?{ownerPid:job.child?.pid??null,rootPid:job.child?.nativePid??null,profile:job.profile,cleanupConfirmed:job.child?.cleanupConfirmed===true,notStarted:job.child===null,terminationReason:job.child?.terminationReason??null,error:job.error,diagnostic:job.diagnostic}:null;}};
}
