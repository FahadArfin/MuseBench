import assert from 'node:assert/strict';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createExecutionLedger} from '../../src/controller/execution-ledger.mjs';
const [action,dataDir,projectsDir,parentId,scope]=process.argv.slice(2);
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
const row=id=>JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(id).json);
const app=()=>JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
const prompts=['50dacbf7-c815-4975-8bda-bf6f3e859390','6353fe15-eac2-4915-8253-c3e3e79513de'];
const replies=['old-response-one','old-response-two'];
const turns=['fork-turn-one','fork-turn-two'];
const texts=[['First saved user note Δ','First saved response 🟣'],['Next original user draft 月','Second saved response']];
let selectedId;
try{
 if(action==='seed'){
   const t=row(parentId),state=app(),at='2026-11-05T13:14:15.000Z';
   assert.equal(t.id,state.task.id);
   const execution=createExecutionLedger(db);
   db.exec('BEGIN IMMEDIATE');
   t.nativeSession={id:'owned-parent',root:state.activeProject.root,transport:'msp',seeded:true,status:'ready',fullAccess:true,workspaceTools:false};
   if(scope!=='fork-lost-leave') t.forkReceipts=[{sessionId:'owned-parent',commandId:'019acc17-57c3-730f-a838-84c9ee44b200',status:'released',at,
     childSessionId:'prior-child',leaveCommandId:'019acc17-57c3-730f-a838-84c9ee44b201',release:{outcome:'released',viewCursor:'prior-cursor'}}];
   t.runs=[];
   for(let i=0;i<2;i++){
     const id=prompts[i],turn=turns[i],text=texts[i][0];
     t.runs.push({id,promptId:id,prompt:text,runId:turn,ownedRunIds:[turn],status:'completed',startedAt:at,endedAt:at,reason:'',activities:[],visuals:[],visualsTruncated:false,truncated:false});
     execution.begin(parentId,{id,promptHash:'synthetic',revision:t.baselineRevision,nativeSessionId:'owned-parent',runId:turn,processId:null});
     execution.patch(id,{phase:'settled',result:'completed',acceptance:'accepted',cleanup:'confirmed'});
     for(const [messageId,role,body] of [[id,'user',text],[replies[i],'assistant',texts[i][1]]]){
       const m={id:messageId,role,text:body,at,outcome:'completed',...(role==='assistant'?{turnId:id}:{files:[],images:[],annotations:[]})};
       t.messages.push(m);
       const {text:_text,files:_refs,...metadata}=m;
       db.prepare('INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,?,?,?)').run(parentId,messageId,role,body,JSON.stringify({...metadata,captureTruncated:false}));
     }
   }
   db.prepare('UPDATE tasks SET json=? WHERE id=?').run(JSON.stringify(t),parentId);
   db.prepare("UPDATE app SET json=json_set(json,'$.task',json(?)) WHERE id=1").run(JSON.stringify(t));db.exec('COMMIT');
 }else{
   const state=app(),parent=row(parentId),r=parent.forkReceipts.at(-1);
   assert.equal(r.sessionId,'owned-parent');assert.equal(r.lastTurnId,'fork-turn-one');assert.equal(r.commandId[14],'7');
   if(scope==='late'){assert.equal(r.leaveCommandId,undefined);assert.match(r.reason,/arrived after/);}else{assert.equal(r.leaveCommandId[14],'7');}
   assert.notEqual(r.commandId,r.leaveCommandId);assert.equal(r.childSessionId,'verified-fork-child');
   const children=db.prepare("SELECT id FROM tasks WHERE json_extract(json,'$.forkedFrom')=?").all(parentId);
   if(scope!=='child'){
     assert.equal(r.status,'unknown');assert.equal(children.length,0);assert.equal(state.task.id,parentId);selectedId=parentId;
   }else{
     assert.equal(parent.forkReceipts.length,2);assert.equal(parent.forkReceipts[0].childSessionId,'prior-child');
     assert.equal(r.status,'released');assert.deepEqual(r.release,{outcome:'released',viewCursor:'release-cursor'});assert.equal(children.length,1);
     const child=row(children[0].id);selectedId=child.id;
     assert.deepEqual(state.task,child);assert.equal(child.title,'Fork - '+parent.title);assert.equal(child.requestOrigin,'history');
     assert.equal(child.chatRelation.parentTaskId,parentId);assert.equal(child.chatRelation.context,'native');assert.equal(child.chatRelation.messageId,prompts[1]);
     assert.deepEqual(child.nativeSession,{...parent.nativeSession,id:r.childSessionId,seeded:true,status:'ready'});
     assert.deepEqual(child.forkReceipts,[r]);assert.deepEqual(child.runOptions,parent.runOptions);
     assert.deepEqual(child.messages.map(m=>m.text),[...texts[0],'Native conversation fork. Its saved history resumes independently after normal connection and tool review.']);
     assert.deepEqual(child.messages.map(m=>m.role),['user','assistant','system']);
     for(const m of child.messages){assert.ok(!parent.messages.some(v=>v.id===m.id));assert.ok(!Object.hasOwn(m,'turnId'));
       assert.equal(db.prepare('SELECT text FROM chat_history WHERE task_id=? AND message_id=?').get(child.id,m.id).text,m.text);}
     assert.equal(db.prepare('SELECT count(*) n FROM chat_history WHERE task_id=?').get(child.id).n,3);
     assert.equal(db.prepare("SELECT count(*) n FROM analytics_events WHERE task_id=? AND kind='messages'").get(child.id).n,0);
     const draft=JSON.parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(child.projectId+':'+child.id).json);
     assert.equal(draft.text,texts[1][0]);assert.deepEqual(draft,state.drafts[child.projectId+':'+child.id]);
     assert.equal(state.tasks[0].id,child.id);assert.deepEqual(state.tasks[0].chatRelation,child.chatRelation);
     assert.equal(db.prepare('SELECT revision FROM baselines WHERE task_id=?').get(child.id).revision,child.baselineRevision);
   }
 }
}finally{db.close();}
if(action==='verify'){
 const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0});
 try{const state=c.getState();assert.equal(state.task.id,selectedId);
   if(scope!=='child'){assert.equal(state.task.forkReceipts.at(-1).status,'unknown');assert.ok(!state.tasks.some(v=>v.chatRelation?.parentTaskId===parentId));}
   else{assert.equal(state.task.nativeSession.id,'verified-fork-child');assert.deepEqual(state.task.messages.map(m=>m.role),['user','assistant','system']);
     assert.equal(state.drafts[state.activeProject.id+':'+selectedId].text,texts[1][0]);}
 }finally{await c.close();}
}
