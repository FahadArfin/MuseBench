import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {mkdir,mkdtemp,readFile,writeFile,readdir} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createRequire} from 'node:module';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {createWorkService} from '../src/work/index.mjs';
import {createWorkDocument} from '../src/shared/work-documents.mjs';
import {createDesktopWorkStudio} from '../electron/work-studio.mjs';
import {createWorkServiceAdapter} from '../src/compat/work-service-adapter.mjs';
import {createWorkRenderIntegration} from '../src/compat/work-render-integration.mjs';
import {qualifyWorkMediaRuntime} from '../src/compat/work-media-runtime.mjs';
import {runMediaProcess} from '../electron/work-media-worker.mjs';
import {verifyWindowsJobBuild} from './build-windows-job.mjs';

const repo=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..'),require=createRequire(import.meta.url),exec=promisify(execFile);
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
export const WORK_MEDIA_SOURCE_SETTINGS=Object.freeze({aspectRatio:'16:9',resolution:720,fps:24,quality:'balanced',burnCaptions:true});
export function canonicalWorkMediaDocument(document){
 const result=structuredClone(document),identities=new Map(result.assets.map(asset=>[asset.id,`sha256-${asset.hash}`]));
 delete result.createdAt;delete result.updatedAt;
 result.assets=result.assets.map(asset=>({...asset,id:identities.get(asset.id)})).sort((a,b)=>a.id.localeCompare(b.id));
 for(const track of result.data.tracks)for(const clip of track.clips)if(clip.assetId){if(!identities.has(clip.assetId))throw Error('Canonical media clip lacks an original asset.');clip.assetId=identities.get(clip.assetId);}
 return result;
}
/** Trusted disposable fixture preparation. Call only while this source studio
 * is the sole writer, before a target host starts; never from a page request. */
