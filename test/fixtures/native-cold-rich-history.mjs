import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createHistoryStore} from '../../src/controller/chat-history.mjs';
const [dataDir,projectsDir]=process.argv.slice(2);
const projectPath=join(projectsDir,'Saved rich chat');await mkdir(projectPath);
const source='Saved source before edits 🪻\n';const path='notes.txt';
await writeFile(join(projectPath,path),source);
const files=[{path,hash:createHash('sha256').update(source).digest('hex')}];
const annotations=[{id:'saved-note',page:'https://example.invalid/page',target:{selector:'html > body > main',tag:'main',text:'Saved',title:'Review target',rect:{x:0,y:0,width:1,height:1}},note:'Make the caption readable'}];
function inert(){
 let state={status:'unavailable',transport:'exec',permissionVerified:false,cleanup:'confirmed',messages:[]};
 const listeners=new Set(),emit=v=>{Object.assign(state,v);for(const f of listeners)f(state);};
 return {snapshot:()=>structuredClone(state),subscribe(f){listeners.add(f);return()=>listeners.delete(f);},
  async connect(){emit({status:'idle',permissionVerified:true});},async send(){emit({status:'running',runId:null,inputAccepted:false});emit({runId:'retained-proof',inputAccepted:true});},
  finish(){emit({status:'completed',cleanup:'confirmed',messages:[{id:'rich-proof-response',kind:'agentMessage',text:'Saved reply.'}]});},
  async disconnect(){emit({status:'unavailable',permissionVerified:false,cleanup:'confirmed'});}};
}
const peers=[];const c=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,runtimeFactory(){const p=inert();peers.push(p);return p;}});
let taskId,messageId,reference;
try {
 await c.dispatch({type:'openProject',path:projectPath});
 const state=await c.dispatch({type:'newTask',request:'Rich saved conversation',mode:'muse'});taskId=state.task.id;
 reference=await c.importImage({taskId,projectId:state.activeProject.id,name:'screen.png',dataUrl:'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l9sAAAAASUVORK5CYII='});
 const sent=await c.dispatch({type:'sendMessage',text:'Look at this source and screen.',files,images:[reference],annotations});
 assert.equal(sent.error,null);const m=sent.task.messages.find(m=>m.text==='Look at this source and screen.');assert.ok(m);
 assert.deepEqual(m.files,files);assert.deepEqual(m.images,[reference]);assert.equal(m.sources[0].text,source);messageId=m.id;
 peers.find(p=>p.snapshot().status==='running').finish();await new Promise(r=>setImmediate(r));
}finally{await c.close();}
await writeFile(join(projectPath,path),'The workspace file has different text now.');
const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
try{
 const history=createHistoryStore(db),at='2026-11-05T15:00:00.000Z';
 for(let i=0;i<531;i++)history.put(taskId,{id:'earlier-'+i,role:'assistant',at,text:'Saved row '+i});
 const body='A'.repeat(11999)+'🌙'+'after before'+'深'.repeat(140000);
 history.put(taskId,{id:'long-text',role:'assistant',at,text:body});
 history.put(taskId,{id:'original-nul',role:'assistant',at,text:'Original prefix\0trailing stored text'});
 history.put(taskId,{id:'truncated-reply',role:'assistant',at,text:'Retained prefix'});
 db.prepare("UPDATE chat_history SET metadata=json_set(metadata,'$.captureTruncated',json('true')) WHERE task_id=? AND message_id='truncated-reply'").run(taskId);
 history.put(taskId,{id:'bad-attachment',role:'user',at,text:'Readable despite damaged attachment'});
 db.prepare("UPDATE chat_history SET metadata=json_set(metadata,'$.files',json(?),'$.images',json(?)) WHERE task_id=? AND message_id='bad-attachment'").run(JSON.stringify([{path:'../forbidden',hash:files[0].hash}]),JSON.stringify([{id:'not-a-hash',name:'unsafe'}]),taskId);
 const latest=history.page({taskId}).messages.map(m=>m.id);
 const rich=history.page({taskId,messageId}).messages[0];assert.deepEqual(rich.images,[reference]);assert.deepEqual(rich.annotations,annotations);
 const part=offset=>{const m=history.page({taskId,messageId:'long-text',offset}).messages[0];return {size:m.textLength,first:m.text.charCodeAt(0),last:m.text.charCodeAt(m.text.length-1)};};
 console.log(JSON.stringify({taskId,messageId,projectId:JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json).projectId,replySha256:createHash('sha256').update(body).digest('hex'),source,hash:files[0].hash,image:reference,latest,originalNul:history.page({taskId,messageId:'original-nul'}).messages[0].text,part0:part(0),part1:part(12000),total:history.page({taskId}).total}));
}finally{db.close();}
