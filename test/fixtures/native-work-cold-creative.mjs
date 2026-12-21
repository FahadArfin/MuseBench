import assert from 'node:assert/strict';
import {mkdir,readdir,realpath,readFile} from 'node:fs/promises';
import {createHash,randomUUID} from 'node:crypto';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {slideLayout} from '../../src/shared/work-slides-schema.mjs';
import {createCaption,exportSubtitles} from '../../src/shared/work-caption-operations.mjs';
import {creativeWorkPreview,slideWorkPreview} from '../../src/compat/ordinary-creative-preview.mjs';
import {createWorkService} from '../../src/work/index.mjs';

const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const [directory,operation]=process.argv.slice(2),profile=await realpath(directory);
const parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);assert.match(parts[0],/^a2-[a-f0-9]{32}$/);assert.equal(parts[1],'cold-creative');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
const service=await createWorkService({dataDir,projectsDir,runtime});
const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
try{
 if(operation==='seed'){
  const rows=[];
  for(const kind of ['document','slides','image','design','motion','video']){
    const doc=createWorkDocument(kind,{title:'Original '+kind});
    let surface,node,caption;
    if(kind==='slides'){
      const slide=doc.data.slides[0];surface=slide;node=slide.nodes[0];
      node.text='Reviewed café 🧭\n'+'x'.repeat(4500);node.style.fontSize=37;slide.notes='Private speaker notes remain separate.';
      slide.nodes.push({...structuredClone(node),id:randomUUID(),locked:true,text:'Locked label'});
      slide.nodes.push({...structuredClone(node),id:randomUUID(),hidden:true,text:'Hidden content'});
      const second=slideLayout();second.nodes[0].text='Other slide';doc.data.slides.push(second);
    }else if(['design','image','motion'].includes(kind)){
      surface=(doc.data.artboards??doc.data.scenes)[0];
      node=slideLayout().nodes[0];node.text='Reviewed café 🧭\n'+'x'.repeat(4500);surface.nodes.push(node);
    }else if(kind==='video'){
      caption=createCaption({start:501,end:3555,text:'Original\ncaption 🧭',style:{position:'top'}});doc.data.captions.push(caption);
    }
    const {document}=await service.createDocument({kind,document:doc});
    rows.push({kind,id:doc.id,sha:sha(JSON.stringify(document)),text:kind==='document'?'':kind==='slides'?slideWorkPreview(document,0,'content').text:creativeWorkPreview(document).text,
      ...(surface?{surface:surface.id,node:node.id,before:node.text}:{}),
      ...(caption?{caption:caption.id}:{}),
      ...(kind==='slides'?{slide:doc.data.slides[0].id,object:doc.data.slides[0].nodes[0].id,locked:doc.data.slides[0].nodes[1].id,hidden:doc.data.slides[0].nodes[2].id,other:doc.data.slides[1].id}:{})});
  }
  process.stdout.write(JSON.stringify(rows));
 }else if(operation==='verify'){
  const items=service.getState().items;assert.equal(items.length,6);
  for(const item of items){
    const before=await service.readWorkDocument(item.id,{revision:0});
    const renamed=await service.readWorkDocument(item.id,{revision:1});
    const expected=structuredClone(before.document);
    expected.title='Renamed '+item.kind+' 🧭';expected.revision=1;expected.updatedAt=renamed.document.updatedAt;
    assert.deepEqual(renamed.document,expected);assert.equal(item.title,expected.title);
    if(['slides','design','image','motion'].includes(item.kind)){
      const edited=await service.readWorkDocument(item.id,{revision:2});
      assert.equal(edited.revision,2);
      if(item.kind!=='slides')assert.equal(edited.recovered,false);
      expected.revision=2;expected.updatedAt=edited.document.updatedAt;
      const surface=(expected.data.slides??expected.data.scenes??expected.data.artboards)[0];
      surface.nodes.find(n=>n.text?.startsWith('Reviewed café')).text='Final creative 界\nSecond line\t🧭';
      assert.deepEqual(edited.document,expected);
      if(item.kind==='slides'){
        const notes=await service.readWorkDocument(item.id);
        assert.equal(notes.revision,3);assert.equal(notes.recovered,false);
        expected.revision=3;expected.updatedAt=notes.document.updatedAt;surface.notes='Speaker\nnotes with tab\t界';
        assert.deepEqual(notes.document,expected);
      }
    }else if(item.kind==='video'){
      const edited=await service.readWorkDocument(item.id);
      assert.equal(edited.revision,2);assert.equal(edited.recovered,false);
      expected.revision=2;expected.updatedAt=edited.document.updatedAt;expected.data.captions[0].text='Caption line one\nSecond café';
      assert.deepEqual(edited.document,expected);
      const destination=path.dirname(dataDir),outputs=(await readdir(destination)).filter(name=>name.startsWith('MuseBench-export-'));
      assert.equal(outputs.length,2);
      for(const format of ['srt','vtt']){
        const name=outputs.find(name=>name.endsWith('.'+format));assert.match(name,/^MuseBench-export-[a-f0-9]{32}\.(srt|vtt)$/);
        const original=exportSubtitles(edited.document.data.captions,{timebase:edited.document.data.timebase,format});
        assert.deepEqual(await readFile(path.join(destination,name)),Buffer.from(original));
      }
    }else{assert.equal(item.documentRevision,1);}
    const folder=path.join(dataDir,'documents',sha(item.id));
    const head=JSON.parse(await readFile(path.join(folder,'revisions.json'),'utf8'));
    const file=await readFile(path.join(folder,'snapshots',head.history.at(-1).file));
    assert.deepEqual(await readFile(path.join(folder,'work-document.json')),file);
  }
  process.stdout.write(JSON.stringify({renamed:6,textEdited:4,notesEdited:1,captionEdited:1}));
 }else throw Error('Unrecognized fixture command.');
}finally{await service.close();}
