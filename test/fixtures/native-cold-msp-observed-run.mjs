// Compare a native reconnect with an independent run through the original JS controller.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {copyFile, mkdtemp, readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {DatabaseSync} from 'node:sqlite';
import {createController} from '../../src/controller/index.mjs';
import {createRunChangeStore} from '../../src/controller/run-changes.mjs';
import {readRetainedCheckpoint,retainedFixtureRoots} from './native-retained-checkpoint.mjs';

const [action,inputData,inputProjects,taskId]=process.argv.slice(2);
const {dataDir,projectsDir,base}=await retainedFixtureRoots(inputData,inputProjects,taskId);
const originalDB=join(dataDir,'musebench.sqlite'), seedCopy=join(base,'original-observed-'+taskId+'.sqlite');
const specFile=join(base,'original-observed-'+taskId+'.json');
const session='owned-parent',turn='owned-turn',promptId='75a32058-cd31-4679-9787-2cae4b0b835b';
const item='resumed-answer', assistant='runtime:'+item, text='Retained original user prompt';
const whole='Resumed Ω complete.', interim='Resumed Ω continues';
const hash=bytes=>createHash('sha256').update(bytes).digest('hex');
const json=(db,sql,...ids)=>{const r=db.prepare(sql).get(...ids);return r&&JSON.parse(r.json);};
const spec=async()=>JSON.parse(await readFile(specFile,'utf8'));

async function seed(withPrompt) {
  const fixture=fileURLToPath(new URL('./native-cold-msp-pending.mjs',import.meta.url));
  execFileSync(process.execPath,['--no-warnings',fixture,withPrompt?'seed-owned':'seed-unowned',dataDir,projectsDir,taskId]);
  const db=new DatabaseSync(originalDB);
  let evidence;
  try {
    const app=json(db,'SELECT json FROM app WHERE id=1');
    assert.equal(app.task.id,taskId);
    assert.equal(app.task.nativeSession.id,session);
    const {id:project,root}=app.activeProject;
    if (withPrompt) {
      const note=await readFile(join(root,'note.md'),'utf8');
      createRunChangeStore(db).begin({taskId,runId:promptId,root,snapshot:{files:{'note.md':{text:note,hash:hash(note),binary:false}}}});
      assert.equal(json(db,'SELECT json FROM execution_receipts WHERE task_id=? AND id=?',taskId,promptId).runId,turn);
    }
    evidence={project,root,task:taskId,withPrompt,
      messages:app.task.messages.filter(m=>m.id!==promptId).map(m=>[m.id,m.role,m.text]),
      siblings:db.prepare('SELECT id,json FROM tasks WHERE id!=? ORDER BY id').all(taskId).map(r=>[r.id,hash(r.json)]),
      drafts:db.prepare('SELECT draft_key,json FROM code_drafts ORDER BY draft_key').all().map(r=>[r.draft_key,r.json])};
  } finally { db.close(); }
  await copyFile(originalDB,seedCopy);
  await writeFile(specFile,JSON.stringify(evidence),{flag:'wx'});
  console.log(JSON.stringify({project:evidence.project,task:taskId,promptId,session,turnId:turn,withPrompt}));
}

function originalRuntime() {
  const offline={status:'unavailable',cleanup:'confirmed',permissionVerified:false,pending:null,messages:[]};
  let state=offline,notify;
  const observe=(status,body,reason,cleanup='confirmed')=>{
    state={...state,status,cleanup,reason,messages:[{id:item,kind:'agentMessage',text:body}]};
    notify?.(structuredClone(state));
  };
  return {runtime:{
    snapshot:()=>structuredClone(state),subscribe:fn=>{notify=fn;return()=>{notify=undefined;};},
    async connect(options){
      assert.equal(options.sessionId,session);
      assert.equal(options.transport,'msp');
      state={status:'running',transport:'msp',sessionId:session,nativeSessionId:session,permissionVerified:true,
        sessionSeeded:true,restoration:{status:'restored',activeTurnId:turn},turnId:turn,rootTurnId:turn,ownedRunIds:[turn],
        cleanup:'confirmed',inputAccepted:true,pending:null,messages:[{id:item,kind:'agentMessage',text:'Resumed Ω'}]};
    },
    async disconnect(){state=offline;},
    async send(){assert.fail('The original restored run cannot start a new prompt');},
  }, observe};
}

async function originalReference(outcome) {
  // Use a different original owner against a copy retained before the Rust owner
  // ran. The original onRuntime implementation independently computes all statuses.
  const twin=await mkdtemp(join(base,'observed-twin-'+outcome+'-'));
  await copyFile(seedCopy,join(twin,'musebench.sqlite'));
  const {runtime,observe}=originalRuntime();
  const controller=await createController({dataDir:twin,projectsDir,newProjectsDir:projectsDir,
    schedulePollMs:0,executionPolicy:'ordinary-code-only-v1',runtime});
  try {
    const opened=await controller.dispatch({type:'connectMuse',transport:'msp',fullAccess:true,workspaceTools:false});
    assert.equal(opened.error,null);
    observe('running',interim);
    if (outcome==='completed') observe('completed',whole);
    if (outcome==='cancelled') observe('cancelled',whole,'User requested cancellation.');
    if (outcome==='unknown') observe('uncertain',interim,'Lost connection to the retained Muse session.','unknown');
    const {task}=controller.getState();
    const run=task.runs.find(r=>r.id===promptId);
    const row=task.executionReceipts.find(r=>r.id===promptId);
    const message=task.messages.find(m=>m.id===assistant);
    assert.ok(run && message && row);
    return {run,receipt:row,message,link:task.nativeSession};
  } finally {await controller.close();}
}

