import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {validateWorkflow,workflowPrompts} from '../../src/shared/workflows.mjs';

const [op,dataDir,projectsDir,project,task]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0};
const objective='Plan Ω and 月';
if(op==='seed'){
    const dir=join(projectsDir,'WorkflowProject');await mkdir(dir);
    const c=await createController({...options,executionPolicy:'ordinary-code-only-v1'});
    const opened=await c.dispatch({type:'openProject',path:dir});assert.equal(opened.error,null);
    const state=await c.dispatch({type:'newTask',request:'Workflow chat',mode:'muse',runOptions:{budget:'standard',reasoning:'medium',approval:'ask'}});
    assert.equal(state.error,null);
    await c.close();
    console.log(JSON.stringify({project:state.activeProject.id,task:state.task.id}));
}else if(op==='inspect'){
    const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
    const state=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    const t=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(task).json);
    assert.deepEqual(t,state.task);assert.equal(t.projectId,project);
    assert.equal(t.queuePaused,true);assert.equal(t.queueHold,true);
    assert.equal(db.prepare('SELECT count(*) n FROM execution_receipts WHERE task_id=?').get(task).n,0);
    assert.equal(t.runs.length,0);
    const w=validateWorkflow(state.workflows.find(r=>r.id==='rust-workflow'));
    assert.equal(w.title,'Keep Ω');assert.equal(w.phases.length,2);
    assert.deepEqual(state.workflows.map(x=>x.id),['implement-verify','investigate-bug','review-change','ui-parity','rust-workflow']);
    const phases=workflowPrompts(w,objective);
    assert.equal(t.promptQueue.length,2);assert.equal(t.workflowReceipts.length,1);
    const digest=createHash('sha256').update(JSON.stringify({workflow:w,objective})).digest('hex');
    assert.deepEqual(t.workflowReceipts,[{id:'rust-request',digest}]);
    for(let i=0;i<phases.length;i++){
        const q=t.promptQueue[i],p=phases[i];
        assert.equal(q.text,p.text);assert.equal(q.mode,'chat');
        assert.deepEqual(q.runOptions,{...t.runOptions,budget:p.budget});
        assert.deepEqual(q.requiredChecks,p.requiredChecks);
        assert.deepEqual(q.workflow,{id:'rust-request',title:w.title,phase:p.title,index:i,total:phases.length});
    }
    db.close();
    const c=await createController(options);
    const dispatch=async action=>{const state=await c.dispatch(action);assert.equal(state.error,null);return state;};
    assert.equal((await dispatch({type:'queueWorkflow',id:'rust-request',workflowId:w.id,taskId:task,objective})).task.promptQueue.length,2);
    await dispatch({type:'saveWorkflow',workflow:{...w,title:'Updated by original'}});
    await c.close();
}else if(op==='removed'){
    const c=await createController(options);
    assert.equal(c.getState().workflows.some(x=>x.id==='rust-workflow'),false);
    assert.equal(c.getState().task.promptQueue.length,2);
    await c.close();
}else throw Error('Unknown fixture action');
