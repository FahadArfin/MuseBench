import assert from 'node:assert/strict';
import {realpath,readFile,writeFile,mkdir} from 'node:fs/promises';
import path from 'node:path';
import {createHash,randomUUID} from 'node:crypto';
import {PNG} from 'pngjs';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createWorkPresenter,renderProjectorHtml} from '../../electron/work-presenter.mjs';
const profile=await realpath(process.argv[2]),target=await realpath(process.env.CARGO_TARGET_DIR),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-presenter-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');await mkdir(projectsDir,{recursive:true});
const no=()=>{throw Error('Offline presenter source fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:no,send:no,decide:no};
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
 if(process.argv[3]==='verify'){
  const saved=JSON.parse(await readFile(path.join(report,'original.json'),'utf8'));const read=await service.readWorkDocument(saved.id);assert.equal(read.revision,0);assert.deepEqual(read.document,saved);process.stdout.write(JSON.stringify({originalColdReopen:true,revision:0}));
 }else{
  const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>{const png=PNG.sync.read(buffer);return{width:png.width,height:png.height,thumbnail:buffer};}});
  const doc=createWorkDocument('slides',{title:'Saved private presenter'});doc.data.width=720;doc.data.height=405;
  const raster=colour=>{const png=new PNG({width:2,height:2});for(let i=0;i<png.data.length;i+=4)Buffer.from(colour).copy(png.data,i);return PNG.sync.write(png);};
  const visibleBytes=raster([40,120,220,255]),hiddenBytes=raster([250,10,10,255]);
  const image=await store.importBytes({itemId:doc.id,buffer:visibleBytes,name:'Visible original.png',mediaType:'image/png'}),secret=await store.importBytes({itemId:doc.id,buffer:hiddenBytes,name:'Hidden original.png',mediaType:'image/png'});doc.assets=[image,secret];
  const node=(assetId,hidden=false)=>({id:randomUUID(),type:'image',assetId,x:10,y:20,width:200,height:200,rotation:0,opacity:1,locked:false,hidden});
  const slide=(name,notes,nodes=[],hidden=false)=>({id:randomUUID(),name,notes,nodes,hidden,background:'#ffffff'});
  const notes='PRIVATE SPEAKER NOTES — 第二行 🧭\n'.repeat(300);
  doc.data.slides=[slide('Opening',notes,[node(image.id),node(secret.id,true)]),slide('Hidden','PRIVATE HIDDEN NOTES',[node(secret.id)],true),slide('Next','PRIVATE NEXT NOTES',[{id:randomUUID(),type:'shape',shape:'rect',x:72,y:40.5,width:144,height:81,rotation:0,opacity:1,locked:false,hidden:false,style:{fill:'#f02040'}},{id:randomUUID(),type:'shape',shape:'rect',x:0,y:0,width:720,height:405,rotation:0,opacity:1,locked:false,hidden:true,style:{fill:'#00ff00'}}]),slide('Closing','')];
  const {itemId}=await service.createDocument({kind:'slides',document:doc});const saved=(await service.readWorkDocument(itemId)).document;await writeFile(path.join(report,'original.json'),JSON.stringify(saved));
  // Original controller oracle only: a recording window object never opens a display.
  let html='',closed=false;const openedAssets=[];
  class Window {webContents={setWindowOpenHandler(){},on(){}};on(){}getContentBounds(){return{width:1280,height:720};}isDestroyed(){return closed;}close(){closed=true;}async loadURL(value){html=decodeURIComponent(value.slice(value.indexOf(',')+1));}}
  const presenter=createWorkPresenter({BrowserWindow:Window,screen:{getAllDisplays:()=>[]},resolveAsset:async id=>{openedAssets.push(id);const a=saved.assets.find(a=>a.id===id);return{bytes:(await store.read({itemId,assetId:id,hash:a.hash})).buffer,mediaType:a.mediaType};}});
  const initial=await presenter.open({document:saved,index:1});assert.deepEqual(initial,{index:2,count:3});assert(!html.includes('PRIVATE'));assert.deepEqual(openedAssets,[image.id]);
  await assert.rejects(presenter.showSlide(1));await presenter.showSlide(0);assert(!html.includes('PRIVATE'));presenter.close();assert(closed);
  const projection=renderProjectorHtml({data:saved.data,index:0,assetUrls:new Map([[image.id,'data:image/png;base64,'+visibleBytes.toString('base64')]])});assert(!projection.includes('PRIVATE'));assert(!projection.includes(secret.id));
  process.stdout.write(JSON.stringify({itemId,initial,slideIds:saved.data.slides.map(s=>s.id),visibleAssetId:image.id,visibleAssetSha256:createHash('sha256').update(visibleBytes).digest('hex'),png:visibleBytes.toString('base64'),notes,sourceControllerOnly:true}));
 }
}finally{await service.close();}