async function verify() {
  const expected=await spec(), terminal=['completed','cancelled','unknown'].includes(action);
  const reference=action==='unowned'?null:await originalReference(action);
  const view=await readRetainedCheckpoint(dataDir,base,db=>{
    const app=json(db,'SELECT json FROM app WHERE id=1'), task=json(db,'SELECT json FROM tasks WHERE id=?',taskId);
    assert.equal(app.activeProject.id,expected.project);
    assert.deepEqual(app.task,task);
    assert.equal(task.nativeSession?.id,session);
    assert.equal(task.nativeSession.root,expected.root);
    assert.deepEqual(db.prepare('SELECT id,json FROM tasks WHERE id!=? ORDER BY id').all(taskId).map(r=>[r.id,hash(r.json)]),expected.siblings);
    assert.deepEqual(db.prepare('SELECT draft_key,json FROM code_drafts ORDER BY draft_key').all().map(r=>[r.draft_key,r.json]),expected.drafts);
    assert.deepEqual(task.messages.filter(m=>m.id!==promptId&&m.id!==assistant).map(m=>[m.id,m.role,m.text]),expected.messages);
    const runs=task.runs??[],rows=db.prepare('SELECT json FROM execution_receipts WHERE task_id=?').all(taskId);
    if (action==='unowned') {
      assert.equal(expected.withPrompt,false);
      assert.equal(rows.length,0);assert.equal(runs.length,0);
      assert.equal(task.messages.some(m=>m.id===assistant),false);
      assert.equal(db.prepare('SELECT count(*) n FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,assistant).n,0);
      return {};
    }
    assert.ok(expected.withPrompt);
    assert.equal(rows.length,1);
    assert.equal(runs.length,1);
    const receipt=JSON.parse(rows[0].json),run=runs[0];
    assert.deepEqual([receipt.id,receipt.taskId,receipt.runId,receipt.nativeSessionId,receipt.promptHash,receipt.revision],
      [promptId,taskId,turn,session,'synthetic','r109-fixture']);
    for(const key of ['phase','result','acceptance'])assert.deepEqual(receipt[key],reference.receipt[key],key);
    if (terminal) assert.equal(receipt.cleanup,reference.receipt.cleanup);
    assert.deepEqual([run.id,run.promptId,run.runId],[promptId,promptId,turn]);
    assert.deepEqual(run.ownedRunIds,reference.run.ownedRunIds);
    assert.equal(run.status,reference.run.status);
    if(action==='cancelled')assert.equal(run.reason,reference.run.reason);
    if(action==='unknown')assert.ok(typeof run.reason==='string'&&run.reason.length);
    assert.equal(task.nativeSession.status,reference.link.status);
    const owned=task.messages.filter(m=>m.id===assistant);
    assert.equal(owned.length,1);
    const [m]=owned;
    assert.deepEqual([m.role,m.text,m.turnId,m.outcome],[reference.message.role,reference.message.text,promptId,reference.message.outcome]);
    assert.equal(task.messages.find(m=>m.id===promptId)?.text,text);
    const hr=db.prepare('SELECT role,text,metadata FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,assistant);
    assert.equal(hr?.role,'assistant');
    assert.equal(hr.text,m.text);
    assert.equal(JSON.parse(hr.metadata).at,m.at);
    assert.equal(JSON.parse(hr.metadata).turnId,promptId);
    assert.ok(Number.isFinite(Date.parse(m.at)));
    const capture=json(db,'SELECT json FROM run_changes WHERE task_id=? AND run_id=?',taskId,promptId);
    if (terminal) {
      assert.equal(capture.status,'unavailable');
      assert.ok(typeof capture.reason==='string'&&capture.reason.length);
    }
    return {at:m.at,observed:m.text,outcome:m.outcome};
  });
  const timeFile=join(base,'observed-first-'+taskId+'.json');
  if(action==='running')await writeFile(timeFile,JSON.stringify({at:view.at}),{flag:'wx'});
  if(terminal) {
    assert.deepEqual(JSON.parse(await readFile(timeFile,'utf8')),{at:view.at});
    const original=await createController({dataDir,projectsDir,newProjectsDir:projectsDir,
      executionPolicy:'ordinary-code-only-v1',schedulePollMs:0});
    try {
      assert.equal(original.getState().task.id,taskId);
      const {messages}=original.readChatHistory({taskId,pageSize:24});
      const rows=messages.filter(m=>m.id===assistant);
      assert.deepEqual(rows.map(m=>[m.text,m.turnId,m.at]),[[view.observed,promptId,view.at]]);
      const change=await original.inspectRunChanges({taskId,runId:promptId});
      assert.equal(change.status,'unavailable');
    } finally {await original.close();}
  }
  console.log(JSON.stringify({action,task:taskId,promptId,session,turnId:turn,...view}));
}

if(action==='seed'||action==='seed-unowned')await seed(action==='seed');
else if (action==='original-reference') {
  for (const phase of ['running','completed','cancelled','unknown']) {
    const {run,receipt,message,link}=await originalReference(phase);
    console.log(JSON.stringify({phase,run:run.status,receipt:receipt.result,acceptance:receipt.acceptance,link:link.status,body:message.text,outcome:message.outcome}));
  }
}
else if(['running','completed','cancelled','unknown','unowned'].includes(action))await verify();
else throw Error('Unexpected restored-run fixture action');
