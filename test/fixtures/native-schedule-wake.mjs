// Disposable original-store and controller oracle for a real native schedule wake.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile, realpath, writeFile} from 'node:fs/promises';
import {dirname, join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {createController, scheduleRootIdentity} from '../../src/controller/index.mjs';
import {createCodeSchedules} from '../../src/controller/code-schedules.mjs';
import {noLinks} from '../../scripts/rust-pilot-artifact.mjs';
import {retainedFixtureRoots, readRetainedCheckpoint} from './native-retained-checkpoint.mjs';

const [phase,inputData,inputProjects,selected,expectedRun] = process.argv.slice(2);
const {dataDir,projectsDir,base} = await retainedFixtureRoots(inputData,inputProjects,selected);
const database = join(dataDir,'musebench.sqlite');
const expectedPath = join(base,`schedule-wake-${selected}.json`);
const parse = row => row && JSON.parse(row.json);
const read = fn => readRetainedCheckpoint(dataDir,base,fn);
const openDisconnected = () => createController({
  dataDir,projectsDir,newProjectsDir:projectsDir,schedulePollMs:0,
  runtime:{snapshot:()=>({status:'unavailable',reason:'Disconnected fixture',binary:null,
    sdkVersion:'unavailable',liveVerified:false}),disconnect:async()=>{}},
  runtimeFactory:()=>{throw Error('The original readback must not start a runtime.');},
});
const digest = value => createHash('sha256').update(value).digest('hex');
const sqlJson = (db,sql,...args) => parse(db.prepare(sql).get(...args));
const schedule = (db,id) => sqlJson(db,'SELECT json FROM code_schedules WHERE id=?',id);
const task = (db,id) => sqlJson(db,'SELECT json FROM tasks WHERE id=?',id);
const receiptRows = (db,id) => db.prepare('SELECT id,json FROM execution_receipts WHERE task_id=? ORDER BY id').all(id).map(r=>({id:r.id,value:JSON.parse(r.json)}));
const events = db => ({
  activity:db.prepare('SELECT * FROM activity_inbox ORDER BY id').all().map(row=>({...row})),
  analytics:db.prepare('SELECT * FROM analytics_events ORDER BY task_id,event_id,kind').all().map(row=>({...row})),
});
const children = (db,id) => db.prepare("SELECT id,json FROM tasks WHERE json_extract(json,'$.scheduleOrigin.id')=? ORDER BY id").all(id)
  .map(r=>({id:r.id,value:JSON.parse(r.json)}));
// Compare every durable conversation/receipt/capture row, without exporting bodies.
const inventory = db => ({
  tasks:db.prepare('SELECT id,json FROM tasks ORDER BY id').all().map(r=>[r.id,digest(r.json)]),
  receipts:db.prepare('SELECT id,task_id,json FROM execution_receipts ORDER BY task_id,id').all().map(r=>[r.task_id,r.id,digest(r.json)]),
  changes:db.prepare('SELECT task_id,run_id,json FROM run_changes ORDER BY task_id,run_id').all().map(r=>[r.task_id,r.run_id,digest(r.json)]),
  history:db.prepare('SELECT task_id,message_id,role,text,metadata FROM chat_history ORDER BY seq').all()
    .map(r=>[r.task_id,r.message_id,r.role,digest(r.text),digest(r.metadata)]),
});

function selectedState(db,baseline) {
  const app=sqlJson(db,'SELECT json FROM app WHERE id=1');
  const saved=task(db,selected);
  assert.equal(app.task.id,selected);
  assert.deepEqual(app.task,saved);
  assert.deepEqual(app.task,baseline.task);
  assert.deepEqual(app.activeProject,baseline.project);
  const stored=parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(baseline.key));
  assert.deepEqual(stored,baseline.draft);
  assert.deepEqual(app.drafts[baseline.key],baseline.draft);
  assert.equal(db.prepare('SELECT count(*) AS n FROM code_drafts').get().n,1);
  return app;
}

