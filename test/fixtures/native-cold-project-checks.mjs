import assert from 'node:assert/strict';
import path from 'node:path';
import {mkdir,writeFile} from 'node:fs/promises';
import {DatabaseSync} from 'node:sqlite';
import {createHash} from 'node:crypto';
import {createDraftStore} from '../../src/controller/code-drafts.mjs';
import {createOutputStore} from '../../src/controller/output-artifacts.mjs';
import {createController} from '../../src/controller/index.mjs';
import {inspectProjectActions,saveProjectAction} from '../../src/controller/project-actions.mjs';

const [mode,dataDir,projectsDir,newProjectsDir,taskId,projectId,revision]=process.argv.slice(2);
const folder=path.join(newProjectsDir,'ordinary-checks');
const seed=mode==='seed'||mode==='seed-stop-change';
if(seed){
  await mkdir(folder);await mkdir(path.join(folder,'tools'));
  const scripts={one:'node one.mjs',two:'node two.mjs',failure:'node failure.mjs',waiting:'node waiting.mjs',shell:'node one.mjs && node two.mjs'};
  await writeFile(path.join(folder,'package.json'),JSON.stringify({name:'Saved commands',scripts}));
  for(const [name,body] of Object.entries({one:"console.log('first step');",two:"console.log('second step');",failure:"console.error('intentional failure');process.exit(7);",waiting:"console.log('waiting check PID '+process.pid);setInterval(()=>{},100);"})){
    await writeFile(path.join(folder,name+'.mjs'),body+'\n');
  }
  if(mode==='seed-stop-change'){
    await writeFile(path.join(folder,'guide.txt'),'before stop\n',{flag:'wx'});
    await writeFile(path.join(folder,'waiting.mjs'),"import {writeFileSync} from 'node:fs';console.log('started check');writeFileSync('guide.txt','changed before stop\\n');setInterval(()=>{},100);\n");
  }
  await writeFile(path.join(folder,'tools','named.mjs'),"import {basename} from 'node:path';console.log('saved action in '+basename(process.cwd()));\n");
  await writeFile(path.join(folder,'tools','timeout.mjs'),"console.log('named timeout output');setInterval(()=>{},100);\n");
  await saveProjectAction(folder,{revision:(await inspectProjectActions(folder)).revision,definition:{id:'timed-action',name:'Named timeout',cwd:'tools',commands:{win32:'node timeout.mjs'},timeoutSeconds:1}});
  await saveProjectAction(folder,{revision:(await inspectProjectActions(folder)).revision,definition:{id:'local-action',name:'Inspect local folder',cwd:'tools',commands:{win32:'node named.mjs'},timeoutSeconds:11}});
}
if(mode==='hold-wal'){
  const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'));
  const key=projectId+':'+taskId;
  const before=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.equal(before.check.id,revision);assert.equal(before.check.status,'running');assert.equal(before.check.nativeCheckOwner.owner,'musebench-gpui-project-check');
  const drafts=createDraftStore(db),prior=drafts.read()[key];
  assert.equal(prior.text,'Please keep my draft.');
  db.exec('PRAGMA synchronous=FULL;PRAGMA wal_autocheckpoint=0;BEGIN IMMEDIATE');
  drafts.writePrepared(key,drafts.capture(key,prior),JSON.stringify({...prior,text:'Committed separately in the original WAL.'}));
  db.prepare("UPDATE app SET json=json_set(json,'$.error',?) WHERE id=1").run('Committed before the other writer exited.');
  db.exec('COMMIT;BEGIN IMMEDIATE');
  drafts.write(key,{...prior,text:'Uncommitted draft must be discarded.'});
  await writeFile(path.join(dataDir,'..','..','original-wal-ready.json'),JSON.stringify({pid:process.pid,check:revision}),{flag:'wx'});
  setInterval(()=>{},1000);
  await new Promise(()=>{});
}
const app=await createController({dataDir,projectsDir,newProjectsDir,schedulePollMs:0});
try{
  if(seed){
    let s=await app.dispatch({type:'openProject',path:folder});assert.equal(s.error,null);
    s=await app.dispatch({type:'newTask',request:'Check selected folder',mode:'manual'});assert.equal(s.error,null);
    await app.saveCodeDraft({projectId:s.activeProject.id,taskId:s.task.id,text:'Please keep my draft.',mode:'chat',files:[],images:[],annotations:[]});
    console.log(JSON.stringify({project:s.activeProject.id,task:s.task.id,root:folder}));
  }else if(mode==='verify-stop-change'){
    const {task,activeProject}=app.getState();
    assert.equal(task.id,taskId);assert.equal(activeProject.id,projectId);
    assert.equal(task.check.status,'stale');assert.equal(task.check.id,revision);
    assert.equal(task.checkReceipts.length,1);
    const [receipt]=task.checkReceipts;
    assert.equal(receipt.id,revision);assert.equal(receipt.status,'cancelled');
    assert.equal(receipt.terminationReason,'stop');assert.equal(receipt.cleanupConfirmed,true);
    assert.equal(receipt.revision,task.check.revision);assert.notEqual(receipt.revision,task.revision);
    const output=app.readCapturedOutput({taskId,id:receipt.id}).selected;
    assert.equal(output.status,'cancelled');assert.match(output.text,/started check/);
    assert.equal(task.changes.length,1);
    const [{path:file,beforeHash,afterHash}]=task.changes;
    assert.equal(file,'guide.txt');
    const comparison=await app.inspectSourceDiff({taskId,path:file,revision:task.revision,beforeHash,afterHash});
    assert.equal(comparison.before,'before stop\n');assert.equal(comparison.after,'changed before stop\n');
    const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'),{readOnly:true});
    try{assert.equal(createDraftStore(db).read()[projectId+':'+taskId].text,'Please keep my draft.');}finally{db.close();}
    console.log(JSON.stringify({comparison,receipt:receipt.id,checkedRevision:receipt.revision,revision:task.revision,status:task.check.status,draftPreserved:true}));
  }else if(mode==='interrupted'){
    const task=app.getState().task;assert.equal(task.id,taskId);assert.equal(task.projectId,projectId);
    assert.equal(task.check.id,revision);assert.equal(task.check.status,'cancelled');assert.ok(task.check.endedAt);
    assert.equal(task.check.cleanupConfirmed,undefined);assert.equal(task.check.terminationReason,undefined);assert.equal(task.check.nativeCheckOwner,undefined);
    assert.ok(!task.checkReceipts.some(r=>r.id===revision));
    const page=app.readCapturedOutput({taskId,id:revision}).selected;
    assert.equal(page.status,'interrupted');assert.equal(page.text,task.check.log);assert.match(page.text,/waiting check PID [0-9]+/);
    const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'),{readOnly:true});
    try{assert.equal(createDraftStore(db).read()[projectId+':'+taskId].text,'Committed separately in the original WAL.');}finally{db.close();}
    console.log(JSON.stringify({check:revision,output:page.status}));
  }else if(mode==='switch'){
    const s=await app.dispatch({type:'newTask',request:'Separate output owner',mode:'manual'});assert.equal(s.error,null);
    assert.notEqual(s.task.id,taskId);console.log(JSON.stringify({task:s.task.id}));
  }else if(mode==='outputs'){
    assert.equal(app.getState().task.id,taskId);
    const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'));
    try{
      const store=createOutputStore(db);
      store.put(taskId,'old-output','Old check','expired content','passed');
      for(let i=0;i<16;++i)store.put(taskId,'retained-'+i,'Retention check '+i,'filler','passed');
      const body='A'.repeat(11999)+'🧭 Middle İZ '+ 'B'.repeat(12016)+'repeat'+String.fromCharCode(0)+'historically inaccessible suffix';
      store.put(taskId,'long-output','Saved original output',body,'passed',true);
      store.put('separate-chat','foreign-output','Other chat','not part of selected chat','passed');
    }finally{db.close();}
    const list=app.readCapturedOutput({taskId}).items;
    const selected=(offset,query='')=>{
      const r=app.readCapturedOutput({taskId,id:'long-output',offset,query}).selected;
      return {offset:r.offset,match:r.match,hash:createHash('sha256').update(Buffer.from(r.text,'utf16le')).digest('hex')};
    };
    console.log(JSON.stringify({ids:list.map(x=>x.id),pages:[selected(0),selected(12000),selected(11999,'🧭'),selected(12000,'i\u0307z'),selected(24000,'repeat'),selected(24000,'inaccessible')]}));
  }else{
    const s=app.getState(),t=s.task;assert.equal(t.id,taskId);assert.equal(s.activeProject.id,projectId);
    assert.deepEqual(s.activeProject.validationScripts,['one','two']);assert.equal(t.validationRun.status,'passed');assert.equal(t.validationRun.index,1);
    const receipts=t.checkReceipts;assert.deepEqual(receipts.map(r=>r.status),['passed','passed','failed','passed','failed','cancelled']);
    assert.deepEqual(receipts.map(r=>r.script),['one','two','failure','Inspect local folder','Named timeout','waiting']);
    assert.deepEqual(receipts[3].action,{id:'local-action',name:'Inspect local folder',definitionRevision:revision,cwd:path.join(folder,'tools'),shell:'Windows PowerShell',platform:'win32',timeoutSeconds:11});
    assert.match(receipts[3].log,/saved action in tools/);assert.equal(t.queuePaused,true);assert.equal(t.queueHold,false);
    for(const r of receipts){assert.equal(r.cleanupConfirmed,true);assert.equal(r.nodeMode,'direct-node-v1');}
    const timed=receipts[4];assert.equal(timed.exitCode,null);assert.equal(timed.terminationReason,'stop');
    assert.equal(timed.log,'named timeout output\n\n[MuseBench] Action stopped after 1000 ms timeout.\nProject command timed out.');
    assert.match(receipts.at(-1).log,/waiting check PID [0-9]+/);
    assert.equal(receipts.at(-1).terminationReason,'stop');
    const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite'),{readOnly:true});try{
      assert.equal(JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(projectId+':'+taskId).json).text,'Please keep my draft.');
      for(const r of receipts){
        const row=db.prepare('SELECT body,status FROM captured_outputs WHERE task_id=? AND id=?').get(t.id,r.id);assert.equal(row.body,r===timed?r.log.replace('\nProject command timed out.','\n[MuseBench] Project command timed out.'):r.log);assert.equal(row.status,r.status);
        assert.ok(db.prepare("SELECT 1 FROM activity_inbox WHERE task_id=? AND source='check' AND source_id=?").get(t.id,r.id));
      }
    }finally{db.close();}
    console.log(JSON.stringify({count:receipts.length,latest:t.check.id,validation:t.validationRun.scripts}));
  }
}finally{await app.close();}
