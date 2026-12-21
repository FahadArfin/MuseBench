import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdir,writeFile,readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {reviewPrompt,parseReview} from '../../src/shared/reviewer-contracts.mjs';

const [mode,dataDir,projectsDir,parent,receipt,result]=process.argv.slice(2);
const root=join(projectsDir,'review-fixture');
const opts={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const body='A disposable review fixture.\n';
if(mode==='seed'){
  await mkdir(root);
  await writeFile(join(root,'source.txt'),body);
  const env={...process.env,GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'NUL'};
  const git=(...args)=>execFileSync('git',['-C',root,...args],{env,stdio:'pipe',windowsHide:true});
  git('init','-q','--template=');git('config','core.ignorecase','true');git('add','--','source.txt');
}
const c=await createController(opts);
try {
  let s;
  if(mode==='seed'){
    s=await c.dispatch({type:'openProject',path:root});assert.equal(s.error,null);
    s=await c.dispatch({type:'newTask',request:'Original reviewer parent',mode:'manual'});assert.equal(s.error,null);
    await c.saveCodeDraft({projectId:s.activeProject.id,taskId:s.task.id,text:'Retained parent draft',mode:'chat',files:[],images:[],annotations:[]});
    console.log(JSON.stringify({project:s.activeProject.id,parent:s.task.id,revision:s.task.revision}));
  }else if(mode==='parent'){
    s=await c.dispatch({type:'selectTask',id:parent});assert.equal(s.error,null);assert.equal(s.task.id,parent);
    console.log(JSON.stringify({children:s.task.reviewChildren??[]}));
  }else{
    assert.equal(mode,'verify');
    s=c.getState();const child=s.task,contract=child.reviewContract;
    assert.equal(contract.parentTaskId,parent);assert.equal(contract.parentProjectId,s.activeProject.id);
    assert.equal(contract.inputRevision,contract.sourceRevision);
    assert.equal(contract.sourceRevision,child.revision);assert.equal(contract.budget,'standard');
    assert.equal(child.runOptions.approval,'ask');assert.equal(child.runOptions.budget,'standard');
    assert.equal(await readFile(join(root,'source.txt'),'utf8'),body);
    const prompt=reviewPrompt(contract);
    assert.equal(child.messages.find(m=>m.id===receipt)?.text,prompt);
    const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
    try{
      const row=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(receipt,child.id).json);
      assert.equal(row.result,result);assert.equal(row.phase,'settled');assert.equal(row.acceptance,'accepted');assert.equal(row.cleanup,'confirmed');
      const parentRecord=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(parent).json);
      assert.ok(parentRecord.reviewChildren.includes(child.id));
      assert.equal(parentRecord.queuePaused,true);
      assert.equal(JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(s.activeProject.id+':'+parent).json).text,'Retained parent draft');
      assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(parent).n,0);
      const item=db.prepare('SELECT text FROM chat_history WHERE task_id=? AND message_id=?').get(child.id,receipt);
      assert.equal(item.text,prompt);
      if(result==='completed'){
        const answer=child.messages.filter(m=>m.role==='assistant').at(-1);
        assert.deepEqual(parseReview(answer.text),{findings:[],unresolved:['Offline fixture only.']});
      }
      console.log(JSON.stringify({id:child.id,slots:parentRecord.reviewChildren.length}));
    }finally{db.close();}
  }
}finally{await c.close();}
