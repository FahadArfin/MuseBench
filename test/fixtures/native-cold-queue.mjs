import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';

const [action,dataDir,projectsDir,project,chat]=process.argv.slice(2);
const opts={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,executionPolicy:'ordinary-code-only-v1'};
if(action==='seed'){
    const dir=join(projectsDir,'QueueProject');await mkdir(dir);
    const text='A retained fixture document.';await writeFile(join(dir,'note.txt'),text);
    const file={path:'note.txt',hash:createHash('sha256').update(text).digest('hex')};
    const c=await createController(opts);
    const dispatch=async action=>{const result=await c.dispatch(action);assert.equal(result.error,null);return result;};
    await dispatch({type:'openProject',path:dir});
    const state=await dispatch({type:'newTask',request:'Disconnected queue',mode:'muse',runOptions:{reasoning:'medium',approval:'ask',budget:'standard'}});
    await dispatch({type:'queueMessage',text:'Original queued prompt',mode:'chat',files:[file]});
    const owner={projectId:state.activeProject.id,taskId:state.task.id};
    await c.saveCodeDraft({...owner,text:'  Future 月 plan  ',mode:'plan',files:[file],images:[],annotations:[]});
    await c.close();
    console.log(JSON.stringify(owner));
}else{
    const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
    const t=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(chat).json);
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    assert.equal(t.projectId,project);assert.equal(t.id,chat);assert.deepEqual(app.task,t);
    assert.equal(t.queuePaused,true);assert.equal(t.queueHold,true);assert.equal(t.runs.length,0);
    assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(chat).n,0);
    const key=project+':'+chat;assert.equal(app.drafts[key],undefined);assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key),undefined);
    if(action==='verify'){
        assert.deepEqual(t.promptQueue.map(r=>r.text),['Future 月 plan','Native edited Ω']);
        const [plan,edited]=t.promptQueue;assert.equal(plan.mode,'plan');assert.deepEqual(plan.runOptions,t.runOptions);assert.deepEqual(plan.files,edited.files);
        assert.equal(edited.revision,1);assert.deepEqual(edited.files,[{path:'note.txt',hash:createHash('sha256').update('A retained fixture document.').digest('hex')}]);
        db.close();
        const c=await createController(opts);
        const result=await c.dispatch({type:'queueMessage',text:'Queued by original',mode:'chat'});
        assert.equal(result.error,null);assert.equal(result.task.promptQueue.length,3);
        await c.close();
    }else if(action==='done'){
        assert.equal(t.queueEnabled,false);assert.deepEqual(t.promptQueue.map(r=>r.text),['Future 月 plan','Native edited Ω']);db.close();
    }else throw Error('Unknown operation');
}
