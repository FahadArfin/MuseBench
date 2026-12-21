import assert from 'node:assert/strict';
import {mkdir,readFile,realpath} from 'node:fs/promises';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {createHash} from 'node:crypto';
import {DatabaseSync} from 'node:sqlite';
import {DEFAULT_WORKFLOWS} from '../../src/shared/workflows.mjs';
import {createWorkDocument} from '../../src/shared/work-documents.mjs';
import {createCaption,applyCaptionOperation} from '../../src/shared/work-caption-operations.mjs';
import {applyMotionOperation} from '../../src/shared/work-motion-operations.mjs';
import {applySlideOperation} from '../../src/shared/work-slide-operations.mjs';
import {createWorkService} from '../../src/work/index.mjs';

const root=await realpath(fileURLToPath(new URL('../../artifacts/p3-ordinary-profile-tests/',import.meta.url)));
const [folder,mode,itemId,blockId]=process.argv.slice(2);
const profile=await realpath(folder),parts=path.relative(root,profile).split(path.sep);
assert.equal(parts.length,2);
assert.match(parts[0],/^a2-[a-f0-9]{32}$/);
assert.equal(parts[1],'cold-create');
const dataDir=path.join(profile,'source-data','work'),projectsDir=path.join(profile,'new-projects','musebench-native-workspaces');
await mkdir(projectsDir,{recursive:true});
const offline=()=>{throw Error('Offline fixture');};
const runtime={snapshot:()=>({status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]}),subscribe:()=>()=>{},disconnect:async()=>{},connect:offline,send:offline,decide:offline};
if(mode==='verify'){
  const db=new DatabaseSync(path.join(dataDir,'controller','musebench.sqlite'),{readOnly:true});
  try{
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    const {task,activeProject}=app;
    assert.deepEqual(app.workflows,DEFAULT_WORKFLOWS);
    assert.deepEqual(activeProject,JSON.parse(db.prepare('SELECT json FROM projects WHERE id=?').get(activeProject.id).json));
    assert.deepEqual(task,JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(task.id).json));
    assert.equal(task.projectId,activeProject.id);assert.equal(app.tasks[0].id,task.id);
    const baseline=db.prepare('SELECT revision,json FROM baselines WHERE task_id=?').get(task.id);
    const pkg=await readFile(path.join(projectsDir,'work-'+itemId,'package.json'));
    const digest=val=>createHash('sha256').update(val).digest('hex');
    assert.deepEqual(JSON.parse(baseline.json),{'package.json':{hash:digest(pkg),size:pkg.length,binary:false,object:digest(pkg),text:pkg.toString('utf8')}});
    assert.equal(baseline.revision,digest('package.json\0'+digest(pkg)+'\0'));
    assert.equal(task.baselineRevision,baseline.revision);
    assert.deepEqual(await readFile(path.join(dataDir,'controller','source-objects',digest(pkg))),pkg);
    assert.equal(db.prepare('SELECT coverage FROM history_coverage WHERE task_id=?').get(task.id).coverage,'app-received');
    assert.equal(db.prepare('SELECT title FROM analytics_chats WHERE task_id=?').get(task.id).title,task.title);
    const rows=db.prepare('SELECT message_id,role,text,metadata FROM chat_history WHERE task_id=? ORDER BY seq').all(task.id);
    assert.equal(rows.length,2);
    for(const [i,row] of rows.entries()){
      const msg=task.messages[i];
      assert.deepEqual(msg,{id:row.message_id,role:'system',text:row.text,at:msg.at});
      assert.deepEqual(JSON.parse(row.metadata),{id:msg.id,role:'system',at:msg.at,captureTruncated:false});
      const words=new Set(row.text.toLowerCase().match(/[\p{L}\p{N}_]+/gu));
      assert.deepEqual(new Set(db.prepare('SELECT term FROM history_terms WHERE task_id=? AND message_id=?').all(task.id,msg.id).map(r=>r.term)),words);
    }
  }finally{db.close();}
}
const service=await createWorkService({dataDir,projectsDir,runtime});
try{
  if(mode==='seed'){
    const {itemId}=await service.createDocument({kind:'document',title:'Existing source document'});
    process.stdout.write(JSON.stringify({itemId}));
  }else if(mode==='verify-creations'){
    const receipts=JSON.parse(itemId);
    assert.deepEqual(receipts.map(r=>r.kind),['slides','image','design','motion','video']);
    const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
    const ids=new Set(),db=new DatabaseSync(path.join(dataDir,'controller','musebench.sqlite'),{readOnly:true});
    try{
      for(const {id,kind,sha256} of receipts){
        const initial=await service.readWorkDocument(id,{revision:0}),doc=initial.document;
        assert.equal(initial.revision,0);
        const title='Untitled '+(kind==='slides'?'presentation':kind);
        const expected=createWorkDocument(kind,{id,title,now:doc.createdAt});
        // The original allocates random IDs only for these blank surfaces and title nodes.
        const take=value=>{assert.match(value,/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);assert(!ids.has(value));ids.add(value);return value;};
        take(id);
        if(kind==='slides'){
          expected.data.slides[0].id=take(doc.data.slides[0].id);
          expected.data.slides[0].nodes[0].id=take(doc.data.slides[0].nodes[0].id);
        }else if(kind==='motion'){
          expected.data.scenes[0].id=take(doc.data.scenes[0].id);
        }else if(kind!=='video'){
          expected.data.artboards[0].id=take(doc.data.artboards[0].id);
        }
        assert.deepEqual(doc,expected);
        const bytes=Buffer.from(JSON.stringify(expected)),snapshot=path.join(dataDir,'documents',digest(id));
        assert.equal(sha256,digest(bytes));
        const pointer=JSON.parse(await readFile(path.join(snapshot,'revisions.json'),'utf8'));
        assert.equal(pointer.head,2);assert.equal(pointer.history.length,3);assert.equal(pointer.history[0].file,'r0-'+sha256+'.json');
        assert.deepEqual(await readFile(path.join(snapshot,'snapshots',pointer.history[0].file)),bytes);
        const row=service.getItem(id),work=await service.getWorkspace(id);
        assert.equal(row.team,'marketing');assert.equal(row.kind,kind);assert.equal(row.title,title);assert.equal(row.documentRevision,2);
        const added=(await service.readWorkDocument(id,{revision:1})).document;
        const latest=await service.readWorkDocument(id);assert.equal(latest.recovered,false);assert.equal(latest.revision,2);
        const expectedAdded=structuredClone(expected);
        const data=expectedAdded.data, key=kind==='slides'?'slides':kind==='motion'?'scenes':'artboards';
        if(kind==='video'){
          const addedId=take(added.data.captions[0].id);
          const caption=createCaption({id:addedId,start:0,end:data.timebase*2});
          data.captions=applyCaptionOperation(data.captions,{type:'add',caption});
        }else{
          const selected=data[key][0],addedId=take(added.data[key][0].nodes.at(-1).id);
          // The original editors construct these three toolbar nodes directly in TSX.
          const [x,y,width,height,text,style]=kind==='slides'
            ?[60,140,320,70,'Double-click to edit',{fontFamily:data.theme.fontFamily,fontSize:28,color:data.theme.color,fill:data.theme.accent}]
            :kind==='motion'?[80,80,320,160,'Animate this text',{fontSize:36,color:'#171d2b'}]
            :[64,64,400,120,'Your text',{fontFamily:'Arial',fontSize:48,color:'#172033'}];
          const node={id:addedId,type:'text',x,y,width,height,rotation:0,opacity:1,locked:false,hidden:false,text,style};
          const nodes=[...selected.nodes,node];
          if(kind==='slides') expectedAdded.data=applySlideOperation(data,{type:'replaceNodes',slideId:selected.id,nodes});
          else if(kind==='motion') expectedAdded.data=applyMotionOperation(data,{type:'replaceNodes',sceneId:selected.id,nodes});
          else selected.nodes=nodes;
        }
        expectedAdded.revision=1;expectedAdded.updatedAt=added.updatedAt;
        assert.deepEqual(added,expectedAdded);
        const edited=structuredClone(expectedAdded);
        (kind==='video'?edited.data.captions[0]:edited.data[key][0].nodes.at(-1)).text='Native second revision 🧭';
        edited.revision=2;edited.updatedAt=latest.document.updatedAt;
        assert.deepEqual(latest.document,edited);
        const pkg=await readFile(path.join(work,'package.json'));
        assert.deepEqual(JSON.parse(pkg),{name:'musebench-work-'+id,private:true,scripts:{}});
        const project=JSON.parse(db.prepare('SELECT json FROM projects WHERE id=?').get(row.projectId).json);
        const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(row.taskId).json);
        assert.equal(project.root,work);assert.equal(task.projectId,project.id);
        assert.equal(task.baselineRevision,digest('package.json\0'+digest(pkg)+'\0'));
        assert.deepEqual(await readFile(path.join(dataDir,'controller','source-objects',digest(pkg))),pkg);
      }
    }finally{db.close();}
    process.stdout.write(JSON.stringify({verified:receipts.length}));
  }else if(mode==='verify'){
    const old=await service.readWorkDocument(itemId,{revision:0}),latest=await service.readWorkDocument(itemId);
    const expected=createWorkDocument('document',{id:itemId,title:'Native café 🧭',now:old.document.createdAt});
    expected.data.blocks[0].id=blockId;
    assert.deepEqual(old.document,expected);
    const root=path.join(dataDir,'documents',createHash('sha256').update(itemId).digest('hex'));
    const pointer=JSON.parse(await readFile(path.join(root,'revisions.json'),'utf8'));
    const initial=pointer.history.find(rev=>rev.revision===0);
    assert.deepEqual(await readFile(path.join(root,'snapshots',initial.file)),Buffer.from(JSON.stringify(expected)));
    assert.equal(latest.revision,1);
    assert.equal(latest.document.data.blocks[0].runs[0].text,'First native paragraph');
    const item=service.getState().items.find(r=>r.id===itemId);
    assert.equal(item.team,'marketing'); assert.equal(item.documentRevision,1);
    const project=await service.getWorkspace(itemId);
    assert.deepEqual(JSON.parse(await readFile(path.join(project,'package.json'),'utf8')),{name:'musebench-work-'+itemId,private:true,scripts:{}});
    process.stdout.write(JSON.stringify({itemId,revision:latest.revision,projectId:item.projectId,taskId:item.taskId}));
  }else throw Error('Unrecognized fixture operation.');
}finally{await service.close();}
