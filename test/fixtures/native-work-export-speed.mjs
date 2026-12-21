// Called only by the existing disposable, path-constrained original Work fixture.
import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {readdirSync,lstatSync,readFileSync,writeFileSync} from 'node:fs';
import path from 'node:path';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {renderWorkVideo} from '../../electron/work-video-export.mjs';
import {discoverWorkMediaCapabilities} from '../../electron/work-media-worker.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const settings={fps:24,aspectRatio:'1:1',resolution:720,quality:'balanced',burnCaptions:true,range:{start:3750,end:41250}};
async function media(){
 const root=process.env.MUSEBENCH_WORK_PRINT_PACKAGE,digest=process.env.MUSEBENCH_WORK_PRINT_MANIFEST;
 assert(root&&/^[a-f0-9]{64}$/.test(digest));const raw=await readFile(path.join(root,'manifest.json'));assert.equal(sha(raw),digest);
 const manifest=JSON.parse(raw),paths={};
 for(const name of ['ffmpeg','ffprobe']){const relative=`runtime/media/${name}.exe`,record=manifest.files.find(f=>f.path===relative);assert(record);const file=path.join(root,relative),bytes=await readFile(file);assert.equal(bytes.length,record.bytes);assert.equal(sha(bytes),record.sha256);paths[name+'Path']=file;}
 return {...paths,digest};
}
export async function reference({service,assets,itemId,report}){
 const {document,revision}=await service.readWorkDocument(itemId);assert.equal(revision,0);
 const source=JSON.stringify(document);await writeFile(path.join(report,'export-source.json'),source);
 const tools=await media(),capabilities=await discoverWorkMediaCapabilities(tools);assert(capabilities.mp4);
 const destinationPath=path.join(report,'original-speed.mp4');let capture,publication;
 try{
  await renderWorkVideo({document,settings,destinationPath,capabilities,resolveAsset:async id=>{const a=document.assets.find(a=>a.id===id);return assets.resolve({itemId,assetId:id,hash:a.hash});},onProgress:progress=>{
   if(progress.phase!=='verified')return;
   const candidates=readdirSync(report).filter(n=>/^\.original-speed\.mp4\.[a-f0-9-]{36}\.tmp$/.test(n));assert.equal(candidates.length,1);
   const temporary=path.join(report,candidates[0]),stat=lstatSync(temporary);assert(stat.isFile()&&!stat.isSymbolicLink()&&stat.size>0&&stat.size<=128*1024**2);
   const bytes=readFileSync(temporary);assert.equal(bytes.length,stat.size);
   writeFileSync(path.join(report,'original-verified-speed.mp4'),bytes,{flag:'wx'});capture={temporary,sha256:sha(bytes),bytes:bytes.length};
  }});
  assert(capture);assert.equal(sha(await readFile(destinationPath)),capture.sha256);publication={confirmed:true};
 }catch(error){
  if(!capture||error.code!=='EBUSY'||error.syscall!=='rename'||path.resolve(error.path)!==path.resolve(capture.temporary)||path.resolve(error.dest)!==path.resolve(destinationPath))throw error;
  publication={confirmed:false,code:'EBUSY',operation:'final-rename'};
 }
 await writeFile(path.join(report,'original-publication.json'),JSON.stringify({publication,verifiedTemporary:{sha256:capture.sha256,bytes:capture.bytes}}));
 return itemId;
}
export async function verify({service,report}){
 const source=JSON.parse(await readFile(path.join(report,'export-source.json'),'utf8'));
 const read=await service.readWorkDocument(source.id);assert.equal(read.revision,0);assert.deepEqual(read.document,source);
 const {ffmpegPath,ffprobePath,digest}=await media();
 const run=(exe,args,maxBuffer)=>{const r=spawnSync(exe,args,{windowsHide:true,timeout:40000,maxBuffer});assert.equal(r.status,0,r.stderr?.toString());return r.stdout;};
 const measurements={};
 for(const side of ['original','native']){
  const file=path.join(report,side==='original'?'original-verified-speed.mp4':'native-speed.mp4'),bytes=await readFile(file);
  const probe=JSON.parse(run(ffprobePath,['-v','error','-count_frames','-show_entries','stream=codec_name,width,height,nb_read_frames,r_frame_rate,duration','-of','json',file],64000));
  assert.equal(probe.streams.length,2);const video=probe.streams.find(s=>s.codec_name==='h264'),audio=probe.streams.find(s=>s.codec_name==='aac');assert(video&&audio);
  assert.equal(video.width,720);assert.equal(video.height,720);assert.equal(video.r_frame_rate,'24/1');assert.equal(Number(video.nb_read_frames),30);assert(Math.abs(Number(video.duration)-1.25)<.01);assert(Math.abs(Number(audio.duration)-1.25)<.15);
  const pcm=run(ffmpegPath,['-v','error','-nostdin','-i',file,'-map','0:a:0','-vn','-ar','48000','-ac','2','-f','f32le','pipe:1'],600000);
  const measure=(ch,from,to)=>{const crossings=[];let energy=0;const a=Math.round(from*48000),b=Math.round(to*48000),at=i=>pcm.readFloatLE(i*8+ch*4);assert(b*8<=pcm.length);for(let i=a+1;i<b;i++){const x=at(i-1),y=at(i);energy+=y*y;if(x<=0&&y>0)crossings.push(i-1-x/(y-x));}assert(crossings.length>3);return{hz:(crossings.length-1)*48000/(crossings.at(-1)-crossings[0]),rms:Math.sqrt(energy/(b-a-1))};};
  const left=measure(0,.3,.5),right=measure(1,.3,.5),later=measure(0,.95,1.05),fade=measure(0,.01,.06);
  assert(Math.abs(left.hz-440)<10);assert(Math.abs(right.hz-660)<15);assert(Math.abs(later.hz-880)<20,'Source trim/speed mapping');
  assert(left.rms>.065&&left.rms<.1);assert(fade.rms<left.rms*.9,'Clip fade must precede range trim');
  measurements[side]={sha256:sha(bytes),bytes:bytes.length,left,right,later,fade,decodedFrames:pcm.length/8};
 }
 for(const window of ['left','right','later','fade'])assert(Math.abs(measurements.original[window].rms-measurements.native[window].rms)<.015,'Original/native envelope differs: '+JSON.stringify(measurements));
 const originalPublication=JSON.parse(await readFile(path.join(report,'original-publication.json'),'utf8'));assert.equal(measurements.original.sha256,originalPublication.verifiedTemporary.sha256);
 return{...measurements,originalPublication,manifestSha256:digest,sourceSha256:sha(JSON.stringify(source)),sourceRevision:0,speed:4,sourceIn:30000,range:[3750,41250],originalColdReopen:true,outputDeviceOpened:false,waveformEquality:false};
}
