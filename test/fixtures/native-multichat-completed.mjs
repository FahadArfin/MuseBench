import assert from 'node:assert/strict';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';

const [dataDir,projectsDir,projectA,chatA,turnA,projectB,chatB,turnB]=process.argv.slice(2);
if(turnA==='seed'){
 const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
 try{
  assert.equal(c.getState().task.id,chatA);
  await c.saveCodeDraft({projectId:projectA,taskId:chatA,text:'Read first simultaneous fixture Ω.',mode:'chat',files:[],images:[],annotations:[]});
 }finally{await c.close();}
 process.exit(0);
}
assert.notEqual(chatA,chatB);
assert.notEqual(turnA,turnB);
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
try {
 const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
 assert.equal(app.task.id,chatB);
 assert.equal(app.activeProject.id,projectB);
 for(const [project,task,prompt] of [[projectA,chatA,turnA],[projectB,chatB,turnB]]) {
  const read=(sql,...args)=>JSON.parse(db.prepare(sql).get(...args).json);
  const chat=read('SELECT json FROM tasks WHERE id=?',task);
  assert.equal(chat.projectId,project);
  if(task===chatB)assert.deepEqual(chat,app.task);
  const row=read('SELECT json FROM execution_receipts WHERE task_id=? AND id=?',task,prompt);
  assert.equal(row.nativeConcurrentDraft,true);
  assert.deepEqual([row.phase,row.acceptance,row.result,row.cleanup],['settled','accepted','completed','confirmed']);
  assert.equal(row.nativeRecovery.projectId,project);
  assert.equal(row.nativeRecovery.taskId,task);
  assert.equal(row.promptHash,chat.contextSummary.receipt.promptHash);
  assert.equal(chat.runs.find(run=>run.id===prompt).status,'completed');
  assert.equal(read('SELECT json FROM run_changes WHERE run_id=? AND task_id=?',prompt,task).status,'complete');
  assert.equal(app.drafts[project+':'+task],undefined);
  assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(project+':'+task),undefined);
  assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(task).n,1);
  assert.equal(chat.messages.filter(m=>m.role==='assistant'&&m.turnId===prompt&&m.text==='Pinned inert answer Ω.').length,1);
  assert.equal(app.tasks.find(summary=>summary.id===task).updatedAt,chat.updatedAt);
 }
} finally {db.close();}
const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
try{
 assert.equal(c.getState().task.id,chatB);
 for(const [task,prompt] of [[chatA,turnA],[chatB,turnB]]) {
  const history=c.readChatHistory({taskId:task,pageSize:20});
  assert.ok(history.messages.some(m=>m.role==='user'&&m.id===prompt&&m.text===(task===chatA?'Read first simultaneous fixture Ω.':'Read second simultaneous fixture Ω.')));
  assert.ok(history.messages.some(m=>m.role==='assistant'&&m.turnId===prompt&&m.text==='Pinned inert answer Ω.'));
 }
 console.log('Original controller reopened both completed histories, two exact draft removals and the foreground selection.');
}finally{await c.close();}