// The original controller's restoreTask fills absent optional fields on a
// scheduled chat. Require its exact defaults and preserve every supplied value.
function restoredChild(child) {
  return {
    chatRelation:null,requestOrigin:'initial',forkReceipts:[],contextCompactions:[],
    nativeContextUsage:null,steeringReceipts:[],inputReceipts:[],childControlReceipts:[],
    compactionReceipts:[],nativeSession:null,pinned:false,archived:false,archivedAt:null,
    checkReceipts:[],recentContext:{count:4,autoPrepare:false,prepared:null,stagedDigest:null},
    goal:null,...child,messages:child.messages.map(m=>({contextTruncated:false,...m})),
  };
}

function missedState(db,expected) {
  const row=schedule(db,expected.missed.id);
  assert.ok(row);
  assert.equal(row.spec.title,'A missed scheduled chat');
  assert.equal(row.enabled,false);
  assert.equal(row.active,null);
  assert.equal(row.nextAt,null);
  assert.equal(row.attempts,0);
  assert.equal(row.outcomes,1);
  assert.equal(row.history.length,1);
  assert.equal(row.history[0].status,'skipped');
  assert.equal(row.history[0].dueAt,expected.missed.startAt);
  assert.equal(row.history[0].taskId,null);
  assert.equal(row.history[0].startedAt,null);
  assert.equal(row.history[0].reason,'Missed while the app or computer was unavailable.');
  assert.deepEqual(children(db,row.id),[]);
  return row;
}

function interruptedState(db,expected,runId) {
  const row=schedule(db,expected.interrupted.id);
  assert.ok(row);
  assert.equal(row.spec.title,'B interrupted scheduled chat');
  assert.equal(row.attempts,1);
  assert.equal(row.enabled,false);
  assert.equal(row.active,null);
  assert.equal(row.nextAt,expected.interrupted.nextAt);
  assert.equal(row.outcomes,1);
  assert.equal(row.history.length,1);
  const history=row.history[0];
  assert.equal(history.id,runId);
  assert.equal(history.dueAt,expected.interrupted.startAt);
  assert.equal(history.status,'uncertain');
  assert.equal(history.reason,'MuseBench restarted before the outcome was confirmed. This request will not be replayed.');
  assert.ok(history.taskId);
  const owned=children(db,row.id);
  assert.equal(owned.length,1);
  assert.equal(owned[0].id,history.taskId);
  const child=owned[0].value;
  assert.equal(child.scheduleOrigin.runId,runId);
  assert.equal(child.request,'Read first simultaneous fixture Ω.');
  const receipts=receiptRows(db,child.id);
  assert.equal(receipts.length,1);
  const record=receipts[0].value;
  assert.equal(receipts[0].id,expected.issued.receiptId);
  assert.equal(record.phase,'settled');
  assert.equal(record.result,'unknown');
  assert.equal(record.cleanup,'unknown');
  const run=child.runs.find(r=>r.promptId===record.id);
  assert.ok(run);
  assert.equal(run.status,'interrupted');
  return {row,child,record};
}

