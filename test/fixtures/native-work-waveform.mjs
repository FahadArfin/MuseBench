import assert from 'node:assert/strict';
import {realpath,mkdir,readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createHash} from 'node:crypto';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createVideoClip} from '../../src/shared/work-video-operations.mjs';
import {runMediaProcess,WORK_MEDIA_INPUT_ARGS,discoverWorkMediaCapabilities,probeWorkMedia} from '../../electron/work-media-worker.mjs';
const sha=b=>createHash('sha256').update(b).digest('hex');
const profile=await realpath(process.argv[2]),root=await realpath(process.env.CARGO_TARGET_DIR);
const parts=path.relative(root,profile).split(path.sep);assert.equal(parts.length,2);assert.match(parts[0],/^work-waveform-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const output=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');await mkdir(projectsDir,{recursive:true});
const no=()=>{throw Error('Offline waveform fixture');};const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:no,send:no,decide:no};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
 if(process.argv[3]==='verify'){
  const baseline=JSON.parse(await readFile(path.join(output,'saved-document.json'),'utf8'));
  assert.deepEqual((await service.readWorkDocument(baseline.id)).document,baseline);const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets')});for(const asset of baseline.assets){const {buffer}=await store.read({itemId:baseline.id,assetId:asset.id,hash:asset.hash});assert.equal(sha(buffer),asset.hash);assert.equal(buffer.length,asset.bytes);}process.stdout.write(JSON.stringify({unchanged:true,revision:0}));
 }else{
  const packageRoot=process.env.MUSEBENCH_WORK_PRINT_PACKAGE,pin=process.env.MUSEBENCH_WORK_PRINT_MANIFEST;
  assert(packageRoot&&/^[a-f0-9]{64}$/.test(pin));const raw=await readFile(path.join(packageRoot,'manifest.json'));assert.equal(sha(raw),pin);
  const record=JSON.parse(raw).files.find(f=>f.path==='runtime/media/ffmpeg.exe');assert(record);
  const exe=path.join(packageRoot,record.path),binary=await readFile(exe);assert.equal(sha(binary),record.sha256);assert.equal(binary.length,record.bytes);
  const probeRecord=JSON.parse(raw).files.find(f=>f.path==='runtime/media/ffprobe.exe');assert(probeRecord);const probe=path.join(packageRoot,probeRecord.path),probeBytes=await readFile(probe);assert.equal(sha(probeBytes),probeRecord.sha256);assert.equal(probeBytes.length,probeRecord.bytes);
  const capabilities=await discoverWorkMediaCapabilities({ffmpegPath:exe,ffprobePath:probe});assert(capabilities.available);
  const run=async args=>(await runMediaProcess(exe,args,{timeoutMs:15000,maxOutputBytes:8*1024**2,binary:true})).stdout;
  const doc=createWorkDocument('video',{title:'Original source waveforms'}),rows=[];
  const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:async({filePath})=>probeWorkMedia({filePath,capabilities})});
  for(const [name,rate,channels] of [['stereo',48000,2],['mono',8000,1],['aac',48000,2],['mp3',48000,2],['adts',48000,2],['mov',48000,2],['large',48000,2],['ogg',48000,2],['ogg-mono',44100,1],['webm',48000,2],['mkv',44100,1]]){
   const seconds=name==='large'?190:3;
   const vorbis=['ogg','ogg-mono','webm','mkv'].includes(name),video=['mov','webm','mkv'].includes(name);
   const wav=Buffer.alloc(44+rate*seconds*channels*2);wav.write('RIFF');wav.writeUInt32LE(wav.length-8,4);wav.write('WAVEfmt ',8);wav.writeUInt32LE(16,16);wav.writeUInt16LE(1,20);wav.writeUInt16LE(channels,22);wav.writeUInt32LE(rate,24);wav.writeUInt32LE(rate*channels*2,28);wav.writeUInt16LE(channels*2,32);wav.writeUInt16LE(16,34);wav.write('data',36);wav.writeUInt32LE(wav.length-44,40);
   for(let i=0;i<rate*seconds;i++)for(let c=0;c<channels;c++){const t=i/rate;wav.writeInt16LE(Math.round(32767*(vorbis ? .65+.3*Math.cos(2*Math.PI*t) : 1)*(c ? .6 : .2)*Math.sin(2*Math.PI*(c?1100:350)*t)),44+(i*channels+c)*2);}
   const source=path.join(output,name+'.wav');await writeFile(source,wav);let bytes=wav,file=source,type='audio/wav';
   if(name==='aac'){file=path.join(output,'source.m4a');await run(['-v','error','-nostdin','-y',...WORK_MEDIA_INPUT_ARGS,'-i',source,'-c:a','aac','-b:a','192k',file]);bytes=await readFile(file);type='audio/mp4';}
   if(name==='mp3'||name==='adts'){file=path.join(output,'source.'+(name==='mp3'?'mp3':'aac'));await run(['-v','error','-nostdin','-y',...WORK_MEDIA_INPUT_ARGS,'-i',source,'-c:a',name==='mp3'?'libmp3lame':'aac','-b:a','192k',file]);bytes=await readFile(file);type=name==='mp3'?'audio/mpeg':'audio/aac';}
   if(name==='mov'){file=path.join(output,'source.mov');await run(['-v','error','-nostdin','-y',...WORK_MEDIA_INPUT_ARGS,'-i',source,'-stream_loop','2','-i',fileURLToPath(new URL('./rust-work-golden/assets/timeline-fixture.mp4',import.meta.url)),'-map','1:v:0','-map','0:a:0','-c:v','copy','-c:a','aac','-t','3',file]);bytes=await readFile(file);type='video/quicktime';} 
   if(vorbis){
    const ext=video?name:'ogg';
    file=path.join(output,name+'.'+ext);
    const footage=video?['-stream_loop','2','-i',fileURLToPath(new URL('./rust-work-golden/assets/timeline-fixture.mp4',import.meta.url)),'-map','1:v:0','-map','0:a:0','-c:v',name==='webm'?'libvpx':'copy']:[];
    await run(['-v','error','-nostdin','-y',...WORK_MEDIA_INPUT_ARGS,'-i',source,...footage,'-c:a','libvorbis','-q:a','5','-t',String(seconds),file]);
    bytes=await readFile(file);
    type=video?(name==='webm'?'video/webm':'video/x-matroska'):'audio/ogg';
   }
   const asset=await store.importBytes({itemId:doc.id,buffer:bytes,name:path.basename(file),mediaType:type});doc.assets.push(asset);
   const clip=createVideoClip({id:'clip-'+name,kind:video?'video':'audio',assetId:asset.id,start:0,duration:30000,sourceIn:15000,speed:2,audio:{gain:.1,muted:true}});doc.data.tracks[0].clips.push(clip);
   const first=[];if(['stereo','mono'].includes(name))for(let i=0;i<rate*seconds;i++)first.push(wav.readInt16LE(44+i*channels*2)/32768);
   if(vorbis){
    const left=await run(['-v','error','-nostdin',...WORK_MEDIA_INPUT_ARGS,'-i',file,'-vn','-af','pan=mono|c0=c0','-f','f32le','pipe:1']);
    for(let n=0;n<left.length;n+=4)first.push(left.readFloatLE(n));
   }
   const sourcePeaks=Array.from({length:200},(_,i)=>{let peak=0;for(let n=Math.floor(first.length*i/200);n<Math.floor(first.length*(i+1)/200);n++)peak=Math.max(peak,Math.abs(first[n]));return peak;});
   // Exact original derivative decoder arguments and ceil/max/clamp pooling; no publication claim.
   const mono=await run(['-v','error','-nostdin',...WORK_MEDIA_INPUT_ARGS,'-i',file,'-vn','-ac','1','-ar','8000','-t',String(name==='large'?seconds:600),'-f','f32le','pipe:1']);
   const count=mono.length/4,step=Math.max(1,Math.ceil(count/1000)),peaks=[];for(let i=0;i<count;i+=step){let peak=0;for(let j=i;j<Math.min(count,i+step);j++)peak=Math.max(peak,Math.abs(mono.readFloatLE(j*4)));peaks.push(Math.min(1,peak));}
   rows.push({clipId:clip.id,assetId:asset.id,hash:asset.hash,sourcePeaks:first.length?sourcePeaks:null,sourceFrames:first.length,monoFrames:count,monoPeaks:peaks,rate,channels,seconds,bytes:bytes.length,type});
  }
  // Private, unsaved probes for unsupported codec and ten-minute output limit.
  await run(['-v','error','-nostdin','-y',...WORK_MEDIA_INPUT_ARGS,'-i',path.join(output,'stereo.wav'),'-c:a','libopus',path.join(output,'opus.ogg')]);
  await run(['-v','error','-nostdin','-y',...WORK_MEDIA_INPUT_ARGS,'-stream_loop','200','-i',path.join(output,'mono.wav'),'-c:a','libvorbis','-t','601',path.join(output,'long.ogg')]);
  const {itemId}=await service.createDocument({kind:'video',document:doc});const saved=(await service.readWorkDocument(itemId)).document;await writeFile(path.join(output,'saved-document.json'),JSON.stringify(saved));
  process.stdout.write(JSON.stringify({itemId,rows,manifest:pin,ffmpegSha256:record.sha256}));
 }
}finally{await service.close();}
