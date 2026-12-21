import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {EventEmitter} from 'node:events';
import {mkdir,readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {restoreRuns} from '../../src/shared/activity.mjs';
import {createNativeControlService} from '../../electron/native-control-service.mjs';
import {callNativeApp} from '../../electron/native-mcp-server.mjs';

const [action,dataDir,projectsDir]=process.argv.slice(2);
const options={dataDir,projectsDir,newProjectsDir:projectsDir,executionPolicy:'ordinary-code-only-v1',schedulePollMs:0};
const dbPath=join(dataDir,'musebench.sqlite'),expectedPath=join(projectsDir,'fixture-status-oracle.json');
const contents=Object.assign(new EventEmitter(),{isDestroyed:()=>false,isCrashed:()=>false});
const window=Object.assign(new EventEmitter(),{webContents:contents,isVisible:()=>true,isMinimized:()=>false});
if(action==='seed'){
  const original=await createController(options);
  const projects=[];
  try {
    for(const name of ['Earlier','Selected']){
      const dir=join(projectsDir,name);await mkdir(dir);
      assert.equal((await original.dispatch({type:'openProject',path:dir})).error,null);
      const s=await original.dispatch({type:'newTask',request:name,mode:'manual'});
      assert.equal(s.error,null);projects.push(s.activeProject.id);
    }
  }finally{await original.close();}
  const db=new DatabaseSync(dbPath);
  const now=new Date(Date.now()-86_400_000).toISOString(),second=new Date(Date.now()-3_600_000).toISOString();
  try {
    const template=JSON.parse(db.prepare('SELECT json FROM tasks ORDER BY rowid DESC LIMIT 1').get().json);
    const insert=db.prepare('INSERT INTO tasks(id,json) VALUES(?,?)');
    for(let i=0;i<112;i++){
      const id=randomUUID(),projectId=projects[i%2],title=i===111?'a'.repeat(239)+'😀':i===110?'before\u0000after\tline\u007fend':`Chat ${i}`;
      const row={...template,id,projectId,title,request:'PRIVATE REQUEST BODY',messages:[],updatedAt:i%3===0?second:now,createdAt:now,archived:i%5===0,archivedAt:i%5===0?now:null};
      insert.run(id,JSON.stringify(row));
    }
    const orphan={...template,id:randomUUID(),projectId:randomUUID(),title:'Unrelated project',updatedAt:'2034-04-07T07:08:09.000Z'};
    insert.run(orphan.id,JSON.stringify(orphan));
  }finally{db.close();}
  const c=await createController(options);
  const service=createNativeControlService({app:{getVersion:()=> 'fixture',isPackaged:false},window,controller:c,personal:{snapshot:()=>({})},renderer:{close(){}}});
  try {
    const {content}=await service.call('app_status',{});
    const status=JSON.parse(content[0].text);
    assert.equal(status.chatsTruncated,true);assert.equal(status.chats.length,100);
    assert.ok(status.chats.some(row=>row.title.charCodeAt(239)===0xd83d));
    assert.ok(status.chats.some(r=>r.title==='before after line end'));
    assert.ok(status.chats.some(r=>r.archived));
    assert.equal(new Set(status.chats.map(r=>r.projectId)).size,2);
    await writeFile(expectedPath,JSON.stringify(status.chats));
    const state=c.getState();process.stdout.write(JSON.stringify({project:state.activeProject.id,task:state.task.id,parked:status.chats.find(r=>r.title==='Chat 108')}));
  }finally{service.close();await c.close();}
  // The original cold controller interrupts all live rows. Record the fixture's
  // new, held run after that cold read, using the original live normalizer.
  const live=new DatabaseSync(dbPath);
  try {
    const id='owned-parked-run';
    const runs=restoreRuns([{id,promptId:id,prompt:'PRIVATE REQUEST BODY',runId:null,
      status:'working',startedAt:new Date().toISOString(),activities:[]}],{interrupt:false});
    assert.equal(runs[0]?.status,'working');
    assert.equal(live.prepare("UPDATE tasks SET json=json_set(json,'$.runs',json(?)) WHERE json->>'$.title'='Chat 108'").run(JSON.stringify(runs)).changes,1);
  }finally{live.close();}
}else if(action==='read'||action==='owned'){
  const result=await callNativeApp(dataDir,'app_status',{});
  const status=JSON.parse(result.content[0].text);
  assert.ok(!JSON.stringify(status).includes('PRIVATE REQUEST BODY'));
  assert.equal(status.chatsScope,'all-admitted-projects');
  assert.equal(status.chatsTruncated,true);
  const expected=JSON.parse(await readFile(expectedPath,'utf8'));
  const selected=expected.find(row=>row.id===status.selectedTaskId);assert.ok(selected);
  assert.equal(Object.hasOwn(status,'heldChatActivity'),false);
  if(action==='owned'){selected.status='running';expected.find(r=>r.title==='Chat 108').status='waiting';}
  assert.deepEqual(status.chats,expected);
}else if(action==='fallback'){
  const db=new DatabaseSync(dbPath);
  try{db.exec("UPDATE tasks SET json=json_set(json,'$.updatedAt','April 6, 2032') WHERE rowid=(SELECT max(rowid)-1 FROM tasks)");}finally{db.close();}
  const result=await callNativeApp(dataDir,'app_status',{});
  assert.equal(JSON.parse(result.content[0].text).chatsScope,'current-project-unarchived-sidebar');
}else if(action==='stale'){
  await assert.rejects(callNativeApp(dataDir,'app_status',{}));
}else throw Error('Unknown native status fixture action');
