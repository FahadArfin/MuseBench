import {createHash,timingSafeEqual} from 'node:crypto';
import {lstat,readFile,realpath,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {connect} from 'node:net';
import {createReadStream} from 'node:fs';
import {app,BrowserWindow,screen,nativeImage} from 'electron';
import {validateWorkDocument} from '../src/shared/work-documents.mjs';
import {validateRenderRequest} from '../src/shared/native-work-render-protocol.mjs';
import {createRetainedWorkRenderer} from './work-render-worker.mjs';
import {qualifyWorkMediaRuntime} from '../src/compat/work-media-runtime.mjs';

const MAX_MESSAGE=1024*1024;
const token=process.env.MUSEBENCH_WORK_RENDER_TOKEN??'';
const profile=process.env.MUSEBENCH_WORK_RENDER_PROFILE??'';
const root=process.env.MUSEBENCH_WORK_RENDER_ROOT??'';
const endpoint=process.env.MUSEBENCH_WORK_RENDER_PIPE??'';
const inheritedJobId=process.env.MUSEBENCH_WORK_RENDER_JOB_ID??'';
const sha256=bytes=>createHash('sha256').update(bytes).digest('hex');
const object=value=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.getPrototypeOf(value)===Object.prototype;
const exact=(value,keys)=>object(value)&&Object.keys(value).length===keys.length&&keys.every(key=>Object.hasOwn(value,key));
async function directory(value){
  if(typeof value!=='string'||!path.isAbsolute(value))throw Error('Private renderer path required.');
  const info=await lstat(value);
  if(!info.isDirectory()||info.isSymbolicLink()||path.resolve(await realpath(value))!==path.resolve(value))throw Error('Private renderer path changed.');
}
async function inputLine(channel){
  return new Promise((resolve,reject)=>{
    let bytes=0,text='',done=false,chunks=0,splitLeadByte=false;
    const decoder=new TextDecoder('utf-8',{fatal:true});
    const fail=error=>{if(done)return;done=true;reject(error);};
    channel.on('data',chunk=>{
      if(done)return;
      try{
        chunks++;if(chunk.length&&chunk.at(-1)>=0xc2&&chunk.at(-1)<=0xdf)splitLeadByte=true;
        bytes+=chunk.length;if(bytes>MAX_MESSAGE)throw Error('Private renderer request exceeds bound.');
        text+=decoder.decode(chunk,{stream:true});const at=text.indexOf('\n');
        if(at>=0){channel.pause();decoder.decode();if(text.slice(at+1).trim())throw Error('Extra private renderer input.');done=true;resolve({line:text.slice(0,at),chunks,splitLeadByte});}
      }catch(error){channel.pause();fail(error);}
    });
    channel.once('end',()=>fail(Error('Private renderer channel closed.')));
    channel.once('error',fail);
  });
}
function sameToken(value){
  if(typeof value!=='string'||value.length!==token.length)return false;
  return timingSafeEqual(Buffer.from(value),Buffer.from(token));
}
let channel,activeJobId=null;
async function main(){
  if(process.argv.length!==2||!/^\.work-render-profile-[-a-f0-9]{32}$/i.test(path.basename(profile))||path.dirname(profile)!==root||!/^[-a-f0-9]{64}$/i.test(token)||!/^\\\\\.\\pipe\\musebench-work-render-[-a-f0-9]{32}$/i.test(endpoint))throw Error('Fixed private renderer bootstrap required.');
  await directory(root);await directory(profile);
  if(await readFile(path.join(root,'.work-render-disposable'),'utf8')!=='MUSEBENCH_DISPOSABLE_WORK_RENDER_FIXTURE_V1\n'||
    await readFile(path.join(profile,'.work-render-profile'),'utf8')!==token)throw Error('Private renderer profile marker mismatch.');
  await writeFile(path.join(profile,'.bootstrap-stage'),'markers-verified');
  app.setPath('userData',profile);app.setPath('sessionData',profile);
  app.on('window-all-closed',()=>{});
  channel=connect(endpoint);
  const connected=new Promise((resolve,reject)=>{channel.once('connect',resolve);channel.once('error',reject);});
  await writeFile(path.join(profile,'.bootstrap-stage'),'connecting');
  await connected;
  await writeFile(path.join(profile,'.bootstrap-stage'),'connected');
  channel.write(JSON.stringify({token,jobId:inheritedJobId})+'\n');
  const received=await inputLine(channel);
  await writeFile(path.join(profile,'.bootstrap-wire.json'),JSON.stringify({chunks:received.chunks,splitLeadByte:received.splitLeadByte}));
  const frame=JSON.parse(received.line);
  await writeFile(path.join(profile,'.bootstrap-stage'),'request-received');
  if(!exact(frame,['token','payload'])||!sameToken(frame.token))throw Error('Unauthenticated renderer channel.');
  const payload=frame.payload;
  if(!exact(payload,['request','document','destinationPath','assets',...(payload?.mediaRuntime?['mediaRuntime']:[])]))throw Error('Unexpected renderer payload.');
  const request=validateRenderRequest(payload.request);
  const isMedia=['video-encode','motion-frames'].includes(request.capability);
  if(!isMedia&&payload.mediaRuntime)throw Error('Unexpected media runtime.');
  const mediaCapabilities=isMedia?await qualifyWorkMediaRuntime(payload.mediaRuntime):undefined;
  activeJobId=request.jobId;
  const document=validateWorkDocument(payload.document);
  if(!['scene-raster','scene-pdf','document-pdf','raster-decode','video-encode','motion-frames','presenter','office-reference'].includes(request.capability))throw Error('Unsupported fixed renderer capability.');
  if(!Array.isArray(payload.assets)||payload.assets.length>256||typeof payload.destinationPath!=='string'||path.dirname(payload.destinationPath)!==root)throw Error('Private renderer scope mismatch.');
  const destination=await lstat(payload.destinationPath);
  if(!destination.isFile()||destination.isSymbolicLink()||destination.size!==0)throw Error('Renderer destination changed.');
  const assets=new Map();let totalAssetBytes=0;
  for(const asset of payload.assets){
    if(!exact(asset,['id','filePath','sha256','bytes','mediaType'])||assets.has(asset.id)||path.dirname(asset.filePath)!==root)throw Error('Renderer asset scope mismatch.');
    const record=document.assets.find(row=>row.id===asset.id);
    if(!record||record.hash!==asset.sha256||record.bytes!==asset.bytes||record.mediaType!==asset.mediaType)throw Error('Renderer asset identity mismatch.');
    const video=request.capability==='video-encode',limit=video?2*1024**3:128*1024**2;
    const info=await lstat(asset.filePath);totalAssetBytes+=info.size;
    if(!info.isFile()||info.isSymbolicLink()||info.size!==record.bytes||info.size>limit||totalAssetBytes>(video?4*1024**3:128*1024**2))throw Error('Renderer asset budget or type mismatch.');
    let bytes;
    if(video){const digest=createHash('sha256');let size=0;for await(const chunk of createReadStream(asset.filePath)){size+=chunk.length;if(size>record.bytes)throw Error('Renderer asset grew.');digest.update(chunk);}if(size!==record.bytes||digest.digest('hex')!==record.hash)throw Error('Renderer asset digest mismatch.');}
    else{bytes=await readFile(asset.filePath);if(sha256(bytes)!==record.hash)throw Error('Renderer asset digest mismatch.');}
    assets.set(asset.id,{bytes,mediaType:record.mediaType,hash:record.hash,size:record.bytes,filePath:asset.filePath,original:true});
  }
  const renderer=await createRetainedWorkRenderer({electron:{app,BrowserWindow,screen,nativeImage},privateProfile:profile,mediaCapabilities});
  await writeFile(path.join(profile,'.bootstrap-stage'),'renderer-ready');
  try{
    const result={jobId:request.jobId,ok:true,...await renderer.run({request,document,assets,destinationPath:payload.destinationPath,
      resolveAsset:async id=>{const asset=assets.get(id);if(!asset)throw Error('Missing granted asset.');return asset;}})};
    await writeFile(path.join(profile,'.bootstrap-stage'),'render-complete');return result;
  }finally{renderer.close();}
}

function finish(frame){
  const reply={token,jobId:frame.jobId,ok:frame.ok,...(frame.ok?{result:frame.result,toolVersions:frame.toolVersions}:{error:frame.error})};
  if(channel&&!channel.destroyed)channel.end(JSON.stringify(reply)+'\n',()=>app.exit(process.exitCode||0));
  else app.exit(process.exitCode||1);
}
void main().then(finish,error=>{
  process.exitCode=1;
  finish({jobId:activeJobId,ok:false,error:String(error?.message??error).slice(0,300)});
});
