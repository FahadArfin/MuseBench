import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {readFile} from 'node:fs/promises';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {composeChatContext} from '../../src/shared/chat-context.mjs';

const [action,dataDir,projectsDir,taskId]=process.argv.slice(2);
const opts={dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0};
const direct='Make the title purple 🟣', queued='Use the selected note 月', unknown='lose this correction';
if(action==='seed'){
  const c=await createController(opts);
  try {
    const state=c.getState(),{activeProject:p,task}=state;
    assert.equal(task.id,taskId);
    const raw=await readFile(join(p.root,'note.md'),'utf8');
    const files=[{path:'note.md',hash:createHash('sha256').update(raw).digest('hex')}];
    for(const [text,refs] of [[queued,files],[unknown,[]],['Later',[]]]){
      assert.equal((await c.dispatch({type:'queueMessage',taskId,text,files:refs,mode:'chat'})).error,null);
    }
    assert.equal((await c.dispatch({type:'saveDraft',taskId,projectId:p.id,text:direct,mode:'chat'})).error,null);
    const input=composeChatContext({task,project:p,memories:state.memories,text:queued,attachments:[{...files[0],text:raw}],history:false,nativeSession:true});
    process.stdout.write(JSON.stringify({wire:input.prompt}));
  }finally{await c.close();}
}else if(action==='verify'){
  const db=new DatabaseSync(join(dataDir,'musebench.sqlite'));
  let receipts, messages, queue;
  try {
    const app=JSON.parse(db.prepare('SELECT json FROM app WHERE id=1').get().json);
    const t=JSON.parse(db.prepare('SELECT json FROM tasks WHERE id=?').get(taskId).json);
    assert.deepEqual(app.task,t);
    assert.equal(t.nativeSession.id,'owned-parent');
    assert.equal(t.nativeSession.status,'running');
    assert.ok(!Object.hasOwn(app.drafts,t.projectId+':'+t.id));
    assert.equal(db.prepare('SELECT 1 FROM code_drafts WHERE draft_key=?').get(t.projectId+':'+t.id),undefined);
    queue=t.promptQueue;
    assert.deepEqual(queue.map(i=>i.text),[unknown,'Later']);
    assert.equal(queue[0].delivery,'unknown');assert.equal(t.queuePaused,true);assert.equal(t.queueHold,true);
    receipts=t.steeringReceipts;
    assert.deepEqual(receipts.map(r=>r.status),['rejected','accepted','accepted','unknown']);
    assert.deepEqual(receipts.map(r=>r.text),['reject this correction',direct,queued,unknown]);
    assert.ok(receipts.every(r=>r.turnId==='owned-turn'&&r.commandId[14]==='7'));
    messages=t.messages.filter(m=>[direct,queued,unknown,'reject this correction'].includes(m.text));
    assert.deepEqual(messages.map(m=>m.text),[direct,queued]);assert.deepEqual(messages[0].annotations,[]);
    assert.deepEqual(messages[1].files.map(r=>r.path),['note.md']);assert.equal(messages[1].sources[0].text,'Δ 😀\n');
    assert.equal(messages[1].sources[0].hash,messages[1].files[0].hash);
    for(const m of messages){
      const row=db.prepare('SELECT text,metadata FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,m.id);
      assert.equal(row.text,m.text);assert.equal(JSON.parse(row.metadata).turnId,m.turnId);
      assert.ok(db.prepare('SELECT count(*) n FROM history_terms WHERE task_id=? AND message_id=?').get(taskId,m.id).n);
    }
  }finally{db.close();}
  const c=await createController(opts);
  try {
    const s=c.getState();assert.deepEqual(s.task.steeringReceipts,receipts);
    assert.deepEqual(s.task.promptQueue,queue);assert.ok(s.task.messages.some(m=>m.id===messages[1].id&&m.sources[0].text==='Δ 😀\n'));
  }finally{await c.close();}
}else throw Error('unknown steering fixture operation');
