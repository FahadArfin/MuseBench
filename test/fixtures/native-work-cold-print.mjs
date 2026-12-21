import assert from 'node:assert/strict';
import path from 'node:path';
import {readFile,writeFile,realpath,mkdir,stat} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import {createRequire} from 'node:module';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {buildDocx,prepareDocumentPdf} from '../../electron/work-docx-export.mjs';
const req=createRequire(import.meta.url);
const [dir,mode]=process.argv.slice(2);
const target=await realpath(process.env.CARGO_TARGET_DIR),profile=await realpath(dir),parts=path.relative(target,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^work-print-[a-f0-9]{32}$/);assert.equal(parts[1],'profile');
const report=path.dirname(profile),dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNYI+oIAAJzAQMIe05zAAAAAElFTkSuQmCC','base64');
const digest=data=>createHash('sha256').update(data).digest('hex');
if(mode==='seed'){
  await mkdir(projectsDir,{recursive:true});
  const offline=()=>{throw Error('Offline fixture');};
  const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
  const svc=await createWorkService({dataDir,projectsDir,runtime});
  try{
    const document=createWorkDocument('document',{title:'Original print & Office'});
    const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>{assert.deepEqual(buffer,png);return {width:1,height:1,thumbnail:buffer};}});
    const image=await store.importBytes({itemId:document.id,buffer:png,name:'pixel.png',mediaType:'image/png'});
    const id=()=>randomUUID();
    document.assets=[image];document.data.page.header='Independent header';document.data.page.footer='Independent footer';
    document.data.blocks=[
      {id:id(),type:'heading',level:2,runs:[{text:'First page'}]},
      {id:id(),type:'paragraph',runs:[{text:'Bold & italic',bold:true,italic:true},{text:'\nunderlined code',underline:true,code:true}],source:{label:'Original source',url:'https://example.invalid/reference'}},
      {id:id(),type:'list',ordered:true,items:[{id:id(),runs:[{text:'Numbered item'}]}]},
      {id:id(),type:'table',columns:['Name','Value'],rows:[['One','23.5']]},
      {id:id(),type:'chart',chart:{type:'bar',labels:['Low <','High &'],values:[-24.125,42.2],title:'Bar graph'}},
      {id:id(),type:'image',width:28,height:28,assetId:image.id,alt:'Original diagram'},
      {id:id(),type:'pageBreak'},
      {id:id(),type:'heading',level:3,runs:[{text:'Second page'}]},
      {id:id(),type:'chart',chart:{type:'line',labels:['A','B','C'],values:[0.01,2,4.0125],title:'Line graph'}},
    ];
    const {itemId}=await svc.createDocument({kind:'document',document});
    const current=(await svc.readWorkDocument(itemId)).document;
    const resolveAsset=async assetId=>({bytes:(await store.read({itemId,assetId,hash:image.hash})).buffer,mediaType:'image/png'});
    const pdf=await prepareDocumentPdf({document:current,resolveAsset});
    const word=await buildDocx({document:current,resolveAsset});
    await writeFile(path.join(report,'original.docx'),word.bytes);
    process.stdout.write(JSON.stringify({itemId,html:digest(pdf.html),pages:(pdf.html.match(/<section class="page">/g)??[]).length,asset:image.hash}));
  }finally{await svc.close();}
}else if(mode==='verify'){
  const JSZip=req('jszip'),{DOMParser}=req('@xmldom/xmldom');
  const pdfjs=await import('pdfjs-dist/legacy/build/pdf.mjs');
  for(const [filename,count] of [['selected.pdf',2],['range.pdf',1]]){
    const bytes=await readFile(path.join(report,filename));
    const loading=pdfjs.getDocument({data:new Uint8Array(bytes),useSystemFonts:true,verbosity:0});
    const pdf=await loading.promise;
    try{
      assert.equal(pdf.numPages,count);
      const seen=[];let images=0;
      for(let n=1;n<=pdf.numPages;n++){
        const p=await pdf.getPage(n),box=p.view;
        assert(Math.abs((box[2]-box[0])-595.28)<2);assert(Math.abs((box[3]-box[1])-841.89)<2);
        seen.push((await p.getTextContent()).items.map(t=>t.str).join(' '));
        const ops=await p.getOperatorList();images+=ops.fnArray.filter(v=>[pdfjs.OPS.paintImageXObject,pdfjs.OPS.paintInlineImageXObject,pdfjs.OPS.paintImageMaskXObject,pdfjs.OPS.paintSolidColorImageMask].includes(v)).length;
      }
      assert(seen.at(-1).includes('Second page'));assert(seen.at(-1).includes('Line graph'));
      assert(seen.every(s=>s.includes('Independent header')&&s.includes('Independent footer')));
      if(count===2){assert(seen[0].includes('Original source'));assert(seen[0].includes('Bar graph'));assert(!seen[0].includes('Second page'));assert(images>0);}
      else assert(!seen[0].includes('First page'));
    }finally{await loading.destroy();}
  }
  const W='http://schemas.openxmlformats.org/wordprocessingml/2006/main',WP='http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing';
  async function readWord(filename){
    const archive=await JSZip.loadAsync(await readFile(path.join(report,filename)),{checkCRC32:true});
    const xml=async name=>new DOMParser().parseFromString(await archive.file(name).async('string'),'application/xml');
    const doc=await xml('word/document.xml'),header=await xml('word/header1.xml'),footer=await xml('word/footer1.xml');
    const nodes=(node,ns,tag)=>Array.from(node.getElementsByTagNameNS(ns,tag));
    const text=(node,tag)=>nodes(node,W,tag).map(t=>t.textContent);
    const runs=nodes(doc,W,'r').filter(n=>text(n,'t').length).map(r=>({t:text(r,'t'),bold:!!nodes(r,W,'b').length,italic:!!nodes(r,W,'i').length,underline:!!nodes(r,W,'u').length,font:nodes(r,W,'rFonts')[0]?.getAttributeNS(W,'ascii')??null}));
    const sizes=nodes(doc,W,'pgSz')[0];
    const media=Object.values(archive.files).filter(f=>!f.dir&&f.name.startsWith('word/media/'));
    return {runs,styles:nodes(doc,W,'pStyle').map(n=>n.getAttributeNS(W,'val')),image:nodes(doc,WP,'docPr').map(v=>[v.getAttribute('descr'),v.getAttribute('title')]),extents:nodes(doc,WP,'extent').map(n=>[n.getAttribute('cx'),n.getAttribute('cy')]),asset:await Promise.all(media.map(async f=>digest(await f.async('nodebuffer')))),cols:nodes(doc,W,'tbl').map(t=>text(t,'t')),header:text(header,'t'),footer:text(footer,'instrText'),paper:['w','h'].map(k=>sizes.getAttributeNS(W,k)),stylesheet:digest(await archive.file('word/styles.xml').async('nodebuffer'))};
  }
  const native=await readWord('selected.docx'),original=await readWord('original.docx');assert.deepEqual(native,original);
  assert.equal(native.asset[0],digest(png));
  process.stdout.write(JSON.stringify({fullPdfPages:2,rangePdfPages:1,fileBytes:(await stat(path.join(report,'selected.pdf'))).size,wordBytes:(await stat(path.join(report,'selected.docx'))).size,wordRuns:native.runs.length,tables:native.cols.length,asset:native.asset[0]}));
}else throw Error('Unknown fixture operation');
