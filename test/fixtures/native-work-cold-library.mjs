// Open and close only the existing checkout-bound Windows test profile.
import {mkdir,realpath} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkService} from '../../src/work/index.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createStudioSession} from '../../src/shared/work-studio-session.mjs';
import {openOrdinaryWorkReader} from '../../src/compat/ordinary-work-reader.mjs';
import assert from 'node:assert/strict';

const base=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const profile=await realpath(process.argv[2]),relative=path.relative(base,profile).split(path.sep);
if(relative.length!==2||!/^a2-[a-f0-9]{32}$/.test(relative[0])||relative[1]!=='cold-work')throw Error('Expected a newly created native test profile.');
const dataDir=path.join(profile,'source-data'),newProjectsDir=path.join(profile,'new-projects');
const workspaces=path.join(newProjectsDir,'musebench-native-workspaces');await mkdir(workspaces,{recursive:true});
const unavailable=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:unavailable,send:unavailable,decide:unavailable};
const service=await createWorkService({dataDir:path.join(dataDir,'work'),projectsDir:workspaces,runtime});
if(process.argv[3]==='verify-studio-history'){
 try {
  const [id,...args]=process.argv.slice(4);
  assert.match(id,/^[a-f0-9-]{36}$/);
  assert.equal(args.length,5);
  const original=(await service.readWorkDocument(id,{revision:0})).document;
  let revision=0;
  const session=createStudioSession({itemId:id,document:original,commit:async request=>{
   assert.equal(request.expectedRevision,revision);
   const document=structuredClone(session.snapshot().document);
   document.revision=++revision;
   return {document};
  }});
  for(const [index,number] of args.entries()){
   assert.match(number,/^[0-9]+$/);
   if(index===0 || index===4){
    const next=structuredClone(session.snapshot().document);
    next.data.blocks[0].runs[0].text=index===0?'Revised text':'A different edit';
    session.change(next,'Edit paragraph');
   } else if(index===2) session.redo();
   else session.undo();
   await session.flush();
   const native=await service.readWorkDocument(id,{revision:Number(number)});
   assert.equal(native.revision, Number(number));
   if(index===args.length-1) assert.equal(native.recovered,false);
   const expected=session.snapshot().document;
   for(const key of ['data','title','assets']) assert.deepEqual(native.document[key],expected[key]);
  }
  assert.equal(session.snapshot().canRedo,false);
  process.stdout.write(JSON.stringify({compared:args.length}));
 }finally{await service.close();}
}else if(process.argv[3]==='read-saved'){
 const [id,rev,expected]=process.argv.slice(4);if(!/^[a-f0-9-]{36}$/.test(id)||!/^\d+$/.test(rev)||expected.length>4000)throw Error('Invalid fixture readback.');
 try{
  const before=await service.readWorkDocument(id,{revision:0}),after=await service.readWorkDocument(id,{revision:Number(rev)});
  assert.equal(before.revision,0);assert.equal(after.recovered,false);
  assert.equal(before.document.data.blocks[0].runs[0].text,'Persisted café 🧭');assert.equal(after.document.data.blocks[0].runs[0].text,expected);
  before.document.revision=after.document.revision;before.document.updatedAt=after.document.updatedAt;before.document.data.blocks[0].runs[0].text=expected;
  assert.deepEqual(after.document,before.document);
  const row=service.getState().items.find(r=>r.id===id);assert.equal(row.documentRevision,after.revision);assert.equal(row.updatedAt,after.document.updatedAt);
  process.stdout.write(JSON.stringify({revision:after.revision,text:expected,historyIntact:true}));
 }finally{await service.close();}
}else {
const document=createWorkDocument('document',{title:'Saved café document'});document.data.blocks[0].runs=[{text:'Persisted café 🧭',bold:true}];
document.data.blocks.push({id:'section-one',type:'heading',level:1,runs:[{text:'x'.repeat(49950)+'🧭'+'界'.repeat(40)}]});
try{await service.createDocument({kind:'document',document});}finally{await service.close();}
const reader=await openOrdinaryWorkReader({generation:'cold-work',dataDir,newProjectsDir,assertCurrent:async()=>{},authorizeProject:async p=>p});
try{
 const listed=await reader.read('work.library.read',{pageSize:50}),row=listed.items.find(r=>r.id===document.id);
 const first=await reader.open(row.id,listed.revision,row.documentRevision),last=await reader.open(row.id,listed.revision,row.documentRevision,first.nextCursor);
 process.stdout.write(JSON.stringify({row,first:first.text,last:last.text,editable:first.editableParagraphs}));
}finally{await reader.close();}
}
