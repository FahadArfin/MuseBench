// Original controller oracle for an explicitly selected, disposable retained MSP chat.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFile, realpath, writeFile, open} from 'node:fs/promises';
import {basename, dirname, join} from 'node:path';
import {retainedFixtureRoots,readRetainedCheckpoint} from './native-retained-checkpoint.mjs';
import {createController} from '../../src/controller/index.mjs';
import {createWorkspaceToolActivity} from '../../src/shared/workspace-tool-activity.mjs';
import {validateRunOptions,restoreRunOptions} from '../../src/shared/run-options.mjs';
import {noLinks} from '../../scripts/rust-pilot-artifact.mjs';

const [action, inputData, inputProjects, taskId, promptId, wireTurnId] = process.argv.slice(2);
const {dataDir,projectsDir,base}=await retainedFixtureRoots(inputData,inputProjects,taskId);
const reportMode=basename(dirname(dataDir))==='primary-turn-report';
const modelMode=basename(dirname(dataDir)).startsWith('primary-switch-model')||/^composer-[a-f0-9]{32}$/.test(basename(base));
const fallbackMode=basename(dirname(dataDir))==='primary-media-fallback';
const mediaMode=fallbackMode||basename(dirname(dataDir))==='primary-turn-media';
const toolMode=basename(dirname(dataDir))==='primary-tool-activity';
function expectedTools(finished){
  const view=createWorkspaceToolActivity({includeNative:true});
  const read={kind:'toolCall',turnId:wireTurnId,itemId:'owned-tool-1',tool:'read_file',callId:'public-call',revision:2,status:'completed',
    args:JSON.stringify({path:'notes/  Ω.md',unused:'private-argument-marker'}),visibleOutput:'Visible Ω '+'.'.repeat(6005)};
  view.observe(read,[wireTurnId]);
  for(let i=2;i<=9;i++) view.observe({...read,itemId:'owned-tool-'+i,revision:1,tool:'grep',callId:'search-'+i,args:JSON.stringify({query:'line '+i}),visibleOutput:'match '+i},[wireTurnId]);
  view.observe({...read,itemId:'waiting-tool',tool:'edit_file',revision:1,status:'inProgress',held:true,args:'{}',visibleOutput:''},[wireTurnId]);
  if(finished)view.finish('completed');
  return view.snapshot().items;
}
const expectedFile = join(base, 'followup-' + taskId + '.json');
const options = {dataDir, projectsDir, newProjectsDir:projectsDir, schedulePollMs:0};
const userText = fallbackMode?'Please address the attached page annotations.':'Review the saved project note Ω.';
const draftText = fallbackMode?'':modelMode?' \ufeff'+userText+'\t\n':userText;
const answer = 'Retained follow-up complete Ω.';
const partialText = 'Verified partial Ω.';
const afterText = 'Retained change after acceptance Ω.\n';
const staleText = 'Unreviewed checkout change before send Ω.\n';
const session = 'owned-parent';
const hash = text => createHash('sha256').update(text).digest('hex');
const inspectCheckpoint=inspect=>readRetainedCheckpoint(dataDir,base,inspect);
const selectJson = (db, query, ...ids) => {
  const row = db.prepare(query).get(...ids);
  return row && JSON.parse(row.json);
};
const receiptRows = db => db.prepare('SELECT json FROM execution_receipts WHERE task_id=? ORDER BY id').all(taskId).map(r=>JSON.parse(r.json));
const siblings = db => db.prepare('SELECT id,json FROM tasks WHERE id!=? ORDER BY id').all(taskId)
  .map(r => [r.id,hash(r.json)]);
const originalTask = db => selectJson(db,'SELECT json FROM tasks WHERE id=?',taskId);
const currentApp = db => selectJson(db,'SELECT json FROM app WHERE id=1');

