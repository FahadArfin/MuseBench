import assert from 'node:assert/strict';
import path from 'node:path';
import {realpath,readFile,writeFile,mkdir,copyFile} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import {createRequire} from 'node:module';
import {spawnSync} from 'node:child_process';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createWorkDesignExporter,designExportSettings,exportFontCss,renderSceneHtml,designPdfSurfaces,renderDesignPdfHtml} from '../../electron/work-design-export.mjs';

const req=createRequire(import.meta.url);
const [dir,mode,kind]=process.argv.slice(-3);
assert(['design','image'].includes(kind));
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(dir),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
const digest=value=>createHash('sha256').update(value).digest('hex');
const formats=kind==='design'?['png','jpeg','webp']:['png'];
const inputFile=path.join(report,'original-artboard-input.json');
function outputs(document){
  const [other,active]=document.data.artboards;
  const base=formats.map(format=>({name:format==='jpeg'?'workspace.jpeg':'selected.'+format,format,settings:{artboardId:active.id,...(format==='jpeg'?{background:'#ffffff',quality:.9}:format==='webp'?{quality:.9}:{})}}));
  if(kind==='design')base.push({name:'resized.png',format:'png',settings:{artboardId:other.id,width:112,height:80,transparent:true}},
    {name:'selected.pdf',format:'pdf',settings:{artboardId:active.id,dpi:144}},
    ...['all.pdf','range.pdf'].map(name=>({name,format:'pdf',settings:{dpi:192,bleed:3,margin:9,cropMarks:true,...(name==='range.pdf'?{range:'2'}:{})}})));
  return base;
}
if(mode==='seed'){
  const {PNG}=req('pngjs');
  const tile=new PNG({width:8,height:8});
  for(let y=0;y<8;y++)for(let x=0;x<8;x++)Buffer.from(x<4?[30,160,160,255]:[195,59,44,255]).copy(tile.data,(y*8+x)*4);
  const png=PNG.sync.write(tile);
  await mkdir(projectsDir,{recursive:true});
  const offline=()=>{throw Error('Offline fixture');};
  const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
  const svc=await createWorkService({dataDir,projectsDir,runtime});
  try{
    const doc=createWorkDocument(kind,{title:'Export active artboard'});
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>{assert.deepEqual(buffer,png);return{width:8,height:8,thumbnail:buffer};}});
    const image=await store.importBytes({itemId:doc.id,buffer:png,name:'diagram.png',mediaType:'image/png'});
    const node=(type,x,y,width,height,other={})=>({id:randomUUID(),type,x,y,width,height,rotation:0,opacity:1,locked:false,hidden:false,...other});
    const board={id:randomUUID(),name:'Export this board',width:320,height:224,background:'transparent',nodes:[
      node('shape',8,8,64,44,{shape:'rect',style:{fill:'#003CBA'}}),
      node('shape',80,8,56,48,{shape:'ellipse',opacity:0.5,style:{fill:'#E84531'}}),
      node('image',148,8,64,48,{assetId:image.id,image:{crop:{x:0.5,y:0,width:0.5,height:1},flipX:true,fit:'cover',mask:'rounded',brightness:0,contrast:1,saturation:1}}),
      node('text',8,62,150,30,{text:'Art & img',style:{fontFamily:'Inter',fontWeight:700,fontSize:18,color:'#203048'}}),
      node('chart',176,62,132,64,{chart:{type:'line',title:'Line',labels:['A','B'],values:[-1,3]}}),
      node('table',8,114,140,80,{table:{columns:['Item','Price'],rows:[['A',12.5]]}}),
      node('chart',174,134,80,74,{chart:{type:'bar',labels:['Q1','Q2'],values:[10,20]}}),
      node('shape',270,145,32,34,{rotation:18,shape:'line',style:{stroke:'#674B12',strokeWidth:2}}),
      node('shape',0,0,320,224,{hidden:true,shape:'rect',style:{fill:'#FF00FF'}}),
    ]};
    doc.assets=[image];doc.data.artboards=[{...board,id:randomUUID(),name:'Other board',width:160,height:96,background:'#FF00FF',nodes:[node('shape',16,8,64,40,{shape:'rect',style:{fill:'#224477'}})]},board];doc.data.activeArtboardId=board.id;
    const {itemId}=await svc.createDocument({kind,document:doc});
    const current=(await svc.readWorkDocument(itemId)).document;
    const managed=(await store.read({itemId,assetId:image.id,hash:image.hash})).buffer;
    assert.deepEqual(Buffer.from(managed),png);
    await writeFile(inputFile,JSON.stringify({document:current,png:png.toString('base64')}));
    const html={};
    for(const {name,format,settings} of outputs(current)){
      const boards=format==='pdf'?designPdfSurfaces(current,settings):[current.data.artboards.find(v=>v.id===settings.artboardId)];
      const options={resolveAsset:()=>'data:image/png;base64,'+png.toString('base64'),resolveAssetDimensions:()=>({width:8,height:8}),fontCss:await exportFontCss({nodes:boards.flatMap(b=>b.nodes)})};
      html[name]=digest(format==='pdf'?renderDesignPdfHtml(boards,{...options,settings}):renderSceneHtml(boards[0],{...options,settings:designExportSettings(boards[0],format,settings)}));
    }
    const env={...process.env};delete env.ELECTRON_RUN_AS_NODE;
    // Electron waits for its main module to finish before emitting ready. A synchronous
    // entrypoint defers the fixture's ESM imports, whose own setup performs async file I/O.
    const entry=path.join(report,'original-artboard-main.cjs');
    await writeFile(entry,"const {app}=require('electron');app.on('window-all-closed',()=>{});app.whenReady().then(()=>import("+JSON.stringify(import.meta.url)+")).catch(e=>{console.error(e);app.exit(1)});",{flag:'wx'});
    const child=spawnSync(req('electron'),['--user-data-dir='+path.join(report,'original-electron-profile'),'--disable-error-dialogs','--disable-background-networking','--disable-component-update',entry,profile,'render',kind],{env,timeout:120000,windowsHide:true,encoding:'utf8'});
    assert.equal(child.status,0,child.stderr?.slice(-1800)??String(child.error));
    process.stdout.write(JSON.stringify({itemId,html,otherBoard:current.data.artboards[0].id}));
  }finally{await svc.close();}
}else if(mode==='render'){
  const {app,BrowserWindow}=req('electron');
  assert.equal(path.resolve(app.getPath('userData')),path.resolve(report,'original-electron-profile'));
  const {document,png}=JSON.parse(await readFile(inputFile,'utf8'));const bytes=Buffer.from(png,'base64');
  app.on('window-all-closed',()=>{});
  await app.whenReady();
  const rig=createWorkDesignExporter({BrowserWindow});
  // The Rust fixture retains the reviewed parent. The original service publishes
  // into its own unheld directory and the independent reader gets an exact copy.
  const output=path.join(report,'original-rendered');await mkdir(output,{recursive:true});
  try{
    const jobs=outputs(document);
    if(process.env.MUSEBENCH_WORK_COMPARE_ORIGINAL==='1'){
      const unadjusted=structuredClone(document);
      for(const board of unadjusted.data.artboards){
        for(const node of board.nodes)if(node.type==='image')delete node.image;
      }
      jobs.push({...jobs[0],name:'unadjusted.png',document:unadjusted});
    }
    for(const {name,format,settings,document:source=document} of jobs){
      for(let attempt=0;;attempt++){
        try{
          await rig.export({document:source,format,filePath:path.join(output,name),settings,resolveAsset:async()=>bytes});
          await copyFile(path.join(output,name),path.join(report,'original-'+name));
          break;
        }catch(error){
          if(error.code!=='EBUSY'||attempt===3)throw error;
          await new Promise(resolve=>setTimeout(resolve,200*(attempt+1)));
        }
      }
    }
  }finally{rig.close();app.quit();}
}else if(mode==='verify'){
  const {createCanvas,loadImage}=req('@napi-rs/canvas');
  const decoded=async file=>{const image=await loadImage(await readFile(path.join(report,file)));assert.deepEqual([image.width,image.height],[320,224]);const c=createCanvas(320,224),g=c.getContext('2d');g.drawImage(image,0,0);return g.getImageData(0,0,320,224).data;};
  const results={};
  const checks=formats.map(f=>[f,f==='jpeg'?'workspace.jpeg':'selected.'+f]);
  if(process.env.MUSEBENCH_WORK_COMPARE_ORIGINAL==='1')checks.push(['png','unadjusted.png']);
  for(const [f,file] of checks){
    const a=await decoded('original-'+file),b=await decoded(file);
    const pixel=(v,x,y)=>Array.from(v.subarray(4*(y*320+x),4*(y*320+x)+4));
    for(const [x,y] of [[2,2],[24,28],[108,32],[178,36],[290,215]]){
      const old=pixel(a,x,y),actual=pixel(b,x,y);
      const painted=(p,c)=>c===3?p[3]:Math.round(p[c]*p[3]/255);
      assert(old.every((_,c)=>Math.abs(painted(old,c)-painted(actual,c))<=(f==='png'?1:5)),'Unexpected '+f+' artboard pixel at '+[x,y]+': '+old+' / '+actual);
    }
    assert.equal(pixel(b,2,2)[3],f==='jpeg'?255:0);
    const pixels=320*224;
    function painted(v){
      const frame=new Uint8Array(v.length);
      for(let i=0;i<v.length;i+=4){
        for(let c=0;c<3;c++)frame[i+c]=Math.round(255+(v[i+c]-255)*v[i+3]/255);
        frame[i+3]=v[i+3];
      }
      return frame;
    }
    function delta(x,xi,y,yi){
      let d=0;for(let c=0;c<4;c++)d=Math.max(d,Math.abs(x[xi*4+c]-y[yi*4+c]));
      return d;
    }
    function edges(v){
      const result=new Uint8Array(pixels);
      for(let y=1;y<223;y++)for(let x=1;x<319;x++){
        const i=y*320+x;result[i]=[i-320,i+320,i-1,i+1].some(j=>delta(v,i,v,j)>20)?1:0;
      }
      return result;
    }
    function near(mask,i){return [-321,-320,-319,-1,0,1,319,320,321].some(j=>mask[i+j]);}
    const old=painted(a),raster=painted(b),aEdge=edges(old),bEdge=edges(raster);
    let sum=0,within=0,flat=0,flatWithin=0,edgeCount=0,matchedEdges=0;
    for(let i=0;i<pixels;i++){
      const d=delta(old,i,raster,i);sum+=d;if(d<=8)within++;
      if(!near(aEdge,i)){flat++;if(d<=8)flatWithin++;}
      if(aEdge[i]){edgeCount++;if(near(bEdge,i))matchedEdges++;}
      if(bEdge[i]){edgeCount++;if(near(aEdge,i))matchedEdges++;}
    }
    // Independent Chromium builds can quantize alpha differently at text and curve edges.
    // Check flat paint separately and require edges in either image to have a neighbor
    // in the other, so missing, moved or differently shaped objects still fail.
    const measured={pixels,within8:within,meanMaxDelta:sum/pixels,flatWithin8:flatWithin/flat,edgeAgreement:matchedEdges/edgeCount};
    assert(sum/pixels<2.5&&flatWithin/flat>=.995&&matchedEdges/edgeCount>=.995,'Rendered artboard differs: '+JSON.stringify({f,...measured}));
    const bytes=await readFile(path.join(report,file));results[file==='unadjusted.png'?'unadjusted':f]={bytes:bytes.length,sha256:digest(bytes),...measured};
  }
  if(kind==='design'){
    const resized=await loadImage(await readFile(path.join(report,'resized.png'))),originalResized=await loadImage(await readFile(path.join(report,'original-resized.png')));
    assert.deepEqual([resized.width,resized.height],[112,80]);
    const plane=i=>{const cx=createCanvas(112,80).getContext('2d');cx.drawImage(i,0,0);return cx.getImageData(0,0,112,80).data;};
    const pixels=plane(resized),expected=plane(originalResized);
    assert.equal(pixels[3],0);assert.deepEqual(Array.from(pixels.slice((20*112+25)*4,(20*112+25)*4+4)),[34,68,119,255]);
    assert(pixels.every((v,i)=>Math.abs(v-expected[i])<=1));results.resized={width:112,height:80,sha256:digest(await readFile(path.join(report,'resized.png')))};
    const pdfjs=await import('pdfjs-dist/legacy/build/pdf.mjs');
    const media=async name=>{const bytes=await readFile(path.join(report,name));const loading=pdfjs.getDocument({data:new Uint8Array(bytes),useSystemFonts:true,verbosity:0});try{const pdf=await loading.promise,rows=[];for(let i=1;i<=pdf.numPages;i++){const p=await pdf.getPage(i),t=await p.getTextContent(),ops=await p.getOperatorList();rows.push({view:p.view,text:t.items.map(v=>v.str).filter(Boolean),images:ops.fnArray.filter(v=>[pdfjs.OPS.paintImageXObject,pdfjs.OPS.paintInlineImageXObject].includes(v)).length});}return rows;}finally{await loading.destroy();}};
    for(const name of ['selected.pdf','all.pdf','range.pdf']){
      const actual=await media(name),original=await media('original-'+name);
      assert.equal(actual.length,name==='all.pdf'?2:1);assert.equal(actual.length,original.length);
      for(let i=0;i<actual.length;i++){const a=actual[i],b=original[i];assert.deepEqual(a.text,b.text);assert(!a.text.join('').includes('Wim12345@'));assert.equal(a.images,b.images);assert(a.view.every((v,k)=>Math.abs(v-b.view[k])<=0.8),'Original page dimensions: '+JSON.stringify({a,b}));}
      assert(actual.at(-1).text.join('').includes('Art & img'));assert(actual.at(-1).images>0);
      const dims=name==='selected.pdf'?[[160,112]]:name==='all.pdf'?[[69,45],[129,93]]:[[129,93]];
      actual.forEach((v,i)=>assert(v.view.slice(2).every((x,n)=>Math.abs(x-dims[i][n])<1),'Physical size mismatch'));
      results[name]={pages:actual.map(p=>p.view.slice(2)),images:actual.map(p=>p.images),sha256:digest(await readFile(path.join(report,name)))};
    }
  }
  process.stdout.write(JSON.stringify({kind,results}));
}else throw Error('Unknown artboard fixture mode');
