// Original-controller seed and cold readback for a disposable native goal run.
// Usage: seed DATA PROJECTS TASK; verify DATA PROJECTS TASK RECEIPT ANSWER.
import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createHash} from 'node:crypto';
import {checkDiagnostics} from '../../src/shared/validation.mjs';
import {goalDecision} from '../../src/shared/goal-driver.mjs';

const [action,dataDir,projectsDir,taskId,receiptId,answer]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const objective='Review the local fixture and verify its saved check Ω.';
const draft='R115 retained goal draft Ω';
const script='r115-goal-check';
const marker='R115_GOAL_CHECK_OK';

if(action==='seed'){
 const c=await createController(options);
 try{
  const {task,activeProject:project}=c.getState();
  assert.equal(task?.id,taskId);assert.equal(task.mode,'muse');assert.equal(task.nativeSession??null,null);
  // Accept only a newly allocated project or the exact synthetic navigation fixture.
  const packagePath=join(project.root,'package.json');
  const old=await readFile(packagePath,'utf8').catch(e=>{if(e.code==='ENOENT')return null;throw e;});
  let pkg={name:'native-goal-fixture',private:true,scripts:{}};
  if(old!==null){assert.equal(old,JSON.stringify({name:'deuxième',scripts:{hello:'node hello.js'}}));pkg=JSON.parse(old);}
  pkg.scripts[script]='node goal-check.cjs';
  await writeFile(packagePath,JSON.stringify(pkg,null,2)+'\n',{flag:old===null?'wx':'r+'});
  await writeFile(join(project.root,'goal-check.cjs'),`console.log('${marker}');\n`,{flag:'wx'});
  for(const input of [
   {type:'refresh'},
   {type:'saveValidationProfile',projectId:project.id,scripts:[script]},
   {type:'setGoal',objective,status:'active'},
  ]){const result=await c.dispatch(input);assert.equal(result.error,null,`${input.type}: ${result.error}`);}
  await c.saveCodeDraft({projectId:project.id,taskId,text:draft,mode:'chat',files:[],images:[],annotations:[]});
  const state=c.getState();assert.deepEqual(state.activeProject.validationScripts,[script]);
  assert.equal(state.task.goal.objective,objective);assert.equal(state.task.goal.driver.armed,false);
  console.log(JSON.stringify({project:project.id,task:taskId,root:project.root,objective,script,marker,draft,goal:state.task.goal}));
 }finally{await c.close();}
}else if(action==='verify'){
 assert.ok(receiptId);assert.equal(typeof answer,'string');
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
 let projectId,task,receipt,check,output;
 try{
  task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  projectId=task.projectId;assert.equal(app.activeProject.id,projectId);assert.deepEqual(app.task,task);
  assert.deepEqual(app.activeProject.validationScripts,[script]);
  const stored=JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(`${projectId}:${taskId}`).json);
  assert.equal(stored.text,draft);assert.equal(stored.mode,'chat');assert.deepEqual(stored.files,[]);assert.deepEqual(stored.images,[]);assert.deepEqual(stored.annotations,[]);
  receipt=JSON.parse(db.prepare('SELECT json FROM execution_receipts WHERE id=? AND task_id=?').get(receiptId,taskId).json);
  assert.equal(receipt.phase,'settled');assert.equal(receipt.result,'completed');assert.equal(receipt.acceptance,'accepted');
  const run=task.runs.find(r=>r.id===receiptId||r.promptId===receiptId);assert.equal(run?.status,'completed');
  assert.equal(task.messages.filter(m=>m.role==='assistant').at(-1)?.text,answer);
  check=task.check;assert.equal(check.script,script);assert.equal(check.status,'passed');assert.equal(check.exitCode,0);assert.equal(check.cleanupConfirmed,true);assert.ok(check.log.includes(marker));
  assert.equal(task.validationRun.status,'passed');assert.deepEqual(task.validationRun.scripts,[script]);assert.equal(task.validationRun.index,0);assert.equal(check.revision,task.validationRun.revision);
  assert.ok(task.checkReceipts.some(r=>r.id===check.id&&r.status==='passed'&&r.revision===check.revision&&r.log.includes(marker)));
  output=db.prepare('SELECT status,body FROM captured_outputs WHERE task_id=? AND id=?').get(taskId,check.id);assert.equal(output.status,'passed');assert.ok(output.body.includes(marker));
  const driver=task.goal.driver;assert.equal(task.goal.objective,objective);assert.equal(driver.armed,false);assert.equal(driver.phase,'checking');assert.equal(driver.reason,'Checks passed; review the result');
  assert.equal(goalDecision({...driver,armed:true},{validation:'passed',now:driver.deadline-1}).reason,driver.reason);
  assert.equal(task.nativeSession??null,null);
 }finally{db.close();}
 const c=await createController(options);
 try{
  const state=c.getState();assert.equal(state.task.id,taskId);assert.equal(state.activeProject.id,projectId);
  assert.equal(state.task.check.status,'passed');assert.equal(state.task.goal.driver.armed,false);
  const history=c.readChatHistory({taskId,pageSize:20});assert.ok(history.messages.some(m=>m.role==='assistant'&&m.text===answer));
  console.log(JSON.stringify({project:projectId,task:taskId,receipt:receipt.id,check:{id:check.id,status:check.status,revision:check.revision,exitCode:check.exitCode,marker},validation:task.validationRun,driver:task.goal.driver,draftRetained:true,outputStatus:output.status}));
 }finally{await c.close();}
}else if(action==='fail-check' || action==='verify-paused'){
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
 try{
  const t=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
  assert.equal(t.goal.objective,objective);
  const p=JSON.parse(db.prepare('SELECT json FROM projects WHERE id=?').get(t.projectId).json);
  const file=join(p.root,'goal-check.cjs');
  if(action==='fail-check'){
   assert.equal(await readFile(file,'utf8'),`console.log('${marker}');\n`);
   await writeFile(file,"console.log('src/entry.ts:3:4: error Fixture validation failed');process.exitCode=7;\n");
 }else{
   const reason=receiptId, driver=t.goal.driver;
   assert.equal(driver.armed,false);assert.equal(driver.reason,reason);
   if(reason==='Repeated identical validation failure'){
    assert.equal(driver.rounds,2);assert.equal(driver.repeatedFailures,2);
    assert.equal(driver.lastFailure,createHash('sha256').update(script+'\n'+JSON.stringify(checkDiagnostics(t.check.log))).digest('hex'));
    assert.equal(t.check.exitCode,7);assert.equal(t.validationRun.status,'failed');
    assert.ok(t.messages.some(m=>m.role==='user' && m.text.includes('Validation failed ('+script+')') && m.text.includes('Fixture validation failed')));
   }
   assert.equal(JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(t.projectId+':'+taskId).json).text,draft);
  }
  console.log(JSON.stringify({taskId,reason:t.goal.driver.reason,turns:t.runs.length}));
 }finally{db.close();}
}else throw Error('Unknown goal continuation fixture action.');
