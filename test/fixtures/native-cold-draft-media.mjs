import assert from 'node:assert/strict';
import {mkdir,readFile,access} from 'node:fs/promises';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {createController} from '../../src/controller/index.mjs';
import {createImageStore} from '../../src/controller/code-images.mjs';
const [action,dataDir,projectsDir,p,t,shared,added,edited]=process.argv.slice(2);
const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,executionPolicy:'ordinary-code-only-v1'});
try {
  if(action==='seed'){
    const root=join(projectsDir,'DraftImageProject');await mkdir(root);
    await c.dispatch({type:'openProject',path:root});
    const state=await c.dispatch({type:'newTask',request:'Draft image fixture',mode:'manual'});assert.equal(state.error,null);
    const owner={projectId:state.activeProject.id,taskId:state.task.id};
    const bytes=await readFile(join(projectsDir,'source.png'));
    const ref=await c.importImage({...owner,name:'source.png',dataUrl:'data:image/png;base64,'+bytes.toString('base64')});
    const note={id:'fixture-note',page:'https://example.invalid/page',target:{selector:'html > body > main',tag:'main',text:'Saved',title:'',rect:{x:0,y:0,width:1,height:1}},note:'Keep the caption accessible.'};
    const original={text:'Original plan text 月',mode:'plan',files:[],images:[ref],annotations:[note]};
    await c.saveCodeDraft({...owner,...original});
    await c.parkCodeDraft({...owner,expected:c.getState().drafts[owner.projectId+':'+owner.taskId]});
    await c.saveCodeDraft({...owner,...original});
    console.log(JSON.stringify({...owner,shared:ref.id}));
  }else{
    const shelf=await c.readPromptShelf({projectId:p,taskId:t}), d=shelf.draft;
    assert.equal(d.text,'Original plan text 月');assert.equal(d.mode,'plan');assert.deepEqual(d.files,[]);
    assert.equal(shelf.entries.length,1);assert.equal(shelf.entries[0].draft.images[0].id,shared);
    const store=createImageStore(dataDir);await store.resolve(p,shelf.entries[0].draft.images);
    const path=id=>join(dataDir,'code-images',createHash('sha256').update(p).digest('hex'),id+'.png');
    if(action==='annotated'){
      assert.deepEqual(d.images.map(i=>i.id),[shared,edited]);
      const image=d.images[1];assert.equal(image.name,'chosen.png');assert.equal(image.annotation.source.id,added);
      assert.deepEqual(image.annotation.marks,[{kind:'comment',x:0.5,y:0.25,text:'Save this point.'}]);
      assert.equal(d.annotations[0].note,'Keep the caption accessible.');
      const [raster]=await store.resolve(p,[image]);const source=await readFile(join(projectsDir,'chosen.png'));
      assert.notDeepEqual(await readFile(raster),source);assert.equal(await store.read(p,image.annotation.source),'data:image/png;base64,'+source.toString('base64'));
    }else if(action==='removed'){
      assert.deepEqual(d.images,[]);assert.deepEqual(d.annotations,[]);await access(path(shared));
      for(const id of [edited,added])await assert.rejects(access(path(id)),e=>e.code==='ENOENT');
    }else throw Error('Unknown fixture action');
  }
}finally{await c.close();}
