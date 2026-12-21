// Cross-language fixture driver. The Rust owner supplies its disposable roots.
import assert from 'node:assert/strict';
import {mkdir,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {localPrediction,predictionReady} from '../../src/shared/composer-predictions.mjs';
import {createController} from '../../src/controller/index.mjs';

const [action,dataDir,projectsDir,projectId,taskId]=process.argv.slice(2);
const file={path:'note.txt',hash:'a'.repeat(64)};
const journal="Journal Σ MONTH_2 İCAFÉ 月 ٣ 🌙 punctuation's";
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
if(action==='seed'){
 const dir=join(projectsDir,'atelier 月');
 await mkdir(dir);await writeFile(join(dir,'note.txt'),'fixture');
 const controller=await createController(options);
 for(const a of [{type:'openProject',path:dir},{type:'newTask',request:'Earlier chat',mode:'manual'},{type:'newTask',request:'Selected chat',mode:'manual'}]){
  const result=await controller.dispatch(a);assert.equal(result.error,null);
 }
 const {activeProject,task,tasks}=controller.getState(),owner={projectId:activeProject.id,taskId:task.id};
 await controller.saveCodeDraft({...owner,text:'Original text',mode:'chat',files:[file],images:[],annotations:[]});
 await controller.close();
 console.log(JSON.stringify({...owner,other:tasks.find(t=>t.id!==task.id).id}));
}else if(action==='empty-index'){
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'),{readOnly:true});
 assert.ok(db.prepare('SELECT id FROM app').get());db.close();
}else if(action==='change'){
 const controller=await createController(options),state=controller.getState();
 const attached=state.drafts[projectId+':'+taskId];
 assert.equal(attached.text,'Saved natively 🌙');
 assert.equal(attached.mode,'plan');
 assert.deepEqual(attached.files,[file]);
 assert.ok(Object.entries(state.drafts).some(([k,v])=>!k.endsWith(taskId)&&v.text==='Unselected original draft'));
 await controller.saveCodeDraft({projectId,taskId,text:'Earlier saved draft',mode:'chat',files:[],images:[],annotations:[]});
 await controller.close();
}else if(action==='verify'){
 // Inspect before opening the original controller, whose restore path can
 // reconstruct missing history and index records from the saved task.
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
 const task=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
 const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
 assert.deepEqual(app.task,task);assert.equal(app.tasks[0].id,taskId);assert.equal(app.tasks[0].updatedAt,task.updatedAt);
 const key=projectId+':'+taskId;
 assert.equal(app.drafts[key],undefined);
 assert.equal(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key),undefined);
 assert.equal(task.messages.at(-2).text,journal);
 for(const message of task.messages.slice(-2)){
  const row=db.prepare('SELECT role,text,metadata FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,message.id);
  const meta={id:message.id,role:message.role,at:message.at,...(message.role==='user'?{annotations:[],images:[]}:{}),captureTruncated:false};
  assert.equal(row.text,message.text);assert.deepEqual(JSON.parse(row.metadata),meta);
  const expected=new Set(message.text.toLowerCase().match(/[\p{L}\p{N}_]+/gu));
  assert.deepEqual(new Set(db.prepare('SELECT term FROM history_terms WHERE task_id=? AND message_id=?').all(taskId,message.id).map(r=>r.term)),expected);
 }
 db.close();
 const controller=await createController(options);
 const history=controller.readChatHistory({taskId,pageSize:20});
 assert.deepEqual(history.messages.slice(-2).map(m=>m.text),task.messages.slice(-2).map(m=>m.text));
 assert.ok((await controller.searchCodeChats({query:'İCAFÉ',includeArchived:false})).some(row=>row.id===taskId));
 assert.equal(controller.getState().drafts[key],undefined);
 await controller.close();
}else if(action==='verify-empty-submit'){
 const controller=await createController(options);
 const history=controller.readChatHistory({taskId,pageSize:20}).messages;
 assert.equal(history.filter(m=>m.text===journal).length,1);
 assert.equal(history.filter(m=>m.text==='Typed from an empty draft').length,1);
 assert.equal(controller.getState().drafts[projectId+':'+taskId],undefined);
 await controller.close();
}else if(action==='prediction'){
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
 const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
 const task=app.task;task.runtimeComplete=true;
 task.messages.push({id:'completed-local-reply',role:'assistant',text:'Here is the proposed plan.',at:task.updatedAt});
 app.runtime={status:'idle',pending:false};assert.equal(predictionReady(task,app.runtime),true);
 db.exec('BEGIN IMMEDIATE');db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(task),taskId);
 db.prepare('UPDATE app SET json=? WHERE id=1').run(JSON.stringify(app));db.exec('COMMIT');db.close();
 console.log(JSON.stringify(localPrediction(task)));
}else if(action==='seed-file-review'){
 const controller=await createController(options),root=controller.getState().activeProject.root;
 const body='Draft context field with independent original readback.';
 await Promise.all([writeFile(join(root,'included-file.md'),body),writeFile(join(root,'binary-file.bin'),Buffer.from([0,0xff,1])),writeFile(join(root,'large-file.txt'),'y'.repeat(24100)),writeFile(join(root,'auth.json'),'private')]);
 await mkdir(join(root,'.muse'),{recursive:true});await writeFile(join(root,'.muse','hidden-file.txt'),'private');
 await controller.saveCodeDraft({projectId,taskId,text:'Keep this draft',mode:'plan',files:[],images:[],annotations:[]});
 const owner={projectId,taskId},draftRevision=controller.readCodeDraftRevision(owner);
 const q={owner,draftRevision,selection:controller.readCodeSelection().selection,offset:0,query:'file'};
 const original=await controller.readOrdinaryDraftFiles(q);
 assert.deepEqual(original.rows.map(row=>row.path),['included-file.md']);
 await controller.close();console.log(JSON.stringify(original.rows));
}else if(action==='verify-attached'||action==='verify-detached'){
 const controller=await createController(options),state=controller.getState(),draft=state.drafts[projectId+':'+taskId];
 assert.equal(draft.text,'Keep this draft'); assert.equal(draft.mode,'plan');
 assert.equal(state.task.id,taskId);assert.deepEqual(draft.files.map(row=>row.path),action==='verify-attached'?['included-file.md']:[]);
 assert.deepEqual(draft.images,[]);assert.deepEqual(draft.annotations,[]);
 await controller.close();
}else if(action==='seed-control-text'||action==='compare-control-text'){
 const {createHistoryStore}=await import('../../src/controller/chat-history.mjs');
 const {callNativeApp}=await import('../../electron/native-mcp-server.mjs');
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite')),history=createHistoryStore(db);
 if(action==='seed-control-text'){
  history.put(taskId,{id:'wire-control-nul',role:'assistant',text:'before\x00after',at:'2026-12-01T12:11:00Z'});
  history.put(taskId,{id:'wire-control-text-one',role:'user',text:'a'.repeat(2998)+'\n🌙 end',at:'2026-12-01T12:12:00Z'});
  history.put(taskId,{id:'wire-control-text-two',role:'assistant',text:'\x7f\tfinished',at:'2026-12-01T12:13:00Z'});
  db.close();
 }else{
  const project=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
  const other=project.tasks.find(t=>t.id!==taskId).id;
  const projectPage=(args)=>{
   const page=history.page(args);
   return{taskId:args.taskId,before:page.before,total:page.total,messages:page.messages.map(m=>({
    id:m.id,role:m.role,text:m.text.replace(/[\x00-\x1f\x7f]/g,' ').slice(0,3000),truncated:m.textLength>3000,at:m.at
   }))};
  };
  const first=projectPage({taskId,limit:1}), second=projectPage({taskId,limit:1,before:first.before});
  const third=projectPage({taskId,limit:1,before:second.before});
  assert.equal(second.messages[0].text.charCodeAt(2999),0xd83c);
  assert.equal(third.messages[0].text,'before');
  db.close();
  const read=async args=>JSON.parse((await callNativeApp(dataDir,'read_chat',args)).content[0].text);
  assert.deepEqual(await read({taskId,limit:1}),first);
  assert.deepEqual(await read({taskId,limit:1,before:first.before}),second);
  assert.deepEqual(await read({taskId,limit:1,before:second.before}),third);
  await assert.rejects(read({taskId:other,limit:1}));
  await assert.rejects(read({taskId,before:'unissued-other-task-message'}));
  await assert.rejects(callNativeApp(dataDir,'navigate',{target:'work'}));
  await assert.rejects(callNativeApp(dataDir,'screenshot',{}));
 }
}else if(action==='future'){
 const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));db.exec('PRAGMA user_version=2');db.close();
}else throw Error('Unexpected action');