// Two valid 8 × 8 PNGs. The latter has a small red cross at the comment position.
const sourcePng = 'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAJklEQVR4AYXBMQEAIAzAsFIh3Nz498Yc0GTtcx8fEiRIkCBBgoQBhw8Bh/JEpQEAAAAASUVORK5CYII=';
const markedPng = 'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAQUlEQVR4AYXBoQ3AMAxFwdc/SE2Nvf8MwaaepFWkACsguXtej48DcSGaysFOLJWDqXLQicU8mMyDTjTmwU5ciIsf610Kh8jebP8AAAAASUVORK5CYII=';
const extraPng='iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4AWNgYmH7DwABJAEMT9p49wAAAABJRU5ErkJggg==';
const extraPath=join(base,'selected-extra.png');
async function seedMedia(controller,draft) {
  const put = bytes => controller.importImage({projectId:draft.projectId,taskId:draft.taskId,
    name:'Reviewed page.png',dataUrl:'data:image/png;base64,'+bytes});
  const source=await put(sourcePng), marked=await put(markedPng);
  assert.notEqual(source.id,marked.id);
  draft.images=[{...marked,annotation:{source,marks:[{kind:'comment',x:0.375,y:0.375,text:'Keep the marker visible Ω.'}]}}];
  draft.annotations=[{id:'review-page',page:'https://example.invalid/review',note:'Increase the contrast Ω.',
    target:{selector:'html > body > main > button',tag:'button',title:'Save',text:'Save',rect:{x:0.05,y:0.08,width:0.4,height:0.2}},
    styleChanges:{color:'navy'}}];
}
const finalAnswer = expected => mediaMode ? answer+' '+expected.receipt.promptHash : answer;

function fixedRuntime() {
  const offline = {status:'unavailable', cleanup:'confirmed', permissionVerified:false, pending:null, messages:[]};
  let state = offline;
  return {
    snapshot:()=>structuredClone(state), subscribe:()=>()=>{},
    async disconnect(){state=offline;},
    async connect(request){
      assert.equal(request.transport,'msp');
      assert.equal(request.fullAccess,true);
      assert.equal(request.workspaceTools,false);
      assert.ok(request.sessionId === undefined || request.sessionId === session);
      state = {status:'ready', transport:'msp', nativeSessionId:session, permissionVerified:true,
        sessionSeeded:true, restoration:{status:'restored',activeTurnId:null}, cleanup:'confirmed', pending:null, messages:[]};
    },
    async send(){assert.fail('The original seed never sends a turn');},
  };
}

