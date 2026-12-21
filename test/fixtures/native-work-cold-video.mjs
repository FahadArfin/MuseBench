import assert from 'node:assert/strict';
import path from 'node:path';
import {realpath,readFile,mkdir} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {createHash} from 'node:crypto';
import {spawnSync} from 'node:child_process';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createVideoClip} from '../../src/shared/work-video-operations.mjs';
import {createCaption} from '../../src/shared/work-caption-operations.mjs';
import {compileWorkRenderPlan} from '../../src/shared/work-render-plan.mjs';
import {renderWorkVideo} from '../../electron/work-video-export.mjs';
import {discoverWorkMediaCapabilities,probeWorkMedia} from '../../electron/work-media-worker.mjs';
const [dir,mode,kind]=process.argv.slice(-3);assert(['video','footage','captions','video-preview'].includes(kind));const footage=kind==='footage'||kind==='video-preview',captions=kind==='captions';
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(dir),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
const media=path.resolve(process.env.MUSEBENCH_WORK_PRINT_PACKAGE,'runtime','media');
const ffmpegPath=path.join(media,'ffmpeg.exe'),ffprobePath=path.join(media,'ffprobe.exe');
const settings={fps:24,aspectRatio:'1:1',resolution:720,quality:'high',burnCaptions:captions,range:{start:3750,end:18750}};
const req=createRequire(import.meta.url),sha=b=>createHash('sha256').update(b).digest('hex');
if(mode==='seed'){
  await mkdir(projectsDir,{recursive:true});
  const offline=()=>{throw Error('Offline fixture');};const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
  const svc=await createWorkService({dataDir,projectsDir,runtime});
  try{
    const doc=createWorkDocument('video',{title:footage?'Original footage and soundtrack':'Cropped still sequence'}),{PNG}=req('pngjs');
    const caps=await discoverWorkMediaCapabilities({ffmpegPath,ffprobePath});assert(caps.mp4);
    const image=(w,h,colors)=>{const tile=new PNG({width:w,height:h});for(let y=0;y<h;y++)for(let x=0;x<w;x++)Buffer.from(colors(x,y)).copy(tile.data,(y*w+x)*4);return PNG.sync.write(tile);};
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:o=>probeWorkMedia({...o,capabilities:caps}),decodeImage:async({buffer})=>{const p=PNG.sync.read(buffer);return {width:p.width,height:p.height,thumbnail:buffer};}});
    if(captions){
      doc.data.width=720;doc.data.height=720;
      const track=doc.data.tracks[0];
      track.clips=[createVideoClip({kind:'text',text:'Opening Café',start:0,duration:22500,transform:{x:34,y:-52,scale:.7,rotation:10}})];
    }else if(footage){
      const w=128,h=96,count=24,raw=Buffer.alloc(w*h*3*count);
      for(let frame=0;frame<count;frame++){for(let y=0;y<h;y++)for(let x=0;x<w;x++){
        const n=((frame*h+y)*w+x)*3;
        const bar=x>=frame*4&&x<frame*4+24;
        raw[n]=bar?184:30;raw[n+1]=bar?155:y<48?52:91;raw[n+2]=bar?36:100;
      }}
      const original=path.join(report,'camera-original.mp4');
      const made=spawnSync(ffmpegPath,['-v','error','-nostdin','-f','rawvideo','-pix_fmt','rgb24','-s',w+'x'+h,'-r','24','-i','pipe:0','-f','lavfi','-i','sine=frequency=440:sample_rate=48000:duration=1','-map','0:v:0','-map','1:a:0','-c:v','libx264','-pix_fmt','yuv420p','-crf','16','-c:a','aac','-ar','48000','-ac','2','-b:a','192k','-t','1','-movflags','faststart',original],{input:raw,windowsHide:true,timeout:30000});
      assert.equal(made.status,0,made.stderr?.toString());
      const camera=await store.importBytes({itemId:doc.id,buffer:await readFile(original),name:'Camera original.mp4',mediaType:'video/mp4'});
      const wav=Buffer.alloc(44+48000*4);
      wav.write('RIFF');wav.writeUInt32LE(wav.length-8,4);wav.write('WAVEfmt ',8);wav.writeUInt32LE(16,16);wav.writeUInt16LE(1,20);wav.writeUInt16LE(2,22);wav.writeUInt32LE(48000,24);wav.writeUInt32LE(192000,28);wav.writeUInt16LE(4,32);wav.writeUInt16LE(16,34);wav.write('data',36);wav.writeUInt32LE(wav.length-44,40);
      for(let i=0;i<48000;i++){const s=Math.round(6500*Math.sin(2*Math.PI*880*i/48000));wav.writeInt16LE(s,44+i*4);wav.writeInt16LE(s,46+i*4);}
      const sound=await store.importBytes({itemId:doc.id,buffer:wav,name:'Second microphone.wav',mediaType:'audio/wav'});
      doc.assets=[camera,sound];doc.data.width=720;doc.data.height=720;
      const base=doc.data.tracks[0];base.clips=[createVideoClip({kind:'video',assetId:camera.id,start:0,duration:22500,sourceIn:3750,transform:{fit:'contain'},audio:{gain:.8}})];
      doc.data.tracks.push({...base,id:'sound',name:'Separate soundtrack',type:'audio',gain:.8,clips:[createVideoClip({kind:'audio',assetId:sound.id,start:7500,duration:7500,sourceIn:3750,audio:{gain:.75,fadeIn:1250,fadeOut:1250}})]});
    }else{
    const backdrop=await store.importBytes({itemId:doc.id,buffer:image(24,16,(x)=>x<12?[31,63,112,255]:[18,116,84,255]),name:'Saved backdrop.png',mediaType:'image/png'});
    const graphic=await store.importBytes({itemId:doc.id,buffer:image(40,20,(x,y)=>x<10?[45,85,110,255]:y<10?[220,54,45,255]:[247,195,63,255]),name:'Saved graphic.png',mediaType:'image/png'});
    doc.assets=[backdrop,graphic];doc.data.width=720;doc.data.height=720;
    const base=doc.data.tracks[0];base.clips=[createVideoClip({kind:'image',assetId:backdrop.id,start:0,duration:11250,transform:{fit:'cover'}})];
    const top=createVideoClip({kind:'image',assetId:graphic.id,start:3750,duration:11250,transform:{fit:'contain',x:60,y:0,rotation:90,scale:.5,crop:{left:.25,right:0,top:0,bottom:0}},transition:{type:'crossfade',duration:3750}});
    doc.data.tracks.push({...base,id:'overlay',name:'Overlay',clips:[top]},{...base,id:'muted',name:'Muted storyboard',muted:true,clips:[createVideoClip({kind:'placeholder',start:0,duration:30000})]});
    }
    doc.data.captions=captions?[
      createCaption({start:5000,end:16250,text:'Café مرحبا',style:{color:'#67f022',background:'#201829',fontSize:34,position:'bottom',safeArea:.12}}),
      createCaption({start:8750,end:13750,text:'שלום',style:{color:'#32e7f5',background:'#201829',fontSize:32,position:'bottom',safeArea:.12}})
    ]:kind==='video-preview'?[]:[createCaption({start:0,end:30000,text:'Off in this export'})];
    const {itemId}=await svc.createDocument({kind:'video',document:doc}),saved=(await svc.readWorkDocument(itemId)).document,plan=compileWorkRenderPlan(saved,settings);
    assert.equal(plan.clips.length,captions?1:2);assert.equal(plan.captions.length,captions?2:0);assert.equal(plan.duration,.5);
    const out=path.join(report,'original-rendered');await mkdir(out);
    const resolveAsset=async id=>{const a=saved.assets.find(a=>a.id===id);const v=await store.resolve({itemId,assetId:id,hash:a.hash});return typeof v==='string'?v:v.filePath||v.path;};
    await renderWorkVideo({document:saved,destinationPath:path.join(out,'reference.mp4'),settings,resolveAsset,capabilities:caps});
    process.stdout.write(JSON.stringify({itemId,assetIds:plan.assetIds,clipIds:plan.clips.map(c=>c.id),duration:plan.duration,start:plan.rangeStart,end:plan.rangeEnd}));
  }finally{await svc.close();}
}else if(mode==='verify-preview'){
    const {verifyFrames}=await import('./native-work-preview-readback.mjs');
    process.stdout.write(JSON.stringify(await verifyFrames({report,ffmpegPath,kind})));
}else if(mode==='verify'){
  const w=720,h=720;
  const run=(exe,args,max)=>{const q=spawnSync(exe,args,{windowsHide:true,timeout:40000,maxBuffer:max});assert.equal(q.status,0,q.stderr?.toString());return q.stdout;};
  const decode=file=>{
    const probe=JSON.parse(run(ffprobePath,['-v','error','-count_frames','-show_entries','stream=codec_name,width,height,nb_read_frames,r_frame_rate,duration','-of','json',file],64000));assert.equal(probe.streams.length,footage?2:1);
    if(footage){const a=probe.streams.find(s=>s.codec_name==='aac');assert(a);assert(Math.abs(Number(a.duration)-.5)<.15);}
    const v=probe.streams.find(s=>s.codec_name==='h264');assert.equal(v.codec_name,'h264');assert.equal(v.width,w);assert.equal(v.height,h);assert.equal(v.r_frame_rate,'24/1');assert.equal(Number(v.nb_read_frames),12);assert(Math.abs(Number(v.duration)-.5)<.01);
    const raw=run(ffmpegPath,['-v','error','-i',file,'-map','0:v:0','-fps_mode','passthrough','-pix_fmt','rgb24','-f','rawvideo','pipe:1'],w*h*3*13);assert.equal(raw.length,12*w*h*3);return raw;
  };
  const file=path.join(report,'selected.mp4'),a=decode(path.join(report,'original-rendered','reference.mp4')),b=decode(file),stats=[];
  for(let frame=0;frame<12;frame++){
    const off=frame*w*h*3;let total=0,within=0;
    for(let i=off;i<off+w*h*3;i+=3){const d=Math.max(Math.abs(a[i]-b[i]),Math.abs(a[i+1]-b[i+1]),Math.abs(a[i+2]-b[i+2]));total+=d;if(d<=12)within++;}
    stats.push({frame,within:within/(w*h),mean:total/(w*h)});
  }
  assert(stats.every(f=>f.within>=.96 && f.mean<=4),'Image timeline differs: '+JSON.stringify(stats));
  let text;
  if(captions){
    const masks=[
      (r,g,b,y)=>y<470&&r>135&&g>135&&b>135&&Math.max(r,g,b)-Math.min(r,g,b)<25,
      (r,g,b)=>g>135&&g>r*1.5&&g>b*1.5,
      (r,g,b)=>b>135&&g>135&&Math.min(g,b)>r*1.7
    ];
    const mask=(raw,frame,test)=>{const hit=new Set();const off=frame*w*h*3;for(let i=0;i<w*h;i++){const p=off+i*3;if(test(raw[p],raw[p+1],raw[p+2],Math.floor(i/w)))hit.add(i);}return hit;};
    const measure=(left,right)=>{const bounds=s=>{let x0=w,y0=h,x1=-1,y1=-1;for(const p of s){const x=p%w,y=Math.floor(p/w);x0=Math.min(x0,x);y0=Math.min(y0,y);x1=Math.max(x1,x);y1=Math.max(y1,y);}return [x0,y0,x1,y1];};
      const overlap=(a,b)=>{let n=0;for(const p of a){const y=Math.floor(p/w),x=p%w;let found=false;for(let dy=-3;dy<=3&&!found;dy++)for(let dx=-3;dx<=3;dx++)if(dx*dx+dy*dy<=9&&b.has((y+dy)*w+x+dx)){found=true;break;}if(found)n++;}return n/a.size;};
      return {original:bounds(left),native:bounds(right),overlap:Math.min(overlap(left,right),overlap(right,left)),count:[left.size,right.size]};};
    text=masks.map(m=>measure(mask(a,6,m),mask(b,6,m)));
    assert(text.every(m=>m.count.every(n=>n>30)&&m.overlap>.79&&m.original.every((v,i)=>Math.abs(v-m.native[i])<=6)),'Source title/caption glyphs differed '+JSON.stringify(text));
    assert(text[2].native[3]<text[1].native[1],'Simultaneous captions must occupy separate rows');
    assert.equal(mask(b,0,masks[1]).size,0);assert.equal(mask(b,2,masks[2]).size,0);assert.equal(mask(b,11,masks[1]).size,0);
  }
  let sound;
  if(footage){
    const at=(f,x,y)=>b[(f*w*h+y*w+x)*3];
    assert(Math.abs(at(0,235,330)-at(8,235,330))>60,'Source video must move between distinct output frames');
    const samples=file=>run(ffmpegPath,['-v','error','-i',file,'-map','0:a:0','-vn','-ar','48000','-ac','1','-f','f32le','pipe:1'],48000*4);
    const strength=(raw,hz,time)=>{let re=0,im=0,n=1920;for(let i=0;i<n;i++){const s=raw.readFloatLE(4*(i+Math.round(time*48000)));const phase=i*2*Math.PI*hz/48000;re+=s*Math.cos(phase);im+=s*Math.sin(phase);}return 2*Math.hypot(re,im)/n;};
    const inspect=raw=>({camera:[.045,.235,.415].map(t=>strength(raw,440,t)),microphone:[.045,.235,.415].map(t=>strength(raw,880,t)),decodedFrames:raw.length/4});
    sound={original:inspect(samples(path.join(report,'original-rendered','reference.mp4'))),native:inspect(samples(file))};
    for(const result of Object.values(sound)){assert(result.camera.every(n=>n>.03),'Lost camera soundtrack '+JSON.stringify(sound));assert(result.microphone[1]>.07&&result.microphone[0]<.012&&result.microphone[2]<.012,'Audio track timing '+JSON.stringify(sound));}
    for(const key of ['camera','microphone']){for(let i=0;i<3;i++)assert(Math.abs(sound.original[key][i]-sound.native[key][i])<.035,'Original and native audio mix differ '+JSON.stringify(sound));}
  }
  const raw=await readFile(file);
  process.stdout.write(JSON.stringify({bytes:raw.length,sha256:sha(raw),width:w,height:h,fps:24,frames:12,sound,text,range:[3750,18750],minimumPixelsWithin12:Math.min(...stats.map(v=>v.within)),maximumMeanDifference:Math.max(...stats.map(v=>v.mean))}));
}else throw Error('Unknown saved video fixture mode');
