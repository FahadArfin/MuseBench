import assert from 'node:assert/strict';
import path from 'node:path';
import {readFile,writeFile,realpath,mkdir} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import {createRequire} from 'node:module';
import {spawnSync} from 'node:child_process';
import {copyFile} from 'node:fs/promises';
import {renderDesignPdfHtml,exportFontCss,createWorkDesignExporter} from '../../electron/work-design-export.mjs';
import {pageIndexes} from '../../electron/work-studio.mjs';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {buildWorkPptx} from '../../electron/work-pptx-export.mjs';
import {importPptx} from '../../src/work/import-pptx.mjs';
import {readOfficeArchive} from '../../src/work/ooxml-import.mjs';

const req=createRequire(import.meta.url);
const [dir,mode]=process.argv.slice(-3);
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(dir),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNYI+oIAAJzAQMIe05zAAAAAElFTkSuQmCC','base64');
const digest=b=>createHash('sha256').update(b).digest('hex');
const pdfJobs=[{name:'slides.pdf',range:'',settings:{}},{name:'last-slide.pdf',range:'3,2-3',settings:{width:480,height:256}}];
function visual(document,range){
  const data=document.data,slides=pageIndexes(range,data.slides.length).map(i=>data.slides[i]).filter(s=>!s.hidden);
  return {...document,kind:'design',data:{artboards:slides.map(s=>({id:s.id,name:s.name,background:s.background,width:data.width,height:data.height,nodes:s.nodes}))}};
}
if(mode==='seed'){
  await mkdir(projectsDir,{recursive:true});
  const offline=()=>{throw Error('Offline fixture');};
  const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
  const svc=await createWorkService({dataDir,projectsDir,runtime});
  try{
    const doc=createWorkDocument('slides',{title:'Presentation & review'});
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>{assert.deepEqual(buffer,png);return {width:1,height:1,thumbnail:buffer};}});
    const image=await store.importBytes({itemId:doc.id,buffer:png,name:'diagram.png',mediaType:'image/png'});
    const node=(type,properties)=>({id:randomUUID(),type,x:24.25,y:33,width:128.5,height:69,rotation:21.5,opacity:0.72,locked:false,hidden:false,...properties});
    const slide=(name,notes,nodes)=>({id:randomUUID(),name,notes,background:'#DDEEFF',nodes});
    doc.assets=[image];doc.data.width=720;doc.data.height=405;
    doc.data.slides=[
      slide('Main slide','Visible notes\nSecond line',[
        node('text',{text:'Start & render\n第二行',style:{fontFamily:'Courier New',fontSize:18.25,fontWeight:'bold',fontStyle:'italic',textAlign:'right',color:'#772211'}}),
        node('shape',{shape:'ellipse',groupId:'cluster',style:{fill:'#AB2011',stroke:'#115599',strokeWidth:1.5}}),
        node('table',{table:{columns:['Name','Value'],rows:[['A',32.125],['B','Bound']]} ,style:{fontFamily:'Arial',fontSize:13,color:'#681139'}}),
        node('chart',{chart:{type:'bar',title:'@@CATEGORIES@@',labels:['North & West','=editable'],values:[-24.5,13]}}),
        node('image',{assetId:image.id}),
        node('text',{hidden:true,text:'Omitted object'}),
        node('shape',{shape:'line',style:{fill:'transparent',stroke:'transparent',strokeWidth:0}}),
      ]),
      {...slide('Hidden slide','Hidden speaker notes',[
        node('image',{assetId:image.id}),node('text',{text:'Hidden slide content'}),
        node('chart',{chart:{type:'line',labels:['One','Two','Three'],values:[1.25,-0.125,14]}}),
      ]),hidden:true},
      slide('Closing','',[]),
    ];
    const {itemId}=await svc.createDocument({kind:'slides',document:doc});
    const current=(await svc.readWorkDocument(itemId)).document;
    const pptx=await buildWorkPptx({document:current,resolveAsset:async assetId=>({bytes:(await store.read({itemId,assetId,hash:image.hash})).buffer,mediaType:'image/png'})});
    await writeFile(path.join(report,'original.pptx'),pptx.bytes);
    const ranged={...current,data:{...current.data,slides:pageIndexes('3,2-3',current.data.slides.length).map(i=>current.data.slides[i])}};
    const subset=await buildWorkPptx({document:ranged,resolveAsset:async assetId=>({bytes:(await store.read({itemId,assetId,hash:image.hash})).buffer,mediaType:'image/png'})});
    await writeFile(path.join(report,'original-range.pptx'),subset.bytes);
    await writeFile(path.join(report,'original-slide-input.json'),JSON.stringify(current));
    const html={};
    for(const {name,range,settings} of pdfJobs){
      const boards=visual(current,range).data.artboards;
      const fontCss=await exportFontCss({nodes:boards.flatMap(s=>s.nodes)});
      html[name]=digest(renderDesignPdfHtml(boards,{fontCss,settings,resolveAsset:()=>'data:image/png;base64,'+png.toString('base64'),resolveAssetDimensions:()=>({width:1,height:1})}));
    }
    const entry=path.join(report,'original-slide-main.cjs');
    await writeFile(entry,"const {app}=require('electron');app.on('window-all-closed',()=>{});app.whenReady().then(()=>import("+JSON.stringify(import.meta.url)+")).catch(e=>{console.error(e);app.exit(1)});",{flag:'wx'});
    const env={...process.env};delete env.ELECTRON_RUN_AS_NODE;
    const child=spawnSync(req('electron'),['--user-data-dir='+path.join(report,'original-electron-profile'),'--disable-error-dialogs','--disable-background-networking','--disable-component-update',entry,profile,'render','slides'],{env,timeout:120000,windowsHide:true,encoding:'utf8'});
    assert.equal(child.status,0,child.stderr?.slice(-1800)??String(child.error));
    process.stdout.write(JSON.stringify({itemId,warnings:pptx.warnings,rangeWarnings:subset.warnings,html}));
  }finally{await svc.close();}
}else if(mode==='render'){
  const {app,BrowserWindow}=req('electron');
  assert.equal(path.resolve(app.getPath('userData')),path.resolve(report,'original-electron-profile'));
  const doc=JSON.parse(await readFile(path.join(report,'original-slide-input.json'),'utf8'));
  const rig=createWorkDesignExporter({BrowserWindow});const dest=path.join(report,'original-rendered');await mkdir(dest);
  try{
    for(const {name,range,settings} of pdfJobs){
      await rig.export({document:visual(doc,range),format:'pdf',settings,filePath:path.join(dest,name),resolveAsset:async()=>png});
      await copyFile(path.join(dest,name),path.join(report,'original-'+name));
    }
  }finally{rig.close();app.quit();}
}else if(mode==='verify'){
  const JSZip=req('jszip'),{DOMParser}=req('@xmldom/xmldom');
  const W='http://schemas.openxmlformats.org/drawingml/2006/main',P='http://schemas.openxmlformats.org/presentationml/2006/main',C='http://schemas.openxmlformats.org/drawingml/2006/chart',S='http://schemas.openxmlformats.org/spreadsheetml/2006/main';
  const el=(n,ns,t)=>Array.from(n.getElementsByTagNameNS(ns,t));
  const xml=async (zip,part)=>new DOMParser().parseFromString(await zip.file(part).async('string'),'application/xml');
  async function inspect(name){
    const bytes=await readFile(path.join(report,name));await readOfficeArchive(bytes,'pptx');
    const {document,assetPayloads}=await importPptx({bytes,name:'Independent.pptx'});
    const object=n=>{const {id,assetId,...fields}=n;return {...fields,...(assetId?{media:document.assets.find(a=>a.id===assetId).hash}:{})};};
    const structure=document.data.slides.map(({id,nodes,...s})=>({...s,nodes:nodes.map(object)}));
    const zip=await JSZip.loadAsync(bytes,{checkCRC32:true}),archiveNames=Object.keys(zip.files);
    const traits=[];
    for(let i=1;i<=document.data.slides.length;i++){
      const s=await xml(zip,'ppt/slides/slide'+i+'.xml');
      const objectTree=el(s,P,'spTree')[0];
      const objects=Array.from(objectTree.childNodes).filter(o=>['sp','pic','graphicFrame'].includes(o.localName));
      traits.push(objects.map(o=>{
        const run=el(o,W,'rPr')[0];
        const fill=el(run??o,W,'srgbClr')[0];
        return {
          type:o.localName,
          name:el(o,P,'cNvPr')[0].getAttribute('name'),
          alpha:el(o,W,'alphaModFix')[0]?.getAttribute('amt')??el(fill??o,W,'alpha')[0]?.getAttribute('val')??null,
          style:run?[run.getAttribute('sz'),run.getAttribute('b'),run.getAttribute('i'),el(run,W,'latin')[0]?.getAttribute('typeface')??null]:null,
          fill:fill?.getAttribute('val')??null,
        };
      }));
    }
    const charts=[];
    for(const part of archiveNames.filter(n=>/^ppt\/charts\/chart\d+\.xml$/.test(n)).sort()){
      const chart=await xml(zip,part),series=el(chart,C,'ser')[0],values=el(series,C,'val')[0],cat=el(series,C,'cat')[0];
      const labels=el(cat,C,'pt').map(v=>el(v,C,'v')[0].textContent);
      const numbers=el(values,C,'pt').map(v=>Number(el(v,C,'v')[0].textContent));
      const bookRel=await xml(zip,part.replace('charts/','charts/_rels/')+'.rels');
      const wbPath=Array.from(bookRel.documentElement.childNodes).find(v=>v.nodeType===1).getAttribute('Target');
      const wb=await JSZip.loadAsync(await zip.file(path.posix.join(path.posix.dirname(part),wbPath)).async('nodebuffer'),{checkCRC32:true});
      const sheet=await xml(wb,'xl/worksheets/sheet1.xml');
      const strings=wb.file('xl/sharedStrings.xml')?el(await xml(wb,'xl/sharedStrings.xml'),S,'si').map(v=>v.textContent):[];
      const [header,...rows]=el(sheet,S,'row').map(r=>el(r,S,'c').slice(0,2).map(c=>{const v=el(c,S,'v')[0]?.textContent;return c.getAttribute('t')==='s'?strings[Number(v)]:c.getAttribute('t')==='inlineStr'?el(c,S,'t')[0].textContent:Number(v);}));
      assert.equal(header[0],'');
      assert.deepEqual(rows,labels.map((l,i)=>[l,numbers[i]]));charts.push({header,labels,numbers});
    }
    return {width:document.data.width,height:document.data.height,structure,traits,charts,media:[...new Set(assetPayloads.filter(p=>p.asset.mediaType==='image/png').map(p=>digest(p.bytes)))]};
  }
  const original=await inspect('original.pptx'),native=await inspect('selected.pptx');
  assert.deepEqual(native,original);assert.equal(native.structure[1].hidden,true);assert(native.structure[1].notes.includes('Hidden speaker notes'));
  assert(!JSON.stringify(native.structure).includes('Omitted object'));assert.equal(native.charts.length,2);assert.deepEqual(native.media,[digest(png)]);
  const range=await inspect('range.pptx');assert.deepEqual(range,await inspect('original-range.pptx'));assert.equal(range.structure.length,2);assert(range.structure[0].hidden);assert.equal(range.charts.length,1);
  const pdfjs=await import('pdfjs-dist/legacy/build/pdf.mjs');
  async function pdf(name){const loading=pdfjs.getDocument({data:new Uint8Array(await readFile(path.join(report,name))),useSystemFonts:true,verbosity:0});try{
    const doc=await loading.promise,items=[];
    for(let n=1;n<=doc.numPages;n++){const p=await doc.getPage(n),ops=await p.getOperatorList(),t=await p.getTextContent();items.push({size:p.view.slice(2),text:t.items.map(i=>i.str).filter(Boolean).join(''),images:ops.fnArray.filter(v=>[pdfjs.OPS.paintImageXObject,pdfjs.OPS.paintInlineImageXObject].includes(v)).length});}
    return items;
  }finally{await loading.destroy();}}
  const printed={};for(const {name} of pdfJobs){
    const pages=await pdf(name),ref=await pdf('original-'+name);
    assert.equal(pages.length,name==='slides.pdf'?2:1);
    for(const [i,p] of pages.entries()){
      const expected=name==='slides.pdf'?[540,303.75]:[360,192];
      assert(p.size.every((v,k)=>Math.abs(v-expected[k])<1&&Math.abs(v-ref[i].size[k])<1));
      assert.equal(p.text,ref[i].text);assert.equal(p.images,ref[i].images);assert(!p.text.includes('Hidden slide content'));
    }
    printed[name]=pages;
  }
  const bytes=await readFile(path.join(report,'selected.pptx'));assert.deepEqual(bytes,await readFile(path.join(report,'workspace.pptx')));
  process.stdout.write(JSON.stringify({slides:native.structure.length,visibleObjects:native.traits.map(a=>a.length),charts:native.charts.length,hiddenSlides:1,editableChartWorkbooks:2,rangeSlideCount:range.structure.length,visualPdfs:printed,media:digest(png),bytes:bytes.length,sha256:digest(bytes)}));
}else throw Error('Unknown fixture mode');