async function seed() {
  // The real controller connects the fixed in-memory transport, writes its nativeSession
  // and draft, and computes its own prompt/receipt over the original project snapshot.
  const c = await createController({...options, runtime:fixedRuntime()});
  let expected;
  try {
    const {task, activeProject:project} = c.getState();
    assert.equal(task.id,taskId);
    assert.equal(task.mode,'muse');
    await noLinks(project.root);
    assert.equal(dirname(await realpath(project.root)),projectsDir);
    const note = join(project.root,'note.md');
    await noLinks(note);
    const noteText = await readFile(note,'utf8');
    assert.notEqual(noteText,afterText);
    const state = await c.dispatch({type:'connectMuse',transport:'msp',fullAccess:true,workspaceTools:false});
    assert.equal(state.error,null);
    assert.equal(state.task.nativeSession.id,session);
    assert.equal(state.task.nativeSession.seeded,true);
    const draft = {projectId:project.id, taskId, text:draftText, mode:'chat', files:[], images:[], annotations:[]};
    if (mediaMode) await seedMedia(c,draft);
    await c.saveCodeDraft(draft);
    const prepared = await c.inspectContext({...draft,text:userText});
    assert.equal(prepared.historyMode,'native');
    assert.equal(prepared.receipt.promptHash,hash(prepared.prompt));
    expected = {project:project.id,task:taskId,root:project.root,session,prompt:prepared.prompt,
      receipt:prepared.receipt,noteText,files:Object.fromEntries(prepared.files.map(f=>[f.path,f.hash]))};
    assert.equal(expected.files['note.md'],hash(noteText));
    const disconnected=await c.dispatch({type:'disconnectMuse'});
    assert.equal(disconnected.error,null);
    assert.equal(disconnected.runtime.permissionVerified,false);
  } finally { await c.close(); }
  await inspectCheckpoint(db=>{
    const task = originalTask(db);
    const key = expected.project + ':' + taskId;
    assert.equal(task.nativeSession.id,session);
    assert.equal(task.nativeSession.seeded,true);
    assert.equal(currentApp(db).runtime.permissionVerified,false);
    expected.draft=selectJson(db,'SELECT json FROM code_drafts WHERE draft_key=?',key);
    assert.equal(expected.draft.text,draftText);
    expected.receipts=receiptRows(db);
    if(modelMode){
      expected.originalOptions=restoreRunOptions(task.runOptions);
      expected.queue=task.promptQueue??[];
    }
    expected.siblings=siblings(db);
    expected.history=db.prepare('SELECT message_id FROM chat_history WHERE task_id=? ORDER BY message_id').all(taskId).map(r=>r.message_id);
  });
  await writeFile(expectedFile,JSON.stringify(expected),{flag:'wx'});
  if(mediaMode)await writeFile(extraPath,Buffer.from(extraPng,'base64'),{flag:'wx'});
  console.log(JSON.stringify({project:expected.project,task:taskId,session,prompt:expected.prompt,userText,draftText,
    promptHash:expected.receipt.promptHash,revision:expected.receipt.revision,noteHash:hash(expected.noteText),...(mediaMode?{extraPath}: {})}));
}

