import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdir,readFile,writeFile,unlink} from 'node:fs/promises';
import path from 'node:path';
import {createController} from '../../src/controller/index.mjs';
import {createWorktreeService} from '../../src/controller/worktrees.mjs';

const [mode,dataDir,projectsDir,newProjectsDir,parentId,projectId,archiveId]=process.argv.slice(2);
const source=path.join(newProjectsDir,'git-source');
const git=(cwd,...args)=>execFileSync('git',['-C',cwd,...args],{encoding:'utf8',windowsHide:true,stdio:'pipe'}).trim();
if(mode==='seed'||mode==='archive-seed'||mode==='setup-seed'||mode==='timed-actions-seed'||mode==='interrupted-action-seed'){
  await mkdir(source);await mkdir(path.join(source,'notes'));await writeFile(path.join(source,'notes','input.txt'),'Committed tree 🪻\n');
  await writeFile(path.join(source,'local.bin'),Buffer.from([0,1,2,255]));
  git(source,'init','-q','--template=');for(const [k,v] of [['core.ignorecase','true'],['core.autocrlf','false'],['core.symlinks','false'],['core.longpaths','true']])git(source,'config',k,v);
  git(source,'add','--','notes/input.txt','local.bin');
  if(mode==='archive-seed'){await writeFile(path.join(source,'staged-delete.txt'),'remove in the staging area\n');git(source,'add','--','staged-delete.txt');}
  if(mode==='setup-seed'){
    await writeFile(path.join(source,'package.json'),JSON.stringify({name:'checkout-setup',scripts:{failure:'node failure.mjs',setup:'node setup.mjs',write:'node write.mjs',unsafe:'node setup.mjs && npm start'}}));
    await writeFile(path.join(source,'setup.mjs'),"console.log('checked setup 🧰');\n");
    await writeFile(path.join(source,'failure.mjs'),"console.error('intentional setup failure');process.exit(7);\n");
    await writeFile(path.join(source,'write.mjs'),"import {writeFileSync} from 'node:fs';writeFileSync('created.txt','Reviewed setup wrote this file.\\n');\n");
    git(source,'add','--','package.json','setup.mjs','failure.mjs','write.mjs');
  }
  if(mode==='timed-actions-seed'||mode==='interrupted-action-seed'){
    await mkdir(path.join(source,'.musebench'));
    const actions=[{id:'timeout-probe',name:'Timeout probe',cwd:'.',commands:{win32:'node timeout.mjs',linux:'node timeout.mjs',darwin:'node timeout.mjs'},timeoutSeconds:2},{id:'stop-probe',name:'Stop probe',cwd:'.',commands:{win32:'node stop.mjs',linux:'node stop.mjs',darwin:'node stop.mjs'},timeoutSeconds:30}];
    if(mode==='interrupted-action-seed') actions.push({id:'interrupt-probe',name:'Interrupt probe',cwd:'.',commands:{win32:'node interrupt.mjs',linux:'node interrupt.mjs',darwin:'node interrupt.mjs'},timeoutSeconds:30});
    await writeFile(path.join(source,'.musebench','actions.json'),JSON.stringify({version:1,actions},null,2)+'\n');
    await writeFile(path.join(source,'package.json'),JSON.stringify({name:'native-timed-action-fixture',scripts:{}}));
    await writeFile(path.join(source,'timeout.mjs'),"console.log('MUSEBENCH_TIMEOUT_FIXTURE_STARTED');setTimeout(()=>{},30000);\n");
    await writeFile(path.join(source,'stop.mjs'),"console.log('MUSEBENCH_STOP_FIXTURE_STARTED');setTimeout(()=>{},30000);\n");
    if(mode==='interrupted-action-seed') await writeFile(path.join(source,'interrupt.mjs'),"console.log('MUSEBENCH_INTERRUPTED_PID=' + process.pid);setTimeout(()=>{},30000);\n");
    git(source,'add','--','.musebench/actions.json','package.json','timeout.mjs','stop.mjs',...(mode==='interrupted-action-seed'?['interrupt.mjs']:[]));
  }
  git(source,'-c','user.name=Original fixture','-c','user.email=fixture@invalid.local','-c','core.hooksPath=NUL','commit','-qm','Disposable files');
}
const controller=await createController({dataDir,projectsDir,newProjectsDir,schedulePollMs:0,...(['archive-seed','setup-seed','timed-actions-seed','interrupted-action-seed'].includes(mode)?{}:{executionPolicy:'ordinary-code-only-v1'})});
try {
  if(mode==='setup-seed'||mode==='timed-actions-seed'||mode==='interrupted-action-seed'){
    let s=await controller.dispatch({type:'openProject',path:source});assert.equal(s.error,null);
    let parent;
    if(mode==='timed-actions-seed'||mode==='interrupted-action-seed'){s=await controller.dispatch({type:'newTask',request:'Source before worktree switch',mode:'manual'});assert.equal(s.error,null);parent=s.task.id;}
    s=await controller.dispatch({type:'createWorktree',projectId:s.activeProject.id,branch:mode==='setup-seed'?'native/setup':'native/timed-actions',base:'HEAD'});assert.equal(s.error,null);
    assert.equal(s.task,null);const managed={project:s.activeProject.id,name:s.activeProject.name,worktree:s.activeProject.worktree.id,path:s.activeProject.root};
    if(mode==='timed-actions-seed'||mode==='interrupted-action-seed'){s=await controller.dispatch({type:'newTask',request:'Native project check',mode:'manual'});assert.equal(s.error,null);managed.task=s.task.id;managed.parent=parent;if(mode==='interrupted-action-seed')await controller.saveCodeDraft({projectId:managed.project,taskId:managed.task,text:'Preserve this interrupted-check draft.',mode:'chat',files:[],images:[],annotations:[]});s=await controller.dispatch({type:'selectTask',id:parent});assert.equal(s.error,null);assert.equal(s.task.id,parent);}
    console.log(JSON.stringify(managed));
  }else if(mode==='setup-check'){
    const s=controller.getState(),task=s.task;
    assert.equal(s.activeProject.id,projectId);assert.equal(task.id,parentId);
    assert.equal(task.request,'Set up '+s.activeProject.name);assert.equal(task.mode,'manual');
    assert.equal(task.check.status,'stale');assert.equal(task.check.exitCode,0);
    const receipts=task.checkReceipts;assert.equal(receipts.length,3);
    assert.equal(receipts[0].script,'setup');assert.equal(receipts[0].status,'passed');assert.match(receipts[0].log,/checked setup 🧰/);
    assert.equal(receipts[1].script,'failure');assert.equal(receipts[1].status,'failed');assert.match(receipts[1].log,/intentional setup failure/);
    assert.equal(receipts[2].status,'stale');assert.notEqual(receipts[2].revision,task.revision);
    const change=task.changes.find(c=>c.path==='created.txt');assert.equal(change.status,'added');assert.equal(change.revision,task.revision);assert.equal(change.after,'Reviewed setup wrote this file.\n');
    const {DatabaseSync}=await import('node:sqlite');const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'),{readOnly:true});try{
      for(const receipt of receipts){
        assert.equal(receipt.cleanupConfirmed,true);assert.equal(receipt.nodeMode,'direct-node-v1');assert.equal(receipt.terminationReason,'rootExit');
        assert.equal(receipt.revision,receipts[0].revision);const output=db.prepare('SELECT body,status FROM captured_outputs WHERE task_id=? AND id=?').get(task.id,receipt.id);
        assert.equal(output.body,receipt.log);assert.equal(output.status,receipt.status);
        assert.ok(db.prepare("SELECT 1 FROM activity_inbox WHERE task_id=? AND source='check' AND source_id=? AND kind=?").get(task.id,receipt.id,receipt.status==='passed'?'check_passed':receipt.status==='stale'?'check_stale':'check_failed'));
      }
      assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(task.id).n,0);
    }finally{db.close();}
    console.log(JSON.stringify({task:task.id,receipts:receipts.map(r=>r.id)}));
  }else if(mode==='archive-seed'){
    const service=createWorktreeService(dataDir,{storageDir:path.join(projectsDir,'worktrees')});
    let s=await controller.dispatch({type:'openProject',path:source});assert.equal(s.error,null);
    const project=s.activeProject.id;
    const row=await service.create(source,{branch:'native/dirty',base:'HEAD'});
    s=await controller.dispatch({type:'openWorktree',projectId:project,id:row.id});assert.equal(s.error,null);
    assert.equal(s.activeProject.worktree.id,row.id);
    // Original files include distinct staged and working changes, an ignored asset,
    // a tracked deletion, an untracked binary and a Unicode text body.
    await mkdir(path.join(source,'.git','info'),{recursive:true});
    await writeFile(path.join(source,'.git','info','exclude'),'ignored-local.txt\n');
    await writeFile(path.join(row.path,'notes','input.txt'),'User-staged 🦊\n');
    git(row.path,'add','--','notes/input.txt');
    git(row.path,'rm','--','staged-delete.txt');
    const staged=git(row.path,'ls-files','--stage');
    await writeFile(path.join(row.path,'notes','input.txt'),'Working edit 🦉\n');
    await unlink(path.join(row.path,'local.bin'));
    await writeFile(path.join(row.path,'untracked.bin'),Buffer.from([255,0,3]));
    await writeFile(path.join(row.path,'ignored-local.txt'),'stays outside the archive\n');
    console.log(JSON.stringify({project:s.activeProject.id,worktree:row.id,path:row.path,head:git(row.path,'rev-parse','HEAD'),staged}));
  }else if(mode==='archive-check'||mode==='restore-check'){
    const s=controller.getState(),id=parentId,commit=projectId;
    assert.equal(s.activeProject.worktree.id,id);
    const info=await controller.inspectWorktrees({projectId:s.activeProject.id}),row=info.items.find(item=>item.id===id);
    assert.equal(row.status,mode==='restore-check'?'ready':'archived');assert.equal(row.available,true);assert.equal(row.locked,false);assert.equal(row.archiveFiles,2);
    assert.equal(row.archiveRef,archiveId);assert.equal(row.archiveCommit,commit);
    assert.equal(git(row.path,'rev-parse',archiveId),commit);assert.equal(git(row.path,'rev-parse',commit+'^'),git(row.path,'rev-parse','HEAD'));
    assert.equal(git(row.path,'show','-s','--format=%an|%ae|%s',commit),'MuseBench archive|archive@musebench.local|MuseBench retained checkout and index v2');
    assert.deepEqual(git(row.path,'ls-tree','-r','--name-only',commit).split('\n'),['notes/input.txt','untracked.bin']);
    assert.equal(git(row.path,'show',commit+':notes/input.txt'),'Working edit 🦉');
    assert.deepEqual(execFileSync('git',['-C',row.path,'show',commit+':untracked.bin'],{windowsHide:true}),Buffer.from([255,0,3]));
    assert.equal(git(row.path,'show',':notes/input.txt'),'User-staged 🦊');
    assert.equal(await readFile(path.join(row.path,'ignored-local.txt'),'utf8'),'stays outside the archive\n');
    assert.equal(await readFile(path.join(source,'notes','input.txt'),'utf8'),'Committed tree 🪻\n');
    assert.equal(git(row.path,'rev-parse','--abbrev-ref','HEAD'),'native/dirty');
    console.log(JSON.stringify({staged:git(row.path,'ls-files','--stage'),ref:row.archiveRef,head:git(row.path,'rev-parse','HEAD')}));
  }else if(mode==='seed'){
    const original=createWorktreeService(dataDir,{storageDir:path.join(projectsDir,'worktrees')});
    const item=await original.create(source,{branch:'retained/original',base:'HEAD'});
    await writeFile(path.join(item.path,'notes','input.txt'),'Archived edit 🟦\n');
    const archive=await original.archive(source,item.id);
    // A real branch collision after the original preflight publishes its ordinary
    // needs-attention record even though no checkout directory was created.
    await assert.rejects(original.create(source,{branch:'retained/incomplete',base:'HEAD',
      onWrite:()=>git(source,'branch','retained/incomplete','HEAD')}),/did not finish/);
    await writeFile(path.join(source,'notes','input.txt'),'Uncommitted source edit stays here.\n');
    let s=await controller.dispatch({type:'openProject',path:source});assert.equal(s.error,null);
    s=await controller.dispatch({type:'newTask',request:'Keep the source chat',mode:'manual'});assert.equal(s.error,null);
    console.log(JSON.stringify({source,project:s.activeProject.id,parent:s.task.id,archive:archive.id,archiveCommit:archive.archiveCommit,commit:git(source,'rev-parse','HEAD')}));
  }else{
    let s=controller.getState();
    assert.ok(s.activeProject.worktree);assert.equal(s.task,null);
    const expected=mode==='recovered'?'native/recovered':'native/created';assert.equal(s.activeProject.worktree.branch,expected);
    const inventory=await controller.inspectWorktrees({projectId});
    const row=inventory.items.find(row=>row.id===s.activeProject.worktree.id);
    assert.ok(row.available);assert.equal(row.status,'ready');
    assert.equal(row.path,s.activeProject.root);assert.equal(row.sourceRoot,source);
    assert.equal(git(row.path,'rev-parse','HEAD'),row.commit);
    assert.equal(git(row.path,'rev-parse','--abbrev-ref','HEAD'),expected);
    assert.equal(git(row.path,'status','--porcelain'),'');
    assert.equal(await readFile(path.join(row.path,'notes','input.txt'),'utf8'),mode==='recovered'?'Archived edit 🟦\n':'Committed tree 🪻\n');
    assert.deepEqual(await readFile(path.join(row.path,'local.bin')),Buffer.from([0,1,2,255]));
    assert.equal(await readFile(path.join(source,'notes','input.txt'),'utf8'),'Uncommitted source edit stays here.\n');
    if(mode==='recovered'){
      assert.equal(row.recoveredFrom,archiveId);
      const archive=inventory.items.find(item=>item.id===archiveId);assert.equal(archive.status,'archived');
      assert.equal(row.base,archive.archiveCommit);assert.equal(row.commit,archive.archiveCommit);
      assert.equal(git(source,'rev-parse',archive.archiveRef),archive.archiveCommit);
    }
    const childProject=s.activeProject.id;
    s=await controller.dispatch({type:'selectTask',id:parentId});assert.equal(s.error,null);assert.equal(s.activeProject.id,projectId);
    console.log(JSON.stringify({worktree:row.id,project:childProject,restored:s.task.id,items:inventory.items.length}));
  }
}finally{await controller.close();}
