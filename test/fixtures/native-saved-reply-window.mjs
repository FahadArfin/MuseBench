// Original controller produces and cold-verifies the isolated reply used by the Windows UI.
import assert from 'node:assert/strict';
import {readFile,realpath,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {createController} from '../../src/controller/index.mjs';

const [action,dir,projectId,taskId]=process.argv.slice(2);
assert(['emit','verify','emit-prediction','verify-prediction'].includes(action));
const root=await realpath(dir), target=await realpath(process.env.CARGO_TARGET_DIR);
assert.equal(path.dirname(path.dirname(root)).toLowerCase(),target.toLowerCase());
assert.equal(path.basename(path.dirname(root)),'private-window-proofs');
const prediction=action.endsWith('-prediction');
assert.match(path.basename(root),prediction?/^prediction-[a-f0-9]{32}$/:/^reply-[a-f0-9]{32}$/);
const profile=path.join(root,'disposable-profile'), dataDir=path.join(profile,'source-data');
const projectsDir=await realpath(path.join(profile,'new-projects'));
const file='reply-note.md', text=prediction?'Here is the proposed plan.':'The saved answer Ω. [Open note](reply-note.md)';
const read=async leaf=>JSON.parse(await readFile(path.join(root,'run',leaf),'utf8'));
function runtime() {
 let state={transport:'exec',status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]};
 const listeners=new Set();
 const emit=part=>{state={...state,...part};for(const observe of listeners)observe(structuredClone(state));};
 return {snapshot:()=>structuredClone(state), subscribe(fn){listeners.add(fn);return()=>listeners.delete(fn);},
  async connect(){emit({status:'idle',permissionVerified:true});}, async disconnect(){emit({status:prediction?'closed':'unavailable',permissionVerified:false,cleanup:'confirmed'});},
  async send(){emit({status:'running',runId:null,inputAccepted:false,messages:[]});emit({runId:'private-reply-turn',inputAccepted:true});},
  finish(){emit({status:'completed',messages:[{id:'reply-note',kind:'agentMessage',text}],cleanup:'confirmed'});}
 };
}
const runtimes=[];
const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,
 runtimeFactory:()=>{const peer=runtime();runtimes.push(peer);return peer;},
 discoverModels:async()=>({source:'providerCatalog',models:[]})});
const act=async action=>{const state=await c.dispatch(action);assert.equal(state.error,null);return state;};
try {
 const state=c.getState();
 if(action==='emit-prediction') {
  const work=path.join(projectsDir,'atelier 月');
  await (await import('node:fs/promises')).mkdir(work);
  await act({type:'openProject',path:work});
  await act({type:'newTask',request:'Review the plan.',mode:'muse'});
  if(!runtimes.some(r=>r.snapshot().status==='running'))await act({type:'sendMessage',text:'Review the plan.'});
  const current=runtimes.find(r=>r.snapshot().status==='running');assert.ok(current);
  current.finish();
  const s=c.getState();
  assert.equal(s.task.runtimeComplete,true);
  assert.equal(c.readChatHistory({taskId:s.task.id,pageSize:12}).messages.at(-1).text,text);
  console.log(JSON.stringify({project:s.activeProject.id,task:s.task.id}));
 }else if(action==='verify-prediction'){
  const observed=await read('observed.json');
  assert.equal(state.task.id,observed.task);
  const draft=state.drafts[state.activeProject.id+':'+state.task.id];
  assert.equal(draft.text,'Please implement the reviewed plan.');
  const history=c.readChatHistory({taskId:state.task.id,pageSize:20}).messages;
  assert.equal(history.filter(m=>m.text===draft.text).length,0);
  assert.equal(history.at(-1).id,'runtime:reply-note');
  console.log(JSON.stringify({draft:draft.text,lastReply:history.at(-1).id,sent:false}));
 }else if(action==='emit'){
  assert.equal(state.task.id,taskId);assert.equal(state.activeProject.id,projectId);
  const work=await realpath(state.activeProject.root);
  assert.equal(path.dirname(work).toLowerCase(),projectsDir.toLowerCase());
  assert.equal(c.readChatHistory({taskId,pageSize:12}).messages.some(m=>m.role==='assistant'),false);
  await act({type:'sendMessage',text:'Create the fixture note.'});
  const current=runtimes.find(r=>r.snapshot().status==='running');assert.ok(current);
  await writeFile(path.join(work,file),'# Saved reply Ω\n',{flag:'wx'});
  current.finish();
  const message=c.readChatHistory({taskId,pageSize:12}).messages.find(m=>m.id==='runtime:reply-note');
  assert.equal(message.text,text);assert.ok(message.turnId);
  const deadline=Date.now()+8000;let capture;
  do {capture=await c.inspectRunChanges({taskId,runId:message.turnId});if(capture.status==='complete')break;await delay(35);}while(Date.now()<deadline);
  assert.equal(capture.status,'complete');assert.ok(capture.files.some(f=>f.path===file));
  await act({type:'disconnectMuse'});
  console.log(JSON.stringify({projectId,taskId,run:message.turnId,message:message.id,file}));
 }else{
  const observed=await read('observed.json');
  assert.equal(state.task.id,observed.child);assert.equal(state.activeProject.id,observed.project);
  assert.equal(state.task.chatRelation.kind,'fork');assert.equal(state.task.chatRelation.parentTaskId,observed.task);
  assert.equal(state.task.chatRelation.messageId,'runtime:reply-note');
  for(const id of [observed.task,observed.child]){
   assert.ok(c.readChatHistory({taskId:id,pageSize:24}).messages.some(m=>m.role==='assistant'&&m.text===text));
  }
  console.log(JSON.stringify({originalTask:observed.task,fork:observed.child,originalReply:state.task.chatRelation.messageId,actions:observed.actions}));
 }
}finally{await c.close();}
