import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {mkdir,realpath,readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkAssetStore} from '../../src/work/assets.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {applyDocumentOperation,renderRunsHtml} from '../../src/shared/work-document-blocks.mjs';

const [directory,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'document-fields');
const dataDir=path.join(profile,'source-data','work');
const projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(dataDir,{recursive:true});await mkdir(projectsDir,{recursive:true});
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
const service=await createWorkService({dataDir,projectsDir,runtime});
const digest=value=>createHash('sha256').update(value).digest('hex');
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aM1sAAAAASUVORK5CYII=','base64');
const store=createWorkAssetStore({rootDir:path.join(dataDir,'studio','assets'),decodeImage:async({buffer})=>{
  assert.deepEqual(buffer,png);return {width:1,height:1,thumbnail:png};
}});
try {
  if(mode==='seed'){
    const doc=createWorkDocument('document',{title:'Editable fields'});
    const asset=await store.importBytes({itemId:doc.id,buffer:png,name:'pixel.png',mediaType:'image/png'});
    doc.assets=[asset];
    const para=doc.data.blocks[0];
    para.runs=[{text:'Untouched 👩🏽‍💻',underline:false},{text:'A🧭',bold:true,italic:true}];
    doc.data.blocks=[
      para,
      {id:randomUUID(),type:'heading',level:2,runs:[]},
      {id:randomUUID(),type:'list',ordered:true,items:[{id:randomUUID(),runs:[{text:'Unrelated item'}]},{id:randomUUID(),runs:[{text:'First run '},{text:'selected',code:true}]}]},
      {id:randomUUID(),type:'table',columns:['A','B','C'],rows:Array.from({length:10},(_,i)=>['Row '+i,'Second','Third'])},
      {id:randomUUID(),type:'chart',chart:{type:'bar',labels:['One','Two'],values:[0.125,3]}},
      {id:randomUUID(),type:'image',assetId:asset.id,width:32,height:32,alt:'Old description'},
    ];
    const {itemId}=await service.createDocument({kind:'document',document:doc});
    process.stdout.write(JSON.stringify({itemId}));
  }else if(mode==='verify'){
    const [{id}]=service.getState().items;
    const folder=path.join(dataDir,'documents',digest(id)),head=JSON.parse(await readFile(path.join(folder,'revisions.json'),'utf8'));
    let before=(await service.readWorkDocument(id,{revision:0})).document;
    const [p,h,l,t,c,img]=before.data.blocks;
    const edits=[
      [p.id,b=>{b.runs[1]={text:'Edited 🧭\nline',italic:true,underline:true,code:true};}],
      [h.id,b=>{b.runs=[{text:'Heading 界',bold:true}];}],
      [l.id,b=>{b.items[1].runs[1].text='第二';}],
      [t.id,b=>{b.columns[2]='Third heading';}],
      [t.id,b=>{b.rows[9][1]='Reviewed 🧭';}],
      [c.id,b=>{b.chart.title='Net change';}],
      [c.id,b=>{b.chart.labels[1]='Updated label';}],
      [c.id,b=>{b.chart.values[0]=-9.25;}],
      [img.id,b=>{b.alt='One-pixel sample';}],
      [l.id,b=>{b.source={label:'Original reference'};}],
      [l.id,b=>{b.source={label:'Original reference',url:'https://example.invalid/local-reference'};}],
      [l.id,b=>{b.source={label:'Original reference'};}],
    ];
    for(const [offset,[idToChange,change]] of edits.entries()){
      const revision=offset+1;
      const block=structuredClone(before.data.blocks.find(b=>b.id===idToChange));change(block);
      const expected=applyDocumentOperation(before.data,{type:'replaceBlock',blockId:idToChange,block});
      const current=(await service.readWorkDocument(id,{revision})).document;
      assert.deepEqual(current.data,expected,'revision '+revision);
      assert.deepEqual({...current,data:before.data,revision:before.revision,updatedAt:before.updatedAt},before);
      const entry=head.history.find(h=>h.revision===revision);
      assert.equal(digest(await readFile(path.join(folder,'snapshots',entry.file))),entry.hash);
      before=current;
    }
    const asset=before.assets[0],actual=await store.read({itemId:id,assetId:asset.id,hash:asset.hash});
    assert.deepEqual(actual.buffer,png);
    const runs=(await service.readWorkDocument(id)).document.data.blocks[0].runs;
    const html=renderRunsHtml(runs);
    for(const tag of ['<em>','<u>','<code>'])assert(html.includes(tag));
    assert.equal(head.head,edits.length);
    process.stdout.write(JSON.stringify({revisions:edits.length,asset:digest(actual.buffer)}));
  }else throw Error('Unknown fixture mode');
} finally {await service.close();}
