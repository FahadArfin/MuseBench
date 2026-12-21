import assert from 'node:assert/strict';
import {mkdir,writeFile,readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createHash} from 'node:crypto';
import {createController} from '../../src/controller/index.mjs';
const [action,dataDir,projectsDir,...args]=process.argv.slice(2);
const opts={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
if(action==='seed'){
 const c=await createController(opts),projects=[],chats=[];
 for(const name of ['premier 月','deuxième']){
  const dir=join(projectsDir,name);await mkdir(dir);
  await writeFile(join(dir,'package.json'),JSON.stringify({name,scripts:{hello:'node hello.js'}}));
  await writeFile(join(dir,'note.md'),'Δ 😀\n');
  await c.dispatch({type:'openProject',path:dir});
  for(const request of ['Earlier','Recent']){
   const state=await c.dispatch({type:'newTask',request:name+' '+request,mode:'manual'});
   assert.equal(state.error,null);chats.push(state.task.id);
  }
  projects.push(c.getState().activeProject.id);
 }
 await c.close();console.log(JSON.stringify({projects,chats}));
}else if(action==='changed'){
 await writeFile(join(projectsDir,'premier 月','unseen.md'),'Source changed after review');
}else if(action==='verify'){
 const [project,chat,first,muse]=args;
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
 const state=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
 assert.equal(state.task.id,chat);assert.equal(state.task.projectId,project);
 assert.equal(state.task.mode,'manual');assert.equal(state.task.request,'Native chat 月');
 assert.equal(state.activeProject.name,'Project 月');assert.equal(state.activeProject.instructions,'Build this.\n\nContext:\nUse fixtures.');
 assert.equal(state.projects.filter(p=>p.id===project).length,1);assert.deepEqual(state.task,JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(chat).json));
 const raw=await readFile(join(state.activeProject.root,'README.md'),'utf8');
 assert.equal(raw,'# Project 月\n\nBuild this.\n\nContext:\nUse fixtures.\n');
 const hash=createHash('sha256').update(raw).digest('hex');
 assert.equal(await readFile(join(dataDir,'source-objects',hash),'utf8'),raw);
 const baseline=db.prepare('SELECT revision,json FROM baselines WHERE task_id=?').get(chat);
 assert.deepEqual(JSON.parse(baseline.json),{'README.md':{hash,size:Buffer.byteLength(raw),binary:false,object:hash,text:raw}});
 assert.equal(baseline.revision,createHash('sha256').update('README.md\0'+hash+'\0').digest('hex'));
 for(const m of state.task.messages){
  const stored=db.prepare('SELECT role,text,metadata FROM chat_history WHERE task_id=? AND message_id=?').get(chat,m.id);
  assert.equal(stored.text,m.text);assert.equal(stored.role,'system');assert.deepEqual(JSON.parse(stored.metadata),{id:m.id,at:m.at,role:'system',captureTruncated:false});
 }
 assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(chat).n,0);
 const offline=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(muse).json);
 assert.equal(offline.mode,'muse');assert.deepEqual(offline.runs,[]);
 assert.equal(offline.messages.length,2);assert.match(offline.messages[0].text,/^Muse chat started\./);
 assert.equal(db.prepare('SELECT title FROM analytics_chats WHERE task_id=?').get(muse).title,'Offline Muse');
 for(const table of ['analytics_events','execution_receipts']){
  assert.equal(db.prepare('SELECT count(*) AS n FROM '+table+' WHERE task_id=?').get(muse).n,0);
 }
 db.close();
 const c=await createController(opts);
 assert.equal(c.getState().error,null);assert.equal(c.getState().task.id,chat);
 assert.deepEqual(c.getState().task.changes,[]);
 assert.equal((await c.dispatch({type:'selectTask',id:first})).task.id,first);
 const reopened=await c.dispatch({type:'selectTask',id:chat});
 assert.equal(reopened.error,null);assert.equal(reopened.task.id,chat);assert.equal(reopened.task.revision,baseline.revision);
 await c.close();
}else if(action==='archived'||action==='roundtrip'){
 const [muse,manual]=args;
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
 const store=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(muse).json);
 assert.equal(store.archived,action==='archived');assert.equal(store.title,'Renamed 月');
 assert.equal(db.prepare('SELECT title FROM analytics_chats WHERE task_id=?').get(muse).title,store.title);
 if(action==='archived'){assert.equal(store.pinned,false);assert.ok(Number.isFinite(Date.parse(store.archivedAt)));assert.ok(store.queueHold&&store.queuePaused);}
 assert.equal(db.prepare('SELECT count(*) AS n FROM execution_receipts WHERE task_id=?').get(muse).n,0);
 db.close();
 const c=await createController(opts);
 const hits=c.searchCodeChats({query:'needle-σ',includeArchived:true});
 assert.ok(hits.some(h=>h.id===manual&&h.snippet==='Needle-Σ project journal'));
 assert.equal(c.searchCodeChats({query:'Renamed 月',includeArchived:false}).some(h=>h.id===muse),action!=='archived');
 if(action==='roundtrip'){
  assert.equal(c.getState().task.id,muse);
  assert.equal((await c.dispatch({type:'renameTask',id:muse,title:'Original rename'})).error,null);
  assert.equal((await c.dispatch({type:'setTaskFlags',id:manual,archived:false})).error,null);
 }
 await c.close();
}else throw Error('Unexpected action');
