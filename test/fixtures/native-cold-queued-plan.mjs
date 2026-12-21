import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
const [action,dataDir,projectsDir,taskId,outcome]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const marker=join(dataDir,'queued-test.json'),text='Plan the local notes review.';
if(action==='seed'||action==='seed-middle'||action==='seed-middle-chat'){
    const chat=action==='seed-middle-chat',position=action==='seed'?0:1;
    const c=await createController(options);
    try {
        const {activeProject:project,task}=c.getState();assert.equal(task.id,taskId);
        const items=[[text,chat?'chat':'plan'],['A held follow-up','chat']];
        if(position)items.unshift(['Keep the earlier prompt paused','chat']);
        for(const [prompt,mode] of items){
            const result=await c.dispatch({type:'queueMessage',text:prompt,mode,files:[],images:[],annotations:[],
                runOptions:{approval:'ask',reasoning:'low',budget:'standard'}});
            assert.equal(result.error,null);
        }
        await c.saveCodeDraft({projectId:project.id,taskId,mode:'chat',text:'Keep this independent draft.',files:[],images:[],annotations:[]});
        const s=c.getState(), head=s.task.promptQueue[position];assert.equal(head.text,text);
        const expected=await c.inspectContext({projectId:project.id,taskId,text,files:[],images:[],annotations:[]});
        await writeFile(marker,JSON.stringify({chat,position,items:s.task.promptQueue,draft:s.drafts[project.id+':'+taskId],expected:expected.receipt.promptHash}));
        console.log(JSON.stringify({prompt:expected.prompt,head:head.id}));
    }finally{await c.close();}
}else {
    const expected=JSON.parse(await readFile(marker,'utf8'));
    function verify(t,receipt){
        assert.equal(t.queuePaused,true);assert.equal(t.queueHold,true);
        const rows=structuredClone(expected.items), index=expected.position;
        assert.equal(receipt.nativeQueuedPlan.id,rows[index].id);
        assert.equal(receipt.nativeQueuedPlan.position,index||undefined);
        assert.notEqual(receipt.nativeQueuedPlan.resumed,true);
        assert.equal(receipt.nativeQueuedPlan.chatNoShell,expected.chat?true:undefined);
        assert.equal(receipt.nativeQueuedPlan.singleChat,expected.chat?true:undefined);
        if(outcome==='completed'){rows.splice(index,1);assert.equal(receipt.acceptance,'accepted');}
        else rows[index].delivery=outcome==='rejected'?'ready':'unknown';
        assert.deepEqual(t.promptQueue,rows);
        assert.equal(receipt.phase,'settled');assert.equal(receipt.result,outcome);assert.equal(receipt.promptHash,expected.expected);
    }
    const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
    try{
        const state=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
        assert.equal(state.task.id,taskId);assert.deepEqual(state.drafts[state.activeProject.id+':'+taskId],expected.draft);
        const receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE task_id=? ORDER BY rowid DESC LIMIT 1').get(taskId).json);
        verify(state.task,receipt);
    }finally{db.close();}
    const c=await createController(options);
    try{const state=c.getState();assert.equal(state.task.id,taskId);assert.deepEqual(state.drafts[state.activeProject.id+':'+taskId],expected.draft);
        assert.equal(state.task.promptQueue.at(-1).id,expected.items.at(-1).id);console.log('true');
    }finally{await c.close();}
}