function verifyDb(db,expected) {
  const app=currentApp(db),task=originalTask(db),key=expected.project+':'+taskId;
  assert.equal(app.activeProject.id,expected.project);
  assert.deepEqual(app.task,task);
  assert.equal(task.projectId,expected.project);
  assert.equal(task.nativeSession?.id,session);
  assert.equal(task.nativeSession.root,expected.root);
  assert.deepEqual(siblings(db),expected.siblings);
  const all=receiptRows(db);
  const prior=new Set(expected.receipts.map(r=>r.id));
  assert.deepEqual(all.filter(r=>prior.has(r.id)),expected.receipts);
  const rows=all.filter(r=>!prior.has(r.id));
  const draft=selectJson(db,'SELECT json FROM code_drafts WHERE draft_key=?',key);
  if(action==='attached-media'||action==='removed-media'){
    assert.ok(mediaMode);assert.equal(rows.length,0);assert.deepEqual(draft,app.drafts[key]);
    const extra=Buffer.from(extraPng,'base64');
    const images=action==='attached-media'?[...expected.draft.images,{id:hash(extra),name:'Added image.png',mime:'image/png',bytes:extra.length}]:expected.draft.images;
    assert.deepEqual(draft,{...expected.draft,images,updatedAt:draft.updatedAt});
    assert.ok(Number.isFinite(Date.parse(draft.updatedAt)));
    return draft;
  }
  if(modelMode){
    const options=action==='unchanged'?expected.originalOptions:validateRunOptions({...expected.originalOptions,model:'fixture-alternate',reasoning:'medium'});
    assert.deepEqual(restoreRunOptions(task.runOptions), options);
    assert.deepEqual(task.promptQueue??[],expected.queue);
  }
  if (action==='attached-context' || action==='removed-context') {
    assert.ok(modelMode);
    assert.equal(rows.length,0);
    const files=action==='attached-context'?[{path:'note.md',hash:hash(expected.noteText)}]:[];
    assert.deepEqual(draft,{...expected.draft,files,updatedAt:draft.updatedAt});
    assert.deepEqual(app.drafts[key],draft);
    assert.ok(Number.isFinite(Date.parse(draft.updatedAt)));
    return draft;
  }
  if (['unchanged','preference','invalidate','restore','corrupt-media','restore-media'].includes(action)) {
    assert.equal(rows.length,0);
    assert.deepEqual(draft,expected.draft);
    assert.deepEqual(db.prepare('SELECT message_id FROM chat_history WHERE task_id=? ORDER BY message_id')
      .all(taskId).map(r=>r.message_id),expected.history);
    return;
  }
  assert.match(promptId,/^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}$/i);
  assert.equal(rows.length,1);
  const [receipt]=rows;
  assert.deepEqual([receipt.id,receipt.taskId,receipt.nativeSessionId],[promptId,taskId,session]);
  assert.deepEqual([receipt.promptHash,receipt.revision],[expected.receipt.promptHash,expected.receipt.revision]);
  const run=task.runs?.find(r=>r.id===promptId);
  const changes=selectJson(db,'SELECT json FROM run_changes WHERE task_id=? AND run_id=?',taskId,promptId);
  const history=db.prepare('SELECT role,text,metadata FROM chat_history WHERE task_id=? AND message_id=?').get(taskId,promptId);
  const answerRows=db.prepare("SELECT message_id,text,metadata FROM chat_history WHERE task_id=? AND role='assistant'")
    .all(taskId).filter(r=>JSON.parse(r.metadata).turnId===promptId);
  if (mediaMode) {
    const stored=JSON.parse(history.metadata), message=task.messages.find(m=>m.id===promptId);
    for (const entry of [stored,message]) {
      assert.deepEqual(entry.images,expected.draft.images);
      assert.deepEqual(entry.annotations,expected.draft.annotations);
    }
    const [image]=expected.draft.images;
    const linked=db.prepare('SELECT image_id FROM history_images WHERE task_id=? AND message_id=? ORDER BY image_id').all(taskId,promptId);
    assert.deepEqual(linked.map(r=>r.image_id),[image.id,image.annotation.source.id].sort());
  }
  if (toolMode&&(action==='tools-running'||action==='settled')){
    const projected=expectedTools(action==='settled');
    assert.deepEqual(run.activities,projected);
    assert.ok(!JSON.stringify(run).includes('private-'));
    for(const item of projected){
      const r=db.prepare("SELECT at,label FROM analytics_events WHERE task_id=? AND event_id=? AND kind='tools'").get(taskId,promptId+':'+item.id);
      assert.deepEqual([r.at,r.label],[run.startedAt,item.tool]);
    }
    if(action==='tools-running')return;
  }
  if (action==='partial' || action==='partial-unknown') {
    assert.equal(answerRows.length,1);
    const [partial]=answerRows;
    assert.equal(partial.message_id,'runtime:owned-partial-item');
    assert.equal(partial.text,partialText);
    const metadata=JSON.parse(partial.metadata);
    const retained=task.messages.find(m=>m.id===partial.message_id);
    assert.equal(retained?.text,partialText);
    assert.equal(retained.turnId,promptId);
    assert.equal(metadata.at,retained.at);
    assert.ok(Number.isFinite(Date.parse(retained.at)));
    if (action==='partial') {
      assert.deepEqual([receipt.phase,receipt.acceptance,receipt.result],['running','accepted','unknown']);
      assert.equal(receipt.runId,wireTurnId);
      assert.equal(changes.status,'pending');
      assert.equal(draft,undefined);
      assert.equal(retained.outcome??null,null);
      assert.equal(metadata.outcome??null,null);
      return retained.at;
    }
    assert.equal(retained.outcome,'interrupted');
    assert.equal(metadata.outcome,'interrupted');
    assert.equal(JSON.parse(history.metadata).outcome,'interrupted');
  }
  if (action==='rejected') {
    assert.deepEqual([receipt.phase,receipt.result],['settled','rejected']);
    assert.deepEqual(draft,expected.draft);
    assert.equal(history,undefined);
    assert.equal(run,undefined);
    assert.equal(answerRows.length,0);
    return;
  }
  assert.equal(run?.id,promptId);
  assert.equal(run.prompt,userText);
  assert.equal(history?.text,userText);
  assert.equal(history?.role,'user');
  assert.deepEqual(task.contextSummary.receipt,expected.receipt);
  if (action==='unknown' || action==='partial-unknown') {
    assert.deepEqual([receipt.phase,receipt.result],['settled','unknown']);
    assert.equal(task.nativeSession.status,'needs-recovery');
    assert.equal(answerRows.length,action==='unknown'?0:1);
    assert.equal(changes.status,'unavailable');
    if (receipt.acceptance==='accepted') {assert.equal(receipt.runId,wireTurnId); assert.equal(draft,undefined);}
    else {assert.equal(receipt.acceptance,'unknown'); assert.deepEqual(draft,expected.draft);}
    return action==='partial-unknown'?JSON.parse(answerRows[0].metadata).at:undefined;
  }
  if (action==='root-settled' || action==='report-running' || action==='report-settled') {
    assert.deepEqual([receipt.runId,run.runId,receipt.acceptance],[wireTurnId,wireTurnId,'accepted']);
    assert.equal(draft,undefined);
    assert.equal(history.text,userText);
    assert.equal(changes.runId,promptId);
    if (action==='root-settled') {
      assert.deepEqual([run.status,receipt.phase,receipt.result,receipt.cleanup,changes.status],
        ['completed','settled','completed','confirmed','complete']);
      assert.deepEqual(run.ownedRunIds,[wireTurnId]);
      assert.equal(changes.root,expected.root);
      assert.equal(changes.beforeFiles['note.md'].hash,hash(expected.noteText));
      assert.equal(changes.afterFiles['note.md'].hash,hash(afterText));
      assert.equal(answerRows.length,0);
    } else {
      assert.deepEqual(run.ownedRunIds,[wireTurnId,'owned-child-report']);
      assert.deepEqual([changes.status,changes.reason],['unavailable','The native run resumed after this source capture.']);
      if (action==='report-running') {
        assert.deepEqual([run.status,receipt.phase,receipt.result],['working','running','unknown']);
        assert.equal(answerRows.length,0);
      } else {
        assert.deepEqual([run.status,receipt.phase,receipt.result,receipt.cleanup],['completed','settled','completed','confirmed']);
        assert.deepEqual(answerRows.map(a=>[a.message_id,a.text]),[['runtime:owned-assistant-item',answer]]);
        assert.equal(task.messages.find(m=>m.id==='runtime:owned-assistant-item')?.turnId,promptId);
      }
    }
    return;
  }
  assert.equal(changes.root,expected.root);
  assert.equal(changes.taskId,taskId);
  assert.equal(changes.runId,promptId);
  if (action==='dispatched') {
    assert.deepEqual([receipt.phase,receipt.acceptance,run.status,changes.status],['dispatched','unknown','queued','pending']);
    assert.deepEqual(draft,expected.draft);
    assert.equal(changes.baseline['note.md'].hash,hash(expected.noteText));
    return;
  }
  assert.equal(wireTurnId,'owned-primary-turn');
  assert.equal(receipt.runId,wireTurnId);
  assert.equal(run.runId,wireTurnId);
  assert.equal(receipt.acceptance,'accepted');
  assert.equal(draft,undefined);
  assert.equal(app.drafts?.[key],undefined);
  if (action==='running' || action==='change-note') {
    assert.deepEqual([receipt.phase,receipt.result,changes.status],['running','unknown','pending']);
    assert.equal(answerRows.length,0);
    assert.equal(changes.baseline['note.md'].text,expected.noteText);
    for (const [path,id] of Object.entries(expected.files)) assert.equal(changes.baseline[path]?.hash,id,path);
    return;
  }
  assert.equal(action,'settled');
  assert.deepEqual([receipt.phase,receipt.result,receipt.cleanup,run.status,changes.status],
    ['settled','completed','confirmed','completed','complete']);
  if (reportMode) assert.deepEqual(run.ownedRunIds,[wireTurnId,'owned-child-report']);
  assert.equal(answerRows.length,1);
  assert.deepEqual([answerRows[0].message_id,answerRows[0].text],['runtime:owned-assistant-item',finalAnswer(expected)]);
  assert.equal(task.messages.find(m=>m.id==='runtime:owned-assistant-item')?.turnId,promptId);
  const before=hash(expected.noteText),after=hash(afterText);
  assert.deepEqual(changes.capturedFiles,[{path:'note.md',status:'modified'}]);
  assert.equal(changes.files.length,1);
  assert.deepEqual([changes.files[0].path,changes.files[0].beforeHash,changes.files[0].afterHash],['note.md',before,after]);
  for (const [name,id] of Object.entries(expected.files)) {
    assert.equal(changes.beforeFiles[name]?.hash,id,name);
    assert.equal(changes.afterFiles[name]?.hash,name==='note.md'?after:id,name);
  }
}

