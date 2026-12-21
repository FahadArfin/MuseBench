import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {mkdir,realpath,readFile} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {applyDocumentOperation,paginateDocument} from '../../src/shared/work-document-blocks.mjs';
const [directory,mode]=process.argv.slice(2);
const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(directory),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'document-tools');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
const service=await createWorkService({dataDir,projectsDir,runtime});
const digest=value=>createHash('sha256').update(value).digest('hex');
try {
  if(mode==='seed'){
    const doc=createWorkDocument('document',{title:'Print document 界'});
    const para=doc.data.blocks[0];para.runs=[{text:'Unicode 🧭\n',bold:true},{text:'Field notes and figures. '.repeat(75),italic:true}];
    doc.data.page={width:390,height:320,marginLeft:35,marginRight:35,marginTop:35,marginBottom:35,header:'Private header',footer:'Private footer',pageNumbers:true};
    const heading={id:randomUUID(),type:'heading',level:2,runs:[{text:'Report heading'}]};
    const list={id:randomUUID(),type:'list',ordered:false,items:[{id:randomUUID(),runs:[{text:'First bullet'}]}]};
    const table={id:randomUUID(),type:'table',columns:['Source','Count'],rows:Array.from({length:22},(_,i)=>['Line '+(i+1),String(i*2)])};
    const chart={id:randomUUID(),type:'chart',chart:{type:'bar',labels:['A','B'],values:[1,2],title:'Plot'}};
    const br={id:randomUUID(),type:'pageBreak'};
    doc.data.blocks=[para,heading,list,table,chart,br];
    const {itemId}=await service.createDocument({kind:'document',document:doc});
    const read=(await service.readWorkDocument(itemId)).document;
    const pages=paginateDocument(read.data);assert(pages.length>3);
    process.stdout.write(JSON.stringify({itemId,para:para.id,heading:heading.id,list:list.id,table:table.id,chart:chart.id,br:br.id,data:read.data,pageHash:digest(JSON.stringify(pages)),pages:pages.length}));
  }else if(mode==='verify'){
    const [{id}]=service.getState().items;
    const folder=path.join(dataDir,'documents',digest(id)),head=JSON.parse(await readFile(path.join(folder,'revisions.json'),'utf8'));
    const original=(await service.readWorkDocument(id,{revision:0})).document;
    let prev=original,revision=0;
    const step=async build=>{
      const next=(await service.readWorkDocument(id,{revision:++revision})).document;
      const expected=applyDocumentOperation(prev.data,build(prev.data,next.data));
      assert.deepEqual(next.data,expected,'revision '+revision);
      assert.deepEqual({...next,data:prev.data,revision:prev.revision,updatedAt:prev.updatedAt},prev);
      const entry=head.history.find(h=>h.revision===revision);
      assert.equal(digest(await readFile(path.join(folder,'snapshots',entry.file))),entry.hash);
      prev=next;
    };
    const [para,h,l,t,c,br]=original.data.blocks;
    const replace=(id,edit)=>step((d,n)=>{const block=structuredClone(d.blocks.find(b=>b.id===id));edit(block,n.blocks.find(b=>b.id===id));return {type:'replaceBlock',blockId:id,block};});
    await replace(h.id,b=>b.level=4);
    await replace(l.id,b=>b.ordered=true);
    await replace(l.id,(b,n)=>b.items.push({id:n.items.at(-1).id,runs:[{text:'New item'}]}));
    await replace(t.id,b=>b.rows.push(b.columns.map(()=>'')));
    await replace(t.id,b=>{b.columns.push('Column '+(b.columns.length+1));b.rows=b.rows.map(r=>[...r,'']);});
    await replace(c.id,b=>b.chart.type='line');
    for(const type of ['paragraph','heading','list','table','chart','pageBreak']){
      await step((d,n)=>{
        const index=d.blocks.findIndex(b=>b.id===para.id)+1,actual=n.blocks[index];assert(!d.blocks.some(b=>b.id===actual.id));
        const shape=type==='paragraph'?{runs:[{text:''}]}:type==='heading'?{level:1,runs:[{text:'Heading'}]}:type==='list'?{ordered:false,items:[{id:actual.items[0].id,runs:[{text:'List item'}]}]}:type==='table'?{columns:['Column 1','Column 2'],rows:[['','']]}:type==='chart'?{chart:{type:'bar',labels:['First','Second','Third'],values:[20,45,30],title:'Chart'}}:{};
        return {type:'insertBlock',afterId:para.id,block:{id:actual.id,type,...shape}};
      });
    }
    await step(()=>({type:'deleteBlock',blockId:br.id}));
    assert.equal(head.head,revision);assert.equal((await service.readWorkDocument(id)).document.revision,revision);
    process.stdout.write(JSON.stringify({revision,pages:paginateDocument(prev.data).length}));
  }else throw Error('Unknown fixture action');
}finally{await service.close();}
