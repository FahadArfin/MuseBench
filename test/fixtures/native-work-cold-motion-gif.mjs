import assert from 'node:assert/strict';
import path from 'node:path';
import {realpath,readFile,writeFile,mkdir,copyFile} from 'node:fs/promises';
import {randomUUID,createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {spawnSync} from 'node:child_process';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {renderWorkMotion,compileMotionExportPlan,renderMotionFrameHtml} from '../../electron/work-motion-export.mjs';
import {discoverWorkMediaCapabilities} from '../../electron/work-media-worker.mjs';

const [directory,mode,kind]=process.argv.slice(-3);assert(['motion','motion-preview'].includes(kind));
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(directory),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
const req=createRequire(import.meta.url);
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const settings={width:192,height:128,fps:12};
const tools=path.resolve(process.env.MUSEBENCH_WORK_PRINT_PACKAGE,'runtime','media');
const ffmpegPath=path.join(tools,'ffmpeg.exe'),ffprobePath=path.join(tools,'ffprobe.exe');
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNYI+oIAAJzAQMIe05zAAAAAElFTkSuQmCC','base64');
if(mode==='seed'){
  await mkdir(projectsDir,{recursive:true});
  const offline=()=>{throw Error('Offline fixture');};
  const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
  const svc=await createWorkService({dataDir,projectsDir,runtime});
  try{
    const doc=createWorkDocument('motion',{title:'Motion across saved scenes'});
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>({width:1,height:1,thumbnail:buffer})});
    const image=await store.importBytes({itemId:doc.id,buffer:png,name:'Saved tile.png',mediaType:'image/png'});doc.assets=[image];
    const node=(type,x,y,w,h,rest)=>({id:randomUUID(),type,x,y,width:w,height:h,opacity:1,rotation:0,locked:false,hidden:false,...rest});
    const rect=node('shape',8,8,40,32,{shape:'rect',style:{fill:'#0FA979'}});
    const scene=(name,startTicks,durationTicks,background,nodes,tracks=[])=>({id:randomUUID(),name,startTicks,durationTicks,background,nodes,tracks});
    const track={id:randomUUID(),nodeId:rect.id,property:'x',keyframes:[{id:randomUUID(),tick:0,value:8,easing:'linear'},{id:randomUUID(),tick:500,value:80,easing:'linear'}]};
    doc.data={...doc.data,width:192,height:128,durationTicks:1000,scenes:[scene('Opening',0,500,'#102940',[rect,node('image',80,60,22,22,{assetId:image.id})],[track]),scene('Closing',750,250,'#F2C43C',[node('shape',16,16,80,54,{shape:'ellipse',style:{fill:'#1B437E'}})])]};
    const {itemId}=await svc.createDocument({kind:'motion',document:doc});
    const saved=(await svc.readWorkDocument(itemId)).document;
    const plan=compileMotionExportPlan(saved,{format:'gif',...settings});
    await writeFile(path.join(report,'original-motion.json'),JSON.stringify(saved));
    const frames=plan.times.map(t=>sha(renderMotionFrameHtml(plan.document.data,t,()=>'data:image/png;base64,'+png.toString('base64'),{...settings,resolveAssetDimensions:()=>({width:1,height:1})})));
    const entry=path.join(report,'original-motion-main.cjs'),env={...process.env};delete env.ELECTRON_RUN_AS_NODE;
    await writeFile(entry,"const {app}=require('electron');app.on('window-all-closed',()=>{});app.whenReady().then(()=>import("+JSON.stringify(import.meta.url)+")).catch(e=>{console.error(e);app.exit(1)});",{flag:'wx'});
    const child=spawnSync(req('electron'),['--user-data-dir='+path.join(report,'original-electron-profile'),'--disable-error-dialogs','--disable-component-update','--disable-background-networking',entry,profile,'render',kind],{env,windowsHide:true,timeout:120000,encoding:'utf8'});
    assert.equal(child.status,0,child.stderr?.slice(-1800)??String(child.error));
    process.stdout.write(JSON.stringify({itemId,frames}));
  }finally{await svc.close();}
}else if(mode==='render'){
  const {app,BrowserWindow}=req('electron');assert.equal(path.resolve(app.getPath('userData')),path.resolve(report,'original-electron-profile'));
  const caps=await discoverWorkMediaCapabilities({ffmpegPath,ffprobePath});assert(caps.gif&&caps.mp4);
  const doc=JSON.parse(await readFile(path.join(report,'original-motion.json'),'utf8')),dest=path.join(report,'original-rendered');await mkdir(dest);
  const file=path.join(dest,'reference.gif');
  try{const result=await renderWorkMotion({document:doc,resolveAsset:async()=>({bytes:png}),destinationPath:file,format:'gif',settings,capabilities:caps,BrowserWindow});
    assert.equal(result.frameCount,12);await copyFile(file,path.join(report,'original.gif'));
    if(kind!=='motion-preview'){
    const reference=path.join(dest,'reference.mp4');
    const movie=await renderWorkMotion({document:doc,resolveAsset:async()=>({bytes:png}),destinationPath:reference,format:'mp4',settings,capabilities:caps,BrowserWindow});
    assert.equal(movie.frameCount,12);await copyFile(reference,path.join(report,'original.mp4'));}
  }finally{app.quit();}
}else if(mode==='verify-preview'){
    const {verifyFrames}=await import('./native-work-preview-readback.mjs');
    process.stdout.write(JSON.stringify(await verifyFrames({report,ffmpegPath,kind})));
}else if(mode==='verify'){
  const {width:w,height:h,fps}=settings;
  function run(exe,args,maxBuffer){const r=spawnSync(exe,args,{windowsHide:true,timeout:20000,maxBuffer});assert.equal(r.status,0,r.stderr?.toString());return r.stdout;}
  function decoded(name){
    const file=path.join(report,name);
    const inspected=JSON.parse(run(ffprobePath,['-v','error','-select_streams','v:0','-show_streams','-show_frames','-show_entries','stream=codec_name,width,height:frame=duration_time,pkt_duration_time','-of','json',file],128000));
    assert.equal(inspected.streams[0].codec_name,name.endsWith('.gif')?'gif':'h264');assert.equal(inspected.streams[0].width,w);assert.equal(inspected.streams[0].height,h);
    const delays=inspected.frames.map(f=>Number(f.duration_time??f.pkt_duration_time));assert.equal(delays.length,12);assert(delays.every(d=>d>0&&Math.abs(d-1/fps)<=.011));
    const raw=run(ffmpegPath,['-v','error','-i',file,'-fps_mode','passthrough','-pix_fmt','rgba','-f','rawvideo','pipe:1'],w*h*4*13);
    assert.equal(raw.length,w*h*4*12);return {raw,delays};
  }
  const native=decoded('selected.gif'),original=decoded('original.gif');const metrics=[];
  for(let n=0;n<12;n++){
    let count=0,mean=0;const start=n*w*h*4;
    for(let i=start;i<start+w*h*4;i+=4){
      const diff=Math.max(...[0,1,2,3].map(k=>Math.abs(native.raw[i+k]-original.raw[i+k])));mean+=diff;if(diff<=8)count++;
    }
    const same=count/(w*h);mean/=w*h;assert(same>=.99&&mean<2,'Motion frame '+n+' differs: '+JSON.stringify({same,mean}));metrics.push({same,mean});
    const position=(x,y)=>Array.from(native.raw.subarray(start+(y*w+x)*4,start+(y*w+x)*4+3));
    const close=(value,color)=>value.every((v,i)=>Math.abs(v-color[i])<=5);
    assert(close(position(2,2),n<6?[16,41,64]:n<9?[0,0,0]:[242,196,60]));
    if(n<6)assert(close(position(15+12*n,21),[15,169,121]));
    if(n>=9)assert(close(position(54,43),[27,67,126]));
  }
  const mp4=decoded('selected.mp4'),reference=decoded('original.mp4');const videoMetrics=[];
  for(let n=0;n<12;n++){
    let sum=0,within=0;const begin=n*w*h*4;
    for(let i=begin;i<begin+w*h*4;i+=4){const difference=Math.max(...[0,1,2].map(c=>Math.abs(reference.raw[i+c]-mp4.raw[i+c])));sum+=difference;if(difference<=12)within++;}
    const p=within/(w*h),mean=sum/(w*h);assert(p>=.975&&mean<4,'H.264 frame '+n+' differs from original: '+[p,mean]);videoMetrics.push({p,mean});
    const at=(x,y)=>[...mp4.raw.subarray(begin+(y*w+x)*4,begin+(y*w+x)*4+3)];
    const near=(a,b)=>a.every((v,i)=>Math.abs(v-b[i])<=8);assert(near(at(2,2),n<6?[16,41,64]:n<9?[0,0,0]:[242,196,60]));
    if(n<6)assert(near(at(15+12*n,21),[15,169,121]));
    if(n>=9)assert(near(at(54,43),[27,67,126]));
  }
  const encoded=await readFile(path.join(report,'selected.mp4'));const video={codec:'h264',frames:12,bytes:encoded.length,sha256:sha(encoded),minimumPixelsWithin12:Math.min(...videoMetrics.map(v=>v.p)),maxMeanDifference:Math.max(...videoMetrics.map(v=>v.mean))};
  const gif=await readFile(path.join(report,'selected.gif'));
  process.stdout.write(JSON.stringify({video,bytes:gif.length,sha256:sha(gif),sourceFrames:12,frameCount:12,width:w,height:h,fps,delays:native.delays,minimumPixelsWithin8:Math.min(...metrics.map(v=>v.same)),maxMeanChannelDifference:Math.max(...metrics.map(v=>v.mean))}));
}else throw Error('Unknown motion fixture mode');
