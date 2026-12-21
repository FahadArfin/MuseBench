import assert from 'node:assert/strict';
import {realpath,mkdir,readFile} from 'node:fs/promises';
import path from 'node:path';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {reference,verify} from './native-work-export-speed.mjs';
import {createVideoClip,audioGainAtTick} from '../../src/shared/work-video-operations.mjs';
const profile=await realpath(process.argv[2]),root=await realpath(process.env.CARGO_TARGET_DIR);
const relative=path.relative(root,profile).split(path.sep);assert.equal(relative.length,2);assert.match(relative[0],/^work-audio-[a-f0-9]{32}$/);assert.equal(relative[1],'profile');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');await mkdir(projectsDir,{recursive:true});
const no=()=>{throw Error('Offline audio fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:no,send:no,decide:no};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
 if(process.argv[3]==='export-verify'){process.stdout.write(JSON.stringify(await verify({service,report:path.dirname(profile)})));
 }else if(process.argv[3]==='verify'){
  const result=[];for(const item of service.getState().items){const read=await service.readWorkDocument(item.id);result.push({id:item.id,revision:read.revision,speed:read.document.data.tracks[0].clips[0].speed});}
  process.stdout.write(JSON.stringify(result));
 }else{
 const doc=createWorkDocument('video',{title:'Offline preview sound'}),rate=48000,wav=Buffer.alloc(44+rate*3*4);
 wav.write('RIFF');wav.writeUInt32LE(wav.length-8,4);wav.write('WAVEfmt ',8);wav.writeUInt32LE(16,16);wav.writeUInt16LE(1,20);wav.writeUInt16LE(2,22);wav.writeUInt32LE(rate,24);wav.writeUInt32LE(rate*4,28);wav.writeUInt16LE(4,32);wav.writeUInt16LE(16,34);wav.write('data',36);wav.writeUInt32LE(wav.length-44,40);
 for(let i=0;i<rate*3;i++){wav.writeInt16LE((i%101-50)*250,44+i*4);wav.writeInt16LE((i%71-35)*200,46+i*4);}
 const assets=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:async({filePath})=>{const b=await readFile(filePath);assert.deepEqual(b,wav);assert.equal(b.readUInt32LE(40),rate*3*4);return{decodable:true,duration:3};}});
 const asset=await assets.importBytes({itemId:doc.id,buffer:wav,name:'Original PCM.wav',mediaType:'audio/wav'});doc.assets=[asset];
 const clip=o=>createVideoClip({kind:'audio',assetId:asset.id,...o});
 const base=doc.data.tracks[0];const side='sidechain';
 doc.data.tracks=[{...base,gain:1.2,clips:[clip({start:0,duration:30000,sourceIn:15000,audio:{gain:.75,fadeIn:3000,fadeOut:4500,ducking:{sidechainTrackId:side,amount:.3,attack:0,release:1500}}}),clip({start:18000,duration:6000,sourceIn:30000,audio:{gain:.2}}),clip({start:0,duration:30000,speed:2,audio:{muted:true}})]},
 {...base,id:side,type:'audio',gain:.6,clips:[clip({start:6000,duration:3000,audio:{gain:.25}})]},
 {...base,id:'muted',type:'audio',muted:true,clips:[clip({start:0,duration:30000,speed:2})]},
 {...base,id:'zero',type:'audio',gain:0,clips:[clip({start:0,duration:30000,speed:2})]},
 {...base,id:'visual',clips:[createVideoClip({kind:'placeholder',text:'Silent storyboard',duration:30000})]}];
 const {itemId}=await service.createDocument({kind:'video',document:doc});const saved=(await service.readWorkDocument(itemId)).document;
 const start=4500,end=30000,tb=saved.data.timebase,count=Math.round((end-start)*rate/tb),pcm=Buffer.alloc(count*4);
 for(let i=0;i<count;i++){
  const tick=start+i*tb/rate;const sum=[0,0];
  for(const track of saved.data.tracks)for(const c of track.clips){
   if(c.kind!=='audio'||track.muted||c.audio.muted||!track.gain||!c.audio.gain||tick<c.start||tick>=c.start+c.duration)continue;
   const gain=audioGainAtTick(saved.data,track,c,tick),index=(c.sourceIn/tb+(tick/tb-c.start/tb))*rate,at=Math.floor(index),frac=index-at;
   for(let ch=0;ch<2;ch++){const a=wav.readInt16LE(44+at*4+ch*2),b=wav.readInt16LE(44+(at+1)*4+ch*2);sum[ch]+=(a*(1-frac)+b*frac)*gain;}
  }
  for(let ch=0;ch<2;ch++)pcm.writeInt16LE(Math.max(-32768,Math.min(32767,Math.round(sum[ch]))),i*4+ch*2);
 }
 const speedCases=[],tone=Buffer.alloc(44+rate*9*4);wav.copy(tone,0,0,44);tone.writeUInt32LE(tone.length-8,4);tone.writeUInt32LE(tone.length-44,40);
 for(let i=0;i<rate*9;i++){const t=i/rate,frequencies=t<1?[220,330]:t<5?[440,660]:[880,990];for(let ch=0;ch<2;ch++)tone.writeInt16LE(Math.round(10000*Math.sin(2*Math.PI*frequencies[ch]*t)),44+i*4+ch*2);}
 const speedAssets=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:async({filePath})=>{assert.deepEqual(await readFile(filePath),tone);return{decodable:true,duration:9};}});
 for(const speed of [.25,.5,1.5,2,4]){
  const d=createWorkDocument('video',{title:'Pitch-preserved '+speed});const a=await speedAssets.importBytes({itemId:d.id,buffer:tone,name:'Two-channel pitch reference.wav',mediaType:'audio/wav'});d.assets=[a];
  d.data.tracks=[{...d.data.tracks[0],gain:.8,clips:[createVideoClip({kind:'audio',assetId:a.id,start:0,duration:45000,sourceIn:30000,speed,audio:{gain:.5}})]}];
  const {itemId:id}=await service.createDocument({kind:'video',document:d});speedCases.push({itemId:id,speed,start:0,end:45000,seek:18000});
 }
 let exportId;
 if(process.argv[3]==='export-seed'){
  const d=createWorkDocument('video',{title:'Original speed export'});d.data.width=720;d.data.height=720;
  const a=await speedAssets.importBytes({itemId:d.id,buffer:tone,name:'Speed export source.wav',mediaType:'audio/wav'});d.assets=[a];
  d.data.tracks=[{...d.data.tracks[0],gain:.8,clips:[createVideoClip({kind:'audio',assetId:a.id,start:0,duration:45000,sourceIn:30000,speed:4,audio:{gain:.5,fadeIn:7500,fadeOut:7500}})]}];
  const result=await service.createDocument({kind:'video',document:d});exportId=await reference({service,assets:speedAssets,itemId:result.itemId,report:path.dirname(profile)});
 }
 process.stdout.write(JSON.stringify({itemId,start,end,pcm:pcm.toString('base64'),speedCases,exportId}));
 }
}finally{await service.close();}