export async function prepareWorkMediaVideo({work,studio,itemId,sourceFile}){
 const {document}=await work.readWorkDocument(itemId);assert.equal(document.kind,'video');
 const asset=await studio.assets.importBytes({itemId,buffer:await readFile(sourceFile),name:'synthetic.mp4',mediaType:'video/mp4'});
 document.data.width=1280;document.data.height=720;
 document.assets=[asset];document.data.tracks[0].clips=[{id:'clip',kind:'video',assetId:asset.id,start:0,duration:3600000,sourceIn:0,speed:1,transform:{x:0,y:0,scale:1,rotation:0,fit:'contain',crop:{left:0,top:0,right:0,bottom:0}},audio:{gain:1,muted:false,fadeIn:0,fadeOut:0},transition:{type:'cut',duration:0}}];
 document.data.captions=[{id:'caption',start:0,end:3600000,text:'OWNED CAPTION 880',style:{fontSize:48,color:'#ffffff',background:'#000000',position:'bottom',safeArea:.1}}];
 await work.commitWorkEdit({itemId,expectedRevision:document.revision,operations:[{type:'replaceAssets',assets:document.assets},{type:'replaceData',data:document.data}]});
 return (await work.readWorkDocument(itemId)).document;
}
export async function runWorkMediaRuntimeProbe(){
 const stage=path.join(repo,'artifacts/rust-work-render/media-runtime');
 const binding={ffmpegPath:path.join(stage,'ffmpeg.exe'),ffprobePath:path.join(stage,'ffprobe.exe'),runtimeHashes:{ffmpegPath:'05f4251bce9293c2ab492cb17ca7724a0ffd0d06c881ba2ee83b82a89c2fc740',ffprobePath:'51e0780cd881f83749b029ed716cbb841c2eac6289f418050f2f2961b158896b'}};
 const caps=await qualifyWorkMediaRuntime(binding); // explicit optional acceptance tooling only
 const fixture=await mkdtemp(path.join(repo,'artifacts/rust-work-render/media-'));
 const report={status:'running',fixture,sourceSettings:WORK_MEDIA_SOURCE_SETTINGS,toolVersion:caps.toolVersion,probeVersion:caps.probeVersion,outputs:[],cancellations:[]};
 let work,studio,integration,adapter;
 try{
  const helper=await verifyWindowsJobBuild({root:repo});
  const runtime={electronPath:require('electron'),helperPath:helper.executablePath,entryPath:path.join(repo,'electron/work-render-fixture-main.mjs'),ffmpegPath:binding.ffmpegPath,ffprobePath:binding.ffprobePath};
  const runtimeHashes={};for(const [key,file]of Object.entries(runtime))runtimeHashes[key]=hash(await readFile(file));report.runtimeHashes=runtimeHashes;
  const source=path.join(fixture,'source.mp4');
  await runMediaProcess(caps.ffmpegPath,['-v','error','-nostdin','-f','lavfi','-i','color=c=0x2040c0:s=320x180:r=24:d=120','-f','lavfi','-i','sine=frequency=880:sample_rate=48000:duration=120','-c:v','libx264','-preset','veryfast','-crf','22','-c:a','aac','-b:a','192k','-pix_fmt','yuv420p','-shortest',source],{timeoutMs:120000});
  report.sourceAsset={bytes:(await readFile(source)).length,sha256:hash(await readFile(source))};
  work=await createWorkService({dataDir:path.join(fixture,'work'),projectsDir:path.join(fixture,'projects')});
  integration=await createWorkRenderIntegration({work,generation:'media-probe',stagingRoot:path.join(fixture,'stage'),artifactRoot:path.join(fixture,'outputs'),...runtime,runtimeHashes,timeoutMs:180000});
  studio=await createDesktopWorkStudio({dataDir:path.join(fixture,'studio'),work,mediaCapabilities:caps,retainedRender:integration.studioHooks});
  adapter=createWorkServiceAdapter({work,studio,generation:'media-probe',renderIntegration:integration,studioCapabilities:['export','exportCapabilities','jobs','cancelJob']});
  const owner=adapter.registerOwner({ownerId:'media-owner',role:'native'});let seq=0;
  const request=p=>adapter.request({...owner,requestId:`media-${++seq}`},'work.jobs.command',p);
  const video=createWorkDocument('video',{id:randomUUID(),title:'Synthetic owned media'});video.data.width=1280;video.data.height=720;
  await work.createDocument({kind:'video',document:video});
  await prepareWorkMediaVideo({work,studio,itemId:video.id,sourceFile:source});
  const motion=createWorkDocument('motion',{id:randomUUID(),title:'Synthetic moving square'});
  Object.assign(motion.data,{width:320,height:180,durationTicks:1000,fps:15});const scene=motion.data.scenes[0];Object.assign(scene,{durationTicks:1000,background:'#ffffff'});
  scene.nodes=[{id:'square',type:'shape',shape:'rect',x:10,y:50,width:40,height:40,rotation:0,opacity:1,hidden:false,locked:false,style:{fill:'#ff0000'}}];
  scene.tracks=[{id:'move',nodeId:'square',property:'x',keyframes:[{id:'start',tick:0,value:10,easing:'linear'},{id:'end',tick:1000,value:210,easing:'linear'}]}];
  await work.createDocument({kind:'motion',document:motion});
  function absent(pid){if(!pid)return;try{process.kill(pid,0);assert.fail(`Owned PID ${pid} remains`);}catch(error){if(error.code!=='ESRCH')throw error;}}
  async function frame(file,at,width,height){const {stdout}=await runMediaProcess(caps.ffmpegPath,['-v','error','-nostdin','-ss',String(at),'-i',file,'-frames:v','1','-pix_fmt','rgb24','-f','rawvideo','pipe:1'],{binary:true,maxOutputBytes:8*1024**2});assert.equal(stdout.length,width*height*3);return stdout;}
  for(const [kind,itemId,revision,format,settings]of [['video',video.id,1,'mp4',{...WORK_MEDIA_SOURCE_SETTINGS,range:{start:0,end:60000}}],['motion',motion.id,0,'gif',{fps:15,width:320,height:180}]]){
   const capability=await request({type:'exportCapabilities',itemId});assert.equal(capability.formats.find(row=>row.format===format).available,true);
   const {job}=await request({type:'export',itemId,revision,format,settings});await studio.jobs.waitForIdle();const completed=await studio.jobs.get(job.id);assert.equal(completed.state,'completed',completed.error);
   const file=await studio.jobs.outputPath(job.id),bytes=await readFile(file),observation=integration.inspect(job.id);assert.equal(hash(bytes),completed.receipt.hash);assert.equal(observation.receipt.outcome,'confirmed');assert.equal(observation.receipt.published,false);assert.equal(observation.process.cleanupConfirmed,true);absent(observation.process.ownerPid);absent(observation.process.rootPid);
   const rawProbe=await runMediaProcess(caps.ffprobePath,['-v','error','-show_format','-show_streams','-count_frames','-of','json',file]);const metadata=JSON.parse(rawProbe.stdout),v=metadata.streams.find(row=>row.codec_type==='video');
   const [width,height,duration]=format==='mp4'?[1280,720,2]:[320,180,1];assert.equal(v.width,width);assert.equal(v.height,height);assert.ok(Math.abs(Number(metadata.format.duration)-duration)<.12);
   const frames=[];for(const at of [0,duration/2,duration-(format==='mp4'?1/24:1/15)]){const rgb=await frame(file,at,width,height);frames.push({at,sha256:hash(rgb),rgb});}
   let semantics;
   if(format==='mp4'){
    assert.equal(v.codec_name,'h264');assert.equal(v.avg_frame_rate,'24/1');assert.equal(Number(v.nb_read_frames),48);assert.equal(metadata.streams.find(row=>row.codec_type==='audio').codec_name,'aac');
    const rgb=frames[1].rgb;let whites=0;for(let y=570;y<700;y++)for(let x=250;x<1050;x++){const p=(y*width+x)*3;if(rgb[p]>210&&rgb[p+1]>210&&rgb[p+2]>210)whites++;}assert.ok(whites>500,'Caption glyphs must appear over blue source');
    const audio=(await runMediaProcess(caps.ffmpegPath,['-v','error','-i',file,'-map','0:a:0','-ac','1','-ar','48000','-f','f32le','pipe:1'],{binary:true,maxOutputBytes:1024**2})).stdout;let power=0,crossings=0,previous=0;for(let i=0;i<audio.length;i+=4){const value=audio.readFloatLE(i);power+=value*value;if(i&&previous<=0&&value>0)crossings++;previous=value;}const samples=audio.length/4,rms=Math.sqrt(power/samples),frequency=crossings/(samples/48000);assert.ok(rms>.04&&rms<.2);assert.ok(Math.abs(frequency-880)<20);semantics={captionWhitePixels:whites,audioRms:rms,audioFrequency:frequency,decodedSamples:samples};
   }else{
    assert.equal(v.codec_name,'gif');assert.equal(Number(v.nb_read_frames),15);assert.equal(metadata.streams.filter(row=>row.codec_type==='audio').length,0);
    const centroids=frames.map(({rgb})=>{let sum=0,count=0;for(let y=0;y<height;y++)for(let x=0;x<width;x++){const p=(y*width+x)*3;if(rgb[p]>220&&rgb[p+1]<30&&rgb[p+2]<30){sum+=x;count++;}}assert.ok(count>1400);return sum/count;});assert.ok(centroids[1]-centroids[0]>80);assert.ok(centroids[2]-centroids[1]>60);semantics={redSquareCentroids:centroids};
   }
   const publicJobs=JSON.stringify(await request({type:'jobs',itemId}));assert.ok(!publicJobs.includes(fixture));assert.ok(!publicJobs.includes('ffmpegPath'));
   report.outputs.push({kind,format,file,bytes:bytes.length,sha256:hash(bytes),sourceReceipt:completed.receipt,observation,metadata,rawProbe,semantics,sampleFrames:frames.map(({rgb,...rest})=>rest)});
  }
  // Observe a real encoder descendant with the source export's -progress option,
  // then interrupt the exact accepted source job. No timing-only cancellation.
  for(const action of ['cancel','revoke','close']){
   const {job}=await request({type:'export',itemId:video.id,revision:1,format:'mp4',settings:WORK_MEDIA_SOURCE_SETTINGS});let encoder,observation;
   const deadline=Date.now()+30000;
   while(Date.now()<deadline){observation=integration.inspect(job.id);const pid=observation?.process?.rootPid;if(pid){const query=`Get-CimInstance Win32_Process -Filter "ParentProcessId = ${pid} AND Name = 'ffmpeg.exe'" | Select-Object ProcessId,ParentProcessId,CommandLine | ConvertTo-Json -Compress`;const result=await exec('powershell.exe',['-NoProfile','-Command',query],{windowsHide:true,timeout:5000});if(result.stdout.trim()){const rows=JSON.parse(result.stdout);encoder=(Array.isArray(rows)?rows:[rows]).find(row=>typeof row.CommandLine==='string'&&row.CommandLine.includes('-progress'));if(encoder)break;}}await sleep(20);}
   assert.ok(encoder,'Real source encoder must be active before owner interruption');
   if(action==='cancel')await request({type:'cancelJob',itemId:video.id,jobId:job.id});else if(action==='revoke')adapter.revokeOwner(owner.ownerId);else await integration.close();
   await studio.jobs.waitForIdle();const cancelled=await studio.jobs.get(job.id),after=integration.inspect(job.id);assert.notEqual(cancelled.state,'completed');assert.equal(cancelled.receipt,undefined);assert.equal(after.receipt.outcome,'unknown');assert.equal(after.receipt.published,false);assert.equal(after.process.cleanupConfirmed,true);absent(encoder.ProcessId);absent(after.process.ownerPid);absent(after.process.rootPid);
   report.cancellations.push({action,job:cancelled,observation:after,encoderPid:encoder.ProcessId,encoderParentPid:encoder.ParentProcessId});
   if(action==='revoke'){Object.assign(owner,adapter.registerOwner({ownerId:'media-owner-reopened',role:'native'}));}
  }
  assert.equal((await readdir(path.join(fixture,'outputs'))).length,2);report.status='passed';
 }catch(error){report.status='failed';report.error=error.stack;throw error;}
 finally{await adapter?.close();await integration?.close();await studio?.close();await work?.close();await writeFile(path.join(fixture,'report.json'),JSON.stringify(report,null,2));}
 return report;
}
if(process.argv[1]&&path.resolve(process.argv[1])===fileURLToPath(import.meta.url))runWorkMediaRuntimeProbe().then(report=>console.log(JSON.stringify({status:report.status,fixture:report.fixture,outputs:report.outputs.length,cancellations:report.cancellations.length})),error=>{console.error(error);process.exitCode=1;});
