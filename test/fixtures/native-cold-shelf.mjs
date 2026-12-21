import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,writeFile,access,rename} from 'node:fs/promises';
import {join} from 'node:path';
import {createController} from '../../src/controller/index.mjs';

const [action,dataDir,projectsDir,project,task,imageId]=process.argv.slice(2);
const opts={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,executionPolicy:'ordinary-code-only-v1'};
const empty={text:'',mode:'chat',files:[],images:[],annotations:[]};
if(action==='seed'){
    const root=join(projectsDir,'ShelfFiles');await mkdir(root);
    const text='Source';await writeFile(join(root,'read.md'),text);
    const f={path:'read.md',hash:createHash('sha256').update(text).digest('hex')};
    const c=await createController(opts);
    await c.dispatch({type:'openProject',path:root});const s=await c.dispatch({type:'newTask',request:'Shelf fixture',mode:'manual'});assert.equal(s.error,null);
    const owner={projectId:s.activeProject.id,taskId:s.task.id};const key=owner.projectId+':'+owner.taskId;
    const img=await c.importImage({...owner,name:'Shared.png',dataUrl:'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l9sAAAAASUVORK5CYII='});
    const annotation={id:'anno1',page:'https://example.invalid/review',target:{selector:'html > body > main',tag:'main',text:'Saved',title:'',rect:{x:0,y:0,width:1,height:1}},note:'Review this.'};
    for(const text of ['First mixed 月','Second image']){
        await c.saveCodeDraft({...owner,...empty,text,mode:'plan',images:[img],files:[f],annotations:[annotation]});
        await c.parkCodeDraft({...owner,expected:c.getState().drafts[key]});
    }
    await c.saveCodeDraft({...owner,...empty,text:'Occupied draft'});
    await c.close();console.log(JSON.stringify({...owner,imageId:img.id}));
 }else if(action==='dangling'){
    const c=await createController(opts);
    const owner={projectId:project,taskId:task};
    const image=await c.importImage({...owner,name:'Missing.png',dataUrl:'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l9sAAAAASUVORK5CYII='});
    await c.saveCodeDraft({...owner,...empty,text:'Dangling image',images:[image]});
    await c.parkCodeDraft({...owner,expected:c.getState().drafts[project+':'+task]});await c.close();
    const dir=join(dataDir,'code-images',createHash('sha256').update(project).digest('hex'));
    await rename(dir,dir+'.fixture-retained');
}else{
    const path=join(dataDir,'code-images',createHash('sha256').update(project).digest('hex'),imageId+'.png');
    if(action==='retained'){await access(path);process.exit(0);}
    if(action!=='verify')throw Error('Unexpected action');
    await assert.rejects(access(path),e=>e.code==='ENOENT');
    const c=await createController(opts);const owner={projectId:project,taskId:task};const original=await c.readPromptShelf(owner);
    assert.equal(original.draft,null);assert.equal(original.entries.length,1);assert.equal(original.entries[0].draft.text,'Occupied draft');
    const projectOwner={projectId:project,taskId:null};const saved=await c.readPromptShelf(projectOwner);
    assert.equal(saved.draft,null);assert.equal(saved.entries[0].draft.text,'Project-new native Plan');
    await c.restoreSavedPrompt({...projectOwner,id:saved.entries[0].id,expected:empty});
    await c.close();
}
