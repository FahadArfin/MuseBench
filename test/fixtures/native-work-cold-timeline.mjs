import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {applyStoryboardOperation,storyboardToTimeline,storyboardDuration,storyboardMissingMedia} from '../../src/shared/work-storyboards.mjs';
import {createRequire} from 'node:module';
import {mkdir,realpath,readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {audioGainAtTick,applyVideoOperation,createVideoClip,frameTick} from '../../src/shared/work-video-operations.mjs';
const [dir,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(dir),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);if(parts[1]==='cold-transcript')assert.ok(mode==='seed'||mode==='verify-transcript');
else {assert.equal(parts[1],'cold-timeline');assert.notEqual(mode,'verify-transcript');}
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});const fail=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:fail,send:fail,decide:fail};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
 if(mode==='seed'||mode==='seed-storyboard'){
  const {PNG}=createRequire(import.meta.url)('pngjs');
  // A fixed PCM fixture is inspected directly; this is no codec/playback qualification.
  const wav=Buffer.alloc(44+8000*2*4);wav.write('RIFF');wav.writeUInt32LE(wav.length-8,4);wav.write('WAVEfmt ',8);wav.writeUInt32LE(16,16);wav.writeUInt16LE(1,20);wav.writeUInt16LE(1,22);wav.writeUInt32LE(8000,24);wav.writeUInt32LE(16000,28);wav.writeUInt16LE(2,32);wav.writeUInt16LE(16,34);wav.write('data',36);wav.writeUInt32LE(wav.length-44,40);
  const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:async({filePath})=>{assert.deepEqual(await readFile(filePath),wav);return {decodable:true,duration:4};},decodeImage:async({buffer})=>{const image=PNG.sync.read(buffer);return {width:image.width,height:image.height,thumbnail:buffer};}});
  const doc=createWorkDocument('video',{title:'Editable sequence'});
  for(const [name,pixel] of [['Camera A',[186,20,50,255]],['Camera B',[20,50,186,255]]]){
    const p=new PNG({width:4,height:4});for(let i=0;i<16;i++)p.data.set(pixel,i*4);
    doc.assets.push(await store.importBytes({itemId:doc.id,name:name+'.png',mediaType:'image/png',buffer:PNG.sync.write(p)}));
  }
  const first=doc.data.tracks[0],c=createVideoClip({kind:'image',assetId:doc.assets[0].id,duration:30000,linkedGroupId:'linked-original',audio:{gain:.6},transform:{crop:{left:.1,right:0,top:0,bottom:0}}});
  first.clips.push(c);const partner={...structuredClone(c),id:'partner'};doc.data.tracks.push({...first,id:'overlay-original',name:'Overlay',type:'overlay',clips:[partner,createVideoClip({id:'placeholder-original',kind:'placeholder',duration:30000})]});
  const sound=await store.importBytes({itemId:doc.id,name:'Managed PCM.wav',mediaType:'audio/wav',buffer:wav});doc.assets.push(sound);
  const audio=createVideoClip({id:'source-audio',kind:'audio',assetId:sound.id,start:3000,duration:24000,sourceIn:3000,speed:1.5,linkedGroupId:'linked-source',audio:{fadeIn:20000,fadeOut:20000}});
  doc.data.tracks.find(t=>t.id==='audio-1').clips.push(audio,createVideoClip({id:'following-audio',kind:'audio',assetId:sound.id,start:60000,duration:30000}));
  doc.data.tracks.find(t=>t.id==='overlay-original').clips.push({...structuredClone(audio),id:'source-partner'});
  if(mode==='seed-storyboard'){
   const movie=await readFile(fileURLToPath(new URL('./rust-work-golden/assets/timeline-fixture.mp4',import.meta.url)));
   const videoStore=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:async({filePath})=>{assert.deepEqual(await readFile(filePath),movie);return {decodable:true,duration:1,width:96,height:64};}});
   const video=await videoStore.importBytes({itemId:doc.id,name:'Saved video.mp4',mediaType:'video/mp4',buffer:movie});doc.assets.push(video);
   doc.data.storyboard=Array.from({length:12},(_,i)=>({id:'saved-scene-'+i,title:i===1?'':'Scene '+i,duration:i===2?1:30000+i,narration:'Original script '+i,caption:i===1?'':'Caption '+i,transition:i%2?'crossfade':'cut',...(i===0?{assetId:doc.assets[0].id}:i===3?{assetId:video.id}:{})}));
  }
  const {itemId}=await service.createDocument({kind:'video',document:doc});process.stdout.write(JSON.stringify({itemId,clip:c.id}));
 }else if(mode==='verify-transcript'){
  const {createWorkProviderService}=await import('../../src/work/providers/index.mjs');
  const file=path.join(dataDir,'studio','provider-jobs.json');
  const providers=await createWorkProviderService({adapters:[],journal:{read:async()=>JSON.parse(await readFile(file,'utf8')),write:async()=>{throw Error('Read only');}}});
  const {id}=service.getState().items[0];
  const jobs=await providers.list(id);
  assert.equal(jobs.length,1);
  assert.equal(jobs[0].status,'completed');
  const {document}=await service.readWorkDocument(id,{revision:1});
  const cue=document.data.captions.find(c=>c.id===jobs[0].id+'-0');
  assert.equal(cue.text,jobs[0].transcript[0].text);
  assert.equal(cue.start,0);assert.equal(cue.end,document.data.timebase);
 }else if(mode==='verify-storyboard'){
  const {id}=service.getState().items[0];let d=(await service.readWorkDocument(id,{revision:0})).document;
  const baseline=structuredClone(d);let added;
  const hash=b=>createHash('sha256').update(b).digest('hex');
  const folder=path.join(dataDir,'documents',hash(id)),pointer=JSON.parse(await readFile(path.join(folder,'revisions.json'),'utf8'));
  for(let revision=1;revision<=13;revision++){
   const next=(await service.readWorkDocument(id,{revision})).document;const expected=structuredClone(d);let op;
   switch(revision){
    case 1:added=next.data.storyboard.at(-1).id;assert(!d.data.storyboard.some(s=>s.id===added));op={type:'add',scene:{id:added,title:'Scene 13',duration:90000,narration:'',transition:'cut'}};break;
    case 2:op={type:'update',id:added,patch:{title:'Café 🧭'}};break;
    case 3:op={type:'update',id:added,patch:{duration:90001}};break;
    case 4:op={type:'update',id:added,patch:{narration:'Narration\n日本語'}};break;
    case 5:op={type:'update',id:added,patch:{caption:'Caption\n界'}};break;
    case 6:op={type:'update',id:added,patch:{transition:'crossfade'}};break;
    case 7:op={type:'update',id:added,patch:{assetId:d.assets[0].id}};break;
    case 8:op={type:'update',id:added,patch:{assetId:d.assets[3].id}};break;
    case 9:op={type:'update',id:added,patch:{assetId:undefined}};break;
    case 10:op={type:'move',id:added,index:0};break;
    case 11:op={type:'update',id:added,patch:{assetId:d.assets[0].id}};break;
    case 12:op={type:'delete',id:'saved-scene-11'};break;
    case 13:expected.data=storyboardToTimeline(d.data,{assets:d.assets});break;
   }
   if(op)expected.data.storyboard=applyStoryboardOperation(d.data.storyboard,op);
   expected.revision=revision;expected.updatedAt=next.updatedAt;assert.deepEqual(next,expected,'storyboard revision '+revision);
   const entry=pointer.history.find(x=>x.revision===revision),bytes=await readFile(path.join(folder,'snapshots',entry.file));assert.equal(hash(bytes),entry.hash);assert.equal(bytes.length,entry.bytes);
   d=next;
  }
  assert.deepEqual((await service.readWorkDocument(id,{revision:0})).document,baseline);
  const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets')});for(const a of d.assets){const {buffer}=await store.read({itemId:id,assetId:a.id,hash:a.hash});assert.equal(hash(buffer),a.hash);}
  process.stdout.write(JSON.stringify({revisions:13,scenes:d.data.storyboard.length,duration:storyboardDuration(d.data.storyboard,d.data.timebase),missing:storyboardMissingMedia(d.data.storyboard,d.assets).length,tracks:d.data.tracks.length,captions:d.data.captions.length}));
 }else if(mode==='verify'){
  const {id}=service.getState().items.find(r=>r.title==='Editable sequence');
  let d=(await service.readWorkDocument(id,{revision:0})).document;const initial=structuredClone(d);
  const original=d.data.tracks[0].clips[0].id,media=d.assets[1];
  let title,copy;
  const snapshots=[],envelopes=[];
  for(let revision=1;revision<=29;revision++){
    const next=(await service.readWorkDocument(id,{revision})).document;
    const find=(old,now,track)=>now.tracks.find(t=>t.id===track).clips.find(c=>!old.tracks.find(t=>t.id===track).clips.some(o=>o.id===c.id)).id;
    let op;
    switch(revision){
     case 1:title=find(d.data,next.data,'titles-1');op={type:'addClip',trackId:'titles-1',clip:createVideoClip({id:title,kind:'text',text:'Your title',start:0,duration:d.data.timebase*3})};break;
     case 2:op={type:'update',clipId:title,patch:{text:'Act I\nCafé 🧭'}};break;
     case 3:op={type:'addClip',trackId:'video-1',clip:createVideoClip({id:find(d.data,next.data,'video-1'),assetId:media.id,kind:'image',start:30000,duration:frameTick(d.data,3*d.data.timebase)})};break;
     case 4:op={type:'trim',clipId:original,start:1000,end:24000,ripple:false};break;
     case 5:op={type:'split',clipId:original,tick:12000,id:find(d.data,next.data,'video-1')};break;
     case 6:op={type:'move',clipId:original,start:3000,trackId:'video-1'};break;
     case 7:copy=find(d.data,next.data,'video-1');op={type:'duplicate',clipId:original,id:copy};break;
     case 8:op={type:'replaceMedia',clipId:original,assetId:media.id,kind:'image'};break;
     case 9:op={type:'delete',clipId:copy,ripple:true};break;
     case 10:op={type:'update',clipId:original,patch:{transform:{fit:'cover'}}};break;
     case 11:op={type:'update',clipId:original,patch:{transition:{type:'crossfade',duration:3000}}};break;
     case 12:op={type:'update',clipId:original,patch:{duration:60001}};break;
     case 13:op={type:'update',clipId:original,patch:{duration:501}};break;
     case 14:op={type:'update',clipId:title,patch:{duration:150001}};break;
     case 15:op={type:'update',clipId:title,patch:{duration:1}};break;
     case 16:op={type:'update',clipId:'placeholder-original',patch:{duration:120000}};break;
     case 17:op={type:'speed',clipId:'source-audio',speed:2,ripple:false};break;
     case 18:op={type:'trim',clipId:'source-audio',start:6000,end:21000,ripple:false};break;
     case 19:op={type:'speed',clipId:'source-audio',speed:.5,ripple:true};break;
     case 20:op={type:'trim',clipId:'source-audio',start:9000,end:66000,ripple:true};break;
     case 21:op={type:'update',clipId:original,patch:{transform:{x:-37.5}}};break;
     case 22:op={type:'update',clipId:original,patch:{transform:{y:81.25}}};break;
     case 23:op={type:'update',clipId:'source-audio',patch:{audio:{fadeIn:601}}};break;
     case 24:op={type:'update',clipId:'source-audio',patch:{audio:{fadeOut:1703}}};break;
     case 25:op={type:'update',clipId:'source-audio',patch:{audio:{ducking:{sidechainTrackId:'video-1',amount:.3,attack:3000,release:6000}}}};break;
     case 26:op={type:'update',clipId:'source-audio',patch:{audio:{ducking:{sidechainTrackId:'video-1',amount:.15,attack:451,release:7001}}}};break;
     case 27:op={type:'update',clipId:'source-audio',patch:{audio:{ducking:undefined}}};break;
     case 28:op={type:'track',trackId:'audio-1',patch:{locked:true}};break;
     case 29:op={type:'track',trackId:'video-1',patch:{locked:true}};break;
    }
    if(revision>=12&&revision<=16){
     const before=d.data.tracks.flatMap(t=>t.clips).find(c=>c.id===op.clipId),after=next.data.tracks.flatMap(t=>t.clips).find(c=>c.id===op.clipId);
     assert.equal(after.start,before.start);assert.equal(after.sourceIn,before.sourceIn);assert.equal(after.linkedGroupId,before.linkedGroupId);
     for(const track of d.data.tracks)for(const sibling of track.clips)if(sibling.id!==op.clipId)assert.deepEqual(next.data.tracks.flatMap(t=>t.clips).find(c=>c.id===sibling.id),sibling);
     if(revision===13)assert.equal(after.transition.duration,501);
    }
    if(revision>=17&&revision<=20){
     const all=next.data.tracks.flatMap(t=>t.clips),a=all.find(c=>c.id==='source-audio'),b=all.find(c=>c.id==='source-partner');
     for(const field of ['start','duration','sourceIn','speed','audio'])assert.deepEqual(a[field],b[field]);
     const expected={17:[3000,18000,3000,2,60000],18:[6000,15000,9000,2,60000],19:[6000,60000,9000,.5,105000],20:[6000,57000,10500,.5,102000]}[revision];
     assert.deepEqual([a.start,a.duration,a.sourceIn,a.speed,all.find(c=>c.id==='following-audio').start],expected);
     assert.equal(a.audio.fadeIn,revision===17?18000:15000);assert.equal(a.audio.fadeOut,a.audio.fadeIn);
    }
    if(revision===26){
      const track=next.data.tracks.find(t=>t.id==='audio-1'),clip=track.clips.find(c=>c.id==='source-audio');
      for(const tick of [0,clip.start,clip.start+2,clip.start+501,clip.start+8000,clip.start+clip.duration-1,clip.start+clip.duration]){
        envelopes.push([tick,audioGainAtTick(next.data,track,clip,tick)]);
      }
    }
    assert.deepEqual(next.data,applyVideoOperation(d.data,op));assert.deepEqual(next.assets,d.assets);snapshots.push(next.revision);d=next;
  }
  assert.deepEqual((await service.readWorkDocument(id)).document,d);assert.deepEqual((await service.readWorkDocument(id,{revision:0})).document,initial);
  process.stdout.write(JSON.stringify({snapshots,envelopes,assets:d.assets.map(a=>a.hash),clip:original,linked:'linked-original'}));
 }else throw Error('Unknown fixture mode');
}finally{await service.close();}