if (phase==='seed' || phase==='seed-recurring') {
  // Normalize the selected task (empty queue hold, receipt and review defaults)
  // with the same original owner that will read it back. No schedules exist yet.
  const baseline=await openDisconnected();
  try {assert.equal(baseline.getState().task.id,selected);} finally {await baseline.close();}
  const original=await read(db=>{
    const app=sqlJson(db,'SELECT json FROM app WHERE id=1');
    assert.equal(app.task.id,selected);
    assert.equal(app.task.mode,'muse');
    assert.deepEqual(app.task,task(db,selected));
    assert.equal(db.prepare('SELECT count(*) AS n FROM code_schedules').get().n,0);
    const key=`${app.activeProject.id}:${selected}`;
    const draft=parse(db.prepare('SELECT json FROM code_drafts WHERE draft_key=?').get(key));
    assert.equal(draft.text,'Review this local note Ω.');
    assert.deepEqual(app.drafts[key],draft);
    assert.equal(db.prepare('SELECT count(*) AS n FROM code_drafts').get().n,1);
    return {task:app.task,project:app.activeProject,key,draft,events:events(db)};
  });
  const root=await realpath(original.project.root);
  assert.equal(root,original.project.root);
  assert.equal(dirname(root),projectsDir);
  await noLinks(root);
  await noLinks(join(root,'note.md'));
  assert.ok((await readFile(join(root,'note.md'),'utf8')).length>0);
  const identity=await scheduleRootIdentity(root);
  const seededAt=Date.now();
  const startA=new Date(seededAt-10*60_000).toISOString();
  const startB=new Date(seededAt-2_000).toISOString();
  const recurring=phase==='seed-recurring';
  const nextAt=recurring?new Date(Date.parse(startB)+15*60_000).toISOString():null;
  // Both starts are future to the original store's injected fixture clock.
  const clock=seededAt-2*60*60_000;
  const db=new DatabaseSync(database);
  let first,second;
  try {
    db.exec('BEGIN IMMEDIATE');
    selectedState(db,original);
    assert.deepEqual(events(db),original.events);
    assert.equal(db.prepare('SELECT count(*) AS n FROM code_schedules').get().n,0);
    const store=createCodeSchedules(db,{now:()=>clock});
    const save=(title,prompt,startAt,repeat=false)=>store.save({spec:{title,projectId:original.project.id,prompt,startAt,
      intervalMinutes:repeat?15:0,maxRuns:repeat?2:1,runOptions:{reasoning:'high',approval:'ask',budget:'standard'},fullAccess:false}},root,identity);
    first=save('A missed scheduled chat','Review this local note Ω.',startA);
    second=save('B interrupted scheduled chat','Read first simultaneous fixture Ω.',startB,recurring);
    first=store.enable(first.id,first.revision,true);
    second=store.enable(second.id,second.revision,true);
    assert.equal(first.enabled,true);assert.equal(second.enabled,true);
    db.exec('COMMIT');
  } catch(error) {db.exec('ROLLBACK');throw error;} finally {db.close();}
  const expected={...original,seededAt,missed:{id:first.id,startAt:startA},interrupted:{id:second.id,startAt:startB,nextAt}};
  await writeFile(expectedPath,JSON.stringify(expected),{flag:'wx'});
  console.log(JSON.stringify({project:original.project.id,selected,seededAt,missed:expected.missed,interrupted:expected.interrupted}));
} else {
  const expected=JSON.parse(await readFile(expectedPath,'utf8'));
  assert.equal(expected.task.id,selected);
  if (phase==='expired') {
    const result=await read(db=>{
      selectedState(db,expected);const row=missedState(db,expected);assert.deepEqual(events(db),expected.events);
      const dueAt=row.history[0].dueAt,endedAt=row.history[0].endedAt;
      const lateMs=Date.parse(endedAt)-Date.parse(dueAt);
      assert.ok(Number.isFinite(lateMs) && lateMs>60_000);
      return {runId:row.history[0].id,dueAt,endedAt,lateMs,latenessMs:lateMs};
    });
    console.log(JSON.stringify({verified:true,...result}));
  } else if (phase==='issued' || phase==='pending-reopen') {
    if (phase==='pending-reopen') assert.ok(expected.issued);
    const issued=await read(db=>{
      selectedState(db,expected);missedState(db,expected);
      const row=schedule(db,expected.interrupted.id);
      assert.equal(row.attempts,1);assert.equal(row.enabled,expected.interrupted.nextAt!==null);
      assert.equal(row.nextAt,expected.interrupted.nextAt);assert.equal(row.outcomes,0);assert.deepEqual(row.history,[]);
      const runId=expectedRun??row.active.id;
      assert.ok(runId);assert.equal(row.active.id,runId);assert.equal(row.active.dueAt,expected.interrupted.startAt);
      assert.ok(['starting','running'].includes(row.active.status));
      assert.deepEqual(row.active.spec,row.spec);
      assert.equal(row.active.endedAt,null);
      assert.ok(Number.isFinite(Date.parse(row.active.startedAt)));
      const dueAt=row.active.dueAt,startedAt=row.active.startedAt;
      const lateMs=Date.parse(startedAt)-Date.parse(dueAt);
      assert.ok(Number.isFinite(lateMs) && lateMs>=0 && lateMs<=60_000);
      const owned=children(db,row.id);assert.equal(owned.length,1);
      const child=owned[0].value;assert.equal(child.id,row.active.taskId);
      assert.equal(child.scheduleOrigin.runId,runId);
      assert.equal(child.request,'Read first simultaneous fixture Ω.');
      const receipts=receiptRows(db,child.id);assert.equal(receipts.length,1);
      const receipt=receipts[0].value;
      assert.equal(receipt.result,'unknown');
      assert.equal(row.active.status,'running');
      const matching=child.runs.filter(run=>run.promptId===receipts[0].id);
      assert.equal(matching.length,1);
      if (receipt.phase==='running') {
        assert.ok(receipt.runId);
        assert.equal(matching[0].runId,receipt.runId);
        assert.equal(matching[0].status,'working');
      } else {
        assert.equal(receipt.phase,'dispatched');
        assert.equal(matching[0].status,'queued');
      }
      assert.ok(child.messages.some(message=>message.id===receipts[0].id && message.role==='user'
        && message.text==='Read first simultaneous fixture Ω.'));
      return {runId,childId:child.id,receiptId:receipts[0].id,phase:receipt.phase,acceptance:receipt.acceptance,dueAt,startedAt,lateMs,latenessMs:lateMs,
        snapshot:{schedule:row,child,receipt:receipts[0].value,events:events(db),inventory:inventory(db)}};
    });
    if (phase==='issued') {
      assert.ok(!expected.issued);
      expected.issued=issued;
      await writeFile(expectedPath,JSON.stringify(expected));
    } else {
      assert.equal(issued.runId,expected.issued.runId);
      assert.deepEqual(issued,expected.issued);
    }
    const {snapshot:_,...publicResult}=issued;
    console.log(JSON.stringify({verified:true,...publicResult}));
  } else if (phase==='recovered' || phase==='verify') {
    assert.ok(expected.issued);
    const runId=expectedRun??expected.issued.runId;
    assert.equal(runId,expected.issued.runId);
    const observed=await read(db=>{
      selectedState(db,expected);missedState(db,expected);
      const recovered=interruptedState(db,expected,runId);
      assert.equal(recovered.child.id,expected.issued.childId);
      return {events:events(db),child:recovered.child,receipt:recovered.record,schedule:recovered.row};
    });
    if (phase==='recovered') {
      assert.ok(!expected.recovered);
      assert.equal(observed.schedule.revision,expected.issued.snapshot.schedule.revision+1);
      assert.equal(observed.schedule.reason,'Review the interrupted run before enabling future work.');
      expected.recovered=observed;
      expected.recoveredInventory=await read(inventory);
      await writeFile(expectedPath,JSON.stringify(expected));
    } else {
      // The recurring case reviewed a fresh grant, observed only Waiting,
      // then drained it. Only enable and pause may revise the saved row.
      if (expected.interrupted.nextAt!==null) {
        expected.recovered.schedule.revision+=2;
        expected.recovered.schedule.reason='Paused. A current run continues until stopped.';
      }
      assert.deepEqual(observed,expected.recovered);
      assert.deepEqual(await read(inventory),expected.recoveredInventory);
      const openedAt=Date.now();
      const controller=await openDisconnected();
      try {
        assert.equal(controller.getState().task.id,selected);
        const rows=controller.readCodeSchedules().rows;
        const row=rows.find(r=>r.id===expected.interrupted.id);
        assert.ok(row);assert.equal(row.history.length,1);assert.equal(row.history[0].id,runId);assert.equal(row.history[0].status,'uncertain');
        const saved=controller.readChatHistory({taskId:expected.issued.childId,pageSize:20});
        assert.ok(saved.messages.some(m=>m.role==='user'&&m.text==='Read first simultaneous fixture Ω.'));
      } finally {await controller.close();}
      const closedAt=Date.now();
      const after=await read(db=>{
        // Only the original controller may stamp the selected task on startup.
        // All native checkpoints above include the original timestamp.
        const {updatedAt}=task(db,selected);
        assert.ok(Date.parse(updatedAt)>=openedAt && Date.parse(updatedAt)<=closedAt);
        selectedState(db,{...expected,task:{...expected.task,updatedAt}});
        missedState(db,expected);
        const recovered=interruptedState(db,expected,runId);
        return {events:events(db),child:recovered.child,receipt:recovered.record,schedule:recovered.row};
      });
      assert.deepEqual(after,{...expected.recovered,child:restoredChild(expected.recovered.child)});
    }
    console.log(JSON.stringify({verified:true,runId,childId:expected.issued.childId,receiptId:expected.issued.receiptId,
      status:observed.schedule.history[0].status,nextAt:observed.schedule.nextAt,attempts:observed.schedule.attempts,
      result:observed.receipt.result,draftPreserved:true,selected}));
  } else throw Error('Unexpected schedule wake fixture phase');
}
