import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';

const [op,dataDir,projectsDir,...args]=process.argv.slice(2);
const config={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0};
const text='Line 𐐷 from the review\n';
const file={path:'notes.txt',hash:createHash('sha256').update(text).digest('hex')};
if(op==='seed'){
 const dir=join(projectsDir,'Relations π');await mkdir(dir);await writeFile(join(dir,file.path),text);
 const c=await createController(config);
 const dispatch=async a=>{const s=await c.dispatch(a);assert.equal(s.error,null);return s;};
 try{
  const otherDir=join(projectsDir,'Other project');await mkdir(otherDir);
  await writeFile(join(otherDir,'package.json'),JSON.stringify({name:'foreign-project',scripts:{inspect:'node inspect.js'}}));
  await dispatch({type:'openProject',path:otherDir});
  const foreign=await dispatch({type:'newTask',request:'Native inactive parent',mode:'manual'});
  const other=foreign.activeProject.id,otherTask=foreign.task.id;
  await dispatch({type:'openProject',path:dir});
  let s=await dispatch({type:'newTask',request:'Parked prompts',mode:'muse'});
  const project=s.activeProject.id,queue=s.task.id;
  for(let i=0;i<2;i++)await dispatch({type:'queueMessage',text:'  Queued plan 月  ',mode:'plan',files:[file]});
  await c.saveCodeDraft({projectId:project,taskId:queue,text:'Unrelated current draft',mode:'chat',files:[],images:[],annotations:[]});
  s=await dispatch({type:'newTask',request:'Independent manual context',mode:'manual'});
  const manual=s.task.id;
  await dispatch({type:'sendMessage',text:'First saved note 🌙'});
  s=await dispatch({type:'sendMessage',text:'Next cut Δ'});
  const cut=s.task.messages.find(m=>m.role==='user'&&m.text==='Next cut Δ').id;
  await c.saveCodeDraft({projectId:project,taskId:manual,text:'Original manual draft',mode:'chat',files:[],images:[],annotations:[]});
  console.log(JSON.stringify({project,manual,queue,cut,other,otherTask,updated:s.tasks.find(t=>t.id===otherTask).updatedAt}));
 }finally{await c.close();}
}else{
 const [project,manual,queue,cut,fork,side,sibling,moved,other,otherTask,foreignChild]=args;
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
 const task=id=>JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
 const draft=id=>{const r=db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(project+':'+id);return r&&JSON.parse(r.json);};
 const shape=t=>({request:t.request,title:t.title,origin:t.requestOrigin,mode:t.mode,
  relation:[t.chatRelation.kind,t.chatRelation.context,t.chatRelation.parentTaskId,t.chatRelation.parentTitle,t.chatRelation.messageId??null],
  options:t.runOptions,messages:JSON.parse(JSON.stringify(t.messages.map(({id,at,...m})=>m))),
  forkedFrom:t.forkedFrom??null,native:t.nativeSession??null});
 const expected=shape(task(fork)),queuedShape=shape(task(moved)),foreignShape=shape(task(foreignChild));
 try{
  const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  assert.deepEqual(app.task,task(foreignChild));assert.equal(app.activeProject.id,other);assert.equal(app.activeProject.scripts.inspect,'node inspect.js');
  assert.equal(task(foreignChild).forkedFrom,otherTask);assert.equal(task(foreignChild).projectId,other);
  assert.equal(task(fork).chatRelation.messageId,cut);assert.equal(task(fork).requestOrigin,'initial');
  assert.equal(task(fork).chatRelation.context,'retained');assert.equal(task(fork).mode,'manual');
  assert.equal(draft(fork).text,'Next cut Δ');assert.equal(draft(manual).text,'Original manual draft');
  assert.ok(task(fork).messages.some(m=>m.role==='user'&&m.text==='First saved note 🌙'));assert.ok(!task(fork).messages.some(m=>m.text==='Next cut Δ'));
  const originalIds=new Set(task(manual).messages.map(m=>m.id));
  for(const m of task(fork).messages){assert.ok(!originalIds.has(m.id));assert.equal(db.prepare('SELECT text FROM chat_history WHERE task_id=? AND message_id=?').get(fork,m.id).text,m.text);}
  assert.equal(db.prepare('SELECT count(*) n FROM analytics_events WHERE task_id=?').get(fork).n,0);
  for(const id of [side,sibling]){assert.equal(task(id).chatRelation.parentTaskId,fork);assert.equal(task(id).chatRelation.context,'fresh');assert.equal(task(id).messages.length,0);if(id===side)assert.equal(draft(id),undefined);else assert.equal(draft(id).text,'Linked opening Σ\nwith a second line');}
  assert.deepEqual(draft(moved).files,[file]);assert.equal(draft(moved).mode,'plan');assert.equal(draft(moved).text,'Queued plan 月');
  assert.equal(task(moved).chatRelation.parentTaskId,queue);assert.equal(task(moved).messages.length,0);assert.equal(task(queue).promptQueue.length,1);
  assert.equal(task(queue).queuePaused,true);assert.equal(task(queue).queueHold,true);assert.equal(draft(queue).text,'Unrelated current draft');
 }finally{db.close();}
 const c=await createController(config);
 const dispatch=async a=>{const s=await c.dispatch(a);assert.equal(s.error,null);return s;};
 try{
  assert.equal(c.getState().task.id,foreignChild);
  await dispatch({type:'selectTask',id:manual});const source=(await dispatch({type:'forkTask',taskId:manual,messageId:cut})).task;
  assert.deepEqual(shape(source),expected);
  await dispatch({type:'selectTask',id:queue});const row=c.getState().task.promptQueue[0];
  const counterpart=await dispatch({type:'openQueuedSideChat',taskId:queue,id:row.id,expectedRevision:row.revision??0});
  assert.deepEqual(shape(counterpart.task),queuedShape);
  const fresh=counterpart.drafts[project+':'+counterpart.task.id];assert.deepEqual(fresh.files,[file]);assert.equal(fresh.mode,'plan');
  const localSide=await dispatch({type:'createSideChat',taskId:side,text:'Linked opening Σ\nwith a second line'});assert.equal(localSide.task.chatRelation.parentTaskId,fork);assert.equal(localSide.drafts[project+':'+localSide.task.id].text,'Linked opening Σ\nwith a second line');
  const fromOther=await dispatch({type:'forkTask',taskId:otherTask});assert.equal(fromOther.activeProject.id,other);assert.deepEqual(shape(fromOther.task),foreignShape);
 }finally{await c.close();}
}
