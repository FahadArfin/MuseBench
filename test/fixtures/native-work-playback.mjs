import assert from 'node:assert/strict';
import {realpath,readFile,writeFile,mkdir} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import path from 'node:path';
import {PNG} from 'pngjs';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createVideoClip} from '../../src/shared/work-video-operations.mjs';
const profile=await realpath(process.argv[2]),root=await realpath(process.env.CARGO_TARGET_DIR),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-playback-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');await mkdir(projectsDir,{recursive:true});
const no=()=>{throw Error('Offline playback fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:no,send:no,decide:no};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
 if(process.argv[3]==='verify'){
  const source=JSON.parse(await readFile(path.join(report,'original.json'),'utf8'));const read=await service.readWorkDocument(source.id);assert.equal(read.revision,0);assert.deepEqual(read.document,source);process.stdout.write(JSON.stringify({originalColdReopen:true,revision:0}));
 }else{
  const movie=await readFile(new URL('./rust-work-golden/assets/timeline-fixture.mp4',import.meta.url));
  const image=new PNG({width:16,height:16});for(let i=0;i<image.data.length;i+=4)Buffer.from([250,20,40,255]).copy(image.data,i);const png=PNG.sync.write(image);
  const assets=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),probeMedia:async({filePath})=>{assert.deepEqual(await readFile(filePath),movie);return{decodable:true,duration:1,width:96,height:64};},decodeImage:async({buffer})=>{const p=PNG.sync.read(buffer);return{width:p.width,height:p.height,thumbnail:buffer};}});
  const doc=createWorkDocument('video',{title:'Sequential source playback'});doc.data.width=96;doc.data.height=64;
  const camera=await assets.importBytes({itemId:doc.id,buffer:movie,name:'Silent original.mp4',mediaType:'video/mp4'}),overlay=await assets.importBytes({itemId:doc.id,buffer:png,name:'Overlay.png',mediaType:'image/png'});doc.assets=[camera,overlay];
  const base=doc.data.tracks[0];doc.data.tracks=[{...base,clips:[createVideoClip({kind:'video',assetId:camera.id,duration:30000,audio:{muted:true}})]},{...base,id:'overlay',clips:[createVideoClip({kind:'image',assetId:overlay.id,start:6000,duration:12000,transform:{scale:.4,x:12,y:0}})]},{...base,id:'muted',muted:true,clips:[createVideoClip({kind:'video',assetId:camera.id,duration:30000})]}];
  const {itemId}=await service.createDocument({kind:'video',document:doc});const saved=(await service.readWorkDocument(itemId)).document;await writeFile(path.join(report,'original.json'),JSON.stringify(saved));process.stdout.write(JSON.stringify({itemId,sourceMovieSha256:createHash('sha256').update(movie).digest('hex')}));
 }
}finally{await service.close();}
