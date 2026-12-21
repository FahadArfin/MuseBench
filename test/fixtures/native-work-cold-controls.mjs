import assert from 'node:assert/strict';
import {randomUUID,createHash} from 'node:crypto';
import {mkdir,realpath,readFile} from 'node:fs/promises';
import path from 'node:path';
import {createRequire} from 'node:module';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {slideLayout} from '../../src/shared/work-slides-schema.mjs';
import {applySlideOperation} from '../../src/shared/work-slide-operations.mjs';
import {applyMotionOperation} from '../../src/shared/work-motion-operations.mjs';
import {editScene,reorderScene,resizeArtboard,alignScene,groupScene,duplicateSceneNodes,transformScene} from '../../src/shared/work-scene-operations.mjs';
import {createCaption,applyCaptionOperation,importSubtitles} from '../../src/shared/work-caption-operations.mjs';
import {frameTick,videoDuration} from '../../src/shared/work-video-operations.mjs';
const [directory,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);
const transform=mode==='seed-transform'||mode==='verify-transform';
const selection=mode==='seed-selection'||mode==='verify-selection';
const alignment=mode==='seed-alignment'||mode==='verify-alignment';
const layout=mode==='seed-layout'||mode==='verify-layout';
assert.equal(parts[1],transform?'cold-transform':selection?'cold-selection':alignment?'cold-alignment':layout?'cold-layout':'cold-controls');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
const service=await createWorkService({dataDir,projectsDir,runtime});
const required=transform?['image','design','slides']:selection||alignment?['image','design']:layout?['image','design','slides']:['image','design','motion','slides','video'];
const key=kind=>kind==='slides'?'slides':kind==='motion'?'scenes':'artboards';
const digest=b=>createHash('sha256').update(b).digest('hex');
try{
 if(mode==='seed'||mode==='seed-layout'||mode==='seed-alignment'||mode==='seed-selection'||mode==='seed-transform'){
  const rows=[];
  for(const kind of required){
   const doc=createWorkDocument(kind,{title:'Saved '+kind});
   let surface,target,other,c1,c2;
   if(kind==='video'){
    c1=createCaption({start:100,end:1500,text:'Earlier 界',style:{fontSize:52,position:'top'}});
    c2=createCaption({start:2200,end:9000,text:'Later 🧭',style:{color:'#995544'}});
    const others=Array.from({length:9},(_,i)=>createCaption({start:10000+i*1000,end:11000+i*1000,text:'Retained cue '+(i+1)}));
    doc.data.captions=[c1,...others,c2];
   }else{
    surface=doc.data[key(kind)][0];
    if(['design','image'].includes(kind)){
     const untouched=structuredClone(surface);untouched.id=randomUUID();untouched.nodes=slideLayout().nodes;
     doc.data.artboards.unshift(untouched);doc.data.activeArtboardId=surface.id;other=untouched.nodes[0].id;
    }else if(kind==='slides'){
     const second=slideLayout();second.notes='Separate private notes';doc.data.slides.push(second);other=second.nodes[0].id;
     if(transform){other=surface.nodes[0]?.id;surface=second;}
     surface.notes='Retain notes during structural editing';surface.background='#ABCDEF';
    }
    const a=slideLayout().nodes[0],b=slideLayout().nodes[0];a.locked=true;a.text='Locked text';b.text='Selected 🌐';
    target=b;surface.nodes=[a,b,{...b,id:randomUUID(),text:'Third',opacity:.75}];
    if(alignment||selection||transform)surface.nodes=Array.from({length:24},(_,i)=>({...b,id:randomUUID(),text:'Layer '+i,x:17+i*31,y:21+i*23,width:31+i*7,height:42+i*3,locked:i===0,hidden:i===22}));
   }
   if(selection||transform){
    const groupId=randomUUID();for(const n of surface.nodes)n.groupId=groupId;
    const {PNG}=createRequire(import.meta.url)('pngjs');const pic=new PNG({width:2,height:2});pic.data.fill(128);
    const {decodeNativeWorkRaster}=await import('../../src/compat/native-work-raster.mjs');
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:decodeNativeWorkRaster});
    const asset=await store.importBytes({itemId:doc.id,buffer:PNG.sync.write(pic),name:'Retained image.png',mediaType:'image/png'});
    doc.assets=[asset];const n=surface.nodes[22];delete n.text;
    Object.assign(n,{type:'image',assetId:asset.id,image:{flipX:true,fit:'contain'}});
   }
   const {itemId}=await service.createDocument({kind,document:doc});
   rows.push({otherSurface:transform&&kind==='slides'?doc.data.slides.find(s=>s.id!==surface.id).id:undefined,width:doc.data.width,height:doc.data.height,ids:alignment||selection||transform?surface.nodes.filter((_,i)=>i===0||i%2===0||i===23).map(n=>n.id):undefined,id:itemId,kind,surface:surface?.id,target:target?.id,other,c1:c1?.id,c2:c2?.id});
  }
  process.stdout.write(JSON.stringify(rows));
 }else if(mode==='verify'||mode==='verify-layout'||mode==='verify-alignment'||mode==='verify-selection'||mode==='verify-transform'){
  let revisions=0;
  for(const row of service.getState().items){
   const {id,kind}=row,first=(await service.readWorkDocument(id,{revision:0})).document;
   const folder=path.join(dataDir,'documents',digest(id)),pointer=JSON.parse(await readFile(path.join(folder,'revisions.json'),'utf8'));
   const baseline=await readFile(path.join(folder,'snapshots',pointer.history[0].file));
   assert.equal(digest(baseline),pointer.history[0].hash);
   let prev=first,rev=0;
   const step=async update=>{
    rev++;
    const stored=(await service.readWorkDocument(id,{revision:rev})).document;
    const expected=structuredClone(prev);update(expected.data,stored.data,expected);
    expected.updatedAt=stored.updatedAt;expected.revision=rev;assert.deepEqual(stored,expected,kind+' revision '+rev);
    const entry=pointer.history.find(e=>e.revision===rev),bytes=await readFile(path.join(folder,'snapshots',entry.file));
    assert.equal(digest(bytes),entry.hash);assert.equal(bytes.length,entry.bytes);
    prev=expected;revisions++;
   };
   if(transform){
    const source=kind==='slides'?first.data.slides[1]:first.data.artboards.find(b=>b.id===first.data.activeArtboardId);
    const ids=source.nodes.filter((_,i)=>i===0||i%2===0||i===23).map(n=>n.id);
    for(const patch of [{dx:7.5,dy:-13.25},{scaleX:1.25,scaleY:.75},{rotation:90},{dx:-3.25,dy:8,scaleX:.9,scaleY:1.1,rotation:-30}]){
     await step(d=>{const b=d[key(kind)].find(b=>b.id===source.id);b.nodes=transformScene(b.nodes,ids,patch);});
    }
    if(kind==='slides')await step(d=>{const b=d.slides.find(b=>b.id===source.id);b.nodes=b.nodes.filter(n=>!ids.includes(n.id)||n.locked);});
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets')});
    for(const a of prev.assets){const {buffer}=await store.read({itemId:id,assetId:a.id,hash:a.hash});assert.equal(digest(buffer),a.hash);assert.equal(buffer.length,a.bytes);}
   }else if(selection){
    const source=first.data.artboards.find(b=>b.id===first.data.activeArtboardId);
    const ids=source.nodes.filter((_,i)=>i===0||i%2===0||i===23).map(n=>n.id);
    const active=d=>d.artboards.find(b=>b.id===source.id);
    let lastGroup;
    const group=async()=>step((d,next)=>{
     const gid=active(next).nodes.find(n=>ids.includes(n.id)&&!n.locked).groupId;
     assert.match(gid,/^[a-f0-9-]{36}$/);assert.notEqual(gid,lastGroup);assert(!d.artboards.flatMap(b=>b.nodes).some(n=>n.id===gid||n.groupId===gid));
     lastGroup=gid;active(d).nodes=groupScene(active(d).nodes,ids,gid);
    });
    await group();
    await step((d,next)=>{
     const b=active(d),copies=active(next).nodes.slice(b.nodes.length),fresh=copies.map(n=>n.id);
     assert.equal(fresh.length,ids.length);assert.equal(new Set(fresh).size,fresh.length);
     const originalIds=d.artboards.flatMap(b=>b.nodes.map(n=>n.id));assert(fresh.every(id=>!originalIds.includes(id)));
     b.nodes=duplicateSceneNodes(b.nodes,ids,()=>fresh.shift());assert.equal(fresh.length,0);
    });
    await step(d=>{active(d).nodes=groupScene(active(d).nodes,ids);});
    await group();
    await step(d=>{active(d).nodes=active(d).nodes.filter(n=>!ids.includes(n.id)||n.locked);});
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets')});
    for(const a of prev.assets){const {buffer}=await store.read({itemId:id,assetId:a.id,hash:a.hash});assert.equal(digest(buffer),a.hash);assert.equal(buffer.length,a.bytes);}
   }else if(alignment){
    const source=first.data.artboards.find(b=>b.id===first.data.activeArtboardId);
    const ids=source.nodes.filter((_,i)=>i===0||i%2===0||i===23).map(n=>n.id);
    for(const mode of ['left','left','right','center','top','middle','bottom','distribute-x','distribute-y']){
     await step(d=>{const b=d.artboards.find(b=>b.id===source.id);b.nodes=alignScene(b.nodes,ids,mode);});
    }
   }else if(layout){
    const keyName=key(kind),original=first.data[keyName].find(s=>s.id===first.data.activeArtboardId)??first.data[keyName][0];
    const node=original.nodes[1],geometry={x:14.25,y:-33.5,width:501,height:150.75,rotation:22.5,opacity:.8};
    await step(d=>{
      const surface=d[keyName].find(s=>s.id===original.id);
      surface.nodes=kind==='slides'?surface.nodes.map(n=>n.id===node.id?{...n,...geometry}:n):editScene(surface.nodes,[node.id],geometry);
    });
    if(kind!=='slides'){
      const active=d=>d.artboards.find(b=>b.id===d.activeArtboardId);
      await step((d,next)=>{
        const board=active(d),saved=active(next),copy=structuredClone(board);copy.id=saved.id;copy.name+=' variation';
        assert(!d.artboards.some(b=>b.id===copy.id));
        for(const[i,n]of copy.nodes.entries()){assert.notEqual(n.id,saved.nodes[i].id);n.id=saved.nodes[i].id;delete n.groupId;}
        d.artboards.push(copy);d.activeArtboardId=copy.id;
      });
      await step(d=>{d.artboards=d.artboards.map(b=>b.id===d.activeArtboardId?resizeArtboard(b,320,240):b);});
      await step(d=>{active(d).name='Cover variation';});
      await step(d=>{active(d).background='#127ba4';});
      await step(d=>{active(d).safeArea=12.5;});
      await step(d=>{d.artboards=d.artboards.map(b=>b.id===d.activeArtboardId?resizeArtboard(b,794,1123):b);});
      await step(d=>{active(d).background='transparent';});
      await step((d,next)=>{const b=active(d),id=next.activeArtboardId;assert(!d.artboards.some(b=>b.id===id));
        d.artboards.push({id,name:'Artboard '+(d.artboards.length+1),width:b.width,height:b.height,background:b.background,nodes:[]});d.activeArtboardId=id;});
      await step(d=>{d.activeArtboardId=original.id;});
      await step(d=>{d.artboards=d.artboards.filter(b=>b.id!==original.id);d.activeArtboardId=d.artboards[0].id;});
    }
   }else if(kind==='video'){
    const one=first.data.captions[0],two=first.data.captions.at(-1);let added,split;
    const seek=(d,t)=>Math.min(videoDuration(d),frameTick(d,t));
    for(const [key,value] of Object.entries({fontSize:8.25,safeArea:.21,position:'center',color:'#00aaFF',background:'#00112280'})){
     await step(d=>{d.captions=applyCaptionOperation(d.captions,{type:'update',id:one.id,patch:{style:{[key]:value}}});});
    }
    await step((d,s)=>{added=s.captions.at(-1).id;const tick=seek(d,400);d.captions=applyCaptionOperation(d.captions,{type:'add',caption:createCaption({id:added,start:tick,end:tick+d.timebase*2})});});
    await step((d,s)=>{split=s.captions[1].id;assert(![one.id,two.id,added].includes(split));d.captions=applyCaptionOperation(d.captions,{type:'split',id:one.id,tick:seek(d,800),newId:split});});
    await step(d=>{d.captions=applyCaptionOperation(d.captions,{type:'update',id:two.id,patch:{start:300}});});
    await step(d=>{d.captions=applyCaptionOperation(d.captions,{type:'update',id:two.id,patch:{end:6500}});});
    await step(d=>{d.captions=applyCaptionOperation(d.captions,{type:'merge',ids:[two.id,one.id]});});
    await step(d=>{d.captions=applyCaptionOperation(d.captions,{type:'delete',id:added});});
    for(const input of ['1\r\n00:00:00,250 --> 00:00:02,500\r\nFirst Ω\r\nsecond line','WEBVTT\n\n00:00:01.500 --> 00:00:03.750\nمرحبا']){
     await step(d=>{d.captions=importSubtitles(input,{timebase:d.timebase});});
    }
   }else{
    const boards=first.data[key(kind)],surface=boards.find(s=>s.id===first.data.activeArtboardId)??boards[0];
    const sid=surface.id,tid=surface.nodes[1].id;
    if(['image','design'].includes(kind)){
     for(const [prop,value] of [['hidden',true],['hidden',false],['locked',true],['locked',false]]){
      await step(d=>{d.artboards.find(s=>s.id===sid).nodes.find(n=>n.id===tid)[prop]=value;});
     }
     for(const direction of ['up','down'])await step(d=>{const b=d.artboards.find(s=>s.id===sid);b.nodes=reorderScene(b.nodes,tid,direction);});
     await step(d=>{const b=d.artboards.find(s=>s.id===sid);b.nodes=b.nodes.filter(n=>n.id!==tid||n.locked);});
    }else if(kind==='motion'){
     await step((d,_,doc)=>{doc.data=applyMotionOperation(d,{type:'replaceNodes',sceneId:sid,nodes:d.scenes[0].nodes.filter(n=>n.id!==tid||n.locked)});});
    }else{
     const slide=async op=>step((d,_,doc)=>{doc.data=applySlideOperation(d,{slideId:sid,...op});});
     await slide({type:'replaceNodes',nodes:surface.nodes.filter(n=>n.id!==tid)});
     await slide({type:'setSlideHidden',hidden:true});await slide({type:'setSlideHidden',hidden:false});
     // Original duplicate/layout factories allocate fresh IDs. Capture those new identifiers
     // only, then compare every other source property and verify that all IDs are distinct.
     const factory=async op=>step((d,s,doc)=>{
      doc.data=applySlideOperation(d,{slideId:sid,...op});
      const at=op.type==='duplicateSlide'?1:doc.data.slides.length-1;
      const generated=doc.data.slides[at],saved=s.slides[at];generated.id=saved.id;
      generated.nodes.forEach((n,i)=>n.id=saved.nodes[i].id);
      const ids=doc.data.slides.flatMap(x=>[x.id,...x.nodes.map(n=>n.id)]);
      assert.equal(new Set(ids).size,ids.length);
     });
     await factory({type:'duplicateSlide'});
     await slide({type:'moveSlide',index:1});await slide({type:'moveSlide',index:0});
     for(const layout of ['title','content','section','blank'])await factory({type:'addSlide',layout});
     await slide({type:'deleteSlide'});
    }
   }
   const head=await service.readWorkDocument(id);assert.equal(head.recovered,false);assert.deepEqual(head.document,prev);
   assert.equal(head.revision,rev);assert.equal(pointer.head,rev);assert.equal(row.documentRevision,rev);
   assert.deepEqual(await readFile(path.join(folder,'snapshots',pointer.history[0].file)),baseline);
  }
  process.stdout.write(JSON.stringify({formats:required.length,revisions}));
 }else throw Error('Unknown fixture operation.');
}finally{await service.close();}