async function verify() {
  const expected=JSON.parse(await readFile(expectedFile,'utf8'));
  assert.equal(expected.task,taskId);
  const originalAt=await inspectCheckpoint(db=>verifyDb(db,expected));
  if (action==='attached-context'||action==='removed-context') {
    const note=join(expected.root,'note.md');
    await noLinks(note);
    assert.equal(await readFile(note,'utf8'),expected.noteText);
    if(action==='removed-context'){
      expected.draft=originalAt;
      await writeFile(expectedFile,JSON.stringify(expected));
    }
  }
  if (action==='attached-media'||action==='removed-media'){
    const dir=join(dataDir,'code-images',hash(expected.project));
    const extra=Buffer.from(extraPng,'base64'), location=join(dir,hash(extra)+'.png');
    if(action==='attached-media'){await noLinks(location);assert.deepEqual(await readFile(location),extra);}
    else {
      await assert.rejects(readFile(location),e=>e.code==='ENOENT');
      expected.draft=originalAt;await writeFile(expectedFile,JSON.stringify(expected));
    }
    for(const [b,ref] of [[markedPng,expected.draft.images[0]],[sourcePng,expected.draft.images[0].annotation.source]]){
      const file=join(dir,ref.id+'.png');await noLinks(file);assert.equal((await readFile(file)).toString('base64'),b);
    }
  }
  const partialReceipt=join(base,'retained-partial-'+taskId+'.json');
  if (action==='partial') await writeFile(partialReceipt,JSON.stringify({promptId,at:originalAt}),{flag:'wx'});
  if (action==='partial-unknown') assert.deepEqual(JSON.parse(await readFile(partialReceipt,'utf8')),{promptId,at:originalAt});
  if (action==='corrupt-media'||action==='restore-media') {
    assert.ok(mediaMode);
    const source=expected.draft.images[0].annotation.source;
    const file=join(dataDir,'code-images',hash(expected.project),source.id+'.png');
    await noLinks(file);
    const clean=Buffer.from(sourcePng,'base64'), corrupt=Buffer.from(clean);
    corrupt[corrupt.length-1]^=1;
    const handle=await open(file,'r+');
    try {
      assert.equal((await handle.stat()).nlink,1);
      assert.deepEqual(await handle.readFile(),action==='corrupt-media'?clean:corrupt);
      const bytes=action==='corrupt-media'?corrupt:clean;
      assert.equal((await handle.write(bytes,0,bytes.length,0)).bytesWritten,bytes.length);
      await handle.sync();
    } finally {await handle.close();}
  } else if (['change-note','invalidate','restore'].includes(action)) {
    const note=join(expected.root,'note.md');
    assert.equal(dirname(await realpath(expected.root)),projectsDir);
    await noLinks(note);
    const handle=await open(note,'r+');
    try {
      assert.equal((await handle.stat()).nlink,1);
      assert.equal(await handle.readFile('utf8'),action==='restore'?staleText:expected.noteText);
      const newText=action==='change-note'?afterText:action==='invalidate'?staleText:expected.noteText;
      const bytes=Buffer.from(newText);
      assert.equal((await handle.write(bytes,0,bytes.length,0)).bytesWritten,bytes.length);
      await handle.truncate(bytes.length);
      await handle.sync();
    } finally {await handle.close();}
  } else if (modelMode && action==='rejected'){
    const c=await createController(options);
    try{
      const {task}=c.getState();
      assert.deepEqual(task.runOptions,validateRunOptions({...expected.originalOptions,model:'fixture-alternate',reasoning:'medium'}));
      assert.equal(task.nativeSession.id,session);
      assert.equal(task.nativeSession.status,'ready');
      assert.ok(!c.readChatHistory({taskId,pageSize:100}).messages.some(m=>m.id===promptId||m.turnId===promptId));
    }finally{await c.close();}
  } else if (action==='settled' || action==='report-settled' || action==='partial-unknown') {
    const c=await createController(options);
    try {
      const state=c.getState();
      assert.equal(state.activeProject.id,expected.project);
      assert.equal(state.task.id,taskId);
      assert.equal(state.task.nativeSession.id,session);
      if(toolMode)assert.deepEqual(state.task.runs.find(r=>r.id===promptId).activities,expectedTools(true));
      if (reportMode || action==='report-settled') assert.deepEqual(state.task.runs.find(r=>r.id===promptId)?.ownedRunIds,[wireTurnId,'owned-child-report']);
      const {messages}=c.readChatHistory({taskId,pageSize:100});
      assert.ok(messages.some(m=>m.id===promptId&&m.role==='user'&&m.text===userText));
      if (action==='settled' || action==='report-settled') {
        assert.ok(messages.some(m=>m.id==='runtime:owned-assistant-item'&&m.turnId===promptId&&m.text===finalAnswer(expected)));
        if(mediaMode){
          const message=messages.find(m=>m.id===promptId);
          assert.deepEqual(message.images,expected.draft.images);
          assert.deepEqual(message.annotations,expected.draft.annotations);
          const [image]=message.images, projectId=expected.project;
          assert.equal(await c.readImage({projectId,image}),'data:image/png;base64,'+markedPng);
          assert.equal(await c.readImage({projectId,image:image.annotation.source}),'data:image/png;base64,'+sourcePng);
        }
        const review=await c.inspectRunChanges({taskId,runId:promptId});
        if (action==='report-settled') {
          assert.deepEqual([review.status,review.reason],['unavailable','The native run resumed after this source capture.']);
        } else assert.deepEqual(review.files.map(f=>[f.path,f.stale]),[['note.md',false]]);
      } else {
        const partial=messages.find(m=>m.id==='runtime:owned-partial-item');
        assert.equal(partial?.turnId,promptId);
        assert.equal(partial.text,partialText);
        assert.equal(partial.outcome,'interrupted');
        assert.equal(partial.at,originalAt);
      }
    } finally {await c.close();}
  }
  console.log(JSON.stringify({action,project:expected.project,task:taskId,promptId,wireTurnId,
    noteBefore:hash(expected.noteText),noteAfter:hash(afterText),promptHash:expected.receipt.promptHash}));
}

if (action==='seed') await seed();
else if (['tools-running','dispatched','running','change-note','settled','unchanged','preference','invalidate','restore','corrupt-media','restore-media','attached-media','removed-media','attached-context','removed-context','rejected','unknown','partial','partial-unknown','root-settled','report-running','report-settled'].includes(action)) await verify();
else throw Error('Unknown retained-followup fixture action.');
