import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdir,writeFile,readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createWorktreeService} from '../../src/controller/worktrees.mjs';
import {reviewPrompt,parseReview} from '../../src/shared/reviewer-contracts.mjs';

const [mode,dataDir,projectsDir,sourceId,taskId,checkoutId]=process.argv.slice(2);
const source=join(projectsDir,'managed-source');
const body='Versioned source for an independent review.\n';
if(mode==='seed'){
  await mkdir(source);await writeFile(join(source,'review.txt'),body);
  const env={...process.env,GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'NUL',GIT_TERMINAL_PROMPT:'0'};
  for(const key of Object.keys(env))if(/^GIT_/i.test(key)&&!['GIT_CONFIG_NOSYSTEM','GIT_CONFIG_GLOBAL','GIT_TERMINAL_PROMPT'].includes(key))delete env[key];
  const git=(...args)=>execFileSync('git',['-C',source,...args],{windowsHide:true,stdio:'pipe',env});
  git('init','-q','--template=');git('config','core.ignorecase','true');git('config','core.longpaths','true');git('config','core.autocrlf','false');
  git('add','--','review.txt');git('-c','user.name=MuseBench fixture','-c','user.email=fixture@invalid.local','-c','core.hooksPath=NUL','commit','-qm','Disposable source');
}
const controller=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0});
const act=async a=>{const state=await controller.dispatch(a);assert.equal(state.error,null);return state;};
try{
  if(mode==='seed'){
    let state=await act({type:'openProject',path:source});
    state=await act({type:'newTask',mode:'manual',request:'Independent checkout reviewer'});
    const project=state.activeProject.id,parent=state.task.id,revision=state.task.revision;
    await controller.saveCodeDraft({projectId:project,taskId:parent,text:'Keep the parent draft.',mode:'chat',files:[],images:[],annotations:[]});
    state=await act({type:'createWorktree',projectId:project,branch:'review/independent',base:'HEAD'});
    const checkout=state.activeProject.id,folder=state.activeProject.root,record=state.activeProject.worktree;
    assert.equal(record.sourceRoot,source);assert.equal(record.base,'HEAD');assert.equal(state.task,null);
    execFileSync('git',['-C',source,'pack-refs','--all','--prune'],{stdio:'pipe',windowsHide:true});
    const unopened=await createWorktreeService(dataDir,{storageDir:join(projectsDir,'worktrees')}).create(source,{branch:'review/not-yet-open',base:'HEAD'});
    await act({type:'selectTask',id:parent});
    console.log(JSON.stringify({project,parent,source,checkout,folder,record,revision,unopened:unopened.id}));
  }else{
    const state=controller.getState();assert.equal(state.activeProject.id,checkoutId);
    assert.equal(state.activeProject.worktree.sourceRoot,source);
    const inv=await controller.inspectWorktrees({projectId:sourceId});
    const row=inv.items.find(r=>r.id===state.activeProject.worktree.id);assert.ok(row.available);
    assert.equal(row.path,state.activeProject.root);
    if(mode==='selected'){assert.equal(state.task,null);console.log(JSON.stringify({branch:row.branch,commit:row.commit}));}
    else{
      assert.equal(mode,'verify');
      const child=state.task,contract=child.reviewContract;
      assert.equal(child.projectId,checkoutId);assert.equal(contract.parentTaskId,taskId);
      assert.equal(contract.parentProjectId,sourceId);assert.equal(contract.sourceRevision,contract.inputRevision);
      assert.equal(contract.inputRevision,child.revision);assert.equal(child.messages.filter(m=>m.role==='user').at(-1).text,reviewPrompt(contract));
      assert.deepEqual(parseReview(child.messages.filter(m=>m.role==='assistant').at(-1).text),{findings:[],unresolved:['Offline fixture only.']});
      const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
      try{
        const parent=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
        assert.deepEqual(parent.reviewChildren,[child.id]);assert.equal(parent.queuePaused,true);
        assert.equal(JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(sourceId+':'+taskId).json).text,'Keep the parent draft.');
        assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(taskId).n,0);
        const receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE task_id=?').get(child.id).json);
        assert.equal(receipt.phase,'settled');assert.equal(receipt.result,'completed');
        assert.equal(await readFile(join(row.path,'review.txt'),'utf8'),body);
        console.log(JSON.stringify({id:child.id,revision:contract.inputRevision}));
      }finally{db.close();}
    }
  }
}finally{await controller.close();}
